//! An HTTPS origin never triggers implicit network I/O. The only request
//! authority here is the URL and digest provided to the fetch command.
use super::{
    mirror::RemoteRelease, name, ordinary, prepare_cache, private_stage, read_regular,
    read_release_archive, stage_cache, valid_hash, verify_tree, version, Budget, Record,
};
use crate::{https, project_lock, project_package};
use std::{fs, io};

pub(super) fn validate_base(base: &str) -> Result<(), String> {
    https::check_url(base)?;
    // Reserve URL space for the longest valid name, version and artifact path.
    if base.len() > 1900 {
        return Err("registry HTTPS base exceeds 1900 bytes".into());
    }
    let mut parts = base["https://".len()..].split('/');
    let authority = parts.next().unwrap_or_default();
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.starts_with('0')
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().is_err()
        {
            return Err("invalid HTTPS registry port".into());
        }
        host
    } else {
        authority
    };
    if host.len() > 253
        || host.split('.').any(|part| {
            part.is_empty()
                || part.len() > 63
                || part.starts_with('-')
                || part.ends_with('-')
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        })
    {
        return Err("use a lowercase DNS name or IPv4 address for the registry".into());
    }
    // URL clients can interpret short, hexadecimal or octal host components
    // as an IPv4 address. Accept only the unambiguous dotted-decimal form.
    if host.split('.').all(|part| {
        part.strip_prefix("0x").map_or_else(
            || part.bytes().all(|b| b.is_ascii_digit()),
            |digits| digits.bytes().all(|b| b.is_ascii_hexdigit()),
        )
    }) && host.parse::<std::net::Ipv4Addr>().is_err()
    {
        return Err("invalid IPv4 address for the registry".into());
    }
    if parts.any(|part| {
        matches!(part, "" | "." | "..")
            || !part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    }) {
        return Err("use plain HTTPS registry path segments without a trailing slash".into());
    }
    Ok(())
}

pub(super) fn command(args: &[String]) -> Result<String, String> {
    let usage =
        "use oxid registry fetch HTTPS_BASE PACKAGE VERSION --sha256 HEX [--token-env NAME]";
    let [_, _, base, library, release, flag, hash, flags @ ..] = args else {
        return Err(usage.into());
    };
    if flag != "--sha256" || !valid_hash(hash) {
        return Err("registry fetch requires --sha256 and a lowercase SHA-256".into());
    }
    let token_env = match flags {
        [] => None,
        [flag, key] if flag == "--token-env" && !key.is_empty() && !key.starts_with('-') => {
            Some(key.as_str())
        }
        _ => return Err(usage.into()),
    };
    validate_base(base)?;
    name(library)?;
    version(release)?;
    let owner = crate::project_cli::registry_cache_owner()?;
    let mut budget = Budget::new()?;
    let locked = project_lock::registry_trust(&owner, &mut budget)?;
    let pin = locked
        .as_ref()
        .and_then(|lock| lock.registry_pin(base, library, release));
    if pin.is_some_and(|pin| &pin.artifact != hash) {
        return Err("the supplied SHA-256 conflicts with oxid.lock".into());
    }
    let parent = budget.join(&owner, ".oxid/registry")?;
    let id = budget.identity(base, library, release)?;
    let destination = budget.join(&parent, &id)?;
    ordinary(&owner, false)?;
    prepare_cache(&owner, &parent, &mut budget)?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            ordinary(&destination, false)?;
            let path = budget.join(&destination, "release.toml")?;
            let raw = read_regular(&path, 8192, &mut budget)?;
            let record = Record::decode(&raw, &mut budget)?;
            if record.name != *library
                || record.version != *release
                || record.artifact != *hash
                || pin.is_some_and(|pin| pin.bytes != record.bytes)
            {
                return Err("cached registry release differs from the requested identity".into());
            }
            let (archive, _) = read_release_archive(&destination, &record, &mut budget)?;
            verify_tree(&destination, &archive, &mut budget)?;
            return Ok(format!(
                "already cached {library} {release} (sha256:{hash})\n"
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("cannot inspect registry cache: {error}")),
    }

    let incoming = private_stage(&parent, &mut budget)?;
    let (raw, archive, info) = RemoteRelease {
        base,
        token_env,
        name: library,
        version: release,
        hash,
        bytes: pin.map(|pin| pin.bytes),
    }
    .fetch(&incoming.path, &mut budget)?;
    let mut staged = stage_cache(&parent, &archive, &info, &raw, &mut budget)?;
    project_package::publish_directory(&staged.path, &destination)?;
    staged.published = true;
    fs::File::open(&parent)
        .and_then(|directory| directory.sync_all())
        .map_err(|error| format!("package cached but directory sync failed: {error}"))?;
    Ok(format!("cached {library} {release} (sha256:{hash})\n"))
}
