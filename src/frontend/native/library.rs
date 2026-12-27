//! Scalar static and shared library linkage and complete no-replace publication.
//! No runtime.c, executable adapter, object cache or source reopening is used.
mod rust;
use super::*;
use crate::frontend::{
    native_library::{
        Delivery, Linkage, Options, ScalarResult, Signature, BATCH_SYMBOL, CALLBACK_SYMBOL,
        HOST_SYMBOL, OWNED_BATCH_SYMBOL, RELEASE_SYMBOL,
    },
    project::{packages::PackageSpec, ProjectSources},
};
use serde::ser::{Serialize, SerializeSeq, SerializeStruct, Serializer};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{Read, Seek},
    mem::size_of,
};

const SHARED_LIBRARY: &str = if cfg!(windows) {
    "oxid_library.dll"
} else if cfg!(target_os = "macos") {
    "liboxid_library.dylib"
} else {
    "liboxid_library.so"
};
const STATIC_LIBRARY: &str = if cfg!(windows) {
    "oxid_library.lib"
} else {
    "liboxid_library.a"
};
const RUST: &str = "oxid_library.rs";
const HEADER: &str = "oxid_library.h";
const IMPORT_LIBRARY: &str = "oxid_library.lib";
const fn exports(result: ScalarResult, delivery: Delivery) -> &'static str {
    if matches!(delivery, Delivery::Host) {
        return if cfg!(target_os = "macos") {
            "_oxid_library_abi_version\n_oxid_library_host_v1\n"
        } else {
            "{ global: oxid_library_abi_version; oxid_library_host_v1; local: *; };\n"
        };
    }
    if matches!(delivery, Delivery::OwnedBatch) {
        return if cfg!(target_os = "macos") {
            "_oxid_library_abi_version\n_oxid_library_owned_batch_v1\n_oxid_library_release_v1\n"
        } else {
            "{ global: oxid_library_abi_version; oxid_library_owned_batch_v1; oxid_library_release_v1; local: *; };\n"
        };
    }
    if matches!(delivery, Delivery::Batch) {
        return if cfg!(target_os = "macos") {
            "_oxid_library_abi_version\n_oxid_library_batch_v1\n"
        } else {
            "{ global: oxid_library_abi_version; oxid_library_batch_v1; local: *; };\n"
        };
    }
    if matches!(delivery, Delivery::Callback) {
        return if cfg!(target_os = "macos") {
            "_oxid_library_abi_version\n_oxid_library_visit_v1\n"
        } else {
            "{ global: oxid_library_abi_version; oxid_library_visit_v1; local: *; };\n"
        };
    }
    match (cfg!(target_os = "macos"), result) {
        (true, ScalarResult::I32) => "_oxid_library_abi_version\n_oxid_library_call_v1\n",
        (true, ScalarResult::Bool) => "_oxid_library_abi_version\n_oxid_library_call_bool_v1\n",
        (false, ScalarResult::I32) => {
            "{ global: oxid_library_abi_version; oxid_library_call_v1; local: *; };\n"
        }
        (false, ScalarResult::Bool) => {
            "{ global: oxid_library_abi_version; oxid_library_call_bool_v1; local: *; };\n"
        }
    }
}

const LINK_ARGUMENT_COUNT: usize = if cfg!(any(target_os = "macos", windows)) {
    16
} else {
    14
};
const PUBLICATION_PATHS: usize = 13 + cfg!(windows) as usize;
const FILE_DIGESTS: usize = 6 + cfg!(windows) as usize;

#[cfg(windows)]
type PublicationPath = Vec<u16>;
#[cfg(not(windows))]
type PublicationPath = std::ffi::CString;

