//! Typed termination is observed through real child handshakes and file handles.
use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use std::{
    io::{BufRead, BufReader},
    path::Path,
};
const SUPPORTED: bool = cfg!(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
));
const WINDOWS_CONSOLE_SUPPORTED: bool = cfg!(all(
    target_os = "windows",
    target_env = "msvc",
    target_arch = "x86_64"
));
static NEXT: AtomicUsize = AtomicUsize::new(0);
const CLOCK_SUPPORTED: bool = SUPPORTED || cfg!(all(windows, target_arch = "x86_64"));
#[cfg(any(
    unix,
    all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
))]
const STDIN_WAIT_SOURCE: &str = r#"
use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::process::wait_for_stdin;
use std::time::monotonic_millis;
use std::io::read_some;use std::io::ReadSomeStatus;
use std::io::write_some;use std::io::WriteSomeStatus;

fn main() -> i32 {
    if wait_for_stdin(0) { return 81; }
    if !enable_termination_notifications() || wait_for_stdin(-1) { return 82; }
    let start = monotonic_millis();
    if wait_for_stdin(25) || monotonic_millis() - start < 25i64 { return 83; }
    let ready = b"R";
    let sent = write_some(&ready);
    match sent {
        WriteSomeStatus::Written(count) => { if count != 1 { return 84; } },
        WriteSomeStatus::Error(code) => { return 84; },
    }
    if !wait_for_stdin(20000) {
        if termination_requested() { return 44; }
        return 85;
    }
    let mut byte = b".";
    let received = read_some(&mut byte);
    match received {
        ReadSomeStatus::Data(count) => {
            if count == 1 && byte[0] == 71u8 { return 42; }
            return 86;
        },
        ReadSomeStatus::Eof => { return 43; },
        ReadSomeStatus::Error(code) => { return 87; },
    }
}
"#;
const CLOCK_SOURCE: &str = r#"
use std::time::monotonic_millis as clock;
use std::io::read_some;
use std::io::ReadSomeStatus;
use std::io::write_some;
use std::io::WriteSomeStatus;

