//! Immutable, witness-bound consumer accounting. This is not a safety witness.
//! Only this module constructs plans; consumers retrieve their witness from it.
use super::{
    storage::*,
    verified::{PlanWitness, VerifiedOwnedProgram},
    *,
};
use std::mem::size_of;

#[path = "native_storage.rs"]
pub(super) mod native_storage;

#[path = "native_vector_layout.rs"]
pub(super) mod native_vector_layout;

#[path = "owned_vector_plan.rs"]
mod owned_vector_accounting;

#[path = "element_loan_plan.rs"]
pub(super) mod element_loan_accounting;

pub(super) const ENUM_VALUE_COST: usize = 3;
pub(super) const MATCH_DISPATCH_COST: usize = 1;

pub(super) const MAX_PLAN_BYTES: usize = 32 * 1024 * 1024;
pub(super) const MAX_FUEL: usize = 1_000_000;
pub(super) const MAX_FRAMES: usize = 1_024;
pub(super) const MAX_SCALAR_SLOTS: usize = 200_000;
pub(super) const MAX_EXPANDED_CELLS: usize = 200_000;
pub(super) const MAX_REFERENCE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AdmissionFailure {
    pub name: &'static str,
    pub span: Option<Span>,
}
impl AdmissionFailure {
    pub fn new(name: &'static str, span: Option<Span>) -> Self {
        Self { name, span }
    }
}
pub(super) fn add(a: usize, b: usize) -> Result<usize, AdmissionFailure> {
    a.checked_add(b)
        .ok_or_else(|| AdmissionFailure::new("owned count overflow", None))
}
pub(super) fn mul(a: usize, b: usize) -> Result<usize, AdmissionFailure> {
    a.checked_mul(b)
        .ok_or_else(|| AdmissionFailure::new("owned count overflow", None))
}
fn align(n: usize, alignment: usize) -> Result<usize, AdmissionFailure> {
    Ok(add(n, alignment - 1)? / alignment * alignment)
}
pub(super) fn reserve<T>(count: usize) -> Result<Vec<T>, AdmissionFailure> {
    #[cfg(test)]
    allocation_test_point()?;
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|_| AdmissionFailure::new("owned allocation", None))?;
    Ok(result)
}
pub(super) fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>, AdmissionFailure> {
    let mut result = reserve(count)?;
    result.resize(count, value);
    Ok(result)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct FrameUsage {
    pub scalar_slots: usize,
    pub arguments: usize,
    pub owners: usize,
    pub owner_cells: usize,
    pub payload_bytes: usize,
    pub references: usize,
    pub loans: usize,
    pub calls: usize,
    pub expanded_cells: usize,
    pub reference_bytes: usize,
    pub native_bytes: usize,
}
impl FrameUsage {
    /// Fuel counts stable logical slots, while admission counts physical metadata.
    /// Checked view sidecars add two 64-bit cells per reference/loan, not language work.
    pub(super) fn activation_fuel_cells(self) -> usize {
        self.expanded_cells - 2 * (self.references + self.loans)
    }
}
#[derive(Debug)]
pub(super) struct CallPlan {
    argument_start: usize,
    owned_start: usize,
    owned_len: usize,
    borrow_start: usize,
    borrow_len: usize,
    owned_width: usize,
}
impl CallPlan {
    pub fn argument_start(&self) -> usize {
        self.argument_start
    }
    pub fn owned_width(&self) -> usize {
        self.owned_width
    }
    pub fn borrowed_count(&self) -> usize {
        self.borrow_len
    }
    pub fn owned_count(&self) -> usize {
        self.owned_len
    }
}
#[derive(Debug)]
pub(super) struct FunctionPlan {
    usage: FrameUsage,
    owner_offsets: Vec<usize>,
    calls: Vec<CallPlan>,
    owned_stages: Vec<OwnerPlaceId>,
    borrowed_loans: Vec<LoanId>,
    element_indices: Vec<Option<Operand>>,
}
impl FunctionPlan {
    pub fn element_index(&self, loan: LoanId) -> Option<Operand> {
        self.element_indices.get(loan.0).copied().flatten()
    }
    pub fn usage(&self) -> FrameUsage {
        self.usage
    }
    pub fn owner_offset(&self, owner: OwnerPlaceId) -> usize {
        self.owner_offsets[owner.0]
    }
    pub fn call(&self, call: CallSiteId) -> &CallPlan {
        &self.calls[call.0]
    }
    pub fn owned_stages(&self, call: CallSiteId) -> &[OwnerPlaceId] {
        let c = self.call(call);
        &self.owned_stages[c.owned_start..c.owned_start + c.owned_len]
    }
    pub fn borrowed_loans(&self, call: CallSiteId) -> &[LoanId] {
        let c = self.call(call);
        &self.borrowed_loans[c.borrow_start..c.borrow_start + c.borrow_len]
    }
}
#[derive(Debug)]
pub(super) struct ExecutionPlan<'a, W: PlanWitness = VerifiedOwnedProgram> {
    witness: &'a W,
    functions: Vec<FunctionPlan>,
    metadata_bytes: u32,
    dynamic_resources: bool,
    wide_scalars: bool,
    integer_extension: u8,
    scalar_mode: u8,
}
const _: () = assert!(
    size_of::<ExecutionPlan<'_>>()
        == size_of::<&VerifiedOwnedProgram>() + size_of::<Vec<FunctionPlan>>() + size_of::<usize>()
);
impl<'a, W: PlanWitness> ExecutionPlan<'a, W> {
    pub(super) fn has_local_record_element_loans(&self) -> bool {
        self.scalar_mode & 4 != 0
    }
    pub(super) fn uses_owned_vectors(&self) -> bool {
        self.witness.uses_owned_vectors()
    }
    pub(super) fn replaces_fields(&self) -> bool {
        self.scalar_mode & 16 != 0
    }
    pub(super) fn uses_checked_copies(&self) -> bool {
        self.integer_extension & 128 != 0
    }
    pub(super) fn uses_record_vectors(&self) -> bool {
        self.scalar_mode & 2 != 0
    }
    pub(super) fn uses_vectors(&self) -> bool {
        self.integer_extension & 32 != 0
    }
    pub(super) fn uses_typed_ranges(&self) -> bool {
        self.integer_extension & 64 != 0
    }
    pub(super) fn uses_enum_record_nesting(&self) -> bool {
        self.integer_extension & 16 != 0
    }
    // An aggregate with several owned fields repeats the same validation,
    // move and release sequence at many source locations. Cache the strategy
    // once so the native inventory and both emission passes always agree.
    pub(super) fn share_resource_transfers(&mut self) {
        if self.uses_dynamic_resources()
            && self.witness.declarations().records().iter().any(|record| {
                record.owned_field_count() >= 2
                    && self
                        .witness
                        .contains_resources(AggregateTy::Record(record.id()))
                        .expect("verified resource containment")
            })
        {
            self.scalar_mode |= 8;
        }
    }
    pub(super) fn has_multi_owner_resources(&self) -> bool {
        self.scalar_mode & 8 != 0
    }
    pub(super) fn uses_wide_scalars(&self) -> bool {
        self.wide_scalars
    }
    pub(super) fn uses_integer_extension(&self) -> bool {
        self.integer_extension & 1 != 0
    }
    pub(super) fn uses_characters(&self) -> bool {
        self.integer_extension & 8 != 0
    }
    pub(super) fn uses_floats(&self) -> bool {
        self.integer_extension & 4 != 0
    }
    pub(super) fn uses_bitwise(&self) -> bool {
        self.integer_extension & 2 != 0
    }
    pub(super) fn uses_quad_scalars(&self) -> bool {
        self.scalar_mode & 1 != 0
    }
    pub(super) fn native_scalar_bytes(&self) -> usize {
        if self.uses_quad_scalars() {
            16
        } else {
            8
        }
    }
    pub(super) fn uses_dynamic_resources(&self) -> bool {
        self.dynamic_resources
    }
    pub fn build(witness: &'a W) -> Result<Self, AdmissionFailure> {
        Self::build_with_limit(witness, MAX_PLAN_BYTES)
    }
    /// Test-only lower admission limit; it never raises the production ceiling
    /// or constructs execution authority independently of the supplied witness.
    #[cfg(test)]
    pub(super) fn build_with_test_limit(
        witness: &'a W,
        limit: usize,
    ) -> Result<Self, AdmissionFailure> {
        Self::build_with_limit(witness, limit.min(MAX_PLAN_BYTES))
    }
    pub fn witness(&self) -> &'a W {
        self.witness
    }
    pub fn function(&self, id: hir::DefId) -> &FunctionPlan {
        &self.functions[id.0]
    }
    pub fn functions(&self) -> &[FunctionPlan] {
        &self.functions
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes as usize
    }
    /// Scratch never extends a language owner's nominal extent. It exists only
    /// in the independently verified canonical input activation.
    pub(super) fn input_scratch_range(
        &self,
        function: hir::DefId,
    ) -> Option<std::ops::Range<usize>> {
        if self.witness.builtin_function() != Some(function) {
            return None;
        }
        let end = self.functions.get(function.0)?.usage.payload_bytes;
        let start = end.checked_sub(builtins::INPUT_SCRATCH_BYTES)?;
        Some(start..end)
    }
    /// Output staging belongs only to its own canonical activation, even when
    /// an input activation is present in the same program. This is physical
    /// scratch, outside the language result owner's nominal extent.
    pub(super) fn output_scratch_range(
        &self,
        function: hir::DefId,
    ) -> Option<std::ops::Range<usize>> {
        if self.witness.builtin_output_function() != Some(function) {
            return None;
        }
        let end = self.functions.get(function.0)?.usage.payload_bytes;
        let start = end.checked_sub(builtins::OUTPUT_SCRATCH_BYTES)?;
        Some(start..end)
    }
    /// The packed record staging area is outside every language owner extent.
    pub(super) fn record_vector_scratch_range(
        &self,
        function: hir::DefId,
    ) -> Option<std::ops::Range<usize>> {
        let f = self.witness.functions().get(function.0)?;
        let length =
            native_vector_layout::record_scratch_bytes(self.witness.declarations(), f).ok()?;
        if length == 0 {
            return None;
        }
        let end = self.functions.get(function.0)?.usage.payload_bytes;
        Some(end.checked_sub(length)?..end)
    }
    pub fn owner_width(&self, f: hir::DefId, o: OwnerPlaceId) -> usize {
        width(self.witness, &self.witness.functions()[f.0], o)
    }
    /// Only the sealed one-block binary primitives may prepay their immediate
    /// return. Ordinary source wrappers keep their ordinary return checks.
    pub(super) fn binary_delivery_cost(&self, function: hir::DefId) -> Option<usize> {
        use crate::frontend::builtin_catalog::experimental::Function;
        Function::BINARY_DELIVERY
            .into_iter()
            .any(|operation| self.witness.experimental_function(operation) == Some(function))
            .then(|| {
                let terminator = self.witness.functions()[function.0].blocks[0]
                    .terminator
                    .as_ref()
                    .expect("sealed binary return");
                self.terminator_cost(function, &terminator.kind)
            })
    }
    pub(super) fn has_binary_delivery(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        Function::BINARY_DELIVERY
            .into_iter()
            .any(|operation| self.witness.experimental_function(operation).is_some())
    }
    pub(super) fn reference_delivery_cost(&self, function: hir::DefId) -> Option<usize> {
        use crate::frontend::builtin_catalog::experimental::Function;
        Function::ALL
            .into_iter()
            .filter(|operation| operation.is_reference_delivery())
            .any(|operation| self.witness.experimental_function(operation) == Some(function))
            .then(|| {
                let term = self.witness.functions()[function.0].blocks[0]
                    .terminator
                    .as_ref()
                    .expect("sealed file return");
                self.terminator_cost(function, &term.kind)
            })
    }
    pub(super) fn has_environment_read(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        self.witness
            .experimental_function(Function::ReadVariable)
            .is_some()
    }
    pub(super) fn has_program_arguments(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        [Function::ArgCount, Function::ArgBytes]
            .into_iter()
            .any(|operation| self.witness.experimental_function(operation).is_some())
    }
    pub(super) fn has_process_delivery(&self) -> bool {
        !self.witness.raw_program().builtins.process().is_empty()
    }
    pub(super) fn has_termination(&self) -> bool {
        self.witness.raw_program().builtins.process().has_signals()
    }
    pub(super) fn has_clock(&self) -> bool {
        use crate::frontend::builtin_catalog::termination::Function;
        self.witness
            .raw_program()
            .builtins
            .process()
            .contains(Function::MonotonicMillis)
    }
    pub(super) fn has_unix_clock(&self) -> bool {
        use crate::frontend::builtin_catalog::termination::Function;
        self.witness
            .raw_program()
            .builtins
            .process()
            .contains(Function::UnixMillis)
    }
    pub(super) fn has_random_u32(&self) -> bool {
        use crate::frontend::builtin_catalog::termination::Function;
        self.witness
            .raw_program()
            .builtins
            .process()
            .contains(Function::RandomU32)
    }
    pub(super) fn has_sleep(&self) -> bool {
        use crate::frontend::builtin_catalog::termination::Function;
        self.witness
            .raw_program()
            .builtins
            .process()
            .contains(Function::SleepMillis)
    }
    pub(super) fn has_termination_wait(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        self.has_termination()
            && self
                .witness
                .experimental_function(Function::WaitForTermination)
                .is_some()
    }
    pub(super) fn has_stdin_wait(&self) -> bool {
        use crate::frontend::builtin_catalog::termination::Function;
        self.witness
            .raw_program()
            .builtins
            .process()
            .contains(Function::WaitStdin)
    }
    pub(super) fn process_delivery_cost(&self, function: hir::DefId) -> Option<usize> {
        if !self.has_process_delivery() {
            return None;
        }
        use crate::frontend::builtin_catalog::termination::Function;
        Function::ALL
            .into_iter()
            .any(|operation| {
                self.witness.experimental_function(operation.operation()) == Some(function)
            })
            .then(|| {
                let term = self.witness.functions()[function.0].blocks[0]
                    .terminator
                    .as_ref()
                    .expect("sealed process return");
                self.terminator_cost(function, &term.kind)
            })
    }
    pub(super) fn has_file_delivery(&self) -> bool {
        self.witness.has_file_delivery()
    }
    pub(super) fn has_regular_file_open(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        self.witness
            .experimental_function(Function::OpenRegularRead)
            .is_some()
            || self
                .witness
                .experimental_function(Function::TryOpenLocked)
                .is_some()
            || self
                .witness
                .experimental_function(Function::OpenAsync)
                .is_some()
    }
    pub(super) fn has_tcp(&self) -> bool {
        use crate::frontend::builtin_catalog::experimental::Function;
        self.witness
            .experimental_function(Function::ListenLoopback)
            .is_some()
            || self
                .witness
                .experimental_function(Function::ConnectTlsHost)
                .is_some()
            || self
                .witness
                .experimental_function(Function::ConnectTlsHostAsync)
                .is_some()
            || self
                .witness
                .experimental_function(Function::ConnectTlsIpv4)
                .is_some()
            || self
                .witness
                .experimental_function(Function::ConnectIpv4)
                .is_some()
            || self
                .witness
                .experimental_function(Function::PollConnect)
                .is_some()
            || self
                .witness
                .experimental_function(Function::TryAccept)
                .is_some()
            || self
                .witness
                .experimental_function(Function::EnableTls)
                .is_some()
    }
    pub(super) fn has_file_wait(&self) -> bool {
        self.witness
            .experimental_function(
                crate::frontend::builtin_catalog::experimental::Function::WaitReadable,
            )
            .is_some()
    }
    pub(super) fn has_file_seek(&self) -> bool {
        self.witness
            .experimental_function(
                crate::frontend::builtin_catalog::experimental::Function::SeekAbsolute,
            )
            .is_some()
    }

    /// The exact canonical new-domain primitive prepays its statement and
    /// immediate ordinary return as one delivery transaction. Consumers must
    /// admit the original fuel/source/value/output ranges before debiting it.
    pub(super) fn owned_vector_delivery_cost(
        &self,
        function: hir::DefId,
        operation: crate::frontend::builtin_catalog::owned_vector::Function,
    ) -> Option<usize> {
        if self.witness.owned_vector_operation(function) != Some(operation) {
            return None;
        }
        let f = self.witness.functions().get(function.0)?;
        let terminator = f.blocks.first()?.terminator.as_ref()?;
        // The independent canonical checker and shared shape proof guarantee
        // this primitive's one-block immediate return and finite checked cost.
        Some(4 + self.terminator_cost(function, &terminator.kind))
    }
    pub fn statement_cost(&self, f: hir::DefId, instruction: &OwnedInstruction) -> usize {
        // Build preflights every cost with checked arithmetic before this read-only fast path.
        match instruction {
            // The consumer charges the validated capacity and each I/O attempt.
            OwnedInstruction::Vector { operation, .. }
                if operation.record_id().is_some()
                    && matches!(
                        operation.operation(),
                        crate::frontend::builtin_catalog::vector::Operation::TryPush
                            | crate::frontend::builtin_catalog::vector::Operation::TryResize
                    ) =>
            {
                4 + (2 * MAX_CONTAINMENT_DEPTH + 3)
                    * self
                        .witness
                        .aggregate_width(AggregateTy::Record(
                            operation.record_id().expect("checked record key"),
                        ))
                        .expect("checked Copy record")
            }
            OwnedInstruction::Experimental { .. }
            | OwnedInstruction::Vector { .. }
            | OwnedInstruction::OwnedVector { .. } => 4,
            OwnedInstruction::ReadStdin { .. } | OwnedInstruction::WriteStdout { .. } => 0,
            OwnedInstruction::ConstructEnum { .. } | OwnedInstruction::ConsumeVariant { .. } => {
                ENUM_VALUE_COST
            }
            OwnedInstruction::ConstructOwnedEnum { destination, .. } => {
                1 + self.owner_width(f, *destination)
            }
            OwnedInstruction::ConsumeOwnedVariant { match_id, .. } => {
                1 + self.owner_width(f, self.witness.functions()[f.0].matches[match_id.0].source)
            }
            OwnedInstruction::StorageEnd(o) | OwnedInstruction::Discard(o) => {
                1 + self.owner_width(f, *o)
            }
            OwnedInstruction::Construct { destination, .. }
            | OwnedInstruction::ConstructArray { destination, .. }
            | OwnedInstruction::ConstructComposite { destination, .. } => {
                1 + self.owner_width(f, *destination)
            }
            OwnedInstruction::CopyInitialize { destination, .. }
            | OwnedInstruction::CopyFieldInitialize { destination, .. }
            | OwnedInstruction::MoveFieldInitialize { destination, .. }
            | OwnedInstruction::CopyFieldWrite {
                source: destination,
                ..
            } => 1 + 2 * self.owner_width(f, *destination),
            OwnedInstruction::CopyIndexWrite { source, .. } => {
                1 + (2 * MAX_CONTAINMENT_DEPTH + 3) * self.owner_width(f, *source)
            }
            OwnedInstruction::CopyIndexInitialize { destination, .. } => {
                1 + (2 * MAX_CONTAINMENT_DEPTH + 3) * self.owner_width(f, *destination)
            }
            OwnedInstruction::MoveInitialize { source, .. }
            | OwnedInstruction::PrepareOwned { source, .. } => 1 + self.owner_width(f, *source),
            OwnedInstruction::DestructureRecord { source, fields } => {
                1 + 2 * self.owner_width(f, *source) + fields.len()
            }
            OwnedInstruction::Replace { source, .. }
            | OwnedInstruction::ReplaceField { source, .. } => 1 + 2 * self.owner_width(f, *source),
            OwnedInstruction::OpenCall(c) => 1 + self.function(f).call(*c).owned_len,
            _ => 1,
        }
    }
    pub fn terminator_cost(&self, f: hir::DefId, terminator: &OwnedTerminatorKind) -> usize {
        let function = &self.witness.functions()[f.0];
        let usage = self.function(f).usage;
        match terminator {
            OwnedTerminatorKind::MatchDispatch { .. } => MATCH_DISPATCH_COST,
            OwnedTerminatorKind::Invoke { call, .. } => {
                let descriptor = &function.calls[call.0];
                let c = self.function(f).call(*call);
                1 + descriptor.arguments.len()
                    + self
                        .function(descriptor.target)
                        .usage
                        .activation_fuel_cells()
                    + c.owned_width
                    + c.borrow_len * c.borrow_len.saturating_sub(1) / 2
            }
            OwnedTerminatorKind::ReturnScalar(_) | OwnedTerminatorKind::ReturnOwned(_) => {
                1 + usage.owner_cells
                    + usage.loans
                    + usage.calls
                    + usage.references
                    + match terminator {
                        OwnedTerminatorKind::ReturnOwned(o) => self.owner_width(f, *o),
                        _ => 0,
                    }
            }
            _ => 1,
        }
    }
    fn build_with_limit(witness: &'a W, limit: usize) -> Result<Self, AdmissionFailure> {
        Self::build_with_budgets(witness, limit, budget::Limits::DEFAULT.work)
    }

    #[cfg(test)]
    pub(super) fn build_with_test_budgets(
        witness: &'a W,
        metadata: usize,
        work: usize,
    ) -> Result<Self, AdmissionFailure> {
        Self::build_with_budgets(witness, metadata, work)
    }

    #[cfg(test)]
    pub(super) fn compiler_work_request(witness: &W) -> Result<usize, AdmissionFailure> {
        let legacy_plan_work =
            owned_vector_accounting::requested(witness, budget::Limits::DEFAULT.work)?
                .map_or(witness.usage().work, |request| request.work);
        add(
            legacy_plan_work,
            element_loan_accounting::additional_work(witness.functions())?,
        )
    }

    fn build_with_budgets(
        witness: &'a W,
        limit: usize,
        work_limit: usize,
    ) -> Result<Self, AdmissionFailure> {
        let extension = owned_vector_accounting::requested(witness, work_limit)?;
        let functions = witness.functions();
        element_loan_accounting::admit_work(
            functions,
            extension.map_or(witness.usage().work, |request| request.work),
            work_limit,
        )?;
        let wide_type = |ty: hir::Ty| {
            ty == hir::Ty::Char
                || ty == hir::Ty::I64
                || ty.floating()
                || ty.extended_integer().is_some()
        };
        let wide_scalars = functions.iter().any(|function| {
            matches!(function.result, ValueTy::Scalar(ty) if wide_type(ty))
                || function.locals.iter().any(|local| wide_type(local.ty))
                || function.places.iter().any(|place| wide_type(place.ty))
        });
        let quad_scalars = functions.iter().any(|function| {
            matches!(function.result, ValueTy::Scalar(ty) if ty.quad_integer())
                || function.locals.iter().any(|local| local.ty.quad_integer())
                || function.places.iter().any(|place| place.ty.quad_integer())
                || function.owners.iter().any(|owner| matches!(owner.aggregate(), AggregateTy::FixedArray(array) if array.element().quad_integer()))
        }) || witness.declarations().records().iter().any(|record| record.layout().align() == 16)
           || witness.declarations().enums().enums().iter().any(|enumeration| enumeration.layout().align() == 16);
        let integer_extension = functions.iter().any(|function| {
            matches!(function.result, ValueTy::Scalar(ty) if ty.extended_integer().is_some())
                || function
                    .locals
                    .iter()
                    .any(|local| local.ty.extended_integer().is_some())
                || function
                    .places
                    .iter()
                    .any(|place| place.ty.extended_integer().is_some())
                || function
                    .blocks
                    .iter()
                    .flat_map(|block| &block.statements)
                    .any(|statement| {
                        matches!(
                            statement.kind,
                            OwnedInstruction::Scalar(Statement::Assign(Assign {
                                value: Rvalue::Integer { .. }
                                    | Rvalue::Integer128 { .. }
                                    | Rvalue::CheckedInteger { .. }
                                    | Rvalue::CheckedNegateInteger { .. }
                                    | Rvalue::CheckedIntegerCast { .. },
                                ..
                            }))
                        )
                    })
        });
        let characters = functions.iter().any(|f| {
            f.result == ValueTy::Scalar(hir::Ty::Char)
                || f.locals.iter().any(|l| l.ty == hir::Ty::Char)
                || f.places.iter().any(|p| p.ty == hir::Ty::Char)
        });
        let floats = functions.iter().any(|f| {
            matches!(f.result, ValueTy::Scalar(ty) if ty.floating())
                || f.locals.iter().any(|l| l.ty.floating())
                || f.places.iter().any(|p| p.ty.floating())
        });
        let bitwise = functions
            .iter()
            .flat_map(|f| &f.blocks)
            .flat_map(|b| &b.statements)
            .any(|s| {
                matches!(
                    s.kind,
                    OwnedInstruction::Scalar(Statement::Assign(Assign {
                        value: Rvalue::Bitwise { .. } | Rvalue::BitNot { .. },
                        ..
                    }))
                )
            });
        let scalar_bytes = if quad_scalars {
            size_of::<Option<RuntimeValue>>()
        } else if wide_scalars {
            size_of::<Option<RuntimeScalar>>()
        } else {
            size_of::<Option<Scalar>>()
        };
        let record_vectors = witness.declarations().has_record_vector_declarations()
            || functions.iter().any(|f| {
                f.owners
                    .iter()
                    .any(|owner| matches!(owner.aggregate(), AggregateTy::RecordVector(_)))
                    || f.references.iter().any(|reference| {
                        matches!(
                            reference.referent(),
                            BorrowedTy::RecordSlice(_)
                                | BorrowedTy::Exact(AggregateTy::RecordVector(_))
                        )
                    })
                    || f.loans.iter().any(|loan| {
                        matches!(
                            loan.referent(),
                            BorrowedTy::RecordSlice(_)
                                | BorrowedTy::Exact(AggregateTy::RecordVector(_))
                        )
                    })
            });
        let vectors = record_vectors
            || witness.declarations().has_vector_declarations()
            || functions.iter().any(|f| {
                f.owners.iter().any(|o| {
                    matches!(
                        o.aggregate(),
                        AggregateTy::Vector(_) | AggregateTy::RecordVector(_)
                    )
                }) || f.references.iter().any(|r| {
                    matches!(
                        r.referent(),
                        BorrowedTy::Exact(AggregateTy::Vector(_) | AggregateTy::RecordVector(_))
                    )
                }) || f.loans.iter().any(|l| {
                    matches!(
                        l.referent(),
                        BorrowedTy::Exact(AggregateTy::Vector(_) | AggregateTy::RecordVector(_))
                    )
                }) || f
                    .blocks
                    .iter()
                    .flat_map(|b| &b.statements)
                    .any(|s| matches!(s.kind, OwnedInstruction::Vector { .. }))
            });
        let typed_ranges = functions.iter().any(|f| {
            f.blocks
                .iter()
                .flat_map(|b| &b.statements)
                .any(|s| match s.kind {
                    OwnedInstruction::PrepareBorrowRange { loan, .. }
                    | OwnedInstruction::AcquireLocalRange { loan, .. } => {
                        matches!(f.loans[loan.0].referent(),
                            BorrowedTy::ScalarSlice(ty) if ty != hir::Ty::U8)
                    }
                    _ => false,
                })
        });
        let mut dynamic_resources = witness.uses_owned_vectors()
            || vectors
            || witness.has_experimental_operations()
            || witness.declarations().has_resource_declarations();
        let mut metadata_bytes = add(
            extension.map_or(0, |request| request.metadata_bytes),
            mul(functions.len(), size_of::<FunctionPlan>())?,
        )?;
        metadata_bytes = add(
            metadata_bytes,
            super::termination_queries::plan_bytes::<W>(),
        )?;
        metadata_bytes = add(
            metadata_bytes,
            element_loan_accounting::builder_control_bytes(),
        )?;
        let mut largest_frame = 0;
        // Complete ALL metadata-length and activation-cost preflights before any allocation.
        for f in functions {
            metadata_bytes = add(
                metadata_bytes,
                mul(
                    element_loan_accounting::requested_len(f),
                    size_of::<Option<Operand>>(),
                )?,
            )?;
            dynamic_resources |= f.references.iter().any(|reference| {
                matches!(
                    reference.referent(),
                    BorrowedTy::Exact(
                        AggregateTy::ByteBuf
                            | AggregateTy::File
                            | AggregateTy::Vector(_)
                            | AggregateTy::RecordVector(_)
                    )
                )
            });
            metadata_bytes = add(metadata_bytes, mul(f.owners.len(), size_of::<usize>())?)?;
            metadata_bytes = add(metadata_bytes, mul(f.calls.len(), size_of::<CallPlan>())?)?;
            for c in &f.calls {
                for arg in &c.arguments {
                    metadata_bytes = add(
                        metadata_bytes,
                        match arg {
                            ArgumentSlot::Owned(_) => size_of::<OwnerPlaceId>(),
                            ArgumentSlot::Borrow(_) => size_of::<LoanId>(),
                            ArgumentSlot::Scalar => 0,
                        },
                    )?;
                }
            }
            largest_frame = largest_frame.max(usage(witness, f, scalar_bytes)?.expanded_cells);
        }
        // Conservative maxima preflight all operation-cost additions before reservation.
        for f in functions {
            let u = usage(witness, f, scalar_bytes)?;
            let return_upper = add(
                add(add(add(1, mul(2, u.owner_cells)?)?, u.loans)?, u.calls)?,
                u.references,
            )?;
            if witness.owned_vector_operation(f.id).is_some() {
                add(return_upper, 4)?;
            }
            for c in &f.calls {
                let n = c.arguments.len();
                add(
                    add(add(add(1, n)?, largest_frame)?, u.owner_cells)?,
                    mul(n, n.saturating_sub(1))? / 2,
                )?;
            }
        }
        if metadata_bytes > limit.min(MAX_PLAN_BYTES) {
            return Err(AdmissionFailure::new("owned plan bytes", None));
        }
        let mut plans = reserve(functions.len())?;
        owned_vector_accounting::admit_capacity::<FunctionPlan>(
            true,
            &mut metadata_bytes,
            plans.capacity(),
            functions.len(),
            limit,
        )?;
        for f in functions {
            let element_indices = element_loan_accounting::build(f, &mut metadata_bytes, limit)?;
            let current_usage = usage(witness, f, scalar_bytes)?;
            let mut owner_offsets = reserve(f.owners.len())?;
            owned_vector_accounting::admit_capacity::<usize>(
                extension.is_some(),
                &mut metadata_bytes,
                owner_offsets.capacity(),
                f.owners.len(),
                limit,
            )?;
            let mut next = 0;
            for owner in &f.owners {
                dynamic_resources |= matches!(
                    owner.aggregate(),
                    AggregateTy::ByteBuf
                        | AggregateTy::File
                        | AggregateTy::Vector(_)
                        | AggregateTy::RecordVector(_)
                );
                let layout = witness
                    .aggregate_layout(owner.aggregate())
                    .expect("verified record");
                next = align(next, layout.align())?;
                owner_offsets.push(next);
                next = add(next, layout.size())?;
            }
            let owned_count = f
                .calls
                .iter()
                .flat_map(|c| &c.arguments)
                .filter(|a| matches!(a, ArgumentSlot::Owned(_)))
                .count();
            let borrow_count = f
                .calls
                .iter()
                .flat_map(|c| &c.arguments)
                .filter(|a| matches!(a, ArgumentSlot::Borrow(_)))
                .count();
            let mut calls = reserve(f.calls.len())?;
            owned_vector_accounting::admit_capacity::<CallPlan>(
                extension.is_some(),
                &mut metadata_bytes,
                calls.capacity(),
                f.calls.len(),
                limit,
            )?;
            let mut owned_stages = reserve(owned_count)?;
            owned_vector_accounting::admit_capacity::<OwnerPlaceId>(
                extension.is_some(),
                &mut metadata_bytes,
                owned_stages.capacity(),
                owned_count,
                limit,
            )?;
            let mut borrowed_loans = reserve(borrow_count)?;
            owned_vector_accounting::admit_capacity::<LoanId>(
                extension.is_some(),
                &mut metadata_bytes,
                borrowed_loans.capacity(),
                borrow_count,
                limit,
            )?;
            let mut argument_start = 0;
            for c in &f.calls {
                let (owned_start, borrow_start) = (owned_stages.len(), borrowed_loans.len());
                let mut owned_width = 0;
                for a in &c.arguments {
                    match a {
                        ArgumentSlot::Owned(o) => {
                            owned_stages.push(*o);
                            owned_width = add(owned_width, width(witness, f, *o))?;
                        }
                        ArgumentSlot::Borrow(l) => borrowed_loans.push(*l),
                        ArgumentSlot::Scalar => {}
                    }
                }
                calls.push(CallPlan {
                    argument_start,
                    owned_start,
                    owned_len: owned_stages.len() - owned_start,
                    borrow_start,
                    borrow_len: borrowed_loans.len() - borrow_start,
                    owned_width,
                });
                argument_start = add(argument_start, c.arguments.len())?;
            }
            plans.push(FunctionPlan {
                usage: current_usage,
                owner_offsets,
                calls,
                owned_stages,
                borrowed_loans,
                element_indices,
            });
        }
        let mut result = Self {
            witness,
            functions: plans,
            // The independently checked production ceiling is 32 MiB. Packing
            // this total and the cached policy keeps the original facade size.
            metadata_bytes: u32::try_from(metadata_bytes)
                .map_err(|_| AdmissionFailure::new("owned plan bytes", None))?,
            dynamic_resources,
            wide_scalars,
            integer_extension: u8::from(integer_extension)
                | (u8::from(bitwise) << 1)
                | (u8::from(floats) << 2)
                | (u8::from(characters) << 3)
                | (u8::from(
                    witness
                        .declarations()
                        .records()
                        .iter()
                        .any(|record| record.has_enum_record_nesting()),
                ) << 4)
                | (u8::from(vectors) << 5)
                | (u8::from(typed_ranges) << 6),
            scalar_mode: u8::from(quad_scalars) | (u8::from(record_vectors) << 1),
        };
        // Sum the maximal components, rather than trusting an unchecked cost expression.
        for f in functions {
            let u = result.function(f.id).usage;
            add(
                add(add(add(1, u.owner_cells)?, u.loans)?, u.calls)?,
                u.references,
            )?;
            for owner in 0..f.owners.len() {
                add(
                    4,
                    mul(
                        2 * MAX_CONTAINMENT_DEPTH + 3,
                        result.owner_width(f.id, OwnerPlaceId(owner)),
                    )?,
                )?;
            }
            for statement in f.blocks.iter().flat_map(|block| &block.statements) {
                // The existing complete operation-cost walk also derives the
                // final closed policy bit. No second discovery scan or carrier.
                if matches!(
                    statement.kind,
                    OwnedInstruction::CopyInitialize { .. }
                        | OwnedInstruction::CopyFieldInitialize { .. }
                        | OwnedInstruction::CopyFieldWrite { .. }
                ) {
                    result.integer_extension |= 128;
                }
                if matches!(
                    statement.kind,
                    OwnedInstruction::AcquireLocalElementBorrow { .. }
                ) {
                    result.scalar_mode |= 4;
                }
                if matches!(
                    statement.kind,
                    OwnedInstruction::ReplaceField { .. }
                        | OwnedInstruction::MoveFieldInitialize { .. }
                ) {
                    result.scalar_mode |= 16;
                }
                if let OwnedInstruction::DestructureRecord { source, fields } = &statement.kind {
                    add(
                        add(1, mul(2, result.owner_width(f.id, *source))?)?,
                        fields.len(),
                    )?;
                }
            }
            for c in &f.calls {
                let mut cost = add(1, c.arguments.len())?;
                cost = add(
                    cost,
                    result.function(c.target).usage.activation_fuel_cells(),
                )?;
                let mut borrows: usize = 0;
                for a in &c.arguments {
                    match a {
                        ArgumentSlot::Owned(o) => cost = add(cost, width(witness, f, *o))?,
                        ArgumentSlot::Borrow(_) => borrows = add(borrows, 1)?,
                        _ => {}
                    }
                }
                add(cost, mul(borrows, borrows.saturating_sub(1))? / 2)?;
            }
        }
        Ok(result)
    }
}
fn width<W: PlanWitness>(witness: &W, f: &RawOwnedFunction, o: OwnerPlaceId) -> usize {
    witness
        .aggregate_width(f.owners[o.0].aggregate())
        .expect("verified record")
}
fn usage<W: PlanWitness>(
    witness: &W,
    f: &RawOwnedFunction,
    scalar_bytes: usize,
) -> Result<FrameUsage, AdmissionFailure> {
    let mut scratch_bytes = 0;
    if witness.builtin_function() == Some(f.id) {
        scratch_bytes = add(scratch_bytes, builtins::INPUT_SCRATCH_BYTES)?;
    }
    if witness.builtin_output_function() == Some(f.id) {
        scratch_bytes = add(scratch_bytes, builtins::OUTPUT_SCRATCH_BYTES)?;
    }
    frame_usage(witness, f, scratch_bytes, scalar_bytes)
}

