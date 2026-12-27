//! Explicit scalar library build options. No ordinary native setting or source owner grows.
use super::{
    diagnostic::Diagnostic,
    options::{Operation, Route},
    project::budget::Allocator,
};
use std::fmt::Write;
use std::mem::size_of;

pub(super) const MAX_FUEL: usize = super::oir::native_library_max_fuel();

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub path: String,
    pub output: String,
    pub export: String,
    pub host_function: Option<String>,
    pub release: bool,
    pub linkage: Linkage,
    pub rust: bool,
    pub fuel: usize,
    pub(super) delivery: Delivery,
    pub json: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Linkage {
    Shared,
    Static,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Signature {
    pub(super) parameters: usize,
    pub(super) result: ScalarResult,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum ScalarResult {
    I32,
    Bool,
}

#[derive(Clone, Copy)]
pub(super) struct Invocation {
    pub(super) fuel: usize,
    pub(super) delivery: Delivery,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Delivery {
    Output,
    Host,
    Callback,
    Batch,
    OwnedBatch,
}

pub(super) const OWNED_BATCH_SYMBOL: &str = "oxid_library_owned_batch_v1";
pub(super) const RELEASE_SYMBOL: &str = "oxid_library_release_v1";
pub(super) const BATCH_SYMBOL: &str = "oxid_library_batch_v1";
pub(super) const HOST_SYMBOL: &str = "oxid_library_host_v1";
pub(super) const CALLBACK_SYMBOL: &str = "oxid_library_visit_v1";

impl ScalarResult {
    pub(super) fn from_type(ty: super::hir::Ty) -> Option<Self> {
        match ty {
            super::hir::Ty::I32 => Some(Self::I32),
            super::hir::Ty::Bool => Some(Self::Bool),
            _ => None,
        }
    }

    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::I32 => "i32",
            Self::Bool => "bool",
        }
    }

    pub(super) const fn symbol(self) -> &'static str {
        match self {
            Self::I32 => "oxid_library_call_v1",
            Self::Bool => "oxid_library_call_bool_v1",
        }
    }

    const fn c_type(self) -> &'static str {
        match self {
            Self::I32 => "int32_t",
            Self::Bool => "uint8_t",
        }
    }

    const fn header_contract(self) -> &'static str {
        match self {
            Self::I32 => " storage.",
            Self::Bool => " storage. Success writes 0 (false) or 1 (true).",
        }
    }
}