fn main() -> i32 {
    let start = clock();
    if start < 0i64 { return 81; }
    let ready = b"R";
    let written = write_some(&ready);
    match written {
        WriteSomeStatus::Written(count) => { if count != 1 { return 82; } },
        WriteSomeStatus::Error(code) => { return 82; },
    }
    let mut input = b".";
    let read = read_some(&mut input);
    match read {
        ReadSomeStatus::Data(count) => { if count != 1 { return 83; } },
        ReadSomeStatus::Eof => { return 83; },
        ReadSomeStatus::Error(code) => { return 83; },
    }
    let end = clock();
    if end < start || end - start < 55i64 || input[0] != 71u8 { return 84; }
    return 42;
}
"#;
const CLOCK_RESULT_SOURCE: &str = r#"
use std::time::monotonic_millis;
fn main() -> i32 {
    let start = monotonic_millis();
    if start < 0i64 || monotonic_millis() < start { return 1; }
    return 42;
}
"#;
const UNIX_SOURCE: &str = r#"
use std::time::unix_millis;
fn main() -> i32 {
    let timestamp = unix_millis();
    if timestamp == -9223372036854775808i64 { return -1; }
    let residue = timestamp % 1000000i64;
    return residue.to_i32_checked();
}
"#;
const SLEEP_SOURCE: &str = r#"
use std::time::sleep_millis;
use std::time::monotonic_millis;
fn main() -> i32 {
    if sleep_millis(-1) || !sleep_millis(0) { return 81; }
    let start = monotonic_millis();
    if !sleep_millis(120) { return 82; }
    let end = monotonic_millis();
    if start < 0i64 || end < start || end - start < 100i64 { return 83; }
    return 42;
}
"#;
const SOURCE: &str = r#"
use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::fs::create;use std::fs::open_read;use std::fs::OpenResult;
use std::fs::sync_all;use std::fs::FileStatus;
use alloc::bytes::new;use alloc::bytes::try_resize;use alloc::bytes::GrowStatus;
use alloc::bytes::len;
use std::io::write_some;use std::io::WriteSomeStatus;
fn announce(bytes:&[u8])->bool{
    let mut offset=0;
    while offset<bytes.len(){
        let written=write_some(&*bytes[offset..bytes.len()]);
        match written{WriteSomeStatus::Written(count)=>{if count<=0{return false;}offset=offset+count;},WriteSomeStatus::Error(code)=>{return false;},}
    }return true;
}
fn work()->i32{
    let mut bytes=new();let grown=try_resize(&mut bytes,4,7u8);
    match grown{GrowStatus::Ok=>{},GrowStatus::MemoryLimit=>{return 71;},GrowStatus::CapacityOverflow=>{return 72;},GrowStatus::AllocationFailed=>{return 73;},}
    let path=b"target.dat";let opened=create(&path);
    match opened{
        OpenResult::Opened(value)=>{
            let mut file=value;
            let ready=b"1\n";if !announce(&ready){return 83;}
            while !termination_requested(){}
            let synced=sync_all(&mut file);
            match synced{FileStatus::Ok=>{},FileStatus::Error(code)=>{return 74;},}
            if len(&bytes)!=4{return 75;}
            return 0;
        },
        OpenResult::Error(code)=>{return 76;},OpenResult::MemoryLimit=>{return 77;},OpenResult::AllocationFailed=>{return 78;},
    }
}
fn main()->i32{
    if !enable_termination_notifications(){return 79;}
    let result=work();if result!=0{return result;}
    let cleaned=b"2\n";if !announce(&cleaned){return 84;}
    let path=b"continue.dat";
    while true{
        let opened=open_read(&path);
        match opened{
            OpenResult::Opened(file)=>{return 42;},OpenResult::Error(code)=>{},
            OpenResult::MemoryLimit=>{return 80;},OpenResult::AllocationFailed=>{return 81;},
        }
    }
    return 82;
}
"#;
struct Fixture(PathBuf);
impl Fixture {
    fn fresh(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-termination-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
    #[cfg(unix)]
    fn waiting_project() -> Self {
        let fixture = Self::project();
        let source = SOURCE
            .replace(
                "use std::process::termination_requested;",
                "use std::process::wait_for_termination;",
            )
            .replace(
                "while !termination_requested(){}",
                "if !wait_for_termination(20000){return 85;}",
            );
        fs::write(fixture.0.join("src/main.ox"), source).unwrap();
        fixture
    }
    fn project() -> Self {
        Self::with_entry(SOURCE, "process", "hosted")
    }
    fn result_project(source: &str) -> Self {
        Self::with_entry(source, "result", "bounded")
    }
    fn with_entry(source: &str, entry_mode: &str, policy: &str) -> Self {
        let fixture = Self::fresh("source");
        fs::create_dir(fixture.0.join("src")).unwrap();
        fs::write(fixture.0.join("src/main.ox"), source).unwrap();
        fs::write(
            fixture.0.join("oxid.toml"),
            format!(
                r#"[project]
name = "worker"
edition = "typed-preview"
entry = "src/main.ox"
[build]
entry-mode = "{entry_mode}"
[execution]
policy = "{policy}"
"#
            ),
        )
        .unwrap();
        fixture
    }
    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command
            .args(arguments)
            .current_dir(&self.0)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_remove("OXID_PATH")
            .env("OXID_CACHE_DIR", self.0.join("compiler-cache"));
        command
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct ChildGuard(Option<Child>);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

#[cfg(unix)]
fn exercise_stdin_readiness(command: &mut Command, outcome: i32) {
    let mut guard = ChildGuard(Some(command.stdin(Stdio::piped()).spawn().unwrap()));
    let child = guard.0.as_mut().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut byte = [0];
        let result = stdout.read_exact(&mut byte).map(|()| byte);
        let _ = send.send(result);
    });
    assert_eq!(
        receive
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap(),
        *b"R"
    );
    reader.join().unwrap();
    match outcome {
        42 => child.stdin.as_mut().unwrap().write_all(b"G").unwrap(),
        43 => drop(child.stdin.take()),
        44 => {
            // SAFETY: This is the live, guarded child whose ready byte we read.
            assert_eq!(
                unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) },
                0
            );
        }
        _ => unreachable!("unknown readiness test outcome"),
    }
    let deadline = Instant::now() + Duration::from_secs(6);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "stdin wait did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut errors = String::new();
    child
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut errors)
        .unwrap();
    assert_eq!(status.code(), Some(outcome), "{errors}");
    assert!(errors.is_empty(), "{errors}");
    drop(guard.0.take());
}

