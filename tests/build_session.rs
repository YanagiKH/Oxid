//! A project may request several complete builds in one compiler process.
#![cfg(any(
    target_os = "linux",
    target_os = "macos",
    all(windows, target_arch = "x86_64")
))]

use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdout, Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Project(PathBuf);
impl Project {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-build-session-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let project = Self(root);
        project.write("app/oxid.toml", MANIFEST);
        project.write("app/main.ox", MAIN);
        project.write("app/math.ox", ONE);
        project
    }
    fn write(&self, path: &str, body: &str) {
        let file = self.0.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, body).unwrap();
    }
    fn command(&self) -> Command {
        let mut c = Command::new(env!("CARGO_BIN_EXE_oxid"));
        c.current_dir(self.0.join("app"))
            .env_remove("OXID_PATH")
            .env("OXID_CACHE_DIR", self.0.join("cache"));
        c
    }
    fn start(&self, flags: &[&str]) -> Session {
        let mut command = self.command();
        if let Some(llvm) = std::env::var_os("OXID_TEST_LLVM_BIN") {
            command.env("OXID_LLVM_BIN", llvm);
        }
        let mut child = command
            .args(["build", "--session", "--message-format=json"])
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Session {
            child,
            stdout,
            reused_graphs: 0,
            reused_functions: 0,
        }
    }
    fn run(&self) -> Vec<u8> {
        let output = Command::new(
            self.0
                .join("app/.oxid/bin")
                .join(format!("sample{}", std::env::consts::EXE_SUFFIX)),
        )
        .current_dir(&self.0)
        .output()
        .unwrap();
        assert!(
            output.status.success() && output.stderr.is_empty(),
            "{output:?}"
        );
        output.stdout
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
struct Session {
    child: Child,
    stdout: BufReader<ChildStdout>,
    reused_graphs: u64,
    reused_functions: u64,
}
impl Session {
    fn request(&mut self, line: &[u8]) {
        self.child.stdin.as_mut().unwrap().write_all(line).unwrap();
    }
    fn response(&mut self, ok: bool, parsed: usize, reused: usize) -> Vec<Value> {
        let mut records = Vec::new();
        loop {
            let mut line = String::new();
            assert_ne!(self.stdout.read_line(&mut line).unwrap(), 0, "{records:?}");
            let value: Value = serde_json::from_str(&line).unwrap();
            if value["kind"] == "build-session" {
                assert_eq!(value["success"], ok, "{records:?}");
                assert_eq!(value["parsed_modules"], parsed, "{value:?}");
                assert_eq!(value["reused_modules"], reused, "{value:?}");
                self.reused_graphs = value["reused_graphs"]
                    .as_u64()
                    .expect("session graph count");
                self.reused_functions = value["reused_functions"]
                    .as_u64()
                    .expect("session type count");
                if reused == 0 {
                    assert_eq!(self.reused_graphs, 0);
                }
                return records;
            }
            records.push(value);
        }
    }
    fn finish(mut self, ok: bool) {
        drop(self.child.stdin.take());
        let result = self.child.wait_with_output().unwrap();
        assert_eq!(result.status.success(), ok, "{result:?}");
        assert!(result.stderr.is_empty(), "{result:?}");
    }
}

const MANIFEST: &str = "[project]\nname=\"sample\"\nedition=\"typed-preview\"\nentry=\"main.ox\"\n[build]\nentry-mode=\"result\"\n";
const MAIN: &str = "mod math;fn main()->i32{return crate::math::value();}";
const ONE: &str = "pub fn value()->i32{return 41;}";
const TWO: &str = "pub fn value()->i32{return 42;}";

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn type_cache_tracks_single_file_edits_and_direct_signature_changes() {
    let project = Project::new();
    let source = "fn main()->i32{return twice();}fn twice()->i32{return item()+item();}fn item()->i32{return 20;}";
    project.write("app/main.ox", source);
    let mut session = project.start(&[]);
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 0);
    assert_eq!(project.run(), b"40\n");

    project.write("app/main.ox", &source.replace("20", "21"));
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 2);
    assert_eq!(project.run(), b"42\n");

    session.request(b"\n");
    session.response(true, 0, 1);
    assert_eq!(session.reused_graphs, 1);
    assert_eq!(session.reused_functions, 0);

    // Only the caller of twice remains valid when item changes its result.
    project.write(
        "app/main.ox",
        &source.replace("item()->i32{return 20", "item()->bool{return true"),
    );
    session.request(b"\n");
    let failed = session.response(false, 1, 0);
    assert_eq!(session.reused_functions, 1);
    assert_eq!(project.run(), b"42\n");
    session.request(b"\n");
    assert_eq!(session.response(false, 0, 1), failed);
    assert_eq!(session.reused_functions, 0);
    project.write("app/main.ox", source);
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(project.run(), b"40\n");
    session.finish(true);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn reused_function_types_preserve_current_source_positions_in_native_diagnostics() {
    let project = Project::new();
    let division = "pub fn value()->i32 {\n    return 1 / 0;\n}\n";
    for profile in ["dev", "release"] {
        project.write("app/math.ox", division);
        let mut session = project.start(&["--profile", profile, "--reproducible"]);
        session.response(true, 2, 0);
        for (prefix, line) in [("// note\n", 3), ("\n\n\n", 5), ("", 2)] {
            project.write("app/math.ox", &format!("{prefix}{division}"));
            session.request(b"\n");
            session.response(true, 1, 1);
            assert_eq!(session.reused_functions, 2);
            assert_eq!(session.reused_graphs, 0);
            let native = Command::new(
                project
                    .0
                    .join("app/.oxid/bin")
                    .join(format!("sample{}", std::env::consts::EXE_SUFFIX)),
            )
            .output()
            .unwrap();
            let reference = project.command().arg("run").output().unwrap();
            for result in [native, reference] {
                assert_eq!(result.status.code(), Some(1), "{result:?}");
                let message = String::from_utf8(result.stderr).unwrap();
                assert!(
                    message.contains("E0607")
                        && message.trim_end().ends_with(&format!("math.ox:{line}:14")),
                    "{message}"
                );
            }
        }
        session.finish(true);
    }
}

