//! Exercise boxed values through a separate client and a private working directory.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Client(PathBuf);

impl Client {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "oxid-box-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        fs::create_dir_all(path.join("boxed/src")).unwrap();
        fs::write(
            path.join("boxed/oxid.toml"),
            include_str!("../packages/boxed/oxid.toml"),
        )
        .unwrap();
        fs::write(
            path.join("boxed/src/lib.ox"),
            include_str!("../packages/boxed/src/lib.ox"),
        )
        .unwrap();
        fs::write(path.join("oxid.toml"),
            "[project]\nname=\"client\"\nedition=\"typed-preview\"\nentry=\"main.ox\"\n[dependencies]\nboxed=\"boxed\"\n[build]\nentry-mode=\"result\"\n[execution]\npolicy=\"hosted\"\nheap-limit=4096\n",
        ).unwrap();
        Self(path)
    }

    fn invoke(&self, source: &str, command: &str) -> Output {
        fs::write(self.0.join("main.ox"), source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .arg(command)
            .current_dir(&self.0)
            .env_remove("OXID_PATH")
            .output()
            .unwrap()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn box_storage_is_private_affine_and_finite() {
    let client = Client::new();
    for (body, expected) in [
        (
            "let first = into_inner(owner); return into_inner(owner);",
            "E0310",
        ),
        (
            "let Box { storage } = owner; return 0;",
            "record pattern uses a private field",
        ),
        (
            "let data = owner.storage; return 0;",
            "field access uses a private field",
        ),
        (
            "let nested = try_box(owner); return 0;",
            "owned vector elements cannot contain owned vectors",
        ),
    ] {
        let source = format!(
            r#"
use crate::boxed::Box;
use crate::boxed::BoxResult;
use crate::boxed::try_box;
use crate::boxed::into_inner;
fn main() -> i32 {{
    let result = try_box(42);
    match result {{
        BoxResult::Ready(owner) => {{ {body} }},
        BoxResult::Failed(failure) => {{ return -1; }},
    }}
}}
"#
        );
        let output = client.invoke(&source, "check");
        assert!(!output.status.success(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(expected),
            "{output:?}"
        );
    }
}

#[cfg(any(
    target_os = "linux",
    target_os = "macos",
    all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
))]
#[test]
fn boxed_files_hold_their_locks_through_moves_and_release_on_drop_or_close() {
    let client = Client::new();
    let source = r#"
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::try_open_locked;
use std::fs::close;
use crate::boxed::Box;
use crate::boxed::BoxResult;
use crate::boxed::try_box;
use crate::boxed::into_inner;

fn available() -> bool {
    let name = b"access.lock";
    let opened = try_open_locked(&name);
    match opened {
        OpenResult::Opened(file) => { return true; },
        OpenResult::Error(code) => { return false; },
        OpenResult::AllocationFailed => { return false; },
        OpenResult::MemoryLimit => { return false; },
    }
}
fn transfer(owner: Box<File>, take: bool) -> i32 {
    if available() { return 1; }
    if take {
        let mut moved = into_inner(owner);
        if available() { return 2; }
        let closed = close(&mut moved);
        match closed {
            FileStatus::Ok => { return 0; },
            FileStatus::Error(code) => { return 3; },
        }
    }
    return 0;
}
fn locked(take: bool) -> i32 {
    let name = b"access.lock";
    let opened = try_open_locked(&name);
    match opened {
        OpenResult::Opened(file) => {
            let result = try_box(file);
            match result {
                BoxResult::Ready(owner) => { return transfer(owner, take); },
                BoxResult::Failed(failure) => { return 4; },
            }
        },
        OpenResult::Error(code) => { return 5; },
        OpenResult::AllocationFailed => { return 6; },
        OpenResult::MemoryLimit => { return 7; },
    }
}
fn main() -> i32 {
    for i in 0..128 {
        let dropped = locked(false);
        if dropped != 0 { return dropped; }
        if !available() { return 8; }
        let consumed = locked(true);
        if consumed != 0 { return consumed; }
        if !available() { return 9; }
    }
    return 42;
}
"#;
    let output = client.invoke(source, "run");
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    assert_eq!(output.stdout, b"42\n");
}
