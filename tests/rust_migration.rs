use serde_json::Value;
use std::{fs, path::Path, process::Command};

#[test]
fn rust_migration_inventories_a_real_workspace_without_building_it() {
    let workspace =
        std::env::temp_dir().join(format!("oxid rust migration 雪 {}", std::process::id()));
    fs::create_dir(&workspace).unwrap();
    struct Workspace<'a>(&'a Path);
    impl Drop for Workspace<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
    let _workspace = Workspace(&workspace);
    for package in ["app", "derive"] {
        fs::create_dir_all(workspace.join(package).join("src")).unwrap();
    }
    let manifest = "[workspace]\nresolver='2'\nmembers=['app','derive']\n";
    fs::write(workspace.join("Cargo.toml"), manifest).unwrap();
    fs::write(
        workspace.join("app/Cargo.toml"),
        r#"[package]
name = 'migration-app'
version = '1.2.3'
edition = '2021'
rust-version = '1.80'

[lib]
crate-type = ['cdylib']

[[bin]]
name = 'migration-tool'
path = 'src/main.rs'
required-features = ['tool']

[features]
tool = ['dep:helper']

[target.'cfg(unix)'.dependencies]
helper = { package = 'migration-derive', path = '../derive', optional = true, default-features = false }
"#,
    )
    .unwrap();
    fs::write(
        workspace.join("derive/Cargo.toml"),
        "[package]\nname='migration-derive'\nversion='0.1.0'\nedition='2021'\n[lib]\nproc-macro=true\n",
    )
    .unwrap();
    for source in [
        "app/src/lib.rs",
        "app/src/main.rs",
        "derive/src/lib.rs",
        "app/build.rs",
    ] {
        fs::write(
            workspace.join(source),
            "compile_error!(\"inventory does not compile Rust\");",
        )
        .unwrap();
    }
    let sources = [
        ("app/src/lib.rs", "mod nested;\n#[path = \"alternate.rs\"] mod alternate;\nmod inline { mod leaf; }\nmod safe;\nmod shared;\n"),
        ("app/src/nested.rs", "// Header line\npub unsafe extern \"C\" fn read(value: *const u8) -> u8 { unsafe { *value } }\n#[path = \"sibling.rs\"] mod sibling;\n"),
        ("app/src/sibling.rs", "trait ProjectValue { fn value<'a>(&'a self) -> &'a str; }\n"),
        ("app/src/alternate.rs", "pub async fn load() {}\n"),
        ("app/src/inline/leaf.rs", "pub fn length<const N: usize>() -> usize { N }\n"),
        ("app/src/shared.rs", "use std::{mem, sync as locks};\nstatic mut COUNT: i32 = 0;\ntype Run = unsafe fn();\nfn inspect<T: Send>(_: T) {}\n"),
        ("app/src/safe.rs", "// unsafe async trait\npub const WORDS: &str = \"unsafe async trait\";\n"),
    ];
    for (relative, content) in sources {
        let path = workspace.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }
    let json = Command::new(env!("CARGO_BIN_EXE_oxid"))
        .current_dir(&workspace)
        .args(["migrate", "rust", "app/Cargo.toml", "--message-format=json"])
        .output()
        .unwrap();
    assert!(
        json.status.success(),
        "{}",
        String::from_utf8_lossy(&json.stderr)
    );
    let report: Value = serde_json::from_slice(&json.stdout).unwrap();
    assert_eq!(report["schema_version"], 1);
    assert_eq!(report["source_review_required"], true);
    let packages = report["packages"].as_array().unwrap();
    assert_eq!(packages.len(), 2);
    let app = &packages[0];
    assert_eq!(app["name"], "migration-app");
    assert_eq!(app["version"], "1.2.3");
    assert_eq!(app["rust_version"], "1.80");
    let findings = app["source_review"].as_array().unwrap();
    for (path, line, kind) in [
        ("shared.rs", 1, "Threads and synchronization"),
        ("shared.rs", 2, "Mutable global state"),
        ("shared.rs", 3, "Unsafe code"),
        ("shared.rs", 4, "Trait bounds"),
        ("nested.rs", 2, "Unsafe code"),
        ("nested.rs", 2, "Raw pointers"),
        ("nested.rs", 2, "Foreign-function ABI"),
        ("sibling.rs", 1, "Explicit lifetimes"),
        ("sibling.rs", 1, "Traits and trait implementations"),
        ("alternate.rs", 1, "Async code"),
        ("leaf.rs", 1, "Const generics"),
        ("main.rs", 1, "Macro definitions or invocations"),
    ] {
        assert!(
            findings.iter().any(|finding| {
                Path::new(finding["path"].as_str().unwrap()).ends_with(path)
                    && finding["line"] == line
                    && finding["kind"] == kind
            }),
            "{path}:{line} {kind}: {findings:?}"
        );
    }
    assert!(findings
        .iter()
        .all(|finding| { !Path::new(finding["path"].as_str().unwrap()).ends_with("safe.rs") }));
    assert_eq!(app["features"]["tool"][0], "dep:helper");
    assert!(app["targets"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |target| target["name"] == "migration-tool" && target["required_features"][0] == "tool"
        ));
    let dependency = &app["dependencies"][0];
    assert_eq!(dependency["name"], "migration-derive");
    assert_eq!(dependency["rename"], "helper");
    assert_eq!(dependency["source"], "path");
    assert_eq!(dependency["target"], "cfg(unix)");
    assert_eq!(dependency["optional"], true);
    assert_eq!(dependency["default_features"], false);

    let text = Command::new(env!("CARGO_BIN_EXE_oxid"))
        .current_dir(&workspace)
        .args(["migrate", "rust"])
        .output()
        .unwrap();
    assert!(text.status.success());
    let text = String::from_utf8(text.stdout).unwrap();
    for expected in [
        "migration-app 1.2.3",
        "build script",
        "external ABI",
        "procedural macro",
        "Dependency helper",
    ] {
        assert!(text.contains(expected), "missing {expected}: {text}");
    }
    assert_eq!(
        fs::read_to_string(workspace.join("Cargo.toml")).unwrap(),
        manifest
    );
    for path in ["Cargo.lock", "target", ".oxid"] {
        assert!(!workspace.join(path).exists(), "inventory wrote {path}");
    }
}

