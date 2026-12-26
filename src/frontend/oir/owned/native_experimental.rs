//! Fixed native primitive and call-only byte-view emission. Every identity and
//! parameter/result slot comes from the sealed witness's canonical descriptor.
use super::*;
use crate::frontend::builtin_catalog::experimental::Function;

// Matches the private C adapter's asserted inline control carrier. No logical
// owner/activation cells, heap allocations or ordinary-program layout changes.
pub(super) const BINARY_DELIVERY_BYTES: usize = 16;

// Three POSIX timespec values and the scalar deadline/return carriers.
#[allow(dead_code)]
#[repr(C)]
struct TerminationWaitFrame {
    timespecs: [[i64; 2]; 3],
    duration: i64,
    seconds: u64,
    elapsed: i64,
    remaining: i64,
    timeout_ms: i32,
    status: i32,
}
pub(super) const TERMINATION_WAIT_BYTES: usize = size_of::<TerminationWaitFrame>();

#[allow(dead_code)]
#[repr(C)]
struct StdinWaitFrame {
    deadline: TerminationWaitFrame,
    input: (i32, i16, i16),
    remaining_ms: i32,
    wait_ms: i32,
    ready: i32,
}
pub(super) const STDIN_WAIT_BYTES: usize = if cfg!(all(
    target_os = "windows",
    target_env = "msvc",
    target_arch = "x86_64"
)) {
    crate::program_termination::stdin_wait_bytes()
} else {
    size_of::<StdinWaitFrame>()
};

// Conservative named C call roles for the one active synchronous file attempt.
// The caller's result and resource payload storage are already paid separately.
#[allow(dead_code)]
#[repr(C)]
struct FileOpenFrame {
    heap: *mut (),
    bytes: *const u8,
    length: i32,
    mode: i32,
    result: *mut (),
    path: [u8; 4096],
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    wide_path: [u16; 4096],
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    conversion_arguments: (u32, u32, *const i8, i32, *mut u16, i32),
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    converted: i32,
    node: *mut (),
    flags: i32,
    descriptor: i32,
    error: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct FileAttemptFrame {
    operation: i32,
    file: *mut (),
    bytes: *mut u8,
    length: i32,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    result_size: usize,
    opening: i32,
    node: *mut (),
    work: u64,
    status: i32,
    status_pointer: *mut (),
    close_error: i32,
    syscall_count: isize,
}
#[allow(dead_code)]
#[repr(C)]
struct FileLocateFrame {
    heap: *mut (),
    value: *const (),
    found: *mut (),
    cursor: *mut (),
}
#[allow(dead_code)]
#[repr(C)]
struct FileCloseFrame {
    heap: *mut (),
    value: *mut (),
    error: *mut i32,
    node: *mut (),
    status: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct FileOverlapFrame {
    left: *const (),
    left_size: usize,
    right: *const (),
    right_size: usize,
    left_address: usize,
    right_address: usize,
}
#[allow(dead_code)]
#[repr(C)]
struct FileControl {
    locate: FileLocateFrame,
    close: FileCloseFrame,
    overlaps: FileOverlapFrame,
    open: FileOpenFrame,
    attempt: FileAttemptFrame,
    hosted_budget: u64,
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    crt_errno_transports: [*mut i32; 6],
}
pub(super) const FILE_DELIVERY_BYTES: usize = size_of::<FileControl>();

#[allow(dead_code)]
#[repr(C)]
struct FileSeekFrame {
    file: *const (),
    offset: i64,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    node: *mut (),
    status: i32,
    error: i32,
    position: i64,
    #[cfg(all(
        target_os = "windows",
        target_env = "msvc",
        target_arch = "x86_64",
        target_pointer_width = "64",
        target_endian = "little"
    ))]
    crt_errno_pointer: *mut i32,
}
#[allow(dead_code)]
#[repr(C)]
struct FileSeekHostedFrame {
    file: *const (),
    offset: i64,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    operation_budget: u64,
    returned_status: i32,
}
pub(super) const FILE_SEEK_BYTES: usize =
    size_of::<FileSeekFrame>() + size_of::<FileSeekHostedFrame>();

