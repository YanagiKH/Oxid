//! Follow Cargo's locked library graph. Package names, crate names and names in
//! the extern prelude may all differ, including across edges to the same crate.
use super::super::{list, text};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub(super) const ENTRY: &str = "entry";
const MAX_LIBRARIES: usize = 16;

pub(super) struct Library {
    pub(super) key: String,
    pub(super) path: PathBuf,
    pub(super) dependencies: BTreeMap<String, String>,
}

/// Drop the verbatim prefix from a Windows drive path before comparing paths.
/// Cargo keeps the prefix that canonicalization adds to the selected manifest,
/// but reports the path dependencies in the same workspace without it.
fn ordinary(path: &Path) -> &Path {
    match path.to_str().and_then(|name| name.strip_prefix(r"\\?\")) {
        Some(name) if name.as_bytes().get(1..3) == Some(br":\") => Path::new(name),
        _ => path,
    }
}

fn local_file(base: &Path, path: &Path) -> Result<(), String> {
    let relative = ordinary(path)
        .strip_prefix(ordinary(base))
        .map_err(|_| format!("{} is outside {}", path.display(), base.display()))?;
    let mut current = base.to_path_buf();
    let mut parts = relative.components().peekable();
    if parts.peek().is_none() {
        return Err("expected a regular file inside the package".into());
    }
    while let Some(component) = parts.next() {
        let Component::Normal(name) = component else {
            return Err("use paths inside the package without parent components".into());
        };
        current.push(name);
        let info =
            fs::symlink_metadata(&current).map_err(|e| format!("{}: {e}", current.display()))?;
        if info.is_symlink()
            || (if parts.peek().is_some() {
                !info.is_dir()
            } else {
                !info.is_file()
            })
        {
            return Err(format!(
                "{}: use regular files and directories without symbolic links",
                current.display()
            ));
        }
    }
    Ok(())
}

fn source<'a>(workspace: &Path, package: &'a Value) -> Result<&'a Path, String> {
    let name = text(package, "name")?;
    if !package["source"].is_null() || !package["links"].is_null() {
        return Err(format!(
            "{name}: use a local Rust library without native links"
        ));
    }
    let manifest = Path::new(text(package, "manifest_path")?);
    local_file(workspace, manifest)?;
    let mut library = None;
    for target in list(package, "targets")? {
        let kinds = list(target, "kind")?;
        if kinds
            .iter()
            .any(|k| k == "custom-build" || k == "proc-macro")
        {
            return Err(format!(
                "{name}: build scripts and procedural macros require manual review"
            ));
        }
        if kinds.len() == 1 && kinds[0] == "lib" {
            let types = list(target, "crate_types")?;
            if library.is_some() || types.len() != 1 || types[0] != "lib" {
                return Err(format!(
                    "{name}: select a package with one ordinary Rust library"
                ));
            }
            if !matches!(text(target, "edition")?, "2018" | "2021" | "2024") {
                return Err(format!("{name}: use Rust edition 2018, 2021 or 2024"));
            }
            library = Some(Path::new(text(target, "src_path")?));
        }
    }
    let path = library.ok_or_else(|| format!("{name}: expected a Rust library target"))?;
    local_file(manifest.parent().ok_or("missing package directory")?, path)?;
    Ok(path)
}