#[test]
fn semantic_errors_recheck_reused_modules_and_partial_parses_cannot_shift_the_cache() {
    let project = Project::new();
    project.write("app/math.ox", "pub fn value()->bool{return true;}");
    let mut session = project.start(&[]);
    let first = session.response(false, 2, 0);
    session.request(b"\r\n");
    assert_eq!(session.response(false, 0, 2), first);
    project.write("app/math.ox", "pub fn missing()->i32{return 2;}");
    session.request(b"\n");
    let changed = session.response(false, 1, 1);
    assert_ne!(first, changed);
    project.write("app/main.ox", "fn main( {");
    session.request(b"\n");
    session.response(false, 0, 0);
    project.write("app/main.ox", MAIN);
    session.request(b"\n");
    assert_eq!(session.response(false, 2, 0), changed);
    session.finish(false);
}

#[test]
fn malformed_requests_and_ambiguous_options_do_not_start_another_build() {
    let project = Project::new();
    project.write("app/main.ox", "fn main()->i32{return unknown;}");
    for flag in ["--session", "--session=true", "--profile", "--workspace"] {
        let out = project
            .command()
            .args(["build", "--session", flag, "--message-format=json"])
            .output()
            .unwrap();
        assert!(
            !out.status.success()
                && !String::from_utf8_lossy(&out.stdout).contains("build-session"),
            "{out:?}"
        );
    }
    let mut session = project.start(&[]);
    session.response(false, 1, 0);
    session.request(b"text\n");
    let mut message = String::new();
    session.stdout.read_line(&mut message).unwrap();
    assert!(message.contains("send an empty line"), "{message}");
    session.finish(false);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn rebuilds_recheck_source_bytes_lock_and_visibility_and_preserve_the_last_good_binary() {
    let project = Project::new();
    let mut session = project.start(&["--timings", "--profile=release", "--reproducible"]);
    session.response(true, 2, 0);
    assert_eq!(project.run(), b"41\n");
    project.write("app/math.ox", TWO);
    session.request(b"\n");
    session.response(true, 1, 1);
    assert_eq!(session.reused_functions, 1);
    assert_eq!(project.run(), b"42\n");
    project.write("app/math.ox", "fn value()->i32{return 43;}");
    session.request(b"\n");
    session.response(false, 1, 1);
    assert_eq!(project.run(), b"42\n");
    project.write("app/math.ox", ONE);
    session.request(b"\n");
    session.response(true, 1, 1);
    assert_eq!(project.run(), b"41\n");
    session.finish(true);

    project.write(
        "app/oxid.toml",
        &format!("{MANIFEST}[dependencies]\nmath=\"../math\"\n"),
    );
    project.write(
        "app/main.ox",
        "use crate::math::value;fn main()->i32{return value();}",
    );
    project.write(
        "math/oxid.toml",
        "[project]\nname=\"math\"\nedition=\"typed-preview\"\n",
    );
    project.write("math/src/lib.ox", ONE);
    assert!(project
        .command()
        .args(["lock", "--offline"])
        .status()
        .unwrap()
        .success());
    let mut session = project.start(&["--frozen", "--incremental"]);
    session.response(true, 2, 0);
    session.request(b"\n");
    session.response(true, 0, 2);
    assert_eq!(session.reused_graphs, 1);
    project.write("math/src/lib.ox", TWO);
    session.request(b"\n");
    let records = session.response(false, 1, 1);
    assert!(
        records.iter().any(|row| row.to_string().contains("lock")),
        "{records:?}"
    );
    assert_eq!(project.run(), b"41\n");
    assert!(project
        .command()
        .args(["lock", "--update"])
        .status()
        .unwrap()
        .success());
    session.request(b"\n");
    session.response(true, 2, 0);
    assert_eq!(project.run(), b"42\n");
    session.finish(true);
}

fn workspace() -> Project {
    let project = Project::new();
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"math\"]\n",
    );
    project.write(
        "app/oxid.toml",
        &format!("{MANIFEST}[dependencies]\nmath=\"../math\"\n"),
    );
    project.write(
        "app/main.ox",
        "use crate::math::value;fn main()->i32{return value();}",
    );
    project.write(
        "math/oxid.toml",
        "[project]\nname=\"math\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    );
    project.write("math/src/lib.ox", ONE);
    project
}

#[test]
fn workspace_sessions_recheck_each_dependency_graph_and_member_selection() {
    let project = workspace();
    project.write("math/src/lib.ox", "pub fn value()->bool{return true;}");
    let mut session = project.start(&["--workspace"]);
    let first = session.response(false, 3, 0);
    session.request(b"\n");
    assert_eq!(session.response(false, 0, 3), first);
    project.write("math/src/lib.ox", "pub fn renamed()->i32{return 0;}");
    session.request(b"\n");
    assert_ne!(session.response(false, 2, 1), first);
    session.finish(false);

    let mut session = project.start(&["--package=sample"]);
    let selected = session.response(false, 2, 0);
    session.request(b"\n");
    assert_eq!(session.response(false, 0, 2), selected);
    project.write("math/src/lib.ox", "pub fn value()->bool{return true;}");
    session.request(b"\n");
    assert_ne!(session.response(false, 1, 1), selected);
    session.finish(false);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn workspace_sessions_validate_unselected_members_of_a_shared_lock() {
    let project = workspace();
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"math\",\"extra\"]\n",
    );
    project.write(
        "extra/oxid.toml",
        "[project]\nname=\"extra\"\nedition=\"typed-preview\"\nkind=\"lib\"\n[dependencies]\nhelper=\"../helper\"\n",
    );
    project.write("extra/src/lib.ox", ONE);
    project.write(
        "helper/oxid.toml",
        "[project]\nname=\"helper\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    );
    project.write("helper/src/lib.ox", ONE);
    assert!(project.command().arg("lock").status().unwrap().success());
    let mut session = project.start(&["--package=sample", "--frozen"]);
    session.response(true, 5, 0);
    session.request(b"\n");
    session.response(true, 0, 5);
    project.write("extra/src/lib.ox", TWO);
    session.request(b"\n");
    // A root can change, but its imported sources are covered by the shared lock.
    session.response(true, 1, 4);
    assert_eq!(session.reused_graphs, 1);
    project.write("helper/src/lib.ox", TWO);
    session.request(b"\n");
    let records = session.response(false, 1, 4);
    assert!(
        records.iter().any(|row| row.to_string().contains("lock")),
        "{records:?}"
    );
    assert_eq!(project.run(), b"41\n");
    project.write("helper/src/lib.ox", ONE);
    session.request(b"\n");
    session.response(true, 5, 0);
    assert_eq!(project.run(), b"41\n");
    session.finish(true);
}

#[test]
fn invalid_parallelism_is_rejected_before_a_build_request() {
    let project = workspace();
    for flags in [
        &["--jobs"][..],
        &["--jobs=0"],
        &["--jobs=1", "--jobs", "2"],
        &["--jobs", "--offline", "2"],
        &["--jobs", "-1"],
        &["--jobs=2.5"],
        &["--jobs=18446744073709551616"],
    ] {
        let output = project
            .command()
            .args(["build", "--session", "--workspace", "--message-format=json"])
            .args(flags)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(
            !output.status.success() && text.contains("--jobs") && !text.contains("build-session"),
            "{text}"
        );
    }
    assert!(!project.0.join("app/.oxid").exists());
}

#[cfg(unix)]
#[test]
fn unchanged_text_cannot_bypass_dependency_path_validation() {
    let project = workspace();
    let bad = "pub fn value()->bool{return true;}";
    project.write("math/src/lib.ox", bad);
    let mut session = project.start(&["--workspace", "--jobs=2"]);
    let first = session.response(false, 3, 0);
    session.request(b"\n");
    assert_eq!(session.response(false, 0, 3), first);
    project.write("outside.ox", bad);
    let lib = project.0.join("math/src/lib.ox");
    fs::remove_file(&lib).unwrap();
    std::os::unix::fs::symlink(project.0.join("outside.ox"), &lib).unwrap();
    session.request(b"\n");
    let refused = session.response(false, 0, 0);
    assert!(
        refused
            .iter()
            .any(|row| row.to_string().contains("symbolic link")),
        "{refused:?}"
    );
    fs::remove_file(&lib).unwrap();
    project.write("math/src/lib.ox", bad);
    session.request(b"\n");
    assert_eq!(session.response(false, 3, 0), first);
    session.finish(false);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn parallel_rebuilds_keep_a_later_semantic_failure_from_replacing_any_binary() {
    let project = workspace();
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"extra\",\"math\"]\n",
    );
    project.write("extra/oxid.toml", &MANIFEST.replace("sample", "extra"));
    project.write("extra/main.ox", "fn main()->i32{return 7;}");
    let mut session = project.start(&["--workspace", "--jobs", "2"]);
    let first = session.response(true, 4, 0);
    let order = |rows: &[Value]| {
        rows.iter()
            .filter_map(|row| row["member"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    assert_eq!(order(&first), ["app", "extra", "math"]);
    session.request(b"\n");
    session.response(true, 0, 4);
    assert_eq!(session.reused_graphs, 2);
    project.write("extra/main.ox", "fn main()->i32{return 8;}");
    session.request(b"\n");
    session.response(true, 1, 3);
    assert_eq!(session.reused_graphs, 1);
    assert_eq!(project.run(), b"41\n");
    project.write("math/src/lib.ox", TWO);
    project.write("extra/main.ox", "fn main()->i32{return false;}");
    session.request(b"\n");
    session.response(false, 3, 1);
    assert_eq!(session.reused_functions, 1);
    assert_eq!(project.run(), b"41\n");
    project.write("extra/main.ox", "fn main()->i32{return 7;}");
    session.request(b"\n");
    let next = session.response(true, 1, 3);
    assert_eq!(order(&next), order(&first));
    // The first graph was fully checked before the later member failed.
    assert_eq!(session.reused_graphs, 1);
    assert_eq!(project.run(), b"42\n");
    session.finish(true);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn unchanged_sources_still_require_the_same_namespace_and_execution_settings() {
    let project = workspace();
    let mut session = project.start(&["--package=sample"]);
    session.response(true, 2, 0);
    session.request(b"\n");
    session.response(true, 0, 2);
    assert_eq!(session.reused_graphs, 1);

    let app = format!("{MANIFEST}[dependencies]\nmath=\"../math\"\n");
    project.write("app/oxid.toml", &app.replace("math=", "other="));
    session.request(b"\n");
    session.response(false, 0, 2);
    assert_eq!(session.reused_graphs, 0);
    assert_eq!(project.run(), b"41\n");

    project.write("app/oxid.toml", &app);
    session.request(b"\n");
    session.response(true, 0, 2);
    assert_eq!(session.reused_graphs, 0);
    project.write(
        "app/oxid.toml",
        &format!("{app}[execution]\npolicy=\"hosted\"\n"),
    );
    session.request(b"\n");
    session.response(true, 0, 2);
    assert_eq!(session.reused_graphs, 0);
    session.request(b"\n");
    session.response(true, 0, 2);
    assert_eq!(session.reused_graphs, 1);
    assert_eq!(project.run(), b"41\n");
    session.finish(true);
}

#[test]
fn package_check_and_run_accept_large_graphs_but_keep_individual_file_limits() {
    let project = Project::new();
    let padding = format!(
        "{}{}",
        format!("/*{}*/", " ".repeat(50000)).repeat(10),
        "/**/ ".repeat(26000)
    );
    project.write("app/main.ox", &format!("{padding}{MAIN}"));
    project.write("app/math.ox", &format!("{padding}{TWO}"));
    for command in ["check", "run"] {
        let result = project.command().arg(command).output().unwrap();
        assert!(result.status.success(), "{result:?}");
        if command == "run" {
            assert_eq!(result.stdout, b"42\n");
        }
    }
    for (text, stage) in [
        (" ".repeat(1_048_577), "source"),
        (format!("{}{}", "/**/ ".repeat(50000), TWO), "lex"),
    ] {
        project.write("app/math.ox", &text);
        let result = project
            .command()
            .args(["check", "--message-format=json"])
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(
            output.contains("\"code\":\"E0400\"")
                && output.contains(&format!("\"stage\":\"{stage}\"")),
            "{output}"
        );
    }
}

/// Exercise real control flow and inter-module calls. No comments or blank
/// lines contribute to this workload's source size.
fn tariff_project() -> Project {
    tariff_tables(false)
}

fn tariff_tables(borrowed: bool) -> Project {
    use std::fmt::Write as _;
    let project = Project::new();
    project.write(
        "app/oxid.toml",
        &format!("{MANIFEST}[execution]\npolicy=\"hosted\"\n"),
    );
    let mut main = String::new();
    let mut lines = 0;
    for zone in 0..88 {
        writeln!(main, "mod zone_{zone};").unwrap();
        let mut source = String::new();
        if borrowed {
            source.push_str("struct Parcel { weight: i32 }\n");
        }
        for route in 0..10 {
            if borrowed {
                writeln!(source, "fn route_{route}(parcel: &Parcel) -> i32 {{").unwrap();
                source.push_str("    let weight = parcel.weight;\n");
            } else {
                writeln!(source, "fn route_{route}(weight: i32) -> i32 {{").unwrap();
            }
            for weight in 0..38 {
                let cost = if borrowed {
                    // Each route has its own non-overlapping rate table.
                    (zone * 10 + route) * 65 + 7 + weight + weight * weight / 64
                } else {
                    zone * (route + 1) + 3 * weight + 7
                };
                writeln!(
                    source,
                    "    if weight <= {weight} {{\n        return {cost};\n    }}"
                )
                .unwrap();
            }
            source.push_str("    return 0;\n}\n");
        }
        source.push_str("pub fn total(weight: i32) -> i32 {\n");
        let argument = if borrowed {
            source.push_str("    let parcel = Parcel { weight: weight };\n");
            "&parcel"
        } else {
            "weight"
        };
        source.push_str("    let mut cost = 0;\n");
        for route in 0..10 {
            writeln!(source, "    cost = cost + route_{route}({argument});").unwrap();
        }
        source.push_str("    return cost;\n}\n");
        lines += source.lines().count();
        project.write(&format!("app/zone_{zone}.ox"), &source);
    }
    main.push_str("fn main() -> i32 {\n    let mut sum = 0;\n");
    if borrowed {
        // Visit all 33,440 prices and the out-of-range case on every route.
        main.push_str("    let mut weight = 0;\n    while weight <= 38 {\n");
        for zone in 0..88 {
            writeln!(
                main,
                "        sum = sum + crate::zone_{zone}::total(weight);"
            )
            .unwrap();
        }
        main.push_str("        weight = weight + 1;\n    }\n");
    } else {
        for zone in 0..88 {
            writeln!(
                main,
                "    sum = sum + crate::zone_{zone}::total({});",
                zone % 38
            )
            .unwrap();
        }
    }
    main.push_str("    return sum;\n}\n");
    assert_eq!(
        lines + main.lines().count(),
        if borrowed { 105_432 } else { 104_372 }
    );
    project.write("app/main.ox", &main);
    project
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn large_owned_project_checks_each_price_before_and_after_one_edit() {
    let project = tariff_tables(true);
    let mut session = project.start(&["--profile=dev", "--debug-info"]);
    session.response(true, 89, 0);
    // Each of 880 routes charges its base price 38 times, plus the same
    // 38 weight surcharges. A weight of 38 contributes zero.
    let surcharge: i32 = (0..38).map(|w| w + w * w / 64).sum();
    let expected = 38 * (65 * (879 * 880 / 2) + 7 * 880) + 880 * surcharge;
    assert_eq!(project.run(), format!("{expected}\n").as_bytes());
    let path = "app/zone_0.ox";
    let original = fs::read_to_string(project.0.join(path)).unwrap();
    project.write(path, &original.replacen("return 7;", "return 8;", 1));
    session.request(b"\n");
    session.response(true, 1, 88);
    assert_eq!(session.reused_functions, 968);
    assert_eq!(project.run(), format!("{}\n", expected + 1).as_bytes());
    session.finish(true);
}

#[test]
fn large_project_checks_and_evaluates_all_tariff_tables() {
    let project = tariff_project();
    let output = project.command().arg("run").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    // Each zone contributes 55 * zone + 10 * (3 * (zone % 38) + 7).
    assert_eq!(output.stdout, b"260860\n");
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn large_graph_edits_replace_only_the_changed_module() {
    let project = tariff_project();
    let mut session = project.start(&["--profile=release"]);
    session.response(true, 89, 0);
    assert_eq!(project.run(), b"260860\n");
    session.request(b"\n");
    session.response(true, 0, 89);
    assert_eq!(session.reused_graphs, 1);
    let original = fs::read_to_string(project.0.join("app/zone_0.ox")).unwrap();
    project.write(
        "app/zone_0.ox",
        &original.replacen("return 7;", "return 8;", 1),
    );
    session.request(b"\n");
    session.response(true, 1, 88);
    assert_eq!(session.reused_graphs, 0);
    assert_eq!(session.reused_functions, 968);
    assert_eq!(project.run(), b"260861\n");
    project.write("app/zone_0.ox", &"x".repeat(1_048_577));
    session.request(b"\n");
    session.response(false, 0, 1);
    assert_eq!(project.run(), b"260861\n");
    session.finish(false);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn with_receipt(main: &str) -> String {
    let imports = r#"use alloc::bytes::ByteBuf;
use alloc::bytes::new as bytes_new;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::GrowStatus;
struct Receipt { cost: i32, bytes: ByteBuf }
"#;
    let finish = r#"let mut receipts = new::<Receipt>();
    let status = try_reserve(&mut receipts, 1);
    match status {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return -1; },
        GrowStatus::AllocationFailed => { return -2; },
        GrowStatus::MemoryLimit => { return -3; },
    }
    push_reserved(&mut receipts, Receipt { cost: sum, bytes: bytes_new() });
    let item = &receipts[0];
    return item.cost;"#;
    let input = main.replace("return sum;", finish);
    format!("{imports}{input}")
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[ignore = "requires LLVM 19.1.7"]
fn hosted_record_vector_does_not_charge_scalar_modules_for_resource_diagnostics() {
    let project = tariff_project();
    let main = fs::read_to_string(project.0.join("app/main.ox")).unwrap();
    project.write("app/main.ox", &with_receipt(&main));
    let reference = project.command().arg("run").output().unwrap();
    assert!(reference.status.success(), "{reference:?}");
    assert_eq!(reference.stdout, b"260860\n");
    let mut session = project.start(&["--profile=release"]);
    session.response(true, 89, 0);
    assert_eq!(project.run(), reference.stdout);
    session.finish(true);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[ignore = "requires LLVM 19.1.7"]
fn hosted_scalar_traps_keep_their_locations_next_to_owned_vectors() {
    let project = Project::new();
    project.write(
        "app/oxid.toml",
        &format!("{MANIFEST}[execution]\npolicy=\"hosted\"\n"),
    );
    let main = with_receipt(
        "mod math;\nfn main() -> i32 {\n    let sum = crate::math::rate();\n    return sum;\n}\n",
    );
    for (expression, code, location) in [
        ("2147483647 + 1", "E0604", "math.ox:2:23"),
        ("1 / 0", "E0607", "math.ox:2:14"),
        ("42", "E0606", "main.ox:20:16"),
    ] {
        project.write(
            "app/math.ox",
            &format!("pub fn rate() -> i32 {{\n    return {expression};\n}}\n"),
        );
        project.write("app/main.ox", &main.replace("receipts[0]", "receipts[1]"));
        let reference = project.command().arg("run").output().unwrap();
        assert_eq!(reference.status.code(), Some(1), "{reference:?}");
        let stderr = String::from_utf8(reference.stderr).unwrap();
        assert!(
            stderr.contains(code) && stderr.trim_end().ends_with(location),
            "{stderr}"
        );
        for profile in ["dev", "release"] {
            let mut session = project.start(&["--profile", profile, "--reproducible"]);
            session.response(true, 2, 0);
            session.finish(true);
            let output = Command::new(project.0.join("app/.oxid/bin/sample"))
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert_eq!(output.stdout, reference.stdout);
            let native = String::from_utf8(output.stderr).unwrap();
            assert_eq!(native.lines().next(), stderr.lines().next());
            assert!(native.trim_end().ends_with(location), "{native}");
        }
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn owned_function_edits_reuse_types_but_recheck_the_returned_borrow() {
    let project = Project::new();
    let original = "struct Point { x:i32 }
struct Pair { left:Point, right:Point }
fn pick(p:&mut Pair)->&mut Point{return &mut p.left;}
fn bump(p:&mut Pair)->i32{
    let q=pick(&mut *p);
    q.x=q.x+1;
    return q.x;
}
fn make()->Pair{return Pair{left:Point{x:40},right:Point{x:50}};}
fn main()->i32{let mut p=make();return bump(&mut p);}";
    for profile in ["dev", "release"] {
        project.write("app/main.ox", original);
        let mut session = project.start(&["--profile", profile]);
        session.response(true, 1, 0);
        assert_eq!(session.reused_functions, 0);
        assert_eq!(project.run(), b"41\n");
        let changed = original.replace("x:40", "x: 41");
        project.write("app/main.ox", &changed);
        session.request(b"\n");
        session.response(true, 1, 0);
        assert_eq!(session.reused_functions, 3);
        assert_eq!(project.run(), b"42\n");

        // Both fields have the same type. Keeping the old projection would
        // silently modify the left field after the selector starts using right.
        let right = changed.replace("p.left", "p.right");
        project.write("app/main.ox", &right);
        session.request(b"\n");
        session.response(true, 1, 0);
        assert_eq!(session.reused_functions, 0);
        assert_eq!(project.run(), b"51\n");

        let conflicting = right.replace("q.x=q.x+1", "q.x=q.x+p.right.x");
        project.write("app/main.ox", &conflicting);
        session.request(b"\n");
        let failure = session.response(false, 1, 0);
        assert!(
            failure.iter().any(|row| row["kind"] == "diagnostic"),
            "{failure:?}"
        );
        assert_eq!(project.run(), b"51\n");
        project.write("app/main.ox", &right);
        session.request(b"\n");
        session.response(true, 1, 0);
        assert_eq!(session.reused_functions, 0);
        session.request(b"\n");
        session.response(true, 0, 1);
        assert_eq!(session.reused_graphs, 1);
        assert_eq!(project.run(), b"51\n");
        session.finish(true);
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn owned_function_cache_keeps_current_locations_and_checks_declarations() {
    let project = Project::new();
    let model = "pub struct Inner{pub x:i32}
pub struct Outer{pub data:Inner}
fn extra()->i32{return 2;}
pub fn value()->i32{
    let row=Outer{data:Inner{x:40}};
    let d=&row.data;
    return d.x/0+extra();
}";
    project.write("app/math.ox", model);
    let mut session = project.start(&["--reproducible"]);
    session.response(true, 2, 0);
    for (edit, line) in [("return 2;", 7), ("\n\nreturn 3;", 9), ("return 4;", 7)] {
        let math = model.replace("return 2;", edit);
        if edit != "return 2;" {
            project.write("app/math.ox", &math);
            session.request(b"\n");
            session.response(true, 1, 1);
            assert_eq!(session.reused_functions, 2);
        }
        let native = Command::new(
            project
                .0
                .join("app/.oxid/bin")
                .join(format!("sample{}", std::env::consts::EXE_SUFFIX)),
        )
        .output()
        .unwrap();
        let reference = project.command().arg("run").output().unwrap();
        for result in [native, reference] {
            let error = String::from_utf8(result.stderr).unwrap();
            assert_eq!(result.status.code(), Some(1), "{error}");
            assert!(
                error.contains("E0607") && error.contains(&format!("math.ox:{line}:")),
                "{error}"
            );
        }
    }
    // A changed field declaration must be visible to unchanged constructors.
    project.write("app/math.ox", &model.replace("pub x:i32", "pub x:bool"));
    session.request(b"\n");
    session.response(false, 1, 1);
    assert_eq!(session.reused_functions, 0);
    session.finish(false);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn enum_prices_reuse_type_checks_and_preserve_error_recovery_across_modules() {
    let project = Project::new();
    project.write(
        "app/main.ox",
        "mod rates; fn main()->i32{return crate::rates::invoice();}",
    );
    let original = "struct Point { x:i32 }
struct Parcel { price:Point }
enum Quote { Available(Parcel), Missing }
fn get(q:Quote)->i32 {
    match q {
        Quote::Available(p) => { return p.price.x; },
        Quote::Missing => { return 0; },
    }
}
fn quote()->Quote { return Quote::Available(Parcel{price:Point{x:40}}); }
fn extra(n:i32)->i32 {
    let mut total=0;
    for i in 0..n { total=total+i; }
    return total;
}
pub fn invoice()->i32 { return get(quote())+extra(3); }";
    let new_price = original.replace("x:40", "x: 41");
    let sold_out = original.replace(
        "Quote::Available(Parcel{price:Point{x:40}})",
        "Quote::Missing",
    );
    let reordered = original.replace("Available(Parcel), Missing", "Missing, Available(Parcel)");
    let moved = original.replace("return p.price.x;", "let other=p;return p.price.x;");
    let bad_sum = original.replace("total+i", "total+true");

    for profile in ["dev", "release"] {
        project.write("app/rates.ox", original);
        let mut session = project.start(&["--profile", profile]);
        session.response(true, 2, 0);
        assert_eq!(session.reused_functions, 0);
        assert_eq!(project.run(), b"43\n");
        for (text, reuses, expected) in [
            (new_price.as_str(), 4, 44),
            (&sold_out, 4, 3),
            (&reordered, 0, 43),
            (original, 0, 43),
        ] {
            project.write("app/rates.ox", text);
            session.request(b"\n");
            session.response(true, 1, 1);
            assert_eq!(session.reused_functions, reuses);
            assert_eq!(project.run(), format!("{expected}\n").as_bytes());
        }
        for invalid in [&moved, &bad_sum] {
            project.write("app/rates.ox", invalid);
            session.request(b"\n");
            let rows = session.response(false, 1, 1);
            assert!(rows.iter().any(|row| row["kind"] == "diagnostic"));
            assert_eq!(project.run(), b"43\n");

            project.write("app/rates.ox", original);
            session.request(b"\n");
            session.response(true, 1, 1);
            assert_eq!(session.reused_functions, 0);
            assert_eq!(project.run(), b"43\n");
        }
        session.finish(true);
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn reusing_generic_functions_preserves_specialization_order_and_type_identity() {
    let project = Project::new();
    let original = "struct Cell<T>{value:T}
enum Maybe<T>{Empty,Some(T)}
fn id<T>(x:T)->T{return x;}
fn make<T>(x:T)->Cell<T>{return Cell::<T>{value:x};}
fn get<T>(v:Maybe<T>,fallback:T)->T {
    match v{Maybe::Some(x)=>{return x;},Maybe::Empty=>{return fallback;},}
}
fn trailer()->i32{return 2;}
fn amount()->i32 {
    let a=make(40);
    let b=make(true);
    if id(b.value) {return get(Maybe::<i32>::Some(id(a.value)),0);}
    return -10;
}
fn main()->i32{return amount()+trailer();}";
    let price = original.replace("return 2;", "return 3;");
    let edited = price.replacen("return x;", "let y=x;return y;", 1);
    let reordered = edited.replace(
        "let a=make(40);\n    let b=make(true);",
        "let b=make(true);\n    let a=make(40);",
    );
    let changed_type = reordered
        .replace("let b=make(true);", "let b=make(7u8);")
        .replace("if id(b.value)", "if id(b.value)==7u8");
    let updated = changed_type.replace("return 3;", "return 5;");
    let invalid = updated.replace("return 5;", "return false;");
    let fixed = updated.replace("return 5;", "return 6;");
    let empty = updated.replace("Maybe::<i32>::Some(id(a.value))", "Maybe::<i32>::Empty");

    project.write("app/main.ox", original);
    let mut session = project.start(&["--profile=release"]);
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 0);
    assert_eq!(project.run(), b"42\n");
    for (text, reuses, expected) in [
        (&price, 7, 43),
        // Both the Boolean and integer instances of id must be checked.
        (&edited, 6, 43),
        (&reordered, 0, 43),
        (&changed_type, 0, 43),
        (&updated, 7, 45),
    ] {
        project.write("app/main.ox", text);
        session.request(b"\n");
        session.response(true, 1, 0);
        assert_eq!(session.reused_functions, reuses);
        assert_eq!(project.run(), format!("{expected}\n").as_bytes());
    }

    // The generic declaration pass fails before it can replace cached types.
    project.write("app/main.ox", &invalid);
    session.request(b"\n");
    let rows = session.response(false, 1, 0);
    assert!(rows.iter().any(|row| row["kind"] == "diagnostic"));
    assert_eq!(project.run(), b"45\n");
    project.write("app/main.ox", &fixed);
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 7);
    assert_eq!(project.run(), b"46\n");

    project.write("app/main.ox", &empty);
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 0);
    assert_eq!(project.run(), b"5\n");
    session.finish(true);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
#[ignore = "requires LLVM 19.1.7"]
fn owned_vector_sessions_still_reject_moves_during_element_loans() {
    let project = Project::new();
    let original = with_receipt(
        "fn adjust(n:i32)->i32{return n+2;}
fn subtotal()->i32{return adjust(40);}
fn main()->i32{let sum=subtotal();return sum;}",
    );
    let adjusted = original.replace("n+2", "n+4");
    let invalid = adjusted.replace(
        "let item = &receipts[0];",
        "let item = &receipts[0];let moved=receipts;",
    );
    project.write("app/main.ox", &original);
    let mut session = project.start(&["--profile=dev"]);
    session.response(true, 1, 0);
    assert_eq!(project.run(), b"42\n");
    project.write("app/main.ox", &adjusted);
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 2);
    assert_eq!(project.run(), b"44\n");

    project.write("app/main.ox", &invalid);
    session.request(b"\n");
    let rows = session.response(false, 1, 0);
    assert!(rows.iter().any(|row| row["kind"] == "diagnostic"));
    assert_eq!(project.run(), b"44\n");
    project.write("app/main.ox", &original);
    session.request(b"\n");
    session.response(true, 1, 0);
    assert_eq!(session.reused_functions, 0);
    assert_eq!(project.run(), b"42\n");
    session.finish(true);
}