#[cfg(unix)]
#[test]
fn typed_stdin_wait_observes_data_eof_and_cancellation() {
    if !SUPPORTED {
        return;
    }
    let fixture = Fixture::with_entry(STDIN_WAIT_SOURCE, "process", "hosted");
    for outcome in [42, 43, 44] {
        exercise_stdin_readiness(&mut fixture.command(&["run"]), outcome);
    }
}

#[cfg(unix)]
#[test]
#[ignore = "requires LLVM 19.1.7 and a supported POSIX target"]
fn native_stdin_wait_observes_data_eof_and_cancellation() {
    if !SUPPORTED {
        return;
    }
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let fixture = Fixture::with_entry(STDIN_WAIT_SOURCE, "process", "hosted");
        let output = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(output.status.success(), "{profile}: {output:?}");
        let deployment = Fixture::fresh("stdin-wait-deployment");
        let binary = deployment.0.join("worker");
        fs::copy(fixture.0.join(".oxid/bin/worker"), &binary).unwrap();
        drop(fixture);
        for outcome in [42, 43, 44] {
            let mut command = Command::new(&binary);
            command
                .current_dir(&deployment.0)
                .env_clear()
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            exercise_stdin_readiness(&mut command, outcome);
        }
    }
}

fn measure_child_delay(command: &mut Command) {
    let mut child = ChildGuard(Some(command.stdin(Stdio::piped()).spawn().unwrap()));
    let process = child.0.as_mut().unwrap();
    let mut stdout = process.stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut ready = [0];
        let result = stdout.read_exact(&mut ready).map(|()| ready);
        let _ = send.send(result);
    });
    assert_eq!(
        receive
            .recv_timeout(Duration::from_secs(30))
            .unwrap()
            .unwrap(),
        *b"R"
    );
    reader.join().unwrap();
    std::thread::sleep(Duration::from_millis(100));
    process.stdin.take().unwrap().write_all(b"G").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = process.try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "clock program did not finish");
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut stderr = String::new();
    process
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    assert_eq!(status.code(), Some(42), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    drop(child.0.take());
}

#[test]
fn typed_monotonic_clock_measures_elapsed_time() {
    if SUPPORTED {
        let fixture = Fixture::with_entry(CLOCK_SOURCE, "process", "hosted");
        measure_child_delay(&mut fixture.command(&["run"]));
    }
    let fixture = Fixture::result_project(CLOCK_RESULT_SOURCE);
    let output = fixture
        .command(&["run", "src/main.ox", "--edition=typed-preview"])
        .output()
        .unwrap();
    let value = if CLOCK_SUPPORTED { 42 } else { 1 };
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        format!("{value}\n")
    );
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_monotonic_clock_measures_elapsed_time_after_source_free_relocation() {
    if !CLOCK_SUPPORTED {
        return;
    }
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let fixture = if SUPPORTED {
            Fixture::with_entry(CLOCK_SOURCE, "process", "hosted")
        } else {
            Fixture::result_project(CLOCK_RESULT_SOURCE)
        };
        let built = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Fixture::fresh("clock-deployment");
        let artifact = format!("worker{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&artifact);
        fs::copy(fixture.0.join(".oxid/bin").join(&artifact), &executable).unwrap();
        fs::remove_dir_all(&fixture.0).unwrap();
        let mut command = Command::new(executable);
        command
            .current_dir(&deployment.0)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("PATH", deployment.0.join("missing-tools"))
            .env("OXID_LLVM_BIN", deployment.0.join("missing-tools"))
            .env("OXID_PATH", deployment.0.join("missing-source"));
        if SUPPORTED {
            measure_child_delay(&mut command);
        } else {
            assert_result(&command.output().unwrap(), 42);
        }
    }
}