#[allow(dead_code)]
struct PublicationBank {
    file_buffer: [u8; 8192],
    hashes: [[u8; 64]; FILE_DIGESTS],
    digests: [[u8; 32]; FILE_DIGESTS],
    hashers: [Sha256; 2],
    files: [File; 3],
    file_metadata: [fs::Metadata; 3],
    paths: [PathBuf; PUBLICATION_PATHS],
    path_returns: [Result<PathBuf, std::io::Error>; 3],
    parameters: [(
        &'static str,
        &'static str,
        &'static ProjectSources,
        Signature,
        &'static Options,
    ); 2],
    package_inputs: [Option<&'static [PackageSpec]>; 2],
    version_arguments: [&'static OsStr; 1],
    verify_arguments: [&'static OsStr; 3],
    compile_arguments: [&'static OsStr; 11],
    link_arguments: [&'static OsStr; LINK_ARGUMENT_COUNT],
    archive_arguments: [&'static OsStr; 4],
    tool_results: [Result<Output, Box<Diagnostic>>; 2],
    workspace: [Workspace; 2],
    target: String,
    linker: OsString,
    publication_paths: [PublicationPath; 2],
    #[cfg(windows)]
    pe_signature: [u8; 26],
    #[cfg(windows)]
    pe_offset: u64,
    serializer: serde_json::Serializer<&'static mut File>,
    rust_binding: rust::WriterBank,
    metadata: Metadata<'static>,
    source_row: SourceRow<'static>,
    source_sequence: Sources<'static>,
    source_files: [&'static crate::frontend::source::SourceFile; 2],
    source_paths: [&'static str; 2],
    package_paths: [&'static Path; 4],
    package: [Option<usize>; 2],
    components: std::str::Split<'static, char>,
    status: Statuses,
    status_values: [i32; 6],
    counts: [usize; 8],
}
pub(super) const CONTROL_BYTES: usize = size_of::<PublicationBank>();

pub(in crate::frontend) fn carrier_bytes() -> usize {
    let path = 2 * crate::frontend::project::ProjectLimits::default().relative_bytes;
    // PathBuf roles, two NUL-terminated publication paths, the linker
    // option and target. All IR/header/source bytes are borrowed or streamed.
    CONTROL_BYTES
        + PUBLICATION_PATHS * path
        + 2 * (path + 1) * if cfg!(windows) { 4 } else { 1 }
        + path
        + "--ld-path=".len()
        + 2 * ("--target=".len() + NativeBuildSettings::new(false).target_triple().len())
}

#[cfg(windows)]
fn publish(source: &Path, output: &Path) -> Result<(), Box<Diagnostic>> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileW(source: *const u16, output: *const u16) -> i32;
    }

    let encode = |path: &Path| {
        let mut wide = Vec::with_capacity(path.as_os_str().len() + 1);
        for unit in path.as_os_str().encode_wide() {
            if unit == 0 {
                return Err(reject("library path contains a NUL byte"));
            }
            wide.push(unit);
        }
        wide.push(0);
        Ok(wide)
    };
    let source = encode(source)?;
    let output = encode(output)?;
    // SAFETY: Both paths are NUL-terminated and remain live for the call.
    // MoveFileW requires a fresh destination and moves directories on one volume.
    if unsafe { MoveFileW(source.as_ptr(), output.as_ptr()) } != 0 {
        Ok(())
    } else {
        Err(io(std::io::Error::last_os_error()))
    }
}

fn path_admitted(path: &PathBuf) -> Result<(), Box<Diagnostic>> {
    let limit = crate::frontend::project::ProjectLimits::default().relative_bytes;
    if path.as_os_str().len() <= limit && path.capacity() <= 2 * limit {
        Ok(())
    } else {
        Err(reject("library path capacity exceeds paid path payload"))
    }
}

fn child(parent: &Path, name: &str) -> Result<PathBuf, Box<Diagnostic>> {
    let path = parent.join(name);
    path_admitted(&path)?;
    Ok(path)
}

fn reject(message: &'static str) -> Box<Diagnostic> {
    failure(message)
}

fn digest_file(path: &Path) -> Result<[u8; 64], Box<Diagnostic>> {
    let mut file = File::open(path).map_err(io)?;
    let before = file.metadata().map_err(io)?;
    if !before.is_file() {
        return Err(reject("library provenance input must be a regular file"));
    }
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 8192];
    let mut bytes = 0u64;
    loop {
        let read = file.read(&mut buffer).map_err(io)?;
        if read == 0 {
            break;
        }
        bytes = bytes
            .checked_add(read as u64)
            .ok_or_else(|| reject("library provenance length overflow"))?;
        digest.update(&buffer[..read]);
    }
    let after = file.metadata().map_err(io)?;
    if bytes != before.len()
        || before.len() != after.len()
        || before.modified().ok() != after.modified().ok()
    {
        return Err(reject("library provenance input changed during hashing"));
    }
    Ok(hex(&digest.finalize().into()))
}

fn hex(bytes: &[u8; 32]) -> [u8; 64] {
    let mut result = [0; 64];
    for (i, &byte) in bytes.iter().enumerate() {
        result[2 * i] = b"0123456789abcdef"[(byte >> 4) as usize];
        result[2 * i + 1] = b"0123456789abcdef"[(byte & 15) as usize];
    }
    result
}
fn ascii(bytes: &[u8; 64]) -> &str {
    std::str::from_utf8(bytes).expect("hexadecimal ASCII")
}

struct Parameters(usize);
impl Serialize for Parameters {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.0))?;
        for _ in 0..self.0 {
            sequence.serialize_element("i32")?;
        }
        sequence.end()
    }
}
struct Statuses(Delivery);
impl Serialize for Statuses {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let owned = self.0 == Delivery::OwnedBatch;
        let mut row = serializer.serialize_struct(
            "Statuses",
            5 + usize::from(owned || self.0 == Delivery::Host),
        )?;
        row.serialize_field("success", &0)?;
        row.serialize_field("overflow", &1)?;
        row.serialize_field("division_by_zero", &2)?;
        row.serialize_field("fuel", &3)?;
        row.serialize_field("invalid_output", &4)?;
        if owned {
            row.serialize_field("allocation_failed", &5)?;
        } else if self.0 == Delivery::Host {
            row.serialize_field("host_failed", &5)?;
        }
        row.end()
    }
}
struct SourceRow<'a> {
    package: Option<usize>,
    path: &'a str,
    sha256: &'a str,
}
impl Serialize for SourceRow<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row =
            serializer.serialize_struct("Source", 2 + usize::from(self.package.is_some()))?;
        if let Some(package) = self.package {
            row.serialize_field("package", &package)?;
            row.serialize_field("path", &PortablePath(self.path))?;
        } else {
            row.serialize_field("path", self.path)?;
        }
        row.serialize_field("sha256", self.sha256)?;
        row.end()
    }
}
struct PortablePath<'a>(&'a str);
impl std::fmt::Display for PortablePath<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, component) in self.0.split(std::path::MAIN_SEPARATOR).enumerate() {
            if i != 0 {
                f.write_str("/")?;
            }
            f.write_str(component)?;
        }
        Ok(())
    }
}
impl Serialize for PortablePath<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

