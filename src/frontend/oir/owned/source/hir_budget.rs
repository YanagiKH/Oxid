//! C3a affected-HIR sizing. This is not source admission authority.
//!
//! Fresh paid source typing and private observations consume this plan through
//! separate provenance guards. It accounts complete known carriers, cumulative
//! scratch and Option-to-final coexistence. New allocation paths must be priced
//! before they become reachable. There is no retained enum table or ledger.
//!
//! AST/text, immutable index payload/query scratch, unchanged record-layout
//! graph scratch, diagnostics, observation logs, raw/consumer plans and machine
//! stack/allocator metadata are separate. This is not a global HIR or RSS cap.
#![allow(dead_code)] // Some named accounting models are measured without construction.

use super::{hir::*, lower, resolve, resolver_storage, type_storage, typeck};
use crate::frontend::{
    ast,
    declaration_index::{DeclarationIndex, WorkMeter},
    diagnostic::Diagnostic,
    owned_diagnostic,
    parser::{MAX_BLOCK_NESTING, MAX_NESTING},
    project::budget::{Allocator, ReserveFailure},
    source::Span,
};
use std::mem::size_of;

#[path = "byte_storage_resources.rs"]
mod byte_storage_resources;

#[cfg(test)]
pub(super) const fn byte_storage_fixed_successor_bytes() -> usize {
    byte_storage_resources::fixed_bytes()
}

#[cfg(test)]
pub(super) const fn byte_string_successor_bytes(functions: usize) -> usize {
    super::byte_string_resources::fixed_bytes()
        + super::byte_string_resources::inherited_fixed_growth()
        + functions * super::byte_string_resources::inherited_function_growth()
}

/// Existing complete index-bearing carriers grow with the File admission word.
/// Production size_of models already pay these bytes; this only explains the
/// migration from immutable predecessor test endpoints, without charging twice.
#[cfg(test)]
pub(super) const fn file_index_successor_bytes() -> usize {
    // Main typed owner (1), fresh observation (1), enum pipeline net (1),
    // source returns (2), typecheck arguments/returns (4), program carriers (3),
    // and source enum facade returns (2).
    (1 + 1 + 1 + 2 + 4 + 3 + 2) * crate::frontend::declaration_index::FILE_ADMISSION_CARRIER_GROWTH
}

#[cfg(test)]
pub(super) const fn file_projection_successor_bytes() -> usize {
    typeck::semantic_carriers::file_projection_successor_bytes()
}

#[cfg(test)]
pub(super) const fn record_vector_projection_successor_bytes() -> usize {
    typeck::semantic_carriers::record_vector_projection_successor_bytes()
}

// Same numeric ceiling, separate from AST/index/raw admission. Future dynamic
// projection capacities spend the remainder of this allowance, not a second cap.
pub(super) const MAX_HIR_BYTES: usize = super::budget::MAX_RAW_BYTES;

