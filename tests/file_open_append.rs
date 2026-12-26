//! File append through the interpreter and standalone native builds.
#![cfg(any(
    all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    ),
    all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    )
))]
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const SOURCE: &str = r#"
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::open_append;
use std::fs::seek_absolute;
use std::fs::sync_all;
use std::fs::write_some;
use std::io::WriteSomeStatus;

fn main() -> i32 {
    let invalid = b"entries.bin\x00suffix";
    let refused = open_append(&invalid);
    match refused {
        OpenResult::Error(code) => { if code != 22 { return 1; } },
        OpenResult::Opened(value) => { return 2; },
        OpenResult::MemoryLimit => { return 3; },
        OpenResult::AllocationFailed => { return 4; },
    }
    let path = b"entries.bin";
    let opened = open_append(&path);
    match opened {
        OpenResult::Opened(value) => {
            let mut file = value;
            let moved = seek_absolute(&mut file, 0i64);
            match moved {
                FileStatus::Ok => {},
                FileStatus::Error(code) => { return 5; },
            }
            let data = b"\xFF\x00B\n";
            let written = write_some(&mut file, &data);
            match written {
                WriteSomeStatus::Written(count) => { if count != data.len() { return 6; } },
                WriteSomeStatus::Error(code) => { return 7; },
            }
            let synced = sync_all(&mut file);
            match synced {
                FileStatus::Ok => { return 42; },
                FileStatus::Error(code) => { return 8; },
            }
        },
        OpenResult::Error(code) => { return 9; },
        OpenResult::MemoryLimit => { return 10; },
        OpenResult::AllocationFailed => { return 11; },
    }
}
"#;

