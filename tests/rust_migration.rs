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
        ("app/src/lib.rs", "mod nested;\n#[path = \"alternate.rs\"] mod alternate;\nmod inline { mod leaf; }\nmod safe;\n"),
        ("app/src/nested.rs", "// Header line\npub unsafe extern \"C\" fn read(value: *const u8) -> u8 { unsafe { *value } }\n#[path = \"sibling.rs\"] mod sibling;\n"),
        ("app/src/sibling.rs", "trait ProjectValue { fn value<'a>(&'a self) -> &'a str; }\n"),
        ("app/src/alternate.rs", "pub async fn load() {}\n"),
        ("app/src/inline/leaf.rs", "pub fn length<const N: usize>() -> usize { N }\n"),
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