/// Sorted borrowed-name row. An active binding's diagnostic origin is
/// already in Binding::span; retaining another active Span would be redundant.
#[derive(Clone, Copy, Debug)]
pub(super) struct ScopeName {
    pub(super) name: Span,
    pub(super) active: Option<BindingId>,
}
/// Measured scope shape for the private resolver-only observation.
type ScopeStorage = resolver_storage::PaidScope;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct HirCounts {
    pub(super) records: usize,
    pub(super) record_fields: usize,
    pub(super) max_record_fields: usize,
    pub(super) functions: usize,
    /// Complete callable signature slots, including the admitted builtin suffix.
    pub(super) signatures: usize,
    pub(super) parameters: usize,
    pub(super) bindings: usize,
    pub(super) expressions: usize,
    pub(super) blocks: usize,
    pub(super) statements: usize,
    pub(super) calls: usize,
    pub(super) call_arguments: usize,
    pub(super) borrow_arguments: usize,
    pub(super) record_literals: usize,
    pub(super) field_initializers: usize,
    pub(super) array_literals: usize,
    pub(super) array_entries: usize,
    pub(super) byte_string_bytes: usize,
    pub(super) matches: usize,
    pub(super) match_arms: usize,
    pub(super) scope_marks: usize,
    pub(super) loop_slots: usize,
    pub(super) resolve_frames: usize,
    pub(super) type_frames: usize,
    pub(super) max_expression_depth: usize,
    pub(super) max_body_depth: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct HirPlan {
    pub(super) counts: HirCounts,
    pub(super) resolved: usize,
    pub(super) typed: usize,
    pub(super) staging: usize,
    pub(super) resolver_scratch: usize,
    pub(super) typeck_scratch: usize,
    pub(super) fixed: usize,
    pub(super) lower_fixed: usize,
    pub(super) total: usize,
}
/// Conservative named-value model, never instantiated as a compiler frame.
/// Count each complete wrapper once: its embedded payload is not another field.
/// Distinct fields cover separate construction/transfer/caller storage without
/// assuming that Rust elides a Copy, a return slot or an Option construction.
struct PlanReturnEnvelope {
    builtin_candidate: bool,
    provenance_return: Result<(), Box<Diagnostic>>,
    // preflight's accumulator and calculate's by-value argument.
    counts: [HirCounts; 2],
    // calculate's Self construction, map's input payload, one caller-retained
    // plan, and with_dynamic's by-value self. These lifetime windows are summed
    // conservatively, not asserted to be an exact simultaneous machine peak.
    plans: [HirPlan; 4],
    calculate_return: Result<HirPlan, Box<Diagnostic>>,
    mapped_option: Option<HirPlan>,
    preflight_return: Result<Option<HirPlan>, Box<Diagnostic>>,
    forwarded_preflight_return: Result<Option<HirPlan>, Box<Diagnostic>>,
}
/// The builtin-only count suffix has a checked import-anchor projection and
/// checked fixed-bank additions, with no synthetic source function/body state.
#[allow(dead_code)]
struct BuiltinPreflightCarriers {
    anchor: Span,
    anchor_return: Result<Span, Box<Diagnostic>>,
    work_return: Result<(), Box<Diagnostic>>,
    increments: [Result<(), Box<Diagnostic>>; 2],
}
#[allow(dead_code)]
struct CandidatePreflightCarriers {
    output_candidate: bool,
    extra: usize,
    extra_return: Result<usize, Box<Diagnostic>>,
    additions: [Result<usize, Box<Diagnostic>>; 3],
}
/// Current source has its own preflight arithmetic roles. The complete
/// production owner/caller banks are already in calculate's fixed charge;
/// builtin identity and association add only their actual extra roles here.
#[allow(dead_code)]
struct ProductionBuiltinPreflightCarriers {
    extra: usize,
    extra_return: Result<usize, Box<Diagnostic>>,
    additions: [Result<usize, Box<Diagnostic>>; 3],
}
pub(super) struct CapacityReturnEnvelope {
    // new's Self construction, one caller ticket, reserve's by-value self and
    // check_observed's nested by-value self. The Result embeds its own payload.
    capacities: [Capacity; 4],
    created: Result<Capacity, Box<Diagnostic>>,
}
struct CursorTemporaries {
    // Insertion's row and Some(row) can coexist with the independently charged
    // destination array. The active cursor is borrowed from that array.
    expression: ExprCursor,
    expression_slot: Option<ExprCursor>,
    expression_child: Option<ast::ExprId>,
    block: BlockCursor,
    block_slot: Option<BlockCursor>,
    block_child: Option<ast::BodyBlockId>,
}
struct ScalarReturnEnvelope {
    // count_function -> count_statement -> count_expression -> visit -> debit
    // is the longest unit-return chain; increment/charge paths are shorter.
    units: [Result<(), Box<Diagnostic>>; 5],
    // Covers add -> admit -> with_dynamic and saved/intermediate arithmetic
    // values in charge/coexist without assuming return-slot reuse. The same
    // saved-scalar bank covers post-child ExprId guard/append temporaries: those
    // arise after recursion returns, not as another pending recursive value.
    sizes: [Result<usize, Box<Diagnostic>>; 3],
    work_conversion: Result<u64, Box<Diagnostic>>,
}
pub(super) struct VectorReturnEnvelope<T> {
    // reserve's owned input header and its complete fallible return carrier;
    // backing capacity is separately charged, not included in this fixed model.
    local: Vec<T>,
    returned: Result<Vec<T>, Box<Diagnostic>>,
}
// The primitive currently has only test callers. Measure every row type in the
// passive plan (plus its actual u64 test instantiation) instead of assuming all
// generic Result<Vec<T>, _> layouts are identical. New uses must extend this set.
pub(super) const VECTOR_RETURN_ENVELOPE_BYTES: usize = {
    let mut largest = 0;
    macro_rules! measure_carriers {
        ($($ty:ty),* $(,)?) => { $(
            let bytes = size_of::<VectorReturnEnvelope<$ty>>();
            if bytes > largest { largest = bytes; }
        )* };
    }
    measure_carriers!(
        u8,
        Record,
        Field,
        FieldId,
        Signature,
        Function,
        ParameterTy,
        Binding,
        Expr,
        BodyBlock,
        Stmt,
        Argument,
        FieldInit,
        ExprId,
        MatchArm,
        typeck::TypedBody,
        ValueTy,
        Option<Projection>,
        typeck::FlowSummary,
        Vec<Option<Projection>>,
        typeck::BorrowProjection,
        Option<ValueTy>,
        Option<ParameterTy>,
        Option<typeck::FlowSummary>,
        ScopeName,
        usize,
        LoopId,
        resolve::ResolveFrame,
        typeck::TypeFrame,
        (ParameterTy, Span),
        bool,
        u64,
    );
    largest
};

fn failure(message: &'static str, at: Span) -> Box<Diagnostic> {
    owned_diagnostic::diagnostic("E0400", "resolve", format_args!("{message}"), Some(at))
}
fn invalid(at: Span) -> Box<Diagnostic> {
    owned_diagnostic::diagnostic(
        "E0500",
        "resolve",
        format_args!("invalid source structure for HIR preflight"),
        Some(at),
    )
}
fn add(left: usize, right: usize, at: Span) -> Result<usize, Box<Diagnostic>> {
    left.checked_add(right)
        .ok_or_else(|| failure("affected HIR size overflow", at))
}
fn mul(left: usize, right: usize, at: Span) -> Result<usize, Box<Diagnostic>> {
    left.checked_mul(right)
        .ok_or_else(|| failure("affected HIR size overflow", at))
}
fn increment(value: &mut usize, amount: usize, at: Span) -> Result<(), Box<Diagnostic>> {
    *value = add(*value, amount, at)?;
    Ok(())
}
fn charge<T>(bytes: &mut usize, slots: usize, at: Span) -> Result<(), Box<Diagnostic>> {
    increment(bytes, mul(slots, size_of::<T>(), at)?, at)
}
fn visit(work: &WorkMeter, amount: usize, at: Span) -> Result<(), Box<Diagnostic>> {
    let amount = u64::try_from(amount).map_err(|_| failure("affected HIR work overflow", at))?;
    work.debit(amount, at, "affected HIR preflight")
}
fn admit(total: usize, extra: usize, limit: usize, at: Span) -> Result<usize, Box<Diagnostic>> {
    let total = add(total, extra, at)?;
    if total <= limit.min(MAX_HIR_BYTES) {
        Ok(total)
    } else {
        Err(failure(
            "affected HIR and projection payload limit exceeded",
            at,
        ))
    }
}
impl HirPlan {
    fn calculate(c: HirCounts, at: Span) -> Result<Self, Box<Diagnostic>> {
        Self::calculate_with_experimental(c, at, 0)
    }

    /// Only fresh index preflight supplies the admitted experimental suffix.
    /// Count-only callers retain the original two-function builtin boundary.
    /// Both entries price every actual signature through the same sizing body.
    fn calculate_with_experimental(
        c: HirCounts,
        at: Span,
        experimental_functions: usize,
    ) -> Result<Self, Box<Diagnostic>> {
        Self::calculate_with_vectors(c, at, experimental_functions, 0)
    }

    /// The vector count comes from actual authenticated Plan keys, separately
    /// from both source bodies and the fixed experimental function catalog.
    fn calculate_with_vectors(
        c: HirCounts,
        at: Span,
        experimental_functions: usize,
        vector_functions: usize,
    ) -> Result<Self, Box<Diagnostic>> {
        if experimental_functions
            > crate::frontend::builtin_catalog::experimental::Function::ALL.len()
            || vector_functions
                > crate::frontend::builtin_catalog::vector::Operation::ALL.len() * 17
            || c.signatures
                .checked_sub(c.functions)
                .and_then(|suffix| suffix.checked_sub(experimental_functions))
                .and_then(|suffix| suffix.checked_sub(vector_functions))
                .is_none_or(|legacy_suffix| legacy_suffix > 2)
        {
            return Err(invalid(at));
        }
        let mut resolved = 0;
        charge::<Record>(&mut resolved, c.records, at)?;
        charge::<Field>(&mut resolved, c.record_fields, at)?;
        charge::<Signature>(&mut resolved, c.signatures, at)?;
        charge::<Function>(&mut resolved, c.functions, at)?;
        charge::<ParameterTy>(&mut resolved, c.parameters, at)?;
        charge::<Binding>(&mut resolved, c.bindings, at)?;
        charge::<Expr>(&mut resolved, c.expressions, at)?;
        charge::<BodyBlock>(&mut resolved, c.blocks, at)?;
        charge::<Stmt>(&mut resolved, c.statements, at)?;
        charge::<Argument>(&mut resolved, c.call_arguments, at)?;
        charge::<FieldInit>(&mut resolved, c.field_initializers, at)?;
        charge::<ExprId>(&mut resolved, c.array_entries, at)?;
        charge::<u8>(&mut resolved, c.byte_string_bytes, at)?;
        // Match's Vec header is already inside Stmt, never charged twice.
        charge::<MatchArm>(&mut resolved, c.match_arms, at)?;

        let mut typed = 0;
        // All SIX headers, including sparse borrow projections, are embedded.
        charge::<typeck::TypedBody>(&mut typed, c.functions, at)?;
        charge::<ValueTy>(&mut typed, c.expressions, at)?;
        charge::<Option<Projection>>(&mut typed, c.expressions, at)?;
        charge::<ParameterTy>(&mut typed, c.bindings, at)?;
        charge::<typeck::FlowSummary>(&mut typed, c.blocks, at)?;
        charge::<Vec<Option<Projection>>>(&mut typed, c.blocks, at)?;
        charge::<Option<Projection>>(&mut typed, c.statements, at)?;
        charge::<typeck::BorrowProjection>(&mut typed, c.borrow_arguments, at)?;

        // Explicitly coexist with all final vectors; no assumed collect reuse.
        let mut staging = 0;
        charge::<Option<ValueTy>>(&mut staging, c.expressions, at)?;
        charge::<Option<ParameterTy>>(&mut staging, c.bindings, at)?;
        charge::<Option<typeck::FlowSummary>>(&mut staging, c.blocks, at)?;
        charge::<Vec<Option<ValueTy>>>(&mut staging, c.functions, at)?;
        charge::<Vec<Option<ParameterTy>>>(&mut staging, c.functions, at)?;
        charge::<Vec<Option<typeck::FlowSummary>>>(&mut staging, c.functions, at)?;

        let mut resolver_scratch = 0;
        // PaidScope is embedded in the complete Resolver policy below. Its
        // backing rows are separate; do not charge that embedded header twice.
        increment(
            &mut resolver_scratch,
            mul(c.functions, resolver_storage::function_carrier_bytes(), at)?,
            at,
        )?;
        charge::<ScopeName>(&mut resolver_scratch, c.bindings, at)?;
        charge::<usize>(&mut resolver_scratch, c.bindings, at)?;
        charge::<usize>(&mut resolver_scratch, c.scope_marks, at)?;
        charge::<LoopId>(&mut resolver_scratch, c.loop_slots, at)?;
        charge::<Vec<LoopId>>(&mut resolver_scratch, c.functions, at)?;
        charge::<resolve::ResolveFrame>(&mut resolver_scratch, c.resolve_frames, at)?;
        charge::<Vec<resolve::ResolveFrame>>(&mut resolver_scratch, c.functions, at)?;
        // Complete current resolver header, including inherited inline map.
        increment(
            &mut resolver_scratch,
            mul(c.functions, resolve::resolver_carrier_bytes(), at)?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.signatures
                    .checked_sub(c.functions)
                    .ok_or_else(|| invalid(at))?,
                resolve::builtin_signature_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<BuiltinPreflightCarriers>(&mut resolver_scratch, c.signatures - c.functions, at)?;
        // Pending local vector headers coexist with complete prepaid HIR rows.
        // Sum across visits rather than assume only the largest nested call.
        charge::<Vec<Argument>>(&mut resolver_scratch, c.calls, at)?;
        increment(
            &mut resolver_scratch,
            mul(
                c.call_arguments,
                resolver_storage::argument_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.record_literals,
                resolver_storage::literal_lookup_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        // Newly reachable enum branches retain only bounded borrowed views,
        // one actual match builder and one cursor per active match. Charge
        // their actual complete source-side carriers before any body reserve.
        increment(
            &mut resolver_scratch,
            mul(c.matches, resolve::enum_match_carrier_bytes(), at)?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.max_expression_depth,
                resolve::enum_expression_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<Vec<FieldInit>>(&mut resolver_scratch, c.record_literals, at)?;
        charge::<Vec<ExprId>>(&mut resolver_scratch, c.array_literals, at)?;
        charge::<Vec<Field>>(&mut resolver_scratch, c.records, at)?;
        charge::<Vec<ParameterTy>>(&mut resolver_scratch, c.signatures, at)?;
        charge::<Vec<BodyBlock>>(&mut resolver_scratch, c.functions, at)?;
        // Paid branches additionally name inner params/blocks/frames before
        // transfer to the existing outer buffers, plus each block body and
        // each call's resolved-arguments builder. Keep the old charges above.
        increment(
            &mut resolver_scratch,
            mul(
                c.functions,
                resolver_storage::function_branch_header_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<Vec<Stmt>>(&mut resolver_scratch, c.blocks, at)?;
        charge::<Vec<Argument>>(&mut resolver_scratch, c.calls, at)?;
        // The paid duplicate branches retain empty local legacy map headers,
        // never their backing tables. Count those changed complete headers.
        charge::<std::collections::HashMap<&str, Span>>(
            &mut resolver_scratch,
            add(c.records, c.record_literals, at)?,
            at,
        )?;

        // Each non-invoking opaque-type witness runs once. These are the
        // existing four-transport envelopes' sole caller array roles; do not
        // create a separate pricing table, retained plan or duplicate result.
        let checker_iterators = typeck::semantic_iterator_layout();
        let checker_map_or = typeck::semantic_map_or_layout();
        let mut typeck_scratch = 0;
        charge::<typeck::TypeFrame>(&mut typeck_scratch, c.type_frames, at)?;
        charge::<Vec<typeck::TypeFrame>>(&mut typeck_scratch, c.functions, at)?;
        charge::<(ParameterTy, Span)>(&mut typeck_scratch, c.call_arguments, at)?;
        charge::<Vec<(ParameterTy, Span)>>(&mut typeck_scratch, c.calls, at)?;
        // The selected record is unresolved here. Every literal can require
        // the largest whole declaration's presence vector, even when missing
        // all fields. Cumulative sums cover nested pending outer vectors.
        charge::<bool>(
            &mut typeck_scratch,
            mul(c.record_literals, c.max_record_fields, at)?,
            at,
        )?;
        charge::<Vec<bool>>(&mut typeck_scratch, c.record_literals, at)?;
        charge::<[u64; 4]>(&mut typeck_scratch, c.matches, at)?;
        // T0 output objects only. No retained per-function plan table, paid
        // checker invocation or T1 owner/admission/receiver claim follows.
        charge::<type_storage::FunctionQuota>(&mut typeck_scratch, c.functions, at)?;
        // First denied T1 slice: complete body construction/return/caller
        // transports, separate from retained TypedBody backing and T0 helpers.
        increment(
            &mut typeck_scratch,
            mul(
                c.functions,
                typeck::borrowed_body_return_carrier_bytes(),
                at,
            )?,
            at,
        )?;

        // Checked per-function, block, call and literal semantic controls.
        // Existing stage/frame/actuals/presence/quota/TypedBody roles above stay
        // paid exactly once. Statement patterns are a separate component here.
        charge::<typeck::PaidBodyControls>(&mut typeck_scratch, c.functions, at)?;
        charge::<typeck::PaidBodyReceivers>(&mut typeck_scratch, c.functions, at)?;
        charge::<typeck::semantic_carriers::StatementPatternCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        charge::<typeck::semantic_carriers::BodyFrameSemanticCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        charge::<typeck::semantic_carriers::InitializerSemanticCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.functions, checker_map_or[0], at)?,
            at,
        )?;
        charge::<typeck::PaidRowReceiver>(&mut typeck_scratch, c.blocks, at)?;
        charge::<typeck::semantic_carriers::CallSemanticCarriers>(
            &mut typeck_scratch,
            c.calls,
            at,
        )?;
        charge::<typeck::semantic_carriers::LiteralSemanticCarriers>(
            &mut typeck_scratch,
            c.record_literals,
            at,
        )?;
        // Observation source-call banks. BodyPaid's already-enclosed growth
        // remains in PaidBodyControls above, never added again here.
        increment(
            &mut typeck_scratch,
            mul(c.functions, typeck::body_completion_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.functions, typeck::body_sampling_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.calls, typeck::call_sampling_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(
                c.record_literals,
                typeck::literal_sampling_control_bytes(),
                at,
            )?,
            at,
        )?;

        let mut fixed = size_of::<typeck::TypedOwnedProgram<'_>>();
        // RFC0030 named successor: keep all predecessor banks intact, and pay
        // conversion/provenance/consuming-authentication roles explicitly.
        increment(&mut fixed, super::u8_resources::fixed_bytes(), at)?;
        // RFC0031 separately pays both complete byte-record guard roles.
        // Historical banks and the global ceiling are unchanged.
        increment(&mut fixed, byte_storage_resources::fixed_bytes(), at)?;
        increment(&mut fixed, super::byte_string_resources::fixed_bytes(), at)?;
        // TypedOwnedProgram already encloses ResolvedOwnedProgram, its index
        // owner, source view and all top-level Vec headers. Do not add them again.
        // These whole measured models include each embedded Result/Option
        // payload once, plus the separately named copies/temporaries above.
        // This is an explicit carrier envelope, not a machine-stack/RSS bound.
        charge::<PlanReturnEnvelope>(&mut fixed, 1, at)?;
        charge::<CapacityReturnEnvelope>(&mut fixed, 1, at)?;
        charge::<CursorTemporaries>(&mut fixed, 1, at)?;
        charge::<ScalarReturnEnvelope>(&mut fixed, 1, at)?;
        increment(&mut fixed, resolver_storage::fixed_carrier_bytes(), at)?;
        increment(&mut fixed, VECTOR_RETURN_ENVELOPE_BYTES, at)?;
        // The T0 core excludes the selected Capacity/Vec transports above.
        // Metered projection reuses that same nonrecursive core/primitive role;
        // only its separately modeled work surface is newly charged below.
        increment(&mut fixed, type_storage::fixed_control_carrier_bytes(), at)?;
        // Actual new borrowed checker and denied entrypoint carriers only.
        // This does not yet admit a successful paid checker or fresh owner.
        increment(&mut fixed, typeck::borrowed_check_carrier_bytes(), at)?;
        increment(&mut fixed, resolve::denied_type_probe_carrier_bytes(), at)?;
        // Passive checker-only fixed bank. Observation additions are separate
        // below; payment does not make either private source helper reachable.
        charge::<typeck::PaidProgramControls>(&mut fixed, 1, at)?;
        charge::<typeck::semantic_carriers::ProjectionSemanticCarriers>(&mut fixed, 1, at)?;
        charge::<typeck::semantic_carriers::PredicateInvocationCarriers>(&mut fixed, 1, at)?;
        increment(&mut fixed, checker_iterators[0], at)?;
        increment(&mut fixed, checker_iterators[2], at)?;
        increment(&mut fixed, checker_map_or[2], at)?;
        charge::<type_storage::MeteredProjectionWorkControls>(&mut fixed, 1, at)?;
        // Current fresh resolver adds one HIR node per supported source
        // expression and only source-child edges. Indexed assignment may omit
        // a target wrapper, never add depth. Typing never enters callee bodies.
        // Thus HIR recursion <= admitted source depth <= MAX_NESTING, not
        // equality and not a claim for forged HIR or future desugarings. Enum
        // constructors retain exactly their one source-child payload edge;
        // match bodies use separate block frames and do not add expression depth.
        // Initializer controls are F-paid; projection does not type children.
        charge::<typeck::semantic_carriers::ExpressionSemanticCarriers>(
            &mut fixed,
            MAX_NESTING,
            at,
        )?;
        charge::<typeck::PaidExpressionReborrows>(&mut fixed, MAX_NESTING, at)?;
        // Twenty actual observation banks, including complete embedded return
        // types exactly once. Generic maxima stay within each helper family.
        // Nonrecursive completion/sampling/inventory state is fixed; F/C/L
        // source selections are charged separately above. No pricing array or
        // new caller aggregate is constructed. The sizeof helper return and
        // existing checked arithmetic transports retain their stated banks.
        increment(
            &mut fixed,
            type_storage::observed_construction_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::sample_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::endpoint_sample_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::path_sample_carrier_bytes(), at)?;
        increment(&mut fixed, type_storage::completion_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::quota_completion_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::plan_completion_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::counts_access_carrier_bytes(), at)?;
        increment(&mut fixed, type_storage::sample_sizing_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::inventory_construction_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::retained_sample_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::typed_reconciliation_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, typeck::body_inventory_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::path_inventory_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::inventory_sum_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::program_observation_control_bytes(), at)?;
        increment(&mut fixed, typeck::projection_sampling_control_bytes(), at)?;
        increment(
            &mut fixed,
            resolve::fresh_type_observation_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, resolve::type_storage_cell_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            typeck::borrowed_type_observation_carrier_bytes(),
            at,
        )?;
        // Denied private pipeline precursor: actual new named enclosing
        // carriers are paid before its source selector can be activated.
        increment(&mut fixed, resolve::enum_pipeline_source_extra_bytes(), at)?;
        increment(&mut fixed, typeck::enum_pipeline_type_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            super::program::enum_pipeline_program_carrier_bytes(),
            at,
        )?;
        // Fresh production typed-owner returns are their own actual surfaces,
        // independent of private statistics/artifact output envelopes.
        increment(&mut fixed, resolve::production_source_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            resolve::element_range_routing_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, typeck::production_type_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            super::program::production_program_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            crate::frontend::oir::source::enum_facade_carrier_bytes(),
            at,
        )?;
        // The witnessed ValueTy::Scalar function-item local is zero-sized;
        // there is no function pointer or additional receiver to invent.
        charge::<[Option<ExprCursor>; MAX_NESTING]>(&mut fixed, 1, at)?;
        charge::<[Option<BlockCursor>; MAX_BLOCK_NESTING]>(&mut fixed, 1, at)?;
        let mut lower_fixed = 0;
        for bytes in lower::fixed_carrier_bytes() {
            increment(&mut lower_fixed, bytes, at)?;
        }
        let mut total = 0;
        for bytes in [
            resolved,
            typed,
            staging,
            resolver_scratch,
            typeck_scratch,
            fixed,
            lower_fixed,
        ] {
            total = admit(total, bytes, MAX_HIR_BYTES, at)?;
        }
        Ok(Self {
            counts: c,
            resolved,
            typed,
            staging,
            resolver_scratch,
            typeck_scratch,
            fixed,
            lower_fixed,
            total,
        })
    }
    /// A distinct suffix with the authenticated time and signal inventory.
    fn calculate_with_process(
        c: HirCounts,
        at: Span,
        experimental_functions: usize,
        vector_functions: usize,
        inventory: crate::frontend::builtin_catalog::BuiltinSet,
    ) -> Result<Self, Box<Diagnostic>> {
        let process = inventory.process();
        if process.is_empty() {
            return Err(invalid(at));
        }
        if experimental_functions != inventory.experimental().functions()
            || experimental_functions
                > crate::frontend::builtin_catalog::experimental::Function::ALL.len()
            || vector_functions
                > crate::frontend::builtin_catalog::vector::Operation::ALL.len() * 17
            || c.signatures
                .checked_sub(c.functions)
                .and_then(|suffix| suffix.checked_sub(experimental_functions))
                .and_then(|suffix| suffix.checked_sub(vector_functions))
                .and_then(|suffix| suffix.checked_sub(process.count()))
                .is_none_or(|legacy_suffix| legacy_suffix != inventory.legacy().extra_functions())
        {
            return Err(invalid(at));
        }
        let mut resolved = 0;
        charge::<Record>(&mut resolved, c.records, at)?;
        charge::<Field>(&mut resolved, c.record_fields, at)?;
        charge::<Signature>(&mut resolved, c.signatures, at)?;
        charge::<Function>(&mut resolved, c.functions, at)?;
        charge::<ParameterTy>(&mut resolved, c.parameters, at)?;
        charge::<Binding>(&mut resolved, c.bindings, at)?;
        charge::<Expr>(&mut resolved, c.expressions, at)?;
        charge::<BodyBlock>(&mut resolved, c.blocks, at)?;
        charge::<Stmt>(&mut resolved, c.statements, at)?;
        charge::<Argument>(&mut resolved, c.call_arguments, at)?;
        charge::<FieldInit>(&mut resolved, c.field_initializers, at)?;
        charge::<ExprId>(&mut resolved, c.array_entries, at)?;
        charge::<u8>(&mut resolved, c.byte_string_bytes, at)?;
        // Match's Vec header is already inside Stmt, never charged twice.
        charge::<MatchArm>(&mut resolved, c.match_arms, at)?;

        let mut typed = 0;
        // All SIX headers, including sparse borrow projections, are embedded.
        charge::<typeck::TypedBody>(&mut typed, c.functions, at)?;
        charge::<ValueTy>(&mut typed, c.expressions, at)?;
        charge::<Option<Projection>>(&mut typed, c.expressions, at)?;
        charge::<ParameterTy>(&mut typed, c.bindings, at)?;
        charge::<typeck::FlowSummary>(&mut typed, c.blocks, at)?;
        charge::<Vec<Option<Projection>>>(&mut typed, c.blocks, at)?;
        charge::<Option<Projection>>(&mut typed, c.statements, at)?;
        charge::<typeck::BorrowProjection>(&mut typed, c.borrow_arguments, at)?;

        // Explicitly coexist with all final vectors; no assumed collect reuse.
        let mut staging = 0;
        charge::<Option<ValueTy>>(&mut staging, c.expressions, at)?;
        charge::<Option<ParameterTy>>(&mut staging, c.bindings, at)?;
        charge::<Option<typeck::FlowSummary>>(&mut staging, c.blocks, at)?;
        charge::<Vec<Option<ValueTy>>>(&mut staging, c.functions, at)?;
        charge::<Vec<Option<ParameterTy>>>(&mut staging, c.functions, at)?;
        charge::<Vec<Option<typeck::FlowSummary>>>(&mut staging, c.functions, at)?;

        let mut resolver_scratch = 0;
        // PaidScope is embedded in the complete Resolver policy below. Its
        // backing rows are separate; do not charge that embedded header twice.
        increment(
            &mut resolver_scratch,
            mul(c.functions, resolver_storage::function_carrier_bytes(), at)?,
            at,
        )?;
        charge::<ScopeName>(&mut resolver_scratch, c.bindings, at)?;
        charge::<usize>(&mut resolver_scratch, c.bindings, at)?;
        charge::<usize>(&mut resolver_scratch, c.scope_marks, at)?;
        charge::<LoopId>(&mut resolver_scratch, c.loop_slots, at)?;
        charge::<Vec<LoopId>>(&mut resolver_scratch, c.functions, at)?;
        charge::<resolve::ResolveFrame>(&mut resolver_scratch, c.resolve_frames, at)?;
        charge::<Vec<resolve::ResolveFrame>>(&mut resolver_scratch, c.functions, at)?;
        // Complete current resolver header, including inherited inline map.
        increment(
            &mut resolver_scratch,
            mul(c.functions, resolve::resolver_carrier_bytes(), at)?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.signatures
                    .checked_sub(c.functions)
                    .ok_or_else(|| invalid(at))?,
                resolve::builtin_signature_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<BuiltinPreflightCarriers>(&mut resolver_scratch, c.signatures - c.functions, at)?;
        // Pending local vector headers coexist with complete prepaid HIR rows.
        // Sum across visits rather than assume only the largest nested call.
        charge::<Vec<Argument>>(&mut resolver_scratch, c.calls, at)?;
        increment(
            &mut resolver_scratch,
            mul(
                c.call_arguments,
                resolver_storage::argument_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.record_literals,
                resolver_storage::literal_lookup_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        // Newly reachable enum branches retain only bounded borrowed views,
        // one actual match builder and one cursor per active match. Charge
        // their actual complete source-side carriers before any body reserve.
        increment(
            &mut resolver_scratch,
            mul(c.matches, resolve::enum_match_carrier_bytes(), at)?,
            at,
        )?;
        increment(
            &mut resolver_scratch,
            mul(
                c.max_expression_depth,
                resolve::enum_expression_carrier_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<Vec<FieldInit>>(&mut resolver_scratch, c.record_literals, at)?;
        charge::<Vec<ExprId>>(&mut resolver_scratch, c.array_literals, at)?;
        charge::<Vec<Field>>(&mut resolver_scratch, c.records, at)?;
        charge::<Vec<ParameterTy>>(&mut resolver_scratch, c.signatures, at)?;
        charge::<Vec<BodyBlock>>(&mut resolver_scratch, c.functions, at)?;
        // Paid branches additionally name inner params/blocks/frames before
        // transfer to the existing outer buffers, plus each block body and
        // each call's resolved-arguments builder. Keep the old charges above.
        increment(
            &mut resolver_scratch,
            mul(
                c.functions,
                resolver_storage::function_branch_header_bytes(),
                at,
            )?,
            at,
        )?;
        charge::<Vec<Stmt>>(&mut resolver_scratch, c.blocks, at)?;
        charge::<Vec<Argument>>(&mut resolver_scratch, c.calls, at)?;
        // The paid duplicate branches retain empty local legacy map headers,
        // never their backing tables. Count those changed complete headers.
        charge::<std::collections::HashMap<&str, Span>>(
            &mut resolver_scratch,
            add(c.records, c.record_literals, at)?,
            at,
        )?;

        // Each non-invoking opaque-type witness runs once. These are the
        // existing four-transport envelopes' sole caller array roles; do not
        // create a separate pricing table, retained plan or duplicate result.
        let checker_iterators = typeck::semantic_iterator_layout();
        let checker_map_or = typeck::semantic_map_or_layout();
        let mut typeck_scratch = 0;
        charge::<typeck::TypeFrame>(&mut typeck_scratch, c.type_frames, at)?;
        charge::<Vec<typeck::TypeFrame>>(&mut typeck_scratch, c.functions, at)?;
        charge::<(ParameterTy, Span)>(&mut typeck_scratch, c.call_arguments, at)?;
        charge::<Vec<(ParameterTy, Span)>>(&mut typeck_scratch, c.calls, at)?;
        // The selected record is unresolved here. Every literal can require
        // the largest whole declaration's presence vector, even when missing
        // all fields. Cumulative sums cover nested pending outer vectors.
        charge::<bool>(
            &mut typeck_scratch,
            mul(c.record_literals, c.max_record_fields, at)?,
            at,
        )?;
        charge::<Vec<bool>>(&mut typeck_scratch, c.record_literals, at)?;
        charge::<[u64; 4]>(&mut typeck_scratch, c.matches, at)?;
        // T0 output objects only. No retained per-function plan table, paid
        // checker invocation or T1 owner/admission/receiver claim follows.
        charge::<type_storage::FunctionQuota>(&mut typeck_scratch, c.functions, at)?;
        // First denied T1 slice: complete body construction/return/caller
        // transports, separate from retained TypedBody backing and T0 helpers.
        increment(
            &mut typeck_scratch,
            mul(
                c.functions,
                typeck::borrowed_body_return_carrier_bytes(),
                at,
            )?,
            at,
        )?;

        // Checked per-function, block, call and literal semantic controls.
        // Existing stage/frame/actuals/presence/quota/TypedBody roles above stay
        // paid exactly once. Statement patterns are a separate component here.
        charge::<typeck::PaidBodyControls>(&mut typeck_scratch, c.functions, at)?;
        charge::<typeck::PaidBodyReceivers>(&mut typeck_scratch, c.functions, at)?;
        charge::<typeck::semantic_carriers::StatementPatternCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        charge::<typeck::semantic_carriers::BodyFrameSemanticCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        charge::<typeck::semantic_carriers::InitializerSemanticCarriers>(
            &mut typeck_scratch,
            c.functions,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.functions, checker_map_or[0], at)?,
            at,
        )?;
        charge::<typeck::PaidRowReceiver>(&mut typeck_scratch, c.blocks, at)?;
        charge::<typeck::semantic_carriers::CallSemanticCarriers>(
            &mut typeck_scratch,
            c.calls,
            at,
        )?;
        charge::<typeck::semantic_carriers::LiteralSemanticCarriers>(
            &mut typeck_scratch,
            c.record_literals,
            at,
        )?;
        // Observation source-call banks. BodyPaid's already-enclosed growth
        // remains in PaidBodyControls above, never added again here.
        increment(
            &mut typeck_scratch,
            mul(c.functions, typeck::body_completion_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.functions, typeck::body_sampling_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(c.calls, typeck::call_sampling_control_bytes(), at)?,
            at,
        )?;
        increment(
            &mut typeck_scratch,
            mul(
                c.record_literals,
                typeck::literal_sampling_control_bytes(),
                at,
            )?,
            at,
        )?;

        let mut fixed = size_of::<typeck::TypedOwnedProgram<'_>>();
        // RFC0030 named successor: keep all predecessor banks intact, and pay
        // conversion/provenance/consuming-authentication roles explicitly.
        increment(&mut fixed, super::u8_resources::fixed_bytes(), at)?;
        // RFC0031 separately pays both complete byte-record guard roles.
        // Historical banks and the global ceiling are unchanged.
        increment(&mut fixed, byte_storage_resources::fixed_bytes(), at)?;
        increment(&mut fixed, super::byte_string_resources::fixed_bytes(), at)?;
        // TypedOwnedProgram already encloses ResolvedOwnedProgram, its index
        // owner, source view and all top-level Vec headers. Do not add them again.
        // These whole measured models include each embedded Result/Option
        // payload once, plus the separately named copies/temporaries above.
        // This is an explicit carrier envelope, not a machine-stack/RSS bound.
        charge::<PlanReturnEnvelope>(&mut fixed, 1, at)?;
        charge::<CapacityReturnEnvelope>(&mut fixed, 1, at)?;
        charge::<CursorTemporaries>(&mut fixed, 1, at)?;
        charge::<ScalarReturnEnvelope>(&mut fixed, 1, at)?;
        increment(&mut fixed, resolver_storage::fixed_carrier_bytes(), at)?;
        increment(&mut fixed, VECTOR_RETURN_ENVELOPE_BYTES, at)?;
        // The T0 core excludes the selected Capacity/Vec transports above.
        // Metered projection reuses that same nonrecursive core/primitive role;
        // only its separately modeled work surface is newly charged below.
        increment(&mut fixed, type_storage::fixed_control_carrier_bytes(), at)?;
        // Actual new borrowed checker and denied entrypoint carriers only.
        // This does not yet admit a successful paid checker or fresh owner.
        increment(&mut fixed, typeck::borrowed_check_carrier_bytes(), at)?;
        increment(&mut fixed, resolve::denied_type_probe_carrier_bytes(), at)?;
        // Passive checker-only fixed bank. Observation additions are separate
        // below; payment does not make either private source helper reachable.
        charge::<typeck::PaidProgramControls>(&mut fixed, 1, at)?;
        charge::<typeck::semantic_carriers::ProjectionSemanticCarriers>(&mut fixed, 1, at)?;
        charge::<typeck::semantic_carriers::PredicateInvocationCarriers>(&mut fixed, 1, at)?;
        increment(&mut fixed, checker_iterators[0], at)?;
        increment(&mut fixed, checker_iterators[2], at)?;
        increment(&mut fixed, checker_map_or[2], at)?;
        charge::<type_storage::MeteredProjectionWorkControls>(&mut fixed, 1, at)?;
        // Current fresh resolver adds one HIR node per supported source
        // expression and only source-child edges. Indexed assignment may omit
        // a target wrapper, never add depth. Typing never enters callee bodies.
        // Thus HIR recursion <= admitted source depth <= MAX_NESTING, not
        // equality and not a claim for forged HIR or future desugarings. Enum
        // constructors retain exactly their one source-child payload edge;
        // match bodies use separate block frames and do not add expression depth.
        // Initializer controls are F-paid; projection does not type children.
        charge::<typeck::semantic_carriers::ExpressionSemanticCarriers>(
            &mut fixed,
            MAX_NESTING,
            at,
        )?;
        charge::<typeck::PaidExpressionReborrows>(&mut fixed, MAX_NESTING, at)?;
        // Twenty actual observation banks, including complete embedded return
        // types exactly once. Generic maxima stay within each helper family.
        // Nonrecursive completion/sampling/inventory state is fixed; F/C/L
        // source selections are charged separately above. No pricing array or
        // new caller aggregate is constructed. The sizeof helper return and
        // existing checked arithmetic transports retain their stated banks.
        increment(
            &mut fixed,
            type_storage::observed_construction_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::sample_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::endpoint_sample_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::path_sample_carrier_bytes(), at)?;
        increment(&mut fixed, type_storage::completion_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::quota_completion_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::plan_completion_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, type_storage::counts_access_carrier_bytes(), at)?;
        increment(&mut fixed, type_storage::sample_sizing_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            type_storage::inventory_construction_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::retained_sample_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            type_storage::typed_reconciliation_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, typeck::body_inventory_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::path_inventory_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::inventory_sum_carrier_bytes(), at)?;
        increment(&mut fixed, typeck::program_observation_control_bytes(), at)?;
        increment(&mut fixed, typeck::projection_sampling_control_bytes(), at)?;
        increment(
            &mut fixed,
            resolve::fresh_type_observation_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, resolve::type_storage_cell_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            typeck::borrowed_type_observation_carrier_bytes(),
            at,
        )?;
        // Denied private pipeline precursor: actual new named enclosing
        // carriers are paid before its source selector can be activated.
        increment(&mut fixed, resolve::enum_pipeline_source_extra_bytes(), at)?;
        increment(&mut fixed, typeck::enum_pipeline_type_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            super::program::enum_pipeline_program_carrier_bytes(),
            at,
        )?;
        // Fresh production typed-owner returns are their own actual surfaces,
        // independent of private statistics/artifact output envelopes.
        increment(&mut fixed, resolve::production_source_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            resolve::element_range_routing_carrier_bytes(),
            at,
        )?;
        increment(&mut fixed, typeck::production_type_carrier_bytes(), at)?;
        increment(
            &mut fixed,
            super::program::production_program_carrier_bytes(),
            at,
        )?;
        increment(
            &mut fixed,
            crate::frontend::oir::source::enum_facade_carrier_bytes(),
            at,
        )?;
        // The witnessed ValueTy::Scalar function-item local is zero-sized;
        // there is no function pointer or additional receiver to invent.
        charge::<[Option<ExprCursor>; MAX_NESTING]>(&mut fixed, 1, at)?;
        charge::<[Option<BlockCursor>; MAX_BLOCK_NESTING]>(&mut fixed, 1, at)?;
        let mut lower_fixed = 0;
        for bytes in lower::fixed_carrier_bytes() {
            increment(&mut lower_fixed, bytes, at)?;
        }
        let mut total = 0;
        for bytes in [
            resolved,
            typed,
            staging,
            resolver_scratch,
            typeck_scratch,
            fixed,
            lower_fixed,
        ] {
            total = admit(total, bytes, MAX_HIR_BYTES, at)?;
        }
        Ok(Self {
            counts: c,
            resolved,
            typed,
            staging,
            resolver_scratch,
            typeck_scratch,
            fixed,
            lower_fixed,
            total,
        })
    }

    /// Model the one shared seed-plus-projection boundary without mutating a
    /// resolved program or granting authority to allocate any particular vector.
    pub(super) fn with_dynamic(self, bytes: usize, at: Span) -> Result<usize, Box<Diagnostic>> {
        admit(self.total, bytes, MAX_HIR_BYTES, at)
    }
}

#[derive(Clone, Copy)]
struct ExprCursor {
    id: ast::ExprId,
    next: usize,
}
#[derive(Clone, Copy)]
struct BlockCursor {
    id: ast::BodyBlockId,
    statement: usize,
    child: usize,
}

/// Entire immutable index is the selector, including unused/imported enums.
/// Zero-enum programs perform no new traversal, work debit or HIR admission.
pub(super) fn preflight_enum_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    index.require_no_builtin_candidate()?;
    if index.enum_count() == 0 {
        return Ok(None);
    }
    preflight_hir(index, work, false)
}

/// Only current source can select the executable paid lane. The complete
/// immutable index includes dependency enums for admitted builtin imports.
/// Keep the older enum observer guard independent of this production entry.
pub(super) fn preflight_current_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    index.require_current_source_pipeline()?;
    if !resolve::requires_paid_source(index) {
        return Ok(None);
    }
    preflight_hir(index, work, false)
}

/// The existing source counter prices its unchanged source/fixed/old-vector
/// domains. This private continuation adds only the authenticated new suffix;
/// it does not widen the historical calculate_with_vectors count policy.
pub(super) fn preflight_owned_vector_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    preflight_owned_vector_hir_with_limit(index, work, MAX_HIR_BYTES)
}
pub(super) fn preflight_owned_vector_hir_with_limit(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    limit: usize,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    if !index.is_owned_vector_candidate_pipeline() {
        return Err(invalid(index.sources().eof()));
    }
    let at = index.sources().eof();
    let mut plan = preflight_hir(index, work, false)?.ok_or_else(|| invalid(at))?;
    let mut counts = plan.counts;
    let mut parameters = 0usize;
    for (rank, key) in index.owned_vector_functions().iter().copied().enumerate() {
        let selected = super::owned_vector_source::signature(index, work, rank, key)?;
        visit(
            work,
            1 + selected.signature.parameters().len(),
            selected.anchor,
        )?;
        increment(&mut counts.signatures, 1, selected.anchor)?;
        increment(
            &mut counts.parameters,
            selected.signature.parameters().len(),
            selected.anchor,
        )?;
        increment(
            &mut parameters,
            selected.signature.parameters().len(),
            selected.anchor,
        )?;
    }
    if counts.signatures != index.function_count() {
        return Err(invalid(at));
    }
    let keys = index.owned_vector_functions().len();
    let resolved = add(
        mul(keys, size_of::<Signature>(), at)?,
        mul(parameters, size_of::<ParameterTy>(), at)?,
        at,
    )?;
    // Preserve the historical per-signature scratch rows, then add the new
    // source query/entry transports independently. No old bank is spare credit.
    let per_signature = add(
        add(
            size_of::<Vec<ParameterTy>>(),
            resolve::builtin_signature_carrier_bytes(),
            at,
        )?,
        size_of::<BuiltinPreflightCarriers>(),
        at,
    )?;
    let scratch = mul(keys, per_signature, at)?;
    let fixed = add(
        super::owned_vector_source::carrier_bytes(),
        crate::frontend::oir::source::owned_vector_route_carrier_bytes(),
        at,
    )?;
    let extra = add(add(resolved, scratch, at)?, fixed, at)?;
    plan.resolved = admit(plan.resolved, resolved, MAX_HIR_BYTES, at)?;
    plan.resolver_scratch = admit(plan.resolver_scratch, scratch, MAX_HIR_BYTES, at)?;
    plan.fixed = admit(plan.fixed, fixed, MAX_HIR_BYTES, at)?;
    plan.total = admit(plan.total, extra, limit, at)?;
    plan.counts = counts;
    Ok(Some(plan))
}

/// Private candidate selection remains paid even without imports or source enums.
#[cfg(test)]
pub(super) fn preflight_builtin_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    index.require_builtin_candidate_pipeline()?;
    preflight_hir(index, work, true)
}

/// Conversion association must admit its new scratch on ordinary owners too.
/// This passive plan uses the actual typed owner's existing meter. It does not
/// select the paid typing lane or construct a source/verification witness.
pub(super) fn preflight_conversion_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
) -> Result<HirPlan, Box<Diagnostic>> {
    preflight_hir(index, work, false)?.ok_or_else(|| invalid(index.sources().eof()))
}

fn preflight_hir(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    builtin_candidate: bool,
) -> Result<Option<HirPlan>, Box<Diagnostic>> {
    // This passive count/plan grants no owner or admission. The fresh output
    // entry and checker completion independently require the sealed private lane.
    let sources = index.sources();
    let at = sources.eof();
    let mut counts = HirCounts::default();
    for id in 0..index.record_count() {
        visit(work, 1, at)?;
        let (key, module) = index.record(RecordId(id))?;
        let record = &sources.ast(module)?.records[key.index];
        visit(work, record.fields.len(), record.span)?;
        increment(&mut counts.records, 1, record.span)?;
        increment(&mut counts.record_fields, record.fields.len(), record.span)?;
        counts.max_record_fields = counts.max_record_fields.max(record.fields.len());
    }
    for id in 0..index.source_function_count() {
        visit(work, 1, at)?;
        let (key, module) = index.function(DefId(id))?;
        let ast = sources.ast(module)?;
        count_function(ast, &ast.functions[key.index], work, &mut counts)?;
    }
    if index
        .builtin_set()
        .contains_function(crate::frontend::builtin_catalog::BuiltinFunction::ReadStdin)
    {
        let anchor = index.builtin_function_anchor(
            crate::frontend::builtin_catalog::BuiltinFunction::ReadStdin,
        )?;
        visit(work, 2, anchor)?;
        increment(&mut counts.signatures, 1, anchor)?;
        increment(&mut counts.parameters, 1, anchor)?;
    }
    if index
        .builtin_set()
        .contains_function(crate::frontend::builtin_catalog::BuiltinFunction::WriteStdout)
    {
        let anchor = index.builtin_function_anchor(
            crate::frontend::builtin_catalog::BuiltinFunction::WriteStdout,
        )?;
        visit(work, 2, anchor)?;
        increment(&mut counts.signatures, 1, anchor)?;
        increment(&mut counts.parameters, 1, anchor)?;
    }
    for builtin in crate::frontend::builtin_catalog::experimental::Function::ALL {
        if index.builtin_set().experimental().contains(builtin.item()) {
            let anchor = index.experimental_anchor(builtin.item())?;
            let signature = index.experimental_signature(builtin)?;
            visit(work, 1 + signature.parameters().len(), anchor)?;
            increment(&mut counts.signatures, 1, anchor)?;
            increment(&mut counts.parameters, signature.parameters().len(), anchor)?;
        }
    }
    for (rank, key) in index.vector_functions().iter().copied().enumerate() {
        let selected = super::vector_source::signature(index, work, rank, key)?;
        visit(
            work,
            1 + selected.signature.parameters().len(),
            selected.anchor,
        )?;
        increment(&mut counts.signatures, 1, selected.anchor)?;
        increment(
            &mut counts.parameters,
            selected.signature.parameters().len(),
            selected.anchor,
        )?;
    }
    if !index.builtin_set().process().is_empty() {
        for item in crate::frontend::builtin_catalog::termination::Function::ALL {
            if index.builtin_set().process().contains(item) {
                let anchor = index.process_anchor(item, work)?;
                let signature = item.signature();
                let parameters = signature.parameters().len();
                visit(work, 1 + parameters, anchor)?;
                increment(&mut counts.signatures, 1, anchor)?;
                increment(&mut counts.parameters, parameters, anchor)?;
            }
        }
    }
    let experimental_functions = index.builtin_set().experimental().functions();
    let vectors = index.vector_functions().len();
    let mut plan = if !index.builtin_set().process().is_empty() {
        HirPlan::calculate_with_process(
            counts,
            at,
            experimental_functions,
            vectors,
            index.builtin_set(),
        )?
    } else if vectors != 0 {
        HirPlan::calculate_with_vectors(counts, at, experimental_functions, vectors)?
    } else if experimental_functions == 0 {
        HirPlan::calculate(counts, at)?
    } else {
        HirPlan::calculate_with_experimental(counts, at, experimental_functions)?
    };
    // Family absence is selected through the shared getters as well.
    let shared_selectors = crate::frontend::builtin_catalog::termination::shared_selector_bytes();
    plan.fixed = add(plan.fixed, shared_selectors, at)?;
    plan.total = admit(plan.total, shared_selectors, MAX_HIR_BYTES, at)?;
    if index.builtin_set().has_extensions() {
        let extra = crate::frontend::builtin_catalog::experimental::compiler_carrier_bytes();
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    if !index.builtin_set().process().is_empty() {
        let extra = add(
            crate::frontend::builtin_catalog::termination::compiler_carrier_bytes(),
            size_of::<HirCounts>() + size_of::<HirPlan>(),
            at,
        )?;
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    if vectors != 0 {
        let extra = super::vector_source::carrier_bytes();
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    if index.has_element_ranges() {
        let extra = mul(
            counts.borrow_arguments,
            super::vector_source::range_carrier_bytes(),
            at,
        )?;
        plan.typeck_scratch = add(plan.typeck_scratch, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    if index.has_owned_enum_payloads(work)? {
        // New owned-payload roles supplement the frozen scalar banks only for
        // this feature. They consume the existing ceiling before HIR allocation.
        let extra = super::owned_enum_resources::fixed_bytes();
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    if builtin_candidate {
        // Both full identity-check invocations are prepaid, including the
        // no-import private marker. Production no-import work is unaffected.
        let extra = mul(2, resolve::signature_identity_carrier_bytes(), at)?;
        let extra = add(extra, size_of::<CandidatePreflightCarriers>(), at)?;
        #[cfg(test)]
        let extra = if index.is_output_candidate_pipeline() {
            add(extra, super::program::output_program_carrier_bytes(), at)?
        } else {
            add(extra, super::program::builtin_program_carrier_bytes(), at)?
        };
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    } else if index.builtin_set() != crate::frontend::builtin_catalog::BuiltinSet::None {
        // Fresh production typing and pre-lowering each check the full F/I
        // identity. Existing enum-only source pays no new work or bytes.
        let extra = mul(2, resolve::signature_identity_carrier_bytes(), at)?;
        let extra = add(extra, size_of::<ProductionBuiltinPreflightCarriers>(), at)?;
        let extra = add(extra, super::program::builtin_production_extra_bytes(), at)?;
        plan.fixed = add(plan.fixed, extra, at)?;
        plan.total = admit(plan.total, extra, MAX_HIR_BYTES, at)?;
    }
    Ok(Some(plan))
}

pub(super) fn count_function(
    ast: &ast::Program,
    function: &ast::Function,
    work: &WorkMeter,
    c: &mut HirCounts,
) -> Result<(), Box<Diagnostic>> {
    let at = function.name;
    increment(&mut c.functions, 1, at)?;
    increment(&mut c.signatures, 1, at)?;
    visit(work, function.params.len(), at)?;
    increment(&mut c.parameters, function.params.len(), at)?;
    increment(&mut c.bindings, function.params.len(), at)?;
    let mut frames = [None; MAX_BLOCK_NESTING];
    let mut depth = 1usize;
    let mut maximum = 1usize;
    let mut next_block = 1usize;
    if function.body.0 != 0 || function.blocks.is_empty() {
        return Err(invalid(at));
    }
    frames[0] = Some(BlockCursor {
        id: function.body,
        statement: 0,
        child: 0,
    });
    visit(work, 1, at)?;
    increment(&mut c.blocks, 1, at)?;
    while depth != 0 {
        let cursor = frames[depth - 1].as_mut().ok_or_else(|| invalid(at))?;
        let block = function
            .blocks
            .get(cursor.id.0)
            .ok_or_else(|| invalid(at))?;
        let Some(statement) = block.body.get(cursor.statement) else {
            frames[depth - 1] = None;
            depth -= 1;
            continue;
        };
        if cursor.child == 0 {
            count_statement(ast, statement, work, c)?;
        }
        let child = match &statement.kind {
            ast::StmtKind::While { body, .. } | ast::StmtKind::ForRange { body, .. }
                if cursor.child == 0 =>
            {
                Some(*body)
            }
            ast::StmtKind::If {
                then_block,
                else_block,
                ..
            } => match cursor.child {
                0 => Some(*then_block),
                1 => *else_block,
                _ => None,
            },
            ast::StmtKind::Match { arms, .. } => arms.get(cursor.child).map(|arm| arm.body),
            _ => None,
        };
        if let Some(child) = child {
            cursor.child = add(cursor.child, 1, statement.span)?;
            visit(work, 1, statement.span)?;
            // Parser preorder is a tree certificate requiring no bitmap. Merely
            // checking forward block IDs permits shared bodies to amplify work.
            if child.0 != next_block || child.0 >= function.blocks.len() {
                return Err(invalid(statement.span));
            }
            if depth == MAX_BLOCK_NESTING {
                return Err(failure(
                    "affected HIR block depth limit exceeded",
                    statement.span,
                ));
            }
            next_block = add(next_block, 1, statement.span)?;
            increment(&mut c.blocks, 1, statement.span)?;
            frames[depth] = Some(BlockCursor {
                id: child,
                statement: 0,
                child: 0,
            });
            depth = add(depth, 1, statement.span)?;
            maximum = maximum.max(depth);
        } else {
            cursor.statement = add(cursor.statement, 1, statement.span)?;
            cursor.child = 0;
        }
    }
    if next_block != function.blocks.len() {
        return Err(invalid(at));
    }
    c.max_body_depth = c.max_body_depth.max(maximum);
    increment(&mut c.scope_marks, maximum, at)?;
    increment(&mut c.loop_slots, maximum, at)?;
    // Each active ancestor retains Leave, its statement continuation, and
    // at most one else/loop/match cursor. Entering a child adds only its two
    // block frames. Match arms are entered sequentially, so 1 or 256 arms have
    // the same stack bound; a nested match adds one ancestor, never all arms.
    increment(&mut c.resolve_frames, add(mul(maximum, 4, at)?, 8, at)?, at)?;
    increment(&mut c.type_frames, add(mul(maximum, 3, at)?, 8, at)?, at)?;
    Ok(())
}
fn count_statement(
    ast: &ast::Program,
    statement: &ast::Stmt,
    work: &WorkMeter,
    c: &mut HirCounts,
) -> Result<(), Box<Diagnostic>> {
    let at = statement.span;
    visit(work, 1, at)?;
    increment(&mut c.statements, 1, at)?;
    match &statement.kind {
        ast::StmtKind::Let { init, .. } => {
            increment(&mut c.bindings, 1, at)?;
            if let ast::ExprKind::BorrowElement {
                index, range_end, ..
            } = ast.expressions[init.0].kind
            {
                visit(work, 1, at)?;
                count_expression(ast, index, at, work, c)?;
                if let Some(end) = range_end {
                    count_expression(ast, end, at, work, c)?;
                }
            } else if matches!(ast.expressions[init.0].kind, ast::ExprKind::Borrow { .. }) {
                visit(work, 1, at)?;
            } else {
                count_expression(ast, *init, at, work, c)?;
            }
        }
        ast::StmtKind::ForRange { start, end, .. } => {
            increment(&mut c.bindings, 1, at)?;
            if let Some(first) = start {
                count_expression(ast, *first, at, work, c)?;
            }
            count_expression(ast, *end, at, work, c)?;
        }
        ast::StmtKind::DestructureRecord { fields, init, .. } => {
            visit(work, fields.len(), at)?;
            increment(&mut c.bindings, fields.len(), at)?;
            // Pattern field rows have the same complete carrier as field
            // initializer rows; share the existing explicit record envelope.
            increment(&mut c.record_literals, 1, at)?;
            increment(&mut c.field_initializers, fields.len(), at)?;
            count_expression(ast, *init, at, work, c)?;
        }
        ast::StmtKind::Assign { value, .. }
        | ast::StmtKind::FieldAssign { value, .. }
        | ast::StmtKind::Expr(value) => count_expression(ast, *value, at, work, c)?,
        ast::StmtKind::IndexAssign { target, value, .. } => {
            // Conservatively include the target's IndexRead wrapper even though
            // current resolution only retains its index child, never the load.
            count_expression(ast, *target, at, work, c)?;
            count_expression(ast, *value, at, work, c)?;
        }
        ast::StmtKind::Return(Some(value)) => count_expression(ast, *value, at, work, c)?,
        ast::StmtKind::If { condition, .. } | ast::StmtKind::While { condition, .. } => {
            count_expression(ast, *condition, at, work, c)?
        }
        ast::StmtKind::Match { scrutinee, arms } => {
            if let ast::MatchInput::Value(input) = scrutinee {
                count_expression(ast, *input, at, work, c)?;
            }
            visit(work, arms.len(), at)?;
            increment(&mut c.matches, 1, at)?;
            increment(&mut c.match_arms, arms.len(), at)?;
            for arm in arms {
                if arm.binding.is_some() {
                    increment(&mut c.bindings, 1, arm.span)?;
                }
            }
        }
        ast::StmtKind::Return(None) | ast::StmtKind::Break | ast::StmtKind::Continue => {}
    }
    Ok(())
}
fn count_expression(
    ast: &ast::Program,
    root: ast::ExprId,
    origin: Span,
    work: &WorkMeter,
    c: &mut HirCounts,
) -> Result<(), Box<Diagnostic>> {
    let at = ast
        .expressions
        .get(root.0)
        .ok_or_else(|| invalid(origin))?
        .span;
    let mut frames = [None; MAX_NESTING];
    frames[0] = Some(ExprCursor { id: root, next: 0 });
    let mut depth = 1usize;
    while depth != 0 {
        let cursor = frames[depth - 1].as_mut().ok_or_else(|| invalid(at))?;
        let expression = ast
            .expressions
            .get(cursor.id.0)
            .ok_or_else(|| invalid(at))?;
        let at = expression.span;
        if cursor.next == 0 {
            visit(work, 1, at)?;
            increment(&mut c.expressions, 1, at)?;
            c.max_expression_depth = c.max_expression_depth.max(depth);
            match &expression.kind {
                ast::ExprKind::Call { args, .. }
                | ast::ExprKind::QualifiedValue {
                    args: Some(args), ..
                }
                | ast::ExprKind::GenericVariant {
                    args: Some(args), ..
                } => {
                    visit(work, args.len(), at)?;
                    increment(&mut c.calls, 1, at)?;
                    increment(&mut c.call_arguments, args.len(), at)?;
                    for arg in args {
                        if matches!(arg, ast::Argument::Borrow { .. }) {
                            increment(&mut c.borrow_arguments, 1, at)?;
                        }
                    }
                }
                ast::ExprKind::StructLiteral { fields, .. } => {
                    visit(work, fields.len(), at)?;
                    increment(&mut c.record_literals, 1, at)?;
                    increment(&mut c.field_initializers, fields.len(), at)?;
                }
                ast::ExprKind::ArrayLiteral { elements } => {
                    visit(work, elements.len(), at)?;
                    increment(&mut c.array_literals, 1, at)?;
                    increment(&mut c.array_entries, elements.len(), at)?;
                }
                ast::ExprKind::ByteString { length, .. } => {
                    increment(&mut c.array_literals, 1, at)?;
                    increment(&mut c.byte_string_bytes, usize::from(*length), at)?;
                }
                _ => {}
            }
        }
        let child = loop {
            let next = cursor.next;
            cursor.next = add(next, 1, at)?;
            break match &expression.kind {
                ast::ExprKind::Group(inner)
                | ast::ExprKind::Conversion { operand: inner, .. }
                | ast::ExprKind::BitNot { operand: inner, .. }
                | ast::ExprKind::Negate { operand: inner, .. }
                | ast::ExprKind::Not { operand: inner, .. }
                | ast::ExprKind::IndexRead { index: inner, .. } => (next == 0).then_some(*inner),
                ast::ExprKind::BorrowElement {
                    index, range_end, ..
                } => match next {
                    0 => Some(*index),
                    1 => *range_end,
                    _ => None,
                },
                ast::ExprKind::Bitwise { left, right, .. }
                | ast::ExprKind::Arithmetic { left, right, .. }
                | ast::ExprKind::Comparison { left, right, .. }
                | ast::ExprKind::Logical { left, right, .. } => match next {
                    0 => Some(*left),
                    1 => Some(*right),
                    _ => None,
                },
                ast::ExprKind::Call { args, .. }
                | ast::ExprKind::QualifiedValue {
                    args: Some(args), ..
                }
                | ast::ExprKind::GenericVariant {
                    args: Some(args), ..
                } => match args.get(next / 2) {
                    Some(ast::Argument::Value(value)) if next % 2 == 0 => Some(*value),
                    Some(ast::Argument::Borrow {
                        place: ast::BorrowPlace::Range { start, end, .. },
                        ..
                    }) => Some(if next % 2 == 0 { *start } else { *end }),
                    Some(_) => continue,
                    None => None,
                },
                ast::ExprKind::StructLiteral { fields, .. } => {
                    fields.get(next).map(|field| field.value)
                }
                ast::ExprKind::ArrayLiteral { elements } => elements.get(next).copied(),
                _ => None,
            };
        };
        if let Some(child) = child {
            if child.0 >= cursor.id.0 {
                return Err(invalid(at));
            }
            if depth == MAX_NESTING {
                return Err(failure("affected HIR expression depth limit exceeded", at));
            }
            frames[depth] = Some(ExprCursor { id: child, next: 0 });
            depth = add(depth, 1, at)?;
        } else {
            frames[depth - 1] = None;
            depth -= 1;
        }
    }
    Ok(())
}

/// Capacity arithmetic primitive, not a semantic/admission witness. The caller
/// must derive this exact request from a prepaid immutable plan before reserve.
#[derive(Clone, Copy, Debug)]
pub(super) struct Capacity {
    slots: usize,
    bytes: usize,
    width: usize,
}
impl Capacity {
    pub(super) fn new<T>(slots: usize, prepaid: usize, at: Span) -> Result<Self, Box<Diagnostic>> {
        let bytes = mul(slots, size_of::<T>(), at)?;
        admit(0, bytes, prepaid, at)?;
        Ok(Self {
            slots,
            bytes,
            width: size_of::<T>(),
        })
    }
    fn coexist<T>(
        old_capacity: usize,
        new_capacity: usize,
        at: Span,
    ) -> Result<usize, Box<Diagnostic>> {
        mul(add(old_capacity, new_capacity, at)?, size_of::<T>(), at)
    }
    pub(super) fn reserve<T>(
        self,
        allocator: &mut Allocator,
        mut values: Vec<T>,
        at: Span,
        label: &'static str,
    ) -> Result<Vec<T>, Box<Diagnostic>> {
        if self.width != size_of::<T>()
            || values.len() > self.slots
            || values.capacity() > self.slots
        {
            return Err(failure("affected HIR capacity exceeds prepaid request", at));
        }
        // try_reserve_exact takes additional relative to LEN, not capacity.
        let additional = self
            .slots
            .checked_sub(values.len())
            .ok_or_else(|| invalid(at))?;
        allocator
            .vector_exact(&mut values, additional, label)
            .map_err(|failure_kind| {
                failure(
                    match failure_kind {
                        ReserveFailure::Overflow => "affected HIR size overflow",
                        ReserveFailure::Allocation => "affected HIR allocation failed",
                    },
                    at,
                )
            })?;
        self.check_observed(values.capacity(), at)?;
        Ok(values)
    }
    pub(super) fn check_observed(self, capacity: usize, at: Span) -> Result<(), Box<Diagnostic>> {
        if capacity > self.slots {
            Err(failure("affected HIR capacity exceeds prepaid request", at))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
#[path = "hir_budget_tests.rs"]
mod tests;

/// Fixed layout receipts only; this never returns a plan, owner or paid account.
#[cfg(test)]
pub(super) fn output_preflight_carrier_layouts() -> [(usize, usize); 6] {
    use std::mem::align_of;
    [
        (size_of::<HirCounts>(), align_of::<HirCounts>()),
        (size_of::<HirPlan>(), align_of::<HirPlan>()),
        (
            size_of::<PlanReturnEnvelope>(),
            align_of::<PlanReturnEnvelope>(),
        ),
        (
            size_of::<BuiltinPreflightCarriers>(),
            align_of::<BuiltinPreflightCarriers>(),
        ),
        (
            size_of::<CandidatePreflightCarriers>(),
            align_of::<CandidatePreflightCarriers>(),
        ),
        (
            size_of::<ProductionBuiltinPreflightCarriers>(),
            align_of::<ProductionBuiltinPreflightCarriers>(),
        ),
    ]
}

/// Live legacy vectors may have grown beyond their initialized row counts.
/// Admit their observable spare payload at conversion association, after the
/// AST-derived row plan but before the new tracker reserve. Every container and
/// row inspection spends this owner's existing meter; no allocation or cache.
pub(super) struct CapacityExcess<'a> {
    work: &'a WorkMeter,
    origin: Span,
    bytes: usize,
}
impl<'a> CapacityExcess<'a> {
    pub(super) fn new(work: &'a WorkMeter, origin: Span) -> Self {
        Self {
            work,
            origin,
            bytes: 0,
        }
    }
    pub(super) fn row(&self) -> Result<(), Box<Diagnostic>> {
        self.work
            .debit(1, self.origin, "conversion retained capacity row")
    }
    pub(super) fn vector<T>(&mut self, values: &Vec<T>) -> Result<(), Box<Diagnostic>> {
        self.row()?;
        let excess = values
            .capacity()
            .checked_sub(values.len())
            .ok_or_else(|| invalid(self.origin))?;
        self.bytes = add(
            self.bytes,
            mul(excess, size_of::<T>(), self.origin)?,
            self.origin,
        )?;
        Ok(())
    }
    pub(super) fn finish(self) -> usize {
        self.bytes
    }
}

#[cfg(test)]
mod experimental_suffix_tests {
    use super::*;
    use crate::frontend::{
        declaration_index::{collect_originals, IndexLimits, SourceOwner},
        project::{ProjectLimits, ProjectSources},
    };

    #[test]
    fn bytebuf_hir_suffix_requires_the_actual_admitted_catalog() {
        struct Fixture(std::path::PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                std::fs::remove_dir_all(&self.0).unwrap();
            }
        }
        let fixture = Fixture(
            std::env::temp_dir().join(format!("oxid-admitted-hir-suffix-{}", std::process::id())),
        );
        std::fs::create_dir(&fixture.0).unwrap();
        let path = fixture.0.join("main.ox");
        for (imports, experimental, legacy, parameters) in [
            ("", 0, 0, 0),
            ("use alloc::bytes::ByteBuf;", 0, 0, 0),
            ("use alloc::bytes::new;", 1, 0, 0),
            (
                "use alloc::bytes::new;use alloc::bytes::len;use alloc::bytes::try_reserve;",
                3,
                0,
                3,
            ),
            (
                "use alloc::bytes::new;use alloc::bytes::len;use alloc::bytes::capacity;
                 use alloc::bytes::try_reserve;use alloc::bytes::try_push;
                 use alloc::bytes::try_extend;use alloc::bytes::try_resize;
                 use alloc::bytes::truncate;use std::io::read_some;use std::io::write_some;
                 use std::io::read_stdin;use std::io::write_stdout;",
                10,
                2,
                17,
            ),
        ] {
            std::fs::write(
                &path,
                format!("{imports} enum Marker{{End}} fn main()->i32{{return 0;}}"),
            )
            .unwrap();
            let project =
                ProjectSources::load_typed(path.to_str().unwrap(), ProjectLimits::default())
                    .unwrap();
            let work = WorkMeter::default();
            let mut allocator = Allocator::default();
            let index = collect_originals(
                SourceOwner::project(&project),
                IndexLimits::default(),
                &work,
                &mut allocator,
            )
            .unwrap()
            .finish(&work, &mut allocator)
            .unwrap();
            assert_eq!(index.builtin_set().experimental().functions(), experimental);
            let at = index.sources().eof();
            let plan = preflight_current_hir(&index, &work).unwrap().unwrap();
            assert_eq!(plan.counts.functions, 1);
            assert_eq!(plan.counts.signatures, 1 + experimental + legacy);
            assert_eq!(plan.counts.parameters, parameters);
            let base = HirPlan::calculate_with_experimental(plan.counts, at, experimental).unwrap();
            let ordinary = HirPlan::calculate(
                HirCounts {
                    signatures: 1,
                    parameters: 0,
                    ..plan.counts
                },
                at,
            )
            .unwrap();
            assert_eq!(
                base.resolved - ordinary.resolved,
                (experimental + legacy) * size_of::<Signature>()
                    + parameters * size_of::<ParameterTy>()
            );
            assert_eq!(base.typed, ordinary.typed);
            assert_eq!(base.staging, ordinary.staging);
            assert_eq!(base.typeck_scratch, ordinary.typeck_scratch);
            assert_eq!(
                base.resolver_scratch - ordinary.resolver_scratch,
                (experimental + legacy)
                    * (size_of::<Vec<ParameterTy>>()
                        + resolve::builtin_signature_carrier_bytes()
                        + size_of::<BuiltinPreflightCarriers>())
            );
            assert_eq!(
                HirPlan::calculate(plan.counts, at).is_err(),
                experimental + legacy > 2
            );
            let too_many = HirCounts {
                signatures: plan.counts.functions + experimental + 3,
                ..plan.counts
            };
            assert_eq!(
                HirPlan::calculate_with_experimental(too_many, at, experimental)
                    .unwrap_err()
                    .code,
                "E0500"
            );
            if experimental != 0 {
                let missing = HirCounts {
                    signatures: plan.counts.functions + experimental - 1,
                    ..plan.counts
                };
                assert_eq!(
                    HirPlan::calculate_with_experimental(missing, at, experimental)
                        .unwrap_err()
                        .code,
                    "E0500"
                );
            }
            assert!(HirPlan::calculate_with_experimental(
                plan.counts,
                at,
                crate::frontend::builtin_catalog::experimental::Function::ALL.len() + 1
            )
            .is_err());
            let remaining = MAX_HIR_BYTES - plan.total;
            assert_eq!(plan.with_dynamic(remaining, at).unwrap(), MAX_HIR_BYTES);
            assert_eq!(
                plan.with_dynamic(remaining + 1, at).unwrap_err().code,
                "E0400"
            );
        }
    }
}

#[cfg(test)]
mod process_suffix_tests {
    use super::*;
    use crate::frontend::builtin_catalog::{experimental, termination, BuiltinItem, BuiltinSet};

    #[test]
    fn process_signature_counts_require_the_separate_authenticated_inventory() {
        let at = Span {
            file: crate::frontend::source::SourceFileId(0),
            start: 0,
            end: 0,
        };
        let all = termination::Function::ALL
            .into_iter()
            .fold(BuiltinSet::None, |set, item| {
                set.admit(BuiltinItem::Process(item))
            });
        for process in [
            BuiltinSet::None.admit(BuiltinItem::Process(termination::Function::Enable)),
            BuiltinSet::None.admit(BuiltinItem::Process(termination::Function::Requested)),
            BuiltinSet::None
                .admit(BuiltinItem::Process(termination::Function::Enable))
                .admit(BuiltinItem::Process(termination::Function::Requested)),
            all,
        ] {
            for with_old_functions in [false, true] {
                let mut inventory = process;
                if with_old_functions {
                    for item in experimental::Item::ALL {
                        inventory = inventory.admit(BuiltinItem::Experimental(item));
                    }
                }
                let old = inventory.experimental().functions();
                let counts = HirCounts {
                    functions: 1,
                    signatures: 1 + old + inventory.process().count(),
                    ..Default::default()
                };
                let plan = HirPlan::calculate_with_process(counts, at, old, 0, inventory).unwrap();
                assert_eq!(plan.counts.signatures, counts.signatures);
                assert!(
                    HirPlan::calculate_with_process(counts, at, old, 0, inventory.legacy())
                        .is_err()
                );
                assert!(
                    HirPlan::calculate_with_process(
                        HirCounts {
                            signatures: counts.signatures + 1,
                            ..counts
                        },
                        at,
                        old,
                        0,
                        inventory
                    )
                    .is_err(),
                    "an extra descriptor cannot borrow either family's authority"
                );
                assert!(HirPlan::calculate_with_process(
                    HirCounts {
                        signatures: counts.signatures - 1,
                        ..counts
                    },
                    at,
                    old,
                    0,
                    inventory
                )
                .is_err());
                assert!(
                    HirPlan::calculate_with_process(counts, at, old + 1, 0, inventory).is_err(),
                    "an unauthenticated old-family count cannot absorb a process row"
                );
                let one_over_old = experimental::Function::ALL.len() + 1;
                assert!(
                    HirPlan::calculate_with_process(counts, at, one_over_old, 0, inventory)
                        .is_err()
                );
            }
        }
        assert_eq!(experimental::Function::ALL.len(), 48);
        let outside = experimental::Function::ALL.len() + 1;
        assert!(
            HirPlan::calculate_with_vectors(
                HirCounts {
                    functions: 1,
                    signatures: 1 + outside,
                    ..Default::default()
                },
                at,
                outside,
                0
            )
            .is_err(),
            "the count-only entry still rejects a row outside the file and buffer catalog"
        );
    }
}
