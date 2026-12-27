//! Inspect a Cargo workspace or convert Rust functions to a checked Oxid module.
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

mod convert;
mod source;

const USAGE: &str =
    "Usage: oxid migrate rust [project-directory|Cargo.toml] [--message-format=text|json]\n       oxid migrate rust --emit-oxid [--modules] [--checked-arithmetic] file.rs\n       oxid migrate rust --emit-oxid --cargo-lib [--checked-arithmetic] path/to/Cargo.toml";
const METADATA_LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn dispatch(args: &[String]) -> Option<i32> {
    let (command, args) = args.split_first()?;
    if command != "migrate" {
        return None;
    }
    if matches!(args, [help] | [_, help] if matches!(help.as_str(), "--help" | "-h")) {
        println!("{USAGE}");
        return Some(0);
    }
    match migrate(args) {
        Ok(()) => Some(0),
        Err(message) => {
            eprintln!("error: {message}");
            Some(1)
        }
    }
}

fn migrate(args: &[String]) -> Result<(), String> {
    let Some((language, args)) = args.split_first() else {
        return Err(USAGE.into());
    };
    if language != "rust" {
        return Err(USAGE.into());
    }
    let mut path = None;
    let mut format = None;
    let mut emit = false;
    let mut checked = false;
    let mut modules = false;
    let mut cargo_lib = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--emit-oxid" && !emit {
            emit = true;
        } else if arg == "--cargo-lib" && !cargo_lib {
            cargo_lib = true;
        } else if arg == "--modules" && !modules {
            modules = true;
        } else if arg == "--checked-arithmetic" && !checked {
            checked = true;
        } else if arg == "--message-format" || arg.starts_with("--message-format=") {
            let value = arg
                .strip_prefix("--message-format=")
                .or_else(|| args.next().map(String::as_str));
            if format.is_some() || !matches!(value, Some("text" | "json")) {
                return Err("specify --message-format=text or --message-format=json once".into());
            }
            format = value;
        } else if arg.starts_with('-') || path.replace(Path::new(arg)).is_some() {
            return Err(USAGE.into());
        }
    }

    if emit || checked || modules || cargo_lib {
        if !emit || format.is_some() || (cargo_lib && modules) {
            return Err(USAGE.into());
        }
        let path = path.ok_or(USAGE)?;
        let module = if cargo_lib {
            let manifest = manifest_path(path)?;
            let metadata = cargo_metadata(&manifest, true)?;
            convert::library(&manifest, &metadata, checked)
        } else {
            convert::module(path, checked, modules)
        }
        .map_err(|error| format!("{}: {error}", path.display()))?;
        return io::stdout()
            .lock()
            .write_all(module.as_bytes())
            .map_err(|error| format!("cannot write the Oxid module: {error}"));
    }
    let path = path.unwrap_or_else(|| Path::new("."));
    let manifest = manifest_path(path)?;
    let report = inventory(&cargo_metadata(&manifest, false)?)?;
    let mut output = io::stdout().lock();
    if format == Some("json") {
        serde_json::to_writer_pretty(&mut output, &report)
            .map_err(|error| format!("cannot write the migration inventory: {error}"))?;
        writeln!(output).map_err(|error| error.to_string())
    } else {
        print_inventory(&mut output, &report).map_err(|error| error.to_string())
    }
}

fn manifest_path(path: &Path) -> Result<std::path::PathBuf, String> {
    let manifest = if path.is_dir() {
        path.join("Cargo.toml")
    } else {
        path.to_path_buf()
    };
    if manifest.file_name().and_then(|name| name.to_str()) != Some("Cargo.toml")
        || !manifest.is_file()
    {
        return Err(format!(
            "cannot find a Cargo.toml file at {}",
            manifest.display()
        ));
    }
    manifest
        .canonicalize()
        .map_err(|error| format!("cannot locate Cargo.toml: {error}"))
}