struct Sources<'a>(&'a ProjectSources, Option<&'a [PackageSpec]>);
impl Serialize for Sources<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.0.modules().len()))?;
        // Loaded modules are grouped by package in graph order. Each group
        // starts with a root and keeps paths relative to that package only.
        let mut roots = 0usize;
        for module in self.0.modules() {
            let file = self.0.sources().get(module.file);
            let bytes = file.text().as_bytes();
            let hash = hex(&Sha256::digest(bytes).into());
            let (package, path) = if let Some(specs) = self.1 {
                if module.parent.is_none() {
                    roots += 1;
                }
                let index = roots
                    .checked_sub(1)
                    .ok_or_else(|| serde::ser::Error::custom("missing source package"))?;
                let spec = specs
                    .get(index)
                    .ok_or_else(|| serde::ser::Error::custom("unknown source package"))?;
                let canonical = module
                    .canonical_path
                    .as_deref()
                    .unwrap_or_else(|| Path::new(file.path()));
                let path = canonical
                    .strip_prefix(&spec.root)
                    .ok()
                    .and_then(Path::to_str)
                    .filter(|path| !path.is_empty())
                    .ok_or_else(|| serde::ser::Error::custom("source path outside package"))?;
                (Some(index), path)
            } else if module.relative_path.is_empty() {
                (None, file.path())
            } else {
                (None, module.relative_path.as_str())
            };
            sequence.serialize_element(&SourceRow {
                package,
                path,
                sha256: ascii(&hash),
            })?;
        }
        if self.1.is_some_and(|s| roots != s.len()) {
            return Err(serde::ser::Error::custom(
                "incomplete source package inventory",
            ));
        }
        sequence.end()
    }
}
struct Metadata<'a> {
    options: &'a Options,
    project: &'a ProjectSources,
    packages: Option<&'a [PackageSpec]>,
    signature: Signature,
    target: &'a str,
    library_sha256: &'a str,
    import_library_sha256: Option<&'a str>,
    header_sha256: &'a str,
    rust_sha256: Option<&'a str>,
    compiler_sha256: &'a str,
    ir_sha256: &'a str,
}
impl Serialize for Metadata<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_struct(
            "ScalarLibrary",
            17 + usize::from(self.rust_sha256.is_some())
                + usize::from(self.options.delivery != Delivery::Output)
                + usize::from(self.options.delivery == Delivery::Host)
                + usize::from(self.import_library_sha256.is_some())
                + usize::from(self.options.linkage == Linkage::Static),
        )?;
        row.serialize_field("schema", "oxid-scalar-native-library-v1")?;
        row.serialize_field("abi_version", &1)?;
        if self.options.linkage == Linkage::Static {
            row.serialize_field("linkage", "static")?;
        }
        row.serialize_field("export", &self.options.export)?;
        if self.options.delivery == Delivery::OwnedBatch {
            row.serialize_field("symbol", OWNED_BATCH_SYMBOL)?;
            row.serialize_field("release", RELEASE_SYMBOL)?;
        } else if self.options.delivery == Delivery::Batch {
            row.serialize_field("symbol", BATCH_SYMBOL)?;
            row.serialize_field("finish", "void(void*,int32_t,uint64_t)")?;
        } else if self.options.delivery == Delivery::Host {
            row.serialize_field("symbol", HOST_SYMBOL)?;
            row.serialize_field("host_function", &self.options.host_function)?;
            row.serialize_field("callback", "int32_t(void*,int32_t,int32_t*)")?;
        } else if self.options.delivery == Delivery::Callback {
            row.serialize_field("symbol", CALLBACK_SYMBOL)?;
            row.serialize_field("callback", "void(void*,int32_t)")?;
        } else {
            row.serialize_field("symbol", self.signature.result.symbol())?;
        }
        row.serialize_field("parameters", &Parameters(self.signature.parameters))?;
        row.serialize_field("result", self.signature.result.name())?;
        row.serialize_field("statuses", &Statuses(self.options.delivery))?;
        row.serialize_field("target", self.target)?;
        row.serialize_field(
            "profile",
            if self.options.release {
                "release"
            } else {
                "dev"
            },
        )?;
        row.serialize_field("execution_policy", "bounded")?;
        row.serialize_field("fuel", &self.options.fuel)?;
        row.serialize_field("library_sha256", self.library_sha256)?;
        if let Some(hash) = self.import_library_sha256 {
            row.serialize_field("import_library_sha256", hash)?;
        }
        row.serialize_field("header_sha256", self.header_sha256)?;
        if let Some(hash) = self.rust_sha256 {
            row.serialize_field("rust_sha256", hash)?;
        }
        row.serialize_field("compiler_package_version", env!("CARGO_PKG_VERSION"))?;
        row.serialize_field("compiler_sha256", self.compiler_sha256)?;
        row.serialize_field("ir_sha256", self.ir_sha256)?;
        row.serialize_field("sources", &Sources(self.project, self.packages))?;
        row.end()
    }
}

