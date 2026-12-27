//! Public admission controls and explicitly serialized native-library clients.
//! The real-toolchain test compiles clients; it is never an environment-based skip.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
const PRICING: &str = include_str!("fixtures/native_library/pricing.ox.in");

struct Fixture(PathBuf);
impl Fixture {
    fn new(source: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-native-library-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::write(root.join("input.ox"), source).unwrap();
        Self(root)
    }

    fn command(&self, export: &str, directory: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command.current_dir(&self.0).stdin(Stdio::null()).args([
            "--edition=typed-preview",
            "library",
            "--export",
            export,
            "--output",
            directory,
            "input.ox",
            "--message-format=json",
        ]);
        command
    }

    fn without_tools(&self, export: &str, extra: &[&str]) -> Output {
        self.command(export, "published-v1")
            .env("OXID_LLVM_BIN", self.0.join("absent-tools"))
            .args(extra)
            .output()
            .unwrap()
    }

    fn entries(&self) -> Vec<std::ffi::OsString> {
        let mut result: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        result.sort();
        result
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        if std::thread::panicking() || std::env::var_os("OXID_TEST_KEEP_ARTIFACTS").is_some() {
            eprintln!("retained native-library fixture: {}", self.0.display());
        } else {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}

fn failure(output: Output, code: &str) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(&format!("\"code\":\"{code}\"")), "{text}");
    assert!(!text.contains("\"success\":true"), "{text}");
    text
}

