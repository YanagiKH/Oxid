#![cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "oxid-test-filter-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        fs::create_dir(&root).unwrap();
        let project = Self(root);
        project.write(
            "app/oxid.toml",
            concat!(
                "[project]\nname=\"app\"\nedition=\"typed-preview\"\n",
                "[dependencies]\nmath=\"../math\"\n",
                "[tests]\nsmoke=\"tests/smoke.ox\"\nother=\"tests/other.ox\"\n",
            ),
        );
        project.write("app/src/main.ox", "fn main()->i32{return 0;}\n");
        project.write(
            "app/tests/smoke.ox",
            "use crate::math::answer;fn main()->i32{if answer()==42{return 0;}else{return 1;}}\n",
        );
        project.write("app/tests/other.ox", "fn incomplete(");
        project.write(
            "math/oxid.toml",
            "[project]\nname=\"math\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
        );
        project.write("math/src/lib.ox", "pub fn answer()->i32{return 42;}\n");
        project
    }

    fn write(&self, path: &str, bytes: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn run(&self, directory: &str, args: &[&str], status: i32) -> String {
        let output = Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(self.0.join(directory))
            .args(args)
            .env_remove("OXID_PATH")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(status), "{args:?}: {output:?}");
        String::from_utf8([output.stdout, output.stderr].concat()).unwrap()
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const MOVED_VALUE: &str = concat!(
    "fn consume(data: [i32; 1]) -> i32 { return data[0]; }\n",
    "fn main() -> i32 { let data = [7]; let first = consume(data); return first + data[0]; }\n",
);

#[test]
fn compile_fail_matches_a_static_error_without_running_the_program() {
    let project = Project::new();
    project.write(
        "app/oxid.toml",
        concat!(
            "[project]\nname=\"app\"\nedition=\"typed-preview\"\n",
            "[dependencies]\nmath=\"../math\"\n",
            "[tests]\nsmoke=\"tests/smoke.ox\"\n",
            "moved={ path='tests/moved.ox', compile-error=\"E0310\" } # use after move\n",
        ),
    );
    project.write("app/tests/moved.ox", MOVED_VALUE);
    project.run("app", &["lock"], 0);
    let result = project.run(
        "app",
        &["test", "--jobs=2", "--frozen", "--message-format=json"],
        0,
    );
    assert!(
        result.contains("\"name\":\"moved\",\"success\":true"),
        "{result}"
    );
    assert!(result.contains("\"passed\":2"), "{result}");

    project.write("app/tests/moved.ox", "fn main() -> i32 { return 0; }\n");
    let result = project.run("app", &["test", "--filter=moved", "--frozen"], 1);
    assert!(
        result.contains("the test source passed checking"),
        "{result}"
    );

    project.write("app/tests/moved.ox", "fn main() -> i32 { return true; }\n");
    let result = project.run("app", &["test", "--filter=moved", "--frozen"], 1);
    assert!(
        result.contains("expected only compiler error E0310"),
        "{result}"
    );
    assert!(result.contains("error[E0300]"), "{result}");
}

#[test]
fn compile_fail_requires_the_diagnostic_to_point_into_the_test_entry() {
    let project = Project::new();
    project.write(
        "app/oxid.toml",
        concat!(
            "[project]\nname=\"app\"\nedition=\"typed-preview\"\n",
            "[dependencies]\nmath=\"../math\"\n",
            "[tests]\nrejected={ compile-error='E0300', path=\"tests/rejected.ox\" }\n",
        ),
    );
    project.write("app/tests/rejected.ox", "fn main() -> i32 { return 0; }\n");
    project.write(
        "math/src/lib.ox",
        "pub fn answer() -> i32 { return true; }\n",
    );
    let failure = project.run("app", &["test"], 1);
    assert!(
        failure.contains("expected only compiler error E0300 in the test entry"),
        "{failure}"
    );
    assert!(failure.contains("error[E0300]"), "{failure}");
}

#[test]
fn frozen_workspace_bundle_includes_compile_fail_sources() {
    let project = Project::new();
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"math\"]\n",
    );
    project.write(
        "app/oxid.toml",
        "[project]\nname=\"app\"\nedition=\"typed-preview\"\n[tests]\nmoved={path=\"tests/moved.ox\",compile-error=\"E0310\"}\n",
    );
    project.write("app/tests/moved.ox", MOVED_VALUE);
    project.run("", &["lock"], 0);
    assert_eq!(
        project.run("", &["test", "--list", "--frozen", "--workspace"], 0),
        "app::moved\n"
    );
    project.run("", &["test", "--frozen", "--filter=app::moved"], 0);
    project.run("", &["package", "--frozen", "--output", "workspace.tar"], 0);
    project.run(
        "",
        &[
            "package",
            "--extract",
            "workspace.tar",
            "--output",
            "restored",
        ],
        0,
    );
    project.run("restored", &["test", "--frozen", "--filter=app::moved"], 0);
}