#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
fn publish(source: &Path, output: &Path) -> Result<(), Box<Diagnostic>> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    let source = CString::new(source.as_os_str().as_bytes())
        .map_err(|_| reject("library path contains a NUL byte"))?;
    let output = CString::new(output.as_os_str().as_bytes())
        .map_err(|_| reject("library path contains a NUL byte"))?;
    // Same-filesystem atomic no-replace publication of the complete directory.
    // An existing file, directory or symlink is preserved even after preflight.
    #[cfg(target_os = "linux")]
    let status = unsafe {
        libc::syscall(
            libc::SYS_renameat2,
            libc::AT_FDCWD,
            source.as_ptr(),
            libc::AT_FDCWD,
            output.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    #[cfg(target_os = "macos")]
    let status = unsafe { libc::renamex_np(source.as_ptr(), output.as_ptr(), libc::RENAME_EXCL) };
    if status == 0 {
        Ok(())
    } else {
        Err(io(std::io::Error::last_os_error()))
    }
}
#[cfg(not(any(
    windows,
    all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )
)))]
fn publish(_: &Path, _: &Path) -> Result<(), Box<Diagnostic>> {
    Err(reject(
        "scalar native libraries require Linux or macOS on x86_64 or ARM64, or Windows MSVC x64",
    ))
}

