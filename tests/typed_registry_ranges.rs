//! Lockfile selection of compatible releases through the normal project commands.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "oxid-registry-ranges-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(fs::canonicalize(root).unwrap())
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn oxid(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_oxid"))
        .args(args)
        .current_dir(root)
        .env_remove("OXID_PATH")
        .output()
        .unwrap()
}

fn success(root: &Path, args: &[&str]) -> Output {
    let output = oxid(root, args);
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{args:?}: {output:?}"
    );
    output
}

fn publish(root: &Path, uri: &str, version: &str, value: i32) {
    let library = root.join(format!("numbers-{version}"));
    fs::create_dir_all(library.join("src")).unwrap();
    fs::write(
        library.join("oxid.toml"),
        format!("[project]\nname=\"numbers\"\nversion=\"{version}\"\nedition=\"typed-preview\"\nkind=\"lib\"\nentry=\"src/lib.ox\"\n"),
    )
    .unwrap();
    fs::write(
        library.join("src/lib.ox"),
        format!("pub fn value()->i32 {{ return {value}; }}\n"),
    )
    .unwrap();
    success(&library, &["lock"]);
    success(&library, &["publish", "--registry", uri]);
}

#[test]
fn registry_publication_rechecks_and_keeps_expected_failure_sources() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    let registry = root.join("registry");
    success(root, &["registry", "init", registry.to_str().unwrap()]);
    let uri = format!("file://{}", registry.display());
    let library = root.join("numbers");
    fs::create_dir_all(library.join("src")).unwrap();
    fs::create_dir_all(library.join("tests")).unwrap();
    fs::write(
        library.join("oxid.toml"),
        concat!(
            "[project]\nname=\"numbers\"\nversion=\"1.2.0\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
            "[tests]\nbad_return={path=\"tests/return.ox\",compile-error=\"E0300\"}\n",
        ),
    ).unwrap();
    fs::write(
        library.join("src/lib.ox"),
        "pub fn value() -> i32 { return 42; }\n",
    )
    .unwrap();
    let test = library.join("tests/return.ox");
    fs::write(&test, "fn main() -> i32 { return 0; }\n").unwrap();
    success(&library, &["lock"]);
    let rejected = oxid(&library, &["publish", "--registry", &uri]);
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("the test source passed checking"));
    let archive = registry.join("packages/numbers/1.2.0/artifact.tar");
    assert!(!archive.exists());
    let body = "fn main() -> i32 { return true; }\n";
    fs::write(&test, body).unwrap();
    success(&library, &["publish", "--registry", &uri]);
    let stored = fs::read(archive).unwrap();
    assert!(stored
        .windows(body.len())
        .any(|bytes| bytes == body.as_bytes()));
}

#[test]
fn compatible_registry_version_updates_explicitly_and_runs_offline() {
    let project = Fixture::new();
    let root = &project.0;
    let registry = root.join("registry");
    success(root, &["registry", "init", registry.to_str().unwrap()]);
    let uri = format!("file://{}", registry.display());
    publish(root, &uri, "1.2.9", 9);
    publish(root, &uri, "2.0.0", 200);
    let bridge = root.join("bridge");
    fs::create_dir_all(bridge.join("src")).unwrap();
    fs::write(
        bridge.join("oxid.toml"),
        format!("[project]\nname=\"bridge\"\nversion=\"1.0.0\"\nedition=\"typed-preview\"\nkind=\"lib\"\nentry=\"src/lib.ox\"\n[dependencies]\nnumbers={{registry=\"{uri}\",package=\"numbers\",version=\"^1.2.0\"}}\n"),
    ).unwrap();
    fs::write(
        bridge.join("src/lib.ox"),
        "pub fn value()->i32 { return crate::numbers::value(); }\n",
    )
    .unwrap();
    success(&bridge, &["lock"]);
    success(&bridge, &["publish", "--registry", &uri]);
    assert_eq!(
        success(root, &["registry", "search", &uri]).stdout,
        b"bridge 1.0.0\nnumbers 2.0.0\n"
    );
    assert_eq!(
        success(root, &["registry", "search", &uri, "num"]).stdout,
        b"numbers 2.0.0\n"
    );
    assert_eq!(
        success(root, &["registry", "search", &uri, "unknown"]).stdout,
        b"No packages match.\n"
    );

    let app = root.join("app");
    fs::create_dir_all(app.join("src")).unwrap();
    let manifest = format!("[project]\nname=\"app\"\nedition=\"typed-preview\"\nentry=\"src/main.ox\"\n[build]\nentry-mode=\"result\"\n[dependencies]\ncompatible={{registry=\"{uri}\",package=\"numbers\",version=\"^1.2.0\"}}\nexact={{registry=\"{uri}\",package=\"numbers\",version=\"2.0.0\"}}\nbridge={{registry=\"{uri}\",package=\"bridge\",version=\"1.0.0\"}}\n");
    fs::write(app.join("oxid.toml"), &manifest).unwrap();
    fs::write(
        app.join("src/main.ox"),
        "fn main()->i32 { return crate::compatible::value()+crate::exact::value()+crate::bridge::value(); }\n",
    )
    .unwrap();

    success(&app, &["lock"]);
    let lock = app.join("oxid.lock");
    let initial = fs::read_to_string(&lock).unwrap();
    assert!(initial.contains("version = \"1.2.9\""));
    assert!(initial.contains("version = \"2.0.0\""));
    assert_eq!(success(&app, &["run", "--locked"]).stdout, b"218\n");

    publish(root, &uri, "1.10.1", 101);
    assert_eq!(success(&app, &["run"]).stdout, b"218\n");
    assert_eq!(fs::read_to_string(&lock).unwrap(), initial);
    success(&app, &["lock", "--update"]);
    let updated = fs::read_to_string(&lock).unwrap();
    assert!(updated.contains("version = \"1.10.1\""));
    assert!(
        updated.contains("version = \"1.2.9\""),
        "published bridge must retain its resolved dependency"
    );
    assert!(updated.contains("version = \"2.0.0\""));

    fs::rename(&registry, root.join("offline-registry")).unwrap();
    assert_eq!(success(&app, &["run", "--frozen"]).stdout, b"310\n");
    assert_eq!(fs::read_to_string(&lock).unwrap(), updated);

    fs::write(app.join("oxid.toml"), manifest.replace("^1.2.0", "^1.11.0")).unwrap();
    let stale = oxid(&app, &["run", "--frozen"]);
    assert!(
        !stale.status.success() && stale.stdout.is_empty(),
        "{stale:?}"
    );
    assert!(
        String::from_utf8_lossy(&stale.stderr).contains("matching locked release"),
        "{stale:?}"
    );
    assert_eq!(fs::read_to_string(&lock).unwrap(), updated);
}

