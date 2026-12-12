#![cfg(any(target_os = "linux", target_os = "macos", windows))]

use std::{
    fs,
    io::{Read, Write},
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Directory(PathBuf);

impl Directory {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "oxid native profile {}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir)
    }

    fn profiler(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command.current_dir(&self.0).arg("profile");
        command
    }

    fn report(&self) -> serde_json::Value {
        serde_json::from_slice(&fs::read(self.0.join("data.json")).unwrap()).unwrap()
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn measured_child() {
    if std::env::var_os("OXID_MEASURED_CHILD").is_none() {
        return;
    }
    let mut bytes = Vec::new();
    std::io::stdin().read_to_end(&mut bytes).unwrap();
    assert_eq!(bytes, b"stdin\0\xff");
    let memory = vec![77u8; 16 * 1024 * 1024];
    let sum: u64 = std::hint::black_box(&memory)
        .iter()
        .map(|v| u64::from(*v))
        .sum();
    std::io::stdout()
        .write_all(format!("sum={sum}\n").as_bytes())
        .unwrap();
    eprintln!("child diagnostic");
    std::process::exit(37);
}

#[test]
fn profile_keeps_streams_status_and_child_resource_usage() {
    let dir = Directory::new();
    let mut child = dir
        .profiler()
        .args(["--json", "data.json"])
        .arg(std::env::current_exe().unwrap())
        .args(["--", "--exact", "measured_child", "--nocapture"])
        .env("OXID_MEASURED_CHILD", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"stdin\0\xff")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(37), "{result:?}");
    assert!(String::from_utf8(result.stdout)
        .unwrap()
        .contains("sum=1291845632"));
    assert_eq!(
        String::from_utf8(result.stderr).unwrap().trim(),
        "child diagnostic"
    );
    let report = dir.report();
    assert_eq!(report["kind"], "native-profile");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["exit_code"], 37);
    assert!(report["signal"].is_null());
    assert!(report["elapsed_us"].as_u64().unwrap() > 0);
    assert!(report["user_cpu_us"].is_u64() && report["system_cpu_us"].is_u64());
    assert!(report["peak_resident_bytes"].as_u64().unwrap() >= 8 * 1024 * 1024);
}

#[test]
fn existing_report_and_invalid_options_fail_before_program_start() {
    let dir = Directory::new();
    let path = dir.0.join("data.json");
    fs::write(&path, "preserve").unwrap();
    for args in [
        vec!["--json", "data.json"],
        vec!["--bad"],
        vec!["--json", "new.json", "--json", "other"],
    ] {
        let output = dir
            .profiler()
            .args(args)
            .arg(env!("CARGO_BIN_EXE_oxid"))
            .args(["--", "new", "must-not-run"])
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
        assert!(!dir.0.join("must-not-run").exists());
        assert!(!dir.0.join("new.json").exists());
    }
    assert_eq!(fs::read(path).unwrap(), b"preserve");
}

#[test]
fn text_summary_is_separate_from_program_output() {
    let dir = Directory::new();
    let executable = env!("CARGO_BIN_EXE_oxid");
    let expected = Command::new(executable).arg("--version").output().unwrap();
    let actual = dir
        .profiler()
        .arg(executable)
        .args(["--", "--version"])
        .output()
        .unwrap();
    assert!(actual.status.success());
    assert_eq!(actual.stdout, expected.stdout);
    let report = String::from_utf8(actual.stderr).unwrap();
    for label in [
        "Elapsed:",
        "User CPU:",
        "System CPU:",
        "Peak resident memory:",
    ] {
        assert!(report.contains(label), "{report}");
    }
}

#[cfg(unix)]
#[test]
fn signal_is_distinct_from_exit_status() {
    let dir = Directory::new();
    let output = dir
        .profiler()
        .args([
            "--json",
            "data.json",
            "/bin/sh",
            "--",
            "-c",
            "kill -TERM $$",
        ])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(143));
    let report = dir.report();
    assert!(report["exit_code"].is_null());
    assert_eq!(report["signal"], libc::SIGTERM);
}

#[cfg(unix)]
#[test]
fn raw_arguments_are_not_reparsed_as_compiler_options() {
    use std::os::unix::ffi::OsStrExt;
    let dir = Directory::new();
    let output = dir
        .profiler()
        .args([
            "/bin/sh",
            "--",
            "-c",
            "printf '%s|%s' \"$1\" \"$2\"",
            "sh",
            "--json",
        ])
        .arg(std::ffi::OsStr::from_bytes(b"\xff here"))
        .output()
        .unwrap();
    assert!(output.status.success());
    assert_eq!(output.stdout, b"--json|\xff here");
}