/// Physical accounting over declarations established by the plan's witness.
fn frame_usage<W: PlanWitness>(
    witness: &W,
    f: &RawOwnedFunction,
    scratch_bytes: usize,
    scalar_bytes: usize,
) -> Result<FrameUsage, AdmissionFailure> {
    let mut u = FrameUsage {
        scalar_slots: add(f.locals.len(), f.places.len())?,
        owners: f.owners.len(),
        references: f.references.len(),
        loans: f.loans.len(),
        calls: f.calls.len(),
        ..FrameUsage::default()
    };
    for c in &f.calls {
        u.arguments = add(u.arguments, c.arguments.len())?;
    }
    for owner in &f.owners {
        let layout = witness
            .aggregate_layout(owner.aggregate())
            .expect("verified record");
        u.owner_cells = add(
            u.owner_cells,
            witness
                .aggregate_width(owner.aggregate())
                .expect("verified record"),
        )?;
        u.payload_bytes = add(align(u.payload_bytes, layout.align())?, layout.size())?;
    }
    u.payload_bytes = add(u.payload_bytes, scratch_bytes)?;
    u.payload_bytes = add(
        u.payload_bytes,
        native_vector_layout::record_scratch_bytes(witness.declarations(), f)?,
    )?;
    u.expanded_cells = add(add(u.scalar_slots, u.arguments)?, u.owner_cells)?;
    u.reference_bytes = add(
        mul(add(u.scalar_slots, u.arguments)?, scalar_bytes)?,
        u.payload_bytes,
    )?;
    for (count, cells, bytes) in [
        (u.owners, 4, size_of::<OwnerRuntime>()),
        (u.references, 10, size_of::<ReferenceHandle>()),
        (u.loans, 14, size_of::<LoanRuntime>()),
        (u.calls, 2, size_of::<CallRuntime>()),
    ] {
        u.expanded_cells = add(u.expanded_cells, mul(count, cells)?)?;
        u.reference_bytes = add(u.reference_bytes, mul(count, bytes)?)?;
    }
    u.native_bytes = add(
        add(
            mul(
                add(u.scalar_slots, u.arguments)?,
                if scalar_bytes == size_of::<Option<RuntimeValue>>() {
                    16
                } else {
                    8
                },
            )?,
            mul(add(u.references, u.loans)?, 8)?,
        )?,
        align(u.payload_bytes, native_owner_alignment_for(witness, f))?,
    )?;
    // Slice descriptors add native-only i32 length slots. The reference consumer
    // derives length from validated whole-owner provenance and stores no sidecar.
    let slice_references = f
        .references
        .iter()
        .filter(|r| {
            matches!(
                r.referent(),
                BorrowedTy::ScalarSlice(_) | BorrowedTy::RecordSlice(_)
            )
        })
        .count();
    let slice_loans = f
        .loans
        .iter()
        .filter(|l| {
            matches!(
                l.referent(),
                BorrowedTy::ScalarSlice(_) | BorrowedTy::RecordSlice(_)
            )
        })
        .count();
    u.native_bytes = add(u.native_bytes, mul(add(slice_references, slice_loans)?, 4)?)?;
    if scalar_bytes == size_of::<Option<RuntimeValue>>() {
        u.native_bytes = add(u.native_bytes, 32)?;
    }
    u.native_bytes = add(
        u.native_bytes,
        native_vector_layout::frame_bytes_with_witness(witness, f)?,
    )?;
    Ok(u)
}