#[allow(dead_code)]
struct DriverBank {
    options_owner: Box<[Options; 1]>,
    options_transports: [&'static Options; 3],
    source_inputs: [super::declaration_index::SourceOwner<'static>; 3],
    checked_owners: [super::oir::CheckedScalarLibrary<'static>; 3],
    meter: super::declaration_index::WorkMeter,
    allocator: Allocator,
    outputs: [String; 3],
    results: [Result<String, Box<Diagnostic>>; 3],
    inputs: [(&'static Options, &'static super::project::ProjectSources); 2],
    limits: [super::declaration_index::IndexLimits; 3],
    raw_option_inputs: [&'static [String]; 2],
    raw_option_iterators: [std::slice::Iter<'static, String>; 2],
    raw_option_words: [Option<&'static String>; 4],
}
#[allow(dead_code)]
struct HeaderBank {
    outputs: [String; 2],
    returns: [Result<String, Box<Diagnostic>>; 2],
    input: [(Signature, Delivery, &'static mut Allocator); 2],
    formatting: [std::fmt::Arguments<'static>; 3],
    // One decimal argument: two-pointer formatter return/backing and the four
    // borrowed call/constructor transports of the existing scalar model.
    formatter_arguments: [[*const (); 2]; 2],
    borrows: [*const (); 4],
    text: [&'static str; 6],
    numbers: [usize; 5],
    writes: [std::fmt::Result; 2],
}

pub(super) fn limits(
    options: &Options,
) -> Result<super::declaration_index::IndexLimits, Box<Diagnostic>> {
    let mut limits = super::declaration_index::IndexLimits::default();
    // Sum disjoint phases conservatively: IR remains live through header and
    // publication. No legacy envelope or unexplained overlay pays these roles.
    let paid = size_of::<DriverBank>()
        .checked_add(size_of::<Options>())
        .and_then(|n| n.checked_add(options.path.capacity()))
        .and_then(|n| n.checked_add(options.output.capacity()))
        .and_then(|n| n.checked_add(options.output.capacity())) // returned compile summary
        .and_then(|n| n.checked_add(options.export.capacity()))
        .and_then(|n| n.checked_add(options.host_function.as_ref().map_or(0, String::capacity)))
        .and_then(|n| n.checked_add(size_of::<HeaderBank>()))
        .and_then(|n| n.checked_add(maximum_header_bytes()?))
        .and_then(|n| n.checked_add(super::native::library::carrier_bytes()))
        .ok_or_else(|| {
            Diagnostic::new(
                "E0700",
                "native-library",
                "library transport budget overflow",
                None,
            )
        })? as u64;
    limits.retained = limits.retained.checked_sub(paid).ok_or_else(|| {
        Diagnostic::new(
            "E0700",
            "native-library",
            "library transport budget exceeded",
            None,
        )
    })?;
    limits.scratch = limits.scratch.checked_sub(paid).ok_or_else(|| {
        Diagnostic::new(
            "E0700",
            "native-library",
            "library transport budget exceeded",
            None,
        )
    })?;
    Ok(limits)
}

pub(super) fn require_host() -> Result<(), Box<Diagnostic>> {
    if cfg!(all(
        any(target_os = "linux", target_os = "macos"),
        target_pointer_width = "64",
        target_endian = "little",
        any(target_arch = "x86_64", target_arch = "aarch64")
    )) || super::build_config::NativeBuildSettings::windows_msvc_host()
    {
        Ok(())
    } else {
        Err(Diagnostic::new(
            "E0700",
            "native-library",
            "scalar native libraries require Linux or macOS on x86_64 or ARM64, or Windows MSVC x64",
            None,
        ))
    }
}

fn invalid(message: impl Into<String>, json: bool) -> Route {
    Route::Error {
        message: message.into(),
        json,
        operation: Operation::Compile,
    }
}

pub(super) fn export_path(value: &str) -> Option<(&str, &str)> {
    let path = value.strip_prefix("crate::")?;
    for (index, name) in path.split("::").enumerate() {
        let mut bytes = name.bytes();
        if index + 2 > super::parser::MAX_PATH_SEGMENTS
            || name.len() > 64
            || !matches!(bytes.next(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'_'))
            || !bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return None;
        }
    }
    Some(path.rsplit_once("::").unwrap_or(("", path)))
}

pub(super) fn route(arguments: Vec<String>, json: bool, raw_arguments: &[String]) -> Route {
    // Validate original adjacency before using globally normalized arguments.
    // A global option cannot fill or erase another option's missing value.
    // This preflight is reached only for an explicit typed library command.
    let mut raw = raw_arguments.iter();
    while let Some(key) = raw.next() {
        if key == "--" {
            break;
        }
        if matches!(
            key.as_str(),
            "--output"
                | "--export"
                | "--host-function"
                | "--backend"
                | "--profile"
                | "--fuel"
                | "--kind"
        ) && raw
            .next()
            .is_none_or(|value| value.is_empty() || value.starts_with('-'))
        {
            return invalid(format!("{key} requires an adjacent nonempty value"), json);
        }
    }
    parse(arguments, json, None)
}

/// A manifest supplies the source graph and default profile. Keep the same
/// export, fuel, linkage, output and binding rules as the file command.
pub(crate) fn project_options(
    words: &[String],
    json: bool,
    default_profile: &str,
) -> Result<Box<[Options; 1]>, String> {
    match parse(words.to_vec(), json, Some(default_profile)) {
        Route::TypedLibrary { request } => Ok(request),
        Route::Error { message, .. } => Err(message),
        _ => unreachable!("library parser produced a non-library operation"),
    }
}

fn parse(arguments: Vec<String>, json: bool, project: Option<&str>) -> Route {
    let mut path = None;
    let mut output = None;
    let mut export = None;
    let mut host_function = None;
    let mut backend = None;
    let mut profile = None;
    let mut linkage = None;
    let mut fuel = None;
    let mut rust = false;
    let mut delivery = Delivery::Output;
    let mut separated = false;
    let mut words = arguments.into_iter().skip(1);
    while let Some(word) = words.next() {
        if word == "--" && !separated {
            separated = true;
            continue;
        }
        if !separated && word == "--rust" {
            if rust {
                return invalid("use --rust only once", json);
            }
            rust = true;
            continue;
        }
        if !separated && matches!(word.as_str(), "--callback" | "--batch" | "--owned-batch") {
            if delivery != Delivery::Output {
                return invalid(
                    "choose only one of --callback, --batch and --owned-batch",
                    json,
                );
            }
            delivery = match word.as_str() {
                "--batch" => Delivery::Batch,
                "--owned-batch" => Delivery::OwnedBatch,
                _ => Delivery::Callback,
            };
            continue;
        }
        if !separated && word.starts_with('-') {
            let key = word.split('=').next().unwrap_or("");
            let slot = match key {
                "--output" => &mut output,
                "--export" => &mut export,
                "--host-function" => &mut host_function,
                "--backend" => &mut backend,
                "--profile" => &mut profile,
                "--kind" => &mut linkage,
                "--fuel" => &mut fuel,
                _ => {
                    return invalid(
                        format!("unsupported option for typed-preview library: {word}"),
                        json,
                    )
                }
            };
            let value = word
                .split_once('=')
                .map(|(_, v)| v.to_string())
                .or_else(|| words.next());
            if slot.is_some()
                || value
                    .as_ref()
                    .is_none_or(|v| v.is_empty() || v.starts_with('-'))
            {
                return invalid(
                    format!("{key} requires one nonempty value and may occur only once"),
                    json,
                );
            }
            *slot = value;
        } else if project.is_some() {
            return invalid(
                "project library uses the package entry and takes no source path",
                json,
            );
        } else if path.replace(word).is_some() {
            return invalid(
                "typed-preview library requires exactly one source path",
                json,
            );
        }
    }
    let path = match path {
        Some(path) => path,
        None if project.is_some() => String::new(),
        None => {
            return invalid(
                "typed-preview library requires exactly one source path",
                json,
            )
        }
    };
    let Some(output) = output else {
        return invalid(
            "typed-preview library requires --output <new-version-directory>",
            json,
        );
    };
    let Some(export) = export else {
        return invalid(
            "typed-preview library requires --export crate::<function path>",
            json,
        );
    };
    if let Some(host) = &host_function {
        if delivery != Delivery::Output {
            return invalid(
                "--host-function cannot be combined with --callback, --batch or --owned-batch",
                json,
            );
        }
        if export_path(host).is_none() {
            return invalid(
                "--host-function requires a crate:: path of ASCII identifiers",
                json,
            );
        }
        if host == &export {
            return invalid("--host-function must be different from the export", json);
        }
        delivery = Delivery::Host;
    }
    let path_limit = super::project::ProjectLimits::default().relative_bytes;
    if path.len() > path_limit || output.len() > path_limit {
        return invalid(
            "library source and output paths exceed the existing project path limit",
            json,
        );
    }
    if export_path(&export).is_none() {
        return invalid(
            "library export requires a crate:: path of ASCII identifiers, at most 64 bytes each",
            json,
        );
    }
    if backend.as_deref().is_some_and(|v| v != "llvm") {
        return invalid("library supports only --backend llvm", json);
    }
    let release = match profile.as_deref().or(project) {
        None | Some("dev" | "bounded") => false,
        Some("release") => true,
        Some(_) => {
            return invalid(
                "library profile must be dev, bounded (dev alias), or release",
                json,
            )
        }
    };
    let linkage = match linkage.as_deref() {
        None | Some("shared") => Linkage::Shared,
        Some("static") => Linkage::Static,
        Some(_) => return invalid("library kind must be shared or static", json),
    };
    let fuel = match fuel {
        None => MAX_FUEL,
        Some(value) => match value.parse::<usize>() {
            Ok(n) if n <= MAX_FUEL && value.bytes().all(|c| c.is_ascii_digit()) => n,
            _ => {
                return invalid(
                    format!("library fuel must be an integer from 0 through {MAX_FUEL}"),
                    json,
                )
            }
        },
    };
    let value = Options {
        path,
        output,
        export,
        host_function,
        release,
        linkage,
        rust,
        delivery,
        fuel,
        json,
    };
    let mut allocator = Allocator::default();
    match allocator.boxed_carrier(value, "scalar library options") {
        Ok(request) => Route::TypedLibrary { request },
        Err(_) => invalid("cannot allocate scalar library options", json),
    }
}

fn batch_declaration(delivery: Delivery) -> Option<&'static str> {
    match delivery {
        Delivery::Batch => Some(BATCH_DECLARATION),
        Delivery::OwnedBatch => Some(OWNED_DECLARATION),
        _ => None,
    }
}

fn header_bytes(signature: Signature, delivery: Delivery) -> Option<usize> {
    let result = signature.result;
    let mut capacity = HEADER_PREFIX.len() + HEADER_SUFFIX.len() + 1;
    if let Some(declaration) = batch_declaration(delivery) {
        let digits = signature.parameters.checked_ilog10().unwrap_or(0) as usize + 1;
        return Some(
            HEADER_PREFIX.len()
                + BATCH_PREFIX.len()
                + digits
                + 1
                + declaration.len()
                + HEADER_SUFFIX.len(),
        );
    }
    capacity += if delivery == Delivery::Host {
        HOST_DECLARATION.len() + HOST_SYMBOL.len() + HOST_PARAMETERS.len()
    } else if delivery == Delivery::Callback {
        CALLBACK_DECLARATION.len() + CALLBACK_SYMBOL.len() + CALLBACK_PARAMETERS.len()
    } else {
        OUTPUT_CONTRACT.len()
            + result.header_contract().len()
            + HEADER_DECLARATION.len()
            + result.symbol().len()
            + 2 * result.c_type().len()
            + OUTPUT_PARAMETER.len()
    };
    for i in 0..signature.parameters {
        let digits = if i == 0 { 1 } else { i.ilog10() as usize + 1 };
        capacity = capacity.checked_add("int32_t arg, ".len() + digits)?;
    }
    Some(capacity)
}

fn maximum_header_bytes() -> Option<usize> {
    // The boolean contract has the longer comment and symbol, and the same width C type name.
    let signature = Signature {
        parameters: super::oir::native_library_max_params(),
        result: ScalarResult::Bool,
    };
    Some(
        header_bytes(signature, Delivery::Output)?
            .max(header_bytes(signature, Delivery::Host)?)
            .max(header_bytes(signature, Delivery::Callback)?)
            .max(header_bytes(signature, Delivery::Batch)?)
            .max(header_bytes(signature, Delivery::OwnedBatch)?),
    )
}

pub(super) fn header(
    signature: Signature,
    delivery: Delivery,
    allocator: &mut Allocator,
) -> Result<String, Box<Diagnostic>> {
    let maximum = maximum_header_bytes().expect("bounded header size");
    let capacity = (signature.parameters <= super::oir::native_library_max_params())
        .then(|| header_bytes(signature, delivery))
        .flatten()
        .filter(|&n| n <= maximum)
        .ok_or_else(|| {
            Diagnostic::new(
                "E0700",
                "native-library",
                "library header size overflow",
                None,
            )
        })?;
    let mut output = String::new();
    allocator
        .string(&mut output, capacity, "scalar library header")
        .map_err(|_| {
            Diagnostic::new(
                "E0700",
                "native-library",
                "cannot allocate library header",
                None,
            )
        })?;
    if output.capacity() > maximum {
        return Err(Diagnostic::new(
            "E0700",
            "native-library",
            "library header capacity exceeds paid payload",
            None,
        ));
    }
    let result = signature.result;
    let c_type = result.c_type();
    output.push_str(HEADER_PREFIX);
    if let Some(declaration) = batch_declaration(delivery) {
        output.push_str(BATCH_PREFIX);
        writeln!(output, "{}", signature.parameters).expect("admitted batch arity");
        output.push_str(declaration);
    } else {
        if delivery == Delivery::Host {
            output.push_str(HOST_DECLARATION);
            output.push_str(HOST_SYMBOL);
        } else if delivery == Delivery::Callback {
            output.push_str(CALLBACK_DECLARATION);
            output.push_str(CALLBACK_SYMBOL);
        } else {
            output.push_str(OUTPUT_CONTRACT);
            output.push_str(c_type);
            output.push_str(result.header_contract());
            output.push_str(HEADER_DECLARATION);
            output.push_str(result.symbol());
        }
        output.push('(');
        for i in 0..signature.parameters {
            write!(output, "int32_t arg{i}, ").expect("admitted header format");
        }
        if delivery == Delivery::Host {
            output.push_str(HOST_PARAMETERS);
        } else if delivery == Delivery::Callback {
            output.push_str(CALLBACK_PARAMETERS);
        } else {
            output.push_str(c_type);
            output.push_str(OUTPUT_PARAMETER);
        }
    }
    output.push_str(HEADER_SUFFIX);
    if output.len() != capacity {
        return Err(Diagnostic::new(
            "E0500",
            "native-library",
            "internal compiler error: library header count mismatch",
            None,
        ));
    }
    Ok(output)
}

const HEADER_PREFIX: &str = "#ifndef OXID_SCALAR_LIBRARY_V1_H\n#define OXID_SCALAR_LIBRARY_V1_H\n#include <stdint.h>\n#ifdef __cplusplus\nextern \"C\" {\n#endif\nenum oxid_library_status { OXID_LIBRARY_OK=0, OXID_LIBRARY_OVERFLOW=1, OXID_LIBRARY_DIVISION_BY_ZERO=2, OXID_LIBRARY_FUEL=3, OXID_LIBRARY_INVALID_OUTPUT=4 };\nuint32_t oxid_library_abi_version(void);\n";
const OUTPUT_CONTRACT: &str = "/* out must point to caller-owned, writable, naturally aligned ";
const HEADER_DECLARATION: &str = "\n * Every nonzero status preserves *out. No source pointers or resources escape. */\nint32_t ";
const HOST_DECLARATION: &str = "#define OXID_LIBRARY_HOST_FAILED 5
/* Calls host(context, input, result) synchronously on this thread.
 * Write one i32 to result and return 0. Other statuses stop execution with 5.
 * Neither side may retain temporary pointers or unwind across C.
 * Context may be null. Use aligned, writable out independent of host state.
 * Boolean outputs use i32 0 or 1. A failed call leaves *out unchanged. */
int32_t ";
const HOST_PARAMETERS: &str =
    "int32_t (*host)(void *context, int32_t input, int32_t *result), void *context, int32_t *out";
const CALLBACK_DECLARATION: &str = "/* On success visit(context, result) runs once on the calling thread.\n * Boolean results are 0 or 1. Errors never invoke visit. A null visit returns 4.\n * Context may be null. Neither pointer is retained. Do not unwind across C. */\nint32_t ";
const CALLBACK_PARAMETERS: &str = "void (*visit)(void *context, int32_t result), void *context";
const BATCH_PREFIX: &str = "#define OXID_LIBRARY_ARITY ";
const BATCH_DECLARATION: &str =
    "/* rows of contiguous i32 arguments, one i32 output per row (bool is 0/1).
 * arg_count must equal rows times OXID_LIBRARY_ARITY.
 * Provide disjoint aligned arrays. A zero-length array may be null.
 * A null finish returns 4 without taking context. Otherwise finish runs once
 * on this thread, even on error, and may release context and both arrays.
 * Only out[0..completed) is written. Do not unwind across C. */
int32_t oxid_library_batch_v1(const int32_t *args, uint64_t arg_count, uint64_t rows, int32_t *out,
    void (*finish)(void *context, int32_t status, uint64_t completed), void *context";
const OWNED_DECLARATION: &str = "#define OXID_LIBRARY_ALLOCATION_FAILED 5
typedef void *(*oxid_allocate_v1)(void *context, uint64_t rows);
typedef void (*oxid_deallocate_v1)(void *context, void *data, uint64_t rows);
typedef struct {
    const int32_t *data;
    uint64_t rows;
    void *context;
    oxid_deallocate_v1 deallocate;
} oxid_results_v1;
/* Start with {0}. After success, release exactly once before unloading.
 * Do not copy, edit, or access an owner concurrently. Releasing an empty
 * owner is harmless. Both callbacks and context must outlive the owner. */
int32_t oxid_library_release_v1(oxid_results_v1 *out);
/* arg_count = rows * OXID_LIBRARY_ARITY. At most 1000000 rows.
 * allocate returns disjoint aligned storage for rows int32_t values or null.
 * Errors publish no results. Allocated storage is returned to deallocate.
 * Do not unwind through C or reenter with the same owner. */
int32_t oxid_library_owned_batch_v1(const int32_t *args, uint64_t arg_count, uint64_t rows,
    oxid_results_v1 *out, oxid_allocate_v1 allocate, oxid_deallocate_v1 deallocate, void *context";
const OUTPUT_PARAMETER: &str = " *out";
const HEADER_SUFFIX: &str = ");\n#ifdef __cplusplus\n}\n#endif\n#endif\n";

#[cfg(test)]
mod tests {
    use super::*;
    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn explicit_options_do_not_expand_the_default_route() {
        let Route::TypedLibrary { request } = super::super::options::route(&args(&[
            "--edition",
            "typed-preview",
            "library",
            "--export",
            "crate::price",
            "--output",
            "new",
            "entry.ox",
        ])) else {
            panic!("library route");
        };
        assert_eq!(request[0].fuel, MAX_FUEL);
        assert!(!request[0].release);
        assert_eq!(request[0].delivery, Delivery::Output);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<Route>(), 56);
        for words in [
            args(&[
                "--edition",
                "typed-preview",
                "library",
                "--export",
                "crate::a::::b",
                "--output",
                "new",
                "entry.ox",
            ]),
            args(&[
                "--edition",
                "typed-preview",
                "library",
                "--export",
                "crate::a",
                "--export",
                "crate::b",
                "--output",
                "new",
                "entry.ox",
            ]),
            args(&[
                "--edition",
                "typed-preview",
                "library",
                "--export",
                "crate::a",
                "--output",
                "new",
                "--fuel",
                "1000001",
                "entry.ox",
            ]),
        ] {
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
        }
        assert!(matches!(
            super::super::options::route(&args(&["library", "entry.ox"])),
            Route::Legacy(_)
        ));
        let Route::Legacy(forwarded) = super::super::options::route(&args(&[
            "library",
            "--output",
            "--edition=legacy-0.9",
            "old",
            "entry.ox",
        ])) else {
            panic!("legacy route");
        };
        assert_eq!(forwarded, args(&["library", "--output", "old", "entry.ox"]));
    }

    #[test]
    fn host_function_is_a_single_explicit_binding_with_a_bounded_header() {
        let mut words = args(&[
            "--edition=typed-preview",
            "library",
            "--host-function",
            "crate::rules::price",
            "--export",
            "crate::invoice",
            "--output",
            "new",
            "--rust",
            "entry.ox",
        ]);
        let Route::TypedLibrary { request } = super::super::options::route(&words) else {
            panic!("expected a host function binding");
        };
        assert_eq!(request[0].delivery, Delivery::Host);
        assert_eq!(
            request[0].host_function.as_deref(),
            Some("crate::rules::price")
        );
        for invalid in [
            "--callback",
            "--batch",
            "--owned-batch",
            "--host-function=crate::other",
        ] {
            words.push(invalid.into());
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
            words.pop();
        }
        for invalid in [
            "",
            "--rust",
            "price",
            "crate::",
            "crate::invoice",
            "crate::foo::%",
        ] {
            words[3] = invalid.to_string();
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
        }
        for parameters in 0..=super::super::oir::native_library_max_params() {
            for result in [ScalarResult::I32, ScalarResult::Bool] {
                let signature = Signature { parameters, result };
                let text = header(signature, Delivery::Host, &mut Allocator::default()).unwrap();
                assert_eq!(text.len(), header_bytes(signature, Delivery::Host).unwrap());
                assert!(text.len() <= maximum_header_bytes().unwrap());
                assert!(text.contains("oxid_library_host_v1("));
                assert!(text.contains("OXID_LIBRARY_HOST_FAILED 5"));
                assert_eq!(text.matches("int32_t arg").count(), parameters);
                assert!(!text.contains("oxid_library_visit_v1"));
            }
        }
    }

    #[test]
    fn callback_is_an_explicit_flag_and_accepts_every_supported_arity() {
        let mut words = args(&[
            "--edition=typed-preview",
            "library",
            "--callback",
            "--export",
            "crate::answer",
            "--output",
            "new",
            "entry.ox",
        ]);
        let Route::TypedLibrary { request } = super::super::options::route(&words) else {
            panic!("expected callback library");
        };
        assert_eq!(request[0].delivery, Delivery::Callback);
        assert!(!request[0].rust);
        words.push("--rust".into());
        let Route::TypedLibrary { request } = super::super::options::route(&words) else {
            panic!("expected Rust bindings");
        };
        assert!(request[0].rust);
        for invalid in [
            "--callback",
            "--callback=true",
            "--batch",
            "--rust",
            "--rust=true",
        ] {
            words.push(invalid.into());
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
            words.pop();
        }
        for parameters in 0..=super::super::oir::native_library_max_params() {
            for result in [ScalarResult::I32, ScalarResult::Bool] {
                let output = header(
                    Signature { parameters, result },
                    Delivery::Callback,
                    &mut Allocator::default(),
                )
                .unwrap();
                assert!(output.contains("int32_t oxid_library_visit_v1("));
                assert_eq!(output.matches("int32_t arg").count(), parameters);
                assert!(output
                    .contains("void (*visit)(void *context, int32_t result), void *context);"));
            }
        }
    }

    #[test]
    fn batch_delivery_checks_arity_and_rejects_conflicting_flags() {
        let mut words = args(&[
            "--edition=typed-preview",
            "library",
            "--batch",
            "--export",
            "crate::quote",
            "--output",
            "out",
            "quote.ox",
        ]);
        let Route::TypedLibrary { request } = super::super::options::route(&words) else {
            panic!("expected batch library");
        };
        assert_eq!(request[0].delivery, Delivery::Batch);
        for flag in ["--batch", "--callback", "--owned-batch", "--batch=false"] {
            words.push(flag.into());
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
            words.pop();
        }
        for parameters in 0..=super::super::oir::native_library_max_params() {
            let output = header(
                Signature {
                    parameters,
                    result: ScalarResult::Bool,
                },
                Delivery::Batch,
                &mut Allocator::default(),
            )
            .unwrap();
            assert!(output.contains(&format!("#define OXID_LIBRARY_ARITY {parameters}\n")));
            assert!(output.contains("int32_t oxid_library_batch_v1("));
        }
    }

    #[test]
    fn owned_results_require_a_distinct_delivery_and_an_exact_header() {
        let mut words = args(&[
            "--edition=typed-preview",
            "library",
            "--owned-batch",
            "--rust",
            "--export",
            "crate::quote",
            "--output",
            "out",
            "quote.ox",
        ]);
        let Route::TypedLibrary { request } = super::super::options::route(&words) else {
            panic!("expected owned results");
        };
        assert_eq!(request[0].delivery, Delivery::OwnedBatch);
        for flag in [
            "--batch",
            "--callback",
            "--owned-batch",
            "--owned-batch=true",
        ] {
            words.push(flag.into());
            assert!(matches!(
                super::super::options::route(&words),
                Route::Error { .. }
            ));
            words.pop();
        }
        for parameters in 0..=super::super::oir::native_library_max_params() {
            for result in [ScalarResult::Bool, ScalarResult::I32] {
                let signature = Signature { parameters, result };
                let output =
                    header(signature, Delivery::OwnedBatch, &mut Allocator::default()).unwrap();
                assert_eq!(
                    Some(output.len()),
                    header_bytes(signature, Delivery::OwnedBatch)
                );
                assert!(output.contains(&format!("#define OXID_LIBRARY_ARITY {parameters}\n")));
                assert!(output.contains(OWNED_BATCH_SYMBOL) && output.contains(RELEASE_SYMBOL));
            }
        }
    }

    #[test]
    fn max_arity_header_has_independent_decimal_extent_and_transport_payment() {
        let parameters = super::super::oir::native_library_max_params();
        assert_eq!(parameters, 64);
        // 0..9: ten one-digit indices; 10..63: fifty-four two-digit indices.
        let bytes = HEADER_PREFIX.len()
            + OUTPUT_CONTRACT.len()
            + OUTPUT_PARAMETER.len()
            + HEADER_DECLARATION.len()
            + HEADER_SUFFIX.len()
            + "int32_t storage.oxid_library_call_v1(int32_t".len()
            + 64 * "int32_t arg, ".len()
            + 10
            + 54 * 2;
        let mut allocator = Allocator::default();
        let output = header(
            Signature {
                parameters,
                result: ScalarResult::I32,
            },
            Delivery::Output,
            &mut allocator,
        )
        .unwrap();
        assert_eq!(output.len(), bytes);
        assert_eq!(allocator.attempts, 1);
        assert!(output.contains("int32_t arg0, int32_t arg1, "));
        assert!(output.ends_with(HEADER_SUFFIX));
        let options = Options {
            path: "in.ox".into(),
            output: "version-v1".into(),
            export: "crate::answer".into(),
            host_function: None,
            release: false,
            linkage: Linkage::Shared,
            rust: false,
            fuel: MAX_FUEL,
            delivery: Delivery::Output,
            json: false,
        };
        let paid = limits(&options).unwrap();
        let original = super::super::declaration_index::IndexLimits::default();
        assert_eq!(
            original.retained - paid.retained,
            original.scratch - paid.scratch
        );
        assert!(
            original.retained - paid.retained
                >= (bytes
                    + size_of::<DriverBank>()
                    + size_of::<HeaderBank>()
                    + super::super::native::library::carrier_bytes()) as u64
        );
    }
}