#[test]
#[cfg(not(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(
        all(
            any(target_os = "linux", target_os = "macos"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
    )
)))]
fn library_command_rejects_unsupported_hosts_before_tools_and_publication() {
    let fixture = Fixture::new(PRICING);
    let text = failure(fixture.without_tools("crate::line_total", &[]), "E0700");
    assert!(
        text.contains(
            "scalar native libraries require Linux or macOS on x86_64 or ARM64, or Windows MSVC x64"
        ),
        "{text}"
    );
    assert!(!text.contains("E0701"), "{text}");
    assert_eq!(fixture.entries(), [std::ffi::OsString::from("input.ox")]);
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(
        all(
            any(target_os = "linux", target_os = "macos"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
    )
))]
const C_CLIENT: &str = include_str!("fixtures/native_library/client.c");

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(
        all(
            any(target_os = "linux", target_os = "macos"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
    )
))]
fn verify_static_clients(llvm: &std::path::Path, rustc: &std::ffi::OsStr) {
    use sha2::{Digest, Sha256};

    let (archive, clang, c_exe, rust_exe) = if cfg!(windows) {
        (
            "oxid_library.lib",
            "clang.exe",
            "c-client.exe",
            "rust-client.exe",
        )
    } else {
        ("liboxid_library.a", "clang", "c-client", "rust-client")
    };
    let successful = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{command:?}: {output:?}");
        output
    };

    for (profile, mode, fuel) in [
        ("dev", "pricing", "1000000"),
        ("release", "pricing", "1000000"),
        ("release", "fuel", "0"),
    ] {
        let fixture = Fixture::new(PRICING);
        for directory in ["static-v1", "static-repeat"] {
            successful(
                fixture
                    .command("crate::line_total", directory)
                    .env("OXID_LLVM_BIN", llvm)
                    .args(["--kind", "static", "--profile", profile, "--fuel", fuel]),
            );
        }
        let directory = fixture.0.join("static-v1");
        let archive_path = directory.join(archive);
        let library = fs::read(&archive_path).unwrap();
        assert!(library.starts_with(b"!<arch>\n"));
        assert_eq!(
            library,
            fs::read(fixture.0.join("static-repeat").join(archive)).unwrap()
        );
        let mut files: Vec<_> = fs::read_dir(&directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort_unstable();
        let mut expected = [archive, "metadata.json", "oxid_library.h"];
        expected.sort_unstable();
        assert_eq!(files, expected);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(directory.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["linkage"], "static");
        assert_eq!(metadata["profile"], profile);
        assert_eq!(
            metadata["library_sha256"],
            format!("{:x}", Sha256::digest(&library))
        );
        assert!(metadata.get("import_library_sha256").is_none());
        let refused = fixture
            .command("crate::line_total", "static-v1")
            .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
            .arg("--kind=static")
            .output()
            .unwrap();
        assert!(failure(refused, "E0701").contains("already exists"));
        assert_eq!(fs::read(&archive_path).unwrap(), library);

        fs::write(fixture.0.join("client.c"), C_CLIENT).unwrap();
        let rust_source = include_str!("fixtures/native_library/client.rs").replace(
            r#"#[link(name = "oxid_library")]"#,
            r#"#[link(name = "oxid_library", kind = "static")]"#,
        );
        fs::write(fixture.0.join("client.rs"), rust_source).unwrap();
        let mut c = Command::new(llvm.join(clang));
        c.current_dir(&fixture.0).args(["--no-default-config"]);
        if cfg!(windows) {
            c.args(["--target=x86_64-pc-windows-msvc", "-fuse-ld=lld"]);
        } else if cfg!(target_os = "linux") {
            c.arg("-pthread");
        }
        successful(
            c.args([
                "-std=c11",
                "-Wall",
                "-Wextra",
                "-Werror",
                "-I",
                "static-v1",
                "client.c",
            ])
            .arg(&archive_path)
            .args(["-o", c_exe]),
        );
        successful(Command::new(rustc).current_dir(&fixture.0).args([
            "--edition=2021",
            "client.rs",
            "-L",
            "native=static-v1",
            "-o",
            rust_exe,
        ]));
        let deployed = fixture.0.join("deployed");
        fs::create_dir(&deployed).unwrap();
        for binary in [c_exe, rust_exe] {
            fs::rename(fixture.0.join(binary), deployed.join(binary)).unwrap();
        }
        for source in ["input.ox", "client.c", "client.rs"] {
            fs::remove_file(fixture.0.join(source)).unwrap();
        }
        successful(
            Command::new(deployed.join(c_exe))
                .current_dir(&deployed)
                .arg(mode),
        );
        let rust = successful(
            Command::new(deployed.join(rust_exe))
                .current_dir(&deployed)
                .arg(mode),
        );
        assert_eq!(
            String::from_utf8(rust.stdout).unwrap().trim_end(),
            "native Rust calls passed"
        );
    }
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(
        all(
            any(target_os = "linux", target_os = "macos"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
    )
))]
fn verify_callback_clients(
    llvm: &std::path::Path,
    rustc: &std::ffi::OsStr,
    python: &std::ffi::OsStr,
) {
    let fixture = Fixture::new(
        "pub fn ratio(a:i32,b:i32)->i32{return a/b;} pub fn positive(a:i32,b:i32)->bool{return a/b>0;} pub fn answer()->i32{return 42;}
        pub fn price(index:i32)->i32{return index - 1;}
        fn lookup(index:i32)->i32{return price(index);}
        pub fn quote(items:i32,divisor:i32)->i32{
            let mut i=0;
            let mut cost=0;
            while i<items{
                cost=cost+lookup(i);
                i=i+1;
            }
            return cost/divisor;
        }
        pub fn valid()->bool{return lookup(12)>10;}",
    );
    let successful = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{command:?}: {output:?}");
    };
    for (directory, export, profile, fuel, kind) in [
        ("shared", "crate::ratio", "release", "1000000", "shared"),
        ("predicate", "crate::positive", "dev", "1000000", "shared"),
        ("exhausted", "crate::ratio", "dev", "0", "shared"),
        ("archive", "crate::ratio", "dev", "1000000", "static"),
    ] {
        successful(
            fixture
                .command(export, directory)
                .env("OXID_LLVM_BIN", llvm)
                .args([
                    "--callback",
                    "--rust",
                    "--profile",
                    profile,
                    "--fuel",
                    fuel,
                    "--kind",
                    kind,
                ]),
        );
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["symbol"], "oxid_library_visit_v1");
        assert_eq!(metadata["callback"], "void(void*,int32_t)");
        assert_eq!(
            metadata["result"],
            if directory == "predicate" {
                "bool"
            } else {
                "i32"
            }
        );
        let header = fs::read_to_string(output.join("oxid_library.h")).unwrap();
        assert!(header.contains("oxid_library_visit_v1(int32_t arg0, int32_t arg1, void (*visit)(void *context, int32_t result), void *context);"));
        assert!(!header.contains("oxid_library_call"));
    }
    for (directory, export, profile, fuel, kind) in [
        ("batch", "crate::ratio", "release", "1000000", "shared"),
        ("flags", "crate::positive", "dev", "1000000", "shared"),
        (
            "empty_args",
            "crate::answer",
            "release",
            "1000000",
            "shared",
        ),
        ("two_rows", "crate::answer", "release", "8", "shared"),
        ("one_short", "crate::answer", "dev", "7", "shared"),
        ("before_division", "crate::ratio", "release", "18", "shared"),
        ("before_return", "crate::ratio", "dev", "19", "shared"),
        ("two_divisions", "crate::ratio", "release", "20", "shared"),
        ("limited", "crate::ratio", "dev", "12", "shared"),
        ("batch_archive", "crate::ratio", "dev", "1000000", "static"),
    ] {
        successful(
            fixture
                .command(export, directory)
                .env("OXID_LLVM_BIN", llvm)
                .args([
                    "--batch",
                    "--rust",
                    "--profile",
                    profile,
                    "--fuel",
                    fuel,
                    "--kind",
                    kind,
                ]),
        );
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["symbol"], "oxid_library_batch_v1");
        assert_eq!(metadata["finish"], "void(void*,int32_t,uint64_t)");
        let header = fs::read_to_string(output.join("oxid_library.h")).unwrap();
        assert!(header.contains("int32_t oxid_library_batch_v1("));
        assert!(!header.contains("oxid_library_call"));
    }
    for (directory, export, kind, fuel, profile) in [
        ("owned", "crate::ratio", "shared", "1000000", "release"),
        ("owned_archive", "crate::ratio", "static", "1000000", "dev"),
        ("owned_flags", "crate::positive", "shared", "1000000", "dev"),
        (
            "owned_constant",
            "crate::answer",
            "shared",
            "1000000",
            "release",
        ),
        ("owned_limited", "crate::ratio", "shared", "0", "dev"),
    ] {
        successful(
            fixture
                .command(export, directory)
                .env("OXID_LLVM_BIN", llvm)
                .args([
                    "--owned-batch",
                    "--rust",
                    "--kind",
                    kind,
                    "--fuel",
                    fuel,
                    "--profile",
                    profile,
                ]),
        );
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["symbol"], "oxid_library_owned_batch_v1");
        assert_eq!(metadata["release"], "oxid_library_release_v1");
        assert_eq!(metadata["statuses"]["allocation_failed"], 5);
        let header = fs::read_to_string(output.join("oxid_library.h")).unwrap();
        assert!(header.contains("int32_t oxid_library_owned_batch_v1("));
        assert!(header.contains("int32_t oxid_library_release_v1("));
        assert!(!header.contains("int32_t oxid_library_batch_v1("));
    }
    for (directory, export, kind) in [
        ("direct", "crate::ratio", "static"),
        ("direct_bool", "crate::positive", "shared"),
        ("constant", "crate::answer", "static"),
    ] {
        successful(
            fixture
                .command(export, directory)
                .env("OXID_LLVM_BIN", llvm)
                .args(["--rust", "--kind", kind]),
        );
    }
    for (directory, export, profile, fuel, kind) in [
        ("host", "crate::quote", "release", "1000000", "shared"),
        ("host_flag", "crate::valid", "dev", "1000000", "shared"),
        ("host_limited", "crate::quote", "dev", "0", "shared"),
        ("host_archive", "crate::quote", "dev", "1000000", "static"),
    ] {
        successful(
            fixture
                .command(export, directory)
                .env("OXID_LLVM_BIN", llvm)
                .args([
                    "--host-function=crate::price",
                    "--rust",
                    "--profile",
                    profile,
                    "--fuel",
                    fuel,
                    "--kind",
                    kind,
                ]),
        );
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["symbol"], "oxid_library_host_v1");
        assert_eq!(metadata["host_function"], "crate::price");
        assert_eq!(metadata["callback"], "int32_t(void*,int32_t,int32_t*)");
        assert_eq!(metadata["statuses"]["host_failed"], 5);
        assert_eq!(
            metadata["result"],
            if directory == "host_flag" {
                "bool"
            } else {
                "i32"
            }
        );
        let header = fs::read_to_string(output.join("oxid_library.h")).unwrap();
        assert!(header.contains("int32_t (*host)(void *context, int32_t input, int32_t *result)"));
        assert!(!header.contains("oxid_library_call"));
    }
    fs::write(
        fixture.0.join("host.c"),
        include_str!("fixtures/native_library/host.c"),
    )
    .unwrap();
    let rpath = if cfg!(target_os = "macos") {
        "-Wl,-rpath,@loader_path"
    } else {
        "-Wl,-rpath,$ORIGIN"
    };
    for (directory, checks) in [
        (
            "host",
            r#"
            let mut seen=Vec::new();
            assert_eq!(lib.call_with([4,1], |x| {seen.push(x); Some(x*3+7)}),Ok(46));
            assert_eq!(seen, [0,1,2,3]);
            assert_eq!(lib.call_with([4,1], |x| (x!=1).then_some(x)),Err(5));
            assert_eq!(lib.call_with([2,1], |_| Some(i32::MAX)),Err(1));
            assert_eq!(lib.call_with([2,0], Some),Err(2));
            let panic = std::panic::catch_unwind(||lib.call_with([5,1], |x| {
                if x==2 {panic!("callback panic")}
                Some(x)
            }));
            assert_eq!(panic.unwrap_err().downcast_ref::<&str>(),Some(&"callback panic"));
            assert_eq!(lib.call_with([3,1],|x|lib.call_with([x,1], Some).ok()),Ok(1));
            std::thread::scope(|scope| {
                for n in 0..8 {
                    scope.spawn(move || {
                        for _ in 0..100 {
                            assert_eq!(lib.call_with([5,1], |i|Some(n+i)),Ok(5*n+10));
                        }
                    });
                }
            });
        "#,
        ),
        (
            "host_archive",
            r#"assert_eq!(lib.call_with([3,2],|x|Some(x+3)),Ok(6));"#,
        ),
        (
            "host_flag",
            r#"
            assert_eq!(lib.call_with([],Some),Ok(true));
            assert_eq!(lib.call_with([],|_|Some(9)),Ok(false));
        "#,
        ),
        (
            "host_limited",
            r#"assert_eq!(lib.call_with([2,1],|_|panic!()),Err(3));"#,
        ),
        (
            "owned",
            r#"
            assert!(lib.owned_batch(&[]).unwrap().is_empty());
            assert_eq!(lib.owned_batch(&[[4,2],[1,0]]).unwrap_err(), 2);
            assert_eq!(lib.owned_batch(&[[i32::MIN,-1]]).unwrap_err(), 1);
            let workers: Vec<_> = (1..=4).map(|n| std::thread::spawn(move || {
                let rows = vec![[6*n,2]; 100];
                lib.owned_batch(&rows).unwrap()
            })).collect();
            for (index, worker) in workers.into_iter().enumerate() {
                let result = worker.join().unwrap();
                assert_eq!(&*result, &[3*(index as i32+1);100]);
            }
            "#,
        ),
        (
            "owned_archive",
            "assert_eq!(&*lib.owned_batch(&[[10,2],[-7,3]]).unwrap(), &[5,-2]);",
        ),
        (
            "owned_flags",
            "assert_eq!(&*lib.owned_batch(&[[8,2],[8,-2]]).unwrap(), &[1,0]);",
        ),
        (
            "owned_constant",
            "assert_eq!(&*lib.owned_batch(&[[],[]]).unwrap(), &[42,42]);",
        ),
        (
            "owned_limited",
            "assert_eq!(lib.owned_batch(&[[4,2]]).unwrap_err(), 3);",
        ),
        (
            "direct",
            r#"
            assert_eq!(lib.call([7,2]), Ok(3));
            assert_eq!(lib.call([i32::MIN,-1]), Err(1));
            assert_eq!(lib.call([7,0]), Err(2));
        "#,
        ),
        (
            "direct_bool",
            r#"
            assert_eq!(lib.call([7,2]), Ok(true));
            assert_eq!(lib.call([-7,2]), Ok(false));
            assert_eq!(lib.call([7,0]), Err(2));
        "#,
        ),
        ("constant", "assert_eq!(lib.call([]), Ok(42));"),
        (
            "shared",
            r#"
            let mut seen = Vec::new();
            lib.visit([6,2], |value| {
                lib.visit([value,1], |x| seen.push(x)).unwrap();
            }).unwrap();
            assert_eq!(seen, [3]);
            let weak;
            let owned = std::rc::Rc::new(1);
            weak = std::rc::Rc::downgrade(&owned);
            assert_eq!(lib.visit([8,0], move |_| { drop(owned); panic!() }), Err(2));
            assert!(weak.upgrade().is_none());
            let panic = std::panic::catch_unwind(|| lib.visit([8,1], |_| panic!("inside Rust")));
            assert_eq!(panic.unwrap_err().downcast_ref::<&str>(), Some(&"inside Rust"));
            lib.visit([6,2], |x| assert_eq!(x, 3)).unwrap();
        "#,
        ),
        (
            "predicate",
            "lib.visit([-7,2], |value: bool| assert!(!value)).unwrap();",
        ),
        (
            "exhausted",
            "assert_eq!(lib.visit([2,1], |_| panic!()), Err(3));",
        ),
        (
            "empty_args",
            r#"
            let mut out = [0;3];
            lib.batch(&[[],[],[]], &mut out).unwrap();
            assert_eq!(out, [42;3]);
        "#,
        ),
        (
            "flags",
            r#"
            let mut out = [0;2];
            lib.batch(&[[6,2],[-6,2]], &mut out).unwrap();
            assert_eq!(out, [1,0]);
        "#,
        ),
        (
            "two_rows",
            r#"
            let mut out = [-1;3];
            lib.batch(&[[],[]], &mut out[..2]).unwrap();
            assert_eq!(out, [42,42,-1]);
            out.fill(-1);
            let err = lib.batch(&[[],[],[]], &mut out).unwrap_err();
            assert_eq!((err.status,err.completed), (3,2));
            assert_eq!(out, [42,42,-1]);
        "#,
        ),
        (
            "one_short",
            r#"
            let mut out = [-1;2];
            lib.batch(&[[]], &mut out[..1]).unwrap();
            out.fill(-1);
            let err = lib.batch(&[[],[]], &mut out).unwrap_err();
            assert_eq!((err.status,err.completed), (3,1));
            assert_eq!(out, [42,-1]);
        "#,
        ),
        // Each ratio costs ten units. The second division needs unit 19
        // and publishing a successful result requires the return at 20.
        (
            "before_division",
            r#"
            let mut out = [-1;2];
            let err = lib.batch(&[[18,3],[9,0]], &mut out).unwrap_err();
            assert_eq!((err.status,err.completed), (3,1));
            assert_eq!(out, [6,-1]);
        "#,
        ),
        (
            "before_return",
            r#"
            for (args,status) in [([9,0],2),([i32::MIN,-1],1),([9,3],3)] {
                let mut out = [-1;2];
                let err = lib.batch(&[[18,3],args], &mut out).unwrap_err();
                assert_eq!((err.status,err.completed), (status,1));
                assert_eq!(out, [6,-1]);
            }
        "#,
        ),
        (
            "two_divisions",
            r#"
            let mut out = [-1;2];
            lib.batch(&[[18,3],[9,3]], &mut out).unwrap();
            assert_eq!(out, [6,3]);
            for (args,status) in [([9,0],2),([i32::MIN,-1],1)] {
                let mut out = [-1;2];
                let err = lib.batch(&[[18,3],args], &mut out).unwrap_err();
                assert_eq!((err.status,err.completed), (status,1));
                assert_eq!(out, [6,-1]);
            }
        "#,
        ),
        (
            "batch_archive",
            r#"
            lib.batch(&[], &mut []).unwrap();
            std::thread::scope(|s| {
                for n in 1..=8 {
                    s.spawn(move || {
                        for _ in 0..100 {
                            let mut out = [-1;3];
                            let err = lib.batch(&[[n,1],[2,0],[3,1]], &mut out).unwrap_err();
                            assert_eq!((err.status,err.completed), (2,1));
                            assert_eq!(out, [n,-1,-1]);
                            let err = lib.batch(&[[1,2]], &mut out).unwrap_err();
                            assert_eq!((err.status,err.completed), (4,0));
                            assert_eq!(out, [n,-1,-1]);
                        }
                    });
                }
            });
        "#,
        ),
    ] {
        use sha2::{Digest, Sha256};
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        let module = fs::read(output.join("oxid_library.rs")).unwrap();
        assert_eq!(
            metadata["rust_sha256"],
            format!("{:x}", Sha256::digest(&module))
        );
        fs::write(output.join("bindings.rs"),format!(
            "mod oxid_library;\nfn main() {{\nlet lib = unsafe {{ oxid_library::Library::linked() }};\n{checks}\n}}"
        )).unwrap();
        let exe = output.join(if cfg!(windows) {
            "bindings.exe"
        } else {
            "bindings"
        });
        let mut build = Command::new(rustc);
        build.current_dir(&output).args([
            "--edition=2021",
            "-Dwarnings",
            "bindings.rs",
            "-L",
            "native=.",
        ]);
        if !cfg!(windows) {
            build.arg("-C").arg(format!("link-arg={rpath}"));
        }
        successful(build.arg("-o").arg(&exe));
        successful(Command::new(exe).current_dir(&output));
    }
    fs::write(
        fixture.0.join("owned.c"),
        include_str!("fixtures/native_library/owned.c"),
    )
    .unwrap();
    fs::write(
        fixture.0.join("batch.c"),
        include_str!("fixtures/native_library/batch.c"),
    )
    .unwrap();
    fs::write(
        fixture.0.join("batch.rs"),
        include_str!("fixtures/native_library/batch.rs"),
    )
    .unwrap();
    fs::remove_file(fixture.0.join("input.ox")).unwrap();
    fs::write(
        fixture.0.join("visit.c"),
        r#"
#include "oxid_library.h"
#include <assert.h>
#include <stddef.h>
struct state { int calls; int32_t value; };
static void record(void *context, int32_t result) {
    struct state *s = context;
    s->calls++;
    s->value = result;
}
static void nested(void *context, int32_t result) {
    assert(oxid_library_visit_v1(result, -2, record, context) == OXID_LIBRARY_OK);
}
int main(void) {
    struct state s = {0, 71};
    assert(oxid_library_visit_v1(1, 0, NULL, &s) == OXID_LIBRARY_INVALID_OUTPUT);
    assert(oxid_library_visit_v1(1, 0, record, &s) == OXID_LIBRARY_DIVISION_BY_ZERO);
    assert(oxid_library_visit_v1(INT32_MIN, -1, record, &s) == OXID_LIBRARY_OVERFLOW);
    assert(s.calls == 0 && s.value == 71);
    assert(oxid_library_visit_v1(21, 2, nested, &s) == OXID_LIBRARY_OK);
    assert(s.calls == 1 && s.value == -5);
    return 0;
}
"#,
    )
    .unwrap();
    let clang = if cfg!(windows) { "clang.exe" } else { "clang" };
    for (directory, source, archive) in [
        ("host", "host.c", false),
        ("host_archive", "host.c", true),
        ("shared", "visit.c", false),
        ("archive", "visit.c", true),
        ("batch", "batch.c", false),
        ("batch_archive", "batch.c", true),
        ("owned", "owned.c", false),
        ("owned_archive", "owned.c", true),
    ] {
        let dest = fixture.0.join(directory);
        let exe = dest.join(if cfg!(windows) {
            "client.exe"
        } else {
            "client"
        });
        let mut cc = Command::new(llvm.join(clang));
        cc.current_dir(&fixture.0).args([
            "--no-default-config",
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-I",
            directory,
            source,
        ]);
        if cfg!(windows) {
            cc.args(["--target=x86_64-pc-windows-msvc", "-fuse-ld=lld"])
                .arg(dest.join("oxid_library.lib"));
        } else if archive {
            cc.arg(dest.join("liboxid_library.a"));
        } else {
            cc.args(["-L", directory, "-loxid_library", rpath]);
        }
        successful(cc.arg("-o").arg(&exe));
        successful(Command::new(exe).current_dir(&dest));
    }
    fs::write(fixture.0.join("visit.rs"), r#"
use std::ffi::c_void;
#[link(name = "oxid_library")]
unsafe extern "C" {
    fn oxid_library_visit_v1(a:i32, b:i32, visit: extern "C" fn(*mut c_void, i32), context:*mut c_void) -> i32;
}
extern "C" fn record(context:*mut c_void, value:i32) {
    let state = unsafe { &mut *context.cast::<(i32,i32)>() };
    state.0 += 1;
    state.1 = value;
}
fn main() {
    let workers: Vec<_> = (1..=8).map(|i| std::thread::spawn(move || {
        for n in 1..=100 {
            let mut state = Box::new((0i32, 0i32));
            let context = std::ptr::from_mut(&mut *state).cast();
            assert_eq!(unsafe { oxid_library_visit_v1(i*n, 0, record, context) }, 2);
            assert_eq!(unsafe { oxid_library_visit_v1(i*n, -1, record, context) }, 0);
            assert_eq!(*state, (1, -i*n));
        }
    })).collect();
    for worker in workers { worker.join().unwrap(); }
}
"#).unwrap();
    for (directory, source, search) in [
        ("shared", "visit.rs", "native=shared"),
        ("batch", "batch.rs", "native=batch"),
    ] {
        let exe = fixture.0.join(directory).join(if cfg!(windows) {
            "rust-client.exe"
        } else {
            "rust-client"
        });
        let mut build = Command::new(rustc);
        build
            .current_dir(&fixture.0)
            .args(["--edition=2021", source, "-L", search]);
        if !cfg!(windows) {
            build.arg("-C").arg(format!("link-arg={rpath}"));
        }
        successful(build.arg("-o").arg(&exe));
        successful(Command::new(exe).current_dir(&fixture.0));
    }
    let shared = if cfg!(windows) {
        "oxid_library.dll"
    } else if cfg!(target_os = "macos") {
        "liboxid_library.dylib"
    } else {
        "liboxid_library.so"
    };
    successful(Command::new(python).current_dir(&fixture.0).args([
        "-I",
        "-B",
        "-c",
        include_str!("fixtures/native_library/host.py"),
        shared,
    ]));
    successful(Command::new(python).current_dir(&fixture.0).args(["-I","-B","-c",r#"
import ctypes as c
import sys, threading
from pathlib import Path
Visitor = c.CFUNCTYPE(None, c.c_void_p, c.c_int32)
seen = []
@Visitor
def record(context, value):
    seen.append((context, value, threading.get_ident()))
for name in ('shared','predicate','exhausted'):
    lib = c.CDLL(str((Path(name) / sys.argv[1]).resolve()))
    assert not hasattr(lib, 'oxid_library_call_v1')
    visit = lib.oxid_library_visit_v1
    visit.argtypes = [c.c_int32, c.c_int32, Visitor, c.c_void_p]
    visit.restype = c.c_int32
    seen.clear()
    assert visit(14, 2, Visitor(), None) == 4
    if name == 'exhausted':
        assert visit(14, 2, record, None) == 3 and not seen
        continue
    assert visit(14, 0, record, None) == 2 and not seen
    value = c.c_int32(73)
    assert visit(14, 2, record, c.byref(value)) == 0
    assert visit(14, -2, record, None) == 0
    a, b = (1, 0) if name == 'predicate' else (7, -7)
    assert seen == [(c.addressof(value), a, threading.get_ident()), (None, b, threading.get_ident())]
"#,shared]));
    successful(Command::new(python).current_dir(&fixture.0).args([
        "-I",
        "-B",
        "-c",
        include_str!("fixtures/native_library/batch.py"),
        shared,
    ]));
    successful(Command::new(python).current_dir(&fixture.0).args([
        "-I",
        "-B",
        "-c",
        include_str!("fixtures/native_library/owned.py"),
        shared,
    ]));
}

#[cfg(all(
    target_pointer_width = "64",
    target_endian = "little",
    any(
        all(
            any(target_os = "linux", target_os = "macos"),
            any(target_arch = "x86_64", target_arch = "aarch64")
        ),
        all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
    )
))]
fn verify_bool_clients(llvm: &std::path::Path, rustc: &std::ffi::OsStr, python: &std::ffi::OsStr) {
    let fixture = Fixture::new(
        "fn positive(value:i32)->bool{return value>0;}\npub fn eligible(a:i32,b:i32)->bool{return positive((a+1)/b);}",
    );
    let successful = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{command:?}: {output:?}");
    };
    for (directory, kind, profile, fuel) in [
        ("shared-dev", "shared", "dev", "1000000"),
        ("shared-release", "shared", "release", "1000000"),
        ("shared-exhausted", "shared", "release", "0"),
        ("static-release", "static", "release", "1000000"),
    ] {
        successful(
            fixture
                .command("crate::eligible", directory)
                .env("OXID_LLVM_BIN", llvm)
                .args(["--kind", kind, "--profile", profile, "--fuel", fuel]),
        );
        let output = fixture.0.join(directory);
        let metadata: serde_json::Value =
            serde_json::from_slice(&fs::read(output.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["abi_version"], 1);
        assert_eq!(metadata["parameters"], serde_json::json!(["i32", "i32"]));
        assert_eq!(metadata["result"], "bool");
        assert_eq!(metadata["symbol"], "oxid_library_call_bool_v1");
        let header = fs::read_to_string(output.join("oxid_library.h")).unwrap();
        assert!(header.contains(
            "int32_t oxid_library_call_bool_v1(int32_t arg0, int32_t arg1, uint8_t *out);"
        ));
        assert!(!header.contains("oxid_library_call_v1"));
    }
    fs::remove_file(fixture.0.join("input.ox")).unwrap();
    let archive = if cfg!(windows) {
        "oxid_library.lib"
    } else {
        "liboxid_library.a"
    };
    let clang = if cfg!(windows) { "clang.exe" } else { "clang" };
    let c_exe = if cfg!(windows) {
        "bool-c.exe"
    } else {
        "bool-c"
    };
    let rust_exe = if cfg!(windows) {
        "bool-rust.exe"
    } else {
        "bool-rust"
    };
    fs::write(
        fixture.0.join("bool.c"),
        r#"
#include "oxid_library.h"
#include <assert.h>
int main(void) {
    _Alignas(4) uint8_t bytes[4] = {61, 87, 43, 22};
    assert(oxid_library_abi_version() == 1);
    assert(oxid_library_call_bool_v1(3, 2, &bytes[1]) == OXID_LIBRARY_OK && bytes[1] == 1);
    assert(oxid_library_call_bool_v1(-5, 1, &bytes[1]) == OXID_LIBRARY_OK && bytes[1] == 0);
    assert(oxid_library_call_bool_v1(INT32_MAX, 1, &bytes[1]) == OXID_LIBRARY_OVERFLOW);
    assert(oxid_library_call_bool_v1(0, 0, &bytes[1]) == OXID_LIBRARY_DIVISION_BY_ZERO);
    assert(oxid_library_call_bool_v1(0, 0, 0) == OXID_LIBRARY_INVALID_OUTPUT);
    assert(bytes[0] == 61 && bytes[1] == 0 && bytes[2] == 43 && bytes[3] == 22);
    return 0;
}
"#,
    )
    .unwrap();
    let mut cc = Command::new(llvm.join(clang));
    cc.current_dir(&fixture.0).arg("--no-default-config");
    if cfg!(windows) {
        cc.args(["--target=x86_64-pc-windows-msvc", "-fuse-ld=lld"]);
    }
    successful(
        cc.args([
            "-std=c11",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-I",
            "static-release",
            "bool.c",
        ])
        .arg(fixture.0.join("static-release").join(archive))
        .args(["-o", c_exe]),
    );
    fs::write(
        fixture.0.join("bool.rs"),
        r#"
#[link(name = "oxid_library", kind = "static")]
unsafe extern "C" {
    fn oxid_library_call_bool_v1(a: i32, b: i32, out: *mut u8) -> i32;
}
fn main() {
    let mut output = 99;
    assert_eq!(unsafe { oxid_library_call_bool_v1(-5, 0, &mut output) }, 2);
    assert_eq!(output, 99);
    assert_eq!(unsafe { oxid_library_call_bool_v1(3, 2, &mut output) }, 0);
    assert_eq!(output, 1);
    assert_eq!(unsafe { oxid_library_call_bool_v1(3, -2, &mut output) }, 0);
    assert_eq!(output, 0);
}
"#,
    )
    .unwrap();
    successful(Command::new(rustc).current_dir(&fixture.0).args([
        "--edition=2021",
        "bool.rs",
        "-L",
        "native=static-release",
        "-o",
        rust_exe,
    ]));
    for binary in [c_exe, rust_exe] {
        successful(Command::new(fixture.0.join(binary)).current_dir(&fixture.0));
    }
    let shared = if cfg!(windows) {
        "oxid_library.dll"
    } else if cfg!(target_os = "macos") {
        "liboxid_library.dylib"
    } else {
        "liboxid_library.so"
    };
    successful(Command::new(python).current_dir(&fixture.0).args([
        "-I",
        "-B",
        "-c",
        r#"
import ctypes as c
from pathlib import Path
import sys
for bundle in ('shared-dev', 'shared-release', 'shared-exhausted'):
    library = c.CDLL(str((Path(bundle) / sys.argv[1]).resolve()))
    assert not hasattr(library, 'oxid_library_call_v1')
    call = library.oxid_library_call_bool_v1
    call.argtypes = [c.c_int32, c.c_int32, c.POINTER(c.c_uint8)]
    call.restype = c.c_int32
    value = c.c_uint8(73)
    assert call(3, 2, None) == 4
    if bundle == 'shared-exhausted':
        assert call(3, 2, c.byref(value)) == 3 and value.value == 73
    else:
        assert call(2**31 - 1, 2, c.byref(value)) == 1 and value.value == 73
        assert call(3, 0, c.byref(value)) == 2 and value.value == 73
        assert call(3, 2, c.byref(value)) == 0 and value.value == 1
        assert call(3, -2, c.byref(value)) == 0 and value.value == 0
"#,
        shared,
    ]));
}