#[allow(dead_code)]
struct SeekEmitterCarriers {
    names: [String; 4],
    operand: Operand,
    offset_type: hir::Ty,
    helper: &'static str,
    return_cost: usize,
    captures: [FormatCallsiteBacking<8>; 4],
    writes: [std::fmt::Result; 4],
}
pub(super) const fn seek_emitter_control_bytes() -> usize {
    // All names contain numeric function/block/instruction IDs, not source text.
    size_of::<SeekEmitterCarriers>() + 4 * (8 * usize::BITS as usize + 128)
}

#[allow(dead_code)]
#[repr(C)]
struct ArgumentContext {
    count: i32,
    values: *const (),
}
#[allow(dead_code)]
#[repr(C)]
struct ArgumentStartFrame {
    count: i32,
    values: *const (),
    assigned: ArgumentContext,
}
#[allow(dead_code)]
#[repr(C)]
struct ArgumentAttemptFrame {
    index: i32,
    bytes: *mut u8,
    capacity: i32,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    remaining: u64,
    value: [i32; 2],
    source: *const u8,
    length: u64,
    admission: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct ArgumentHostedFrame {
    index: i32,
    bytes: *mut u8,
    capacity: i32,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    admission: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct ArgumentValidationFrame {
    bytes: *mut u8,
    capacity: i32,
    fuel: *mut u64,
    result: *mut (),
    returned_admission: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct ArgumentControl {
    context: ArgumentContext,
    main_inputs: ArgumentContext,
    start: ArgumentStartFrame,
    attempt: ArgumentAttemptFrame,
    hosted_parameters: ArgumentHostedFrame,
    validation: ArgumentValidationFrame,
    overlaps: FileOverlapFrame,
    hosted_budget: u64,
    count_result: i32,
}
pub(super) const ARGUMENT_DELIVERY_BYTES: usize = size_of::<ArgumentControl>();

#[allow(dead_code)]
#[repr(C)]
struct EnvironmentControl {
    key: *const u8,
    key_size: i32,
    bytes: *mut u8,
    capacity: i32,
    fuel: *mut u64,
    result: *mut (),
    return_cost: u64,
    remaining: u64,
    hosted_budget: u64,
    selected_result: (i32, i32),
    #[cfg(not(target_os = "windows"))]
    key_storage: [u8; 256],
    #[cfg(target_os = "windows")]
    wide_key_storage: [u16; 256],
    source: *const u8,
    cursor: *const u8,
    length: u32,
    codepoint: u32,
    width: u32,
    status: i32,
}

pub(super) const ENVIRONMENT_DELIVERY_BYTES: usize = size_of::<EnvironmentControl>();

#[allow(dead_code)]
#[repr(C)]
struct WidePrintFrame {
    value: i64,
    buffer: [u8; 21],
    index: usize,
    magnitude: u64,
    returned_status: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct WideOutputFrame {
    descriptor: i32,
    bytes: *const u8,
    length: usize,
    written: isize,
    returned_status: i32,
}
#[allow(dead_code)]
#[repr(C)]
struct WideControl {
    print: WidePrintFrame,
    output: WideOutputFrame,
    main_status: i32,
}
pub(super) const WIDE_DELIVERY_BYTES: usize = size_of::<WideControl>();

#[allow(clippy::too_many_arguments)] // Complete preflighted failure labels; no retained state.
pub(super) fn status(
    out: &mut Emission,
    diagnostics: &Diagnostics,
    name: &str,
    status: &str,
    suffix: &str,
    span: Span,
    operation: bool,
) {
    writeln!(out, "  switch i32 {status}, label %{name}_resource_error [\n    i32 0, label %{name}_{suffix}\n    i32 -1, label %{name}_bounds_error").unwrap();
    if operation {
        writeln!(
            out,
            "    i32 -2, label %{name}_fuel_error\n    i32 -4, label %{name}_identity_error"
        )
        .unwrap();
    }
    writeln!(out, "  ]\n{name}_bounds_error:").unwrap();
    emit_failure(out, diagnostics, FailureKind::Bounds, span);
    if operation {
        writeln!(out, "{name}_fuel_error:").unwrap();
        emit_failure(out, diagnostics, FailureKind::Fuel, span);
        writeln!(out, "{name}_identity_error:").unwrap();
        emit_failure(out, diagnostics, FailureKind::AllocationIdentity, span);
    }
    writeln!(out, "{name}_resource_error:").unwrap();
    emit_failure(out, diagnostics, FailureKind::ResourceDescriptor, span);
    writeln!(out, "{name}_{suffix}:").unwrap();
}

#[allow(clippy::too_many_arguments)] // Closed instruction and existing emission context.
pub(super) fn operation<W: PlanWitness>(
    storage: &NativeFunctionStorage<'_, '_, W>,
    name: &str,
    operation: Function,
    destination: CallResult,
    diagnostics: &Diagnostics,
    span: Span,
    out: &mut Emission,
) {
    let f = &storage.execution().witness().functions()[storage.id().0];
    if let Some(process) = operation.process() {
        let CallResult::Scalar(local) = destination else {
            unreachable!("sealed process scalar result");
        };
        let cost = storage
            .execution()
            .process_delivery_cost(f.id)
            .expect("sealed process return");
        emit_guard(
            out,
            diagnostics,
            &format!("{name}_process_return"),
            cost,
            span,
        );
        use crate::frontend::builtin_catalog::termination::Function as Process;
        match process {
            Process::MonotonicMillis | Process::UnixMillis | Process::RandomU32 => {
                let runtime_function = match process {
                    Process::MonotonicMillis => "__oxid_monotonic_millis",
                    Process::UnixMillis => "__oxid_unix_millis",
                    Process::RandomU32 => "__oxid_random_u32",
                    _ => unreachable!("checked wide process operation"),
                };
                writeln!(out, "  %{name}_clock = call i64 @{runtime_function}()\n  store i64 %{name}_clock, ptr %s{}, align 8", local.0).unwrap();
                return;
            }
            Process::Enable => writeln!(
                out,
                "  %{name}_process_status = call i32 @__oxid_enable_termination_notifications()"
            )
            .unwrap(),
            Process::Requested => writeln!(
                out,
                "  %{name}_process_status = call i32 @__oxid_termination_requested()"
            )
            .unwrap(),
            operation @ (Process::Wait | Process::WaitStdin | Process::SleepMillis) => {
                let runtime_function = match operation {
                    Process::Wait => "__oxid_wait_for_termination",
                    Process::WaitStdin => "__oxid_wait_for_stdin",
                    Process::SleepMillis => "__oxid_sleep_millis",
                    _ => unreachable!("checked timed operation"),
                };
                writeln!(out, "  %{name}_timeout = load i32, ptr %s0, align 4").unwrap();
                writeln!(
                    out,
                    "  %{name}_process_status = call i32 @{runtime_function}(i32 %{name}_timeout)"
                )
                .unwrap();
            }
        }
        writeln!(out, "  %{name}_process_value = icmp ne i32 %{name}_process_status, 0\n  store i1 %{name}_process_value, ptr %s{}, align 1", local.0).unwrap();
        return;
    }
    if operation.is_file() {
        file_operation(storage, name, operation, diagnostics, span, out);
        return;
    }
    if operation == Function::ReadVariable {
        environment_operation(storage, name, diagnostics, span, out);
        return;
    }
    if operation.is_arguments() {
        argument_operation(
            storage,
            name,
            operation,
            destination,
            diagnostics,
            span,
            out,
        );
        return;
    }
    let pointer = if operation == Function::New {
        "null".to_owned()
    } else {
        base_pointer(
            out,
            f,
            &format!("{name}_buffer"),
            AccessBase::Parameter(ReferenceParamId(0)),
        )
    };
    let scalar = |out: &mut Emission, ordinal: usize, label: &str| {
        load_operand(
            out,
            f,
            &format!("{name}_{label}"),
            Operand {
                local: LocalId(ordinal),
                span,
            },
        )
    };
    let size = match operation {
        Function::Reserve | Function::Resize | Function::Truncate => scalar(out, 0, "size"),
        Function::ReadSome | Function::WriteSome | Function::WriteStderr => index_length(
            out,
            f,
            &format!("{name}_extent"),
            AccessBase::Parameter(ReferenceParamId(0)),
        ),
        _ => "0".to_owned(),
    };
    let fill = match operation {
        Function::Push | Function::Resize => {
            let byte = scalar(out, usize::from(operation == Function::Resize), "byte");
            writeln!(out, "  %{name}_fill = zext i8 {byte} to i32").unwrap();
            format!("%{name}_fill")
        }
        _ => "0".to_owned(),
    };
    let (source, length) = if operation == Function::Extend {
        (
            base_pointer(
                out,
                f,
                &format!("{name}_source"),
                AccessBase::Parameter(ReferenceParamId(1)),
            ),
            index_length(
                out,
                f,
                &format!("{name}_source_extent"),
                AccessBase::Parameter(ReferenceParamId(1)),
            ),
        )
    } else {
        ("null".to_owned(), "0".to_owned())
    };
    let result = match destination {
        CallResult::Owned(owner) => format!("%o{}", owner.0),
        CallResult::Scalar(local) => format!("%s{}", local.0),
    };
    let code = match operation {
        Function::New => 0,
        Function::Len => 1,
        Function::Capacity => 2,
        Function::Reserve => 3,
        Function::Push => 4,
        Function::Extend => 5,
        Function::Resize => 6,
        Function::Truncate => 7,
        Function::ReadSome => 8,
        Function::WriteSome => 9,
        Function::Take => 10,
        Function::WriteStderr => 11,
        Function::AllocationId => 12,
        _ => unreachable!("file primitive emitted separately"),
    };
    if Function::PROCESS_IO.contains(&operation) {
        let cost = storage
            .execution()
            .binary_delivery_cost(f.id)
            .expect("sealed binary delivery");
        // %result is the caller's preadmitted owner, including ignored and
        // nested-call results. The local owner/layout remains unchanged.
        let helper = if out.policy.hosted() {
            "__oxid_binary_delivery_hosted"
        } else {
            "__oxid_binary_delivery"
        };
        writeln!(out, "  %{name}_status = call i32 @{helper}(i32 {code}, ptr {pointer}, i32 {size}, ptr %fuel, ptr %result, i64 {cost})").unwrap();
    } else {
        let helper = if out.policy.hosted() {
            "__oxid_bytebuf_operation_hosted"
        } else {
            "__oxid_bytebuf_operation"
        };
        writeln!(out, "  %{name}_status = call i32 @{helper}(i32 {code}, ptr {pointer}, i32 {size}, i32 {fill}, ptr {source}, i32 {length}, ptr %fuel, ptr {result})").unwrap();
    }
    status(
        out,
        diagnostics,
        name,
        &format!("%{name}_status"),
        "operation_ok",
        span,
        true,
    );
}

fn environment_operation<W: PlanWitness>(
    storage: &NativeFunctionStorage<'_, '_, W>,
    name: &str,
    diagnostics: &Diagnostics,
    span: Span,
    out: &mut Emission,
) {
    let f = &storage.execution().witness().functions()[storage.id().0];
    let key_param = AccessBase::Parameter(ReferenceParamId(0));
    let bytes_param = AccessBase::Parameter(ReferenceParamId(1));
    let key = base_pointer(out, f, &format!("{name}_env_key"), key_param);
    let key_size = index_length(out, f, &format!("{name}_env_key_size"), key_param);
    let bytes = base_pointer(out, f, &format!("{name}_env_bytes"), bytes_param);
    let capacity = index_length(out, f, &format!("{name}_env_capacity"), bytes_param);
    let cost = storage
        .execution()
        .reference_delivery_cost(f.id)
        .expect("sealed environment delivery");
    let helper = if out.policy.hosted() {
        "__oxid_environment_bytes_hosted"
    } else {
        "__oxid_environment_bytes"
    };
    writeln!(out, "  %{name}_status = call i32 @{helper}(ptr {key}, i32 {key_size}, ptr {bytes}, i32 {capacity}, ptr %fuel, ptr %result, i64 {cost})").unwrap();
    status(
        out,
        diagnostics,
        name,
        &format!("%{name}_status"),
        "environment_ok",
        span,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn argument_operation<W: PlanWitness>(
    storage: &NativeFunctionStorage<'_, '_, W>,
    name: &str,
    operation: Function,
    destination: CallResult,
    diagnostics: &Diagnostics,
    span: Span,
    out: &mut Emission,
) {
    if operation == Function::ArgCount {
        let CallResult::Scalar(local) = destination else {
            unreachable!("argument count scalar")
        };
        writeln!(out, "  %{name}_count = call i32 @__oxid_arg_count()\n  store i32 %{name}_count, ptr %s{}, align 4", local.0).unwrap();
        return;
    }
    let f = &storage.execution().witness().functions()[storage.id().0];
    let index = load_operand(
        out,
        f,
        &format!("{name}_index"),
        Operand {
            local: LocalId(0),
            span,
        },
    );
    let bytes = base_pointer(
        out,
        f,
        &format!("{name}_bytes"),
        AccessBase::Parameter(ReferenceParamId(0)),
    );
    let capacity = index_length(
        out,
        f,
        &format!("{name}_capacity"),
        AccessBase::Parameter(ReferenceParamId(0)),
    );
    let cost = storage
        .execution()
        .binary_delivery_cost(f.id)
        .expect("sealed argument delivery");
    let helper = if out.policy.hosted() {
        "__oxid_arg_bytes_hosted"
    } else {
        "__oxid_arg_bytes"
    };
    writeln!(out, "  %{name}_status = call i32 @{helper}(i32 {index}, ptr {bytes}, i32 {capacity}, ptr %fuel, ptr %result, i64 {cost})").unwrap();
    status(
        out,
        diagnostics,
        name,
        &format!("%{name}_status"),
        "arguments_ok",
        span,
        true,
    );
}

pub(super) fn resource_borrow<W: PlanWitness>(
    plan: &ExecutionPlan<'_, W>,
    f: &RawOwnedFunction,
    loan: LoanId,
) -> bool {
    let declaration = &f.loans[loan.0];
    if declaration.projection.is_empty() {
        matches!(
            indexed_base(f, declaration.authority),
            BorrowedTy::Exact(
                AggregateTy::ByteBuf
                    | AggregateTy::File
                    | AggregateTy::Vector(_)
                    | AggregateTy::RecordVector(_)
            )
        )
    } else {
        matches!(
            projection(plan, f, declaration.authority, &declaration.projection).0,
            ValueTy::Owned(
                AggregateTy::ByteBuf
                    | AggregateTy::File
                    | AggregateTy::Vector(_)
                    | AggregateTy::RecordVector(_)
            )
        )
    }
}
#[allow(clippy::too_many_arguments)] // Closed loan, endpoint operands and existing emission context.
pub(super) fn borrow<W: PlanWitness>(
    storage: &NativeFunctionStorage<'_, '_, W>,
    name: &str,
    loan: LoanId,
    range: Option<(Operand, Operand)>,
    diagnostics: &Diagnostics,
    span: Span,
    out: &mut Emission,
) {
    let plan = storage.execution();
    let f = &plan.witness().functions()[storage.id().0];
    let declaration = &f.loans[loan.0];
    let base = base_pointer(out, f, name, declaration.authority);
    let (pointer, actual) = if declaration.projection.is_empty() {
        (base, indexed_base(f, declaration.authority))
    } else {
        out.borrow_projection_visits += declaration.projection.len();
        let (value, offset) = projection(plan, f, declaration.authority, &declaration.projection);
        let ValueTy::Owned(aggregate) = value else {
            unreachable!("checked byte projection")
        };
        (
            field_pointer(out, &format!("{name}_projection"), &base, offset),
            BorrowedTy::Exact(aggregate),
        )
    };
    if let BorrowedTy::Exact(aggregate) = actual {
        if let Some(element) = super::super::vector_type::VectorTy::from_aggregate(aggregate) {
            vector::borrow(
                storage,
                name,
                loan,
                &pointer,
                element,
                range,
                diagnostics,
                span,
                out,
            );
            return;
        }
    }
    if actual == BorrowedTy::Exact(AggregateTy::File) {
        writeln!(
            out,
            "  store ptr {pointer}, ptr %r{}, align 8",
            storage.loan_slot(loan)
        )
        .unwrap();
        return;
    }
    let (start, end) = range.map_or_else(
        || ("0".to_owned(), "0".to_owned()),
        |(start, end)| {
            (
                load_operand(out, f, &format!("{name}_start"), start),
                load_operand(out, f, &format!("{name}_end"), end),
            )
        },
    );
    if actual == BorrowedTy::Exact(AggregateTy::ByteBuf) {
        if declaration.referent() == BorrowedTy::Exact(AggregateTy::ByteBuf) {
            writeln!(
                out,
                "  store ptr {pointer}, ptr %r{}, align 8",
                storage.loan_slot(loan)
            )
            .unwrap();
        } else {
            writeln!(out, "  %{name}_status = call i32 @__oxid_bytebuf_view(ptr {pointer}, i32 {start}, i32 {end}, i32 {}, ptr %r{}, ptr %ll{})", i32::from(range.is_some()), storage.loan_slot(loan), loan.0).unwrap();
            status(
                out,
                diagnostics,
                name,
                &format!("%{name}_status"),
                "bounds_ok",
                span,
                false,
            );
        }
        return;
    }
    let length = match actual {
        BorrowedTy::Exact(AggregateTy::FixedArray(array)) => array.length().to_string(),
        BorrowedTy::ScalarSlice(_) | BorrowedTy::RecordSlice(_) => {
            index_length(out, f, &format!("{name}_extent"), declaration.authority)
        }
        _ => unreachable!("checked byte range"),
    };
    writeln!(out, "  %{name}_start_ok = icmp sge i32 {start}, 0\n  %{name}_ordered = icmp sle i32 {start}, {end}\n  %{name}_end_ok = icmp sle i32 {end}, {length}\n  %{name}_prefix_ok = and i1 %{name}_start_ok, %{name}_ordered\n  %{name}_range_ok = and i1 %{name}_prefix_ok, %{name}_end_ok\n  br i1 %{name}_range_ok, label %{name}_bounds_ok, label %{name}_bounds_error\n{name}_bounds_error:").unwrap();
    emit_failure(out, diagnostics, FailureKind::Bounds, span);
    let stride = match actual {
        BorrowedTy::RecordSlice(record) => storage
            .execution()
            .witness()
            .declarations()
            .record_packed_bytes(record)
            .expect("checked record slice stride"),
        _ => element_stride(actual.element().expect("checked scalar range element")),
    };
    if stride == 1 {
        writeln!(out, "{name}_bounds_ok:\n  %{name}_start64 = zext i32 {start} to i64\n  %{name}_pointer = getelementptr i8, ptr {pointer}, i64 %{name}_start64\n  %{name}_range_length = sub i32 {end}, {start}\n  store ptr %{name}_pointer, ptr %r{}, align 8\n  store i32 %{name}_range_length, ptr %ll{}, align 4", storage.loan_slot(loan), loan.0).unwrap();
    } else {
        writeln!(out, "{name}_bounds_ok:\n  %{name}_start64 = zext i32 {start} to i64\n  %{name}_byte_offset = mul i64 %{name}_start64, {stride}\n  %{name}_pointer = getelementptr i8, ptr {pointer}, i64 %{name}_byte_offset\n  %{name}_range_length = sub i32 {end}, {start}\n  store ptr %{name}_pointer, ptr %r{}, align 8\n  store i32 %{name}_range_length, ptr %ll{}, align 4", storage.loan_slot(loan), loan.0).unwrap();
    }
}

fn file_operation<W: PlanWitness>(
    storage: &NativeFunctionStorage<'_, '_, W>,
    name: &str,
    operation: Function,
    diagnostics: &Diagnostics,
    span: Span,
    out: &mut Emission,
) {
    let f = &storage.execution().witness().functions()[storage.id().0];
    if operation == Function::SeekAbsolute {
        let file = base_pointer(
            out,
            f,
            &format!("{name}_file"),
            AccessBase::Parameter(ReferenceParamId(0)),
        );
        let offset = load_operand(
            out,
            f,
            &format!("{name}_offset"),
            Operand {
                local: LocalId(0),
                span,
            },
        );
        let cost = storage
            .execution()
            .reference_delivery_cost(f.id)
            .expect("sealed file seek return");
        let helper = if out.policy.hosted() {
            "__oxid_file_seek_absolute_hosted"
        } else {
            "__oxid_file_seek_absolute"
        };
        writeln!(out, "  %{name}_status = call i32 @{helper}(ptr {file}, i64 {offset}, ptr %fuel, ptr %result, i64 {cost})").unwrap();
        status(
            out,
            diagnostics,
            name,
            &format!("%{name}_status"),
            "file_ok",
            span,
            true,
        );
        return;
    }
    let code = match operation {
        Function::OpenRead => 0,
        Function::Create => 1,
        Function::FileReadSome => 2,
        Function::FileWriteSome => 3,
        Function::SyncAll => 4,
        Function::Close => 5,
        Function::OpenAppend => 6,
        Function::OpenRegularRead => 7,
        Function::CreateNew => 8,
        Function::TryOpenLocked => 9,
        Function::OpenAsync => 10,
        Function::TryReadSome => 11,
        Function::WaitReadable => 12,
        Function::ListenLoopback => 13,
        Function::TryAccept => 14,
        Function::EnableTls => 15,
        Function::SqliteOpen => 16,
        Function::SqliteExecute => 17,
        Function::SqliteQueryI32 => 18,
        Function::SqliteStartExecute => 19,
        Function::SqliteStartQueryI32 => 20,
        Function::SqlitePoll => 21,
        Function::SqliteCancel => 22,
        Function::Spawn => 23,
        Function::TryWait => 24,
        Function::Terminate => 25,
        Function::ConnectIpv4 => 26,
        Function::PollConnect => 27,
        Function::ConnectTlsIpv4 => 28,
        Function::ConnectTlsHost => 29,
        Function::ConnectTlsHostAsync => 30,
        _ => unreachable!("closed file primitive"),
    };
    let opening = matches!(code, 0 | 1 | 6..=10 | 13 | 16 | 23 | 26 | 28..=30);
    let file = if opening {
        "null".to_owned()
    } else {
        base_pointer(
            out,
            f,
            &format!("{name}_file"),
            AccessBase::Parameter(ReferenceParamId(0)),
        )
    };
    let (bytes, length) = if matches!(operation, Function::WaitReadable | Function::ListenLoopback)
    {
        // This operation has no byte loan. The scalar slot carries milliseconds or a port number.
        let timeout = load_operand(
            out,
            f,
            &format!("{name}_timeout"),
            Operand {
                local: LocalId(0),
                span,
            },
        );
        ("null".to_owned(), timeout)
    } else if opening || code < 4 || matches!(code, 11 | 15 | 17..=20) {
        let parameter = ReferenceParamId(usize::from(!opening));
        (
            base_pointer(
                out,
                f,
                &format!("{name}_bytes"),
                AccessBase::Parameter(parameter),
            ),
            index_length(
                out,
                f,
                &format!("{name}_extent"),
                AccessBase::Parameter(parameter),
            ),
        )
    } else {
        ("null".to_owned(), "0".to_owned())
    };
    let cost = storage
        .execution()
        .reference_delivery_cost(f.id)
        .expect("sealed file return");
    let helper = if out.policy.hosted() {
        "__oxid_file_delivery_hosted"
    } else {
        "__oxid_file_delivery"
    };
    writeln!(out, "  %{name}_status = call i32 @{helper}(i32 {code}, ptr {file}, ptr {bytes}, i32 {length}, ptr %fuel, ptr %result, i64 {cost})").unwrap();
    status(
        out,
        diagnostics,
        name,
        &format!("%{name}_status"),
        "file_ok",
        span,
        true,
    );
}
