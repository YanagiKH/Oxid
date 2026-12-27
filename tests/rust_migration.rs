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
        assert!(output.stderr.is_empty(), "{output:?}");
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
        ("fn f(mut x: i32) -> i32 { x }", "immutable"),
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

#[test]
fn local_calls_preserve_forward_declarations_recursion_and_short_circuiting() {
    let project = Functions::new("calls");
    let output = project.convert(
        r#"
        pub fn total(n: i32, enabled: bool) -> i32 {
            let present = enabled && divides(42, n);
            if present { add(sum(n), sum(n)) } else { 0 }
        }
        fn add(x: i32, y: i32) -> i32 { x + y }
        fn divides(x: i32, y: i32) -> bool { x % y == 0 }
        fn sum(n: i32) -> i32 {
            if n <= 0 { 0 } else { add(n, sum(n - 1)) }
        }
        "#,
        &["--checked-arithmetic"],
    );
    let module = project.run(
        output,
        r#"fn main() -> i32 {
            if total(0, false) != 0 || total(5, true) != 0 { return 1; }
            return total(6, true);
        }"#,
    );
    assert!(module.contains("return add(sum(n), sum(n));"));
    fs::write(project.0.join("math.ox"), module).unwrap();
    fs::write(
        project.0.join("main.ox"),
        "mod math; fn main() -> i32 { return crate::math::total(6, true); }",
    )
    .unwrap();
    let actual = Command::new(env!("CARGO_BIN_EXE_oxid"))
        .current_dir(&project.0)
        .args(["run", "main.ox", "--edition=typed-preview"])
        .output()
        .unwrap();
    assert!(actual.status.success(), "{actual:?}");
    assert_eq!(actual.stdout, b"42\n");
}

#[test]
fn calls_cannot_escape_the_file_or_bypass_types_and_shadowing() {
    let project = Functions::new("call-errors");
    for (function, expected) in [
        ("fn f() -> i32 { external(42) }", "in this file"),
        ("fn f() -> i32 { crate::local(42) }", "qualified calls"),
        ("fn f() -> i32 { local::<i32>(42) }", "qualified calls"),
        ("fn f() -> i32 { local() }", "argument count"),
        ("fn f() -> i32 { local(true) }", "type checking"),
        ("fn f() -> bool { local(1) }", "type checking"),
        ("fn f(local: i32) -> i32 { local(1) }", "local bindings"),
        (
            "fn f() -> i32 { let local = 7; local(1) }",
            "local bindings",
        ),
        ("fn f() -> i32 { let op = local; op(1) }", "local bindings"),
        ("fn f() -> i32 { (local)(42) }", "indirect calls"),
        ("fn f() -> i32 { local(40 + 2) }", "--checked-arithmetic"),
        (
            "fn f(x: i32, x: i32) -> i32 { local(x) }",
            "duplicate parameter",
        ),
        ("fn local() -> i32 { 0 }", "duplicate function"),
        ("fn f() -> i32 { local(unsafe { 42 }) }", "unsafe blocks"),
    ] {
        let rust = format!("fn local(n: i32) -> i32 {{ n }}\n{function}");
        let result = project.convert(&rust, &[]);
        assert_eq!(result.status.code(), Some(1), "{function}: {result:?}");
        assert!(result.stdout.is_empty());
        let error = String::from_utf8_lossy(&result.stderr);
        assert!(
            error.contains("line 2") || error.contains("type checking"),
            "{error}"
        );
        assert!(error.contains(expected), "{function}: {error}");
    }
}

#[test]
fn mutable_locals_and_conditional_returns_work_without_arithmetic() {
    let project = Functions::new("mutable-bool");
    let rust = r#"
    pub fn choose(enabled: bool, active: bool) -> i32 {
        let mut ready: bool = enabled;
        if !active { ready = false; } else if !enabled { return 42; }
        if ready { return 41; }
        1
    }"#;
    let module = project.run(
        project.convert(rust,&[]),
        "fn main() -> i32 { if choose(false,true) != 42 { return 0; } return choose(true,true) + choose(true,false); }",
    );
    assert!(module.contains("let mut ready: bool = enabled;"));
}

