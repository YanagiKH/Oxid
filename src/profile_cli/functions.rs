//! Collect an instrumented program's function counters separately from its
//! standard streams. A private file avoids pipe backpressure while waiting.
use super::*;
use serde_json::Value;
use std::io::{Read, Seek};

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ROWS: usize = 65_536;
const CHANNEL: &str = "OXID_FUNCTION_PROFILE_FD_V1";

#[cfg(target_os = "linux")]
fn instrumented(program: &Path) -> io::Result<bool> {
    let mut input = File::open(program)?;
    let mut buffer = [0; 16 * 1024];
    let mut kept = 0;
    loop {
        let n = input.read(&mut buffer[kept..])?;
        if n == 0 {
            return Ok(false);
        }
        let size = kept + n;
        if buffer[..size]
            .windows(CHANNEL.len())
            .any(|w| w == CHANNEL.as_bytes())
        {
            return Ok(true);
        }
        kept = size.min(CHANNEL.len() - 1);
        buffer.copy_within(size - kept..size, 0);
    }
}

pub(super) fn configure(
    command: &mut Command,
    program: &Path,
    enabled: bool,
) -> Result<Option<File>, String> {
    command.env_remove(CHANNEL);
    if !enabled {
        return Ok(None);
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = program;
        Err("function profiling currently requires Linux".into())
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::{
            fd::{AsRawFd, FromRawFd},
            unix::process::CommandExt,
        };
        if !instrumented(program)
            .map_err(|e| format!("cannot inspect {}: {e}", program.display()))?
        {
            return Err("build the executable with `oxid build --instrument-functions` before using --functions".into());
        }
        // SAFETY: the name is NUL-terminated. The new descriptor belongs
        // exclusively to the File below, with close-on-exec on the parent.
        let raw =
            unsafe { libc::memfd_create(c"oxid-function-profile".as_ptr(), libc::MFD_CLOEXEC) };
        if raw < 0 {
            return Err(format!(
                "cannot create profile buffer: {}",
                io::Error::last_os_error()
            ));
        }
        // SAFETY: memfd_create returned a fresh descriptor.
        let file = unsafe { File::from_raw_fd(raw) };
        let fd = file.as_raw_fd();
        if fd < 3 {
            return Err("function profiling requires open standard streams".into());
        }
        command.env(CHANNEL, fd.to_string());
        // SAFETY: the caller retains the File through spawn. Only the child
        // changes its own descriptor table with an async-signal-safe call.
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Ok(Some(file))
    }
}

pub(super) fn collect(mut file: File) -> Result<Vec<Value>, String> {
    file.rewind().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("function profile exceeds 32 MiB".into());
    }
    decode(&bytes).map_err(str::to_owned)
}

fn decode(bytes: &[u8]) -> Result<Vec<Value>, &'static str> {
    let body = bytes
        .strip_suffix(b"end\n")
        .ok_or("function profile did not finish")?;
    let body = body
        .strip_suffix(b"\n")
        .ok_or("missing function counters")?;
    let mut rows = Vec::new();
    for line in body.split(|b| *b == b'\n') {
        if rows.len() == MAX_ROWS {
            return Err("too many function counters");
        }
        let row: Value = serde_json::from_slice(line).map_err(|_| "invalid function counter")?;
        if !row.as_object().is_some_and(|o| o.len() == 7)
            || !["name", "file"]
                .iter()
                .all(|k| row[*k].as_str().is_some_and(|s| !s.is_empty()))
            || !["line", "calls", "completed", "total_ns", "self_ns"]
                .iter()
                .all(|k| row[*k].is_u64())
            || row["line"] == 0
            || row["calls"] == 0
            || row["completed"].as_u64() > row["calls"].as_u64()
            || row["self_ns"].as_u64() > row["total_ns"].as_u64()
        {
            return Err("inconsistent function counters");
        }
        rows.push(row);
    }
    rows.sort_by_key(|row| std::cmp::Reverse(row["self_ns"].as_u64()));
    Ok(rows)
}

pub(super) fn print(rows: &[Value]) -> io::Result<()> {
    let mut out = io::stderr().lock();
    writeln!(
        out,
        "{:>12} {:>12} {:>10}  Function",
        "Self (ns)", "Total (ns)", "Calls"
    )?;
    for row in rows {
        writeln!(
            out,
            "{:>12} {:>12} {:>10}  {} ({}:{})",
            row["self_ns"].as_u64().unwrap(),
            row["total_ns"].as_u64().unwrap(),
            row["calls"].as_u64().unwrap(),
            row["name"].as_str().unwrap().escape_debug(),
            row["file"].as_str().unwrap().escape_debug(),
            row["line"]
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_incomplete_or_inconsistent_function_counters() {
        let item = r#"{"name":"foo","file":"a.ox","line":1,"calls":2,"completed":2,"total_ns":12,"self_ns":5}"#;
        let valid = format!("{item}\nend\n");
        assert_eq!(decode(valid.as_bytes()).unwrap().len(), 1);
        for invalid in [
            item.to_owned(),
            "end\n".to_owned(),
            "{}\nend\n".to_owned(),
            valid.replace(":5", ":13"),
            valid.replace("calls\":2", "calls\":1"),
            valid.replace("line\":1", "line\":0"),
            valid.replace("calls\":2", "calls\":-1"),
        ] {
            assert!(decode(invalid.as_bytes()).is_err(), "{invalid}");
        }
    }
}