#[cfg(all(
    target_os = "macos",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
#[ignore = "requires the macOS SDK, LLVM 19.1.7, rustc and Python"]
fn actual_macos_library_is_called_by_c_rust_and_python() {
    use sha2::{Digest, Sha256};

    const LIBRARY: &str = "liboxid_library.dylib";
    const RPATH: &str = "-Wl,-rpath,@loader_path/published-v1";
    let llvm = PathBuf::from(std::env::var_os("OXID_LLVM_BIN").unwrap());
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let python = std::env::var_os("OXID_TEST_PYTHON").unwrap_or_else(|| "python3".into());
    verify_static_clients(&llvm, &rustc);
    verify_bool_clients(&llvm, &rustc, &python);
    verify_callback_clients(&llvm, &rustc, &python);
    projects::verify(&llvm, &python);
    let successful = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{command:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    for profile in ["dev", "release"] {
        for (fuel, mode) in [("1000000", "pricing"), ("0", "fuel")] {
            let fixture = Fixture::new(PRICING);
            let directory = fixture.0.join("published-v1");
            let summary = successful(fixture.command("crate::line_total", "published-v1").args([
                "--profile",
                profile,
                "--fuel",
                fuel,
            ]));
            assert!(summary.contains("\"success\":true"));
            let expected_files = [LIBRARY, "metadata.json", "oxid_library.h"];
            let mut files: Vec<_> = fs::read_dir(&directory)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            files.sort();
            assert_eq!(files, expected_files.map(std::ffi::OsString::from));
            let library_path = directory.join(LIBRARY);
            let library = fs::read(&library_path).unwrap();
            let metadata: serde_json::Value =
                serde_json::from_slice(&fs::read(directory.join("metadata.json")).unwrap())
                    .unwrap();
            assert_eq!(
                metadata["library_sha256"],
                format!("{:x}", Sha256::digest(&library))
            );
            assert_eq!(metadata["profile"], profile);
            assert_eq!(metadata["fuel"], fuel.parse::<u64>().unwrap());
            let symbols = successful(
                Command::new("/usr/bin/nm")
                    .args(["-gUj"])
                    .arg(&library_path),
            );
            let mut names: Vec<_> = symbols.lines().collect();
            names.sort_unstable();
            assert_eq!(
                names,
                ["_oxid_library_abi_version", "_oxid_library_call_v1"]
            );
            let imports = successful(Command::new("/usr/bin/nm").arg("-u").arg(&library_path));
            assert!(imports.trim().is_empty(), "{imports}");
            let dependencies = successful(Command::new("otool").arg("-L").arg(&library_path));
            let names: Vec<_> = dependencies.lines().skip(1).map(str::trim).collect();
            assert_eq!(names.len(), 1, "{dependencies}");
            assert!(names[0].starts_with("@rpath/liboxid_library.dylib ("));

            let repeated = fixture.without_tools("crate::line_total", &[]);
            assert!(failure(repeated, "E0701").contains("already exists"));
            assert_eq!(fs::read(&library_path).unwrap(), library);

            fs::write(fixture.0.join("client.c"), C_CLIENT).unwrap();
            fs::write(
                fixture.0.join("client.rs"),
                include_bytes!("fixtures/native_library/client.rs"),
            )
            .unwrap();
            fs::write(
                fixture.0.join("client.py"),
                include_bytes!("native_library_python.py"),
            )
            .unwrap();
            successful(
                Command::new(llvm.join("clang"))
                    .current_dir(&fixture.0)
                    .args([
                        "--no-default-config",
                        "-std=c11",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-I",
                        "published-v1",
                        "client.c",
                        "-L",
                        "published-v1",
                        "-loxid_library",
                        RPATH,
                        "-o",
                        "c-client",
                    ]),
            );
            successful(Command::new(&rustc).current_dir(&fixture.0).args([
                "--edition=2021",
                "client.rs",
                "-L",
                "native=published-v1",
                "-C",
                &format!("link-arg={RPATH}"),
                "-o",
                "rust-client",
            ]));
            let deployed = fixture.0.join("deployed");
            fs::create_dir(&deployed).unwrap();
            for entry in ["published-v1", "c-client", "rust-client", "client.py"] {
                fs::rename(fixture.0.join(entry), deployed.join(entry)).unwrap();
            }
            fs::remove_file(fixture.0.join("input.ox")).unwrap();
            successful(
                Command::new(deployed.join("c-client"))
                    .current_dir(&deployed)
                    .arg(mode),
            );
            assert_eq!(
                successful(
                    Command::new(deployed.join("rust-client"))
                        .current_dir(&deployed)
                        .arg(mode)
                ),
                "native Rust calls passed\n"
            );
            assert_eq!(
                successful(
                    Command::new(&python)
                        .current_dir(&deployed)
                        .args(["client.py", "published-v1/liboxid_library.dylib", mode])
                        .env_remove("PYTHONOPTIMIZE")
                ),
                "native Python calls passed\n"
            );
            assert_eq!(
                fs::read(deployed.join("published-v1").join(LIBRARY)).unwrap(),
                library
            );
        }
    }
}

#[cfg(all(target_os = "windows", target_env = "msvc", target_arch = "x86_64"))]
#[test]
#[ignore = "requires MSVC x64 with LLVM 19.1.7, rustc and Python"]
fn actual_windows_library_is_called_by_c_rust_and_python() {
    use sha2::{Digest, Sha256};

    let llvm = PathBuf::from(std::env::var_os("OXID_LLVM_BIN").unwrap());
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let python = std::env::var_os("OXID_TEST_PYTHON").unwrap_or_else(|| "python".into());
    verify_static_clients(&llvm, &rustc);
    verify_bool_clients(&llvm, &rustc, &python);
    verify_callback_clients(&llvm, &rustc, &python);
    projects::verify(&llvm, &python);
    let successful = |command: &mut Command| {
        let output = command.output().unwrap();
        assert!(output.status.success(), "{command:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    for profile in ["dev", "release"] {
        for (fuel, mode) in [("1000000", "pricing"), ("0", "fuel")] {
            let fixture = Fixture::new(PRICING);
            let directory = fixture.0.join("published-v1");
            assert!(
                successful(fixture.command("crate::line_total", "published-v1").args([
                    "--profile",
                    profile,
                    "--fuel",
                    fuel,
                ]))
                .contains("\"success\":true")
            );
            let mut files: Vec<_> = fs::read_dir(&directory)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            files.sort();
            assert_eq!(
                files,
                [
                    "metadata.json",
                    "oxid_library.dll",
                    "oxid_library.h",
                    "oxid_library.lib"
                ]
                .map(std::ffi::OsString::from)
            );
            let metadata: serde_json::Value =
                serde_json::from_slice(&fs::read(directory.join("metadata.json")).unwrap())
                    .unwrap();
            assert_eq!(metadata["target"], "x86_64-pc-windows-msvc");
            assert_eq!(metadata["profile"], profile);
            assert_eq!(metadata["fuel"], fuel.parse::<u64>().unwrap());
            for (field, name) in [
                ("library_sha256", "oxid_library.dll"),
                ("import_library_sha256", "oxid_library.lib"),
                ("header_sha256", "oxid_library.h"),
            ] {
                assert_eq!(
                    metadata[field],
                    format!(
                        "{:x}",
                        Sha256::digest(fs::read(directory.join(name)).unwrap())
                    )
                );
            }
            let library = fs::read(directory.join("oxid_library.dll")).unwrap();
            let symbols = successful(
                Command::new(llvm.join("llvm-readobj.exe"))
                    .arg("--coff-exports")
                    .arg(directory.join("oxid_library.dll")),
            );
            let mut names: Vec<_> = symbols
                .lines()
                .filter_map(|line| line.trim().strip_prefix("Name: "))
                .collect();
            names.sort_unstable();
            assert_eq!(names, ["oxid_library_abi_version", "oxid_library_call_v1"]);
            assert!(
                failure(fixture.without_tools("crate::line_total", &[]), "E0701")
                    .contains("already exists")
            );
            assert_eq!(
                fs::read(directory.join("oxid_library.dll")).unwrap(),
                library
            );

            fs::write(fixture.0.join("client.c"), C_CLIENT).unwrap();
            fs::write(
                fixture.0.join("client.rs"),
                include_bytes!("fixtures/native_library/client.rs"),
            )
            .unwrap();
            fs::write(
                fixture.0.join("client.py"),
                include_bytes!("native_library_python.py"),
            )
            .unwrap();
            successful(
                Command::new(llvm.join("clang.exe"))
                    .current_dir(&fixture.0)
                    .args([
                        "--no-default-config",
                        "--target=x86_64-pc-windows-msvc",
                        "-fuse-ld=lld",
                        "-std=c11",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-I",
                        "published-v1",
                        "client.c",
                        "published-v1/oxid_library.lib",
                        "-o",
                        "published-v1/c-client.exe",
                    ]),
            );
            successful(Command::new(&rustc).current_dir(&fixture.0).args([
                "--edition=2021",
                "client.rs",
                "-L",
                "native=published-v1",
                "-o",
                "published-v1/rust-client.exe",
            ]));
            let deployed = fixture.0.join("deployed");
            fs::rename(directory, &deployed).unwrap();
            fs::rename(fixture.0.join("client.py"), deployed.join("client.py")).unwrap();
            for source in ["input.ox", "client.c", "client.rs"] {
                fs::remove_file(fixture.0.join(source)).unwrap();
            }
            successful(
                Command::new(deployed.join("c-client.exe"))
                    .current_dir(&deployed)
                    .arg(mode),
            );
            assert_eq!(
                successful(
                    Command::new(deployed.join("rust-client.exe"))
                        .current_dir(&deployed)
                        .arg(mode)
                )
                .trim_end(),
                "native Rust calls passed"
            );
            assert_eq!(
                successful(
                    Command::new(&python)
                        .current_dir(&deployed)
                        .args(["client.py", "oxid_library.dll", mode])
                        .env_remove("PYTHONOPTIMIZE")
                )
                .trim_end(),
                "native Python calls passed"
            );
            assert_eq!(
                fs::read(deployed.join("oxid_library.dll")).unwrap(),
                library
            );
        }
    }
}

#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod linux {
    use super::*;
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::path::Path;

    fn hash(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    #[test]
    fn public_export_identity_and_supported_signature_are_required_before_tools() {
        for (source, export) in [
            (
                "fn line_total(value:i32)->i32{return value;}",
                "crate::line_total",
            ),
            (
                "pub fn line_total(value:i32)->i32{return value;}",
                "crate::missing",
            ),
            (
                "pub fn line_total(value:bool)->i32{if value{return 1;}return 0;}",
                "crate::line_total",
            ),
            (
                "pub fn line_total(value:i32)->(){return ();}",
                "crate::line_total",
            ),
        ] {
            let fixture = Fixture::new(source);
            let before = fixture.entries();
            let text = failure(fixture.without_tools(export, &[]), "E0700");
            assert!(!text.contains("E0701"), "{text}");
            assert_eq!(fixture.entries(), before);
        }
    }

    #[test]
    fn host_functions_require_a_distinct_public_reachable_i32_mapping() {
        for (source, binding, reason) in [
            (
                "pub fn price(n:i32)->i32{return n;}",
                "crate::missing",
                "does not name",
            ),
            (
                "pub fn price(n:i32)->i32{return n;}",
                "crate::price",
                "different",
            ),
            (
                "fn host(n:i32)->i32{return n;}pub fn price(n:i32)->i32{return host(n);}",
                "crate::host",
                "must be public",
            ),
            (
                "pub fn host(n:i32)->i32{return n;} pub fn price(n:i32)->i32{return n;}",
                "crate::host",
                "must call",
            ),
            (
                "pub fn host(n:bool)->i32{return 1;}pub fn price(n:i32)->i32{return host(n>0);}",
                "crate::host",
                "one i32 parameter",
            ),
            (
                "pub fn host()->i32{return 1;}pub fn price(n:i32)->i32{return host();}",
                "crate::host",
                "one i32 parameter",
            ),
            (
                "pub fn host(n:i32)->bool{return n>0;}pub fn price(n:i32)->bool{return host(n);}",
                "crate::host",
                "one i32 parameter",
            ),
            (
                "pub fn host(n:i32)->i32{return true;}pub fn price(n:i32)->i32{return host(n);}",
                "crate::host",
                "type mismatch",
            ),
        ] {
            let fixture = Fixture::new(source);
            let before = fixture.entries();
            let output = fixture.without_tools("crate::price", &["--host-function", binding]);
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            let message = String::from_utf8(output.stdout).unwrap();
            assert!(
                message.contains(reason),
                "{message:?} {:?}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(fixture.entries(), before);
        }
    }

    #[test]
    fn library_exports_follow_public_module_paths() {
        let fixture =
            Fixture::new("pub mod api; mod internal; use crate::api::totals::price as alias;");
        fs::write(
            fixture.0.join("api.ox"),
            "pub mod totals; mod implementation;",
        )
        .unwrap();
        fs::write(
            fixture.0.join("internal.ox"),
            "pub fn price()->i32{return 5;}",
        )
        .unwrap();
        fs::create_dir(fixture.0.join("api")).unwrap();
        fs::write(
            fixture.0.join("api/totals.ox"),
            "pub fn price()->i32{return hidden();} fn hidden()->i32{return 42;}",
        )
        .unwrap();
        fs::write(
            fixture.0.join("api/implementation.ox"),
            "pub fn price()->i32{return 7;}",
        )
        .unwrap();
        let original = fixture.entries();

        failure(
            fixture.without_tools("crate::api::totals::price", &[]),
            "E0701",
        );
        for export in [
            "crate::internal::price",
            "crate::api::implementation::price",
            "crate::api::totals::hidden",
            "crate::api::missing::price",
            "crate::alias",
        ] {
            failure(fixture.without_tools(export, &[]), "E0700");
        }
        failure(fixture.without_tools("crate::api::::price", &[]), "E0001");
        assert_eq!(fixture.entries(), original);
    }

    #[test]
    fn unused_loaded_declarations_cannot_expand_the_library_abi_or_escape_typechecking() {
        for unused in [
            "struct P{x:i32}",
            "enum E{Value}",
            "fn unused(value:u8)->u8{return value;}",
            "fn unused(value:i64)->i64{return value;}",
            "fn unused(value:f64)->f64{return value;}",
            "fn unused(value:char)->char{return value;}",
            "fn unused(value:&[i32])->i32{return value[0];}",
            "fn unused<T:Copy>(value:T)->T{return value;}",
        ] {
            let fixture = Fixture::new(&format!(
                "{unused}\npub fn line_total(value:i32)->i32{{return value;}}"
            ));
            let before = fixture.entries();
            let text = failure(fixture.without_tools("crate::line_total", &[]), "E0700");
            assert!(!text.contains("E0701"), "{text}");
            assert_eq!(fixture.entries(), before);
        }
        let fixture = Fixture::new("mod hidden;pub fn line_total(value:i32)->i32{return value;}");
        fs::write(
            fixture.0.join("hidden.ox"),
            "fn unused(value:f64)->f64{return value;}",
        )
        .unwrap();
        let before = fixture.entries();
        failure(fixture.without_tools("crate::line_total", &[]), "E0700");
        assert_eq!(fixture.entries(), before);

        let fixture = Fixture::new(
            "fn unused()->i32{return true;} pub fn line_total(value:i32)->i32{return value;}",
        );
        failure(fixture.without_tools("crate::line_total", &[]), "E0300");
        assert_eq!(fixture.entries(), [std::ffi::OsString::from("input.ox")]);
    }

    #[test]
    fn valid_scalar_library_and_dev_alias_reach_tools_without_publishing_partial_artifacts() {
        for extra in [
            &[][..],
            &["--backend=llvm"][..],
            &["--profile=bounded"][..],
            &["--profile=release"][..],
        ] {
            let fixture = Fixture::new(PRICING);
            let text = failure(fixture.without_tools("crate::line_total", extra), "E0701");
            assert!(!text.contains("E0700"), "{text}");
            assert_eq!(fixture.entries(), [std::ffi::OsString::from("input.ox")]);
        }
    }

    #[test]
    fn library_only_option_errors_do_not_create_outputs() {
        for extra in [
            &["--export=crate::line_total"][..],
            &["--profile=fast"][..],
            &["--backend=other"][..],
            &["--fuel=-1"][..],
            &["--fuel=1000001"][..],
            &["--fuel=one"][..],
        ] {
            let fixture = Fixture::new(PRICING);
            failure(fixture.without_tools("crate::line_total", extra), "E0001");
            assert_eq!(fixture.entries(), [std::ffi::OsString::from("input.ox")]);
        }
    }

    #[test]
    fn global_options_cannot_supply_missing_adjacent_library_values() {
        let pairs = [
            ("--output", "published-v1"),
            ("--export", "crate::line_total"),
            ("--backend", "llvm"),
            ("--profile", "dev"),
            ("--fuel", "5"),
        ];
        for (selected, _) in pairs {
            for interrupted_by in [
                vec!["--message-format=json"],
                vec!["--message-format", "json"],
                vec!["--edition=typed-preview"],
                vec!["--edition", "typed-preview"],
            ] {
                let fixture = Fixture::new(PRICING);
                fs::remove_file(fixture.0.join("input.ox")).unwrap();
                let format_inside = interrupted_by[0].starts_with("--message-format");
                let mut arguments = vec![
                    if format_inside {
                        "--edition=typed-preview"
                    } else {
                        "--message-format=json"
                    },
                    "library",
                ];
                for (key, value) in pairs {
                    arguments.push(key);
                    if key == selected {
                        arguments.extend(interrupted_by.iter().copied());
                    }
                    arguments.push(value);
                }
                arguments.push("input.ox");
                let output = Command::new(env!("CARGO_BIN_EXE_oxid"))
                    .current_dir(&fixture.0)
                    .stdin(Stdio::null())
                    .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
                    .args(arguments)
                    .output()
                    .unwrap();
                let text = failure(output, "E0001");
                assert!(
                    text.contains("requires an adjacent nonempty value"),
                    "{text}"
                );
                assert!(
                    fixture.entries().is_empty(),
                    "invalid argv touched source or output"
                );
            }
            for invalid in [Some(""), Some("-1"), Some("--"), None] {
                let fixture = Fixture::new(PRICING);
                fs::remove_file(fixture.0.join("input.ox")).unwrap();
                let mut arguments = vec![
                    "--edition=typed-preview",
                    "--message-format=json",
                    "library",
                ];
                for (key, value) in pairs {
                    if key != selected {
                        arguments.extend([key, value]);
                    }
                }
                arguments.extend(["input.ox", selected]);
                if let Some(value) = invalid {
                    arguments.push(value);
                }
                let output = Command::new(env!("CARGO_BIN_EXE_oxid"))
                    .current_dir(&fixture.0)
                    .stdin(Stdio::null())
                    .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
                    .args(arguments)
                    .output()
                    .unwrap();
                let text = failure(output, "E0001");
                assert!(
                    text.contains("requires an adjacent nonempty value"),
                    "{text}"
                );
                assert!(fixture.entries().is_empty());
            }
        }
    }

    #[test]
    fn complete_library_values_keep_global_options_equals_forms_and_literal_paths() {
        for arguments in [
            vec![
                "--edition=typed-preview",
                "library",
                "--output",
                "published-v1",
                "--message-format=json",
                "--export",
                "crate::line_total",
                "input.ox",
            ],
            vec![
                "library",
                "--output",
                "published-v1",
                "--edition=typed-preview",
                "--export",
                "crate::line_total",
                "input.ox",
                "--message-format=json",
            ],
            vec![
                "library",
                "--output=published-v1",
                "--export=crate::line_total",
                "--backend=llvm",
                "--profile=dev",
                "--fuel=5",
                "input.ox",
                "--edition=typed-preview",
                "--message-format=json",
            ],
            vec![
                "--edition=typed-preview",
                "--message-format=json",
                "library",
                "--output",
                "published-v1",
                "--export",
                "crate::line_total",
                "--",
                "--output",
            ],
        ] {
            let fixture = Fixture::new(PRICING);
            if arguments.last() == Some(&"--output") {
                fs::rename(fixture.0.join("input.ox"), fixture.0.join("--output")).unwrap();
            }
            let before = fixture.entries();
            let output = Command::new(env!("CARGO_BIN_EXE_oxid"))
                .current_dir(&fixture.0)
                .stdin(Stdio::null())
                .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
                .args(arguments)
                .output()
                .unwrap();
            failure(output, "E0701");
            assert_eq!(fixture.entries(), before);
        }
    }

    #[test]
    fn rejected_process_option_preserves_the_existing_stderr_diagnostic() {
        let fixture = Fixture::new(PRICING);
        let output = fixture.without_tools("crate::line_total", &["--entry-mode=process"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert_eq!(
            output.stderr,
            b"error[E0001] (cli): --entry-mode requires typed-preview run or compile\n"
        );
        assert_eq!(fixture.entries(), [std::ffi::OsString::from("input.ox")]);
    }

    #[test]
    fn an_existing_version_directory_file_or_symlink_is_never_overwritten() {
        use std::os::unix::fs::symlink;
        for kind in ["directory", "file", "symlink"] {
            let fixture = Fixture::new(PRICING);
            let target = fixture.0.join("published-v1");
            match kind {
                "directory" => {
                    fs::create_dir(&target).unwrap();
                    fs::write(target.join("keep"), b"previous library set").unwrap();
                }
                "file" => fs::write(&target, b"previous file").unwrap(),
                "symlink" => {
                    fs::write(fixture.0.join("keep"), b"symlink destination").unwrap();
                    symlink("keep", &target).unwrap();
                }
                _ => unreachable!(),
            }
            let before = fixture.entries();
            let text = failure(fixture.without_tools("crate::line_total", &[]), "E0701");
            assert!(
                text.contains(
                    "native library output already exists; choose a new version directory"
                ),
                "{text}"
            );
            assert_eq!(fixture.entries(), before);
            match kind {
                "directory" => assert_eq!(
                    fs::read(target.join("keep")).unwrap(),
                    b"previous library set"
                ),
                "file" => assert_eq!(fs::read(target).unwrap(), b"previous file"),
                "symlink" => {
                    assert_eq!(fs::read_link(target).unwrap(), Path::new("keep"));
                    assert_eq!(
                        fs::read(fixture.0.join("keep")).unwrap(),
                        b"symlink destination"
                    );
                }
                _ => unreachable!(),
            }
        }
    }

    fn captured(fixture: &Fixture, label: &str, command: &mut Command) -> Output {
        command.current_dir(&fixture.0).stdin(Stdio::null());
        fs::write(
            fixture.0.join(format!("{label}.argv")),
            format!("{command:?}\n"),
        )
        .unwrap();
        let output = command.output().unwrap();
        fs::write(fixture.0.join(format!("{label}.stdout")), &output.stdout).unwrap();
        fs::write(fixture.0.join(format!("{label}.stderr")), &output.stderr).unwrap();
        fs::write(
            fixture.0.join(format!("{label}.exit")),
            format!("{}\n", output.status),
        )
        .unwrap();
        output
    }
    fn success(output: Output) -> Output {
        assert!(output.status.success(), "{output:?}");
        output
    }
    fn client(fixture: &Fixture, label: &str, command: &mut Command, expected: &[u8]) {
        for name in [
            "LD_LIBRARY_PATH",
            "LD_PRELOAD",
            "LD_AUDIT",
            "LD_TRACE_LOADED_OBJECTS",
        ] {
            command.env_remove(name);
        }
        command.current_dir(&fixture.0).stdin(Stdio::null());
        let output = success(captured(fixture, label, command));
        assert_eq!(output.stdout, expected, "{output:?}");
        assert!(output.stderr.is_empty(), "{output:?}");
    }

    fn verify_set(
        fixture: &Fixture,
        bundle: &Path,
        profile: &str,
        fuel: u64,
        llvm: &Path,
    ) -> Vec<(String, Vec<u8>)> {
        let mut names: Vec<_> = fs::read_dir(bundle)
            .unwrap()
            .map(|p| p.unwrap().file_name())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["liboxid_library.so", "metadata.json", "oxid_library.h"].map(std::ffi::OsString::from)
        );
        let library = fs::read(bundle.join("liboxid_library.so")).unwrap();
        assert_eq!(&library[..6], b"\x7fELF\x02\x01");
        assert_eq!(u16::from_le_bytes(library[16..18].try_into().unwrap()), 3);
        assert_eq!(
            u16::from_le_bytes(library[18..20].try_into().unwrap()),
            if cfg!(target_arch = "aarch64") {
                183
            } else {
                62
            }
        );
        let header = fs::read(bundle.join("oxid_library.h")).unwrap();
        let metadata: Value =
            serde_json::from_slice(&fs::read(bundle.join("metadata.json")).unwrap()).unwrap();
        assert_eq!(metadata["schema"], "oxid-scalar-native-library-v1");
        assert_eq!(metadata["abi_version"], 1);
        assert_eq!(metadata["export"], "crate::line_total");
        assert_eq!(metadata["symbol"], "oxid_library_call_v1");
        assert_eq!(metadata["parameters"], json!(["i32", "i32", "i32"]));
        assert_eq!(metadata["result"], "i32");
        assert_eq!(
            metadata["statuses"],
            json!({"success":0,"overflow":1,"division_by_zero":2,"fuel":3,"invalid_output":4})
        );
        assert_eq!(metadata["profile"], profile);
        assert_eq!(metadata["execution_policy"], "bounded");
        assert_eq!(metadata["fuel"], fuel);
        assert_eq!(
            metadata["target"],
            if cfg!(target_arch = "aarch64") {
                "aarch64-unknown-linux-gnu"
            } else {
                "x86_64-unknown-linux-gnu"
            }
        );
        assert_eq!(metadata["library_sha256"], hash(&library));
        assert_eq!(metadata["header_sha256"], hash(&header));
        let sources = metadata["sources"].as_array().unwrap();
        assert_eq!(sources.len(), 1);
        assert!(sources[0]["path"].as_str().unwrap().ends_with("input.ox"));
        assert_eq!(sources[0]["sha256"], hash(PRICING.as_bytes()));

        let defined = success(captured(
            fixture,
            "defined-symbols",
            Command::new(llvm.join("llvm-nm"))
                .args([
                    "--defined-only",
                    "--extern-only",
                    "--dynamic",
                    "--format=posix",
                ])
                .arg(bundle.join("liboxid_library.so")),
        ));
        let text = String::from_utf8(defined.stdout).unwrap();
        let mut functions: Vec<_> = text
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let name = words.next()?;
                let kind = words.next()?;
                (kind != "A").then(|| name.split('@').next().unwrap().to_owned())
            })
            .collect();
        functions.sort();
        assert_eq!(
            functions,
            ["oxid_library_abi_version", "oxid_library_call_v1"]
        );
        let undefined = success(captured(
            fixture,
            "undefined-symbols",
            Command::new(llvm.join("llvm-nm"))
                .args(["--undefined-only", "--dynamic", "--format=posix"])
                .arg(bundle.join("liboxid_library.so")),
        ));
        let undefined = String::from_utf8(undefined.stdout).unwrap();
        for line in undefined.lines() {
            let name = line
                .split_whitespace()
                .next()
                .unwrap()
                .split('@')
                .next()
                .unwrap();
            assert!(
                ![
                    "exit",
                    "_exit",
                    "ExitProcess",
                    "abort",
                    "longjmp",
                    "_longjmp",
                    "malloc",
                    "free",
                    "signal",
                    "sigaction"
                ]
                .contains(&name),
                "forbidden library dependency: {line}"
            );
        }
        assert!(
            undefined.trim().is_empty(),
            "scalar-only -nostdlib library imported symbols: {undefined}"
        );
        names
            .into_iter()
            .map(|name| {
                let bytes = fs::read(bundle.join(&name)).unwrap();
                (name.to_string_lossy().into_owned(), bytes)
            })
            .collect()
    }

    #[test]
    #[ignore = "serialized real Linux LLVM 19.1.7, rustc and Python native-call qualification; set OXID_LLVM_BIN"]
    fn actual_same_library_is_called_by_c_rust_python_with_returning_errors_and_concurrent_calls() {
        let llvm = PathBuf::from(
            std::env::var_os("OXID_TEST_LLVM_BIN")
                .or_else(|| std::env::var_os("OXID_LLVM_BIN"))
                .expect("set OXID_LLVM_BIN to the real LLVM 19.1.7 bin directory"),
        );
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let python = std::env::var_os("OXID_TEST_PYTHON").unwrap_or_else(|| "python3".into());
        verify_static_clients(&llvm, &rustc);
        verify_bool_clients(&llvm, &rustc, &python);
        verify_callback_clients(&llvm, &rustc, &python);
        projects::verify(&llvm, &python);
        for profile in ["dev", "release"] {
            for fuel_only in [false, true] {
                let fixture = Fixture::new(PRICING);
                let fuel = if fuel_only { 0 } else { 1_000_000 };
                let bundle = fixture.0.join("published-v1");
                let built = success(captured(
                    &fixture,
                    "library-build",
                    fixture
                        .command("crate::line_total", "published-v1")
                        .env("OXID_LLVM_BIN", &llvm)
                        .args(["--profile", profile, "--fuel", &fuel.to_string()]),
                ));
                assert!(built.stderr.is_empty(), "{built:?}");
                let summaries: Vec<Value> = String::from_utf8(built.stdout)
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                let summary = summaries.last().unwrap();
                assert_eq!(summary["kind"], "compile-summary");
                assert_eq!(summary["success"], true);
                assert_eq!(summary["output"], "published-v1");
                let frozen = verify_set(&fixture, &bundle, profile, fuel, &llvm);
                let repeated = fixture
                    .command("crate::line_total", "published-v1")
                    .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
                    .output()
                    .unwrap();
                assert!(failure(repeated, "E0701").contains("already exists"));
                let refused_version = fixture
                    .command("crate::line_total", "refused-v2")
                    .env("OXID_LLVM_BIN", fixture.0.join("absent-tools"))
                    .output()
                    .unwrap();
                failure(refused_version, "E0701");
                assert!(!fixture.0.join("refused-v2").exists());
                for (name, bytes) in &frozen {
                    assert_eq!(fs::read(bundle.join(name)).unwrap(), *bytes);
                }

                fs::write(
                    fixture.0.join("client.c"),
                    include_bytes!("native_library_c.c"),
                )
                .unwrap();
                fs::write(
                    fixture.0.join("client.rs"),
                    include_bytes!("fixtures/native_library/client.rs"),
                )
                .unwrap();
                fs::write(
                    fixture.0.join("client.py"),
                    include_bytes!("native_library_python.py"),
                )
                .unwrap();
                let rpath = format!("-Wl,-rpath,{}", bundle.display());
                success(captured(
                    &fixture,
                    "c-build",
                    Command::new(llvm.join("clang"))
                        .args([
                            "--no-default-config",
                            "-std=c11",
                            "-Wall",
                            "-Wextra",
                            "-Werror",
                            "-O0",
                        ])
                        .arg("-I")
                        .arg(&bundle)
                        .arg(fixture.0.join("client.c"))
                        .arg("-L")
                        .arg(&bundle)
                        .args(["-loxid_library", "-ldl", "-pthread", &rpath])
                        .arg("-o")
                        .arg(fixture.0.join("c-client")),
                ));
                success(captured(
                    &fixture,
                    "rust-build",
                    Command::new(&rustc)
                        .args(["--edition=2021"])
                        .arg(fixture.0.join("client.rs"))
                        .arg(format!("-Lnative={}", bundle.display()))
                        .args(["-C", &format!("link-arg={rpath}")])
                        .arg("-o")
                        .arg(fixture.0.join("rust-client")),
                ));
                let independent = fixture.0.join("independent.so");
                fs::copy(bundle.join("liboxid_library.so"), &independent).unwrap();
                assert_eq!(
                    hash(&fs::read(&independent).unwrap()),
                    hash(&fs::read(bundle.join("liboxid_library.so")).unwrap())
                );
                fs::rename(
                    fixture.0.join("input.ox"),
                    fixture.0.join("removed-source.ox"),
                )
                .unwrap();
                fs::remove_file(fixture.0.join("removed-source.ox")).unwrap();
                let mode = if fuel_only { "fuel" } else { "pricing" };
                client(
                    &fixture,
                    "c-calls",
                    Command::new(fixture.0.join("c-client"))
                        .arg(&independent)
                        .arg(mode),
                    b"native C calls passed\n",
                );
                client(
                    &fixture,
                    "rust-calls",
                    Command::new(fixture.0.join("rust-client")).arg(mode),
                    b"native Rust calls passed\n",
                );
                client(
                    &fixture,
                    "python-calls",
                    Command::new(&python)
                        .arg(fixture.0.join("client.py"))
                        .arg(bundle.join("liboxid_library.so"))
                        .arg(mode)
                        .env_remove("PYTHONOPTIMIZE"),
                    b"native Python calls passed\n",
                );
                for (name, bytes) in &frozen {
                    assert_eq!(fs::read(bundle.join(name)).unwrap(), *bytes);
                }
                fs::write(fixture.0.join("result.json"), serde_json::to_vec_pretty(&json!({
                    "schema": "oxid-native-library-client-result-v1",
                    "status": "passed",
                    "profile": profile,
                    "fuel": fuel,
                    "library_sha256": hash(&fs::read(bundle.join("liboxid_library.so")).unwrap()),
                    "clients": ["C", "Rust", "Python"],
                    "source_removed": true
                })).unwrap()).unwrap();
            }
        }
        // This independent scalar OIR costs activation (1 + one local),
        // one literal assignment and one return: exactly 2 + 1 + 1 = 4.
        // The private unit control separately checks that lowering structure.
        const ANSWER: &str = "pub fn answer()->i32{return 42;}";
        const ANSWER_CLIENT: &str = r#"
import ctypes
import sys
if sys.flags.optimize:
    raise RuntimeError("exact fuel assertions require Python without -O/-OO")
library = ctypes.CDLL(sys.argv[1])
library.oxid_library_abi_version.argtypes = []
library.oxid_library_abi_version.restype = ctypes.c_uint32
assert library.oxid_library_abi_version() == 1
call = library.oxid_library_call_v1
call.argtypes = [ctypes.POINTER(ctypes.c_int32)]
call.restype = ctypes.c_int32
expected_status, expected_value = int(sys.argv[2]), int(sys.argv[3])
for _ in range(32):
    output = ctypes.c_int32(123456789)
    assert call(ctypes.byref(output)) == expected_status
    assert output.value == expected_value
print("native exact fuel calls passed")
"#;
        for (fuel, expected_status, expected_value) in [(4_u64, 0_i32, 42_i32), (3, 3, 123456789)] {
            let nested = fuel == 4;
            let (fixture, export) = if nested {
                let fixture = Fixture::new("pub mod math;");
                fs::write(fixture.0.join("math.ox"), "pub mod constants;").unwrap();
                fs::create_dir(fixture.0.join("math")).unwrap();
                fs::write(fixture.0.join("math/constants.ox"), ANSWER).unwrap();
                (fixture, "crate::math::constants::answer")
            } else {
                (Fixture::new(ANSWER), "crate::answer")
            };
            let bundle = fixture.0.join("published-v1");
            let built = success(captured(
                &fixture,
                "exact-fuel-build",
                fixture
                    .command(export, "published-v1")
                    .env("OXID_LLVM_BIN", &llvm)
                    .args(["--fuel", &fuel.to_string()]),
            ));
            assert!(built.stderr.is_empty(), "{built:?}");
            let metadata: Value =
                serde_json::from_slice(&fs::read(bundle.join("metadata.json")).unwrap()).unwrap();
            assert_eq!(metadata["export"], export);
            assert_eq!(metadata["parameters"], json!([]));
            assert_eq!(metadata["profile"], "dev");
            assert_eq!(metadata["fuel"], fuel);
            let library = fs::read(bundle.join("liboxid_library.so")).unwrap();
            assert_eq!(metadata["library_sha256"], hash(&library));
            fs::write(fixture.0.join("exact_fuel.py"), ANSWER_CLIENT).unwrap();
            fs::remove_file(fixture.0.join("input.ox")).unwrap();
            if nested {
                fs::remove_file(fixture.0.join("math.ox")).unwrap();
                fs::remove_file(fixture.0.join("math/constants.ox")).unwrap();
            }
            client(
                &fixture,
                "exact-fuel-calls",
                Command::new(&python)
                    .arg(fixture.0.join("exact_fuel.py"))
                    .arg(bundle.join("liboxid_library.so"))
                    .arg(expected_status.to_string())
                    .arg(expected_value.to_string())
                    .env_remove("PYTHONOPTIMIZE"),
                b"native exact fuel calls passed\n",
            );
            assert_eq!(
                fs::read(bundle.join("liboxid_library.so")).unwrap(),
                library
            );
            fs::write(
                fixture.0.join("result.json"),
                serde_json::to_vec_pretty(&json!({
                    "schema": "oxid-native-library-exact-fuel-result-v1",
                    "status": "passed",
                    "fuel": fuel,
                    "expected_status": expected_status,
                    "expected_value": expected_value,
                    "library_sha256": hash(&library),
                    "source_removed": true
                }))
                .unwrap(),
            )
            .unwrap();
        }
        // Separate bodies deliberately reuse the same source/helper names and
        // numeric function order. RTLD_GLOBAL must not merge their behavior.
        let fixture = Fixture::new("");
        let mut distinct = Vec::new();
        for expected in [42, 43] {
            let source = format!("fn leaf()->i32{{return {expected};}}fn middle()->i32{{return leaf();}}pub fn line_total(a:i32,b:i32,c:i32)->i32{{return middle();}}");
            fs::write(fixture.0.join("input.ox"), source).unwrap();
            let directory = format!("version-{expected}");
            let built = success(captured(
                &fixture,
                &format!("interposition-build-{expected}"),
                fixture
                    .command("crate::line_total", &directory)
                    .env("OXID_LLVM_BIN", &llvm),
            ));
            assert!(built.stderr.is_empty(), "{built:?}");
            let path = fixture.0.join(&directory).join("liboxid_library.so");
            let bytes = fs::read(&path).unwrap();
            distinct.push((path, bytes));
        }
        assert_ne!(hash(&distinct[0].1), hash(&distinct[1].1));
        const DISTINCT_CLIENT: &str = r#"
import concurrent.futures
import ctypes
import os
import sys
import threading
if sys.flags.optimize:
    raise RuntimeError("interposition assertions require Python without -O/-OO")
libraries = [ctypes.CDLL(path, mode=os.RTLD_NOW | os.RTLD_GLOBAL) for path in sys.argv[1:]]
functions = []
for library, expected in zip(libraries, (42, 43)):
    library.oxid_library_abi_version.argtypes = []
    library.oxid_library_abi_version.restype = ctypes.c_uint32
    assert library.oxid_library_abi_version() == 1
    call = library.oxid_library_call_v1
    call.argtypes = [ctypes.c_int32, ctypes.c_int32, ctypes.c_int32, ctypes.POINTER(ctypes.c_int32)]
    call.restype = ctypes.c_int32
    functions.append((call, expected))
assert len(functions) == 2
barrier = threading.Barrier(4)
def check():
    for call, expected in functions:
        output = ctypes.c_int32(123456789)
        assert call(1, 2, 3, ctypes.byref(output)) == 0
        assert output.value == expected
def worker(_):
    barrier.wait()
    for _ in range(128):
        check()
check()
with concurrent.futures.ThreadPoolExecutor(max_workers=4) as executor:
    list(executor.map(worker, range(4)))
check()
print("native distinct libraries passed")
"#;
        fs::write(fixture.0.join("distinct.py"), DISTINCT_CLIENT).unwrap();
        fs::remove_file(fixture.0.join("input.ox")).unwrap();
        client(
            &fixture,
            "interposition-calls",
            Command::new(&python)
                .arg(fixture.0.join("distinct.py"))
                .arg(&distinct[0].0)
                .arg(&distinct[1].0)
                .env_remove("PYTHONOPTIMIZE"),
            b"native distinct libraries passed\n",
        );
        for (path, bytes) in &distinct {
            assert_eq!(fs::read(path).unwrap(), *bytes);
        }
        fs::write(
            fixture.0.join("result.json"),
            serde_json::to_vec_pretty(&json!({
                "schema": "oxid-native-library-interposition-result-v1",
                "status": "passed",
                "expected_values": [42, 43],
                "library_sha256": [hash(&distinct[0].1), hash(&distinct[1].1)],
                "loader_mode": "RTLD_NOW|RTLD_GLOBAL",
                "source_removed": true
            }))
            .unwrap(),
        )
        .unwrap();

        // Distinct 1..=64 inputs cross both register/stack boundaries. The
        // nested helper also adds the private fuel argument before all 64
        // source arguments. Expected result: 1 + 8*2 + 9*3 + 32*5 + 64*7 = 652.
        let parameters = (0..64)
            .map(|index| format!("p{index}:i32"))
            .collect::<Vec<_>>()
            .join(",");
        let arguments = (0..64)
            .map(|index| format!("p{index}"))
            .collect::<Vec<_>>()
            .join(",");
        let maximum_arity = format!("fn weighted64({parameters})->i32{{return p0+p7*2+p8*3+p31*5+p63*7;}}pub fn line_total({parameters})->i32{{return weighted64({arguments});}}");
        const ARITY_C: &str = r#"
#include "oxid_library.h"
#include <limits.h>
#include <stdint.h>
#include <stdio.h>
#define FIRST_63 1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16, \
    17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32, \
    33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48, \
    49,50,51,52,53,54,55,56,57,58,59,60,61,62,63
#define ALL_64 FIRST_63,64
int main(void) {
    if (oxid_library_abi_version() != 1) return 1;
    for (unsigned repeat = 0; repeat < 32; ++repeat) {
        int32_t output = INT32_C(123456789);
        if (oxid_library_call_v1(ALL_64, &output) != 0 || output != 652) return 2;
        output = INT32_C(123456789);
        if (oxid_library_call_v1(FIRST_63, INT32_MAX, &output) != 1
            || output != INT32_C(123456789)) return 3;
        if (oxid_library_call_v1(ALL_64, NULL) != 4) return 4;
    }
    puts("native C 64-argument calls passed");
    return 0;
}
"#;
        const ARITY_PYTHON: &str = r#"
import ctypes
import sys
if sys.flags.optimize:
    raise RuntimeError("maximum arity assertions require Python without -O/-OO")
library = ctypes.CDLL(sys.argv[1])
library.oxid_library_abi_version.argtypes = []
library.oxid_library_abi_version.restype = ctypes.c_uint32
assert library.oxid_library_abi_version() == 1
call = library.oxid_library_call_v1
call.argtypes = [ctypes.c_int32] * 64 + [ctypes.POINTER(ctypes.c_int32)]
call.restype = ctypes.c_int32
values = list(range(1, 65))
overflow = values[:-1] + [2147483647]
for _ in range(32):
    output = ctypes.c_int32(123456789)
    assert call(*(values + [ctypes.byref(output)])) == 0
    assert output.value == 652
    output.value = 123456789
    assert call(*(overflow + [ctypes.byref(output)])) == 1
    assert output.value == 123456789
    assert call(*(values + [None])) == 4
print("native Python 64-argument calls passed")
"#;
        for profile in ["dev", "release"] {
            let fixture = Fixture::new(&maximum_arity);
            let bundle = fixture.0.join("published-v1");
            let built = success(captured(
                &fixture,
                "arity64-build",
                fixture
                    .command("crate::line_total", "published-v1")
                    .env("OXID_LLVM_BIN", &llvm)
                    .args(["--profile", profile]),
            ));
            assert!(built.stderr.is_empty(), "{built:?}");
            let metadata: Value =
                serde_json::from_slice(&fs::read(bundle.join("metadata.json")).unwrap()).unwrap();
            assert_eq!(metadata["export"], "crate::line_total");
            assert_eq!(metadata["profile"], profile);
            let parameters = metadata["parameters"].as_array().unwrap();
            assert_eq!(parameters.len(), 64);
            assert!(parameters.iter().all(|parameter| parameter == "i32"));
            let library = fs::read(bundle.join("liboxid_library.so")).unwrap();
            let header = fs::read(bundle.join("oxid_library.h")).unwrap();
            assert_eq!(metadata["library_sha256"], hash(&library));
            assert_eq!(metadata["header_sha256"], hash(&header));
            let sources = metadata["sources"].as_array().unwrap();
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0]["sha256"], hash(maximum_arity.as_bytes()));
            fs::write(fixture.0.join("arity64.c"), ARITY_C).unwrap();
            fs::write(fixture.0.join("arity64.py"), ARITY_PYTHON).unwrap();
            let rpath = format!("-Wl,-rpath,{}", bundle.display());
            success(captured(
                &fixture,
                "arity64-c-build",
                Command::new(llvm.join("clang"))
                    .args([
                        "--no-default-config",
                        "-std=c11",
                        "-Wall",
                        "-Wextra",
                        "-Werror",
                        "-O0",
                    ])
                    .arg("-I")
                    .arg(&bundle)
                    .arg(fixture.0.join("arity64.c"))
                    .arg("-L")
                    .arg(&bundle)
                    .args(["-loxid_library", &rpath])
                    .arg("-o")
                    .arg(fixture.0.join("arity64-c-client")),
            ));
            fs::remove_file(fixture.0.join("input.ox")).unwrap();
            client(
                &fixture,
                "arity64-c-calls",
                &mut Command::new(fixture.0.join("arity64-c-client")),
                b"native C 64-argument calls passed\n",
            );
            client(
                &fixture,
                "arity64-python-calls",
                Command::new(&python)
                    .arg(fixture.0.join("arity64.py"))
                    .arg(bundle.join("liboxid_library.so"))
                    .env_remove("PYTHONOPTIMIZE"),
                b"native Python 64-argument calls passed\n",
            );
            assert_eq!(
                fs::read(bundle.join("liboxid_library.so")).unwrap(),
                library
            );
            assert_eq!(fs::read(bundle.join("oxid_library.h")).unwrap(), header);
            fs::write(
                fixture.0.join("result.json"),
                serde_json::to_vec_pretty(&json!({
                    "schema": "oxid-native-library-maximum-arity-result-v1",
                    "status": "passed",
                    "profile": profile,
                    "parameters": 64,
                    "expected_value": 652,
                    "library_sha256": hash(&library),
                    "clients": ["C", "Python"],
                    "source_removed": true
                }))
                .unwrap(),
            )
            .unwrap();
        }
    }
}