#[test]
fn checked_assignments_and_nested_loops_restore_each_block_scope() {
    let project = Functions::new("loop-transfer");
    let rust = r#"
    fn accumulate(limit: i32) -> i32 {
        let mut total = 0;
        for i in 0..limit {
            let mut left = i;
            while left > 0 {
                left -= 1;
                if left == 2 { continue; }
                if left == 1 { break; }
                total += 2;
            }
        }
        let mut left = total;
        left *= 10;
        left /= 2;
        left %= 11;
        left
    }"#;
    let unchecked = project.convert(rust, &[]);
    assert!(!unchecked.status.success() && unchecked.stdout.is_empty());
    assert!(String::from_utf8_lossy(&unchecked.stderr).contains("--checked-arithmetic"));
    project.run(
        project.convert(rust, &["--checked-arithmetic"]),
        "fn main() -> i32 { return accumulate(4) + accumulate(-3) + 32; }",
    );
}

#[test]
fn unsupported_assignment_targets_and_loop_transfers_never_emit_partial_output() {
    let project = Functions::new("bad-controls");
    for (statement, expected) in [
        ("let x = 1; x = 2;", "mutable scalar local"),
        ("let mut x = 1; let x = 2;", "shadowed"),
        ("let mut x = 1; for x in 0..2 {}", "shadowed"),
        ("for i in 0..2 { i = 1; }", "mutable scalar local"),
        ("for i in 0..=2 {}", "half-open"),
        ("for i in 1.. {}", "half-open"),
        ("for i in items {}", "half-open"),
        ("'outer: while true { break 'outer; }", "labeled loop"),
        ("while true { break 1; }", "labeled loop"),
        ("break;", "labeled loop"),
        ("continue;", "labeled loop"),
        ("if true { let mut x = 3; } x = 1;", "mutable scalar local"),
        ("let mut x = 1; x[0] = 4;", "mutable scalar local"),
        ("let mut x = 1; x = true;", "type checking"),
        ("let mut x = 1; x <<= 1;", "statement operator"),
        ("while true { unsafe { call(); } }", "manual review"),
    ] {
        let source = format!("fn ok()->i32{{42}} fn bad()->i32{{{statement} 0}}");
        let result = project.convert(&source, &["--checked-arithmetic"]);
        assert!(
            !result.status.success() && result.stdout.is_empty(),
            "{statement}"
        );
        let message = String::from_utf8_lossy(&result.stderr);
        assert!(message.contains(expected), "{statement}: {message}");
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn compare_migrated_calls_with_rust_after_source_removal() {
    // Compile and translate the same tokens. Use Rust's own results as
    // expectations for the interpreter and each relocated native executable.
    macro_rules! reference {
        ($($function:item)*) => {
            $($function)*
            const SOURCE: &str = stringify!($($function)*);
        }
    }
    reference! {
        pub fn evaluate(n: i32, divisor: i32) -> i32 {
            if divisor != 0 && divides(n, divisor) {
                sum(n)
            } else {
                fallback(n)
            }
        }
        fn divides(n: i32, d: i32) -> bool { n % d == 0 }
        fn sum(n: i32) -> i32 {
            if n <= 0 { 0 } else { n + sum(n - 1) }
        }
        fn fallback(n: i32) -> i32 { if n < 0 { -1 } else { 0 } }
        fn sum_odd(n: i32) -> i32 {
            if n < 0 { return -1; }
            let mut result = 0;
            for i in 0..n {
                if i % 2 == 0 { continue; }
                if i > 5 { break; }
                result += i;
            }
            while result > 7 { result -= 3; }
            result
        }
    }
    let project = Functions::new("native-calls");
    let output = project.convert(SOURCE, &["--checked-arithmetic"]);
    let mut main = String::from("fn main() -> i32 {\n");
    for n in -4..=8 {
        let reference = sum_odd(n);
        main.push_str(&format!(
            "    if sum_odd({n}) != {reference} {{ return 2; }}\n"
        ));
        for divisor in [-2, 0, 1, 2, 3] {
            let expected = evaluate(n, divisor);
            main.push_str(&format!(
                "    if evaluate({n}, {divisor}) != {expected} {{ return 1; }}\n"
            ));
        }
    }
    main.push_str("    return 42;\n}");
    compare_deployed(project, output, &main, "native-deployment");
}

fn compare_deployed(project: Functions, output: std::process::Output, main: &str, name: &str) {
    project.run(output, main);
    fs::write(
        project.0.join("oxid.toml"),
        r#"[project]
name = "migrated"
edition = "typed-preview"
entry = "generated.ox"
[build]
entry-mode = "result"
[execution]
policy = "hosted"
"#,
    )
    .unwrap();
    let deployment = Functions::new(name);
    for profile in ["dev", "release"] {
        let built = Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(&project.0)
            .args(["build", "--profile", profile])
            .env(
                "OXID_LLVM_BIN",
                std::env::var_os("OXID_TEST_LLVM_BIN").unwrap(),
            )
            .output()
            .unwrap();
        assert!(built.status.success(), "{built:?}");
        fs::copy(
            project
                .0
                .join(".oxid/bin")
                .join(format!("migrated{}", std::env::consts::EXE_SUFFIX)),
            deployment
                .0
                .join(format!("{profile}{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    drop(project);
    for profile in ["dev", "release"] {
        let ran = Command::new(
            deployment
                .0
                .join(format!("{profile}{}", std::env::consts::EXE_SUFFIX)),
        )
        .current_dir(&deployment.0)
        .output()
        .unwrap();
        assert!(ran.status.success() && ran.stderr.is_empty(), "{ran:?}");
        assert_eq!(ran.stdout, b"42\n");
    }
}

#[test]
fn private_modules_use_explicit_files_and_resolve_each_call_in_its_original_scope() {
    let project = Functions::new("module-paths");
    fs::create_dir_all(project.0.join("math/terms")).unwrap();
    fs::write(
        project.0.join("math.rs"),
        r#"
        mod terms;
        use self::terms::twice as scale;
        pub fn apply(x: i32) -> i32 { scale(x) }
        fn add(x: i32, y: i32) -> i32 { x + y }
    "#,
    )
    .unwrap();
    fs::write(
        project.0.join("math/terms/mod.rs"),
        r#"
        pub fn twice(x: i32) -> i32 { super::add(x, x) }
    "#,
    )
    .unwrap();
    let source = r#"
        use crate::math::apply as double;
        pub fn answer(math_apply: i32) -> i32 {
            let math_apply_1 = math_apply;
            self::double(math_apply_1)
        }
        mod math;
        fn math_terms_twice(x: i32) -> i32 { x }
    "#;
    let single = project.convert(source, &["--checked-arithmetic"]);
    assert!(!single.status.success() && single.stdout.is_empty());
    let output = project.convert(source, &["--modules", "--checked-arithmetic"]);
    let repeated = project.convert(source, &["--checked-arithmetic", "--modules"]);
    assert!(repeated.status.success(), "{repeated:?}");
    assert_eq!(output.stdout, repeated.stdout);
    let module = project.run(output, "fn main() -> i32 { return answer(21); }");
    assert_eq!(module.matches("pub fn ").count(), 1);
    assert!(module.contains("pub fn answer("));
    assert!(module.contains("fn math_apply_2("));
    assert!(module.contains("fn math_terms_twice_1("));
}

#[test]
fn inline_modules_can_load_children_and_reach_their_ancestors() {
    let project = Functions::new("inline");
    fs::create_dir(project.0.join("outer")).unwrap();
    fs::write(
        project.0.join("outer/leaf.rs"),
        r#"
        use super::super::value;
        pub fn read() -> i32 { value() }
    "#,
    )
    .unwrap();
    let source = r#"
        mod outer { pub mod leaf; }
        pub fn answer() -> i32 { crate::outer::leaf::read() }
        fn value() -> i32 { 42 }
    "#;
    project.run(
        project.convert(source, &["--modules"]),
        "fn main() -> i32 { return answer(); }",
    );
}

#[test]
fn unresolved_or_inaccessible_modules_never_emit_partial_results() {
    let project = Functions::new("module-failures");
    for (case, why) in [
        ("mod missing;", "missing module"),
        ("fn y(ok: i32) -> i32 { crate::ok() }", "shadows a qualified function"),
        ("mod a {} mod a {}", "duplicate name"),
        ("pub mod a {}", "public root modules"),
        ("pub(crate) mod a {}", "restricted visibility"),
        ("mod a { fn x() -> i32 { 1 } } fn y() -> i32 { a::x() }","private module"),
        ("mod a { mod b { pub fn x() -> i32 { 1 } } } use crate::a::b::x;", "private module"),
        ("mod a { pub fn x() -> i32 { 1 } } use self::a::x as ok;", "duplicate name"),
        ("mod a { pub fn x() -> i32 { 1 } } pub use self::a::x;", "private import"),
        ("use crate::missing::x;", "unknown module"),
        ("use crate::a::*;", "single function"),
        ("use super::f;", "crate root"),
        ("fn y() -> i32 { crate::ok(1) }", "argument count"),
        ("fn y() -> i32 { self::ok::<i32>() }", "generic calls"),
        ("fn y() -> i32 { std::x() }", "unknown module"),
        ("#[path = \"other.rs\"] mod a;", "attributes"),
        ("mod a { mod b { mod c { mod d { mod e { mod f { mod g { mod h { mod i {} } } } } } } } }", "8 levels"),
    ] {
        let source = format!("fn ok() -> i32 {{ 42 }} {case}");
        let result = project.convert(&source, &["--modules"]);
        assert!(!result.status.success() && result.stdout.is_empty(), "{case}: {result:?}");
        assert!(String::from_utf8_lossy(&result.stderr).contains(why), "{case}: {result:?}");
    }
    let many: String = (0..33).map(|i| format!("mod a{i} {{}} ")).collect();
    let limit = project.convert(&many, &["--modules"]);
    assert!(String::from_utf8_lossy(&limit.stderr).contains("32 modules"));
    fs::write(project.0.join("a.rs"), " ".repeat(65537)).unwrap();
    let big = project.convert("mod a;", &["--modules"]);
    assert!(String::from_utf8_lossy(&big.stderr).contains("64 KiB"));
    fs::create_dir(project.0.join("a")).unwrap();
    fs::write(project.0.join("a/mod.rs"), "pub fn ok() -> i32 { 42 }").unwrap();
    let ambiguous = project.convert("mod a;", &["--modules"]);
    assert!(String::from_utf8_lossy(&ambiguous.stderr).contains("ambiguous module"));
    for options in [
        vec!["--modules", "--modules"],
        vec!["--modules", "--message-format=json"],
    ] {
        let invalid = project.convert("fn ok() -> i32 { 42 }", &options);
        assert!(!invalid.status.success() && invalid.stdout.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn rust_modules_do_not_follow_file_or_directory_links() {
    use std::os::unix::fs::symlink;
    let project = Functions::new("module-links");
    let other = Functions::new("module-external");
    fs::write(other.0.join("mod.rs"), "pub fn secret() -> i32 { 42 }").unwrap();
    symlink(other.0.join("mod.rs"), project.0.join("file.rs")).unwrap();
    symlink(&other.0, project.0.join("dir")).unwrap();
    for source in ["mod file;", "mod dir;", "mod dir { mod file; }"] {
        let result = project.convert(source, &["--modules"]);
        assert!(!result.status.success() && result.stdout.is_empty());
        assert!(String::from_utf8_lossy(&result.stderr).contains("symbolic links"));
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn compare_migrated_modules_with_rust_after_source_removal() {
    macro_rules! reference {
        ($($item:item)*) => {
            $($item)*
            const SOURCE: &str = stringify!($($item)*);
        }
    }
    mod original {
        reference! {
            mod scale {
                pub fn twice(v: i32) -> i32 { v + v }
            }
            mod compute {
                use super::scale::twice as double;
                pub fn total(n: i32) -> i32 {
                    let mut value = 0;
                    for i in 0..n {
                        if i % 3 == 0 { continue; }
                        value += double(i);
                    }
                    value
                }
            }
            pub fn evaluate(v: i32) -> i32 { compute::total(v) }
        }
        pub const INPUT: &str = SOURCE;
    }
    use original::{evaluate, INPUT as SOURCE};
    let project = Functions::new("module-native");
    let output = project.convert(SOURCE, &["--modules", "--checked-arithmetic"]);
    let mut main = String::from("fn main() -> i32 {\n");
    for n in -3..=14 {
        main.push_str(&format!(
            "    if evaluate({n}) != {} {{ return 1; }}\n",
            evaluate(n)
        ));
    }
    main.push_str("    return 42;\n}");
    compare_deployed(project, output, &main, "module-deployment");
}

mod libraries {
    use super::*;
    use std::process::Output;

    const ENTRY: &str = "mod select;
        pub fn answer(n:i32)->i32 { select::apply(n) + base_math::one() }";
    const MATH: &str = "pub mod sums {
            pub fn add(n:i32,b:i32)->i32 { super::bump(n) + b }
        }
        fn bump(n:i32)->i32 { n + base_math::one() }";
    const BASE: &str = "fn unit()->i32 { 1 }
        pub fn one()->i32 { crate::unit() }";

    fn workspace(label: &str) -> Functions {
        let project = Functions::new(label);
        let write = |file: &str, text: &str| fs::write(project.0.join(file), text).unwrap();
        write(
            "Cargo.toml",
            "[workspace]\nresolver='2'\nmembers=['driver','math','base']",
        );
        for (name,spec,source) in [
            ("driver", "[dependencies]\nlocal-add={package='rust-math',path='../math'}\nrust-base={path='../base'}", ENTRY),
            ("math","[dependencies]\nrust-base={path='../base'}", MATH),
            ("base","[lib]\nname='base_math'", BASE),
        ] {
            fs::create_dir_all(project.0.join(name).join("src")).unwrap();
            write(&format!("{name}/Cargo.toml"),&format!("[package]\nname='rust-{name}'\nversion='0.1.0'\nedition='2021'\n{spec}\n"));
            write(&format!("{name}/src/lib.rs"),source);
        }
        write(
            "driver/src/select.rs",
            "use local_add::sums::add as sum;
            pub fn apply(n:i32)->i32 { sum(n,20) }",
        );
        lock(&project);
        project
    }

    fn lock(project: &Functions) {
        let cargo = Command::new("cargo")
            .current_dir(&project.0)
            .args(["generate-lockfile", "--offline"])
            .output()
            .unwrap();
        assert!(cargo.status.success(), "{cargo:?}");
    }

    fn migrate(project: &Functions, path: &str, extra: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(&project.0)
            .args(["migrate", "rust", "--emit-oxid", "--cargo-lib", path])
            .args(extra)
            .output()
            .unwrap()
    }

    fn convert(project: &Functions) -> Output {
        migrate(project, "driver/Cargo.toml", &["--checked-arithmetic"])
    }

    fn reject(result: Output, reason: &str) {
        assert!(
            !result.status.success() && result.stdout.is_empty(),
            "{result:?}"
        );
        assert!(
            String::from_utf8_lossy(&result.stderr).contains(reason),
            "{reason}: {result:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn cargo_progress_is_quiet_and_metadata_errors_are_preserved() {
        use std::os::unix::fs::PermissionsExt;
        let project = workspace("library metadata output");
        let tools = project.0.join("tools");
        fs::create_dir(&tools).unwrap();
        let shim = tools.join("cargo");
        fs::write(
            &shim,
            r#"#!/bin/sh
case " $* " in
  *" --quiet "*) ;;
  *) echo 'waiting for package cache' >&2 ;;
esac
if test -n "$FAIL_METADATA"; then
  echo 'metadata failure detail' >&2
  exit 1
fi
PATH="$ORIGINAL_PATH"
export PATH
exec cargo "$@"
"#,
        )
        .unwrap();
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755)).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command
            .current_dir(&project.0)
            .args([
                "migrate",
                "rust",
                "--emit-oxid",
                "--cargo-lib",
                "driver",
                "--checked-arithmetic",
            ])
            .env("ORIGINAL_PATH", std::env::var_os("PATH").unwrap())
            .env("PATH", &tools)
            .env_remove("FAIL_METADATA");
        let result = command.output().unwrap();
        assert!(
            result.status.success() && !result.stdout.is_empty() && result.stderr.is_empty(),
            "{result:?}"
        );
        let failure = command.env("FAIL_METADATA", "1").output().unwrap();
        assert!(
            String::from_utf8_lossy(&failure.stderr).contains("metadata failure detail"),
            "{failure:?}"
        );
        reject(failure, "Cargo could not read");
    }

    #[test]
    fn resolved_names_shared_dependencies_and_private_helpers_are_preserved() {
        let project = workspace("library paths");
        let lockfile = fs::read(project.0.join("Cargo.lock")).unwrap();
        let result = convert(&project);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(
            result.stdout,
            migrate(&project, "driver", &["--checked-arithmetic"]).stdout
        );
        assert!(!project.0.join("target").exists());
        assert_eq!(fs::read(project.0.join("Cargo.lock")).unwrap(), lockfile);
        let module = project.run(result, "fn main()->i32 { return answer(20); }");
        assert_eq!(module.matches("pub fn ").count(), 1);
        assert!(module.contains("pub fn answer("));
        assert_eq!(module.matches("fn ").count(), 6);
        assert!(!module.contains("::"));
        // The same dependency can be addressed by two names on different
        // edges. Its private functions must still be emitted only once.
        let path = project.0.join("math/Cargo.toml");
        let manifest = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            manifest.replace("rust-base={", "unit_value={package='rust-base',"),
        )
        .unwrap();
        fs::write(
            project.0.join("math/src/lib.rs"),
            MATH.replace("base_math::", "unit_value::"),
        )
        .unwrap();
        project.run(convert(&project), "fn main()->i32 { return answer(20); }");
    }

    #[test]
    fn only_explicit_locked_library_inputs_are_converted() {
        let project = workspace("library arguments");
        reject(migrate(&project, "driver", &[]), "--checked-arithmetic");
        for extra in ["--modules", "--cargo-lib", "--message-format=json"] {
            reject(migrate(&project, "driver", &[extra]), "Usage");
        }
        reject(migrate(&project, ".", &[]), "select a package");
        fs::remove_file(project.0.join("Cargo.lock")).unwrap();
        reject(convert(&project), "Cargo could not read");
        assert!(!project.0.join("Cargo.lock").exists());
    }

    #[test]
    fn a_rejected_library_never_leaves_a_partial_conversion() {
        let project = workspace("library rejection");
        for (path, source, reason) in [
            (
                "driver",
                "pub fn x()->i32{base_math::unit()}",
                "private module",
            ),
            (
                "driver",
                "pub fn x()->i32{local_add::bump(1)}",
                "private module",
            ),
            (
                "driver",
                "pub fn x()->i32{rust_math::sums::add(1,2)}",
                "unknown module",
            ),
            (
                "driver",
                "pub fn x()->i32{crate::base_math::one()}",
                "unknown module",
            ),
            (
                "driver",
                "pub fn x()->i32{super::base_math::one()}",
                "crate root",
            ),
            (
                "driver",
                "mod base_math {pub fn one()->i32{3}} pub fn run()->i32{base_math::one()}",
                "rename the dependency",
            ),
            (
                "driver",
                "use local_add::sums::missing;pub fn x()->i32{42}",
                "unknown module",
            ),
            (
                "driver",
                "pub fn x()->i32{base_math::one(1)}",
                "argument count",
            ),
            (
                "driver",
                "pub fn x()->i32{local_add::sums::add(true,2)}",
                "type checking",
            ),
            (
                "math",
                "mod sums { pub fn add(a:i32,b:i32)->i32{a+b} }",
                "private module",
            ),
            (
                "math",
                "pub mod sums { pub fn add(a:i32,b:i32)->i32{super::super::one()} }",
                "crate root",
            ),
            (
                "base",
                "pub fn one()->i32 { 1 } unsafe fn extra()->i32{0}",
                "unsafe",
            ),
            (
                "base",
                "pub fn one()->i32 { 1 } fn unused()->i32{local_add::sums::add(1,2)}",
                "unknown module",
            ),
        ] {
            let file = project.0.join(path).join("src/lib.rs");
            let original = fs::read(&file).unwrap();
            fs::write(&file, source).unwrap();
            reject(convert(&project), reason);
            fs::write(&file, original).unwrap();
        }
        fs::write(
            project.0.join("base/build.rs"),
            "compile_error!(\"do not build\");",
        )
        .unwrap();
        reject(convert(&project), "build scripts");
        assert!(!project.0.join("target").exists());
    }

    #[test]
    fn conditional_or_optional_edges_require_review_even_when_inactive() {
        let project = workspace("library edges");
        let path = project.0.join("math/Cargo.toml");
        let manifest = fs::read_to_string(&path).unwrap();
        for spec in [
            manifest.replace("path=", "optional=true,path="),
            manifest.replace("[dependencies]", "[target.'cfg(windows)'.dependencies]"),
        ] {
            fs::write(&path, spec).unwrap();
            lock(&project);
            reject(convert(&project), "unconditional");
        }
    }

    #[test]
    fn local_renames_follow_assignments_loop_indices_and_qualified_calls() {
        let project = workspace("library bindings");
        fs::write(
            project.0.join("driver/src/lib.rs"),
            r#"
            pub fn step(x:i32)->i32 { x+1 }
            pub fn offset(x:i32)->i32 { x }
            pub fn answer(step:i32)->i32 {
                let local_1 = crate::step(step);
                let mut answer = local_1;
                for offset in 0..2 {
                    answer += crate::offset(offset);
                }
                answer
            }
        "#,
        )
        .unwrap();
        let module = project.run(convert(&project), "fn main()->i32 { return answer(40); }");
        assert!(module.contains("pub fn step("));
        assert!(module.contains("let local_1 = step("));
        fs::write(
            project.0.join("driver/src/lib.rs"),
            "pub fn step(x:i32)->i32{x} pub fn answer(step:i32)->i32 {step(1)}",
        )
        .unwrap();
        reject(convert(&project), "calls through local bindings");
    }

    #[test]
    fn library_limit_includes_the_entry_and_generated_names_avoid_collisions() {
        let project = Functions::new("library count");
        fs::write(
            project.0.join("Cargo.toml"),
            "[workspace]\nresolver='2'\nmembers=['lib*']",
        )
        .unwrap();
        for i in 0..=16 {
            let dir = project.0.join(format!("lib{i}"));
            fs::create_dir_all(dir.join("src")).unwrap();
            let mut manifest =
                format!("[package]\nname='lib{i}'\nversion='1.0.0'\nedition='2021'\n");
            let mut body = if i == 0 {
                "pub fn value(x:i32)->i32{x}".to_string()
            } else {
                manifest.push_str(&format!(
                    "[dependencies]\nprior={{package='lib{0}',path='../lib{0}'}}",
                    i - 1
                ));
                "pub fn value(dep1_value:i32)->i32 {prior::value(dep1_value)}".to_string()
            };
            if i == 15 {
                body.push_str(" pub fn dep1_value(x:i32)->i32 { x }");
            }
            fs::write(dir.join("Cargo.toml"), manifest).unwrap();
            fs::write(dir.join("src/lib.rs"), body).unwrap();
        }
        lock(&project);
        project.run(
            migrate(&project, "lib15", &[]),
            "fn main()->i32 { return value(dep1_value(42)); }",
        );
        reject(migrate(&project, "lib16", &[]), "at most 16 libraries");
    }

    #[cfg(unix)]
    #[test]
    fn library_root_sources_cannot_follow_symbolic_links() {
        let project = workspace("library links");
        let file = project.0.join("base/src/lib.rs");
        let elsewhere = project.0.join("copy.rs");
        fs::rename(&file, &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        reject(convert(&project), "symbolic links");
    }

    #[test]
    #[ignore = "requires LLVM 19.1.7"]
    fn compare_migrated_libraries_with_cargo_after_source_removal() {
        let project = workspace("library native");
        fs::write(
            project.0.join("driver/src/main.rs"),
            "fn main() { println!(\"{}\",rust_driver::answer(20)); }",
        )
        .unwrap();
        let original = Command::new("cargo")
            .current_dir(&project.0)
            .args([
                "run",
                "--offline",
                "--quiet",
                "--locked",
                "-p",
                "rust-driver",
            ])
            .env("CARGO_TARGET_DIR", project.0.join("target"))
            .output()
            .unwrap();
        assert!(original.status.success(), "{original:?}");
        assert_eq!(String::from_utf8(original.stdout).unwrap().trim(), "42");
        let output = convert(&project);
        for dir in ["driver", "math", "base", "target"] {
            fs::remove_dir_all(project.0.join(dir)).unwrap();
        }
        compare_deployed(
            project,
            output,
            "fn main()->i32 { return answer(20); }",
            "library installed",
        );
    }
}
