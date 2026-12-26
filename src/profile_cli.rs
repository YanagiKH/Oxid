//! Measure one native executable. The build and interpreter are outside the sample.
use std::{
    ffi::OsString,
    fs::File,
    io::{self, Write},
    path::Path,
    process::{Command, ExitStatus},
    time::Instant,
};

mod functions;

const USAGE: &str =
    "oxid profile [--functions] [--json NEW_FILE] EXECUTABLE [-- PROGRAM_ARGUMENTS...]";

struct Sample {
    status: ExitStatus,
    signal: Option<i32>,
    user_us: u64,
    system_us: u64,
    peak_bytes: u64,
}

pub(crate) fn dispatch(args: &[OsString]) -> i32 {
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}\nMeasure elapsed time, CPU time and peak resident memory for one native program.\nOn Linux, --functions shows call counts and time for builds made with --instrument-functions.");
        return 0;
    }
    match run(args) {
        Ok(status) => status,
        Err(message) => {
            let _ = writeln!(io::stderr().lock(), "oxid profile: {message}");
            2
        }
    }
}

fn run(args: &[OsString]) -> Result<i32, String> {
    let mut report = None;
    let mut profile_functions = false;
    let mut rest = args;
    loop {
        match rest {
            [flag, path, more @ ..] if flag == "--json" && !path.is_empty() && report.is_none() => {
                report = Some(path);
                rest = more;
            }
            [flag, more @ ..] if flag == "--functions" && !profile_functions => {
                profile_functions = true;
                rest = more;
            }
            _ => break,
        }
    }
    let (executable, arguments) = match rest {
        [path] => (Path::new(path), &[][..]),
        [path, separator, rest @ ..] if separator == "--" => (Path::new(path), rest),
        _ => return Err(format!("usage: {USAGE}")),
    };
    if executable.as_os_str().is_empty()
        || executable.as_os_str().as_encoded_bytes().starts_with(b"-")
    {
        return Err(format!("usage: {USAGE}"));
    }
    // Resolve relative to the current directory, never search PATH or invoke a shell.
    let program = std::path::absolute(executable).map_err(|e| e.to_string())?;
    if !program.is_file() {
        return Err(format!(
            "expected an executable file at {}",
            program.display()
        ));
    }
    #[cfg(windows)]
    if !program
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
    {
        return Err("a native Windows .exe is required".into());
    }
    let mut command = Command::new(&program);
    command.args(arguments);
    let counters = functions::configure(&mut command, &program, profile_functions)?;
    let mut file = report
        .map(|path| {
            File::create_new(path)
                .map_err(|error| format!("cannot create {}: {error}", Path::new(path).display()))
        })
        .transpose()?;
    let start = Instant::now();
    let sample =
        measure(&mut command).map_err(|e| format!("cannot profile {}: {e}", program.display()))?;
    let elapsed_us = start.elapsed().as_micros();
    let code = sample.status.code();
    let functions = match counters.map(functions::collect).transpose() {
        Ok(result) => result,
        Err(reason) if !sample.status.success() => {
            let _ = writeln!(io::stderr().lock(), "oxid profile: {reason}");
            None
        }
        Err(reason) => return Err(reason),
    };
    let result = if let Some(out) = &mut file {
        let mut report = serde_json::json!({
            "schema_version": 1,
            "kind": "native-profile",
            "elapsed_us": elapsed_us,
            "user_cpu_us": sample.user_us,
            "system_cpu_us": sample.system_us,
            "peak_resident_bytes": sample.peak_bytes,
            "exit_code": code,
            "signal": sample.signal,
        });
        if let Some(rows) = functions {
            report["functions"] = serde_json::Value::Array(rows);
        }
        writeln!(out, "{report}")
    } else {
        writeln!(
            io::stderr().lock(),
            "Oxid profile ({})\nElapsed: {} us\nUser CPU: {} us\nSystem CPU: {} us\nPeak resident memory: {} bytes",
            sample.status, elapsed_us, sample.user_us, sample.system_us, sample.peak_bytes,
        ).and_then(|()| functions.as_deref().map_or(Ok(()), functions::print))
    };
    result.map_err(|e| format!("cannot write the profile: {e}"))?;
    Ok(code.unwrap_or_else(|| 128 + sample.signal.unwrap_or(0)))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn measure(command: &mut Command) -> io::Result<Sample> {
    use std::os::unix::process::ExitStatusExt;

    fn micros(time: libc::timeval) -> u64 {
        (time.tv_sec as u64) * 1_000_000 + time.tv_usec as u64
    }
    let mut child = command.spawn()?;
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::uninit();
    let mut status = 0;
    loop {
        // SAFETY: the child is owned by this call. wait4 fills both outputs on
        // success, and waiting by PID excludes other concurrent child processes.
        let waited = unsafe {
            libc::wait4(
                child.id() as libc::pid_t,
                &mut status,
                0,
                usage.as_mut_ptr(),
            )
        };
        if waited > 0 {
            break;
        }
        let error = io::Error::last_os_error();
        if error.kind() != io::ErrorKind::Interrupted {
            let _ = child.wait();
            return Err(error);
        }
    }
    // SAFETY: wait4 above returned the requested child's PID.
    let usage = unsafe { usage.assume_init() };
    let status = ExitStatus::from_raw(status);
    let units = if cfg!(target_os = "macos") { 1 } else { 1024 };
    Ok(Sample {
        status,
        signal: status.signal(),
        user_us: micros(usage.ru_utime),
        system_us: micros(usage.ru_stime),
        peak_bytes: (usage.ru_maxrss as u64) * units,
    })
}

#[cfg(windows)]
fn measure(command: &mut Command) -> io::Result<Sample> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};

    #[repr(C)]
    #[derive(Default)]
    struct FileTime {
        low: u32,
        high: u32,
    }
    impl FileTime {
        fn micros(&self) -> u64 {
            ((u64::from(self.high) << 32) | u64::from(self.low)) / 10
        }
    }
    // PROCESS_MEMORY_COUNTERS has two DWORDs and eight SIZE_T fields.
    #[repr(C)]
    #[derive(Default)]
    struct MemoryCounters {
        size: u32,
        faults: u32,
        peak_working_set_size: usize,
        remaining: [usize; 7],
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetProcessTimes(
            process: *mut c_void,
            created: *mut FileTime,
            exited: *mut FileTime,
            kernel: *mut FileTime,
            user: *mut FileTime,
        ) -> i32;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut MemoryCounters,
            size: u32,
        ) -> i32;
    }
    let mut child = command.spawn()?;
    let status = child.wait()?;
    let (mut created, mut exited, mut system, mut user) = (
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
        FileTime::default(),
    );
    let size = std::mem::size_of::<MemoryCounters>() as u32;
    let mut counters = MemoryCounters {
        size,
        ..Default::default()
    };
    // SAFETY: Child owns the process handle through both queries. All output
    // structures have the Windows ABI layout and live until the calls return.
    unsafe {
        if GetProcessTimes(
            child.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut system,
            &mut user,
        ) == 0
            || K32GetProcessMemoryInfo(child.as_raw_handle(), &mut counters, size) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(Sample {
        status,
        signal: None,
        user_us: user.micros(),
        system_us: system.micros(),
        peak_bytes: counters.peak_working_set_size as u64,
    })
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
fn measure(_: &mut Command) -> io::Result<Sample> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "profiling requires Linux, macOS or Windows",
    ))
}