const CREATE_NEW: &str = r#"
use std::fs::OpenResult;
use std::fs::create_new;
use std::fs::write_some;
use std::io::WriteSomeStatus;
fn main() -> i32 {
    let path = b"entries.bin";
    let opened = create_new(&path);
    match opened {
        OpenResult::Opened(value) => {
            let mut file = value;
            let bytes = b"\xFF\x00B\n";
            let written = write_some(&mut file, &bytes);
            match written {
                WriteSomeStatus::Written(count) => { if count == bytes.len() { return 42; } return 1; },
                WriteSomeStatus::Error(code) => { return 2; },
            }
        },
        OpenResult::Error(code) => { if code == 17 { return 17; } return 3; },
        OpenResult::MemoryLimit => { return 4; },
        OpenResult::AllocationFailed => { return 5; },
    }
}
"#;

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-append-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }

    fn project(source: &str) -> Self {
        Self::with_entry(source, "result")
    }

    fn with_entry(source: &str, entry: &str) -> Self {
        let project = Self::new();
        fs::write(project.0.join("main.ox"), source).unwrap();
        fs::write(
            project.0.join("oxid.toml"),
            format!("[project]\nname=\"append\"\nedition=\"typed-preview\"\nentry=\"main.ox\"\n[build]\nentry-mode=\"{entry}\"\n"),
        ).unwrap();
        project
    }

    fn compiler(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command
            .current_dir(&self.0)
            .args(args)
            .env_remove("OXID_PATH");
        command
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn verify_appends(root: &Path, mut run: impl FnMut() -> Output) {
    let file = root.join("entries.bin");
    assert!(!file.exists());
    let first = run();
    assert!(
        first.status.success() && first.stderr.is_empty(),
        "{first:?}"
    );
    assert_eq!(first.stdout, b"42\n");
    assert_eq!(fs::read(&file).unwrap(), b"\xFF\x00B\n");

    fs::write(&file, b"existing\n").unwrap();
    for expected in [
        b"existing\n\xFF\x00B\n".as_slice(),
        b"existing\n\xFF\x00B\n\xFF\x00B\n".as_slice(),
    ] {
        let next = run();
        assert!(next.status.success() && next.stderr.is_empty(), "{next:?}");
        assert_eq!(next.stdout, b"42\n");
        assert_eq!(fs::read(&file).unwrap(), expected);
    }
}

#[test]
fn interpreted_append_creates_missing_files_and_preserves_existing_bytes() {
    let project = Directory::project(SOURCE);
    let checked = project.compiler(&["check"]).output().unwrap();
    assert!(checked.status.success(), "{checked:?}");
    verify_appends(&project.0, || project.compiler(&["run"]).output().unwrap());
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_append_always_writes_at_the_end_after_source_removal() {
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let project = Directory::project(SOURCE);
        let built = project
            .compiler(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Directory::new();
        let name = format!("append{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&name);
        fs::copy(project.0.join(".oxid/bin").join(&name), &executable).unwrap();
        fs::remove_dir_all(&project.0).unwrap();
        verify_appends(&deployment.0, || {
            Command::new(&executable)
                .current_dir(&deployment.0)
                .env("PATH", deployment.0.join("missing-tools"))
                .output()
                .unwrap()
        });
    }
}

fn verify_exclusive_creation(root: &Path, command: impl Fn() -> Command) {
    let path = root.join("entries.bin");
    assert!(!path.exists());
    let start = || {
        command()
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let first = start();
    let second = start();
    let mut results = [
        first.wait_with_output().unwrap(),
        second.wait_with_output().unwrap(),
    ];
    for result in &results {
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{result:?}"
        );
    }
    results.sort_by(|a, b| a.stdout.cmp(&b.stdout));
    assert_eq!(results[0].stdout, b"17\n");
    assert_eq!(results[1].stdout, b"42\n");
    assert_eq!(fs::read(&path).unwrap(), b"\xFF\x00B\n");

    fs::write(&path, b"existing contents").unwrap();
    let refused = command().output().unwrap();
    assert!(
        refused.status.success() && refused.stderr.is_empty(),
        "{refused:?}"
    );
    assert_eq!(refused.stdout, b"17\n");
    assert_eq!(fs::read(&path).unwrap(), b"existing contents");
}

#[test]
fn interpreted_create_new_acquires_the_file_at_most_once() {
    let project = Directory::project(CREATE_NEW);
    verify_exclusive_creation(&project.0, || project.compiler(&["run"]));
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn native_create_new_acquires_the_file_at_most_once_after_source_removal() {
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").expect("OXID_TEST_LLVM_BIN is required");
    for profile in ["dev", "release"] {
        let project = Directory::project(CREATE_NEW);
        let built = project
            .compiler(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{profile}: {built:?}");
        let deployment = Directory::new();
        let name = format!("append{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&name);
        fs::copy(project.0.join(".oxid/bin").join(&name), &executable).unwrap();
        fs::remove_dir_all(&project.0).unwrap();
        verify_exclusive_creation(&deployment.0, || {
            let mut command = Command::new(&executable);
            command
                .current_dir(&deployment.0)
                .env("PATH", deployment.0.join("missing-tools"));
            command
        });
    }
}

const LOCKED: &str = r#"
use std::fs::try_open_locked;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::FileStatus;
use std::io::read_some;
use std::io::ReadSomeStatus;
use std::io::write_some;
use std::io::WriteSomeStatus;

fn main() -> i32 {
    let path = b"entries.bin";
    let opened = try_open_locked(&path);
    match opened {
        OpenResult::Opened(value) => {
            let mut file = value;
            let ready = b"R";
            let sent = write_some(&ready);
            match sent {
                WriteSomeStatus::Written(count) => { if count != 1 { return 81; } },
                WriteSomeStatus::Error(code) => { return 82; },
            }
            let mut byte = b".";
            let received = read_some(&mut byte);
            match received {
                ReadSomeStatus::Data(count) => { return 41; },
                ReadSomeStatus::Eof => {},
                ReadSomeStatus::Error(code) => { return 83; },
            }
            let status = close(&mut file);
            match status {
                FileStatus::Ok => {},
                FileStatus::Error(code) => { return 84; },
            }
            let again = try_open_locked(&path);
            match again {
                OpenResult::Opened(second) => { return 42; },
                OpenResult::Error(code) => { return 85; },
                OpenResult::MemoryLimit => { return 86; },
                OpenResult::AllocationFailed => { return 87; },
            }
        },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return 88; },
        OpenResult::AllocationFailed => { return 89; },
    }
}
"#;

fn check_file_lock(root: &Path, command: impl Fn() -> Command) {
    use std::io::{Read, Write};
    use std::time::{Duration, Instant};
    let path = root.join("entries.bin");
    assert!(!path.exists());
    let clean = || {
        let out = command().output().unwrap();
        assert_eq!(out.status.code(), Some(42), "{out:?}");
        assert_eq!(out.stdout, b"R", "{out:?}");
        assert!(out.stderr.is_empty(), "{out:?}");
    };
    clean();
    assert_eq!(fs::metadata(&path).unwrap().len(), 0);
    fs::write(&path, b"preserved\x00\xff").unwrap();
    for release in ["close", "return", "kill"] {
        let mut owner = command()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut ready = [0];
        owner
            .stdout
            .as_mut()
            .unwrap()
            .read_exact(&mut ready)
            .unwrap();
        assert_eq!(ready, *b"R");
        let mut other = command()
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        while other.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(30) {
                let _ = other.kill();
                let _ = owner.kill();
                let _ = other.wait();
                let _ = owner.wait();
                panic!("lock contention blocked");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let busy = other.wait_with_output().unwrap();
        assert_eq!(busy.status.code(), Some(11), "{busy:?}");
        assert!(busy.stdout.is_empty(), "{busy:?}");
        assert!(busy.stderr.is_empty(), "{busy:?}");
        match release {
            "kill" => {
                owner.kill().unwrap();
                owner.wait().unwrap();
            }
            _ => {
                if release == "return" {
                    owner.stdin.as_mut().unwrap().write_all(b"x").unwrap();
                }
                let result = owner.wait_with_output().unwrap();
                assert_eq!(
                    result.status.code(),
                    Some(if release == "return" { 41 } else { 42 }),
                    "{result:?}"
                );
            }
        }
        clean();
        assert_eq!(fs::read(&path).unwrap(), b"preserved\x00\xff");
    }
}

#[test]
fn interpreted_file_lock_prevents_concurrent_access_until_release() {
    let project = Directory::with_entry(LOCKED, "process");
    check_file_lock(&project.0, || project.compiler(&["run"]));
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn standalone_file_lock_prevents_concurrent_access_until_release() {
    let llvm = std::env::var_os("OXID_TEST_LLVM_BIN").unwrap();
    for profile in ["dev", "release"] {
        let project = Directory::with_entry(LOCKED, "process");
        let built = project
            .compiler(&["build", "--profile", profile])
            .env("OXID_LLVM_BIN", &llvm)
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let deployment = Directory::new();
        let name = format!("append{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&name);
        fs::copy(project.0.join(".oxid/bin").join(&name), &executable).unwrap();
        fs::remove_dir_all(&project.0).unwrap();
        check_file_lock(&deployment.0, || {
            let mut command = Command::new(&executable);
            command
                .current_dir(&deployment.0)
                .env("PATH", deployment.0.join("no-tools"));
            command
        });
    }
}

const ASYNC_READ: &str = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::open_async;
use std::fs::open_regular_read;
use std::fs::read_some;
use std::fs::seek_absolute;
use std::fs::try_read_some;
use std::fs::wait_readable;
use std::io::ReadSomeStatus;

fn consume(input: File) -> i32 {
    let mut file = input;
    let mut first = b".";
    let original = b".";
    let expected = b"\xFF";
    let invalid = wait_readable(&mut file, -1);
    match invalid {
        FileStatus::Ok => { return 35; },
        FileStatus::Error(code) => { if code != 22 { return 36; } },
    }
    let checked = try_read_some(&mut file, &mut first);
    match checked {
        ReadSomeStatus::Data(n) => { if n != 1 { return 1; } },
        ReadSomeStatus::Eof => { return 2; },
        ReadSomeStatus::Error(code) => {
            if code != 11 { return 3; }
            if first[0] != original[0] { return 4; }
            let waited = read_some(&mut file, &mut first);
            match waited {
                ReadSomeStatus::Data(n) => { if n != 1 { return 5; } },
                ReadSomeStatus::Eof => { return 6; },
                ReadSomeStatus::Error(error) => { return 7; },
            }
        },
    }
    if first[0] != expected[0] { return 8; }
    let ready = wait_readable(&mut file, 0);
    match ready {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 37; },
    }
    let seek = seek_absolute(&mut file, 0i64);
    match seek {
        FileStatus::Ok => { return 9; },
        FileStatus::Error(code) => { if code != 9 { return 10; } },
    }
    let mut tail = b"....";
    let wanted = b"\x00AB.";
    let read = read_some(&mut file, &mut tail);
    match read {
        ReadSomeStatus::Data(n) => { if n != 3 { return 11; } },
        ReadSomeStatus::Eof => { return 12; },
        ReadSomeStatus::Error(error) => { return 13; },
    }
    let mut i = 0;
    while i < tail.len() {
        if tail[i] != wanted[i] { return 14; }
        i = i + 1;
    }
    let finished = wait_readable(&mut file, 15000);
    match finished {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 38; },
    }
    let end = read_some(&mut file, &mut tail);
    match end {
        ReadSomeStatus::Data(n) => { return 15; },
        ReadSomeStatus::Eof => {},
        ReadSomeStatus::Error(error) => { return 16; },
    }
    let again = try_read_some(&mut file, &mut tail);
    match again {
        ReadSomeStatus::Data(n) => { return 17; },
        ReadSomeStatus::Eof => {},
        ReadSomeStatus::Error(error) => { return 18; },
    }
    let closed = close(&mut file);
    match closed {
        FileStatus::Ok => {},
        FileStatus::Error(error) => { return 19; },
    }
    let unavailable = wait_readable(&mut file, 0);
    match unavailable {
        FileStatus::Ok => { return 39; },
        FileStatus::Error(code) => { if code != 9 { return 40; } },
    }
    let after = try_read_some(&mut file, &mut tail);
    match after {
        ReadSomeStatus::Data(n) => { return 20; },
        ReadSomeStatus::Eof => { return 21; },
        ReadSomeStatus::Error(code) => { if code != 9 { return 22; } },
    }
    return 42;
}

fn main() -> i32 {
    let path = b"entries.bin";
    let pending = open_async(&path);
    match pending {
        OpenResult::Opened(unused) => {},
        OpenResult::Error(code) => { return 23; },
        OpenResult::MemoryLimit => { return 24; },
        OpenResult::AllocationFailed => { return 25; },
    }
    let regular = open_regular_read(&path);
    match regular {
        OpenResult::Opened(value) => {
            let mut file = value;
            let mut bytes = b"----";
            let invalid = wait_readable(&mut file, 1);
            match invalid {
                FileStatus::Ok => { return 41; },
                FileStatus::Error(code) => { if code != 22 { return 43; } },
            }
            let status = try_read_some(&mut file, &mut bytes);
            match status {
                ReadSomeStatus::Data(n) => { return 26; },
                ReadSomeStatus::Eof => { return 27; },
                ReadSomeStatus::Error(code) => { if code != 22 { return 28; } },
            }
        },
        OpenResult::Error(code) => { return 29; },
        OpenResult::MemoryLimit => { return 30; },
        OpenResult::AllocationFailed => { return 31; },
    }
    let opened = open_async(&path);
    match opened {
        OpenResult::Opened(value) => { return consume(value); },
        OpenResult::Error(code) => { return 32; },
        OpenResult::MemoryLimit => { return 33; },
        OpenResult::AllocationFailed => { return 34; },
    }
}
"#;

fn check_async(root: &Path, mut command: Command) {
    let path = root.join("entries.bin");
    let input = b"\xff\x00AB";
    fs::write(&path, input).unwrap();
    let out = command.output().unwrap();
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"42\n", "{out:?}");
    assert_eq!(fs::read(path).unwrap(), input);
}

#[test]
fn interpreted_async_reads_preserve_unconsumed_bytes_across_moves() {
    let project = Directory::project(ASYNC_READ);
    check_async(&project.0, project.compiler(&["run"]));
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn standalone_async_reads_preserve_unconsumed_bytes_across_moves() {
    for profile in ["dev", "release"] {
        let project = Directory::project(ASYNC_READ);
        let built = project
            .compiler(&["build", "--profile", profile])
            .env(
                "OXID_LLVM_BIN",
                std::env::var_os("OXID_TEST_LLVM_BIN").unwrap(),
            )
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let deployment = Directory::new();
        let name = format!("append{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&name);
        fs::copy(project.0.join(".oxid/bin").join(&name), &executable).unwrap();
        fs::remove_dir_all(&project.0).unwrap();
        let mut command = Command::new(executable);
        command
            .current_dir(&deployment.0)
            .env("PATH", deployment.0.join("no-tools"));
        check_async(&deployment.0, command);
    }
}

const LOOPBACK: &str = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::wait_readable;
use std::fs::try_read_some;
use std::fs::read_some;
use std::fs::write_some;
use std::io::ReadSomeStatus;
use std::io::WriteSomeStatus;
use std::net::listen_loopback;
use std::net::try_accept;

fn ready(file: &mut File) -> bool {
    let status = wait_readable(&mut *file, 8000);
    match status {
        FileStatus::Ok => { return true; },
        FileStatus::Error(code) => { return false; },
    }
}

fn echo(file: &mut File) -> bool {
    let mut data = b" ";
    if !ready(&mut *file) { return false; }
    let result = read_some(&mut *file, &mut data);
    match result {
        ReadSomeStatus::Eof => { return false; },
        ReadSomeStatus::Error(code) => { return false; },
        ReadSomeStatus::Data(count) => { if count != 1 { return false; } },
    }
    let sent = write_some(&mut *file, &data);
    match sent {
        WriteSomeStatus::Error(code) => { return false; },
        WriteSomeStatus::Written(count) => { return count == 1; },
    }
}

fn service(first: &mut File, second: &mut File) -> i32 {
    let mut data = b" ";
    let early = try_read_some(&mut *first, &mut data);
    match early {
        ReadSomeStatus::Eof => { return 11; },
        ReadSomeStatus::Error(code) => { if code != 11 { return 12; } },
        ReadSomeStatus::Data(count) => { return 13; },
    }
    let immediate = wait_readable(&mut *first, 0);
    match immediate {
        FileStatus::Ok => { return 14; },
        FileStatus::Error(code) => { if code != 11 { return 15; } },
    }
    let invalid = try_accept(&mut *second);
    match invalid {
        OpenResult::Opened(extra) => { return 16; },
        OpenResult::Error(code) => { if code != 22 { return 17; } },
        OpenResult::MemoryLimit => { return 18; },
        OpenResult::AllocationFailed => { return 19; },
    }
    if !echo(&mut *second) { return 20; }
    if !echo(&mut *first) { return 21; }
    if !ready(&mut *second) { return 22; }
    let end = try_read_some(&mut *second, &mut data);
    match end {
        ReadSomeStatus::Eof => { return 42; },
        ReadSomeStatus::Data(count) => { return 23; },
        ReadSomeStatus::Error(code) => { return 24; },
    }
}

fn accept_pair(server: &mut File) -> i32 {
    if !ready(&mut *server) { return 1; }
    let one = try_accept(&mut *server);
    match one {
        OpenResult::Opened(handle) => {
            let mut first = handle;
            if !ready(&mut *server) { return 2; }
            let two = try_accept(&mut *server);
            match two {
                OpenResult::Opened(peer) => {
                    let mut second = peer;
                    let stopped = close(&mut *server);
                    match stopped {
                        FileStatus::Ok => {},
                        FileStatus::Error(code) => { return 3; },
                    }
                    return service(&mut first, &mut second);
                },
                OpenResult::Error(code) => { return 4; },
                OpenResult::MemoryLimit => { return 5; },
                OpenResult::AllocationFailed => { return 6; },
            }
        },
        OpenResult::Error(code) => { return 7; },
        OpenResult::MemoryLimit => { return 8; },
        OpenResult::AllocationFailed => { return 9; },
    }
}

fn main() -> i32 {
    let result = listen_loopback(PORT);
    match result {
        OpenResult::Opened(socket) => {
            let mut server = socket;
            return accept_pair(&mut server);
        },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return 31; },
        OpenResult::AllocationFailed => { return 32; },
    }
}
"#;

fn tcp_command(profile: Option<&str>, project: &Directory, deployment: &Directory) -> Command {
    if let Some(profile) = profile {
        let built = project
            .compiler(&["build", "--profile", profile])
            .env(
                "OXID_LLVM_BIN",
                std::env::var_os("OXID_TEST_LLVM_BIN").unwrap(),
            )
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let name = format!("append{}", std::env::consts::EXE_SUFFIX);
        let executable = deployment.0.join(&name);
        fs::copy(project.0.join(".oxid/bin").join(&name), &executable).unwrap();
        fs::remove_dir_all(&project.0).unwrap();
        let mut cmd = Command::new(executable);
        cmd.current_dir(&deployment.0)
            .env("PATH", deployment.0.join("no-tools"));
        cmd
    } else {
        project.compiler(&["run"])
    }
}

fn check_loopback(profile: Option<&str>) {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
    use std::time::{Duration, Instant};
    let reservation = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = reservation.local_addr().unwrap();
    let project = Directory::project(&LOOPBACK.replace("PORT", &address.port().to_string()));
    let deployment = Directory::new();
    let mut command = tcp_command(profile, &project, &deployment);
    drop(reservation);
    let mut server = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let exchange = (|| -> std::io::Result<()> {
        let timeout = Duration::from_secs(5);
        let mut first = loop {
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(connection) => break connection,
                Err(error)
                    if error.kind() == std::io::ErrorKind::ConnectionRefused
                        && Instant::now() < deadline
                        && server.try_wait()?.is_none() =>
                {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => return Err(error),
            }
        };
        let mut second = TcpStream::connect_timeout(&address, timeout)?;
        for stream in [&first, &second] {
            stream.set_read_timeout(Some(timeout))?;
            stream.set_write_timeout(Some(timeout))?;
        }
        // The first peer is deliberately idle until the second has its reply.
        let mut byte = [0];
        second.write_all(&[255])?;
        second.read_exact(&mut byte)?;
        if byte != [255] {
            return Err(std::io::Error::other("wrong second reply"));
        }
        first.write_all(&[0])?;
        first.read_exact(&mut byte)?;
        if byte != [0] {
            return Err(std::io::Error::other("wrong first reply"));
        }
        second.shutdown(Shutdown::Write)?;
        if second.read(&mut byte)? != 0 || first.read(&mut byte)? != 0 {
            return Err(std::io::Error::other("missing EOF"));
        }
        Ok(())
    })();
    while server.try_wait().unwrap().is_none() {
        if exchange.is_err() || Instant::now() >= deadline {
            let _ = server.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = server.wait_with_output().unwrap();
    assert!(exchange.is_ok(), "{exchange:?}, {out:?}");
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"42\n", "{out:?}");
}

#[test]
fn interpreted_loopback_handles_two_clients_and_eof() {
    check_loopback(None);
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn standalone_loopback_handles_two_clients_and_eof() {
    for profile in ["dev", "release"] {
        check_loopback(Some(profile));
    }
}

const TCP_CLIENT: &str = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::read_some;
use std::fs::wait_readable;
use std::fs::write_some;
use std::io::ReadSomeStatus;
use std::io::WriteSomeStatus;
use std::net::connect_ipv4;
use std::net::poll_connect;
use std::time::sleep_millis;

fn finish(file: &mut File) -> i32 {
    let mut left = 6000;
    while left > 0 {
        let result = poll_connect(&mut *file);
        match result {
            FileStatus::Ok => { return 0; },
            FileStatus::Error(code) => { if code != 11 { return code; } },
        }
        left = left - 1;
        sleep_millis(1);
    }
    return -1;
}

fn refused(address: &[u8]) -> bool {
    let opened = connect_ipv4(&*address);
    match opened {
        OpenResult::Error(code) => { return code == REFUSED; },
        OpenResult::MemoryLimit => { return false; },
        OpenResult::AllocationFailed => { return false; },
        OpenResult::Opened(handle) => {
            let mut file = handle;
            if finish(&mut file) != REFUSED { return false; }
            if finish(&mut file) != REFUSED { return false; }
            let data = b"x";
            let written = write_some(&mut file, &data);
            match written {
                WriteSomeStatus::Written(count) => { return false; },
                WriteSomeStatus::Error(code) => { return code == REFUSED; },
            }
        },
    }
}

fn exchange(handle: File) -> i32 {
    let mut file = handle;
    if finish(&mut file) != 0 { return 10; }
    if finish(&mut file) != 0 { return 11; }
    let data = b"\xff";
    let sent = write_some(&mut file, &data);
    match sent {
        WriteSomeStatus::Written(count) => { if count != 1 { return 12; } },
        WriteSomeStatus::Error(code) => { return 13; },
    }
    let wait = wait_readable(&mut file, 8000);
    match wait {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 14; },
    }
    let mut reply = b" ";
    let read = read_some(&mut file, &mut reply);
    match read {
        ReadSomeStatus::Data(count) => { if count != 1 { return 15; } },
        ReadSomeStatus::Eof => { return 16; },
        ReadSomeStatus::Error(code) => { return 17; },
    }
    let done = close(&mut file);
    match done {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 18; },
    }
    if finish(&mut file) != 9 { return 19; }
    if reply[0] != 0u8 { return 20; }
    return 42;
}

fn main() -> i32 {
    let bad = b"127.0.0.1:1\x00";
    let invalid = connect_ipv4(&bad);
    match invalid {
        OpenResult::Error(code) => { if code != 22 { return 1; } },
        OpenResult::Opened(handle) => { return 2; },
        OpenResult::MemoryLimit => { return 3; },
        OpenResult::AllocationFailed => { return 4; },
    }
    let closed = b"CLOSED";
    if !refused(&closed) { return 5; }
    let address = b"ADDRESS";
    let result = connect_ipv4(&address);
    match result {
        OpenResult::Opened(socket) => { return exchange(socket); },
        OpenResult::Error(code) => { return 6; },
        OpenResult::MemoryLimit => { return 7; },
        OpenResult::AllocationFailed => { return 8; },
    }
}
"#;

fn check_tcp_client(profile: Option<&str>) {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, TcpListener};
    use std::time::{Duration, Instant};
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let closed = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let refusal = if cfg!(windows) {
        10061
    } else {
        libc::ECONNREFUSED
    };
    let source = TCP_CLIENT
        .replace("ADDRESS", &listener.local_addr().unwrap().to_string())
        .replace("CLOSED", &closed.local_addr().unwrap().to_string())
        .replace("REFUSED", &refusal.to_string());
    let project = Directory::project(&source);
    let deployment = Directory::new();
    let mut command = tcp_command(profile, &project, &deployment);
    drop(closed);
    let mut client = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(30);
    let exchange = (|| -> std::io::Result<()> {
        let mut stream = loop {
            match listener.accept() {
                Ok((socket, _)) => break socket,
                Err(error)
                    if error.kind() == std::io::ErrorKind::WouldBlock
                        && Instant::now() < deadline
                        && client.try_wait()?.is_none() =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(error) => return Err(error),
            }
        };
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut byte = [0];
        stream.read_exact(&mut byte)?;
        if byte != [255] {
            return Err(std::io::Error::other("unexpected request"));
        }
        stream.write_all(&[0])?;
        if stream.read(&mut byte)? != 0 {
            return Err(std::io::Error::other("missing EOF"));
        }
        Ok(())
    })();
    while client.try_wait().unwrap().is_none() {
        if exchange.is_err() || Instant::now() >= deadline {
            let _ = client.kill();
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let out = client.wait_with_output().unwrap();
    assert!(exchange.is_ok(), "{exchange:?}, {out:?}");
    assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
    assert_eq!(out.stdout, b"42\n", "{out:?}");
}

#[test]
fn interpreted_tcp_client_observes_refusal_and_exchanges_binary_data() {
    check_tcp_client(None);
}

#[test]
#[ignore = "requires LLVM 19.1.7 and a supported native target"]
fn standalone_tcp_client_observes_refusal_and_exchanges_binary_data() {
    for profile in ["dev", "release"] {
        check_tcp_client(Some(profile));
    }
}

#[cfg(target_os = "linux")]
const BACKGROUND_SQLITE: &str = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::io::ReadSomeStatus;
use std::sqlite::open;
use std::sqlite::start_query_i32;
use std::sqlite::start_execute;
use std::sqlite::query_i32;
use std::sqlite::cancel;
use std::sqlite::poll;
use std::time::sleep_millis;

fn collect_result(db: &mut File) -> i32 {
    for attempt in 0..5000 {
        let result = poll(&mut *db);
        match result {
            ReadSomeStatus::Data(value) => { return value; },
            ReadSomeStatus::Eof => { return 0; },
            ReadSomeStatus::Error(code) => {
                if code != -1 { return 0 - code; }
                sleep_millis(1);
            },
        }
    }
    return -100;
}

fn run(initial: File) -> i32 {
    let mut connection = initial;
    let mut query = b"SELECT 42";
    let pending = start_query_i32(&mut connection, &query);
    match pending {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 1; },
    }
    query[7] = 57u8;
    let mut db = connection;
    let duplicate = query_i32(&mut db, &query);
    match duplicate {
        ReadSomeStatus::Data(value) => { return 2; },
        ReadSomeStatus::Eof => { return 3; },
        ReadSomeStatus::Error(code) => { if code != 21 { return 4; } },
    }
    if collect_result(&mut db) != 42 || collect_result(&mut db) != -21 { return 5; }
    let create = b"CREATE TABLE t AS SELECT 37 AS value";
    let started = start_execute(&mut db, &create);
    match started {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 6; },
    }
    if collect_result(&mut db) != 0 { return 7; }
    let work = b"WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM n) SELECT sum(x) FROM n";
    let running = start_query_i32(&mut db, &work);
    match running {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 8; },
    }
    let stop = cancel(&mut db);
    match stop {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 9; },
    }
    if collect_result(&mut db) != -9 { return 10; }
    let read = b"SELECT value + 5 FROM t";
    let last = start_query_i32(&mut db, &read);
    match last {
        FileStatus::Ok => { return collect_result(&mut db); },
        FileStatus::Error(code) => { return 11; },
    }
}

fn main() -> i32 {
    let path = b":memory:";
    let opened = open(&path);
    match opened {
        OpenResult::Opened(db) => { return run(db); },
        OpenResult::Error(code) => { return 12; },
        OpenResult::MemoryLimit => { return 13; },
        OpenResult::AllocationFailed => { return 14; },
    }
}
"#;

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires SQLite 3.31+ headers, libsqlite3.so.0 and LLVM 19.1.7"]
fn background_sqlite_preserves_inputs_and_allows_reuse_after_cancellation() {
    let check = |result: Output| {
        assert!(
            result.status.success() && result.stderr.is_empty(),
            "{result:?}"
        );
        assert_eq!(result.stdout, b"42\n", "{result:?}");
    };
    let project = Directory::project(BACKGROUND_SQLITE);
    check(project.compiler(&["run"]).output().unwrap());
    for profile in ["dev", "release"] {
        let project = Directory::project(BACKGROUND_SQLITE);
        let built = project
            .compiler(&["build", "--profile", profile])
            .env(
                "OXID_LLVM_BIN",
                std::env::var_os("OXID_TEST_LLVM_BIN").unwrap(),
            )
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let deployment = Directory::new();
        let executable = deployment.0.join("app");
        fs::copy(project.0.join(".oxid/bin/append"), &executable).unwrap();
        drop(project);
        check(
            Command::new(executable)
                .env_clear()
                .current_dir(&deployment.0)
                .output()
                .unwrap(),
        );
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
const CHILDREN: &str = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::open_read;
use std::fs::close;
use std::io::ReadSomeStatus;
use std::process::spawn;
use std::process::terminate;
use std::process::try_wait;
use std::time::sleep_millis;

fn status(child: &mut File) -> i32 {
    let result = try_wait(&mut *child);
    match result {
        ReadSomeStatus::Data(code) => { return code; },
        ReadSomeStatus::Eof => { return -1; },
        ReadSomeStatus::Error(code) => { return 0 - code; },
    }
}
fn wait(child: &mut File) -> i32 {
    for attempt in 0..5000 {
        let code = status(&mut *child);
        if code != -11 { return code; }
        sleep_millis(1);
    }
    return -100;
}
fn invalid(bytes: &[u8]) -> i32 {
    let result = spawn(&*bytes);
    match result {
        OpenResult::Opened(handle) => { return -1; },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return -2; },
        OpenResult::AllocationFailed => { return -3; },
    }
}
fn check(initial: File) -> i32 {
    let mut child = initial;
    if wait(&mut child) != 42 { return 1; }
    if status(&mut child) != 42 { return 2; }
    let done = terminate(&mut child);
    match done {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 3; },
    }
    let closed = close(&mut child);
    match closed {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 4; },
    }
    if status(&mut child) != -9 { return 5; }
    return 0;
}
fn stop(initial: File) -> i32 {
    let mut child = initial;
    if status(&mut child) != -11 { return 6; }
    let signal = terminate(&mut child);
    match signal {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return 7; },
    }
    if wait(&mut child) != 143 { return 8; }
    return 0;
}
fn drop_running(initial: File) -> i32 {
    let mut child = initial;
    let marker = b"started";
    for attempt in 0..5000 {
        let ready = open_read(&marker);
        match ready {
            OpenResult::Opened(handle) => {
                let mut ordinary = handle;
                if status(&mut ordinary) != -22 { return 9; }
                if status(&mut child) != -11 { return 10; }
                return 0;
            },
            OpenResult::Error(code) => { sleep_millis(1); },
            OpenResult::MemoryLimit => { return 11; },
            OpenResult::AllocationFailed => { return 12; },
        }
    }
    return 13;
}
fn main() -> i32 {
    let relative = b"true";
    if invalid(&relative) != 22 { return 14; }
    let missing = b"/no/such/oxid/executable";
    if invalid(&missing) != 2 { return 15; }
    let args = b"/bin/sh\0arguments.sh\0a b\0$HOME;*\0";
    let launched = spawn(&args);
    match launched {
        OpenResult::Opened(handle) => {
            let result = check(handle);
            if result != 0 { return result; }
        },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return 16; },
        OpenResult::AllocationFailed => { return 17; },
    }
    let delay = b"/bin/sleep\030";
    let sleeping = spawn(&delay);
    match sleeping {
        OpenResult::Opened(handle) => {
            let result = stop(handle);
            if result != 0 { return result; }
        },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return 18; },
        OpenResult::AllocationFailed => { return 19; },
    }
    let script = b"/bin/sh\0background.sh";
    let background = spawn(&script);
    match background {
        OpenResult::Opened(handle) => { return drop_running(handle); },
        OpenResult::Error(code) => { return code; },
        OpenResult::MemoryLimit => { return 20; },
        OpenResult::AllocationFailed => { return 21; },
    }
}
"#;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn exercise_children(root: &Path, command: &mut Command) {
    fs::write(
        root.join("arguments.sh"),
        r#"test "$#" -eq 3 && test "$1" = 'a b' && test "$2" = '$HOME;*' && test -z "$3" && exit 42
exit 20
"#,
    )
    .unwrap();
    fs::write(
        root.join("background.sh"),
        "echo $$ > pid && : > started\nexec /bin/sleep 30\n",
    )
    .unwrap();
    let result = command.current_dir(root).output().unwrap();
    assert!(
        result.status.success() && result.stderr.is_empty(),
        "{result:?}"
    );
    let pid = fs::read_to_string(root.join("pid"))
        .unwrap()
        .trim()
        .parse::<u32>()
        .unwrap();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "unreaped child {pid}"
    );
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
fn interpreted_child_lifecycle() {
    let project = Directory::with_entry(CHILDREN, "process");
    exercise_children(&project.0, &mut project.compiler(&["run"]));
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[test]
#[ignore = "requires glibc 2.34+ and LLVM 19.1.7"]
fn standalone_child_lifecycle() {
    for profile in ["dev", "release"] {
        let project = Directory::with_entry(CHILDREN, "process");
        let built = project
            .compiler(&["build", "--profile", profile])
            .env(
                "OXID_LLVM_BIN",
                std::env::var_os("OXID_TEST_LLVM_BIN").unwrap(),
            )
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        let deployment = Directory::new();
        let executable = deployment.0.join("app");
        fs::copy(project.0.join(".oxid/bin/append"), &executable).unwrap();
        drop(project);
        exercise_children(&deployment.0, Command::new(executable).env_clear());
    }
}