fn cargo_metadata(manifest: &Path, resolve: bool) -> Result<Value, String> {
    let mut command = Command::new("cargo");
    command
        .current_dir(
            manifest
                .parent()
                .ok_or("Cargo.toml must be in a directory")?,
        )
        .env("RUSTUP_AUTO_INSTALL", "0")
        // Cargo can print progress while waiting for another process to
        // release its package cache. Keep Cargo's errors on stderr.
        .args([
            "metadata",
            "--quiet",
            "--format-version=1",
            "--offline",
            "--locked",
        ]);
    if !resolve {
        command.arg("--no-deps");
    }
    let mut cargo = command
        .arg("--manifest-path")
        .arg(manifest)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| {
            format!("cannot start Cargo. Install Cargo and put it on PATH: {error}")
        })?;
    let mut output = Vec::new();
    let read = cargo
        .stdout
        .take()
        .expect("Cargo stdout was piped")
        .take(METADATA_LIMIT as u64 + 1)
        .read_to_end(&mut output);
    if read.is_err() || output.len() > METADATA_LIMIT {
        let _ = cargo.kill();
        let _ = cargo.wait();
        read.map_err(|error| format!("cannot read Cargo metadata: {error}"))?;
        return Err("Cargo metadata exceeds 8 MiB".into());
    }
    let status = cargo
        .wait()
        .map_err(|error| format!("cannot wait for Cargo: {error}"))?;
    if !status.success() {
        return Err(format!("Cargo could not read the workspace ({status})"));
    }
    serde_json::from_slice(&output)
        .map_err(|error| format!("Cargo returned invalid metadata: {error}"))
}

fn list<'a>(value: &'a Value, field: &str) -> Result<&'a [Value], String> {
    value[field]
        .as_array()
        .map(Vec::as_slice)
        .ok_or_else(|| format!("Cargo metadata is missing {field}"))
}

fn text<'a>(value: &'a Value, field: &str) -> Result<&'a str, String> {
    value[field]
        .as_str()
        .ok_or_else(|| format!("Cargo metadata is missing {field}"))
}