#[test]
fn yanked_versions_leave_existing_locks_and_artifacts_intact() {
    let project = Fixture::new();
    let root = &project.0;
    let registry = root.join("registry");
    success(root, &["registry", "init", registry.to_str().unwrap()]);
    let uri = format!("file://{}", registry.display());
    publish(root, &uri, "1.2.0", 42);
    publish(root, &uri, "1.3.0", 99);
    assert_eq!(
        success(root, &["registry", "search", &uri, "numbers"]).stdout,
        b"numbers 1.3.0\n"
    );
    let release = registry.join("packages/numbers/1.3.0");
    let record = fs::read(release.join("release.toml")).unwrap();
    let artifact = fs::read(release.join("artifact.tar")).unwrap();
    let manifest = format!("[project]\nname=\"app\"\nedition=\"typed-preview\"\nentry=\"src/main.ox\"\n[build]\nentry-mode=\"result\"\n[dependencies]\nnumbers={{registry=\"{uri}\",package=\"numbers\",version=\"^1.2.0\"}}\n");
    for name in ["locked", "new", "exact"] {
        let app = root.join(name);
        fs::create_dir_all(app.join("src")).unwrap();
        let selected = if name == "exact" {
            manifest.replace("^1.2.0", "1.3.0")
        } else {
            manifest.clone()
        };
        fs::write(app.join("oxid.toml"), selected).unwrap();
        fs::write(
            app.join("src/main.ox"),
            "fn main()->i32 { return crate::numbers::value(); }\n",
        )
        .unwrap();
    }
    let locked = root.join("locked");
    success(&locked, &["lock"]);
    let lock = locked.join("oxid.lock");
    let initial = fs::read(&lock).unwrap();
    assert_eq!(success(&locked, &["run", "--frozen"]).stdout, b"99\n");

    for _ in 0..2 {
        success(root, &["registry", "yank", &uri, "numbers", "1.3.0"]);
    }
    assert_eq!(
        success(root, &["registry", "search", &uri]).stdout,
        b"numbers 1.2.0\n"
    );
    assert_eq!(success(&locked, &["run", "--frozen"]).stdout, b"99\n");
    assert_eq!(fs::read(&lock).unwrap(), initial);
    let fresh = root.join("new");
    success(&fresh, &["lock"]);
    assert_eq!(success(&fresh, &["run", "--frozen"]).stdout, b"42\n");
    let exact = root.join("exact");
    success(&exact, &["lock"]);
    assert_eq!(success(&exact, &["run", "--frozen"]).stdout, b"99\n");
    success(&locked, &["lock", "--update"]);
    assert_eq!(success(&locked, &["run", "--frozen"]).stdout, b"42\n");
    let updated = fs::read(&lock).unwrap();
    assert_ne!(updated, initial);

    success(root, &["registry", "yank", &uri, "numbers", "1.2.0"]);
    assert_eq!(
        success(root, &["registry", "search", &uri]).stdout,
        b"No packages match.\n"
    );
    let failed = oxid(&locked, &["lock", "--update"]);
    assert!(!failed.status.success());
    assert!(String::from_utf8_lossy(&failed.stderr).contains("no compatible registry release"));
    assert_eq!(fs::read(&lock).unwrap(), updated);

    let marker = registry.join("yanked/numbers/1.3.0");
    fs::write(&marker, b"invalid").unwrap();
    for args in [
        vec!["lock", "--update"],
        vec!["registry", "unyank", &uri, "numbers", "1.3.0"],
        vec!["registry", "search", &uri],
    ] {
        let failed = oxid(&locked, &args);
        assert!(!failed.status.success());
        assert!(String::from_utf8_lossy(&failed.stderr).contains("marker must be empty"));
    }
    assert_eq!(fs::read(&marker).unwrap(), b"invalid");
    assert_eq!(fs::read(&lock).unwrap(), updated);
    fs::write(&marker, b"").unwrap();
    for _ in 0..2 {
        success(root, &["registry", "unyank", &uri, "numbers", "1.3.0"]);
    }
    success(&locked, &["lock", "--update"]);
    assert_eq!(success(&locked, &["run", "--frozen"]).stdout, b"99\n");
    assert_eq!(fs::read(release.join("release.toml")).unwrap(), record);
    assert_eq!(fs::read(release.join("artifact.tar")).unwrap(), artifact);
    assert_eq!(
        success(root, &["registry", "search", &uri]).stdout,
        b"numbers 1.3.0\n"
    );
    fs::write(release.join("artifact.tar"), b"short").unwrap();
    let rejected = oxid(root, &["registry", "search", &uri]);
    assert!(!rejected.status.success() && rejected.stdout.is_empty());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("artifact length differs"));
}

