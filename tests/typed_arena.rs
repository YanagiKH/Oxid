//! Check handles from a client that has access only to the public API.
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
        let root = std::env::temp_dir().join(format!(
            "oxid-arena-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let client = Self(root);
        for lib in ["arena", "core_types"] {
            let src = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("packages")
                .join(lib);
            let dst = client.0.join(lib);
            fs::create_dir_all(dst.join("src")).unwrap();
            fs::copy(src.join("oxid.toml"), dst.join("oxid.toml")).unwrap();
            for part in fs::read_dir(src.join("src")).unwrap() {
                let part = part.unwrap();
                fs::copy(part.path(), dst.join("src").join(part.file_name())).unwrap();
            }
        }
        fs::write(
            client.0.join("oxid.toml"),
            r#"[project]
name = "client"
entry = "main.ox"
edition = "typed-preview"

[dependencies]
arena = "arena"
types = "core_types"

[build]
entry-mode = "result"

[execution]
policy = "hosted"
heap-limit = 4096
"#,
        )
        .unwrap();
        client
    }

    fn invoke(&self, source: &str, args: &[&str]) -> Output {
        fs::write(self.0.join("main.ox"), source).unwrap();
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .args(args)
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
fn handles_are_opaque_and_only_the_arena_owns_storage() {
    let client = Client::new();
    for (source, error) in [
        (
            concat!(
                "use crate::arena::Handle;",
                "fn main()->i32{let h=Handle{owner:1i64,index:0,serial:1i64};return 0;}",
            ),
            "record construction uses a private field",
        ),
        (
            concat!(
                "use crate::arena::empty;",
                "fn main()->i32{let h=empty();return h.index;}",
            ),
            "field access uses a private field",
        ),
        (
            concat!(
                "use crate::arena::new;",
                "fn main()->i32{let a=new::<i32>();return a.count;}",
            ),
            "field access uses a private field",
        ),
        (
            concat!(
                "use crate::arena::new; use alloc::bytes::ByteBuf;",
                "fn main()->i32{let a=new::<ByteBuf>();return 0;}",
            ),
            "does not satisfy Copy",
        ),
        (
            concat!(
                "use crate::arena::new; use crate::arena::len;",
                "fn main()->i32{let a=new::<i32>();let moved=a;return len(&a);}",
            ),
            "E0310",
        ),
        (
            concat!(
                "use crate::arena::new; use crate::arena::clear; use crate::arena::len;",
                "fn main()->i32{let mut a=new::<i32>();let held=&a;clear(&mut a);return len(&*held);}",
            ),
            "ownership",
        ),
    ] {
        let output=client.invoke(source,&["check"]);
        assert!(!output.status.success(),"{source} {output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains(error),"{source} {output:?}");
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn recursive_tree_and_handle_lifecycle_match_native_profiles() {
    for (source, expected) in [
        (include_str!("../examples/typed-arena/src/main.ox"), "42\n"),
        (
            include_str!("../examples/typed-arena/tests/handles.ox"),
            "0\n",
        ),
    ] {
        let client = Client::new();
        let reference = client.invoke(source, &["run"]);
        assert!(
            reference.status.success() && reference.stderr.is_empty(),
            "{reference:?}"
        );
        assert_eq!(reference.stdout, expected.as_bytes());
        for profile in ["dev", "release"] {
            let build = client.invoke(source, &["build", "--profile", profile]);
            assert!(build.status.success(), "{profile} {build:?}");
            let result = Command::new(client.0.join(".oxid/bin/client"))
                .env_clear()
                .output()
                .unwrap();
            assert!(
                result.status.success() && result.stderr.is_empty(),
                "{profile} {result:?}"
            );
            assert_eq!(result.stdout, reference.stdout);
        }
    }
}