fn dependency_names<'a>(
    package: &Value,
    node: &'a Value,
) -> Result<BTreeMap<&'a str, &'a str>, String> {
    let label = text(package, "name")?;
    let mut expected = 0;
    for dep in list(package, "dependencies")? {
        if dep["kind"] == "dev" {
            continue;
        }
        if !dep["kind"].is_null()
            || !dep["target"].is_null()
            || dep["optional"] != false
            || !dep["source"].is_null()
            || !dep["path"].is_string()
        {
            return Err(format!("{label}: dependency {} must be an unconditional, non-optional workspace path dependency",text(dep,"name")?));
        }
        expected += 1;
    }
    let mut result = BTreeMap::new();
    // Use names as resolved by Cargo, including [lib] names, renames and
    // normalization of hyphens. Do not infer a name from the package ID.
    for edge in list(node, "deps")? {
        let kinds = list(edge, "dep_kinds")?;
        if kinds.iter().all(|kind| kind["kind"] == "dev") {
            continue;
        }
        if kinds
            .iter()
            .any(|k| k["kind"] != "dev" && (!k["kind"].is_null() || !k["target"].is_null()))
        {
            return Err(format!(
                "{label}: unsupported conditional or build dependency"
            ));
        }
        let name = text(edge, "name")?;
        if result.insert(name, text(edge, "pkg")?).is_some() {
            return Err(format!("{label}: ambiguous library path {name}"));
        }
    }
    if expected != result.len() {
        return Err(format!(
            "{label}: Cargo did not resolve every library dependency"
        ));
    }
    Ok(result)
}

pub(super) fn resolve(manifest: &Path, metadata: &Value) -> Result<Vec<Library>, String> {
    let workspace = Path::new(text(metadata, "workspace_root")?);
    let resolved = &metadata["resolve"];
    let root = resolved["root"]
        .as_str()
        .ok_or("select a package Cargo.toml instead of the virtual workspace manifest")?;
    let members = list(metadata, "workspace_members")?
        .iter()
        .filter_map(Value::as_str)
        .collect::<BTreeSet<_>>();
    let by_id = |items: &[Value]| -> Result<BTreeMap<String, usize>, String> {
        let mut ids = BTreeMap::new();
        for (i, item) in items.iter().enumerate() {
            if ids.insert(text(item, "id")?.to_owned(), i).is_some() {
                return Err("duplicate Cargo package identity".into());
            }
        }
        Ok(ids)
    };
    let packages = list(metadata, "packages")?;
    let nodes = list(resolved, "nodes")?;
    let packages_by_id = by_id(packages)?;
    let nodes_by_id = by_id(nodes)?;
    let mut pending = vec![root];
    let mut names = BTreeMap::from([(root, ENTRY.to_owned())]);
    let mut libraries = Vec::new();
    while let Some(&id) = pending.get(libraries.len()) {
        if !members.contains(id) {
            return Err(
                "all library dependencies must be members of the selected Cargo workspace".into(),
            );
        }
        let package = &packages[*packages_by_id
            .get(id)
            .ok_or("missing package in Cargo metadata")?];
        let node = &nodes[*nodes_by_id
            .get(id)
            .ok_or("missing library in Cargo's resolved graph")?];
        if id == root
            && Path::new(text(package, "manifest_path")?)
                .canonicalize()
                .map_err(|e| e.to_string())?
                != manifest
        {
            return Err("Cargo selected a different package manifest".into());
        }
        let path = source(workspace, package)?.to_path_buf();
        let mut dependencies = BTreeMap::new();
        for (alias, target) in dependency_names(package, node)? {
            if !names.contains_key(target) {
                if pending.len() == MAX_LIBRARIES {
                    return Err("convert at most 16 libraries at a time".into());
                }
                names.insert(target, format!("dep{}", pending.len()));
                pending.push(target);
            }
            dependencies.insert(alias.to_owned(), names[target].clone());
        }
        libraries.push(Library {
            key: names[id].clone(),
            path,
            dependencies,
        });
    }
    Ok(libraries)
}

#[cfg(test)]
mod tests {
    use super::ordinary;
    use std::path::Path;

    #[test]
    fn verbatim_drive_paths_compare_as_ordinary_paths() {
        for (path, expected) in [
            (r"\\?\C:\work\Cargo.toml", r"C:\work\Cargo.toml"),
            (r"C:\work\Cargo.toml", r"C:\work\Cargo.toml"),
            (r"\\?\UNC\host\share", r"\\?\UNC\host\share"),
            (r"\\?\C:", r"\\?\C:"),
            ("/work/Cargo.toml", "/work/Cargo.toml"),
        ] {
            assert_eq!(ordinary(Path::new(path)), Path::new(expected));
        }
    }
}
