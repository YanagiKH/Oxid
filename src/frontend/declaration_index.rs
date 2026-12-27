//! One private declaration, import and permission implementation for both routes.
//! No linked execution witness is constructed in this module.
#![allow(dead_code)] // Private ProjectCandidate qualification precedes activation.

pub(in crate::frontend) mod editor_completion;
mod enum_views;
mod generics;
pub(super) use generics::SessionTypes;
mod resource;
mod sealed;
mod source_owner;
#[cfg(test)]
mod u8_integration_tests;
mod u8_reservation;
pub(super) use source_owner::SourceOwner;
#[cfg(test)]
mod builtin_tests;
#[cfg(test)]
mod enum_query_tests;
#[cfg(test)]
mod enum_tests;
#[cfg(test)]
mod tests;
use super::{
    ast,
    builtin_catalog::{
        experimental, owned_vector, termination, vector, BuiltinEnum, BuiltinFunction, BuiltinItem,
        BuiltinSet, DeclarationOrigin,
    },
    diagnostic::Diagnostic,
    hir::{DefId, Ty},
    oir::owned_types::{
        AggregateTy, BorrowKind, BorrowedTy, EnumId, FieldId, FixedArrayTy, ParameterTy, RecordId,
        ValueTy, VariantId,
    },
    owned_diagnostic,
    project::{
        budget::{Allocator, ReserveFailure},
        EnumAstKey, FunctionAstKey, ItemPathRef, ModuleId, ProjectSources, QualifiedPathRef,
        RecordAstKey, SyntaxFlavor,
    },
    source::{SourceFile, SourceFileId, SourceView, Span},
};
pub(super) use enum_views::{EnumVariantCounts, EnumView, NominalId, VariantView};
use resource::{add, allocate, allocate_exact, compact, compare_bytes, merge_sort};
#[cfg(test)]
pub(super) use resource::{
    AliasObservation, NominalAliasObservation, Observation, SeenObservation,
};
pub(super) use resource::{Counts, IndexLimits, IndexPlan, WorkMeter};

/// Semantic observations describe the selected source pipeline. WorkEvent,
/// spent work, work limits and allocator traces describe every actual attempt.
/// This guard changes only test telemetry; it does not exist in production.
#[cfg(test)]
pub(in crate::frontend) struct SemanticObservationTransaction<'w> {
    work: &'w WorkMeter,
    enabled: bool,
    original_start: usize,
    candidate_start: Option<(usize, &'static str)>,
}
#[cfg(test)]
impl SemanticObservationTransaction<'_> {
    pub fn candidate_started(&mut self) {
        if !self.enabled {
            return;
        }
        assert!(self.candidate_start.is_none());
        let observations = self.work.observations.borrow();
        let phase = observations
            .iter()
            .rev()
            .find_map(|event| match event {
                Observation::Phase(phase) => Some(*phase),
                _ => None,
            })
            .expect("the original source attempt must observe its phase");
        self.candidate_start = Some((observations.len(), phase));
    }

    pub fn candidate_selected(&mut self) {
        if !self.enabled {
            return;
        }
        let (original_end, _) = self
            .candidate_start
            .take()
            .expect("semantic candidate must be started before selection");
        drop(
            self.work
                .observations
                .borrow_mut()
                .drain(self.original_start..original_end),
        );
    }
}
#[cfg(test)]
impl Drop for SemanticObservationTransaction<'_> {
    fn drop(&mut self) {
        if !self.enabled {
            return;
        }
        if let Some((original_end, original_phase)) = self.candidate_start {
            // Restore the private cursor through its ordinary phase primitive,
            // then remove both the abandoned suffix and this transient reset.
            self.work.phase(original_phase);
            self.work.observations.borrow_mut().truncate(original_end);
        }
    }
}
#[cfg(test)]
impl WorkMeter {
    pub fn semantic_observation_transaction(&self) -> SemanticObservationTransaction<'_> {
        let enabled = self.observing();
        SemanticObservationTransaction {
            work: self,
            enabled,
            original_start: if enabled {
                self.observations.borrow().len()
            } else {
                0
            },
            candidate_start: None,
        }
    }
}

#[cfg(test)]
pub(super) use sealed::collect_owned_vector_candidate;
pub(super) use sealed::collect_owned_vector_candidate_with_imports;
pub(in crate::frontend) use sealed::process_lookup_carrier_bytes;
#[cfg(test)]
pub(super) use sealed::{
    collect_builtin_candidate, collect_closed, collect_enum_candidate, collect_output_candidate,
    collect_std_closed,
};
pub(super) use sealed::{collect_originals, DeclarationFacts, DeclarationIndex};
use sealed::{BuiltinAdmission, CandidateOrigin};
use std::{cmp::Ordering, fmt, mem::size_of};

const NONE: u32 = u32::MAX;
const BUILTIN_CONFLICT: u32 = u32::MAX - 1;
const FUNCTION: u32 = 0;
const RECORD: u32 = 1;
const MODULE: u32 = 2;
const ENUM: u32 = 3;
const KIND_MASK: u32 = 3;
const PUBLIC: u32 = 4;

/// One preorder containment predicate for executable and editor namespaces.
fn module_contains(root: usize, subtree_end: usize, module: usize) -> bool {
    root <= module && module < subtree_end
}

/// Both alias lanes share the original-row prefix and checked builtin suffix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DeclarationHandle(u32);
const NO_DECLARATION: DeclarationHandle = DeclarationHandle(NONE);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeclarationProjection {
    SourceOriginal(u32),
    Builtin(BuiltinItem),
}

fn diagnostic(
    code: &'static str,
    stage: &'static str,
    message: &'static str,
    at: Span,
) -> Box<Diagnostic> {
    owned_diagnostic::diagnostic(code, stage, format_args!("{message}"), Some(at))
}
/// Check the origin before specialization. Even unused generic declarations
/// may only reborrow the named parameter or a path through its fields.
pub(super) fn returned_path(
    sources: SourceOwner<'_>,
    ast: &ast::Program,
    f: &ast::Function,
    work: &WorkMeter,
) -> Result<Span, Box<Diagnostic>> {
    work.debit(
        4 + u64::from(usize::BITS),
        f.result.span,
        "reference result",
    )?;
    let invalid = || {
        diagnostic(
            "E0312",
            "resolve",
            "a reference result must return the parameter or one of its fields directly",
            f.result.span,
        )
    };
    let [param] = f.params.as_slice() else {
        return Err(invalid());
    };
    let [body] = f.blocks.as_slice() else {
        return Err(invalid());
    };
    let [stmt] = body.body.as_slice() else {
        return Err(invalid());
    };
    let ast::StmtKind::Return(Some(value)) = stmt.kind else {
        return Err(invalid());
    };
    let expression = ast.expressions.get(value.0).ok_or_else(invalid)?;
    let ast::ExprKind::Borrow {
        name,
        forwarded: true,
        mutable,
    } = expression.kind
    else {
        return Err(invalid());
    };
    let start = ast
        .tokens
        .partition_point(|token| token.span.end <= name.start);
    let root = ast.tokens.get(start).ok_or_else(invalid)?.span;
    if sources.text(root)? != sources.text(param.name)? {
        return Err(diagnostic(
            "E0312",
            "resolve",
            "return a path rooted in the reference parameter",
            root,
        ));
    }
    if param.ty.named_reference_mode() != Some(mutable)
        || f.result.named_reference_mode() != Some(mutable)
    {
        return Err(diagnostic(
            "E0312",
            "resolve",
            "the parameter, return type and returned path must use the same borrow mode",
            expression.span,
        ));
    }
    Ok(expression.span)
}