mod projects {
    use super::*;
    use std::path::Path;

    fn graph(workspace: bool) -> Fixture {
        let fixture = Fixture::new("");
        if workspace {
            fs::write(
                fixture.0.join("oxid.toml"),
                "[workspace]\nedition = \"typed-preview\"\nmembers = [\"pricing\", \"rates\"]\n",
            )
            .unwrap();
        }
        for (name, settings, source) in [
            (
                "pricing",
                "[build]\nprofile = \"release\"\n[dependencies]\nfees = \"../rates\"\n",
                "pub mod invoice;\n",
            ),
            (
                "rates",
                "",
                "pub fn total(x:i32,n:i32) -> i32 {return x*n;}\n",
            ),
        ] {
            let root = fixture.0.join(name);
            fs::create_dir_all(root.join("src")).unwrap();
            fs::write(root.join("oxid.toml"), format!(
                "[project]\nname = \"{name}\"\nversion = \"0.1.0\"\nkind = \"lib\"\nedition = \"typed-preview\"\nentry = \"src/lib.ox\"\n{settings}"
            )).unwrap();
            fs::write(root.join("src/lib.ox"), source).unwrap();
        }
        fs::write(
            fixture.0.join("pricing/src/invoice.ox"),
            "use crate::fees::total; pub fn price(x:i32,n:i32)->i32{return total(x,n)+2;}\n",
        )
        .unwrap();
        fixture
    }