struct Functions(std::path::PathBuf);

impl Functions {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("oxid rust {name} {}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn convert(&self, source: &str, options: &[&str]) -> std::process::Output {
        fs::write(self.0.join("input.rs"), source).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(&self.0)
            .args(["migrate", "rust", "--emit-oxid", "input.rs"])
            .args(options)
            .env_remove("PATH")
            .output()
            .unwrap();
        assert_eq!(fs::read_to_string(self.0.join("input.rs")).unwrap(), source);
        result
    }

    fn run(&self, output: std::process::Output, main: &str) -> String {
        assert!(output.status.success(), "{output:?}");
        assert!(output.stderr.is_empty());
        let module = String::from_utf8(output.stdout).unwrap();
        fs::write(self.0.join("generated.ox"), format!("{module}\n{main}\n")).unwrap();
        let run = Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(&self.0)
            .args(["run", "generated.ox", "--edition=typed-preview"])
            .output()
            .unwrap();
        assert!(run.status.success(), "{run:?}");
        assert_eq!(String::from_utf8(run.stdout).unwrap().trim(), "42");
        module
    }
}

impl Drop for Functions {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn converts_complete_functions_without_cargo_and_preserves_visibility_and_branches() {
    let project = Functions::new("branches");
    let output = project.convert(
        r#"
        pub fn clamp(x: i32, lo: i32, hi: i32) -> i32 {
            if x < lo { lo } else if x > hi { hi } else { x }
        }
        fn choose(x: i32, enabled: bool) -> bool {
            let small: bool = x < 0x2a_i32;
            return !small && enabled || x == -2147483648;
        }
        "#,
        &[],
    );
    let module = project.run(
        output,
        r#"fn main() -> i32 {
        if !choose(-2147483648, false) || choose(41, true) || choose(42, false) { return 1; }
        if !choose(42, true) || clamp(0, 7, 9) != 7 || clamp(8, 7, 9) != 8 { return 2; }
        return clamp(90, 5, 42);
    }"#,
    );
    assert!(module.starts_with("pub fn clamp("));
    assert!(module.contains("\nfn choose("));
}

