//! Trusted external LLVM tool boundary with optional verified object reuse.
//! All language admission happens before this module is entered.
use super::build_config::NativeBuildSettings;
use super::diagnostic::Diagnostic;
use super::native_cache::{self, Environment, Outcome};
use std::{
    ffi::{OsStr, OsString},
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};

const LLVM_VERSION: &str = "19.1.7";
const TARGET: &str = NativeBuildSettings::new(false).target_triple();
const RUNTIME: &str = include_str!("../../native/typed_preview.c");
const FUNCTION_PROFILE: &str = include_str!("../../native/function_profile.c");
const TERMINATION_RUNTIME: &str = include_str!("../../native/typed_termination.c");
const CHARACTER_RUNTIME: &str = include_str!("../../native/typed_character.c");
const FLOAT_RUNTIME: &str = include_str!("../../native/typed_float.c");
#[cfg(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
const FLOAT_FORMAT: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/float_format.a"));
#[cfg(not(all(
    any(target_os = "linux", target_os = "macos"),
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
const FLOAT_FORMAT: &[u8] = &[];
const INTEGER128_RUNTIME: &str = include_str!("../../native/typed_integer128.c");
const BYTEBUF_RUNTIME: &str = include_str!("../../native/typed_bytebuf.c");
const BYTEBUF_CORE: &str = include_str!("../../native/experimental_bytebuf.c");
const CHILD_CORE: &str = include_str!("../../native/experimental_child.c");
const SQLITE_CORE: &str = include_str!("../../native/experimental_sqlite.c");
const TLS_CORE: &str = include_str!("../../native/experimental_tls.c");
const CONNECT_CORE: &str = include_str!("../../native/experimental_connect.c");
const TCP_CORE: &str = include_str!("../../native/experimental_tcp.c");
const FILE_CORE: &str = include_str!("../../native/experimental_files.c");
const ARGUMENT_CORE: &str = include_str!("../../native/experimental_arguments.c");
const BYTEBUF_HEADER: &str = include_str!("../../native/experimental_bytebuf.h");
const VECTOR_CORE: &str = include_str!("../../native/experimental_vector.c");
const VECTOR_HEADER: &str = include_str!("../../native/experimental_vector.h");
const VECTOR_ADAPTER: &str = include_str!("../../native/typed_vector.c");
const OWNED_RECORD_CORE: &str = include_str!("../../native/experimental_owned_record.c");
const OWNED_RECORD_HEADER: &str = include_str!("../../native/experimental_owned_record.h");
const OWNED_VECTOR_CORE: &str = include_str!("../../native/experimental_owned_vector.c");
const OWNED_VECTOR_HEADER: &str = include_str!("../../native/experimental_owned_vector.h");
static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(0);
pub(crate) mod doctor;
pub(super) mod library;
fn failure(message: impl Into<String>) -> Box<Diagnostic> {
    Diagnostic::new("E0701", "native-toolchain", message, None)
}
fn io(error: std::io::Error) -> Box<Diagnostic> {
    failure(format!("native artifact I/O failed: {error}"))
}
struct Workspace(PathBuf);
impl Workspace {
    fn create(parent: &Path) -> Result<Self, Box<Diagnostic>> {
        for _ in 0..100 {
            let path = parent.join(format!(
                ".oxid-native-{}-{}",
                std::process::id(),
                NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(io(e)),
            }
        }
        Err(failure(
            "cannot reserve a fresh private native build directory",
        ))
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn tool_name(name: &str) -> String {
    if NativeBuildSettings::windows_msvc_host() && !name.ends_with(".exe") {
        format!("{name}.exe")
    } else {
        name.to_owned()
    }
}
fn tool(name: &str) -> PathBuf {
    match std::env::var_os("OXID_LLVM_BIN") {
        Some(dir) => PathBuf::from(dir).join(tool_name(name)),
        None if NativeBuildSettings::windows_msvc_host() => PathBuf::from(tool_name(name)),
        None => PathBuf::from(format!("{name}-19")),
    }
}
fn environment_name(left: &OsStr, right: &str) -> bool {
    if cfg!(windows) {
        left.to_string_lossy().eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}
// Preserve argv[0] symlink names: ld.lld is a multi-call driver. Relative
// selections are resolved before any child changes its working directory.
fn resolve_tool(path: PathBuf) -> Result<PathBuf, Box<Diagnostic>> {
    let cwd = std::env::current_dir().map_err(io)?;
    if path.components().count() > 1 || path.is_absolute() {
        return Ok(cwd.join(path));
    }
    let search = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&search)
        .map(|dir| cwd.join(dir).join(&path))
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| {
            failure(format!(
                "cannot find {}; install LLVM {LLVM_VERSION} or set OXID_LLVM_BIN",
                path.display()
            ))
        })
}

fn run(
    tool: &Path,
    args: &[&OsStr],
    cwd: &Path,
    environment: Option<&Environment>,
) -> Result<Output, Box<Diagnostic>> {
    let mut command = Command::new(tool);
    command.args(args).current_dir(cwd);
    if let Some(environment) = environment {
        command.env_clear().envs(environment.iter().cloned());
    }
    let result = command.env_remove("CCC_OVERRIDE_OPTIONS")
        .output().map_err(|e| failure(format!("cannot launch {}: {e}; install LLVM {LLVM_VERSION} and set OXID_LLVM_BIN to its bin directory", tool.display())))?;
    if !result.status.success() {
        // Keep external diagnostics bounded. The renderer escapes control bytes.
        let bytes = &result.stderr[..result.stderr.len().min(8192)];
        return Err(failure(format!(
            "{} failed ({}): {}",
            tool.display(),
            result.status,
            String::from_utf8_lossy(bytes)
        )));
    }
    Ok(result)
}
fn version(
    tool: &Path,
    marker: &str,
    cwd: &Path,
    environment: Option<&Environment>,
) -> Result<(), Box<Diagnostic>> {
    let output = run(tool, &[OsStr::new("--version")], cwd, environment)?;
    validate_version_output(tool, marker, &output.stdout)
}
fn validate_version_output(
    tool: &Path,
    marker: &str,
    stdout: &[u8],
) -> Result<(), Box<Diagnostic>> {
    let text = String::from_utf8_lossy(stdout);
    let expected = format!("{marker} {LLVM_VERSION}");
    if !text.lines().any(|line| {
        line.trim()
            .split_once(&expected)
            .is_some_and(|(_, after)| after.is_empty() || after.starts_with([' ', '(']))
    }) {
        return Err(failure(format!(
            "{} must report {expected}",
            tool.display()
        )));
    }
    Ok(())
}

/// Runtime catalog linkage follows an emitted global definition. Printable
/// source names in debug metadata cannot select a different runtime ABI.
fn owned_enum_vector_schemas_declared(module: &str) -> bool {
    module
        .lines()
        .any(|line| line == "@__oxid_owned_enum_vectors = constant i1 true")
}

fn record_vector_schemas_declared(module: &str) -> bool {
    module
        .lines()
        .any(|line| line.starts_with("@__oxid_record_vector_schema_count = constant i32 "))
}

fn windows_link_args(program: &OsStr, runtime: &OsStr, output: &OsStr) -> Vec<OsString> {
    let mut arguments: Vec<OsString> = [
        "/Brepro",
        "/DYNAMICBASE",
        "/HIGHENTROPYVA",
        "/NXCOMPAT",
        "/SUBSYSTEM:CONSOLE",
        "/STACK:8388608",
        "/OPT:REF",
        "/MACHINE:X64",
        "/DEFAULTLIB:libcmt",
        "/DEFAULTLIB:oldnames",
        "/DEFAULTLIB:kernel32",
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    arguments.push(program.to_owned());
    arguments.push(runtime.to_owned());
    let mut destination = OsString::from("/OUT:");
    destination.push(output);
    arguments.push(destination);
    arguments
}

fn link_tool_and_args<'a>(
    clang: &'a Path,
    lld: &'a Path,
    windows_msvc: bool,
    mut arguments: Vec<OsString>,
) -> (&'a Path, Vec<OsString>) {
    if windows_msvc {
        // MSVC's Clang driver ignores --ld-path and searches tool names for
        // -fuse-ld. Invoke the already resolved, version-checked file directly.
        (lld, arguments)
    } else {
        let mut linker = OsString::from("--ld-path=");
        linker.push(lld);
        arguments.push(linker);
        (clang, arguments)
    }
}

fn runtime_compile_args(settings: &NativeBuildSettings) -> Vec<OsString> {
    let target = format!("--target={}", settings.target_triple());
    let mut arguments: Vec<OsString> = [
        "--no-default-config",
        &target,
        settings.optimization_flag(),
        if NativeBuildSettings::windows_msvc_host() {
            "-fms-runtime-lib=static"
        } else {
            "-fPIE"
        },
        "-std=c11",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-c",
        "runtime.c",
        "-o",
        NativeBuildSettings::runtime_object(),
    ]
    .into_iter()
    .map(OsString::from)
    .collect();
    if cfg!(target_os = "macos") {
        arguments.push(OsString::from("-mmacosx-version-min=11.0"));
        arguments.push(OsString::from("-D_DARWIN_C_SOURCE"));
    }
    if settings.execution().heap_limit() != super::build_config::ExecutionPolicy::DEFAULT_HEAP_LIMIT
    {
        arguments.push(OsString::from(format!(
            "-DOXID_BYTEBUF_LIMIT={}ULL",
            settings.execution().heap_limit()
        )));
    }
    arguments
}
/// Publish a project-owned native output without destroying the previous build
/// on a compile/link failure. Rename replaces a regular file atomically on
/// the supported host filesystems.
pub(super) fn compile_managed(module: &str, output: &str) -> Result<(), Box<Diagnostic>> {
    managed(module, output, false, None).map(|_| ())
}

pub(super) fn compile_managed_incremental(
    module: &str,
    output: &str,
) -> Result<Outcome, Box<Diagnostic>> {
    managed(module, output, true, None)
}

pub(super) fn compile_managed_with_settings(
    module: &str,
    output: &str,
    settings: &NativeBuildSettings,
) -> Result<(), Box<Diagnostic>> {
    managed(module, output, false, Some(settings)).map(|_| ())
}

pub(super) fn compile_managed_incremental_with_settings(
    module: &str,
    output: &str,
    settings: &NativeBuildSettings,
) -> Result<Outcome, Box<Diagnostic>> {
    managed(module, output, true, Some(settings))
}

fn managed(
    module: &str,
    output: &str,
    incremental: bool,
    settings: Option<&NativeBuildSettings>,
) -> Result<Outcome, Box<Diagnostic>> {
    admit_settings(settings)?;
    let output = Path::new(output);
    let parent = output
        .parent()
        .filter(|path| path.file_name() == Some(OsStr::new("bin")))
        .ok_or_else(|| failure("managed native output must be under .oxid/bin"))?;
    let build_root = parent
        .parent()
        .filter(|path| path.file_name() == Some(OsStr::new(".oxid")))
        .ok_or_else(|| failure("managed native output must be under .oxid/bin"))?;
    let name = output
        .file_name()
        .and_then(OsStr::to_str)
        .filter(|name| NativeBuildSettings::executable_stem(name).is_some())
        .ok_or_else(|| {
            failure(if NativeBuildSettings::windows_msvc_host() {
                "managed executable name must contain only letters, digits, _ or -, with .exe on Windows"
            } else {
                "managed executable name must contain only letters, digits, _ or -"
            })
        })?;
    // Do not follow symlinks in the two directories owned by the build tool.
    // The project filesystem is trusted and stable, as for source loading; this
    // is not a sandbox against concurrent hostile directory replacement.
    for path in [build_root, parent] {
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => {}
            Ok(_) => {
                return Err(failure(
                    "managed build directories must be real directories",
                ))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match fs::create_dir(path) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                        let meta = fs::symlink_metadata(path).map_err(io)?;
                        if !meta.is_dir() || meta.file_type().is_symlink() {
                            return Err(failure(
                                "managed build directories must be real directories",
                            ));
                        }
                    }
                    Err(error) => return Err(io(error)),
                }
            }
            Err(error) => return Err(io(error)),
        }
    }
    let output = parent.join(name);
    match fs::symlink_metadata(&output) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {}
        Ok(_) => return Err(failure("managed native output must be a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(io(error)),
    }
    let stage = Workspace::create(parent)?;
    let staged_output = stage
        .0
        .join(NativeBuildSettings::executable_name("program"));
    let outcome = compile_inner(
        module,
        staged_output
            .to_str()
            .ok_or_else(|| failure("managed output path must be UTF-8"))?,
        incremental.then_some(build_root),
        settings,
    )?;
    fs::rename(staged_output, output).map_err(io)?;
    Ok(outcome)
}

