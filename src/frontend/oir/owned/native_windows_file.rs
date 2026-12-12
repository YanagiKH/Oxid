//! Denial over an already verified witness, never a source spelling or producer.
use super::*;
use crate::frontend::builtin_catalog::{experimental, termination, BuiltinSet};

const STATUS_ENUMS: [experimental::Enumeration; 5] = [
    experimental::Enumeration::Read,
    experimental::Enumeration::Write,
    experimental::Enumeration::Open,
    experimental::Enumeration::File,
    experimental::Enumeration::Arguments,
];
type StatusEnums = [Option<EnumId>; STATUS_ENUMS.len()];

#[allow(dead_code)]
struct ControlCarriers {
    witness: &'static RawOwnedProgram,
    witness_argument: &'static (),
    time_inventory: termination::Inventory,
    time_and_file_checks: [bool; 7],
    entry_argument: hir::DefId,
    entry_function: Option<&'static RawOwnedFunction>,
    function_iterator: std::slice::Iter<'static, RawOwnedFunction>,
    selected_function: &'static RawOwnedFunction,
    local_iterator: std::slice::Iter<'static, LocalDecl>,
    selected_local: &'static LocalDecl,
    owner_iterator: std::slice::Iter<'static, OwnerDecl>,
    selected_owner: &'static OwnerDecl,
    reference_iterator: std::slice::Iter<'static, ReferenceDecl>,
    selected_reference: &'static ReferenceDecl,
    enum_iterator: std::slice::Iter<'static, RawEnumDecl>,
    selected_enum: &'static RawEnumDecl,
    allowed_enumerations: StatusEnums,
    enumeration_rank: Option<usize>,
    enumeration_base: Option<usize>,
    enumeration_index: Option<usize>,
    enumeration_iterator: std::iter::Enumerate<
        std::array::IntoIter<experimental::Enumeration, { STATUS_ENUMS.len() }>,
    >,
    selected_enumeration: (usize, experimental::Enumeration),
    enumeration_argument: &'static StatusEnums,
    enum_identity: EnumId,
    enum_comparisons: StatusEnums,
    operation_iterator:
        std::array::IntoIter<experimental::Function, { experimental::Function::ALL.len() }>,
    operation: experimental::Function,
    operation_identity: Option<hir::DefId>,
    aggregate_argument: AggregateTy,
    value_argument: ValueTy,
    reference_argument: BorrowedTy,
    scalar_argument: hir::Ty,
    accepted: bool,
    scalar_returns: [bool; 2],
    aggregate_returns: [bool; 3],
}
pub(super) const fn control_bytes() -> usize {
    size_of::<ControlCarriers>() + crate::frontend::windows_native::file_routing_control_bytes()
}