pub(super) fn native_owner_alignment(declarations: &Declarations, f: &RawOwnedFunction) -> usize {
    owner_alignment(f, |aggregate| declarations.aggregate_layout(aggregate))
}

pub(super) fn native_owner_alignment_for<W: PlanWitness>(
    witness: &W,
    f: &RawOwnedFunction,
) -> usize {
    owner_alignment(f, |aggregate| witness.aggregate_layout(aggregate))
}

fn owner_alignment(
    f: &RawOwnedFunction,
    layout: impl Fn(AggregateTy) -> Result<Layout, DeclarationError>,
) -> usize {
    f.owners
        .iter()
        .map(|owner| {
            layout(owner.aggregate())
                .expect("verified owner layout")
                .align()
        })
        .max()
        .unwrap_or(4)
        .max(4)
}

pub(super) fn instruction_span(statement: &OwnedStatement) -> Span {
    match &statement.kind {
        OwnedInstruction::Scalar(s) => s.span(),
        OwnedInstruction::CopyIndexInitialize { .. }
        | OwnedInstruction::CopyIndexWrite { .. }
        | OwnedInstruction::ReadIndex { .. }
        | OwnedInstruction::WriteIndex { .. }
        | OwnedInstruction::ArrayLength { .. } => statement.primary_span(),
        _ => statement.span,
    }
}

