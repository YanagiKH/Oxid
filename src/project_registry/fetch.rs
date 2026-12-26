//! An HTTPS origin never triggers implicit network I/O. The only request
//! authority here is the URL and digest provided to the fetch command.
use super::{
    mirror::RemoteRelease, name, ordinary, prepare_cache, private_stage, read_regular,
    read_release_archive, registry_package_path, stage_cache, valid_hash, verify_tree, version,
    version_parts, visit_releases, write, Budget, CompatibleVersion, Dependency, Record,
    MAX_SEARCH_ENTRIES,
};
use crate::{https, project_lock, project_package};
use std::{fmt::Write as _, fs, io, path::Path};

const VERSIONS_HEADER: &str = "Oxid registry versions 1\n";
// Three u32 components, two separators and LF.
const VERSIONS_LIMIT: usize = VERSIONS_HEADER.len() + MAX_SEARCH_ENTRIES * 33;

pub(super) fn versions(source: &str, library: &str, budget: &mut Budget) -> Result<String, String> {
    name(library)?;
    budget.metadata(super::resources::version_selection_bytes())?;
    let package = registry_package_path(source, library, budget)?;
    let mut rows = Vec::new();
    budget.reserve(&mut rows, MAX_SEARCH_ENTRIES)?;
    let mut remaining = MAX_SEARCH_ENTRIES;
    visit_releases(
        &package,
        |_| true,
        &mut remaining,
        budget,
        |parts, _| rows.push(parts),
    )?;
    rows.sort_unstable();
    let mut text = budget.string(VERSIONS_LIMIT)?;
    text.push_str(VERSIONS_HEADER);
    for [major, minor, patch] in rows {
        writeln!(text, "{major}.{minor}.{patch}").map_err(|_| "cannot format registry versions")?;
    }
    Ok(text)
}

fn select(body: &[u8], requirement: CompatibleVersion) -> Result<&str, String> {
    let rows = std::str::from_utf8(body)
        .ok()
        .filter(|text| text.len() <= VERSIONS_LIMIT && text.ends_with('\n'))
        .and_then(|text| text.strip_prefix(VERSIONS_HEADER))
        .ok_or("invalid registry version list")?;
    let mut previous = None;
    let mut selected = None;
    for (index, row) in rows.split_terminator('\n').enumerate() {
        let candidate = version_parts(row)?;
        if index >= MAX_SEARCH_ENTRIES || previous.is_some_and(|prior| prior >= candidate) {
            return Err(
                "registry versions must be unique and sorted, with at most 4096 entries".into(),
            );
        }
        previous = Some(candidate);
        if requirement.accepts(candidate) {
            selected = Some(row);
        }
    }
    selected.ok_or_else(|| "no compatible registry release".into())
}

fn download_version(
    base: &str,
    library: &str,
    minimum: &str,
    variable: Option<&str>,
    budget: &mut Budget,
) -> Result<String, String> {
    let requirement = CompatibleVersion(version_parts(minimum)?);
    let mut url = budget.string(base.len() + library.len() + "/versions/.txt".len())?;
    write!(url, "{base}/versions/{library}.txt").map_err(|_| "cannot construct registry URL")?;
    let mut body = Vec::new();
    budget.reserve(&mut body, VERSIONS_LIMIT)?;
    https::download(&url, variable, VERSIONS_LIMIT as u64, 30, &mut body).map_err(|error| {
        match error {
            https::Error::TooLarge => "registry version list is too large".to_owned(),
            https::Error::Request(message) => message,
        }
    })?;
    budget.text(select(&body, requirement)?)
}

// The cached hint only locates a release. The normal resolver checks the
// origin, name, exact version, archive and manifest checksum independently.
pub(super) fn cached_version(
    owner: &Path,
    base: &str,
    dependency: &Dependency,
    requirement: CompatibleVersion,
    budget: &mut Budget,
) -> Result<String, String> {
    budget.metadata(super::resources::cached_version_bytes())?;
    let hash = dependency
        .sha256
        .as_deref()
        .ok_or("HTTPS ranges require a trusted SHA-256")?;
    let root = budget.join(owner, ".oxid")?;
    let parent = budget.join(&root, "registry-versions")?;
    let id = budget.identity(base, &dependency.name, hash)?;
    let directory = budget.join(&parent, &id)?;
    let path = budget.join(&directory, "version")?;
    for dir in [&root, &parent, &directory] {
        if matches!(fs::symlink_metadata(dir), Err(error) if error.kind()==io::ErrorKind::NotFound)
        {
            return Err(format!("{} {} has no cached selection. Use oxid registry fetch with the same range and SHA-256", dependency.name, dependency.version));
        }
        ordinary(dir, false)?;
    }
    let bytes = read_regular(&path, 32, budget)?;
    let value = std::str::from_utf8(&bytes).map_err(|_| "invalid cached release version")?;
    if !requirement.accepts(version_parts(value)?) {
        return Err("cached release does not satisfy the requested version range".into());
    }
    budget.text(value)
}