fn check_pe_dll(file: &mut File, dos: &[u8; 64]) -> Result<(), Box<Diagnostic>> {
    let invalid = || reject("library linker did not produce a Windows x64 PE32+ DLL");
    let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap()) as u64;
    let mut header = [0u8; 26];
    if &dos[..2] != b"MZ" || offset < 64 || file.metadata().map_err(io)?.len() < offset + 26 {
        return Err(invalid());
    }
    file.seek(std::io::SeekFrom::Start(offset)).map_err(io)?;
    file.read_exact(&mut header).map_err(io)?;
    let flags = u16::from_le_bytes([header[22], header[23]]);
    if &header[..6] != b"PE\0\0\x64\x86"
        || &header[24..26] != b"\x0b\x02"
        || flags & 0x2002 != 0x2002
    {
        return Err(invalid());
    }
    Ok(())
}

fn archive_object(archiver: &Path, workspace: &Path) -> Result<(), Box<Diagnostic>> {
    let mut object = [0u8; 64];
    File::open(child(workspace, "program.o")?)
        .and_then(|mut file| file.read_exact(&mut object))
        .map_err(io)?;
    let (dialect, name, valid) = if cfg!(windows) {
        (
            "--format=coff",
            "complete/oxid_library.lib",
            object[..2] == [0x64, 0x86] && object[2..4] != [0, 0] && object[4..8] == [0; 4],
        )
    } else if cfg!(target_os = "macos") {
        let cpu: u32 = if cfg!(target_arch = "aarch64") {
            0x0100_000c
        } else {
            0x0100_0007
        };
        (
            "--format=darwin",
            "complete/liboxid_library.a",
            object[..4] == [0xcf, 0xfa, 0xed, 0xfe]
                && object[4..8] == cpu.to_le_bytes()
                && object[12..16] == 1_u32.to_le_bytes(),
        )
    } else {
        (
            "--format=gnu",
            "complete/liboxid_library.a",
            &object[..7] == b"\x7fELF\x02\x01\x01"
                && object[16..18] == [1, 0]
                && object[18..20] == NativeBuildSettings::elf_machine().to_le_bytes(),
        )
    };
    if !valid {
        return Err(reject(
            "compiler did not produce a native relocatable object",
        ));
    }
    run(
        archiver,
        &[dialect, "rcsD", name, "program.o"].map(OsStr::new),
        workspace,
        None,
    )?;
    let mut magic = [0u8; 8];
    File::open(child(workspace, name)?)
        .and_then(|mut file| file.read_exact(&mut magic))
        .map_err(io)?;
    if &magic != b"!<arch>\n" {
        return Err(reject(
            "archiver did not produce a standalone static library",
        ));
    }
    let members = run(archiver, &["t", name].map(OsStr::new), workspace, None)?;
    if members.stdout.trim_ascii() != b"program.o" {
        return Err(reject("static library has unexpected archive members"));
    }
    Ok(())
}

