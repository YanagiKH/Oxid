//! A publisher stages and rechecks a complete library before handing it to a
//! file registry or an authenticated HTTPS registry. Both use the same archive.
use super::{
    mirror::RemoteRelease, name, ordinary, package, parse_manifest, private_stage,
    registry_packages_path, valid_hash, validate_manifest, version, write, Budget, Record,
};
use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub(super) enum Target<'a> {
    Local(PathBuf),
    Https(&'a str),
}

impl<'a> Target<'a> {
    pub(super) fn new(
        source: &str,
        token: Option<&'a str>,
        budget: &mut Budget,
    ) -> Result<Self, String> {
        if source.starts_with("https://") {
            super::fetch::validate_base(source)?;
            return Ok(Self::Https(
                token.ok_or("HTTPS publication requires --token-env NAME")?,
            ));
        }
        if token.is_some() {
            return Err("--token-env is only valid for HTTPS publication".into());
        }
        let packages = registry_packages_path(source, budget)?;
        ordinary(&packages, false)?;
        Ok(Self::Local(packages))
    }

    pub(super) fn staging_parent<'b>(&'b self, owner: &'b Path) -> &'b Path {
        match self {
            Self::Local(packages) => packages,
            Self::Https(_) => owner,
        }
    }

    pub(super) fn publish(
        self,
        source: &str,
        record: &Record,
        mut stage: package::PrivateDirectory,
        budget: &mut Budget,
    ) -> Result<(), String> {
        match self {
            Self::Local(packages) => {
                let parent = budget.join(&packages, &record.name)?;
                match fs::create_dir(&parent) {
                    Ok(()) => (),
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        ordinary(&parent, false)?
                    }
                    Err(error) => {
                        return Err(format!("cannot create registry package directory: {error}"))
                    }
                }
                let destination = budget.join(&parent, &record.version)?;
                match fs::symlink_metadata(&destination) {
                    Ok(_) => {
                        return Err("registry versions are immutable; publish a new version".into())
                    }
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => {
                        return Err(format!("cannot inspect release destination: {error}"))
                    }
                }
                fs::File::open(&stage.path)
                    .and_then(|dir| dir.sync_all())
                    .map_err(|error| format!("cannot sync staged release: {error}"))?;
                package::publish_directory(&stage.path, &destination)?;
                stage.published = true;
                for directory in [parent, packages] {
                    fs::File::open(directory)
                        .and_then(|file| file.sync_all())
                        .map_err(|error| {
                            format!("release published but directory sync failed: {error}")
                        })?;
                }
                Ok(())
            }
            Self::Https(token) => {
                let url = format!(
                    "{source}/packages/{}/{}/artifact.tar",
                    record.name, record.version
                );
                let artifact = budget.join(&stage.path, "artifact.tar")?;
                let scratch = private_stage(&stage.path, budget)?;
                let expected = record.encode(budget)?;
                crate::https::publish(&url, token, &artifact, &record.artifact)?;
                // A creation receipt is not sufficient to report success. Read the
                // immutable version back through the same endpoints consumers use.
                let remote = RemoteRelease {
                    base: source,
                    token_env: Some(token),
                    name: &record.name,
                    version: &record.version,
                    hash: &record.artifact,
                    bytes: Some(record.bytes),
                };
                let (actual, _, _) = remote.fetch(&scratch.path, budget).map_err(|error| {
                    format!("registry accepted the upload but verification failed: {error}")
                })?;
                if actual != expected.as_bytes() {
                    return Err(
                        "registry accepted the upload but returned a different release record"
                            .into(),
                    );
                }
                Ok(())
            }
        }
    }
}

pub(super) fn record(
    archive: &package::LibraryArchive,
    info: &package::LibraryInfo,
    budget: &mut Budget,
) -> Result<Record, String> {
    let raw = &archive
        .files
        .iter()
        .find(|file| file.path == "source/oxid.toml")
        .ok_or("missing publication manifest")?
        .bytes;
    let snapshot = parse_manifest(Path::new("oxid.toml"), raw, budget)?;
    let manifest = &snapshot.manifest;
    let record = Record {
        name: budget.text(manifest.name.as_deref().ok_or("library name is required")?)?,
        version: budget.text(
            manifest
                .version
                .as_deref()
                .ok_or("library version is required")?,
        )?,
        entry: budget.text(manifest.entry.as_deref().unwrap_or("src/lib.ox"))?,
        manifest: budget.digest(raw)?,
        artifact: budget.text(&info.sha256)?,
        bytes: info.bytes,
    };
    validate_manifest(archive, &record, budget)?;
    Ok(record)
}

// Server-side admission receives an archive, never a caller-provided release
// record. Reconstruct the record and install an immutable pair atomically.
pub(super) fn import(args: &[String]) -> Result<String, String> {
    let usage = "use oxid registry import FILE_URI PACKAGE VERSION ARCHIVE --sha256 HEX";
    let [_, _, source, library, release, path, flag, hash] = args else {
        return Err(usage.into());
    };
    if flag != "--sha256" || !valid_hash(hash) || !source.starts_with("file:///") {
        return Err(usage.into());
    }
    name(library)?;
    version(release)?;
    let mut budget = Budget::new()?;
    let target = Target::new(source, None, &mut budget)?;
    let (archive, info) = package::read_library(Path::new(path), &mut budget)?;
    if &info.sha256 != hash {
        return Err("registry upload differs from the declared SHA-256".into());
    }
    budget.wire(info.bytes)?;
    let record = record(&archive, &info, &mut budget)?;
    if &record.name != library || &record.version != release {
        return Err("uploaded library differs from the requested name or version".into());
    }
    let Target::Local(packages) = &target else {
        return Err(usage.into());
    };
    let stage = private_stage(packages, &mut budget)?;
    let artifact = budget.join(&stage.path, "artifact.tar")?;
    let mut file = package::new_file(&artifact)?;
    if package::write_library(&archive, &mut file, &mut budget)? != info {
        return Err("registry upload is not a canonical archive".into());
    }
    file.sync_all().map_err(|error| error.to_string())?;
    drop(file);
    write(
        &budget.join(&stage.path, "release.toml")?,
        record.encode(&mut budget)?.as_bytes(),
    )?;
    target.publish(source, &record, stage, &mut budget)?;
    Ok(format!("imported {library} {release} (sha256:{hash})\n"))
}
