#![cfg(all(
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64")
))]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn succeeded(output: Output) -> Output {
    assert!(output.status.success(), "{output:?}");
    output
}

fn git(repository: &Path, args: &[&str]) -> String {
    let output = succeeded(
        Command::new("git")
            .current_dir(repository)
            .args([
                "-c",
                "user.name=Oxid tests",
                "-c",
                "user.email=tests@oxid.invalid",
            ])
            .args(args)
            .output()
            .unwrap(),
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn oxid(directory: &Path, args: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
    command
        .current_dir(directory)
        .env_remove("OXID_PATH")
        .args(args);
    command
}

#[test]
fn pinned_git_library_runs_from_a_source_bundle_without_git() {
    let root = std::env::temp_dir().join(format!("oxid-portable-git-{}", std::process::id()));
    fs::create_dir(&root).unwrap();
    let fixture = Fixture(root.canonicalize().unwrap());
    let repository = fixture.0.join("remote");
    let app = fixture.0.join("app");
    fs::create_dir_all(repository.join("src")).unwrap();
    fs::create_dir_all(app.join("src")).unwrap();
    fs::write(
        repository.join("oxid.toml"),
        "[project]\nname=\"numbers\"\nversion=\"1.0.0\"\nedition=\"typed-preview\"\nkind=\"lib\"\n",
    )
    .unwrap();
    fs::write(
        repository.join("src/lib.ox"),
        "pub fn answer()->i32{return 42;}",
    )
    .unwrap();
    git(&repository, &["init", "--quiet"]);
    git(&repository, &["add", "."]);
    git(
        &repository,
        &["commit", "--quiet", "-m", "Publish the answer"],
    );
    let revision = git(&repository, &["rev-parse", "HEAD"]);
    let source = format!("git+file://{}#{revision}", repository.display());
    fs::write(app.join("oxid.toml"), format!(
        "[project]\nname=\"git-app\"\nedition=\"typed-preview\"\n[build]\nentry-mode=\"result\"\n[dependencies]\nnumbers={source:?}\n"
    )).unwrap();
    fs::write(
        app.join("src/main.ox"),
        "fn main()->i32{return crate::numbers::answer();}",
    )
    .unwrap();

    succeeded(oxid(&app, &["lock"]).output().unwrap());
    let lock = fs::read(app.join("oxid.lock")).unwrap();
    fs::rename(&repository, fixture.0.join("remote-unavailable")).unwrap();
    let run = succeeded(oxid(&app, &["run", "--frozen"]).output().unwrap());
    assert_eq!(run.stdout, b"42\n");
    succeeded(
        oxid(&app, &["package", "--frozen", "--output", "app.oxpkg.tar"])
            .output()
            .unwrap(),
    );
    assert_eq!(fs::read(app.join("oxid.lock")).unwrap(), lock);

    let archive = fixture.0.join("app.oxpkg.tar");
    fs::rename(app.join("app.oxpkg.tar"), &archive).unwrap();
    fs::rename(&app, fixture.0.join("app-unavailable")).unwrap();
    let unpacked = fixture.0.join("unpacked");
    let empty_path = fixture.0.join("no-tools");
    fs::create_dir(&empty_path).unwrap();
    succeeded(
        oxid(&fixture.0, &["package", "--extract"])
            .arg(&archive)
            .arg("--output")
            .arg(&unpacked)
            .env("PATH", &empty_path)
            .output()
            .unwrap(),
    );
    let run = succeeded(
        oxid(&unpacked.join("source"), &["run", "--frozen"])
            .env("PATH", &empty_path)
            .output()
            .unwrap(),
    );
    assert_eq!(run.stdout, b"42\n");
    assert!(run.stderr.is_empty());
}