pub(in crate::frontend) fn compile(
    module: &str,
    header: &str,
    project: &ProjectSources,
    packages: Option<&[PackageSpec]>,
    signature: Signature,
    options: &Options,
) -> Result<(), Box<Diagnostic>> {
    crate::frontend::native_library::require_host()?;
    // Publication/hash/serializer control is a separate real carrier bank.
    // LLVM and tool-process allocations remain at the existing trusted boundary.
    if CONTROL_BYTES as u64 > crate::frontend::declaration_index::IndexLimits::default().scratch {
        return Err(reject("library publication carrier budget exceeded"));
    }
    let requested = Path::new(&options.output);
    let name = requested
        .file_name()
        .filter(|name| {
            !options.output.ends_with('/')
                && !options.output.ends_with("/.")
                && !options.output.ends_with("/..")
                && (!cfg!(windows)
                    || (!options.output.ends_with(['\\', '.', ' '])
                        && name.to_str().is_some_and(|name| {
                            let stem = name.split('.').next().unwrap_or(name).trim_end();
                            !NativeBuildSettings::windows_device_name(stem)
                        })))
        })
        .ok_or_else(|| reject("library output must name a new version directory"))?;
    let parent = requested
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent).map_err(io)?;
    let output = parent.join(name);
    path_admitted(&parent)?;
    path_admitted(&output)?;
    match fs::symlink_metadata(&output) {
        Ok(_) => {
            return Err(reject(
                "native library output already exists; choose a new version directory",
            ))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(io(e)),
    }
    let clang = resolve_tool(tool("clang"))?;
    let opt = resolve_tool(tool("opt"))?;
    let (builder, version_marker) = match options.linkage {
        Linkage::Shared => (NativeBuildSettings::linker(), "LLD"),
        Linkage::Static => ("llvm-ar", "LLVM version"),
    };
    let builder = resolve_tool(tool(builder))?;
    for path in [&clang, &opt, &builder] {
        path_admitted(path)?;
    }
    version(&clang, "clang version", &parent, None)?;
    version(&opt, "LLVM version", &parent, None)?;
    version(&builder, version_marker, &parent, None)?;
    let workspace = Workspace::create(&parent)?;
    let complete = child(&workspace.0, "complete")?;
    path_admitted(&workspace.0)?;
    path_admitted(&complete)?;
    fs::create_dir(&complete).map_err(io)?;
    fs::write(child(&workspace.0, "program.ll")?, module).map_err(io)?;
    if options.linkage == Linkage::Shared && !cfg!(windows) {
        fs::write(
            child(&workspace.0, "exports.map")?,
            exports(signature.result, options.delivery),
        )
        .map_err(io)?;
    }
    let target = format!(
        "--target={}",
        NativeBuildSettings::new(false).target_triple()
    );
    let (object_target, darwin_arch) = if cfg!(target_os = "macos") {
        if cfg!(target_arch = "aarch64") {
            ("--target=arm64-apple-macosx11.0.0", "arm64")
        } else {
            ("--target=x86_64-apple-macosx11.0.0", "x86_64")
        }
    } else {
        (target.as_str(), "")
    };
    let optimization = if options.release { "-O2" } else { "-O0" };
    run(
        &opt,
        &[
            OsStr::new("-passes=verify"),
            OsStr::new("-disable-output"),
            OsStr::new("program.ll"),
        ],
        &workspace.0,
        None,
    )?;
    let compile_arguments = [
        OsStr::new("--no-default-config"),
        OsStr::new(object_target),
        OsStr::new(optimization),
        OsStr::new(if cfg!(windows) {
            "-fms-runtime-lib=static"
        } else {
            "-fPIC"
        }),
        OsStr::new("-c"),
        OsStr::new("-x"),
        OsStr::new("ir"),
        OsStr::new("program.ll"),
        OsStr::new("-o"),
        OsStr::new("program.o"),
        OsStr::new("-mno-incremental-linker-compatible"),
    ];
    // MSVC-compatible objects normally put the current time in the COFF header.
    let count =
        compile_arguments.len() - usize::from(!cfg!(windows) || options.linkage == Linkage::Shared);
    run(&clang, &compile_arguments[..count], &workspace.0, None)?;
    if options.linkage == Linkage::Static {
        archive_object(&builder, &workspace.0)?;
    } else if cfg!(windows) {
        let arguments = [
            "/DLL",
            "/NOENTRY",
            "/IMPLIB:complete/oxid_library.lib",
            "/MACHINE:X64",
            "/Brepro",
            "/OPT:REF",
            "/DYNAMICBASE",
            "/HIGHENTROPYVA",
            "/NXCOMPAT",
            "/DEFAULTLIB:libcmt",
            "/DEFAULTLIB:libvcruntime",
            "/EXPORT:oxid_library_abi_version",
            if options.delivery == Delivery::OwnedBatch {
                "/EXPORT:oxid_library_owned_batch_v1"
            } else if options.delivery == Delivery::Batch {
                "/EXPORT:oxid_library_batch_v1"
            } else if options.delivery == Delivery::Host {
                "/EXPORT:oxid_library_host_v1"
            } else if options.delivery == Delivery::Callback {
                "/EXPORT:oxid_library_visit_v1"
            } else {
                match signature.result {
                    ScalarResult::I32 => "/EXPORT:oxid_library_call_v1",
                    ScalarResult::Bool => "/EXPORT:oxid_library_call_bool_v1",
                }
            },
            "program.o",
            "/OUT:complete/oxid_library.dll",
            "/EXPORT:oxid_library_release_v1",
        ];
        let count = arguments.len() - usize::from(options.delivery != Delivery::OwnedBatch);
        run(
            &builder,
            &arguments.map(OsStr::new)[..count],
            &workspace.0,
            None,
        )?;
    } else if cfg!(target_os = "macos") {
        // The scalar object is self-contained. Pin the Mach-O deployment
        // version without adding a dependency on a local SDK or runtime.
        let arguments = [
            "-arch",
            darwin_arch,
            "-platform_version",
            "macos",
            "11.0",
            "11.0",
            "-dylib",
            "-undefined",
            "error",
            "-exported_symbols_list",
            "exports.map",
            "-install_name",
            "@rpath/liboxid_library.dylib",
            "program.o",
            "-o",
            "complete/liboxid_library.dylib",
        ];
        run(&builder, &arguments.map(OsStr::new), &workspace.0, None)?;
    } else {
        let mut linker = OsString::from("--ld-path=");
        linker.push(builder);
        run(
            &clang,
            &[
                OsStr::new("--no-default-config"),
                OsStr::new(&target),
                OsStr::new("-shared"),
                OsStr::new("-nostdlib"),
                OsStr::new("-Wl,-z,noexecstack"),
                OsStr::new("-Wl,-z,relro"),
                OsStr::new("-Wl,-z,now"),
                OsStr::new("-Wl,-z,defs"),
                OsStr::new("-Wl,--version-script=exports.map"),
                OsStr::new("-Wl,-soname,liboxid_library.so"),
                OsStr::new("program.o"),
                OsStr::new("-o"),
                OsStr::new("complete/liboxid_library.so"),
                &linker,
            ],
            &workspace.0,
            None,
        )?;
    }
    let library = child(
        &complete,
        match options.linkage {
            Linkage::Shared => SHARED_LIBRARY,
            Linkage::Static => STATIC_LIBRARY,
        },
    )?;
    if options.linkage == Linkage::Shared {
        let mut identity = [0u8; 64];
        let mut file = File::open(&library).map_err(io)?;
        file.read_exact(&mut identity).map_err(io)?;
        if cfg!(windows) {
            check_pe_dll(&mut file, &identity)?;
        } else if cfg!(target_os = "macos") {
            let cpu: u32 = if cfg!(target_arch = "aarch64") {
                0x0100_000c
            } else {
                0x0100_0007
            };
            if identity[..4] != [0xcf, 0xfa, 0xed, 0xfe]
                || identity[4..8] != cpu.to_le_bytes()
                || identity[12..16] != 6_u32.to_le_bytes()
            {
                return Err(reject(
                    "library linker did not produce a native Mach-O64 dynamic library",
                ));
            }
        } else if &identity[..7] != b"\x7fELF\x02\x01\x01"
            || identity[16..18] != [3, 0]
            || identity[18..20] != NativeBuildSettings::elf_machine().to_le_bytes()
        {
            return Err(reject(
                "library linker did not produce a native ELF64 shared object",
            ));
        }
        drop(file);
    }
    fs::write(child(&complete, HEADER)?, header).map_err(io)?;
    let rust_hash = if options.rust {
        let path = child(&complete, RUST)?;
        rust::write_module(File::create(&path).map_err(io)?, signature, options).map_err(io)?;
        Some(digest_file(&path)?)
    } else {
        None
    };
    let library_hash = digest_file(&library)?;
    let import_library_hash = if cfg!(windows) && options.linkage == Linkage::Shared {
        Some(digest_file(&child(&complete, IMPORT_LIBRARY)?)?)
    } else {
        None
    };
    let header_hash = digest_file(&child(&complete, HEADER)?)?;
    let compiler = std::env::current_exe().map_err(io)?;
    path_admitted(&compiler)?;
    let compiler_hash = digest_file(&compiler)?;
    let ir_hash = hex(&Sha256::digest(module.as_bytes()).into());
    let metadata = Metadata {
        options,
        project,
        packages,
        signature,
        target: NativeBuildSettings::new(false).target_triple(),
        library_sha256: ascii(&library_hash),
        import_library_sha256: import_library_hash.as_ref().map(ascii),
        header_sha256: ascii(&header_hash),
        rust_sha256: rust_hash.as_ref().map(ascii),
        compiler_sha256: ascii(&compiler_hash),
        ir_sha256: ascii(&ir_hash),
    };
    let mut file = File::create(child(&complete, "metadata.json")?).map_err(io)?;
    serde_json::to_writer_pretty(&mut file, &metadata)
        .map_err(|e| failure(format!("cannot serialize native library metadata: {e}")))?;
    drop(file);
    publish(&complete, &output)
}