fn remember_version(
    owner: &Path,
    base: &str,
    library: &str,
    release: &str,
    hash: &str,
    budget: &mut Budget,
) -> Result<(), String> {
    let parent = budget.join(owner, ".oxid/registry-versions")?;
    prepare_cache(owner, &parent, budget)?;
    let id = budget.identity(base, library, hash)?;
    let destination = budget.join(&parent, &id)?;
    match fs::symlink_metadata(&destination) {
        Ok(_) => {
            ordinary(&destination, false)?;
            let path = budget.join(&destination, "version")?;
            if read_regular(&path, 32, budget)? != release.as_bytes() {
                return Err("cached version differs from the verified registry release".into());
            }
            return Ok(());
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(format!("cannot check cached registry version: {e}")),
    }
    let mut staged = private_stage(&parent, budget)?;
    write(&budget.join(&staged.path, "version")?, release.as_bytes())?;
    fs::File::open(&staged.path)
        .and_then(|file| file.sync_all())
        .map_err(|e| format!("cannot sync registry version: {e}"))?;
    project_package::publish_directory(&staged.path, &destination)?;
    staged.published = true;
    fs::File::open(&parent)
        .and_then(|file| file.sync_all())
        .map_err(|e| format!("cannot sync registry versions: {e}"))
}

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
    let minimum = release.strip_prefix('^');
    version(minimum.unwrap_or(release))?;
    let owner = crate::project_cli::registry_cache_owner()?;
    let mut budget = Budget::new()?;
    let locked = project_lock::registry_trust(&owner, &mut budget)?;
    let selected = minimum
        .map(|value| download_version(base, library, value, token_env, &mut budget))
        .transpose()?;
    let release = selected.as_ref().unwrap_or(release);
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
            if selected.is_some() {
                remember_version(&owner, base, library, release, hash, &mut budget)?;
            }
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
    if selected.is_some() {
        remember_version(&owner, base, library, release, hash, &mut budget)?;
    }
    Ok(format!("cached {library} {release} (sha256:{hash})\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_latest_compatible_version_across_major_and_zero_major_boundaries() {
        let body =
            b"Oxid registry versions 1\n0.0.1\n0.0.2\n0.2.3\n0.2.4\n0.3.1\n1.2.1\n1.10.0\n2.0.0\n";
        for (minimum, expected) in [
            ([0, 0, 1], "0.0.1"),
            ([0, 2, 1], "0.2.4"),
            ([0, 3, 1], "0.3.1"),
            ([1, 0, 0], "1.10.0"),
            ([2, 0, 0], "2.0.0"),
        ] {
            assert_eq!(select(body, CompatibleVersion(minimum)).unwrap(), expected);
        }
        for minimum in [[0, 0, 3], [0, 2, 5], [1, 11, 0], [3, 0, 0]] {
            assert!(select(body, CompatibleVersion(minimum)).is_err());
        }
    }

    #[test]
    fn remote_versions_validate_all_rows_even_after_a_compatible_release() {
        let minimum = CompatibleVersion([1, 0, 0]);
        for invalid in [
            "1.0.0\n",
            "0.9.0\n",
            "2.0.1",
            "2.00.0\n",
            "2.0.1\r\n",
            "2.0.0/?\n",
            "2.0.0\n\n",
            "4294967296.1.0\n",
        ] {
            assert!(select(
                format!("{VERSIONS_HEADER}1.0.0\n{invalid}").as_bytes(),
                minimum
            )
            .is_err());
        }
        assert!(select(b"1.0.0\n", minimum).is_err());
        assert!(select(b"Oxid registry versions 1\n1.0.0\n\xff\n", minimum).is_err());
        let mut text = String::from(VERSIONS_HEADER);
        for patch in 0..MAX_SEARCH_ENTRIES {
            writeln!(text, "1.0.{patch}").unwrap();
        }
        assert_eq!(select(text.as_bytes(), minimum).unwrap(), "1.0.4095");
        text.push_str("1.0.4096\n");
        assert!(select(text.as_bytes(), minimum).is_err());
    }
}