fn bad(at: Span) -> Box<Diagnostic> {
    diagnostic(
        "E0500",
        "resolve-project",
        "invalid declaration index source or identity",
        at,
    )
}
fn resource(message: &'static str, at: Span) -> Box<Diagnostic> {
    diagnostic("E0400", "resolve-project", message, at)
}
fn overflow(at: Span) -> Box<Diagnostic> {
    resource("declaration index count overflow", at)
}
fn duplicate(at: Span, previous: Span) -> Box<Diagnostic> {
    owned_diagnostic::secondary(
        diagnostic(
            "E0201",
            "resolve",
            "duplicate binding; shadowing is unavailable in typed-preview",
            at,
        ),
        previous,
        format_args!("first declared here"),
    )
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct CompactSpan {
    file: u32,
    start: u32,
    end: u32,
}
impl CompactSpan {
    fn new(span: Span) -> Result<Self, Box<Diagnostic>> {
        Ok(Self {
            file: compact(span.file.0, span)?,
            start: compact(span.start, span)?,
            end: compact(span.end, span)?,
        })
    }
    fn span(self) -> Span {
        Span {
            file: SourceFileId(self.file as usize),
            start: self.start as usize,
            end: self.end as usize,
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct OriginalRow {
    name: CompactSpan,
    owner: u32,
    target: u32,
    flags: u32,
    domain: u32,
    restrictor: u32,
    conflict: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct FunctionRow {
    file: u32,
    local_function: u32,
    original: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct RecordRow {
    file: u32,
    local_record: u32,
    original: u32,
    field_start: u32,
    field_len: u32,
    first_private: u32,
    construction_domain: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct FieldRow {
    name: CompactSpan,
    domain: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct EnumRow {
    file: u32,
    local_enum: u32,
    original: u32,
    variant_start: u32,
    variant_len: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct VariantRow {
    name: CompactSpan,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct ModuleRow {
    parent: u32,
    subtree_end: u32,
    original: u32,
    function_base: u32,
    function_len: u32,
    record_base: u32,
    record_len: u32,
    enum_base: u32,
    enum_len: u32,
    original_start: u32,
    original_len: u32,
    import_start: u32,
    import_len: u32,
    domain: u32,
    restrictor: u32,
    child_start: u32,
    child_len: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct ImportRow {
    module: u32,
    file: u32,
    local_import: u32,
    alias_group: u32,
    target_group: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct AliasCell {
    // Original-row identity (RECORD or ENUM), never a record-table ordinal.
    type_target: DeclarationHandle,
    value_target: DeclarationHandle,
    type_first_import: u32,
    value_first_import: u32,
}
impl Default for AliasCell {
    fn default() -> Self {
        Self {
            type_target: NO_DECLARATION,
            value_target: NO_DECLARATION,
            type_first_import: NONE,
            value_first_import: NONE,
        }
    }
}
#[repr(C)]
#[derive(Clone, Copy, Debug)]
struct SeenCell {
    type_first_import: u32,
    value_first_import: u32,
}
impl Default for SeenCell {
    fn default() -> Self {
        Self {
            type_first_import: NONE,
            value_first_import: NONE,
        }
    }
}
const _: () = {
    assert!(size_of::<OriginalRow>() == 36);
    assert!(size_of::<FunctionRow>() == 12);
    assert!(size_of::<RecordRow>() == 28);
    assert!(size_of::<FieldRow>() == 16);
    assert!(size_of::<ModuleRow>() == 68);
    assert!(size_of::<EnumRow>() == 20);
    assert!(size_of::<VariantRow>() == 12);
    assert!(size_of::<ImportRow>() == 20);
    assert!(size_of::<AliasCell>() == 16);
    assert!(size_of::<SeenCell>() == 8);
};

#[derive(Debug)]
struct Tables<'s> {
    sources: SourceOwner<'s>,
    originals: Vec<OriginalRow>,
    original_order: Vec<u32>,
    functions: Vec<FunctionRow>,
    records: Vec<RecordRow>,
    fields: Vec<FieldRow>,
    enums: Vec<EnumRow>,
    variants: Vec<VariantRow>,
    modules: Vec<ModuleRow>,
    children: Vec<u32>,
    imports: Vec<ImportRow>,
    aliases: Vec<AliasCell>,
    alias_order: Vec<u32>,
    root_main: u32,
    candidate_source_origin: CandidateOrigin,
    has_element_ranges: bool,
    builtins: BuiltinAdmission<'s>,
}
#[derive(Debug)]
struct Scratch {
    merge: Vec<u32>,
    targets: Vec<u32>,
    seen: Vec<SeenCell>,
    next_child: Vec<u32>,
}
// Explicit state ledger: conservative sum of nonoverlapping phase state plus
// two complete prepared nominal-name arrays. Rows are allocation-free.
// Conservative explicit fixed-state envelope. The 128-word bank covers scalar
// item handles, counters, ranges and formatter arithmetic; row copies and other
// association handles are listed separately. Disjoint build/query/format phases are deliberately
// summed, except the explicitly named u8 reservation/preflight phase overlay
// on the noncoexisting prepared-name pair and the collector/query overlay below.
// No counter-bank credit is taken.
// Test-only event Vec headers/payloads are excluded.
// The prior absolute record/callee -> select -> absolute_endpoint -> segments
// chain has four by-value ItemPathRef handles (20 measured words). Name that
// inherited obligation inside the unchanged 128-word bank. The other 108 words
// retain the historical scalar/range/arithmetic envelope; this change does not
// independently re-prove that older bank's complete slot-level occupancy.
const ITEM_HANDLE_WORDS: usize = size_of::<[ItemPathRef; 4]>() / size_of::<usize>();
const PREPARED_OR_RESERVATION: usize = {
    let pair = 2 * size_of::<PreparedTypeName<'static>>();
    if u8_reservation::PHASE_BYTES > pair {
        u8_reservation::PHASE_BYTES
    } else {
        pair
    }
};
// The table and the independent admission temporary both retain this carrier.
pub(in crate::frontend) const FILE_ADMISSION_CARRIER_GROWTH: usize =
    size_of::<BuiltinAdmission<'static>>() - 32;
// For one index, sealed::collect moves its non-Copy admission local into Tables
// before returning DeclarationFacts. Only that returned owner (or its finished
// DeclarationIndex) can create a QuerySession. Their complete standalone
// carriers therefore do not coexist. Tables and its own admission remain fully
// charged independently; this overlay takes no credit from either carrier.
const ADMISSION_OR_QUERY_SESSION: usize = {
    let admission = size_of::<BuiltinAdmission<'static>>();
    let query = size_of::<QuerySession<'static, 'static>>();
    if admission > query {
        admission
    } else {
        query
    }
};
// Preserve the pre-vector carrier bank and price complete current header growth
// separately. These mirrors are accounting types, never constructor authority.
#[allow(dead_code)]
#[repr(C, align(8))]
struct PreVectorBuiltinAdmission<'s> {
    anchors: [u32; 9],
    experimental: [u8; 4],
    source: std::marker::PhantomData<&'s Span>,
}
#[allow(dead_code)]
struct PreVectorTables<'s> {
    sources: SourceOwner<'s>,
    originals: Vec<OriginalRow>,
    original_order: Vec<u32>,
    functions: Vec<FunctionRow>,
    records: Vec<RecordRow>,
    fields: Vec<FieldRow>,
    enums: Vec<EnumRow>,
    variants: Vec<VariantRow>,
    modules: Vec<ModuleRow>,
    children: Vec<u32>,
    imports: Vec<ImportRow>,
    aliases: Vec<AliasCell>,
    alias_order: Vec<u32>,
    root_main: u32,
    candidate_source_origin: CandidateOrigin,
    builtins: PreVectorBuiltinAdmission<'s>,
}
const PRE_VECTOR_ADMISSION_OR_QUERY: usize = {
    let admission = size_of::<PreVectorBuiltinAdmission<'static>>();
    let query = size_of::<QuerySession<'static, 'static>>();
    if admission > query {
        admission
    } else {
        query
    }
};
const VECTOR_INDEX_HEADER_GROWTH: usize = size_of::<Tables<'static>>()
    - size_of::<PreVectorTables<'static>>()
    + ADMISSION_OR_QUERY_SESSION
    - PRE_VECTOR_ADMISSION_OR_QUERY;
// New counted syntax controls have a separate exact typed row. The historical
// 4096-byte bank is not enlarged or treated as spare room for these roles. The
// source-authentication cursor is added only when the same paid walk reports a
// source-backed slice; both additions remain subject to the unchanged IndexLimits.
const SYNTAX_FEATURE_CONTROL_BYTES: usize = ast::SYNTAX_FEATURE_CONTROL_BYTES
    + size_of::<usize>() // supplemental syntax_scratch subtotal
    + size_of::<usize>() // combined fixed_scratch subtotal
    + size_of::<[Option<usize>; 2]>(); // checked subtotal result transports
const FIXED_SCRATCH: usize = size_of::<Scratch>()
    + size_of::<IndexPlan>()
    + size_of::<Counts>()
    + size_of::<PreVectorTables<'static>>()
    + size_of::<[u32; 33]>() * 3
    + size_of::<ImportTxn>()
    + PREPARED_OR_RESERVATION
    + size_of::<[ItemPathRef; 4]>()
    + size_of::<[usize; 128 - ITEM_HANDLE_WORDS]>()
    + size_of::<[u64; 2]>()
    + size_of::<IndexLimits>()
    + size_of::<SourceOwner<'static>>()
    // The checked path view and its full associated handle coexist at query sites.
    + size_of::<source_owner::QualifiedPathView<'static>>()
    + size_of::<super::project::QualifiedPathRef>()
    + size_of::<OriginalRow>()
    + size_of::<ModuleRow>()
    + size_of::<FunctionRow>()
    + size_of::<RecordRow>()
    + size_of::<FieldRow>()
    + size_of::<EnumRow>()
    + size_of::<VariantRow>()
    + size_of::<EnumAstKey>()
    + size_of::<NominalId>()
    + size_of::<Option<CompactSpan>>()
    + size_of::<Option<EnumView<'static>>>()
    + size_of::<Option<VariantView<'static>>>()
    + size_of::<EnumVariantCounts<'static>>()
    + size_of::<sealed::EnumSourceCounts<'static>>()
    // Record inventory remains live while enum count admission returns its summary.
    + size_of::<super::oir::owned_types::DeclarationUsage>()
    + size_of::<super::oir::owned_types::EnumUsage>()
    + size_of::<ImportRow>()
    + size_of::<AliasCell>()
    + size_of::<SeenCell>()
    + size_of::<[Span; 4]>()
    // Complete fallible query results may coexist with legacy wrapper returns.
    + size_of::<Result<AbsolutePrefix, Box<Diagnostic>>>()
    + size_of::<Result<QualifiedValueEndpoint, Box<Diagnostic>>>()
    + size_of::<Result<NominalExposure, Box<Diagnostic>>>()
    // The nominal request and reverse-map validation result can coexist.
    + size_of::<Result<NominalId, Box<Diagnostic>>>()
    // The shared nominal helper borrows a handle rather than making a fifth copy.
    + size_of::<&ItemPathRef>()
    // Complete collector/query carriers share only their disjoint phase slot.
    + PRE_VECTOR_ADMISSION_OR_QUERY
    + size_of::<Result<DeclarationProjection, Box<Diagnostic>>>()
    + size_of::<Result<Option<DeclarationHandle>, Box<Diagnostic>>>()
    + size_of::<Result<BuiltinItem, Box<Diagnostic>>>()
    + size_of::<Option<&ast::EnumDecl>>()
    + size_of::<Option<&ast::EnumVariantSyntax>>()
    // Target grouping now holds two complete root-bearing path views.
    + size_of::<source_owner::QualifiedPathView<'static>>()
    // Std walk report and checked source-order inventory cursor.
    + size_of::<bool>()
    + size_of::<u32>()
    + size_of::<super::parser::StdImportPolicy>()
    + size_of::<Result<DeclarationOrigin, Box<Diagnostic>>>()
    + size_of::<[usize; 2]>()
    // Prepared display safely projects one checked span; Option<&str> and its
    // consumed &str result have identical carriers and no boxed-error branch.
    + size_of::<Option<&str>>()
    // The two formerly zero-sized singleton selector arguments now each occupy
    // one byte. Direct finite branches avoid array iterators and optional-rank
    // transports in production index queries. No transport savings are credited.
    + size_of::<BuiltinEnum>()
    + size_of::<BuiltinFunction>();
#[cfg(test)]
const CURRENT_BASE_SCRATCH: usize = FIXED_SCRATCH
    + VECTOR_INDEX_HEADER_GROWTH
    + SYNTAX_FEATURE_CONTROL_BYTES
    + super::builtin_catalog::builtin_set_control_bytes();
const _: () = {
    assert!(size_of::<Tables<'static>>() >= size_of::<PreVectorTables<'static>>());
    assert!(ADMISSION_OR_QUERY_SESSION >= PRE_VECTOR_ADMISSION_OR_QUERY);
    assert!(FIXED_SCRATCH <= 4096);
    assert!(size_of::<[ItemPathRef; 4]>().is_multiple_of(size_of::<usize>()));
    assert!(ITEM_HANDLE_WORDS <= 128);
    // The existing four-Span envelope covers the legacy exposure return and use
    // origin (56 + 24 on the measured target). The generic nominal result above
    // is separate, so conversion does not borrow arbitrary counter-bank credit.
    assert!(
        size_of::<Result<Exposure, Box<Diagnostic>>>() + size_of::<Span>()
            <= size_of::<[Span; 4]>()
    );
};

#[derive(Clone, Copy, Debug)]
enum AbsolutePrefix {
    Module(ModuleId),
    Enumeration(u32), // The visible enum original, not a module/record ordinal.
}

impl<'s> Tables<'s> {
    fn builtin_anchor(&self, import: u32) -> Result<&'s Span, Box<Diagnostic>> {
        let import = self.import(import)?;
        let view = self.sources.import_path(QualifiedPathRef {
            file: import.span.file,
            path: import.path,
        })?;
        view.segments()
            .last()
            .ok_or_else(|| bad(self.sources.eof()))
    }
    fn require_current_source_pipeline(&self) -> Result<(), Box<Diagnostic>> {
        if let Some(origin) = self.candidate_source_origin.span() {
            return Err(diagnostic(
                "E0101",
                "resolve",
                if self.candidate_source_origin.is_builtin() {
                    "builtin source syntax is unavailable"
                } else if matches!(
                    self.candidate_source_origin,
                    CandidateOrigin::OwnedVectorPlan(_)
                ) {
                    "owned record vector source admission is unavailable"
                } else {
                    "enum source syntax is unavailable"
                },
                origin,
            ));
        }
        Ok(())
    }
    fn require_no_builtin_candidate(&self) -> Result<(), Box<Diagnostic>> {
        if self.candidate_source_origin.is_builtin() || self.builtins.set() != BuiltinSet::None || {
            #[cfg(test)]
            {
                matches!(self.candidate_source_origin, CandidateOrigin::Output(_))
            }
            #[cfg(not(test))]
            {
                false
            }
        } {
            return Err(diagnostic(
                "E0101",
                "resolve",
                "builtin source syntax is unavailable",
                self.candidate_source_origin
                    .span()
                    .unwrap_or(self.sources.eof()),
            ));
        }
        Ok(())
    }
    fn require_builtin_candidate_pipeline(&self) -> Result<(), Box<Diagnostic>> {
        let admitted = self.candidate_source_origin.is_builtin();
        #[cfg(test)]
        let admitted = admitted || self.is_output_candidate_pipeline();
        if !admitted {
            return Err(bad(self.sources.eof()));
        }
        Ok(())
    }
    #[cfg(test)]
    fn is_output_candidate_pipeline(&self) -> bool {
        matches!(self.candidate_source_origin, CandidateOrigin::Output(_))
    }
    #[cfg(test)]
    fn require_output_candidate_pipeline(&self) -> Result<(), Box<Diagnostic>> {
        if self.is_output_candidate_pipeline() {
            Ok(())
        } else {
            Err(bad(self.sources.eof()))
        }
    }
    fn experimental_rank(&self, item: experimental::Item) -> Result<usize, Box<Diagnostic>> {
        let set = self.builtins.set();
        if !set.experimental().contains(item) {
            return Err(bad(self.sources.eof()));
        }
        if let Some(enumeration) = item.enumeration() {
            set.experimental_enum_rank(enumeration)
                .ok_or_else(|| bad(self.sources.eof()))
        } else if let Some(function) = item.function() {
            set.experimental_function_rank(function)
                .map(|rank| set.extra_enums() + rank)
                .ok_or_else(|| bad(self.sources.eof()))
        } else {
            Ok(set.extra_enums()
                + set.extra_functions()
                + usize::from(
                    item == experimental::Item::File
                        && set.experimental().contains(experimental::Item::ByteBuf),
                ))
        }
    }
    fn builtin_handle(&self, item: BuiltinItem) -> Result<DeclarationHandle, Box<Diagnostic>> {
        let extra = match item {
            BuiltinItem::Enum(item) if self.builtins.set().contains_enum(item) => match item {
                BuiltinEnum::ReadStatus => 0,
                BuiltinEnum::WriteStatus => {
                    usize::from(self.builtins.set().contains_enum(BuiltinEnum::ReadStatus))
                }
            },
            BuiltinItem::Function(item) if self.builtins.set().contains_function(item) => {
                self.builtins.set().extra_enums()
                    + match item {
                        BuiltinFunction::ReadStdin => 0,
                        BuiltinFunction::WriteStdout => usize::from(
                            self.builtins
                                .set()
                                .contains_function(BuiltinFunction::ReadStdin),
                        ),
                    }
            }
            BuiltinItem::Experimental(item) => self.experimental_rank(item)?,
            BuiltinItem::Process(item) => {
                let set = self.builtins.set();
                set.extra_enums()
                    + set.extra_functions()
                    + usize::from(set.experimental().contains(experimental::Item::ByteBuf))
                    + usize::from(set.experimental().contains(experimental::Item::File))
                    + set.vector_templates()
                    + set.experimental().owned_vector_templates()
                    + usize::from(set.contains_vector(vector::Item::Vec))
                    + set
                        .process()
                        .rank(item)
                        .ok_or_else(|| bad(self.sources.eof()))?
            }
            BuiltinItem::Vector(item) if self.builtins.set().contains_vector(item) => {
                let set = self.builtins.set();
                set.extra_enums()
                    + set.extra_functions()
                    + usize::from(set.experimental().contains(experimental::Item::ByteBuf))
                    + usize::from(set.experimental().contains(experimental::Item::File))
                    + set
                        .experimental()
                        .vector_item_rank(item)
                        .ok_or_else(|| bad(self.sources.eof()))?
            }
            _ => return Err(bad(self.sources.eof())),
        };
        let target = self
            .originals
            .len()
            .checked_add(extra)
            .ok_or_else(|| overflow(self.sources.eof()))?;
        Ok(DeclarationHandle(compact(target, self.sources.eof())?))
    }
    fn project_handle(
        &self,
        handle: DeclarationHandle,
    ) -> Result<DeclarationProjection, Box<Diagnostic>> {
        if (handle.0 as usize) < self.originals.len() {
            return Ok(DeclarationProjection::SourceOriginal(handle.0));
        }
        // All suffix totals were checked below the reserved compact sentinels
        // before allocation. There is no family iterator or optional rank state.
        if self.builtins.set().contains_enum(BuiltinEnum::ReadStatus)
            && handle.0 as usize == self.originals.len()
        {
            return Ok(DeclarationProjection::Builtin(BuiltinItem::Enum(
                BuiltinEnum::ReadStatus,
            )));
        }
        if self.builtins.set().contains_enum(BuiltinEnum::WriteStatus)
            && handle.0 as usize
                == self.originals.len()
                    + usize::from(self.builtins.set().contains_enum(BuiltinEnum::ReadStatus))
        {
            return Ok(DeclarationProjection::Builtin(BuiltinItem::Enum(
                BuiltinEnum::WriteStatus,
            )));
        }
        if self
            .builtins
            .set()
            .contains_function(BuiltinFunction::ReadStdin)
            && handle.0 as usize == self.originals.len() + self.builtins.set().extra_enums()
        {
            return Ok(DeclarationProjection::Builtin(BuiltinItem::Function(
                BuiltinFunction::ReadStdin,
            )));
        }
        if self
            .builtins
            .set()
            .contains_function(BuiltinFunction::WriteStdout)
            && handle.0 as usize
                == self.originals.len()
                    + self.builtins.set().extra_enums()
                    + usize::from(
                        self.builtins
                            .set()
                            .contains_function(BuiltinFunction::ReadStdin),
                    )
        {
            return Ok(DeclarationProjection::Builtin(BuiltinItem::Function(
                BuiltinFunction::WriteStdout,
            )));
        }
        let set = self.builtins.set();
        let vector_base = self.originals.len()
            + set.extra_enums()
            + set.extra_functions()
            + usize::from(set.experimental().contains(experimental::Item::ByteBuf))
            + usize::from(set.experimental().contains(experimental::Item::File));
        if !set.process().is_empty() {
            let process_base = vector_base
                + set.vector_templates()
                + set.experimental().owned_vector_templates()
                + usize::from(set.contains_vector(vector::Item::Vec));
            if let Some(item) = (handle.0 as usize)
                .checked_sub(process_base)
                .and_then(|rank| set.process().at(rank))
            {
                return Ok(DeclarationProjection::Builtin(BuiltinItem::Process(item)));
            }
        }
        if let Some(rank) = (handle.0 as usize).checked_sub(vector_base) {
            let item = set
                .experimental()
                .vector_item_at(rank)
                .ok_or_else(|| bad(self.sources.eof()))?;
            return Ok(DeclarationProjection::Builtin(BuiltinItem::Vector(item)));
        }
        for item in experimental::Item::ALL {
            if self.builtins.set().experimental().contains(item)
                && handle == self.builtin_handle(BuiltinItem::Experimental(item))?
            {
                return Ok(DeclarationProjection::Builtin(BuiltinItem::Experimental(
                    item,
                )));
            }
        }
        Err(bad(self.sources.eof()))
    }
    fn nominal_handle(&self, handle: DeclarationHandle) -> Result<NominalId, Box<Diagnostic>> {
        match self.project_handle(handle)? {
            DeclarationProjection::SourceOriginal(id) => self.nominal_original(id),
            DeclarationProjection::Builtin(BuiltinItem::Enum(item)) => Ok(NominalId::Enum(EnumId(
                self.enums.len()
                    + match item {
                        BuiltinEnum::ReadStatus => 0,
                        BuiltinEnum::WriteStatus => {
                            usize::from(self.builtins.set().contains_enum(BuiltinEnum::ReadStatus))
                        }
                    },
            ))),
            DeclarationProjection::Builtin(BuiltinItem::Experimental(item)) => {
                if item == experimental::Item::ByteBuf {
                    Ok(NominalId::ByteBuf)
                } else if item == experimental::Item::File {
                    Ok(NominalId::File)
                } else {
                    item.enumeration()
                        .and_then(|item| self.builtins.set().experimental_enum_rank(item))
                        .map(|rank| NominalId::Enum(EnumId(self.enums.len() + rank)))
                        .ok_or_else(|| bad(self.sources.eof()))
                }
            }
            DeclarationProjection::Builtin(BuiltinItem::Vector(vector::Item::Vec)) => {
                Ok(NominalId::Vector)
            }
            _ => Err(bad(self.sources.eof())),
        }
    }
    fn function_handle(&self, handle: DeclarationHandle) -> Result<DefId, Box<Diagnostic>> {
        match self.project_handle(handle)? {
            DeclarationProjection::SourceOriginal(id) => {
                let row = self.original(id)?;
                if row.flags & KIND_MASK != FUNCTION {
                    return Err(bad(row.name.span()));
                }
                let target = DefId(row.target as usize);
                if self
                    .functions
                    .get(target.0)
                    .is_none_or(|row| row.original != id)
                {
                    return Err(bad(self.sources.eof()));
                }
                Ok(target)
            }
            DeclarationProjection::Builtin(BuiltinItem::Function(item)) => Ok(DefId(
                self.functions.len()
                    + match item {
                        BuiltinFunction::ReadStdin => 0,
                        BuiltinFunction::WriteStdout => usize::from(
                            self.builtins
                                .set()
                                .contains_function(BuiltinFunction::ReadStdin),
                        ),
                    },
            )),
            DeclarationProjection::Builtin(BuiltinItem::Experimental(item)) => item
                .function()
                .and_then(|item| self.builtins.set().experimental_function_rank(item))
                .map(|rank| DefId(self.functions.len() + rank))
                .ok_or_else(|| bad(self.sources.eof())),
            DeclarationProjection::Builtin(BuiltinItem::Process(item)) => self
                .builtins
                .set()
                .process()
                .rank(item)
                .map(|rank| {
                    DefId(
                        self.functions.len()
                            + self.builtins.set().extra_template_functions()
                            + rank,
                    )
                })
                .ok_or_else(|| bad(self.sources.eof())),
            DeclarationProjection::Builtin(BuiltinItem::Vector(item))
                if item.owned_item().is_some() =>
            {
                let item = item.owned_item().ok_or_else(|| bad(self.sources.eof()))?;
                self.builtins
                    .set()
                    .experimental()
                    .owned_vector_item_rank(item)
                    .map(|rank| {
                        DefId(
                            self.functions.len()
                                + self.builtins.set().extra_functions()
                                + self.builtins.set().vector_templates()
                                + rank,
                        )
                    })
                    .ok_or_else(|| bad(self.sources.eof()))
            }
            DeclarationProjection::Builtin(BuiltinItem::Vector(item)) => item
                .operation()
                .and_then(|operation| self.builtins.set().vector_template_rank(operation))
                .map(|rank| DefId(self.functions.len() + rank))
                .ok_or_else(|| bad(self.sources.eof())),
            _ => Err(bad(self.sources.eof())),
        }
    }
    fn access_handle(
        &self,
        handle: DeclarationHandle,
        requester: ModuleId,
        work: &WorkMeter,
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        match self.project_handle(handle)? {
            DeclarationProjection::SourceOriginal(id) => {
                self.access_original(id, requester, work, at)
            }
            DeclarationProjection::Builtin(_) => {
                work.debit(1, at, "target permission")?;
                if !self.permission(NONE, requester, work, at)? {
                    return Err(bad(at));
                }
                Ok(())
            }
        }
    }
    fn nominal_original(&self, id: u32) -> Result<NominalId, Box<Diagnostic>> {
        let original = self.original(id)?;
        match original.flags & KIND_MASK {
            RECORD => {
                let row = self
                    .records
                    .get(original.target as usize)
                    .ok_or_else(|| bad(original.name.span()))?;
                if row.original != id {
                    return Err(bad(original.name.span()));
                }
                Ok(NominalId::Record(RecordId(original.target as usize)))
            }
            ENUM => {
                let row = self
                    .enums
                    .get(original.target as usize)
                    .ok_or_else(|| bad(original.name.span()))?;
                if row.original != id {
                    return Err(bad(original.name.span()));
                }
                Ok(NominalId::Enum(EnumId(original.target as usize)))
            }
            _ => Err(bad(original.name.span())),
        }
    }
    fn original_for_nominal(
        &self,
        nominal: NominalId,
        at: Span,
    ) -> Result<DeclarationHandle, Box<Diagnostic>> {
        if self.builtins.set().contains_enum(BuiltinEnum::ReadStatus)
            && nominal == NominalId::Enum(EnumId(self.enums.len()))
        {
            return self.builtin_handle(BuiltinItem::Enum(BuiltinEnum::ReadStatus));
        }
        if self.builtins.set().contains_enum(BuiltinEnum::WriteStatus)
            && nominal
                == NominalId::Enum(EnumId(
                    self.enums.len()
                        + usize::from(self.builtins.set().contains_enum(BuiltinEnum::ReadStatus)),
                ))
        {
            return self.builtin_handle(BuiltinItem::Enum(BuiltinEnum::WriteStatus));
        }
        if nominal == NominalId::File {
            return self.builtin_handle(BuiltinItem::Experimental(experimental::Item::File));
        }
        if nominal == NominalId::Vector {
            return self.builtin_handle(BuiltinItem::Vector(vector::Item::Vec));
        }
        if nominal == NominalId::ByteBuf {
            return self.builtin_handle(BuiltinItem::Experimental(experimental::Item::ByteBuf));
        }
        for item in experimental::Enumeration::ALL {
            if self
                .builtins
                .set()
                .experimental_enum_rank(item)
                .is_some_and(|rank| nominal == NominalId::Enum(EnumId(self.enums.len() + rank)))
            {
                return self.builtin_handle(BuiltinItem::Experimental(item.item()));
            }
        }
        let original = match nominal {
            NominalId::ByteBuf | NominalId::File | NominalId::Vector => None,
            NominalId::Record(id) => self.records.get(id.0).map(|row| row.original),
            NominalId::Enum(id) => self.enums.get(id.0).map(|row| row.original),
        }
        .ok_or_else(|| bad(at))?;
        if self.nominal_original(original)? != nominal {
            return Err(bad(at));
        }
        Ok(DeclarationHandle(original))
    }
    fn original(&self, id: u32) -> Result<&OriginalRow, Box<Diagnostic>> {
        self.originals
            .get(id as usize)
            .ok_or_else(|| bad(self.sources.eof()))
    }
    fn import(&self, id: u32) -> Result<&ast::ImportDecl, Box<Diagnostic>> {
        let row = self
            .imports
            .get(id as usize)
            .ok_or_else(|| bad(self.sources.eof()))?;
        self.sources
            .ast(ModuleId(row.module as usize))?
            .imports
            .get(row.local_import as usize)
            .ok_or_else(|| bad(self.sources.eof()))
    }
    fn original_cmp(
        &self,
        a: u32,
        b: u32,
        work: &WorkMeter,
        at: Span,
    ) -> Result<Ordering, Box<Diagnostic>> {
        let (a, b) = (self.original(a)?, self.original(b)?);
        let numeric = (a.owner, a.flags & KIND_MASK != FUNCTION)
            .cmp(&(b.owner, b.flags & KIND_MASK != FUNCTION));
        if numeric != Ordering::Equal {
            work.debit(1, at, "comparison")?;
            return Ok(numeric);
        }
        compare_bytes(
            self.sources.text(a.name.span())?,
            self.sources.text(b.name.span())?,
            work,
            at,
        )
    }
    fn alias_cmp(
        &self,
        a: u32,
        b: u32,
        work: &WorkMeter,
        at: Span,
    ) -> Result<Ordering, Box<Diagnostic>> {
        let order = self.imports[a as usize]
            .module
            .cmp(&self.imports[b as usize].module);
        if order != Ordering::Equal {
            work.debit(1, at, "comparison")?;
            return Ok(order);
        }
        compare_bytes(
            self.sources.text(self.import(a)?.alias)?,
            self.sources.text(self.import(b)?.alias)?,
            work,
            at,
        )
    }
    fn target_cmp(
        &self,
        a: u32,
        b: u32,
        work: &WorkMeter,
        at: Span,
    ) -> Result<Ordering, Box<Diagnostic>> {
        work.debit(1, at, "path comparison")?;
        let (ra, rb) = (&self.imports[a as usize], &self.imports[b as usize]);
        let order = ra.module.cmp(&rb.module);
        if order != Ordering::Equal {
            return Ok(order);
        }
        let a = self.sources.import_path(QualifiedPathRef {
            file: SourceFileId(ra.file as usize),
            path: self.import(a)?.path,
        })?;
        let b = self.sources.import_path(QualifiedPathRef {
            file: SourceFileId(rb.file as usize),
            path: self.import(b)?.path,
        })?;
        let roots = (a.root() as u8).cmp(&(b.root() as u8));
        if roots != Ordering::Equal {
            return Ok(roots);
        }
        let (a, b) = (a.segments(), b.segments());
        for (a, b) in a.iter().zip(b) {
            work.debit(2, at, "path segment comparison")?;
            let (a, b) = (self.sources.text(*a)?, self.sources.text(*b)?);
            // The enclosing comparator already paid its invocation.
            for (x, y) in a.bytes().zip(b.bytes()) {
                work.debit(1, at, "compared byte")?;
                if x != y {
                    return Ok(x.cmp(&y));
                }
            }
            let order = a.len().cmp(&b.len());
            if order != Ordering::Equal {
                return Ok(order);
            }
        }
        Ok(a.len().cmp(&b.len()))
    }
    fn ancestor(&self, a: u32, b: u32) -> Result<bool, Box<Diagnostic>> {
        let row = self
            .modules
            .get(a as usize)
            .ok_or_else(|| bad(self.sources.eof()))?;
        if b as usize >= self.modules.len() {
            return Err(bad(self.sources.eof()));
        }
        Ok(module_contains(
            a as usize,
            row.subtree_end as usize,
            b as usize,
        ))
    }
    fn permission(
        &self,
        domain: u32,
        requester: ModuleId,
        work: &WorkMeter,
        at: Span,
    ) -> Result<bool, Box<Diagnostic>> {
        work.debit(1, at, "domain permission")?;
        let r = compact(requester.0, at)?;
        if r as usize >= self.modules.len() {
            return Err(bad(at));
        }
        Ok(domain == NONE || self.ancestor(domain, r)?)
    }
    fn lookup_original(
        &self,
        module: ModuleId,
        type_lane: bool,
        name: Span,
        work: &WorkMeter,
    ) -> Result<Option<u32>, Box<Diagnostic>> {
        let query = self.sources.text(name)?;
        let mut low = 0;
        let mut high = self.original_order.len();
        while low < high {
            work.debit(1, name, "original lookup probe")?;
            let mid = low + (high - low) / 2;
            let id = self.original_order[mid];
            let row = self.original(id)?;
            let numeric =
                (row.owner as usize, row.flags & KIND_MASK != FUNCTION).cmp(&(module.0, type_lane));
            let order = if numeric == Ordering::Equal {
                compare_bytes(self.sources.text(row.name.span())?, query, work, name)?
            } else {
                work.debit(1, name, "comparison")?;
                numeric
            };
            match order {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => {
                    return Ok(Some(if row.conflict < NONE - 1 {
                        row.conflict
                    } else {
                        id
                    }))
                }
            }
        }
        Ok(None)
    }
    fn lookup_alias(
        &self,
        module: ModuleId,
        name: Span,
        work: &WorkMeter,
    ) -> Result<Option<u32>, Box<Diagnostic>> {
        let query = self.sources.text(name)?;
        let (mut low, mut high) = (0, self.alias_order.len());
        while low < high {
            work.debit(1, name, "alias lookup probe")?;
            let mid = low + (high - low) / 2;
            let id = self.alias_order[mid];
            let row = &self.imports[id as usize];
            let numeric = (row.module as usize).cmp(&module.0);
            let order = if numeric == Ordering::Equal {
                compare_bytes(
                    self.sources.text(self.import(id)?.alias)?,
                    query,
                    work,
                    name,
                )?
            } else {
                work.debit(1, name, "comparison")?;
                numeric
            };
            match order {
                Ordering::Less => low = mid + 1,
                Ordering::Greater => high = mid,
                Ordering::Equal => return Ok(Some(row.alias_group)),
            }
        }
        Ok(None)
    }
    fn item_private(
        &self,
        original: u32,
        at: Span,
        stage: &'static str,
    ) -> Result<Box<Diagnostic>, Box<Diagnostic>> {
        let row = self.original(original)?;
        let witness = row;
        Ok(owned_diagnostic::secondary(
            diagnostic(
                "E0206",
                stage,
                "item is private to its declaring module",
                at,
            ),
            witness.name.span(),
            format_args!("private declaration here"),
        ))
    }
    fn access_original(
        &self,
        id: u32,
        requester: ModuleId,
        work: &WorkMeter,
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        work.debit(1, at, "target permission")?;
        if !self.permission(self.original(id)?.domain, requester, work, at)? {
            return Err(self.item_private(id, at, "resolve")?);
        }
        Ok(())
    }
    fn absolute_prefix(
        &self,
        requester: ModuleId,
        segments: &[Span],
        work: &WorkMeter,
        allow_enum_member: bool,
    ) -> Result<AbsolutePrefix, Box<Diagnostic>> {
        if !(2..=super::parser::MAX_PATH_SEGMENTS).contains(&segments.len()) {
            return Err(bad(self.sources.eof()));
        }
        let mut owner = self.sources.package_root(requester)?;
        for (position, &segment) in segments[1..segments.len() - 1].iter().enumerate() {
            work.debit(1, segment, "absolute path segment")?;
            // Only a direct edge of the requesting package can select a package
            // root. Later segments remain ordinary checked public modules.
            if position == 0 {
                if let Some(dependency) = self.sources.dependency_root(requester, segment, work)? {
                    owner = dependency;
                    continue;
                }
            }
            let Some(id) = self.lookup_original(owner, true, segment, work)? else {
                let mut error =
                    diagnostic("E0205", "resolve", "invalid absolute item path", segment);
                if let Some(alias) = self.lookup_alias(owner, segment, work)? {
                    error = owned_diagnostic::secondary(
                        error,
                        self.import(alias)?.alias,
                        format_args!("import alias declared here"),
                    );
                }
                return Err(error);
            };
            let row = self.original(id)?;
            match row.flags & KIND_MASK {
                MODULE => {
                    self.access_original(id, requester, work, segment)?;
                    owner = ModuleId(row.target as usize);
                }
                ENUM if allow_enum_member && position + 3 == segments.len() => {
                    self.access_original(id, requester, work, segment)?;
                    return Ok(AbsolutePrefix::Enumeration(id));
                }
                _ => {
                    return Err(diagnostic(
                        "E0205",
                        "resolve",
                        "invalid absolute item path",
                        segment,
                    ))
                }
            }
        }
        Ok(AbsolutePrefix::Module(owner))
    }
    fn lookup_variant(
        &self,
        enumeration: EnumId,
        member: Span,
        work: &WorkMeter,
    ) -> Result<VariantId, Box<Diagnostic>> {
        if enumeration.0 >= self.enums.len() {
            let item = match self
                .project_handle(self.original_for_nominal(NominalId::Enum(enumeration), member)?)?
            {
                DeclarationProjection::Builtin(item) if item.variant_count() != 0 => item,
                _ => return Err(bad(member)),
            };
            let spelling = self.sources.text(member)?;
            for index in 0..item.variant_count() {
                work.debit(1, member, "variant lookup probe")?;
                if compare_bytes(
                    item.member_name(index).expect("closed member"),
                    spelling,
                    work,
                    member,
                )? == Ordering::Equal
                {
                    return Ok(VariantId { enumeration, index });
                }
            }
            work.debit(
                (spelling.len().min(64) + item.name().len()) as u64,
                member,
                "variant diagnostic name bytes",
            )?;
            return Err(owned_diagnostic::diagnostic(
                "E0200",
                "resolve",
                format_args!(
                    "unknown variant `{}` of enum `{}`",
                    owned_diagnostic::name(spelling),
                    item.name()
                ),
                Some(member),
            ));
        }
        let row = self.enums.get(enumeration.0).ok_or_else(|| bad(member))?;
        let end = (row.variant_start as usize)
            .checked_add(row.variant_len as usize)
            .ok_or_else(|| bad(member))?;
        let variants = self
            .variants
            .get(row.variant_start as usize..end)
            .ok_or_else(|| bad(member))?;
        if !(1..=256).contains(&variants.len()) {
            return Err(bad(member));
        }
        let spelling = self.sources.text(member)?;
        for (index, variant) in variants.iter().enumerate() {
            work.debit(1, member, "variant lookup probe")?;
            if compare_bytes(
                self.sources.text(variant.name.span())?,
                spelling,
                work,
                member,
            )? == Ordering::Equal
            {
                return Ok(VariantId { enumeration, index });
            }
        }
        let declaration = self
            .sources
            .text(self.original(row.original)?.name.span())?;
        work.debit(
            (spelling.len().min(64) + declaration.len().min(64)) as u64,
            member,
            "variant diagnostic name bytes",
        )?;
        Err(owned_diagnostic::diagnostic(
            "E0200",
            "resolve",
            format_args!(
                "unknown variant `{}` of enum `{}`",
                owned_diagnostic::name(spelling),
                owned_diagnostic::name(declaration)
            ),
            Some(member),
        ))
    }
    fn absolute_endpoint(
        &self,
        requester: ModuleId,
        path: ItemPathRef,
        work: &WorkMeter,
        importing: bool,
    ) -> Result<(Option<DeclarationHandle>, Option<DeclarationHandle>), Box<Diagnostic>> {
        let segments = self.sources.segments(path)?;
        let owner = match self.absolute_prefix(requester, segments, work, false)? {
            AbsolutePrefix::Module(owner) => owner,
            AbsolutePrefix::Enumeration(_) => return Err(bad(self.sources.eof())),
        };
        let endpoint = *segments.last().ok_or_else(|| bad(self.sources.eof()))?;
        work.debit(1, endpoint, "absolute path segment")?;
        let original_type = self.lookup_original(owner, true, endpoint, work)?;
        let ty = original_type.filter(|id| {
            matches!(
                self.originals[*id as usize].flags & KIND_MASK,
                RECORD | ENUM
            )
        });
        let value = self.lookup_original(owner, false, endpoint, work)?;
        if importing && ty.is_none() && value.is_none() {
            let mut error = diagnostic(
                "E0205",
                "resolve",
                if self.enums.is_empty() {
                    "absolute path endpoint is not an original function or record"
                } else {
                    "absolute path endpoint is not an original function or nominal type"
                },
                endpoint,
            );
            if let Some(alias) = if original_type.is_none() {
                self.lookup_alias(owner, endpoint, work)?
            } else {
                None
            } {
                error = owned_diagnostic::secondary(
                    error,
                    self.import(alias)?.alias,
                    format_args!("import alias declared here"),
                );
            }
            return Err(error);
        }
        Ok((ty.map(DeclarationHandle), value.map(DeclarationHandle)))
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) enum TypeContext {
    Scalar,
    Value,
    Reference,
    Constructor,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum NominalTypeFilter {
    Records,
    References,
    Values,
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Access {
    Allowed,
    Denied(FieldId),
}
#[derive(Clone, Copy, Debug)]
pub(super) enum Exposure {
    Allowed,
    Denied {
        record: Span,
        restrictor: Option<Span>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QualifiedValueEndpoint {
    Function(DefId),
    Variant(VariantId),
}
#[derive(Clone, Copy, Debug)]
pub(super) enum NominalExposure {
    Allowed,
    Denied {
        declaration: Span,
        restrictor: Option<Span>,
    },
}

pub(super) struct QuerySession<'i, 's> {
    tables: &'i Tables<'s>,
    work: &'i WorkMeter,
}
impl<'i, 's> QuerySession<'i, 's> {
    fn requester(&self, requester: ModuleId, at: Span) -> Result<(), Box<Diagnostic>> {
        self.tables.sources.text(at)?;
        if requester.0 >= self.tables.modules.len()
            || self.tables.sources.module_for_file(at.file)? != requester
        {
            return Err(bad(at));
        }
        Ok(())
    }
    fn select(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
        type_lane: bool,
    ) -> Result<Option<DeclarationHandle>, Box<Diagnostic>> {
        let at = self.tables.sources.path_span(path)?;
        if requester.0 >= self.tables.modules.len()
            || self.tables.sources.module_for_file(path.file)? != requester
        {
            return Err(bad(at));
        }
        let result = match path.path {
            ast::ItemPath::Unqualified(name) => {
                if let Some(id) = self
                    .tables
                    .lookup_original(requester, type_lane, name, self.work)?
                {
                    Some(DeclarationHandle(id))
                } else if let Some(alias) = self.tables.lookup_alias(requester, name, self.work)? {
                    let cell = self.tables.aliases[alias as usize];
                    let target = if type_lane {
                        cell.type_target
                    } else {
                        cell.value_target
                    };
                    if target == NO_DECLARATION {
                        None
                    } else {
                        if type_lane {
                            self.tables.nominal_handle(target)?;
                        } else {
                            self.tables.function_handle(target)?;
                        }
                        Some(target)
                    }
                } else {
                    None
                }
            }
            ast::ItemPath::Absolute(_) => {
                let (ty, value) = self
                    .tables
                    .absolute_endpoint(requester, path, self.work, false)?;
                if type_lane {
                    ty
                } else {
                    value
                }
            }
        };
        if let Some(id) = result {
            let use_at = match path.path {
                ast::ItemPath::Absolute(_) => *self
                    .tables
                    .sources
                    .segments(path)?
                    .last()
                    .ok_or_else(|| bad(at))?,
                _ => at,
            };
            self.tables
                .access_handle(id, requester, self.work, use_at)?
        }
        Ok(result)
    }
    pub fn value_type(
        &mut self,
        requester: ModuleId,
        ty: ast::TypeSyntax,
        context: TypeContext,
    ) -> Result<ValueTy, Box<Diagnostic>> {
        self.work.debit(1, ty.span, "query value type")?;
        self.requester(requester, ty.span)?;
        match ty.kind {
            ast::TypeSyntaxKind::Applied(_) | ast::TypeSyntaxKind::AppliedReference { .. } => {
                Err(diagnostic(
                    "E0300",
                    "generics",
                    "generic nominal types are not available yet",
                    ty.span,
                ))
            }
            ast::TypeSyntaxKind::Array(array) => self
                .array_type(requester, array, ty.span)
                .map(|array| ValueTy::Owned(AggregateTy::FixedArray(array))),
            ast::TypeSyntaxKind::Unit => Ok(ValueTy::Scalar(Ty::Unit)),
            ast::TypeSyntaxKind::Reference { .. }
            | ast::TypeSyntaxKind::ArrayReference { .. }
            | ast::TypeSyntaxKind::SliceReference { .. }
            | ast::TypeSyntaxKind::GenericSliceReference { .. } => Err(diagnostic(
                if matches!(context, TypeContext::Scalar) {
                    "E0500"
                } else {
                    "E0202"
                },
                "resolve",
                if matches!(context, TypeContext::Scalar) {
                    "owned syntax entered scalar resolution"
                } else {
                    "reference types are restricted to parameters"
                },
                ty.span,
            )),
            ast::TypeSyntaxKind::Name(path) => {
                self.tables.sources.path_span(ItemPathRef {
                    file: ty.span.file,
                    path,
                })?;
                if let ast::ItemPath::Unqualified(name) = path {
                    let spelling = self.tables.sources.text(name)?;
                    if compare_bytes(spelling, "bool", self.work, name)? == Ordering::Equal {
                        return Ok(ValueTy::Scalar(Ty::Bool));
                    }
                    if compare_bytes(spelling, "i32", self.work, name)? == Ordering::Equal {
                        return Ok(ValueTy::Scalar(Ty::I32));
                    }
                    if compare_bytes(spelling, "u8", self.work, name)? == Ordering::Equal {
                        return Ok(ValueTy::Scalar(Ty::U8));
                    }
                    if spelling.len() == 3
                        && spelling.as_bytes()[0] == b'i'
                        && compare_bytes(spelling, "i64", self.work, name)? == Ordering::Equal
                    {
                        return Ok(ValueTy::Scalar(Ty::I64));
                    }
                    if spelling == "char"
                        && compare_bytes(spelling, "char", self.work, name)? == Ordering::Equal
                    {
                        return Ok(ValueTy::Scalar(Ty::Char));
                    }
                    if let Some(kind) = ast::FloatTypeSyntax::from_spelling(spelling) {
                        if compare_bytes(spelling, kind.spelling(), self.work, name)?
                            == Ordering::Equal
                        {
                            return Ok(ValueTy::Scalar(Ty::from_float(kind)));
                        }
                    }
                    if let Some(kind) = ast::IntegerTypeSyntax::from_spelling(spelling) {
                        // The fixed keyword selector does not scan an arbitrary
                        // identifier. Only its successful new primitive query
                        // introduces additional metered comparison work.
                        if compare_bytes(spelling, kind.spelling(), self.work, name)?
                            == Ordering::Equal
                        {
                            return Ok(ValueTy::Scalar(Ty::from_extended_integer(kind)));
                        }
                    }
                }
                self.lookup_nominal_type(
                    requester,
                    &ItemPathRef {
                        file: ty.span.file,
                        path,
                    },
                    context,
                    NominalTypeFilter::Values,
                )
                .and_then(|nominal| {
                    Ok(ValueTy::Owned(match nominal {
                        NominalId::ByteBuf => AggregateTy::ByteBuf,
                        NominalId::File => AggregateTy::File,
                        NominalId::Vector => {
                            return Err(diagnostic(
                                "E0300",
                                "generics",
                                "Vec requires exactly one scalar element type argument",
                                ty.span,
                            ))
                        }
                        NominalId::Record(record) => AggregateTy::Record(record),
                        NominalId::Enum(enumeration) => AggregateTy::Enum(enumeration),
                    }))
                })
            }
        }
    }
    /// Structural query only: no nominal row, HIR or executable authority.
    pub fn array_type(
        &mut self,
        requester: ModuleId,
        array: ast::FixedArraySyntax,
        at: Span,
    ) -> Result<FixedArrayTy, Box<Diagnostic>> {
        self.work.debit(1, at, "query array type")?;
        self.requester(requester, at)?;
        self.tables.sources.text(at)?;
        let element = match array.element {
            ast::ArrayElementTypeSyntax::Bool => Ty::Bool,
            ast::ArrayElementTypeSyntax::I32 => Ty::I32,
            ast::ArrayElementTypeSyntax::U8 => Ty::U8,
            ast::ArrayElementTypeSyntax::Unit => Ty::Unit,
            ast::ArrayElementTypeSyntax::I64 => Ty::I64,
            ast::ArrayElementTypeSyntax::Float(kind) => Ty::from_float(kind),
            ast::ArrayElementTypeSyntax::Char => Ty::Char,
            ast::ArrayElementTypeSyntax::Integer(kind) => Ty::from_extended_integer(kind),
        };
        FixedArrayTy::check(element, usize::from(array.length)).map_err(|_| bad(at))
    }
    /// Type-only parameter view. References never become stored value types.
    pub fn parameter_type(
        &mut self,
        requester: ModuleId,
        ty: ast::TypeSyntax,
    ) -> Result<ParameterTy, Box<Diagnostic>> {
        let (mutable, referent) = match ty.kind {
            ast::TypeSyntaxKind::GenericSliceReference { mutable, element } => {
                let span = self.tables.sources.path_span(ItemPathRef {
                    file: ty.span.file,
                    path: element,
                })?;
                let element = self.value_type(
                    requester,
                    ast::TypeSyntax {
                        span,
                        kind: ast::TypeSyntaxKind::Name(element),
                    },
                    TypeContext::Value,
                )?;
                let ValueTy::Scalar(element) = element else {
                    return Err(diagnostic(
                        "E0300",
                        "type",
                        "slice elements must be scalar Copy types",
                        ty.span,
                    ));
                };
                if !vector::scalar_admitted(element) {
                    return Err(diagnostic(
                        "E0300",
                        "type",
                        "slice elements must be scalar Copy types",
                        ty.span,
                    ));
                }
                (mutable, BorrowedTy::ScalarSlice(element))
            }
            ast::TypeSyntaxKind::Reference { mutable, referent } => {
                let nominal = self.lookup_nominal_type(
                    requester,
                    &ItemPathRef {
                        file: ty.span.file,
                        path: referent,
                    },
                    TypeContext::Reference,
                    NominalTypeFilter::References,
                )?;
                let aggregate = match nominal {
                    NominalId::Record(record) => AggregateTy::Record(record),
                    NominalId::ByteBuf => AggregateTy::ByteBuf,
                    NominalId::File => AggregateTy::File,
                    NominalId::Vector => {
                        return Err(diagnostic(
                            "E0300",
                            "generics",
                            "Vec requires exactly one scalar element type argument",
                            ty.span,
                        ))
                    }
                    NominalId::Enum(_) => return Err(bad(ty.span)),
                };
                (mutable, BorrowedTy::Exact(aggregate))
            }
            ast::TypeSyntaxKind::ArrayReference { mutable, array } => (
                mutable,
                BorrowedTy::Exact(AggregateTy::FixedArray(
                    self.array_type(requester, array, ty.span)?,
                )),
            ),
            ast::TypeSyntaxKind::SliceReference { mutable, element } => {
                self.work.debit(1, ty.span, "query slice type")?;
                self.requester(requester, ty.span)?;
                self.tables.sources.text(ty.span)?;
                let element = match element {
                    ast::ArrayElementTypeSyntax::Bool => Ty::Bool,
                    ast::ArrayElementTypeSyntax::I32 => Ty::I32,
                    ast::ArrayElementTypeSyntax::U8 => Ty::U8,
                    ast::ArrayElementTypeSyntax::Unit => Ty::Unit,
                    ast::ArrayElementTypeSyntax::I64 => Ty::I64,
                    ast::ArrayElementTypeSyntax::Float(kind) => Ty::from_float(kind),
                    ast::ArrayElementTypeSyntax::Char => Ty::Char,
                    ast::ArrayElementTypeSyntax::Integer(kind) => Ty::from_extended_integer(kind),
                };
                (mutable, BorrowedTy::ScalarSlice(element))
            }
            _ => {
                return self
                    .value_type(requester, ty, TypeContext::Value)
                    .map(ParameterTy::Value)
            }
        };
        Ok(ParameterTy::Reference {
            referent,
            kind: if mutable {
                BorrowKind::Exclusive
            } else {
                BorrowKind::Shared
            },
        })
    }
    pub(in crate::frontend) fn type_declaration_name(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        let Some(handle) = self.select(requester, path, true)? else {
            return Ok(None);
        };
        let DeclarationProjection::SourceOriginal(original) = self.tables.project_handle(handle)?
        else {
            return Ok(None);
        };
        let original = self.tables.original(original)?;
        Ok(matches!(original.flags & KIND_MASK, RECORD | ENUM).then_some(original.name.span()))
    }

    pub(in crate::frontend) fn record_field_declaration_name(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
        field: Span,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        let Some(handle) = self.select(requester, path, true)? else {
            return Ok(None);
        };
        let DeclarationProjection::SourceOriginal(original) = self.tables.project_handle(handle)?
        else {
            return Ok(None);
        };
        let original = self.tables.original(original)?;
        if original.flags & KIND_MASK != RECORD {
            return Ok(None);
        }
        let record = self
            .tables
            .records
            .get(original.target as usize)
            .ok_or_else(|| bad(field))?;
        let start = record.field_start as usize;
        let end = start
            .checked_add(record.field_len as usize)
            .ok_or_else(|| bad(field))?;
        let fields = self
            .tables
            .fields
            .get(start..end)
            .ok_or_else(|| bad(field))?;
        let spelling = self.tables.sources.text(field)?;
        for member in fields {
            let name = member.name.span();
            let candidate = self.tables.sources.text(name)?;
            self.work.debit(
                (spelling.len().min(candidate.len()) + 1) as u64,
                field,
                "editor record field lookup",
            )?;
            if candidate == spelling {
                return Ok(self
                    .tables
                    .permission(member.domain, requester, self.work, field)?
                    .then_some(name));
            }
        }
        Ok(None)
    }

    pub(in crate::frontend) fn function_declaration_name(
        &self,
        function: DefId,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        self.tables
            .functions
            .get(function.0)
            .map(|row| {
                self.tables
                    .original(row.original)
                    .map(|row| row.name.span())
            })
            .transpose()
    }

    pub(in crate::frontend) fn variant_declaration_name(
        &self,
        variant: VariantId,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        let Some(row) = self.tables.enums.get(variant.enumeration.0) else {
            return Ok(None);
        };
        let at = self.tables.sources.eof();
        let index = (row.variant_start as usize)
            .checked_add(variant.index)
            .filter(|_| variant.index < row.variant_len as usize)
            .ok_or_else(|| bad(at))?;
        let declaration = self.tables.variants.get(index).ok_or_else(|| bad(at))?;
        Ok(Some(declaration.name.span()))
    }

    pub fn record_type(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
        context: TypeContext,
    ) -> Result<RecordId, Box<Diagnostic>> {
        match self.lookup_nominal_type(requester, &path, context, NominalTypeFilter::Records)? {
            NominalId::Record(record) => Ok(record),
            NominalId::Enum(_) | NominalId::ByteBuf | NominalId::File | NominalId::Vector => {
                Err(bad(self.tables.sources.eof()))
            }
        }
    }
    pub fn nominal_type(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
        context: TypeContext,
    ) -> Result<NominalId, Box<Diagnostic>> {
        self.lookup_nominal_type(requester, &path, context, NominalTypeFilter::Values)
    }
    fn lookup_nominal_type(
        &mut self,
        requester: ModuleId,
        path: &ItemPathRef,
        context: TypeContext,
        filter: NominalTypeFilter,
    ) -> Result<NominalId, Box<Diagnostic>> {
        let at = self.tables.sources.path_span(*path)?;
        self.work.debit(
            1,
            at,
            if filter != NominalTypeFilter::Values || self.tables.enums.is_empty() {
                "query record type"
            } else {
                "query nominal type"
            },
        )?;
        if let Some(id) = self.select(requester, *path, true)? {
            let accepted = match self.tables.project_handle(id)? {
                DeclarationProjection::SourceOriginal(original) => {
                    let kind = self.tables.original(original)?.flags & KIND_MASK;
                    kind == RECORD || (filter == NominalTypeFilter::Values && kind == ENUM)
                }
                DeclarationProjection::Builtin(BuiltinItem::Enum(_)) => {
                    filter == NominalTypeFilter::Values
                }
                DeclarationProjection::Builtin(BuiltinItem::Function(_)) => false,
                DeclarationProjection::Builtin(BuiltinItem::Process(_)) => false,
                DeclarationProjection::Builtin(BuiltinItem::Vector(item)) => {
                    item == vector::Item::Vec
                        && matches!(
                            filter,
                            NominalTypeFilter::Values | NominalTypeFilter::References
                        )
                }
                DeclarationProjection::Builtin(BuiltinItem::Experimental(item)) => {
                    item.function().is_none()
                        && (filter == NominalTypeFilter::Values
                            || (filter == NominalTypeFilter::References
                                && matches!(
                                    item,
                                    experimental::Item::ByteBuf | experimental::Item::File
                                )))
                }
            };
            if accepted {
                let nominal = self.tables.nominal_handle(id)?;
                #[cfg(test)]
                self.work.observe(Observation::Target {
                    operation: match context {
                        TypeContext::Constructor => "constructor-type",
                        TypeContext::Reference => "reference-type",
                        _ => "value-type",
                    },
                    origin: at,
                    kind: match nominal {
                        NominalId::ByteBuf | NominalId::File | NominalId::Vector => "resource",
                        NominalId::Record(_) => "record",
                        NominalId::Enum(_) => "enum",
                    },
                    id: match nominal {
                        NominalId::ByteBuf => 0,
                        NominalId::File => 1,
                        NominalId::Vector => 2,
                        NominalId::Record(id) => id.0,
                        NominalId::Enum(id) => id.0,
                    },
                });
                return Ok(nominal);
            }
        }
        let at = match path.path {
            ast::ItemPath::Absolute(_) => *self
                .tables
                .sources
                .segments(*path)?
                .last()
                .ok_or_else(|| bad(at))?,
            _ => at,
        };
        let spelling = self.tables.sources.text(at)?;
        if matches!(context, TypeContext::Scalar)
            && self.tables.sources.flavor() == SyntaxFlavor::OriginalSingleFile
        {
            return Err(Diagnostic::new(
                "E0202",
                "resolve",
                format!("unknown typed-preview type `{spelling}`; expected bool, i32 or ()"),
                Some(at),
            ));
        }
        let prefix = match context {
            TypeContext::Constructor => "unknown record type",
            TypeContext::Reference => "reference parameter requires a record type, found",
            _ => "unknown type",
        };
        Err(owned_diagnostic::diagnostic(
            "E0202",
            "resolve",
            format_args!("{prefix} `{}`", owned_diagnostic::name(spelling)),
            Some(at),
        ))
    }
    pub fn callee(
        &mut self,
        requester: ModuleId,
        path: ItemPathRef,
        scalar: bool,
    ) -> Result<DefId, Box<Diagnostic>> {
        let at = self.tables.sources.path_span(path)?;
        self.work.debit(1, at, "query callee")?;
        if let Some(id) = self.select(requester, path, false)? {
            let target = self.tables.function_handle(id)?.0;
            #[cfg(test)]
            self.work.observe(Observation::Target {
                operation: "callee",
                origin: at,
                kind: "function",
                id: target,
            });
            return Ok(DefId(target));
        }
        let at = match path.path {
            ast::ItemPath::Absolute(_) => *self
                .tables
                .sources
                .segments(path)?
                .last()
                .ok_or_else(|| bad(at))?,
            _ => at,
        };
        let spelling = self.tables.sources.text(at)?;
        if scalar && self.tables.sources.flavor() == SyntaxFlavor::OriginalSingleFile {
            return Err(Diagnostic::new(
                "E0200",
                "resolve",
                format!("unknown direct function `{spelling}`"),
                Some(at),
            ));
        }
        Err(owned_diagnostic::diagnostic(
            "E0200",
            "resolve",
            format_args!(
                "unknown direct function `{}`",
                owned_diagnostic::name(spelling)
            ),
            Some(at),
        ))
    }
    pub fn qualified_value_endpoint(
        &mut self,
        requester: ModuleId,
        path: QualifiedPathRef,
    ) -> Result<QualifiedValueEndpoint, Box<Diagnostic>> {
        let view = self.tables.sources.qualified_path(path)?;
        let at = view.span();
        self.requester(requester, at)?;
        self.work.debit(1, at, "query qualified value")?;
        let segments = view.segments();
        let member = *segments.last().ok_or_else(|| bad(at))?;
        let enumeration = match view.root() {
            ast::PathRoot::Std => return Err(bad(at)),
            ast::PathRoot::LocalType => {
                let prefix = segments[0];
                self.work.debit(1, prefix, "qualified path segment")?;
                let selected = self.select(
                    requester,
                    ItemPathRef {
                        file: path.file,
                        path: ast::ItemPath::Unqualified(prefix),
                    },
                    true,
                )?;
                let Some(original) = selected else {
                    return Err(owned_diagnostic::diagnostic(
                        "E0202",
                        "resolve",
                        format_args!(
                            "unknown enum type `{}`",
                            owned_diagnostic::name(self.tables.sources.text(prefix)?)
                        ),
                        Some(prefix),
                    ));
                };
                // Local lookup also admits modules in the type lane. Reject
                // that checked source kind before the strict nominal projection.
                if matches!(
                    self.tables.project_handle(original)?,
                    DeclarationProjection::SourceOriginal(id)
                        if self.tables.original(id)?.flags & KIND_MASK == MODULE
                ) || !matches!(self.tables.nominal_handle(original)?, NominalId::Enum(_))
                {
                    return Err(diagnostic(
                        "E0202",
                        "resolve",
                        "variant qualification requires an enum type",
                        prefix,
                    ));
                }
                match self.tables.nominal_handle(original)? {
                    NominalId::Enum(enumeration) => enumeration,
                    NominalId::Record(_)
                    | NominalId::ByteBuf
                    | NominalId::File
                    | NominalId::Vector => return Err(bad(prefix)),
                }
            }
            ast::PathRoot::Crate => match self
                .tables
                .absolute_prefix(requester, segments, self.work, true)?
            {
                AbsolutePrefix::Enumeration(original) => {
                    match self.tables.nominal_original(original)? {
                        NominalId::Enum(enumeration) => enumeration,
                        NominalId::Record(_)
                        | NominalId::ByteBuf
                        | NominalId::File
                        | NominalId::Vector => return Err(bad(member)),
                    }
                }
                AbsolutePrefix::Module(owner) => {
                    self.work.debit(1, member, "absolute path segment")?;
                    let Some(original) = self
                        .tables
                        .lookup_original(owner, false, member, self.work)?
                    else {
                        return Err(owned_diagnostic::diagnostic(
                            "E0200",
                            "resolve",
                            format_args!(
                                "unknown direct function `{}`",
                                owned_diagnostic::name(self.tables.sources.text(member)?)
                            ),
                            Some(member),
                        ));
                    };
                    self.tables
                        .access_original(original, requester, self.work, member)?;
                    let target = DefId(self.tables.original(original)?.target as usize);
                    #[cfg(test)]
                    self.work.observe(Observation::Target {
                        operation: "callee",
                        origin: at,
                        kind: "function",
                        id: target.0,
                    });
                    return Ok(QualifiedValueEndpoint::Function(target));
                }
            },
        };
        self.work.debit(1, member, "qualified path segment")?;
        let variant = self.tables.lookup_variant(enumeration, member, self.work)?;
        #[cfg(test)]
        self.work.observe(Observation::VariantTarget {
            operation: "qualified-value",
            origin: at,
            variant,
        });
        Ok(QualifiedValueEndpoint::Variant(variant))
    }
    pub fn variant(
        &mut self,
        requester: ModuleId,
        path: QualifiedPathRef,
    ) -> Result<VariantId, Box<Diagnostic>> {
        match self.qualified_value_endpoint(requester, path)? {
            QualifiedValueEndpoint::Variant(variant) => Ok(variant),
            QualifiedValueEndpoint::Function(_) => Err(diagnostic(
                "E0202",
                "resolve",
                "qualified pattern requires an enum variant",
                self.tables.sources.qualified_path(path)?.span(),
            )),
        }
    }
    pub fn value_binding_for_local_conflict(
        &mut self,
        requester: ModuleId,
        name: Span,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        self.work.debit(1, name, "query local conflict")?;
        if self.tables.sources.module_for_file(name.file)? != requester {
            return Err(bad(name));
        }
        if let Some(id) = self
            .tables
            .lookup_original(requester, false, name, self.work)?
        {
            return Ok(Some(self.tables.original(id)?.name.span()));
        }
        if let Some(group) = self.tables.lookup_alias(requester, name, self.work)? {
            let first = self.tables.aliases[group as usize].value_first_import;
            if first != NONE {
                return Ok(Some(self.tables.import(first)?.alias));
            }
        }
        Ok(None)
    }
    pub fn construction_access(
        &mut self,
        requester: ModuleId,
        record: RecordId,
        at: Span,
    ) -> Result<Access, Box<Diagnostic>> {
        self.requester(requester, at)?;
        self.work.debit(1, at, "construction permission")?;
        let row = self.tables.records.get(record.0).ok_or_else(|| bad(at))?;
        if self
            .tables
            .permission(row.construction_domain, requester, self.work, at)?
        {
            Ok(Access::Allowed)
        } else if row.first_private != NONE {
            Ok(Access::Denied(FieldId {
                record,
                index: row.first_private as usize,
            }))
        } else {
            Err(bad(at))
        }
    }
    pub fn field_access(
        &mut self,
        requester: ModuleId,
        field: FieldId,
        at: Span,
    ) -> Result<Access, Box<Diagnostic>> {
        self.requester(requester, at)?;
        self.work.debit(1, at, "field permission")?;
        let record = self
            .tables
            .records
            .get(field.record.0)
            .ok_or_else(|| bad(at))?;
        if field.index >= record.field_len as usize {
            return Err(bad(at));
        }
        let row = self
            .tables
            .fields
            .get(record.field_start as usize + field.index)
            .ok_or_else(|| bad(at))?;
        Ok(
            if self
                .tables
                .permission(row.domain, requester, self.work, at)?
            {
                Access::Allowed
            } else {
                Access::Denied(field)
            },
        )
    }
    pub fn private_field_diagnostic(
        &self,
        field: FieldId,
        at: Span,
        stage: &'static str,
    ) -> Result<Box<Diagnostic>, Box<Diagnostic>> {
        let record = self
            .tables
            .records
            .get(field.record.0)
            .ok_or_else(|| bad(at))?;
        if field.index >= record.field_len as usize {
            return Err(bad(at));
        }
        let row = self
            .tables
            .fields
            .get(record.field_start as usize + field.index)
            .ok_or_else(|| bad(at))?;
        Ok(owned_diagnostic::secondary(
            diagnostic(
                "E0206",
                stage,
                "record field is private to its declaring module",
                at,
            ),
            row.name.span(),
            format_args!("private declaration here"),
        ))
    }
    pub fn initializer_matches_field(
        &mut self,
        field: FieldId,
        name: Span,
    ) -> Result<bool, Box<Diagnostic>> {
        self.work.debit(1, name, "denied constructor initializer")?;
        let record = self
            .tables
            .records
            .get(field.record.0)
            .ok_or_else(|| bad(name))?;
        if field.index >= record.field_len as usize {
            return Err(bad(name));
        }
        let field = self
            .tables
            .fields
            .get(record.field_start as usize + field.index)
            .ok_or_else(|| bad(name))?;
        Ok(compare_bytes(
            self.tables.sources.text(field.name.span())?,
            self.tables.sources.text(name)?,
            self.work,
            name,
        )? == Ordering::Equal)
    }
    pub fn signature_exposure(
        &mut self,
        function: DefId,
        record: RecordId,
        at: Span,
    ) -> Result<Exposure, Box<Diagnostic>> {
        Ok(
            match self.nominal_signature_exposure(function, NominalId::Record(record), at)? {
                NominalExposure::Allowed => Exposure::Allowed,
                NominalExposure::Denied {
                    declaration,
                    restrictor,
                } => Exposure::Denied {
                    record: declaration,
                    restrictor,
                },
            },
        )
    }
    pub fn nominal_signature_exposure(
        &mut self,
        function: DefId,
        nominal: NominalId,
        at: Span,
    ) -> Result<NominalExposure, Box<Diagnostic>> {
        self.work.debit(1, at, "signature exposure")?;
        let function = self
            .tables
            .functions
            .get(function.0)
            .ok_or_else(|| bad(at))?;
        let handle = self.tables.original_for_nominal(nominal, at)?;
        let f = self.tables.original(function.original)?;
        self.requester(ModuleId(f.owner as usize), at)?;
        let original = match self.tables.project_handle(handle)? {
            DeclarationProjection::Builtin(_) => return Ok(NominalExposure::Allowed),
            DeclarationProjection::SourceOriginal(id) => id,
        };
        let r = self.tables.original(original)?;
        let allowed =
            r.domain == NONE || (f.domain != NONE && self.tables.ancestor(r.domain, f.domain)?);
        if allowed {
            return Ok(NominalExposure::Allowed);
        }
        let restrictor = if r.restrictor != NONE && r.restrictor != original {
            Some(self.tables.original(r.restrictor)?.name.span())
        } else {
            None
        };
        Ok(NominalExposure::Denied {
            declaration: r.name.span(),
            restrictor,
        })
    }
    /// A field's nominal type must be visible throughout the intersection of
    /// the record's visibility and the field's own visibility.
    pub fn record_field_exposure(
        &mut self,
        field: FieldId,
        nominal: NominalId,
        at: Span,
    ) -> Result<NominalExposure, Box<Diagnostic>> {
        self.work.debit(1, at, "record field exposure")?;
        let record = self
            .tables
            .records
            .get(field.record.0)
            .ok_or_else(|| bad(at))?;
        if field.index >= record.field_len as usize {
            return Err(bad(at));
        }
        let declared = self.tables.original(record.original)?;
        self.requester(ModuleId(declared.owner as usize), at)?;
        let member = self
            .tables
            .fields
            .get(record.field_start as usize + field.index)
            .ok_or_else(|| bad(at))?;
        let domain = if declared.domain == NONE {
            member.domain
        } else if member.domain == NONE {
            declared.domain
        } else if self.tables.ancestor(declared.domain, member.domain)? {
            member.domain
        } else if self.tables.ancestor(member.domain, declared.domain)? {
            declared.domain
        } else {
            return Err(bad(at));
        };
        let handle = self.tables.original_for_nominal(nominal, at)?;
        let original = match self.tables.project_handle(handle)? {
            DeclarationProjection::Builtin(_) => return Ok(NominalExposure::Allowed),
            DeclarationProjection::SourceOriginal(id) => id,
        };
        let target = self.tables.original(original)?;
        if target.domain == NONE
            || (domain != NONE && self.tables.ancestor(target.domain, domain)?)
        {
            return Ok(NominalExposure::Allowed);
        }
        let restrictor = if target.restrictor != NONE && target.restrictor != original {
            Some(self.tables.original(target.restrictor)?.name.span())
        } else {
            None
        };
        Ok(NominalExposure::Denied {
            declaration: target.name.span(),
            restrictor,
        })
    }
    pub fn prepare_type_name(
        &mut self,
        record: RecordId,
        at: Span,
    ) -> Result<PreparedTypeName<'s>, Box<Diagnostic>> {
        self.prepare_nominal_type_name(NominalId::Record(record), at)
    }
    pub fn prepare_nominal_type_name(
        &mut self,
        nominal: NominalId,
        at: Span,
    ) -> Result<PreparedTypeName<'s>, Box<Diagnostic>> {
        self.tables.sources.text(at)?;
        self.work.debit(1, at, "nominal format preparation")?;
        let handle = self.tables.original_for_nominal(nominal, at)?;
        let id = match self.tables.project_handle(handle)? {
            DeclarationProjection::Builtin(item) => {
                let prefix = if matches!(item, BuiltinItem::Vector(_)) {
                    12
                } else if item.path()[0] == "alloc" {
                    14
                } else {
                    9
                };
                self.work.debit(
                    (prefix + item.name().len()) as u64,
                    at,
                    "nominal display bytes",
                )?;
                return Ok(PreparedTypeName {
                    names: [CompactSpan::default(); 32],
                    sources: self.tables.sources,
                    count: 0,
                    terminal: item.name(),
                    ordinal: match nominal {
                        NominalId::Enum(id) => id.0,
                        NominalId::ByteBuf => 0,
                        NominalId::File => 1,
                        NominalId::Vector => 2,
                        _ => unreachable!("checked builtin nominal"),
                    },
                    total: prefix + item.name().len(),
                    original: false,
                    is_enum: true,
                    builtin: true,
                });
            }
            DeclarationProjection::SourceOriginal(id) => id,
        };
        let original = self.tables.original(id)?;
        let terminal = self.tables.sources.text(original.name.span())?;
        let mut names = [CompactSpan::default(); 32];
        let mut count = 0;
        let mut owner = original.owner;
        let package_root = self
            .tables
            .sources
            .package_root(ModuleId(owner as usize))?
            .0 as u32;
        while owner != package_root {
            self.work.debit(1, at, "nominal name ancestor")?;
            if count >= 32 {
                return Err(bad(at));
            }
            let module = self
                .tables
                .modules
                .get(owner as usize)
                .ok_or_else(|| bad(at))?;
            let name = self.tables.original(module.original)?.name;
            self.tables.sources.text(name.span())?;
            names[count] = name;
            count += 1;
            owner = module.parent;
        }
        let mut total = 7usize
            .checked_add(terminal.len())
            .ok_or_else(|| overflow(at))?;
        for name in &names[..count] {
            total = total
                .checked_add(2)
                .and_then(|n| n.checked_add(self.tables.sources.prepared_text(*name).len()))
                .ok_or_else(|| overflow(at))?;
        }
        let original = self.tables.sources.flavor() == SyntaxFlavor::OriginalSingleFile;
        self.work.debit(
            if original {
                terminal.len().min(64)
            } else {
                total.min(160)
            } as u64,
            at,
            "nominal display bytes",
        )?;
        Ok(PreparedTypeName {
            names,
            sources: self.tables.sources,
            count,
            terminal,
            ordinal: match nominal {
                NominalId::ByteBuf => 0,
                NominalId::File => 1,
                NominalId::Vector => 2,
                NominalId::Record(id) => id.0,
                NominalId::Enum(id) => id.0,
            },
            total,
            original,
            is_enum: matches!(nominal, NominalId::Enum(_)),
            builtin: false,
        })
    }
}

#[derive(Debug)]
pub(super) struct PreparedTypeName<'s> {
    names: [CompactSpan; 32],
    sources: SourceOwner<'s>,
    count: usize,
    terminal: &'s str,
    ordinal: usize,
    total: usize,
    original: bool,
    is_enum: bool,
    builtin: bool,
}
impl fmt::Display for PreparedTypeName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.builtin {
            return write!(
                f,
                "{}::{}",
                if self.terminal == "Vec" {
                    "alloc::vec"
                } else if experimental::Item::ALL
                    .into_iter()
                    .any(|item| item.name() == self.terminal && item.path()[0] == "alloc")
                {
                    "alloc::bytes"
                } else {
                    "std::io"
                },
                self.terminal
            );
        }
        if self.original {
            return write!(f, "{}", owned_diagnostic::name(self.terminal));
        }
        if self.total <= 160 {
            f.write_str("crate")?;
            for name in self.names[..self.count].iter().rev() {
                write!(f, "::{}", self.sources.prepared_text(*name))?;
            }
            return write!(f, "::{}", self.terminal);
        }
        let terminal_len = self.terminal.len().min(64);
        let digits = if self.ordinal == 0 {
            1
        } else {
            self.ordinal.ilog10() as usize + 1
        };
        let kind = if self.is_enum { "enum" } else { "record" };
        let suffix_len = 5 + kind.len() + digits;
        let allowance = 160 - terminal_len - suffix_len - 2;
        let module_len = self.total - self.terminal.len() - 2;
        let truncated = module_len > allowance;
        let mut remaining = if truncated { allowance - 3 } else { allowance };
        let mut write_piece = |piece: &str| -> fmt::Result {
            let mut n = remaining.min(piece.len());
            while !piece.is_char_boundary(n) {
                n -= 1;
            }
            f.write_str(&piece[..n])?;
            remaining -= n;
            Ok(())
        };
        write_piece("crate")?;
        for name in self.names[..self.count].iter().rev() {
            write_piece("::")?;
            write_piece(self.sources.prepared_text(*name))?;
        }
        if truncated {
            f.write_str("...")?;
        }
        write!(
            f,
            "::{} [{kind} #{}]",
            owned_diagnostic::name(self.terminal),
            self.ordinal
        )
    }
}

#[derive(Clone, Copy, Debug)]
struct ImportTxn {
    alias: usize,
    seen: usize,
    import: u32,
    // Original-row identity, matching AliasCell.type_target.
    ty: DeclarationHandle,
    value: DeclarationHandle,
}