#[test]
fn typed_sleep_validates_durations_and_pauses_the_thread() {
    let fixture = Fixture::result_project(SLEEP_SOURCE);
    let started = Instant::now();
    let output = fixture.command(&["run"]).output().unwrap();
    assert_result(&output, if CLOCK_SUPPORTED { 42 } else { 82 });
    if CLOCK_SUPPORTED {
        assert!(started.elapsed() >= Duration::from_millis(100));
    }
    fs::write(
        fixture.0.join("src/main.ox"),
        "use std::time::sleep_millis;fn main()->i32{if sleep_millis(-1)||!sleep_millis(0){return 81;}return 42;}",
    )
    .unwrap();
    let output = fixture
        .command(&["run", "src/main.ox", "--edition=typed-preview"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"42\n");
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_sleep_pauses_after_source_free_relocation() {
    if !CLOCK_SUPPORTED {
        return;
    }
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let fixture = Fixture::result_project(SLEEP_SOURCE);
        let built = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Fixture::fresh("sleep-deployment");
        let artifact = format!("worker{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&artifact);
        fs::copy(fixture.0.join(".oxid/bin").join(&artifact), &executable).unwrap();
        fs::remove_dir_all(&fixture.0).unwrap();
        let started = Instant::now();
        let output = Command::new(executable)
            .current_dir(&deployment.0)
            .env("PATH", deployment.0.join("missing-tools"))
            .env("OXID_LLVM_BIN", deployment.0.join("missing-tools"))
            .env("OXID_PATH", deployment.0.join("missing-source"))
            .output()
            .unwrap();
        assert_result(&output, 42);
        assert!(started.elapsed() >= Duration::from_millis(100), "{profile}");
    }
}
#[test]
fn typed_unix_clock_matches_the_host_wall_clock() {
    let fixture = Fixture::result_project(UNIX_SOURCE);
    let before = SystemTime::now();
    let output = fixture.command(&["run"]).output().unwrap();
    if CLOCK_SUPPORTED {
        assert_unix_sample(&output, before);
    } else {
        assert_result(&output, -1);
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_unix_clock_matches_the_host_after_source_free_relocation() {
    if !CLOCK_SUPPORTED {
        return;
    }
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let fixture = Fixture::result_project(UNIX_SOURCE);
        let built = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Fixture::fresh("unix-clock-deployment");
        let artifact = format!("worker{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&artifact);
        fs::copy(fixture.0.join(".oxid/bin").join(&artifact), &executable).unwrap();
        fs::remove_dir_all(&fixture.0).unwrap();
        let before = SystemTime::now();
        let output = Command::new(executable)
            .current_dir(&deployment.0)
            .env("PATH", deployment.0.join("missing-tools"))
            .env("OXID_PATH", deployment.0.join("missing-source"))
            .output()
            .unwrap();
        assert_unix_sample(&output, before);
    }
}

const RANDOM_SOURCE: &str = r#"
use std::random::try_u32 as random_word;
fn main() -> i32 {
    for index in 0..8 {
        let word = random_word();
        if word == -1i64 { return 1; }
        if word < 0i64 || word > 4294967295i64 { return 2; }
        let converted = word.to_u32_checked();
        if converted.to_i64_checked() != word { return 3; }
    }
    return 42;
}
"#;

#[test]
fn typed_system_random_returns_unsigned_words() {
    if !SUPPORTED && !WINDOWS_CONSOLE_SUPPORTED {
        return;
    }
    let fixture = Fixture::result_project(RANDOM_SOURCE);
    let output = fixture.command(&["run"]).output().unwrap();
    assert_result(&output, 42);
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_system_random_runs_after_source_free_relocation() {
    if !SUPPORTED && !WINDOWS_CONSOLE_SUPPORTED {
        return;
    }
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let fixture = Fixture::result_project(RANDOM_SOURCE);
        let built = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Fixture::fresh("random-deployment");
        let artifact = format!("worker{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&artifact);
        fs::copy(fixture.0.join(".oxid/bin").join(&artifact), &executable).unwrap();
        fs::remove_dir_all(&fixture.0).unwrap();
        let output = Command::new(executable)
            .current_dir(&deployment.0)
            .env("PATH", deployment.0.join("missing-tools"))
            .env("OXID_PATH", deployment.0.join("missing-source"))
            .output()
            .unwrap();
        assert_result(&output, 42);
    }
}

fn assert_unix_sample(output: &std::process::Output, before: SystemTime) {
    let after = SystemTime::now();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    let sample = stdout.strip_suffix('\n').unwrap().parse::<i128>().unwrap();
    let modulo = 1_000_000;
    assert!((0..modulo).contains(&sample), "{sample}");
    let millis = |time: SystemTime| {
        i128::try_from(time.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
    };
    let before = millis(before);
    let after = millis(after);
    let earliest = before.min(after) - 1000;
    let latest = before.max(after) + 1000;
    assert!(
        (sample - earliest).rem_euclid(modulo) <= latest - earliest,
        "clock residue {sample} is outside the host readings {before}..{after}"
    );
}

fn assert_result(output: &std::process::Output, value: i32) {
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, format!("{value}\n").as_bytes(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}

#[cfg(target_os = "linux")]
fn holds_file(pid: u32, path: &Path) -> bool {
    fs::read_dir(format!("/proc/{pid}/fd"))
        .unwrap()
        .any(|entry| fs::read_link(entry.unwrap().path()).is_ok_and(|target| target == path))
}
#[cfg(unix)]
fn exercise(command: &mut Command, data: &Path, signal: libc::c_int, waiting: bool) {
    let mut child = ChildGuard(Some(command.spawn().unwrap()));
    let stdout = child.0.as_mut().unwrap().stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            send.send(line.unwrap()).unwrap();
        }
    });
    assert_eq!(receive.recv_timeout(Duration::from_secs(30)).unwrap(), "1");
    let target = fs::canonicalize(data.join("target.dat")).unwrap();
    #[cfg(target_os = "linux")]
    assert!(
        holds_file(child.0.as_ref().unwrap().id(), &target),
        "worker File must be live before notification"
    );
    if waiting {
        // Let the worker enter the positive wait after announcing readiness.
        std::thread::sleep(Duration::from_millis(40));
        assert!(child.0.as_mut().unwrap().try_wait().unwrap().is_none());
    }
    assert_eq!(
        unsafe { libc::kill(child.0.as_ref().unwrap().id() as libc::pid_t, signal) },
        0
    );
    assert_eq!(receive.recv_timeout(Duration::from_secs(30)).unwrap(), "2");
    assert!(child.0.as_mut().unwrap().try_wait().unwrap().is_none());
    #[cfg(target_os = "linux")]
    assert!(
        !holds_file(child.0.as_ref().unwrap().id(), &target),
        "File must close on source return, while the process is still alive"
    );
    fs::write(data.join("continue.dat"), b"continue").unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.0.as_mut().unwrap().try_wait().unwrap() {
            break status;
        }
        assert!(Instant::now() < deadline, "child did not return normally");
        std::thread::sleep(Duration::from_millis(5));
    };
    let mut stderr = String::new();
    child
        .0
        .as_mut()
        .unwrap()
        .stderr
        .take()
        .unwrap()
        .read_to_string(&mut stderr)
        .unwrap();
    drop(child.0.take());
    reader.join().unwrap();
    assert_eq!(status.code(), Some(42), "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(receive.try_recv().is_err());
}

#[test]
fn typed_process_notifications_return_and_drop_resources_after_sigint_and_sigterm() {
    if !SUPPORTED {
        return;
    }
    #[cfg(unix)]
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let fixture = Fixture::project();
        exercise(&mut fixture.command(&["run"]), &fixture.0, signal, false);
        let fixture = Fixture::waiting_project();
        exercise(&mut fixture.command(&["run"]), &fixture.0, signal, true);
    }
}

#[cfg(unix)]
#[test]
fn typed_sleep_finishes_the_requested_interval_after_notification() {
    if !SUPPORTED {
        return;
    }
    let fixture = Fixture::project();
    let source = format!(
        "use std::time::sleep_millis;use std::time::monotonic_millis;use std::process::wait_for_termination;\n{SOURCE}"
    );
    let source = source.replace(
        "while !termination_requested(){}",
        "let before=monotonic_millis();if !sleep_millis(400){return 85;}let after=monotonic_millis();if before<0i64||after<before||after-before<395i64||!termination_requested()||!wait_for_termination(0){return 86;}",
    );
    fs::write(fixture.0.join("src/main.ox"), source).unwrap();
    exercise(
        &mut fixture.command(&["run"]),
        &fixture.0,
        libc::SIGTERM,
        true,
    );
}

#[test]
#[cfg(unix)]
fn merely_importing_notifications_keeps_the_default_sigterm_disposition() {
    use std::os::unix::process::ExitStatusExt;
    if !SUPPORTED {
        return;
    }
    let fixture = Fixture::project();
    fs::write(fixture.0.join("src/main.ox"), "use std::process::termination_requested;use std::io::write_some;use std::io::WriteSomeStatus;fn main()->i32{let ready=b\"1\\n\";let written=write_some(&ready);match written{WriteSomeStatus::Written(count)=>{if count!=2{return 83;}},WriteSomeStatus::Error(code)=>{return 83;},}while !termination_requested(){}return 42;}").unwrap();
    let mut child = ChildGuard(Some(fixture.command(&["run"]).spawn().unwrap()));
    let stdout = child.0.as_mut().unwrap().stdout.take().unwrap();
    let (send, receive) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut line = String::new();
        BufReader::new(stdout).read_line(&mut line).unwrap();
        send.send(line).unwrap();
    });
    assert_eq!(
        receive.recv_timeout(Duration::from_secs(30)).unwrap(),
        "1\n"
    );
    assert_eq!(
        unsafe { libc::kill(child.0.as_ref().unwrap().id() as libc::pid_t, libc::SIGTERM) },
        0
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    let status = loop {
        if let Some(status) = child.0.as_mut().unwrap().try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "unopted child did not receive default termination"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    drop(child.0.take());
    reader.join().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGTERM));
}

#[test]
fn result_library_and_unsupported_hosts_cannot_install_handlers() {
    let fixture = Fixture::project();
    let mut command = fixture.command(&["run", "src/main.ox", "--edition=typed-preview"]);
    let result = command.output().unwrap();
    assert!(!result.status.success());
    assert!(result.stdout.is_empty());
    assert!(!fixture.0.join("target.dat").exists());
    fs::write(fixture.0.join("src/poll.ox"), "use std::process::termination_requested;pub fn poll()->i32{if termination_requested(){return 1;}return 0;}").unwrap();
    let result = fixture
        .command(&[
            "--edition=typed-preview",
            "library",
            "--export",
            "crate::poll",
            "--output",
            "library",
            "src/poll.ox",
        ])
        .env("OXID_LLVM_BIN", fixture.0.join("missing-tools"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!fixture.0.join("library").exists());
    if !SUPPORTED && !WINDOWS_CONSOLE_SUPPORTED {
        let result = fixture.command(&["run"]).output().unwrap();
        assert!(!result.status.success());
        assert!(result.stdout.is_empty());
        assert!(!fixture.0.join("target.dat").exists());
    }
}

#[cfg(all(target_os = "windows", target_env = "msvc", target_arch = "x86_64"))]
#[test]
#[ignore = "requires a Windows console and the qualified LLVM toolchain"]
fn windows_console_interrupts_interpreted_and_native_programs() {
    use std::os::windows::process::CommandExt;

    const NEW_CONSOLE: u32 = 0x10;
    const NEW_PROCESS_GROUP: u32 = 0x200;
    const CTRL_BREAK_EVENT: u32 = 1;
    const HELPER: &str = "OXID_TEST_CONSOLE_CHILD";
    unsafe extern "system" {
        fn GenerateConsoleCtrlEvent(event: u32, group: u32) -> i32;
    }

    if std::env::var_os(HELPER).is_none() {
        // Give the helper its own console even when the runner has none.
        let result = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "windows_console_interrupts_interpreted_and_native_programs",
                "--include-ignored",
                "--nocapture",
            ])
            .creation_flags(NEW_CONSOLE)
            .env(HELPER, "1")
            .output()
            .unwrap();
        assert!(result.status.success(), "console helper: {result:?}");
        return;
    }

    let fixture = Fixture::with_entry(
        r#"
use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::process::wait_for_termination;
use std::io::write_some;
use std::io::WriteSomeStatus;
fn main() -> i32 {
    if !enable_termination_notifications() || wait_for_termination(-1)
        || wait_for_termination(0) || termination_requested() { return 81; }
    let ready = b"R";
    let written = write_some(&ready);
    match written {
        WriteSomeStatus::Written(count) => { if count != 1 { return 82; } },
        WriteSomeStatus::Error(code) => { return 82; },
    }
    if wait_for_termination(15000) && termination_requested() { return 42; }
    return 83;
}
"#,
        "process",
        "bounded",
    );
    #[derive(Clone, Copy)]
    enum Input {
        Interrupt,
        Byte,
        End,
    }
    let run = |command: &mut Command, input: Input, expected: i32| {
        command.stdin(Stdio::piped());
        let mut guard = ChildGuard(Some(
            command.creation_flags(NEW_PROCESS_GROUP).spawn().unwrap(),
        ));
        let child = guard.0.as_mut().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, receive) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut byte = [0];
            let result = stdout.read_exact(&mut byte).map(|()| byte);
            let _ = send.send(result);
        });
        assert_eq!(
            receive
                .recv_timeout(Duration::from_secs(20))
                .unwrap()
                .unwrap(),
            *b"R"
        );
        reader.join().unwrap();
        match input {
            Input::Interrupt => {
                // SAFETY: The fresh child leads a new process group in this
                // test console. The event is confined to that process group.
                assert_ne!(
                    unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) },
                    0,
                    "{}",
                    std::io::Error::last_os_error()
                );
            }
            Input::Byte => child.stdin.as_mut().unwrap().write_all(b"G").unwrap(),
            Input::End => drop(child.stdin.take()),
        }
        let deadline = Instant::now() + Duration::from_secs(8);
        let status = loop {
            if let Some(status) = child.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "standard input or notification did not wake the child"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut stderr = String::new();
        child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut stderr)
            .unwrap();
        assert_eq!(status.code(), Some(expected), "{stderr}");
        assert!(stderr.is_empty(), "{stderr}");
        drop(guard.0.take());
    };

    run(&mut fixture.command(&["run"]), Input::Interrupt, 42);
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    let deployment = Fixture::fresh("console-deployment");
    let mut binaries = Vec::new();
    for profile in ["dev", "release"] {
        let result = fixture
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(result.status.success(), "{profile}: {result:?}");
        let binary = deployment.0.join(format!("worker-{profile}.exe"));
        fs::copy(fixture.0.join(".oxid/bin/worker.exe"), &binary).unwrap();
        binaries.push(binary);
    }
    drop(fixture);
    for binary in binaries {
        run(
            Command::new(binary)
                .current_dir(&deployment.0)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped()),
            Input::Interrupt,
            42,
        );
    }

    let waiting = Fixture::with_entry(STDIN_WAIT_SOURCE, "process", "bounded");
    let cases = [(Input::Byte, 42), (Input::End, 43), (Input::Interrupt, 44)];
    for (input, expected) in cases {
        run(&mut waiting.command(&["run"]), input, expected);
    }
    let redirected = Fixture::fresh("stdin-deployment");
    let mut executables = Vec::new();
    for profile in ["dev", "release"] {
        let result = waiting
            .command(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(result.status.success(), "{profile}: {result:?}");
        let executable = redirected.0.join(format!("wait-{profile}.exe"));
        fs::copy(waiting.0.join(".oxid/bin/worker.exe"), &executable).unwrap();
        executables.push(executable);
    }
    drop(waiting);
    for executable in executables {
        for (input, expected) in cases {
            run(
                Command::new(&executable)
                    .current_dir(&redirected.0)
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped()),
                input,
                expected,
            );
        }
    }

    let regular = Fixture::with_entry(
        r#"
use std::process::enable_termination_notifications;
use std::process::wait_for_stdin;
use std::io::ReadSomeStatus;
use std::io::read_some;
fn main() -> i32 {
    if wait_for_stdin(0) || !enable_termination_notifications() || !wait_for_stdin(0) {
        return 81;
    }
    let mut byte = b".";
    let received = read_some(&mut byte);
    match received {
        ReadSomeStatus::Data(count) => {
            if count == 1 && byte[0] == 71u8 && wait_for_stdin(0) { return 42; }
            return 82;
        },
        ReadSomeStatus::Eof => { return 43; },
        ReadSomeStatus::Error(code) => { return 83; },
    }
}
"#,
        "process",
        "bounded",
    );
    let run_file = |command: &mut Command| {
        let path = redirected.0.join("stdin.txt");
        for (contents, expected) in [(b"G".as_slice(), 42), (b"".as_slice(), 43)] {
            fs::write(&path, contents).unwrap();
            let result = command
                .stdin(fs::File::open(&path).unwrap())
                .output()
                .unwrap();
            assert_eq!(result.status.code(), Some(expected), "{result:?}");
            assert!(
                result.stdout.is_empty() && result.stderr.is_empty(),
                "{result:?}"
            );
        }
    };
    run_file(&mut regular.command(&["run"]));
    let built = regular
        .command(&["build", "--profile", "release"])
        .env("OXID_LLVM_BIN", &llvm)
        .output()
        .unwrap();
    assert!(built.status.success(), "{built:?}");
    let executable = redirected.0.join("wait-file.exe");
    fs::copy(regular.0.join(".oxid/bin/worker.exe"), &executable).unwrap();
    drop(regular);
    run_file(Command::new(executable).current_dir(&redirected.0));
}

