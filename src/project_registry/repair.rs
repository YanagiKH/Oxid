use super::{
    mirror::RemoteRelease, name, ordinary, prepare_cache, private_stage, read_regular,
    read_release_archive, registry_package_path, stage_cache, version, Budget, Pin, Record,
};
use crate::{project_lock, project_package as package};
use std::{fs, io, path::Path};

pub(super) fn command(args: &[String]) -> Result<String, String> {
    let usage = "use oxid registry repair-cache FILE_URI PACKAGE VERSION or FILE_URI --all [--from HTTPS_BASE [--token-env NAME]]";
    let [_, _, source, selection @ ..] = args else {
        return Err(usage.into());
    };
    let (release, flags) = match selection {
        [flag, flags @ ..] if flag == "--all" => (None, flags),
        [library, release, flags @ ..] => {
            name(library)?;
            version(release)?;
            (Some((library.as_str(), release.as_str())), flags)
        }
        _ => return Err(usage.into()),
    };
    let remote = if source.starts_with("https://") {
        super::fetch::validate_base(source)?;
        let token_env = match flags {
            [] => None,
            [flag, name] if flag == "--token-env" => Some(name.as_str()),
            _ => return Err("use registry repair-cache HTTPS_BASE PACKAGE VERSION or HTTPS_BASE --all [--token-env NAME]".into()),
        };
        Some((source.as_str(), token_env))
    } else {
        match flags {
            [] => None,
            [flag, base] if flag == "--from" => Some((base.as_str(), None)),
            [flag, base, token, name] if flag == "--from" && token == "--token-env" => {
                Some((base.as_str(), Some(name.as_str())))
            }
            _ => return Err(usage.into()),
        }
    };
    let owner = crate::project_cli::registry_cache_owner()?;
    let mut budget = Budget::new()?;
    let source = budget.normalized_uri(source)?;
    let lock = project_lock::registry_trust(&owner, &mut budget)?
        .ok_or("repair-cache requires an existing oxid.lock")?;
    if let Some((library, release)) = release {
        let pin = lock
            .registry_pin(&source, library, release)
            .ok_or("the requested registry release is absent from oxid.lock")?;
        restore(&owner, pin, remote, &mut budget)?;
        return Ok(format!(
            "restored cached {library} {release} from oxid.lock\n"
        ));
    }

    let mut count = 0;
    for pin in lock.registry_pins().filter(|pin| pin.source == source) {
        restore(&owner, pin, remote, &mut budget).map_err(|error| {
            format!(
                "cannot restore {} {}: {error} ({count} releases restored)",
                pin.name, pin.version
            )
        })?;
        count += 1;
    }
    if count == 0 {
        return Err("no releases from this registry appear in oxid.lock".into());
    }
    Ok(format!("restored {count} cached releases from oxid.lock\n"))
}

fn restore(
    owner: &Path,
    pin: &Pin,
    remote: Option<(&str, Option<&str>)>,
    budget: &mut Budget,
) -> Result<(), String> {
    let parent = budget.join(owner, ".oxid/registry")?;
    let identity = budget.identity(&pin.source, &pin.name, &pin.version)?;
    let destination = budget.join(&parent, &identity)?;
    let previous = match fs::symlink_metadata(&destination) {
        Ok(metadata) => {
            ordinary(&destination, false)?;
            Some(metadata)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("cannot inspect registry cache: {error}")),
    };

    let (raw, archive, info) = if let Some((base, token_env)) = remote {
        ordinary(owner, false)?;
        let incoming = private_stage(owner, budget)?;
        RemoteRelease {
            base,
            token_env,
            name: &pin.name,
            version: &pin.version,
            hash: &pin.artifact,
            bytes: Some(pin.bytes),
        }
        .fetch(&incoming.path, budget)?
    } else {
        local_release(pin, budget)?
    };
    prepare_cache(owner, &parent, budget)?;
    let mut stage = stage_cache(&parent, &archive, &info, &raw, budget)?;
    if let Some(previous) = previous {
        exchange_cache(&stage.path, &destination, &previous)?;
    } else {
        package::publish_directory(&stage.path, &destination)?;
        stage.published = true;
    }
    fs::File::open(&parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| {
            format!("cache was repaired but its directory could not be synced: {error}")
        })?;
    Ok(())
}

fn local_release(
    pin: &Pin,
    budget: &mut Budget,
) -> Result<(Vec<u8>, package::LibraryArchive, package::LibraryInfo), String> {
    let package = registry_package_path(&pin.source, &pin.name, budget)?;
    let release_dir = budget.join(&package, &pin.version)?;
    ordinary(&release_dir, false)?;
    let record_path = budget.join(&release_dir, "release.toml")?;
    let raw = read_regular(&record_path, 1024 * 1024, budget)?;
    let record = Record::decode(&raw, budget)?;
    if record.name != pin.name
        || record.version != pin.version
        || record.artifact != pin.artifact
        || record.bytes != pin.bytes
    {
        return Err(
            "the registry release differs from the version and checksum in oxid.lock".into(),
        );
    }
    let (archive, info) = read_release_archive(&release_dir, &record, budget)?;
    Ok((raw, archive, info))
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn exchange_cache(stage: &Path, cache: &Path, previous: &fs::Metadata) -> Result<(), String> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt, os::unix::fs::MetadataExt};
    ordinary(cache, false)?;
    let current = fs::symlink_metadata(cache)
        .map_err(|error| format!("cannot recheck registry cache: {error}"))?;
    if !current.is_dir()
        || previous.dev() != current.dev()
        || previous.ino() != current.ino()
        || previous.ctime() != current.ctime()
        || previous.ctime_nsec() != current.ctime_nsec()
    {
        return Err("registry cache changed during repair; retry the command".into());
    }
    let stage =
        CString::new(stage.as_os_str().as_bytes()).map_err(|_| "invalid cache stage path")?;
    let cache = CString::new(cache.as_os_str().as_bytes()).map_err(|_| "invalid cache path")?;
    // Exchange the complete directories on the same filesystem. The private
    // stage guard removes the replaced cache after the new entry is installed.
    #[cfg(target_os = "linux")]
    let renamed = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            stage.as_ptr(),
            libc::AT_FDCWD,
            cache.as_ptr(),
            libc::RENAME_EXCHANGE,
        )
    };
    #[cfg(target_os = "macos")]
    let renamed = unsafe { libc::renamex_np(stage.as_ptr(), cache.as_ptr(), libc::RENAME_SWAP) };
    if renamed == 0 {
        Ok(())
    } else {
        Err(format!(
            "cannot replace registry cache: {}",
            io::Error::last_os_error()
        ))
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn exchange_cache(_stage: &Path, _cache: &Path, _previous: &fs::Metadata) -> Result<(), String> {
    Err("registry cache repair requires Linux or macOS".into())
}