    fn command(root: &Path, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command
            .current_dir(root)
            .args(args)
            .stdin(Stdio::null())
            .env("OXID_LLVM_BIN", root.join("absent-tools"))
            .env("OXID_CACHE_DIR", root.join("cache"));
        command
    }

    fn lock(root: &Path) {
        let output = command(root, &["lock"]).output().unwrap();
        assert!(output.status.success(), "{output:?}");
    }

    fn reject(root: &Path, args: &[&str], why: &str) {
        let result = command(
            root,
            &["library", "--output", "result", "--message-format=json"],
        )
        .args(args)
        .output()
        .unwrap();
        let stdout = String::from_utf8(result.stdout).unwrap();
        assert_eq!(result.status.code(), Some(1), "{args:?}: {stdout}");
        assert!(result.stderr.is_empty(), "{:?}", result.stderr);
        assert!(
            stdout.contains(why) && stdout.contains("\"success\":false"),
            "{args:?}: {stdout}"
        );
        assert!(!root.join("result").exists());
    }

    #[test]
    fn project_library_cli_and_lock_checks_precede_tool_discovery() {
        let fixture = graph(false);
        let root = fixture.0.join("pricing");
        let export = "--export=crate::invoice::price";
        reject(&root, &[export, "--frozen"], "lock");
        reject(&root, &[export, "src/lib.ox"], "no source path");
        reject(&root, &[export, "--kind", "--locked", "static"], "adjacent");
        reject(&root, &[export, "--entry-mode=result"], "--entry-mode");
        reject(&root, &[export, "--profile=debug"], "profile");
        reject(&root, &[export, "--update"], "--update");
        reject(&root, &[export, "--rust", "--rust"], "only once");
        lock(&root);
        let before = fs::read(root.join("oxid.lock")).unwrap();
        fs::write(
            fixture.0.join("rates/src/lib.ox"),
            "pub fn total(x:i32,n:i32)->i32{return 0;}",
        )
        .unwrap();
        for mode in ["--frozen", "--locked", "--offline"] {
            reject(&root, &[export, mode], "lock");
        }
        assert_eq!(fs::read(root.join("oxid.lock")).unwrap(), before);
    }