#[test]
fn listing_tests_uses_project_and_workspace_filters_without_running_bodies() {
    let project = Project::new();
    project.write("app/tests/other.ox", "fn main()->i32{return 7;}\n");
    project.run("app", &["lock"], 0);
    let app_lock = fs::read(project.0.join("app/oxid.lock")).unwrap();
    assert_eq!(
        project.run("app", &["test", "--list", "--frozen"], 0),
        "other\nsmoke\n"
    );
    let selected = project.run(
        "app",
        &["test", "--list", "--filter=other", "--message-format=json"],
        0,
    );
    let rows: serde_json::Value = serde_json::from_str(&selected).unwrap();
    assert_eq!(rows["kind"], "test-list");
    assert_eq!(
        rows["tests"],
        serde_json::json!([{"member": null, "name": "other"}])
    );
    assert_eq!(fs::read(project.0.join("app/oxid.lock")).unwrap(), app_lock);
    assert!(project
        .run("app", &["test", "--list", "--list"], 1)
        .contains("--list is a flag and may only be specified once"));

    let project = Project::new();
    project.write("app/tests/other.ox", "fn main()->i32{return 7;}\n");
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"math\"]\n",
    );
    project.run("", &["lock"], 0);
    let workspace_lock = fs::read(project.0.join("oxid.lock")).unwrap();
    assert_eq!(
        project.run("", &["test", "--workspace", "--list", "--frozen"], 0),
        "app::other\napp::smoke\n"
    );
    assert_eq!(
        project.run(
            "",
            &["test", "--list", "--filter=app::other", "--frozen"],
            0
        ),
        "app::other\n"
    );
    assert_eq!(
        fs::read(project.0.join("oxid.lock")).unwrap(),
        workspace_lock
    );
    project.write("math/src/lib.ox", "pub fn answer()->i32{return 10;}\n");
    assert!(project
        .run("", &["test", "--list", "--frozen"], 1)
        .contains("lock is out of date"));
}

#[test]
fn project_filter_keeps_lock_verification_and_runs_only_the_matching_test() {
    let project = Project::new();
    project.run("app", &["lock"], 0);
    let text = project.run(
        "app",
        &[
            "test",
            "--filter",
            "mok",
            "--jobs=2",
            "--frozen",
            "--message-format=json",
        ],
        0,
    );
    assert!(
        text.contains("\"name\":\"smoke\"") && text.contains("\"passed\":1"),
        "{text}"
    );
    assert_eq!(
        text.matches("\"kind\":\"test-result\"").count(),
        1,
        "{text}"
    );
    assert!(project
        .run("app", &["test", "--filter=absent"], 1)
        .contains("no declared test matches"));
    for args in [
        &["test", "--filter"][..],
        &["test", "--filter="],
        &["test", "--filter=smoke", "--filter=other"],
    ] {
        assert!(project
            .run("app", args, 1)
            .contains("--filter requires one nonempty test name"));
    }
    project.write("math/src/lib.ox", "pub fn answer()->i32{return 99;}\n");
    assert!(project
        .run("app", &["test", "--filter=smoke", "--frozen"], 1)
        .contains("lock is out of date"));
}

#[test]
fn qualified_workspace_filter_excludes_other_members_and_preserves_the_lock() {
    let project = Project::new();
    project.write(
        "oxid.toml",
        "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\",\"other\",\"math\"]\n",
    );
    project.write(
        "other/oxid.toml",
        "[project]\nname=\"other\"\nedition=\"typed-preview\"\n[tests]\nsmoke=\"tests/smoke.ox\"\n",
    );
    project.write("other/src/main.ox", "fn main()->i32{return 0;}\n");
    project.write("other/tests/smoke.ox", "fn incomplete(");
    project.run("", &["lock"], 0);
    let path = project.0.join("oxid.lock");
    let lock = fs::read(&path).unwrap();
    let text = project.run(
        "",
        &[
            "test",
            "--workspace",
            "--filter=app::smoke",
            "--frozen",
            "--message-format=json",
        ],
        0,
    );
    assert!(
        text.contains("\"member\":\"app\"") && text.contains("\"total\":1"),
        "{text}"
    );
    assert_eq!(
        text.matches("\"kind\":\"test-result\"").count(),
        1,
        "{text}"
    );
    assert_eq!(fs::read(path).unwrap(), lock);
    assert!(project
        .run("", &["test", "-p", "other", "--filter=app::smoke"], 1)
        .contains("no declared test matches"));
}