#[test]
fn requires_explicit_checked_arithmetic_and_preserves_precedence_and_short_circuiting() {
    let project = Functions::new("arithmetic");
    let rust = r#"
        fn amount(x: i32, b: i32) -> i32 {
            let a = (x + b) * 2;
            if b == 0 || x % b == 0 { a } else { -x - 4 / b }
        }"#;
    let denied = project.convert(rust, &[]);
    assert_eq!(denied.status.code(), Some(1));
    assert!(denied.stdout.is_empty());
    assert!(String::from_utf8_lossy(&denied.stderr).contains("--checked-arithmetic"));
    let output = project.convert(rust, &["--checked-arithmetic"]);
    project.run(
        output,
        r#"fn main() -> i32 {
        if amount(9, 2) != -11 || amount(12, 3) != 30 { return 0; }
        return amount(21, 0);
    }"#,
    );
}

#[test]
fn unsupported_or_invalid_rust_never_emits_a_partial_module() {
    let project = Functions::new("reject");
    for (source, expected) in [
        ("use std::sync::Mutex;", "standalone"),
        ("struct Hidden;", "standalone"),
        ("pub(crate) fn f() -> i32 { 1 }", "visibility"),
        ("unsafe fn f() -> bool { true }", "unsafe"),
        ("extern \"C\" fn f() -> bool { true }", "external"),
        ("fn f() -> i32 { unsafe { 1 } }", "unsafe"),
        ("fn f<'a>(x: &'a i32) -> i32 { *x }", "lifetimes"),
        ("fn f<T: Copy>() -> i32 { 1 }", "trait bounds"),
        ("fn f(x: i32) -> i32 where i32: Send { x }", "trait bounds"),
        ("fn f(x: &bool) -> bool { *x }", "references"),
        ("async fn f() -> bool { true }", "async"),
        ("fn f() -> i32 { lock.lock() }", "synchronization"),
        (
            "fn f() -> i32 { std::thread::spawn(|| 2) }",
            "synchronization",
        ),
        ("#[cfg(unix)] fn f() -> i32 { 1 }", "attributes"),
        ("fn f(#[cfg(unix)] x: i32) -> i32 { x }", "attributes"),
        ("fn f() -> i32 { let mut x = 1; x }", "immutable"),
        ("fn f() -> i32 { let x = 42; x; }", "semicolon"),
        ("fn f() -> i32 { todo!() }", "scalar"),
        ("fn f() -> i32 { 500u32 }", "literals"),
        ("fn f() -> i32 { true }", "type checking"),
        ("fn f() -> i32 { 2147483648 }", "type checking"),
        ("fn f() -> bool { missing }", "type checking"),
        ("fn f(x: i32) -> i32 { !x }", "type checking"),
        ("fn f(x: bool) -> i32 {", "line"),
    ] {
        let result = project.convert(&format!("fn first() -> i32 {{ 42 }}\n{source}"), &[]);
        assert_eq!(result.status.code(), Some(1), "{source}: {result:?}");
        assert!(result.stdout.is_empty(), "{source}");
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains("input.rs") && error.contains(expected),
            "{source}: {error}"
        );
    }
    assert_eq!(fs::read_dir(&project.0).unwrap().count(), 1);
}

#[test]
fn bounds_conversion_and_rejects_ambiguous_output_options() {
    let project = Functions::new("limits");
    let exact: String = (0..32).map(|i| format!("fn f{i}()->i32{{1}}\n")).collect();
    let accepted = project.convert(&exact, &[]);
    assert!(accepted.status.success(), "{accepted:?}");
    for (source, expected) in [
        (" ".repeat(65537), "64 KiB"),
        (format!("{exact};"), "256 tokens"),
        (
            format!("fn f()->i32{{{}1{}}}", "(".repeat(25), ")".repeat(25)),
            "nested groups",
        ),
    ] {
        let result = project.convert(&source, &[]);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(expected),
            "{result:?}"
        );
    }
    for flags in [
        &["--emit-oxid"][..],
        &["--message-format=json"],
        &["--checked-arithmetic", "--checked-arithmetic"],
    ] {
        let result = project.convert("fn f()->i32{42}", flags);
        assert_eq!(result.status.code(), Some(1));
        assert!(result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Usage:"));
    }
}