#[test]
fn restore_locked_registry_cache_in_projects_and_workspaces() {
    use std::os::unix::fs::symlink;
    let fixture = Fixture::new();
    let root = &fixture.0;
    let registry = root.join("registry");
    success(root, &["registry", "init", registry.to_str().unwrap()]);
    let uri = format!("file://{}", registry.display());
    publish(root, &uri, "1.2.0", 42);
    let release = registry.join("packages/numbers/1.2.0/artifact.tar");
    let original = fs::read(&release).unwrap();

    for workspace in [false, true] {
        let owner = root.join(if workspace { "workspace" } else { "project" });
        let app = if workspace {
            owner.join("app")
        } else {
            owner.clone()
        };
        fs::create_dir_all(app.join("src")).unwrap();
        if workspace {
            fs::write(
                owner.join("oxid.toml"),
                "[workspace]\nedition=\"typed-preview\"\nmembers=[\"app\"]\n",
            )
            .unwrap();
        }
        fs::write(app.join("oxid.toml"), format!("[project]\nname=\"app\"\nedition=\"typed-preview\"\n[build]\nentry-mode=\"result\"\n[dependencies]\nnumbers={{registry=\"{uri}\",package=\"numbers\",version=\"^1.2.0\"}}\n")).unwrap();
        fs::write(
            app.join("src/main.ox"),
            "fn main()->i32{return crate::numbers::value();}\n",
        )
        .unwrap();
        let repair = ["registry", "repair-cache", &uri, "numbers", "1.2.0"];
        let refused = oxid(&app, &repair);
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("requires an existing oxid.lock"));
        let locked = oxid(&app, &["lock"]);
        assert!(locked.status.success(), "{locked:?}");
        let lock = owner.join("oxid.lock");
        let locked = fs::read(&lock).unwrap();
        let refused = oxid(
            &app,
            &["registry", "repair-cache", &uri, "numbers", "1.3.0"],
        );
        assert!(!refused.status.success());
        assert!(String::from_utf8_lossy(&refused.stderr).contains("absent from oxid.lock"));
        let cache = owner.join(".oxid/registry");
        let entry = fs::read_dir(&cache)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let stored = entry.join("source/src/lib.ox");
        let damaged = b"pub fn value()->i32{return 99;}\n";
        fs::write(&stored, damaged).unwrap();
        assert!(!oxid(&app, &["run", "--frozen"]).status.success());
        let mut bad_archive = original.clone();
        bad_archive[0] ^= 1;
        fs::write(&release, bad_archive).unwrap();
        assert!(!oxid(&app, &repair).status.success());
        assert_eq!(fs::read(&stored).unwrap(), damaged);
        assert_eq!(fs::read(&lock).unwrap(), locked);
        fs::write(&release, &original).unwrap();

        success(&app, &repair);
        assert_eq!(success(&app, &["run", "--frozen"]).stdout, b"42\n");
        let moved = owner.join("old-cache");
        fs::rename(&entry, &moved).unwrap();
        symlink(&moved, &entry).unwrap();
        assert!(!oxid(&app, &repair).status.success());
        assert!(fs::symlink_metadata(&entry)
            .unwrap()
            .file_type()
            .is_symlink());
        fs::remove_file(&entry).unwrap();
        success(&app, &repair);
        let moved_registry = root.join("offline-registry");
        fs::rename(&registry, &moved_registry).unwrap();
        assert_eq!(success(&app, &["run", "--frozen"]).stdout, b"42\n");
        fs::rename(moved_registry, &registry).unwrap();
        assert_eq!(fs::read(&lock).unwrap(), locked);
        assert_eq!(fs::read_dir(cache).unwrap().count(), 1);
    }
}