#[cfg(test)]
thread_local! { static ALLOCATION_FAILURE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
fn allocation_test_point() -> Result<(), AdmissionFailure> {
    ALLOCATION_FAILURE.with(|p| match p.get() {
        Some(0) => Err(AdmissionFailure::new(
            "injected owned allocation failure",
            None,
        )),
        Some(n) => {
            p.set(Some(n - 1));
            Ok(())
        }
        None => Ok(()),
    })
}
#[cfg(test)]
pub(super) fn fail_allocation_after<T>(count: usize, action: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ALLOCATION_FAILURE.with(|p| p.set(None));
        }
    }
    ALLOCATION_FAILURE.with(|p| p.set(Some(count)));
    let _reset = Reset;
    action()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aggregate_seam_retains_raw_and_runtime_representation() {
        macro_rules! sizes { ($($ty:ty => $bytes:expr),* $(,)?) => { $(
            println!("layout {} {}", stringify!($ty), size_of::<$ty>());
            #[cfg(target_pointer_width = "64")]
            assert_eq!(size_of::<$ty>(), $bytes, "{} accounting changed", stringify!($ty));
        )* }; }
        sizes!(
            AggregateSlot => 8,
            AggregateTy => 16,
            ValueTy => 16,
            Option<ValueTy> => 16,
            ParameterTy => 24,
            Option<ParameterTy> => 24,
            RawOwnedProgram => 56 + size_of::<Vec<RawEnumDecl>>()
                + super::super::enum_admission_tests::VECTOR_RAW_HEADER_GROWTH,
            RawOwnedFunction => 248 + size_of::<Vec<MatchDecl>>(),
            MatchDecl => 56,
            MatchArm => 32,
            shape::MatchBlockRole => 24,
            OwnerDecl => 56,
            ReferenceDecl => 48,
            LoanDecl => 104,
            CallDecl => 96,
            OwnedInstruction => 128,
            OwnedStatement => 208,
            OwnedBlock => 328,
            Operand => 32,
            ParameterBinding => 16,
            FunctionPlan => 208,
            CallPlan => 48,
            FrameUsage => 88,
            OwnerRuntime => 32,
            ReferenceHandle => 80,
            LoanRuntime => 112,
            CallRuntime => 16,
            flow::DenialContext => 136,
            flow::DenialFacts => 136,
            flow::OwnerSubject => 64,
            flow::DeniedSubject => 64,
            OwnedFailure => 240
        );
    }
    #[test]
    fn checked_arithmetic_and_plan_preflight_precede_allocation() {
        assert!(add(usize::MAX, 1).is_err());
        assert!(mul(usize::MAX, 2).is_err());
        assert!(align(usize::MAX, 4).is_err());
        let (sources, raw, _) = super::super::consumer_fixtures::empty_record();
        let witness = verified::verify_owned(raw, &sources).unwrap();
        let bytes = ExecutionPlan::build(&witness).unwrap().metadata_bytes();
        assert!(ExecutionPlan::build_with_limit(&witness, bytes).is_ok());
        let failure =
            fail_allocation_after(0, || ExecutionPlan::build_with_limit(&witness, bytes - 1))
                .unwrap_err();
        assert_eq!(failure.name, "owned plan bytes");
        let mut failures = 0;
        loop {
            match fail_allocation_after(failures, || ExecutionPlan::build(&witness)) {
                Ok(_) => break,
                Err(e) => assert_eq!(e.name, "injected owned allocation failure"),
            }
            failures += 1;
        }
        assert_eq!(failures, 5); // function plans + four per-function arrays
    }
}