fn inventory(metadata: &Value) -> Result<Value, String> {
    let workspace = text(metadata, "workspace_root")?;
    let source_root = Path::new(workspace)
        .canonicalize()
        .map_err(|error| format!("cannot locate the Cargo workspace: {error}"))?;
    let mut packages = Vec::new();
    let mut members = list(metadata, "workspace_members")?
        .iter()
        .map(Value::as_str)
        .collect::<Option<HashSet<_>>>()
        .ok_or("Cargo workspace member IDs must be strings")?;
    for package in list(metadata, "packages")? {
        if !members.remove(text(package, "id")?) {
            continue;
        }
        let mut targets = Vec::new();
        let mut source_paths = Vec::new();
        let mut dependencies = Vec::new();
        let mut review = Vec::new();
        for target in list(package, "targets")? {
            let kinds = list(target, "kind")?;
            let crate_types = list(target, "crate_types")?;
            let name = text(target, "name")?;
            if kinds.iter().any(|kind| kind == "custom-build") {
                review.push(format!(
                    "Review build script {name} for generated code and build inputs."
                ));
            }
            if kinds.iter().any(|kind| kind == "proc-macro") {
                review.push(format!("Review procedural macro {name} and its callers."));
            }
            if crate_types
                .iter()
                .any(|kind| matches!(kind.as_str(), Some("cdylib" | "staticlib")))
            {
                review.push(format!("Review the external ABI of library {name}."));
            }
            let source = text(target, "src_path")?;
            source_paths.push(Path::new(source));
            targets.push(json!({"name": name, "kinds": kinds, "crate_types": crate_types,
                               "source": source, "required_features": target["required-features"].as_array().cloned().unwrap_or_default()}));
        }
        for dependency in list(package, "dependencies")? {
            let source = if dependency["path"].is_string() {
                "path"
            } else {
                match dependency["source"]
                    .as_str()
                    .and_then(|source| source.split_once('+'))
                {
                    Some(("git", _)) => "git",
                    Some(("registry" | "sparse", _)) => "registry",
                    _ => "other",
                }
            };
            dependencies.push(json!({"name": text(dependency, "name")?, "rename": dependency["rename"],
                "requirement": text(dependency, "req")?, "kind": dependency["kind"].as_str().unwrap_or("normal"),
                "source": source, "target": dependency["target"], "optional": dependency["optional"],
                "default_features": dependency["uses_default_features"], "features": list(dependency, "features")?}));
        }
        if !dependencies.is_empty() {
            review.push(
                "Identify an Oxid package or a native library boundary for each dependency."
                    .to_owned(),
            );
        }
        let features = package["features"]
            .as_object()
            .ok_or("Cargo metadata is missing features")?;
        let links = package["links"].as_str();
        if let Some(library) = links {
            review.push(format!("Review how the package links to {library}."));
        }
        if !features.is_empty()
            || dependencies
                .iter()
                .any(|dependency| dependency["target"].is_string())
        {
            review.push("Review feature flags and target-specific configuration.".to_owned());
        }
        let source_review = source::inspect(&source_root, source_paths);
        packages.push(json!({"name": text(package, "name")?, "version": text(package, "version")?,
                            "edition": text(package, "edition")?, "rust_version": package["rust_version"],
                            "manifest": text(package, "manifest_path")?, "targets": targets,
                            "dependencies": dependencies, "features": features, "links": links, "review": review, "source_review": source_review}));
    }
    if !members.is_empty() {
        return Err("Cargo metadata is missing workspace members".into());
    }
    packages.sort_by(|left, right| left["manifest"].as_str().cmp(&right["manifest"].as_str()));
    Ok(
        json!({"schema_version": 1, "kind": "rust-migration-inventory",
              "workspace_root": workspace, "packages": packages,
              "source_review_required": true}),
    )
}

fn print_inventory(output: &mut impl Write, report: &Value) -> io::Result<()> {
    writeln!(
        output,
        "Rust workspace {}",
        report["workspace_root"].as_str().unwrap_or_default()
    )?;
    for package in report["packages"].as_array().expect("inventory packages") {
        writeln!(
            output,
            "\n{} {} (Rust {})",
            package["name"].as_str().unwrap_or_default(),
            package["version"].as_str().unwrap_or_default(),
            package["edition"].as_str().unwrap_or_default()
        )?;
        for target in package["targets"].as_array().expect("inventory targets") {
            let kinds = target["kinds"].as_array().expect("inventory target kinds");
            let kinds = kinds
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                output,
                "  Target {} ({kinds})",
                target["name"].as_str().unwrap_or_default()
            )?;
        }
        for dependency in package["dependencies"]
            .as_array()
            .expect("inventory dependencies")
        {
            writeln!(
                output,
                "  Dependency {} {} ({})",
                dependency["rename"]
                    .as_str()
                    .or_else(|| dependency["name"].as_str())
                    .unwrap_or_default(),
                dependency["requirement"].as_str().unwrap_or_default(),
                dependency["source"].as_str().unwrap_or_default()
            )?;
        }
        for finding in package["source_review"]
            .as_array()
            .expect("source review findings")
        {
            let path = finding["path"].as_str().expect("source path");
            let kind = finding["kind"].as_str().expect("source finding");
            if let Some(line) = finding["line"].as_u64() {
                writeln!(output, "  {path}:{line}: {kind}")?;
            } else {
                writeln!(output, "  {path}: {kind}")?;
            }
        }
        for item in package["review"]
            .as_array()
            .expect("inventory review tasks")
        {
            writeln!(output, "  {}", item.as_str().expect("review task text"))?;
        }
    }
    writeln!(output, "\nReview the Rust source for safety contracts, lifetimes and language features before porting it.")
}