pub(super) fn compile(module: &str, output: &str) -> Result<(), Box<Diagnostic>> {
    compile_inner(module, output, None, None).map(|_| ())
}

pub(super) fn compile_with_settings(
    module: &str,
    output: &str,
    settings: &NativeBuildSettings,
) -> Result<(), Box<Diagnostic>> {
    compile_inner(module, output, None, Some(settings)).map(|_| ())
}

fn admit_settings(settings: Option<&NativeBuildSettings>) -> Result<(), Box<Diagnostic>> {
    if !NativeBuildSettings::host_supported() {
        return Err(failure(
            "native builds require Linux or macOS on x86_64 or ARM64, or Windows MSVC x86_64",
        ));
    }
    if settings.is_some_and(|settings| settings.debug_info())
        && !NativeBuildSettings::debug_info_supported()
    {
        return Err(failure("native debug information currently requires Linux"));
    }
    Ok(())
}

fn compile_inner(
    module: &str,
    output: &str,
    cache_root: Option<&Path>,
    settings: Option<&NativeBuildSettings>,
) -> Result<Outcome, Box<Diagnostic>> {
    admit_settings(settings)?;
    // Path::file_name normalizes trailing separators and `.` components.
    // Preserve the caller's file-vs-directory intent before that normalization.
    let tail = if cfg!(windows) {
        output.rsplit(['/', '\\']).next()
    } else {
        output.rsplit('/').next()
    };
    if matches!(tail, Some("" | "." | "..")) {
        return Err(failure(
            "native output must name a new file, not a directory path",
        ));
    }
    let requested = Path::new(output);
    let name = requested
        .file_name()
        .ok_or_else(|| failure("native output must name a new file"))?;
    if NativeBuildSettings::windows_msvc_host()
        && (requested
            .extension()
            .is_none_or(|extension| !extension.eq_ignore_ascii_case("exe"))
            || requested
                .file_stem()
                .and_then(OsStr::to_str)
                .is_none_or(NativeBuildSettings::windows_device_name))
    {
        return Err(failure(
            "Windows native output must name a new .exe file with an ordinary filename",
        ));
    }
    let parent = requested
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let parent = fs::canonicalize(parent).map_err(io)?;
    let output = parent.join(name);
    match fs::symlink_metadata(&output) {
        Ok(_) => return Err(failure("native output already exists; choose a new path (existing files and symlinks are never overwritten)")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {},
        Err(e) => return Err(io(e)),
    }
    // A typed project build uses one captured environment whether or not object
    // reuse is requested. Historical file entrypoints keep their original path.
    let environment = (cache_root.is_some() || settings.is_some()).then(native_cache::environment);
    let settings = settings
        .copied()
        .unwrap_or_else(|| NativeBuildSettings::new(false));
    let env_value = |name: &str| {
        environment.as_ref().map_or_else(
            || std::env::var_os(name),
            |values| {
                values
                    .iter()
                    .find(|(key, _)| environment_name(key, name))
                    .map(|(_, value)| value.clone())
            },
        )
    };
    // Resolve PATH before changing child cwd; preserve argv[0] symlink names
    // (ld.lld is a multi-call driver). Tool installations are trusted inputs.
    let resolve = |path: PathBuf| -> Result<PathBuf, Box<Diagnostic>> {
        if environment.is_none() {
            return resolve_tool(path);
        }
        let cwd = std::env::current_dir().map_err(io)?;
        if path.components().count() > 1 || path.is_absolute() {
            return Ok(cwd.join(path));
        }
        let search = env_value("PATH").unwrap_or_default();
        std::env::split_paths(&search)
            .map(|dir| cwd.join(dir).join(&path))
            .find(|candidate| candidate.is_file())
            .ok_or_else(|| {
                failure(format!(
                    "cannot find {}; install LLVM {LLVM_VERSION} or set OXID_LLVM_BIN",
                    path.display()
                ))
            })
    };
    let selected = |name| {
        if environment.is_none() {
            return tool(name);
        }
        env_value("OXID_LLVM_BIN").map_or_else(
            || {
                if NativeBuildSettings::windows_msvc_host() {
                    PathBuf::from(tool_name(name))
                } else {
                    PathBuf::from(format!("{name}-19"))
                }
            },
            |dir| PathBuf::from(dir).join(tool_name(name)),
        )
    };
    let clang = resolve(selected("clang"))?;
    let opt = resolve(selected("opt"))?;
    let lld = resolve(selected(NativeBuildSettings::linker()))?;
    version(&clang, "clang version", &parent, environment.as_ref())?;
    version(&opt, "LLVM version", &parent, environment.as_ref())?;
    version(&lld, "LLD", &parent, environment.as_ref())?;
    let workspace = Workspace::create(&parent)?;
    fs::write(workspace.0.join("program.ll"), module).map_err(io)?;
    fs::write(workspace.0.join("runtime.c"), RUNTIME).map_err(io)?;
    if module.contains("declare void @__oxid_bytebuf_start()") {
        // The sealed emitter selects the runtime. The complete source is
        // embedded in the compiler; the linked program needs no checkout.
        fs::write(workspace.0.join("experimental_bytebuf.h"), BYTEBUF_HEADER).map_err(io)?;
        fs::write(workspace.0.join("experimental_bytebuf.c"), BYTEBUF_CORE).map_err(io)?;
        fs::write(workspace.0.join("experimental_vector.c"), VECTOR_CORE).map_err(io)?;
        fs::write(workspace.0.join("experimental_vector.h"), VECTOR_HEADER).map_err(io)?;
        fs::write(workspace.0.join("typed_vector.c"), VECTOR_ADAPTER).map_err(io)?;
        fs::write(workspace.0.join("experimental_files.c"), FILE_CORE).map_err(io)?;
        fs::write(workspace.0.join("experimental_arguments.c"), ARGUMENT_CORE).map_err(io)?;
        fs::write(workspace.0.join("typed_bytebuf.c"), BYTEBUF_RUNTIME).map_err(io)?;
        let uses_file_op = |codes: &[i32]| {
            ["__oxid_file_delivery", "__oxid_file_delivery_hosted"]
                .iter()
                .any(|helper| {
                    codes
                        .iter()
                        .any(|code| module.contains(&format!("call i32 @{helper}(i32 {code},")))
                })
        };
        let child = if uses_file_op(&[23, 24, 25]) {
            fs::write(workspace.0.join("experimental_child.c"), CHILD_CORE).map_err(io)?;
            "#ifndef _GNU_SOURCE\n#define _GNU_SOURCE\n#endif\n#define OXID_CHILD_RUNTIME 1\n"
        } else {
            ""
        };
        let sqlite = if uses_file_op(&[16, 17, 18, 19, 20, 21, 22]) {
            fs::write(workspace.0.join("experimental_sqlite.c"), SQLITE_CORE).map_err(io)?;
            "#define OXID_SQLITE_RUNTIME 1\n"
        } else {
            ""
        };
        let tcp = if uses_file_op(&[13, 14, 15, 26, 27, 28, 29, 30]) {
            fs::write(workspace.0.join("experimental_connect.c"), CONNECT_CORE).map_err(io)?;
            fs::write(workspace.0.join("experimental_tcp.c"), TCP_CORE).map_err(io)?;
            if uses_file_op(&[15, 28, 29, 30]) {
                fs::write(workspace.0.join("experimental_tls.c"), TLS_CORE).map_err(io)?;
                "#define OXID_TCP_RUNTIME 1\n#define OXID_TLS_RUNTIME 1\n"
            } else {
                "#define OXID_TCP_RUNTIME 1\n"
            }
        } else {
            ""
        };
        let arguments = if module.contains("declare i32 @__oxid_environment_bytes(") {
            "#define OXID_READ_ENVIRONMENT 1\n#include \"experimental_arguments.c\"\n"
        } else if module.contains("declare void @__oxid_arguments_start(i32, ptr)") {
            "#include \"experimental_arguments.c\"\n"
        } else {
            ""
        };
        let record_schemas = if record_vector_schemas_declared(module) {
            "#define OXID_RECORD_VECTOR_SCHEMAS 1\n"
        } else {
            ""
        };
        let owned_vectors = if module
            .lines()
            .any(|line| line == "declare ptr @__oxid_owned_vector_heap()")
        {
            fs::write(
                workspace.0.join("experimental_owned_record.c"),
                OWNED_RECORD_CORE,
            )
            .map_err(io)?;
            fs::write(
                workspace.0.join("experimental_owned_record.h"),
                OWNED_RECORD_HEADER,
            )
            .map_err(io)?;
            fs::write(
                workspace.0.join("experimental_owned_vector.c"),
                OWNED_VECTOR_CORE,
            )
            .map_err(io)?;
            fs::write(
                workspace.0.join("experimental_owned_vector.h"),
                OWNED_VECTOR_HEADER,
            )
            .map_err(io)?;
            if owned_enum_vector_schemas_declared(module) {
                "#define OXID_OWNED_VECTOR_RUNTIME 1\n#define OXID_OWNED_VECTOR_SCHEMAS 1\n#define OXID_OWNED_ENUM_VECTOR_SCHEMAS 1\n"
            } else {
                "#define OXID_OWNED_VECTOR_RUNTIME 1\n#define OXID_OWNED_VECTOR_SCHEMAS 1\n"
            }
        } else {
            ""
        };
        fs::write(
            workspace.0.join("runtime.c"),
            format!("#ifndef _POSIX_C_SOURCE\n#define _POSIX_C_SOURCE 200809L\n#endif\n{child}{record_schemas}{owned_vectors}{sqlite}{tcp}{RUNTIME}\n#include \"typed_bytebuf.c\"\n{arguments}"),
        )
        .map_err(io)?;
    }
    if module.contains("declare i32 @__oxid_print_i128_parts(i64, i64)") {
        let runtime_path = workspace.0.join("runtime.c");
        let mut runtime = fs::read_to_string(&runtime_path).map_err(io)?;
        runtime.push('\n');
        runtime.push_str(INTEGER128_RUNTIME);
        fs::write(runtime_path, runtime).map_err(io)?;
    }
    let termination = termination_runtime_declared(module);
    let clock = module
        .lines()
        .any(|line| line == "declare i64 @__oxid_monotonic_millis()");
    let unix_clock = module
        .lines()
        .any(|line| line == "declare i64 @__oxid_unix_millis()");
    let sleep = module
        .lines()
        .any(|line| line == "declare i32 @__oxid_sleep_millis(i32)");
    let random_u32 = module
        .lines()
        .any(|line| line == "declare i64 @__oxid_random_u32()");
    if termination || clock || unix_clock || sleep || random_u32 {
        let runtime_path = workspace.0.join("runtime.c");
        let runtime = fs::read_to_string(&runtime_path).map_err(io)?;
        let clock_define = if clock {
            "#define OXID_MONOTONIC_MILLIS 1\n"
        } else {
            ""
        };
        let unix_define = if unix_clock {
            "#define OXID_UNIX_MILLIS 1\n"
        } else {
            ""
        };
        let sleep_define = if sleep {
            "#define OXID_SLEEP_MILLIS 1\n"
        } else {
            ""
        };
        let random_define = if random_u32 {
            "#define OXID_RANDOM_U32 1\n#define _DARWIN_C_SOURCE 1\n"
        } else {
            ""
        };
        let time_only = if termination {
            ""
        } else {
            "#define OXID_TIME_ONLY 1\n"
        };
        fs::write(
            runtime_path,
            format!("#define _POSIX_C_SOURCE 200809L\n{clock_define}{unix_define}{sleep_define}{random_define}{time_only}{runtime}\n{TERMINATION_RUNTIME}"),
        )
        .map_err(io)?;
    }
    if module
        .lines()
        .any(|line| line == "declare i32 @__oxid_print_char(i32)")
    {
        let path = workspace.0.join("runtime.c");
        let mut runtime = fs::read_to_string(&path).map_err(io)?;
        runtime.push('\n');
        runtime.push_str(CHARACTER_RUNTIME);
        fs::write(path, runtime).map_err(io)?;
    }
    let float_output = module.contains("declare i32 @__oxid_print_float_bits(i64, i32)");
    let float_operations = module
        .lines()
        .any(|line| line == "declare void @__oxid_float_runtime()");
    if float_operations {
        fs::write(workspace.0.join("float_format.a"), FLOAT_FORMAT).map_err(io)?;
    }
    if float_output {
        let path = workspace.0.join("runtime.c");
        let mut runtime = fs::read_to_string(&path).map_err(io)?;
        runtime.push('\n');
        runtime.push_str(FLOAT_RUNTIME);
        fs::write(path, runtime).map_err(io)?;
    }
    if settings.instrument_functions() {
        if !cfg!(target_os = "linux") {
            return Err(failure("function profiling currently requires Linux"));
        }
        let path = workspace.0.join("runtime.c");
        let mut runtime = fs::read_to_string(&path).map_err(io)?;
        runtime.push('\n');
        runtime.push_str(FUNCTION_PROFILE);
        fs::write(
            path,
            format!("#ifndef _POSIX_C_SOURCE\n#define _POSIX_C_SOURCE 200809L\n#endif\n{runtime}"),
        )
        .map_err(io)?;
    }
    let args = |values: &[&str]| values.iter().map(OsString::from).collect::<Vec<_>>();
    let invoke = |path: &Path, values: Vec<OsString>| {
        run(
            path,
            &values.iter().map(OsString::as_os_str).collect::<Vec<_>>(),
            &workspace.0,
            environment.as_ref(),
        )
        .map(|_| ())
    };
    invoke(
        &opt,
        args(&["-passes=verify", "-disable-output", "program.ll"]),
    )?;
    let target = format!("--target={}", settings.target_triple());
    let mut program_args = args(&[
        "--no-default-config",
        &target,
        settings.optimization_flag(),
        if NativeBuildSettings::windows_msvc_host() {
            "-fms-runtime-lib=static"
        } else {
            "-fPIE"
        },
        "-c",
        "-x",
        "ir",
        "program.ll",
        "-o",
        NativeBuildSettings::program_object(),
    ]);
    if cfg!(target_os = "macos") {
        program_args.push(OsString::from("-mmacosx-version-min=11.0"));
    }
    let key = || {
        cache_root
            .and(environment.as_ref())
            .and_then(|environment| {
                native_cache::fingerprint(
                    module,
                    &[&clang, &opt],
                    &program_args,
                    environment,
                    &workspace.0,
                )
            })
    };
    let initial_key = key();
    let mut cache = match (cache_root, initial_key) {
        (Some(root), Some(key)) => Some(native_cache::Cache::new(root, key).map_err(io)?),
        _ => None,
    };
    let object = workspace.0.join(NativeBuildSettings::program_object());
    let mut hit = cache.as_ref().is_some_and(|cache| cache.restore(&object));
    if hit && key() != initial_key {
        fs::remove_file(&object).map_err(io)?;
        hit = false;
        cache = None;
    }
    let mut outcome = if hit {
        Outcome::Hit
    } else if cache.is_some() {
        Outcome::Miss
    } else {
        Outcome::Unavailable
    };
    if !hit {
        invoke(&clang, program_args.clone())?;
        if let Some(cache) = cache {
            if key() == initial_key {
                // Cache storage failure cannot turn a valid build into a failure.
                if cache
                    .save(&object, &workspace.0.join("object-cache-stage"))
                    .is_err()
                {
                    outcome = Outcome::Unavailable;
                }
            } else {
                outcome = Outcome::Unavailable;
            }
        }
    }
    invoke(&clang, runtime_compile_args(&settings))?;
    let mut link = if NativeBuildSettings::windows_msvc_host() {
        windows_link_args(
            OsStr::new(NativeBuildSettings::program_object()),
            OsStr::new(NativeBuildSettings::runtime_object()),
            OsStr::new(NativeBuildSettings::staged_executable()),
        )
    } else if cfg!(target_os = "macos") {
        args(&[
            "--no-default-config",
            &target,
            "-mmacosx-version-min=11.0",
            "-Wl,-pie",
            "program.o",
            "runtime.o",
            "-o",
            "executable",
        ])
    } else {
        args(&[
            "--no-default-config",
            &target,
            "-pie",
            "-Wl,-z,noexecstack",
            "-Wl,-z,relro",
            "-Wl,-z,now",
            "program.o",
            "runtime.o",
            "-o",
            "executable",
        ])
    };
    if cfg!(target_os = "linux")
        && (termination || module.contains("declare void @__oxid_bytebuf_start()"))
    {
        link.push(OsString::from("-pthread"));
    }
    if cfg!(target_os = "macos") && settings.reproducible() {
        // Keep archive-member debug maps independent of the private workspace.
        link.push(OsString::from("-Wl,-oso_prefix,."));
    }
    if float_operations {
        link.push(OsString::from("float_format.a"));
        link.push(OsString::from(if cfg!(target_os = "macos") {
            "-Wl,-dead_strip"
        } else {
            "-Wl,--gc-sections"
        }));
        // Hardware floating-point arithmetic often needs no math library.
        // Keep libm for unresolved calls such as fmod, and restore the
        // linker's original policy before Clang adds its system libraries.
        if cfg!(target_os = "linux") {
            link.extend(args(&[
                "-Wl,--push-state,--as-needed",
                "-lm",
                "-Wl,--pop-state",
            ]));
        } else {
            link.push(OsString::from("-lm"));
        }
    }
    let (link_tool, link) =
        link_tool_and_args(&clang, &lld, NativeBuildSettings::windows_msvc_host(), link);
    invoke(link_tool, link)?;
    // Atomic no-replace publication on the same filesystem. Unlike rename,
    // hard_link cannot clobber an output created concurrently after preflight.
    fs::hard_link(
        workspace.0.join(NativeBuildSettings::staged_executable()),
        output,
    )
    .map_err(io)?;
    Ok(outcome)
}

fn termination_runtime_declared(module: &str) -> bool {
    module
        .lines()
        .any(|line| line == "@__oxid_process_termination = constant i1 true")
}

#[cfg(test)]
mod termination_runtime_selection_tests {
    use super::termination_runtime_declared;
    #[test]
    fn only_the_exact_generated_marker_selects_the_process_runtime() {
        assert!(termination_runtime_declared(
            "@__oxid_process_termination = constant i1 true\n"
        ));
        for text in [
            "; @__oxid_process_termination = constant i1 true",
            " @__oxid_process_termination = constant i1 true",
            "@__oxid_process_termination = constant i1 true, align 1",
            "@__oxid_process_termination = constant i1 false",
            "!0 = !DIFile(filename: \"@__oxid_process_termination = constant i1 true\", directory: \"\")",
            "@s = private constant [64 x i8] c\"\\0A@__oxid_process_termination = constant i1 true\\0A\"",
        ] {
            assert!(!termination_runtime_declared(text), "{text}");
        }
    }
}

#[cfg(test)]
mod owned_enum_schema_selection_tests {
    use super::owned_enum_vector_schemas_declared;
    #[test]
    fn enum_schema_selection_requires_the_exact_generated_full_line() {
        assert!(owned_enum_vector_schemas_declared(
            "@__oxid_owned_enum_vectors = constant i1 true\n"
        ));
        for text in [
            "; @__oxid_owned_enum_vectors = constant i1 true",
            " @__oxid_owned_enum_vectors = constant i1 true",
            "@__oxid_owned_enum_vectors = constant i1 true, align 1",
            "@__oxid_owned_enum_vectors = constant i1 false",
            "!0 = !DIFile(filename: \"@__oxid_owned_enum_vectors = constant i1 true\", directory: \"\")",
            "@s = private constant [64 x i8] c\"\\0A@__oxid_owned_enum_vectors = constant i1 true\\0A\"",
        ] { assert!(!owned_enum_vector_schemas_declared(text), "{text}"); }
    }
}

#[cfg(test)]
mod windows_linker_argument_tests {
    use super::*;

    #[test]
    fn windows_invokes_the_exact_absolute_unicode_linker_without_a_driver_search_flag() {
        let root = std::env::temp_dir().join("Oxid linker 工具 with spaces");
        let clang = root.join("clang.exe");
        let linker = root.join("lld-link.exe");
        let program = root.join("program.obj");
        let runtime = root.join("runtime.obj");
        let output = root.join("output 遷移.exe");
        assert!(linker.is_absolute());
        let arguments =
            windows_link_args(program.as_os_str(), runtime.as_os_str(), output.as_os_str());
        let (selected, arguments) = link_tool_and_args(&clang, &linker, true, arguments);
        assert_eq!(selected, linker);
        let mut expected: Vec<OsString> = [
            "/Brepro",
            "/DYNAMICBASE",
            "/HIGHENTROPYVA",
            "/NXCOMPAT",
            "/SUBSYSTEM:CONSOLE",
            "/STACK:8388608",
            "/OPT:REF",
            "/MACHINE:X64",
            "/DEFAULTLIB:libcmt",
            "/DEFAULTLIB:oldnames",
            "/DEFAULTLIB:kernel32",
        ]
        .into_iter()
        .map(OsString::from)
        .collect();
        expected.push(program.into_os_string());
        expected.push(runtime.into_os_string());
        let mut destination = OsString::from("/OUT:");
        destination.push(output);
        expected.push(destination);
        assert_eq!(arguments, expected);
        let absent = root.join("absent installation").join("lld-link.exe");
        assert_eq!(
            link_tool_and_args(&clang, &absent, true, Vec::new()).0,
            absent
        );
    }

    #[test]
    fn unix_keeps_the_clang_driver_and_unchanged_ld_path_argument() {
        let root = std::env::temp_dir().join("LLVM 工具 with spaces");
        let clang = root.join("clang-19");
        let linker = root.join("ld.lld");
        let original = vec![OsString::from("-pie"), OsString::from("program.o")];
        let (selected, arguments) = link_tool_and_args(&clang, &linker, false, original.clone());
        assert_eq!(selected, clang);
        assert_eq!(&arguments[..original.len()], original.as_slice());
        let mut expected = OsString::from("--ld-path=");
        expected.push(linker);
        assert_eq!(arguments.last(), Some(&expected));
        assert_eq!(arguments.len(), original.len() + 1);
    }
}

#[cfg(test)]
mod record_vector_selector_tests {
    use super::record_vector_schemas_declared;

    #[test]
    fn record_vector_selector_requires_a_real_global_definition_line() {
        for module in [
            "@__oxid_record_vector_schema_count = constant i32 1, align 4\n",
            "; module\n@__oxid_record_vector_schema_count = constant i32 4096, align 4\n!0 = !{}\n",
        ] {
            assert!(record_vector_schemas_declared(module), "{module}");
        }
    }
    #[test]
    fn record_vector_selector_rejects_debug_filenames_comments_and_declarations() {
        for module in [
            "!5 = !DIFile(filename: \"@__oxid_record_vector_schema_count = constant.ox\", directory: \".\")\n",
            "!5 = !DIFile(filename: \"@__oxid_record_vector_schema_count = constant i32 1.ox\", directory: \".\")\n",
            "; @__oxid_record_vector_schema_count = constant i32 1\n",
            "@__oxid_record_vector_schema_count = external constant i32\n",
            "@__oxid_record_vector_schema_count = global i32 1\n",
        ] { assert!(!record_vector_schemas_declared(module),"{module}"); }
    }
}