    #[test]
    fn project_library_requires_one_library_member_and_verifies_the_workspace_lock() {
        let fixture = graph(true);
        reject(
            &fixture.0,
            &["--workspace", "--export=crate::total"],
            "one library member",
        );
        lock(&fixture.0);
        fs::write(
            fixture.0.join("rates/src/lib.ox"),
            "pub fn total(x:i32,n:i32)->i32{return 0;}",
        )
        .unwrap();
        reject(
            &fixture.0,
            &[
                "--package",
                "pricing",
                "--export=crate::invoice::price",
                "--frozen",
            ],
            "lock",
        );
    }

    #[test]
    fn library_projects_cannot_inherit_incompatible_target_settings() {
        let fixture = graph(false);
        let root = fixture.0.join("pricing");
        let path = root.join("oxid.toml");
        let text = fs::read_to_string(&path).unwrap();
        for (config, reason) in [
            (text.replace("\"lib\"", "\"bin\""), "kind"),
            (
                format!("{text}\n[execution]\npolicy = \"hosted\"\n"),
                "bounded",
            ),
            (text.replace("release", "custom"), "profile"),
        ] {
            fs::write(&path, config).unwrap();
            reject(&root, &["--export=crate::invoice::price"], reason);
        }
    }

    #[cfg(all(
        target_pointer_width = "64",
        target_endian = "little",
        any(
            all(
                any(target_os = "linux", target_os = "macos"),
                any(target_arch = "x86_64", target_arch = "aarch64")
            ),
            all(target_os = "windows", target_env = "msvc", target_arch = "x86_64")
        )
    ))]
    pub(super) fn verify(llvm: &Path, python: &std::ffi::OsStr) {
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("apps/parcel-rates/verify.py");
        let result = Command::new(python)
            .arg("-I")
            .arg(app)
            .arg("--oxid")
            .arg(env!("CARGO_BIN_EXE_oxid"))
            .arg("--llvm-bin")
            .arg(llvm)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");

        for workspace in [false, true] {
            let fixture = graph(workspace);
            let root = if workspace {
                fixture.0.clone()
            } else {
                fixture.0.join("pricing")
            };
            let select: &[&str] = if workspace {
                &["--package", "pricing", "--profile=dev"]
            } else {
                &[]
            };
            lock(&root);
            let mut invalid = vec!["--export=crate::fees::total", "--frozen"];
            invalid.extend_from_slice(select);
            reject(&root, &invalid, "unknown module");
            let build = || {
                command(
                    &root,
                    &[
                        "library",
                        "--frozen",
                        "--export=crate::invoice::price",
                        "--output",
                        "dist",
                        "--rust",
                        "--message-format=json",
                    ],
                )
                .args(select)
                .env("OXID_LLVM_BIN", llvm)
                .output()
                .unwrap()
            };
            let output = build();
            assert!(output.status.success(), "{output:?}");
            let bundle = root.join("dist");
            let metadata = fs::read(bundle.join("metadata.json")).unwrap();
            let info: serde_json::Value = serde_json::from_slice(&metadata).unwrap();
            assert_eq!(info["profile"], if workspace { "dev" } else { "release" });
            let sources = info["sources"].as_array().unwrap();
            assert_eq!(sources.len(), 3);
            for (source, (package, path)) in
                sources
                    .iter()
                    .zip([(0, "src/lib.ox"), (0, "src/invoice.ox"), (1, "src/lib.ox")])
            {
                assert_eq!(source["package"], package);
                assert_eq!(source["path"], path);
            }
            assert!(!String::from_utf8_lossy(&metadata).contains("oxid-native-library-"));
            assert!(bundle.join("oxid_library.rs").is_file());
            assert!(!build().status.success());
            assert_eq!(fs::read(bundle.join("metadata.json")).unwrap(), metadata);
            fs::remove_dir_all(fixture.0.join("rates")).unwrap();
            fs::remove_dir_all(fixture.0.join("pricing/src")).unwrap();
            let result=Command::new(python).current_dir(&bundle).args(["-I","-c",r#"
import ctypes as c, os, sys
name = "oxid_library.dll" if os.name == "nt" else ("liboxid_library.dylib" if sys.platform == "darwin" else "liboxid_library.so")
price = c.CDLL(os.path.abspath(name)).oxid_library_call_v1
price.argtypes = [c.c_int32, c.c_int32, c.POINTER(c.c_int32)]
price.restype = c.c_int32
value = c.c_int32()
assert price(20, 2, c.byref(value)) == 0 and value.value == 42
assert price(2147483647, 2, c.byref(value)) == 1 and value.value == 42
"#]).output().unwrap();
            assert!(result.status.success(), "{result:?}");
        }
    }
}