#[test]
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[ignore = "requires the actual LLVM host toolchain; run in native acceptance"]
fn native_termination_notifications_keep_cleanup_after_source_free_relocation() {
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for (profile, waiting) in [
        ("dev", false),
        ("dev", true),
        ("release", false),
        ("release", true),
    ] {
        for signal in [libc::SIGINT, libc::SIGTERM] {
            let fixture = if waiting {
                Fixture::waiting_project()
            } else {
                Fixture::project()
            };
            let built = fixture
                .command(&["build", "--profile", profile])
                .env("OXID_LLVM_BIN", &llvm)
                .output()
                .unwrap();
            assert!(built.status.success(), "{profile}: {built:?}");
            let deployment = Fixture::fresh("deployment");
            let executable = deployment.0.join("worker");
            fs::copy(fixture.0.join(".oxid/bin/worker"), &executable).unwrap();
            fs::remove_dir_all(&fixture.0).unwrap();
            let mut command = Command::new(&executable);
            command
                .current_dir(&deployment.0)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .env("PATH", deployment.0.join("missing-tools"))
                .env("OXID_LLVM_BIN", deployment.0.join("missing-tools"))
                .env("OXID_PATH", deployment.0.join("missing-source"))
                .env_remove("OXID_TEST_LLVM_BIN")
                .env_remove("OXID_TEST_CC")
                .env_remove("CARGO_MANIFEST_DIR")
                .env_remove("CARGO_HOME")
                .env_remove("RUSTC")
                .env_remove("CC")
                .env_remove("CXX");
            exercise(&mut command, &deployment.0, signal, waiting);
        }
    }
}