pub(super) fn allowed<W: PlanWitness>(witness: &W, entry: hir::DefId) -> bool {
    let raw = witness.raw_program();
    let Some(root) = witness.functions().get(entry.0) else {
        return false;
    };
    if !matches!(
        root.result,
        ValueTy::Scalar(hir::Ty::Bool | hir::Ty::I32 | hir::Ty::Unit)
    ) {
        return false;
    }
    if !raw.records.is_empty()
        || !raw.vector_functions.is_empty()
        || witness.uses_owned_vectors()
        || raw.builtins.legacy() != BuiltinSet::None
    {
        return false;
    }
    let process = raw.builtins.process();
    let has_random = process.contains(termination::Function::RandomU32);
    let mut has_byte_io = false;
    for operation in experimental::Function::ALL {
        if witness.experimental_function(operation).is_some() {
            if !operation.is_file() && !operation.is_binary_delivery() && !operation.is_arguments()
            {
                return false;
            }
            has_byte_io = true;
        }
    }
    if !has_byte_io && (process.is_empty() || !raw.enums.is_empty()) {
        return false;
    }
    let mut enumerations = [None; STATUS_ENUMS.len()];
    for (position, item) in STATUS_ENUMS.into_iter().enumerate() {
        if let Some(rank) = raw.builtins.experimental_enum_rank(item) {
            let Some(base) = raw.enums.len().checked_sub(raw.builtins.extra_enums()) else {
                return false;
            };
            let Some(index) = base.checked_add(rank) else {
                return false;
            };
            enumerations[position] = Some(EnumId(index));
        }
    }
    for enumeration in &raw.enums {
        if !canonical_enum(enumeration.id, &enumerations) {
            return false;
        }
    }
    for function in witness.functions() {
        if !has_byte_io && (!function.owners.is_empty() || !function.references.is_empty()) {
            return false;
        }
        if !match function.result {
            ValueTy::Scalar(ty) => scalar(ty, has_byte_io, has_random),
            ValueTy::Owned(ty) => has_byte_io && aggregate(ty, &enumerations),
        } {
            return false;
        }
        for local in &function.locals {
            if !scalar(local.ty, has_byte_io, has_random) {
                return false;
            }
        }
        for owner in &function.owners {
            if !aggregate(owner.aggregate(), &enumerations) {
                return false;
            }
        }
        for reference in &function.references {
            if !match reference.referent() {
                BorrowedTy::Exact(ty) => aggregate(ty, &enumerations),
                BorrowedTy::ScalarSlice(ty) => ty == hir::Ty::U8,
                BorrowedTy::RecordSlice(_) => false,
            } {
                return false;
            }
        }
    }
    true
}
fn aggregate(ty: AggregateTy, enumerations: &StatusEnums) -> bool {
    match ty {
        AggregateTy::File => true,
        AggregateTy::FixedArray(array) => array.element() == hir::Ty::U8,
        AggregateTy::Enum(id) => canonical_enum(id, enumerations),
        _ => false,
    }
}
fn canonical_enum(id: EnumId, allowed: &StatusEnums) -> bool {
    Some(id) == allowed[0]
        || Some(id) == allowed[1]
        || Some(id) == allowed[2]
        || Some(id) == allowed[3]
        || Some(id) == allowed[4]
}
fn scalar(ty: hir::Ty, has_byte_io: bool, has_random: bool) -> bool {
    matches!(
        ty,
        hir::Ty::Bool | hir::Ty::I32 | hir::Ty::Unit | hir::Ty::I64
    ) || (has_byte_io && ty == hir::Ty::U8)
        || (has_random && ty == hir::Ty::U32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::oir::owned::source::resource_fixtures::{checked, checked_enum_project};

    const API: &str = "use std::fs::File;use std::fs::FileStatus;use std::fs::close;fn shutdown(file:&mut File)->FileStatus{return close(&mut *file);}";

    #[test]
    fn native_file_denial_uses_actual_verified_types_and_canonical_identities() {
        let accepted = checked_enum_project(&format!(
            "{API}fn main()->i32{{let bytes=b\"bytes\";if bytes[0]==98u8{{return 42;}}return 0;}}"
        ));
        assert!(allowed(&accepted.witness, accepted.entry));
        let arguments = checked_enum_project(
            "use std::env::arg_count;use std::env::arg_bytes;use std::env::ArgStatus;\
            fn main()->i32{let mut bytes=b\"xxx\";let value=arg_bytes(1,&mut bytes);\
            match value{ArgStatus::Copied(n)=>{return n+arg_count();},\
            ArgStatus::TooSmall(n)=>{return 0;},ArgStatus::Missing=>{return 0;},\
            ArgStatus::TooLong=>{return 0;}}}",
        );
        assert!(allowed(&arguments.witness, arguments.entry));
        for declaration in [
            "struct Other{value:i32}",
            "enum Other{Value}",
            "use alloc::bytes::new;fn other()->(){let bytes=new();return;}",
            "use alloc::vec::new;fn other()->(){let values=new::<i32>();return;}",
            "fn other(value:f64)->f64{return value;}",
            "fn other(bytes:&[i32])->i32{return bytes[0];}",
            "fn other()->i32{let bytes:[i32;1]=[42];return bytes[0];}",
        ] {
            let rejected =
                checked_enum_project(&format!("{API}{declaration}fn main()->i32{{return 42;}}"));
            assert!(!allowed(&rejected.witness, rejected.entry), "{declaration}");
        }
        let lookalike = checked("struct File{}fn main()->i32{let file=File{};return 42;}");
        assert!(!allowed(&lookalike.witness, lookalike.entry));
        let wide_entry = checked_enum_project(&format!("{API}fn main()->i64{{return 42i64;}}"));
        assert!(!allowed(&wide_entry.witness, wide_entry.entry));
    }

    #[test]
    fn native_time_admits_verified_scalar_operations_only() {
        let api = "use std::time::monotonic_millis;use std::time::sleep_millis;";
        let main = "fn main()->i32{let start=monotonic_millis();if sleep_millis(10)&&monotonic_millis()>=start{return 42;}return 0;}";
        let accepted = checked_enum_project(&format!("{api}{main}"));
        assert!(allowed(&accepted.witness, accepted.entry));
        for declaration in [
            "struct Other{value:i32}",
            "enum Other{Value}",
            "fn other(value:f64)->f64{return value;}",
            "fn other(value:u8)->u8{return value;}",
            "fn other(bytes:&[u8])->u8{return bytes[0];}",
        ] {
            let rejected = checked_enum_project(&format!("{api}{declaration}{main}"));
            assert!(!allowed(&rejected.witness, rejected.entry), "{declaration}");
        }
        let waiting = checked_enum_project(
            "use std::process::wait_for_stdin;fn main()->bool{return wait_for_stdin(0);}",
        );
        assert!(allowed(&waiting.witness, waiting.entry));
        let wide_entry = checked_enum_project(&format!(
            "{api}fn main()->i64{{return monotonic_millis();}}"
        ));
        assert!(!allowed(&wide_entry.witness, wide_entry.entry));
    }

    #[test]
    fn native_console_notifications_compose_with_byte_io_and_time() {
        let source = "
            use std::process::enable_termination_notifications;
            use std::process::termination_requested;
            use std::process::wait_for_termination;
            use std::io::write_some;
            use std::io::WriteSomeStatus;
            use std::time::monotonic_millis;
            fn main() -> i32 {
                if !enable_termination_notifications() { return 1; }
                let ready = b\"ready\";
                let written = write_some(&ready);
                match written {
                    WriteSomeStatus::Written(count) => { if count != 5 { return 2; } },
                    WriteSomeStatus::Error(code) => { return 2; },
                }
                let started = monotonic_millis();
                if wait_for_termination(100) && termination_requested()
                    && monotonic_millis() >= started { return 42; }
                return 3;
            }
        ";
        let accepted = checked_enum_project(source);
        assert!(allowed(&accepted.witness, accepted.entry));
        let waiting = checked_enum_project(&source.replace(
            "use std::process::wait_for_termination;",
            "use std::process::wait_for_stdin as wait_for_termination;",
        ));
        assert!(allowed(&waiting.witness, waiting.entry));
        let unrelated = checked_enum_project(&format!("struct Unrelated{{field:i32}} {source}"));
        assert!(!allowed(&unrelated.witness, unrelated.entry));
    }

    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    #[test]
    fn windows_file_control_metadata_exact_limit_and_one_less_precede_emission() {
        fn inventory(bank: &ControlCarriers) {
            let ControlCarriers {
                witness,
                witness_argument,
                time_inventory,
                time_and_file_checks,
                entry_argument,
                entry_function,
                function_iterator,
                selected_function,
                local_iterator,
                selected_local,
                owner_iterator,
                selected_owner,
                reference_iterator,
                selected_reference,
                enum_iterator,
                selected_enum,
                allowed_enumerations,
                enumeration_rank,
                enumeration_base,
                enumeration_index,
                enumeration_iterator,
                selected_enumeration,
                enumeration_argument,
                enum_identity,
                enum_comparisons,
                operation_iterator,
                operation,
                operation_identity,
                aggregate_argument,
                value_argument,
                reference_argument,
                scalar_argument,
                accepted,
                scalar_returns,
                aggregate_returns,
            } = bank;
            let _ = (
                witness,
                witness_argument,
                time_inventory,
                time_and_file_checks,
                entry_argument,
                entry_function,
                function_iterator,
                selected_function,
                local_iterator,
                selected_local,
                owner_iterator,
                selected_owner,
                reference_iterator,
                selected_reference,
                enum_iterator,
                selected_enum,
                allowed_enumerations,
                enumeration_rank,
                enumeration_base,
                enumeration_index,
                enumeration_iterator,
                selected_enumeration,
                enumeration_argument,
                enum_identity,
                enum_comparisons,
                operation_iterator,
                operation,
                operation_identity,
                aggregate_argument,
                value_argument,
                reference_argument,
                scalar_argument,
                accepted,
                scalar_returns,
                aggregate_returns,
            );
        }
        let _: fn(&ControlCarriers) = inventory;
        println!(
            "Windows native File witness scan={} align={} routing={} total={}",
            size_of::<ControlCarriers>(),
            std::mem::align_of::<ControlCarriers>(),
            crate::frontend::windows_native::file_routing_control_bytes(),
            control_bytes()
        );
        let checked = checked_enum_project(&format!("{API}fn main()->i32{{return 42;}}"));
        let compile = |limits| {
            let mut accounting = Accounting::default();
            let result = native_module_policy_accounted_with_selection::<_, reachability::Full>(
                &checked.witness,
                Some(checked.entry),
                checked.project.sources(),
                plan::MAX_FUEL,
                limits,
                NativeEntryPolicy::TypedResult,
                &mut accounting,
                None,
                false,
            );
            (result, accounting.metrics)
        };
        let limits = Limits::for_policy(NativeEntryPolicy::TypedResult);
        let (result, observed) = compile(limits);
        assert!(result.is_ok());
        assert!(observed.emitter_transient_bound >= control_bytes());
        let (exact, _) = compile(Limits {
            metadata_bytes: observed.metadata_peak,
            ..limits
        });
        assert!(exact.is_ok());
        let (short, refused) = compile(Limits {
            metadata_bytes: observed.metadata_peak - 1,
            ..limits
        });
        assert_eq!(short.unwrap_err().code, "E0700");
        assert_eq!(refused.count_bytes, 0);
        assert_eq!(refused.render_bytes, 0);
    }
}
