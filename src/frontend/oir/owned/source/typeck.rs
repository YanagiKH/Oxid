//! Complete source typing, deliberately without an ownership/loan checker.
use super::{
    hir::*,
    resolve::{
        borrowed_results::{selection, Selection},
        ResolvedOwnedProgram, SourceAdmission,
    },
    type_storage::{self as storage, Kind},
};
use crate::frontend::{
    declaration_index::{Access, NominalId, PreparedTypeName},
    diagnostic::Diagnostic,
    lexer::Token,
    oir::owned_types::EnumId,
    owned_diagnostic,
    parser::MAX_DIAGNOSTICS,
    project::budget::Allocator,
    source::Span,
};
mod incremental;
pub(in crate::frontend::oir) use incremental::check_index_session;
pub(in crate::frontend) use incremental::OwnedCache;
pub(in crate::frontend::oir) use incremental::Pending;
// Visibility-only aliases: no wrapper return or owner/inventory entry is added.
pub(super) use self::typed_inventory::{
    bodies_carrier_bytes as body_inventory_carrier_bytes,
    path_carrier_bytes as path_inventory_carrier_bytes,
    sum_carrier_bytes as inventory_sum_carrier_bytes,
};

#[derive(Debug)]
pub(in crate::frontend::oir) struct TypedOwnedProgram<'src> {
    program: ResolvedOwnedProgram<'src>,
    bodies: Vec<TypedBody>,
}
#[derive(Debug)]
pub(super) struct TypedBody {
    expressions: Vec<ValueTy>,
    bindings: Vec<ParameterTy>,
    block_flows: Vec<FlowSummary>,
    projections: Vec<Option<Projection>>,
    statement_projections: Vec<Vec<Option<Projection>>>,
    borrow_projections: Vec<BorrowProjection>,
}
#[derive(Debug)]
pub(super) struct BorrowProjection {
    expression: ExprId,
    argument: usize,
    projection: Projection,
}
/// Possible exits from a statement list. Loop transfers always refer to its
/// nearest enclosing while; that while consumes them before its own summary
/// reaches the containing list. These outcomes describe conservative source
/// paths, not constant-condition or termination analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct FlowSummary {
    fallthrough: bool,
    returns: bool,
    breaks: bool,
    continues: bool,
}
impl FlowSummary {
    const FALLTHROUGH: Self = Self::new(true, false, false, false);
    const RETURN: Self = Self::new(false, true, false, false);
    const BREAK: Self = Self::new(false, false, true, false);
    const CONTINUE: Self = Self::new(false, false, false, true);

    const fn new(fallthrough: bool, returns: bool, breaks: bool, continues: bool) -> Self {
        Self {
            fallthrough,
            returns,
            breaks,
            continues,
        }
    }
    pub(super) fn falls_through(self) -> bool {
        self.fallthrough
    }
    pub(super) fn returns_only(self) -> bool {
        self == Self::RETURN
    }
    fn union(self, other: Self) -> Self {
        Self::new(
            self.fallthrough || other.fallthrough,
            self.returns || other.returns,
            self.breaks || other.breaks,
            self.continues || other.continues,
        )
    }
    /// Only fallthrough paths enter a following statement; previous terminal
    /// outcomes must survive even when that statement has different exits.
    fn then(self, next: Self) -> Self {
        if !self.fallthrough {
            return self;
        }
        Self::new(false, self.returns, self.breaks, self.continues).union(next)
    }
    fn after_while(self) -> Self {
        // The condition's false edge is always possible. Body fallthrough and
        // continue repeat it; break exits; only returns escape the whole loop.
        Self::new(true, self.returns, false, false)
    }
}

pub(super) struct TypedOwnedFunction<'a> {
    records: &'a [Record],
    admission: SourceAdmission,
    function: &'a Function,
    signatures: &'a [Signature],
    body: &'a TypedBody,
}
impl TypedOwnedProgram<'_> {
    pub(super) fn admission(&self) -> SourceAdmission {
        self.program.admission()
    }
    pub(super) fn index(&self) -> &crate::frontend::declaration_index::DeclarationIndex<'_> {
        self.program.index()
    }
    /// Immutable snapshot of the fresh enum-bearing paid owner's current source
    /// charge. Ordinary owners have no enum index; this grants no admission and
    /// exposes neither the Cell nor a way to seed/reset it.
    pub(super) fn source_storage_bytes(&self) -> Option<usize> {
        if self.admission() == SourceAdmission::OwnedVectorPipeline {
            return Some(self.program.type_storage_cell().get());
        }
        #[cfg(test)]
        if self.admission() == SourceAdmission::BuiltinPipeline {
            return Some(self.program.type_storage_cell().get());
        }
        if super::resolve::requires_paid_source(self.index()) {
            return Some(self.program.type_storage_cell().get());
        }
        None
    }
    /// Admission at the conversion-association reserve boundary. Ordinary
    /// typing predates the paid lane, so derive the complete containing HIR
    /// plan now with this owner's existing meter, then add its live projection
    /// payload. This neither changes nor retroactively certifies earlier phases.
    pub(super) fn conversion_association_storage_bytes(&self) -> Result<usize, Box<Diagnostic>> {
        if self.admission() == SourceAdmission::OwnedVectorPipeline {
            let at = self.index().sources().eof();
            let plan =
                super::hir_budget::preflight_owned_vector_hir(self.index(), self.program.work())?
                    .ok_or_else(|| paid_state(at))?;
            // Paid inventory already charged actual retained capacity and paths.
            // Independently select the new-domain plan; it cannot be replaced by
            // the historical signature-only preflight or a caller-supplied seed.
            let dynamic = self
                .program
                .type_storage_cell()
                .get()
                .checked_sub(plan.total)
                .ok_or_else(|| paid_state(at))?;
            return plan.with_dynamic(dynamic, at);
        }
        if let Some(seed) = self.source_storage_bytes() {
            return Ok(seed);
        }
        let plan = super::hir_budget::preflight_conversion_hir(self.index(), self.program.work())?;
        let extra = self.conversion_capacity_excess()?;
        let dynamic = self
            .program
            .type_storage_cell()
            .get()
            .checked_add(extra)
            .ok_or_else(|| {
                error(
                    "E0400",
                    "conversion retained capacity overflow",
                    self.index().sources().eof(),
                )
            })?;
        plan.with_dynamic(dynamic, self.index().sources().eof())
    }
    pub(super) fn conversion_capacity_excess(&self) -> Result<usize, Box<Diagnostic>> {
        let mut inventory = super::hir_budget::CapacityExcess::new(
            self.program.work(),
            self.index().sources().eof(),
        );
        self.program.conversion_capacity_excess(&mut inventory)?;
        inventory.vector(&self.bodies)?;
        for body in &self.bodies {
            inventory.row()?;
            inventory.vector(&body.expressions)?;
            inventory.vector(&body.bindings)?;
            inventory.vector(&body.block_flows)?;
            inventory.vector(&body.projections)?;
            inventory.vector(&body.statement_projections)?;
            inventory.vector(&body.borrow_projections)?;
            for projection in &body.projections {
                inventory.row()?;
                if let Some(projection) = projection {
                    inventory.vector(&projection.path)?;
                }
            }
            for row in &body.statement_projections {
                inventory.row()?;
                inventory.vector(row)?;
                for projection in row {
                    inventory.row()?;
                    if let Some(projection) = projection {
                        inventory.vector(&projection.path)?;
                    }
                }
            }
            for projection in &body.borrow_projections {
                inventory.row()?;
                inventory.vector(&projection.projection.path)?;
            }
        }
        Ok(inventory.finish())
    }
    pub(super) fn work(&self) -> &crate::frontend::declaration_index::WorkMeter {
        self.program.work()
    }

    pub(super) fn records(&self) -> &[Record] {
        self.program.records()
    }
    pub(super) fn signatures(&self) -> &[Signature] {
        self.program.signatures()
    }
    pub(in crate::frontend::oir) fn entry(&self) -> Option<DefId> {
        self.program.entry()
    }
    pub(super) fn text(&self, span: Span) -> &str {
        self.program.text(span)
    }
    pub(super) fn functions(&self) -> impl ExactSizeIterator<Item = TypedOwnedFunction<'_>> {
        assert_eq!(self.program.functions().len(), self.bodies.len());
        assert_eq!(self.bodies.len(), self.index().source_function_count());
        assert_eq!(
            self.program.signatures().len(),
            self.index().function_count()
        );
        self.program
            .functions()
            .iter()
            .enumerate()
            .map(|(index, function)| {
                let body = &self.bodies[index];
                let signature = &self.program.signatures()[index];
                assert_eq!(function.id, DefId(index));
                assert_eq!(function.expressions.len(), body.expressions.len());
                assert_eq!(function.bindings.len(), body.bindings.len());
                assert_eq!(function.blocks.len(), body.block_flows.len());
                assert!(body.block_flows[function.body.0].returns_only());
                assert_eq!(&body.bindings[..signature.params.len()], &signature.params);
                TypedOwnedFunction {
                    records: self.records(),
                    admission: self.admission(),
                    function,
                    signatures: self.signatures(),
                    body,
                }
            })
    }
    /// Visit the original tokens of checked fields. A generic body can occur
    /// more than once, so callers compare declarations and deduplicate spans.
    fn visit_fields(
        &self,
        selected: Option<Span>,
        mut visit: impl FnMut(Span, Span) -> Result<(), Box<Diagnostic>>,
    ) -> Result<(), Box<Diagnostic>> {
        for function in self.functions() {
            let hir = function.hir();
            let at = function.signature().span;
            self.work().debit(1, at, "editor field function")?;
            if selected.is_some_and(|path| {
                path.file != hir.end.file || path.start < at.start || path.end > hir.end.end
            }) {
                continue;
            }
            let module = self.program.requester(hir.id)?;
            let syntax = self.index().sources().ast(module)?;
            let mut fields = |path: Span, includes_root: bool, fields: &[FieldId]| {
                // Literal and pattern spans include the value or binding.
                // Only the first identifier is the field in these cases.
                if fields.is_empty() || selected.is_some_and(|name| name.start != path.start) {
                    return Ok(());
                }
                self.work()
                    .debit(u64::from(usize::BITS), path, "editor field token lookup")?;
                let first = syntax.tokens.partition_point(projection_start(path.start));
                let mut tokens =
                    projection_identifiers(projection_window(&syntax.tokens[first..], path.end));
                if includes_root {
                    tokens.next();
                }
                for (token, field) in tokens.zip(fields) {
                    self.work().debit(1, path, "editor projection segment")?;
                    visit(
                        token.span,
                        self.records()[field.record.0].fields[field.index].name_span,
                    )?;
                }
                Ok::<_, Box<Diagnostic>>(())
            };
            for (ordinal, expression) in hir.expressions.iter().enumerate() {
                self.work().debit(1, at, "editor projection expression")?;
                match &expression.kind {
                    ExprKind::FieldRead { field_span, .. } => {
                        if let Some(projection) = function.expression_projection(ExprId(ordinal)) {
                            fields(*field_span, false, &projection.path)?;
                        }
                    }
                    ExprKind::StructLiteral {
                        fields: members, ..
                    } => {
                        for member in members {
                            self.work().debit(1, at, "editor field initializer")?;
                            fields(member.span, false, std::slice::from_ref(&member.field))?;
                        }
                    }
                    ExprKind::Call { args, .. } => {
                        for (argument, arg) in args.iter().enumerate() {
                            self.work().debit(1, at, "editor projection argument")?;
                            let (Argument::Borrow { name_span, .. }
                            | Argument::BorrowRange { name_span, .. }) = arg
                            else {
                                continue;
                            };
                            if selected.is_some_and(|path| path != *name_span) {
                                continue;
                            }
                            self.work().debit(
                                u64::from(usize::BITS),
                                *name_span,
                                "editor borrow projection lookup",
                            )?;
                            if let Some(projection) =
                                function.borrow_projection(ExprId(ordinal), argument)
                            {
                                fields(*name_span, true, &projection.path)?;
                            }
                        }
                    }
                    _ => {}
                }
            }
            for (block_id, block) in hir.blocks.iter().enumerate() {
                self.work().debit(1, at, "editor projection block")?;
                for (ordinal, statement) in block.body.iter().enumerate() {
                    self.work().debit(1, at, "editor projection statement")?;
                    let (path, includes_root) = match &statement.kind {
                        StmtKind::DestructureRecord {
                            fields: members, ..
                        } => {
                            for member in members {
                                self.work().debit(1, at, "editor field pattern")?;
                                fields(member.span, false, std::slice::from_ref(&member.field))?;
                            }
                            continue;
                        }
                        StmtKind::FieldAssign { field_span, .. } => (*field_span, false),
                        // At a call, this span contains only the argument.
                        // Zip its identifiers with the visible prefix of the
                        // path. The return statement owns the suffix tokens.
                        StmtKind::BorrowLet {
                            selector,
                            borrow_span,
                            ..
                        } => (selector.map_or(*borrow_span, |(_, arg)| arg), true),
                        StmtKind::Return(None) => {
                            let Some(selected) =
                                selection(self.program.index(), self.work(), hir.id)?
                            else {
                                continue;
                            };
                            (selected.path, true)
                        }
                        _ => continue,
                    };
                    if let Some(projection) =
                        function.statement_projection(BodyBlockId(block_id), ordinal)
                    {
                        fields(path, includes_root, &projection.path)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(in crate::frontend::oir) fn projection_definition(
        &self,
        path: Span,
        offset: usize,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        let mut target = None;
        let mut ambiguous = false;
        self.visit_fields(Some(path), |name, declaration| {
            if name.start <= offset && offset < name.end {
                ambiguous |= target.is_some_and(|prior| prior != declaration);
                target = Some(declaration);
            }
            Ok(())
        })?;
        Ok(if ambiguous { None } else { target })
    }

    pub(in crate::frontend::oir) fn field_references(
        &self,
        selection: crate::frontend::editor::FieldSelection,
        include_declaration: bool,
    ) -> Result<Vec<Span>, Box<Diagnostic>> {
        use crate::frontend::editor::{FieldSelection, MAX_REFERENCES};
        let target = match selection {
            FieldSelection::Declaration(name) => name,
            FieldSelection::Use { path, offset } => {
                let Some(name) = self.projection_definition(path, offset)? else {
                    return Ok(Vec::new());
                };
                name
            }
        };
        let mut locations = std::collections::BTreeMap::new();
        let key = |name: Span| (name.file.0, name.start, name.end);
        if include_declaration {
            locations.insert(key(target), target);
        }
        self.visit_fields(None, |name, declaration| {
            if declaration == target {
                locations.insert(key(name), name);
                if locations.len() > MAX_REFERENCES {
                    return Err(diagnostic(
                        "E0400",
                        "editor",
                        "field references exceed the result limit",
                        Some(target),
                    ));
                }
            }
            Ok(())
        })?;
        Ok(locations.into_values().collect())
    }

    pub(super) fn validate_function_signatures(&self) -> Result<(), Box<Diagnostic>> {
        if self.bodies.len() != self.index().source_function_count() {
            return Err(paid_state(self.index().sources().eof()));
        }
        self.program.validate_function_signatures()
    }
}
impl<'a> TypedOwnedFunction<'a> {
    pub(super) fn pattern_fields(&self, record: RecordId) -> &'a [Field] {
        &self.records[record.0].fields
    }
    pub(super) fn is_copy(&self, aggregate: AggregateTy) -> bool {
        match aggregate {
            AggregateTy::Record(id) => self.records.get(id.0).is_some_and(|record| record.is_copy),
            _ => false,
        }
    }
    pub(super) fn admission(&self) -> SourceAdmission {
        self.admission
    }
    pub(super) fn hir(&self) -> &'a Function {
        self.function
    }
    pub(super) fn signature(&self) -> &'a Signature {
        &self.signatures[self.function.id.0]
    }
    pub(super) fn call_parameter_ty(&self, target: DefId, position: usize) -> ParameterTy {
        self.signatures[target.0].params[position]
    }
    pub(super) fn expression_ty(&self, id: ExprId) -> ValueTy {
        self.body.expressions[id.0]
    }
    pub(super) fn binding_ty(&self, id: BindingId) -> ParameterTy {
        self.body.bindings[id.0]
    }
    pub(super) fn block_flow(&self, id: BodyBlockId) -> FlowSummary {
        self.body.block_flows[id.0]
    }
    pub(super) fn expression_projection(&self, id: ExprId) -> Option<&'a Projection> {
        self.body.projections[id.0].as_ref()
    }
    pub(super) fn borrow_projection(
        &self,
        expression: ExprId,
        argument: usize,
    ) -> Option<&'a Projection> {
        self.body
            .borrow_projections
            .binary_search_by_key(&(expression.0, argument), |entry| {
                (entry.expression.0, entry.argument)
            })
            .ok()
            .map(|index| &self.body.borrow_projections[index].projection)
    }
    pub(super) fn statement_projection(
        &self,
        block: BodyBlockId,
        index: usize,
    ) -> Option<&'a Projection> {
        self.body.statement_projections[block.0][index].as_ref()
    }
}
fn diagnostic(
    code: &'static str,
    stage: &'static str,
    message: impl std::fmt::Display,
    span: Option<Span>,
) -> Box<Diagnostic> {
    owned_diagnostic::diagnostic(code, stage, format_args!("{message}"), span)
}
fn error(code: &'static str, message: impl std::fmt::Display, span: Span) -> Box<Diagnostic> {
    diagnostic(code, "type", message, Some(span))
}
trait Label {
    fn owned_secondary(self, span: Span, message: &'static str) -> Self;
}
impl Label for Box<Diagnostic> {
    fn owned_secondary(self, span: Span, message: &'static str) -> Self {
        owned_diagnostic::secondary(self, span, format_args!("{message}"))
    }
}
#[allow(clippy::large_enum_variant)] // Both bounded formatter frames are preaccounted; no heap allocation.
enum TypeName<'a> {
    ByteBuf,
    File,
    Vector(Ty),
    RecordVector(PreparedTypeName<'a>),
    Scalar(Ty),
    Array(FixedArrayTy),
    Record(PreparedTypeName<'a>),
}
impl std::fmt::Display for TypeName<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ByteBuf => write!(f, "alloc::bytes::ByteBuf"),
            Self::File => write!(f, "std::fs::File"),
            Self::Vector(element) => write!(f, "alloc::vec::Vec<{element}>"),
            Self::RecordVector(element) => write!(f, "alloc::vec::Vec<{element}>"),
            Self::Scalar(ty) => write!(f, "{ty}"),
            Self::Array(ty) => write!(f, "[{}; {}]", ty.element(), ty.length()),
            Self::Record(name) => write!(f, "{name}"),
        }
    }
}
fn type_name<'a>(
    program: &ResolvedOwnedProgram<'a>,
    ty: ValueTy,
    span: Span,
) -> Result<TypeName<'a>, Box<Diagnostic>> {
    match ty {
        ValueTy::Owned(AggregateTy::OwnedRecordVector(record))
            if program.admission() == SourceAdmission::OwnedVectorPipeline
                && program.index().is_owned_vector_candidate_pipeline() =>
        {
            program
                .prepare_name(record, span)
                .map(TypeName::RecordVector)
        }
        ValueTy::Owned(AggregateTy::OwnedRecordVector(_)) => Err(error(
            "E0300",
            "vectors of owned records are not yet supported",
            span,
        )),
        ValueTy::Owned(AggregateTy::OwnedEnumVector(enumeration))
            if program.admission() == SourceAdmission::OwnedVectorPipeline
                && program.index().is_owned_vector_candidate_pipeline() =>
        {
            program
                .query()
                .prepare_nominal_type_name(
                    NominalId::Enum(program.index().template_enum_for_instance(enumeration)?),
                    span,
                )
                .map(TypeName::RecordVector)
        }
        ValueTy::Owned(AggregateTy::OwnedEnumVector(_)) => Err(error(
            "E0300",
            "vectors of owned enums require the owned vector pipeline",
            span,
        )),
        ValueTy::Scalar(ty) => Ok(TypeName::Scalar(ty)),
        ValueTy::Owned(AggregateTy::ByteBuf) => Ok(TypeName::ByteBuf),
        ValueTy::Owned(AggregateTy::File) => Ok(TypeName::File),
        ValueTy::Owned(AggregateTy::Vector(element)) => Ok(TypeName::Vector(element)),
        ValueTy::Owned(AggregateTy::RecordVector(record)) => program
            .prepare_name(record, span)
            .map(TypeName::RecordVector),
        ValueTy::Owned(AggregateTy::Record(record)) => {
            program.prepare_name(record, span).map(TypeName::Record)
        }
        ValueTy::Owned(AggregateTy::FixedArray(array)) => Ok(TypeName::Array(array)),
        ValueTy::Owned(AggregateTy::Enum(enumeration)) => program
            .query()
            .prepare_nominal_type_name(
                NominalId::Enum(program.index().template_enum_for_instance(enumeration)?),
                span,
            )
            .map(TypeName::Record),
    }
}
fn mismatch(
    program: &ResolvedOwnedProgram<'_>,
    expected: ValueTy,
    actual: ValueTy,
    span: Span,
) -> Box<Diagnostic> {
    // Complete both bounded preparations before invoking infallible Display.
    let expected = match type_name(program, expected, span) {
        Ok(name) => name,
        Err(error) => return error,
    };
    let actual = match type_name(program, actual, span) {
        Ok(name) => name,
        Err(error) => return error,
    };
    error(
        "E0300",
        format_args!("type mismatch: expected {expected}, found {actual}"),
        span,
    )
}
fn immutable(function: &Function, binding: BindingId, span: Span) -> Box<Diagnostic> {
    error("E0304", "operation requires a mutable owned binding", span).owned_secondary(
        function.bindings[binding.0].span,
        "immutable binding declared here",
    )
}
pub(in crate::frontend::oir) fn check(
    program: ResolvedOwnedProgram<'_>,
) -> Result<TypedOwnedProgram<'_>, Vec<Diagnostic>> {
    check_ordinary(program, None)
}

fn check_ordinary<'s>(
    program: ResolvedOwnedProgram<'s>,
    session: Option<&mut incremental::Session>,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    program
        .index()
        .require_no_builtin_candidate()
        .map_err(|error| vec![*error])?;
    // A paid statistics owner must never select the legacy storage branch.
    // Deny before phase observation, borrowed preparation or any body vectors.
    #[cfg(test)]
    if matches!(
        program.admission(),
        SourceAdmission::ObserveEnumTypes
            | SourceAdmission::EnumPipeline
            | SourceAdmission::BuiltinPipeline
    ) {
        return Err(vec![*diagnostic(
            "E0500",
            "type",
            "paid enum type observation requires its private checker",
            None,
        )]);
    }
    if super::resolve::requires_paid_source(program.index()) {
        return Err(vec![*diagnostic(
            "E0500",
            "type",
            "enum-bearing source requires fresh paid typing",
            None,
        )]);
    }
    match check_bodies_in_session(&program, None, session) {
        Ok(bodies) => Ok(TypedOwnedProgram { program, bodies }),
        Err(diagnostics) => Err(diagnostics),
    }
}

/// Construction-local borrows only. Ordinary checking supplies None; the one
/// private fresh fixed-statistics helper constructs the paid context.
struct ProgramPaid<'borrow, 'hir> {
    plan: &'borrow mut storage::TypePlan<'hir>,
    allocator: &'borrow mut Allocator,
    projection_bytes: &'borrow std::cell::Cell<usize>,
    observed: &'borrow mut storage::TypedObserved,
}
struct BodyPaid<'borrow> {
    quota: &'borrow mut storage::FunctionQuota,
    allocator: &'borrow mut Allocator,
    projection_bytes: &'borrow std::cell::Cell<usize>,
    observed: &'borrow mut storage::TypedObserved,
}
// Explicit checker-only context/receiver surfaces. HirPlan passively prices
// these once after source selection. ProgramPaid construction, fresh-owner
// and observation transports have separate passive banks; the entry is denied;
// no paid checker caller or source observation is enabled by this accounting.
// Existing T0 stage/frame/actuals/presence/quota/Bodies receivers stay assigned
// there; retained cache headers cannot pay these independent local receivers.
#[allow(dead_code)]
pub(super) struct PaidProgramControls {
    argument: Option<&'static mut ProgramPaid<'static, 'static>>,
    reborrow: Option<&'static mut ProgramPaid<'static, 'static>>,
    selected: &'static mut ProgramPaid<'static, 'static>,
    enum_types: bool,
    bodies_room: Result<(), Box<Diagnostic>>,
}
#[allow(dead_code)]
pub(super) struct PaidBodyControls {
    constructed: BodyPaid<'static>,
    constructor_borrow: &'static mut BodyPaid<'static>,
    constructor_option: Option<&'static mut BodyPaid<'static>>,
    argument: Option<&'static mut BodyPaid<'static>>,
    mutable_reborrow: Option<&'static mut BodyPaid<'static>>,
    mutable_selected: &'static mut BodyPaid<'static>,
    shared_reborrow: Option<&'static BodyPaid<'static>>,
    shared_selected: &'static BodyPaid<'static>,
    // Additional named outcome between check_body's return and final match.
    checked: Result<TypedBody, Box<Diagnostic>>,
    parameter_guard: bool,
    frame_room: Result<(), Box<Diagnostic>>,
    row_room: Result<(), Box<Diagnostic>>,
    // The initializer frame encloses (rather than replaces) expression frames.
    initializer_argument: Option<&'static mut BodyPaid<'static>>,
    // The final call moves this Option into expression_type, without reborrow.
    initializer_transfer: Option<&'static mut BodyPaid<'static>>,
}
#[allow(dead_code)]
pub(super) struct PaidBodyReceivers {
    expression_projections: Vec<Option<Projection>>,
    statement_projections: Vec<Vec<Option<Projection>>>,
    paid_statement_rows: Vec<Vec<Option<Projection>>>,
    borrow_projections: Vec<BorrowProjection>,
    final_bindings: Vec<ParameterTy>,
    final_flows: Vec<FlowSummary>,
    final_expressions: Vec<ValueTy>,
}
#[allow(dead_code)]
pub(super) struct PaidRowReceiver {
    row: Vec<Option<Projection>>,
}
#[allow(dead_code)]
pub(super) struct PaidExpressionReborrows {
    argument: Option<&'static mut BodyPaid<'static>>,
    child_reborrow: Option<&'static mut BodyPaid<'static>>,
    selected: &'static mut BodyPaid<'static>,
    room: Result<(), Box<Diagnostic>>,
}

// Stage C's source-call roles have separate passive charges. The existing
// PaidBodyControls embeds the actual enlarged BodyPaid once, so its sizeof
// necessarily grows; that does not pay these separate outcomes/selections.
// Stage A already models sampler/completion inputs and full helper/caller
// Results. Do not duplicate those complete transports in these source banks.
#[allow(dead_code)]
struct ProgramObservationControls {
    bodies_reborrow: Option<&'static mut ProgramPaid<'static, 'static>>,
    bodies_selected: &'static mut ProgramPaid<'static, 'static>,
    bodies_source: crate::frontend::declaration_index::SourceOwner<'static>,
    bodies_origin: Span,
    plan_selected: &'static mut ProgramPaid<'static, 'static>,
    plan_work_return: &'static crate::frontend::declaration_index::WorkMeter,
    plan_source: crate::frontend::declaration_index::SourceOwner<'static>,
    plan_origin: Span,
}
#[allow(dead_code)]
struct BodyCompletionControls {
    // Separate from both check_body's full return and the outer checked local.
    body_result: Result<TypedBody, Box<Diagnostic>>,
    body_succeeded: bool,
    quota_work_return: &'static crate::frontend::declaration_index::WorkMeter,
}
// Remaining Stage C source selections, passively charged. Helper inputs and
// complete sample/endpoint/path Results stay in their actual Stage A models.
#[allow(dead_code)]
struct BodySamplingControls {
    // BindingStage, ExpressionStage, ExpressionProjections, BorrowProjections,
    // FlowStage, TypeFrames reserve/endpoint, BindingFinal and FlowFinal.
    reborrows: [Option<&'static mut BodyPaid<'static>>; 9],
    // The same nine plus ExpressionFinal's terminal Some(paid) selection.
    selected: [&'static mut BodyPaid<'static>; 10],
    // Finalization now borrows rather than consuming the paid Option, so the
    // subsequent final sample can consume that original Option without copying.
    final_expression_reborrow: Option<&'static mut BodyPaid<'static>>,
}
#[allow(dead_code)]
struct CallSamplingControls {
    materialized_reborrow: Option<&'static mut BodyPaid<'static>>,
    // Initial sample and terminal endpoint; only the former creates a reborrow.
    selected: [&'static mut BodyPaid<'static>; 2],
}
#[allow(dead_code)]
struct LiteralSamplingControls {
    materialized_reborrow: Option<&'static mut BodyPaid<'static>>,
    selected: [&'static mut BodyPaid<'static>; 2],
}
#[allow(dead_code)]
struct ProjectionSamplingControls {
    reborrow: Option<&'static mut BodyPaid<'static>>,
    selected: &'static mut BodyPaid<'static>,
}
// No-value sizing, with only the existing fixed sizing helper's
// plain-return role. No pricing array or future owner/context constructor.
#[allow(dead_code)]
pub(super) const fn program_observation_control_bytes() -> usize {
    std::mem::size_of::<ProgramObservationControls>()
}
#[allow(dead_code)]
pub(super) const fn body_completion_control_bytes() -> usize {
    std::mem::size_of::<BodyCompletionControls>()
}
#[allow(dead_code)]
pub(super) const fn observed_program_context_bytes() -> usize {
    std::mem::size_of::<ProgramPaid<'static, 'static>>()
}
#[allow(dead_code)]
pub(super) const fn observed_body_context_bytes() -> usize {
    std::mem::size_of::<BodyPaid<'static>>()
}
#[allow(dead_code)]
pub(super) const fn body_sampling_control_bytes() -> usize {
    std::mem::size_of::<BodySamplingControls>()
}
#[allow(dead_code)]
pub(super) const fn call_sampling_control_bytes() -> usize {
    std::mem::size_of::<CallSamplingControls>()
}
#[allow(dead_code)]
pub(super) const fn literal_sampling_control_bytes() -> usize {
    std::mem::size_of::<LiteralSamplingControls>()
}
#[allow(dead_code)]
pub(super) const fn projection_sampling_control_bytes() -> usize {
    std::mem::size_of::<ProjectionSamplingControls>()
}

fn paid_state(at: Span) -> Box<Diagnostic> {
    error("E0500", "invalid paid checker storage state", at)
}

/// Sole caller is resolve's private fresh construction. Admission and
/// seed equality are consistency checks, not authority to reuse another owner.
#[cfg(test)]
#[allow(dead_code)]
pub(super) fn observe_enum_type_storage(
    program: &ResolvedOwnedProgram<'_>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
) -> Result<storage::TypeStorageObservation, Vec<Diagnostic>> {
    program
        .index()
        .require_no_builtin_candidate()
        .map_err(|error| vec![*error])?;
    let work = program.work();
    let at = program.index().sources().eof();
    if program.admission() != SourceAdmission::ObserveEnumTypes {
        let error = paid_state(at);
        work.record_error(&error);
        return Err(vec![*error]);
    }
    let total = program.type_storage_cell();
    if total.get() != source.total {
        let error = paid_state(at);
        work.record_error(&error);
        return Err(vec![*error]);
    }
    let attempts_before = allocator.attempts;
    let typed_observation;
    {
        match storage::prepare(
            program.records(),
            program.signatures(),
            program.functions(),
            source,
            work,
            at,
        ) {
            Ok(mut plan) => {
                let mut observed = storage::TypedObserved::new();
                let bodies = {
                    let mut context = ProgramPaid {
                        plan: &mut plan,
                        allocator: &mut *allocator,
                        projection_bytes: total,
                        observed: &mut observed,
                    };
                    // A Vec failure was already recorded by the shared core.
                    check_bodies(program, Some(&mut context))?
                };
                match typed_inventory::bodies(program, &bodies) {
                    Ok(inventory) => {
                        let attempts_after = allocator.attempts;
                        let delta_option = attempts_after.checked_sub(attempts_before);
                        match delta_option {
                            Some(delta) => match storage::reconcile_typed_storage(
                                &observed,
                                &inventory,
                                plan.counts(),
                                source,
                                total,
                                delta,
                                work,
                                at,
                            ) {
                                Ok(observation) => typed_observation = observation,
                                Err(error) => {
                                    work.record_error(&error);
                                    return Err(vec![*error]);
                                }
                            },
                            None => {
                                let error = error(
                                    "E0400",
                                    "typed allocation attempt counter regressed",
                                    at,
                                );
                                work.record_error(&error);
                                return Err(vec![*error]);
                            }
                        }
                    }
                    Err(error) => {
                        work.record_error(&error);
                        return Err(vec![*error]);
                    }
                }
            }
            Err(error) => {
                work.record_error(&error);
                return Err(vec![*error]);
            }
        }
    }
    // Bodies, inventory, local rights and online samples dropped at the lexical
    // scope boundary; only lifetime-free fixed facts reach this return.
    Ok(typed_observation)
}

#[derive(Debug)]
#[allow(dead_code)]
pub(super) struct EnumPipelineTypedOutput {
    pub(super) typed: storage::TypeStorageObservation,
    pub(super) pipeline: super::program::EnumPipelineFacts,
    pub(super) llvm: Option<Result<String, Box<Diagnostic>>>,
}

/// The sole caller is resolve's closed fresh pipeline construction. No typed
/// owner, raw program or witness escapes this continuation.
#[cfg(test)]
#[allow(dead_code)]
pub(super) fn finish_enum_pipeline(
    program: ResolvedOwnedProgram<'_>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    request: super::resolve::EnumPipelineRequest,
) -> Result<EnumPipelineTypedOutput, Vec<Diagnostic>> {
    program
        .index()
        .require_no_builtin_candidate()
        .map_err(|error| vec![*error])?;
    let bodies;
    let typed_observation;
    {
        let work = program.work();
        let at = program.index().sources().eof();
        if program.admission() != SourceAdmission::EnumPipeline || program.index().enum_count() == 0
        {
            let error = paid_state(at);
            work.record_error(&error);
            return Err(vec![*error]);
        }
        let total = program.type_storage_cell();
        if total.get() != source.total {
            let error = paid_state(at);
            work.record_error(&error);
            return Err(vec![*error]);
        }
        let attempts_before = allocator.attempts;
        {
            match storage::prepare(
                program.records(),
                program.signatures(),
                program.functions(),
                source,
                work,
                at,
            ) {
                Ok(mut plan) => {
                    let mut observed = storage::TypedObserved::new();
                    bodies = {
                        let mut context = ProgramPaid {
                            plan: &mut plan,
                            allocator: &mut *allocator,
                            projection_bytes: total,
                            observed: &mut observed,
                        };
                        // A Vec failure was already recorded by the shared core.
                        check_bodies(&program, Some(&mut context))?
                    };
                    match typed_inventory::bodies(&program, &bodies) {
                        Ok(inventory) => {
                            let attempts_after = allocator.attempts;
                            let delta_option = attempts_after.checked_sub(attempts_before);
                            match delta_option {
                                Some(delta) => match storage::reconcile_typed_storage(
                                    &observed,
                                    &inventory,
                                    plan.counts(),
                                    source,
                                    total,
                                    delta,
                                    work,
                                    at,
                                ) {
                                    Ok(observation) => typed_observation = observation,
                                    Err(error) => {
                                        work.record_error(&error);
                                        return Err(vec![*error]);
                                    }
                                },
                                None => {
                                    let error = error(
                                        "E0400",
                                        "typed allocation attempt counter regressed",
                                        at,
                                    );
                                    work.record_error(&error);
                                    return Err(vec![*error]);
                                }
                            }
                        }
                        Err(error) => {
                            work.record_error(&error);
                            return Err(vec![*error]);
                        }
                    }
                }
                Err(error) => {
                    work.record_error(&error);
                    return Err(vec![*error]);
                }
            }
        }
    }
    let typed = TypedOwnedProgram { program, bodies };
    let pipeline = super::program::observe_enum_pipeline(&typed, request)?;
    drop(typed);
    Ok(EnumPipelineTypedOutput {
        typed: typed_observation,
        pipeline: pipeline.facts,
        llvm: pipeline.llvm,
    })
}

/// Only resolve::type_enum_source calls this paid production completion.
/// Return the ordinary typed owner only after inventory and reconciliation.
#[allow(dead_code)]
pub(super) fn finish_enum_source<'s>(
    program: ResolvedOwnedProgram<'s>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    resolver_end: usize,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    finish_enum_session(program, source, allocator, resolver_end, None)
}

pub(super) fn finish_enum_session<'s>(
    program: ResolvedOwnedProgram<'s>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    resolver_end: usize,
    request: Option<&mut Pending>,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    if program.admission() != SourceAdmission::Executable
        || !super::resolve::requires_paid_source(program.index())
    {
        return Err(vec![*paid_state(program.index().sources().eof())]);
    }
    program
        .index()
        .require_current_source_pipeline()
        .map_err(|error| vec![*error])?;
    if program.index().builtin_set() != crate::frontend::builtin_catalog::BuiltinSet::None {
        program
            .validate_function_signatures()
            .map_err(|error| vec![*error])?;
    }
    finish_paid_source(program, source, allocator, resolver_end, request)
}

pub(super) fn finish_owned_vector_source<'s>(
    program: ResolvedOwnedProgram<'s>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    resolver_end: usize,
    request: Option<&mut Pending>,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    if program.admission() != SourceAdmission::OwnedVectorPipeline
        || !program.index().is_owned_vector_candidate_pipeline()
    {
        return Err(vec![*paid_state(program.index().sources().eof())]);
    }
    program
        .validate_function_signatures()
        .map_err(|error| vec![*error])?;
    finish_paid_source(program, source, allocator, resolver_end, request)
}

/// Private construction-local completion; no executable admission is minted.
#[cfg(test)]
pub(super) fn finish_builtin_source<'s>(
    program: ResolvedOwnedProgram<'s>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    resolver_end: usize,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    program
        .index()
        .require_builtin_candidate_pipeline()
        .map_err(|error| vec![*error])?;
    if program.admission() != SourceAdmission::BuiltinPipeline {
        return Err(vec![*paid_state(program.index().sources().eof())]);
    }
    program
        .validate_function_signatures()
        .map_err(|error| vec![*error])?;
    finish_paid_source(program, source, allocator, resolver_end, None)
}

/// Negative-only qualification: no owner, raw payload, or witness escapes.
/// Empty bodies make advancing past either raw gate observable immediately.
#[cfg(test)]
pub(super) fn assert_paid_source_rejected_before_completion_and_lowering(
    program: ResolvedOwnedProgram<'_>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
) {
    assert!(!program.admission().allows_paid_source(program.index()));
    let before = allocator.attempts;
    let typed = TypedOwnedProgram {
        program,
        bodies: Vec::new(),
    };
    super::budget::reset_guard_counts();
    assert!(super::budget::preflight(&typed, super::budget::Limits::DEFAULT).is_err());
    assert!(super::lower::lower(&typed).is_err());
    assert_eq!(super::budget::guard_counts(), [0; 7]);
    let TypedOwnedProgram { program, bodies } = typed;
    drop(bodies);
    assert!(finish_paid_source(program, source, allocator, before, None).is_err());
    assert_eq!(allocator.attempts, before);
}

// The condition keeps production and private-test admission branches explicit.
#[allow(clippy::blocks_in_conditions)]
fn finish_paid_source<'s>(
    program: ResolvedOwnedProgram<'s>,
    source: &super::hir_budget::HirPlan,
    allocator: &mut Allocator,
    resolver_end: usize,
    request: Option<&mut Pending>,
) -> Result<TypedOwnedProgram<'s>, Vec<Diagnostic>> {
    // Completion independently checks the same exact source/admission pair,
    // including a private Output candidate with an empty inventory.
    if !program.admission().allows_paid_source(program.index()) {
        return Err(vec![*paid_state(program.index().sources().eof())]);
    }
    let bodies;
    let _typed_observation;
    {
        let work = program.work();
        let at = program.index().sources().eof();
        let total = program.type_storage_cell();
        if total.get() != source.total {
            let error = paid_state(at);
            work.record_error(&error);
            return Err(vec![*error]);
        }
        if allocator.attempts != resolver_end {
            let error = paid_state(at);
            work.record_error(&error);
            return Err(vec![*error]);
        }
        let attempts_before = allocator.attempts;
        {
            match storage::prepare(
                program.records(),
                program.signatures(),
                program.functions(),
                source,
                work,
                at,
            ) {
                Ok(mut plan) => {
                    let mut session = request.and_then(|request| request.start(&program));
                    let mut observed = storage::TypedObserved::new();
                    bodies = {
                        let mut context = ProgramPaid {
                            plan: &mut plan,
                            allocator: &mut *allocator,
                            projection_bytes: total,
                            observed: &mut observed,
                        };
                        // A Vec failure was already recorded by the shared core.
                        check_bodies_in_session(
                            &program,
                            Some(&mut context),
                            session.as_deref_mut(),
                        )?
                    };
                    match typed_inventory::bodies(&program, &bodies) {
                        Ok(inventory) => {
                            let attempts_after = allocator.attempts;
                            let delta_option = attempts_after.checked_sub(attempts_before);
                            match delta_option {
                                Some(delta) => match storage::reconcile_session_storage(
                                    &observed,
                                    &inventory,
                                    plan.counts(),
                                    source,
                                    total,
                                    delta,
                                    work,
                                    at,
                                    session.as_deref().map(|s| &s.transferred),
                                ) {
                                    Ok(observation) => _typed_observation = observation,
                                    Err(error) => {
                                        work.record_error(&error);
                                        return Err(vec![*error]);
                                    }
                                },
                                None => {
                                    let error = error(
                                        "E0400",
                                        "typed allocation attempt counter regressed",
                                        at,
                                    );
                                    work.record_error(&error);
                                    return Err(vec![*error]);
                                }
                            }
                        }
                        Err(error) => {
                            work.record_error(&error);
                            return Err(vec![*error]);
                        }
                    }
                }
                Err(error) => {
                    work.record_error(&error);
                    return Err(vec![*error]);
                }
            }
        }
    }
    Ok(TypedOwnedProgram { program, bodies })
}

// Stage D's separately prepaid caller/return roles. PreparationCarriers
// already owns the caller TypePlan and BorrowedCheckCarriers the caller Bodies;
// Stage A owns the observed constructor/return and count-access transports;
// Stage B owns inventory/reconciliation full boxed-error returns. The narrow
// cell accessor owns its returned/caller reference, not a new owned Cell here.
#[allow(dead_code)]
struct BorrowedTypeObservationCarriers {
    program: &'static ResolvedOwnedProgram<'static>,
    source: &'static super::hir_budget::HirPlan,
    allocator: &'static mut Allocator,
    work_return: &'static crate::frontend::declaration_index::WorkMeter,
    work: &'static crate::frontend::declaration_index::WorkMeter,
    sources: crate::frontend::declaration_index::SourceOwner<'static>,
    origin: Span,
    admission_return: SourceAdmission,
    admission_mismatch: bool,
    initial_cell: usize,
    seed_mismatch: bool,
    attempts_before: usize,
    records_return: &'static [Record],
    signatures_return: &'static [Signature],
    functions_return: &'static [Function],
    observed: storage::TypedObserved,
    context: ProgramPaid<'static, 'static>,
    context_borrow: &'static mut ProgramPaid<'static, 'static>,
    context_option: Option<&'static mut ProgramPaid<'static, 'static>>,
    // Caller-created inventory argument, distinct from owned Bodies and the
    // callee's BodyInventoryCarriers.bodies input.
    inventory_bodies_borrow: &'static Vec<TypedBody>,
    inventory: storage::TypedInventory,
    observed_borrow: &'static storage::TypedObserved,
    inventory_borrow: &'static storage::TypedInventory,
    attempts_after: usize,
    delta_option: Option<usize>,
    delta: usize,
    observation_pattern: storage::TypeStorageObservation,
    typed_observation: storage::TypeStorageObservation,
    returned: Result<storage::TypeStorageObservation, Vec<Diagnostic>>,
}
#[allow(dead_code)]
pub(super) const fn borrowed_type_observation_carrier_bytes() -> usize {
    std::mem::size_of::<BorrowedTypeObservationCarriers>()
}
#[allow(dead_code)]
pub(super) const fn borrowed_type_observation_return_bytes() -> usize {
    std::mem::size_of::<Result<storage::TypeStorageObservation, Vec<Diagnostic>>>()
}

/// One borrowed semantic checker. Only the private fixed-statistics path may
/// supply paid state. Policy/context equality is not provenance; that authority
/// comes from the single fresh resolver construction and its lexical lifetime.
#[cfg(test)]
fn check_bodies(
    program: &ResolvedOwnedProgram<'_>,
    paid: Option<&mut ProgramPaid<'_, '_>>,
) -> Result<Vec<TypedBody>, Vec<Diagnostic>> {
    check_bodies_in_session(program, paid, None)
}

fn check_bodies_in_session(
    program: &ResolvedOwnedProgram<'_>,
    mut paid: Option<&mut ProgramPaid<'_, '_>>,
    mut session: Option<&mut incremental::Session>,
) -> Result<Vec<TypedBody>, Vec<Diagnostic>> {
    let enum_types = match program.admission() {
        SourceAdmission::OwnedVectorPipeline => true,
        SourceAdmission::Executable => super::resolve::requires_paid_source(program.index()),
        #[cfg(test)]
        SourceAdmission::ObserveEnumTypes
        | SourceAdmission::EnumPipeline
        | SourceAdmission::BuiltinPipeline => true,
        #[cfg(test)]
        SourceAdmission::ObserveArrayTypes
        | SourceAdmission::ObserveArrayPipeline
        | SourceAdmission::ArrayConsumer => false,
    };
    if enum_types != paid.is_some() {
        return Err(vec![*diagnostic(
            "E0500",
            "type",
            "paid checker admission and storage disagree",
            None,
        )]);
    }
    program.work().phase("type");
    let mut bodies = match paid.as_deref_mut() {
        Some(paid) => paid
            .plan
            .reserve_bodies(paid.allocator, program.index().sources().eof())
            .map_err(|error| {
                program.work().record_error(&error);
                vec![*error]
            })?,
        None => Vec::new(),
    };
    if let Some(paid) = paid.as_deref_mut() {
        if let Err(error) =
            paid.observed
                .materialized(Kind::Bodies, &bodies, program.index().sources().eof())
        {
            // Adapt exactly once to the core's diagnostics boundary. No
            // partial body collection or observation escapes this failure.
            program.work().record_error(&error);
            return Err(vec![*error]);
        }
    }
    let mut diagnostics = Vec::new();
    for function in program.functions() {
        if diagnostics.len() >= MAX_DIAGNOSTICS {
            break;
        }
        let checked = match paid.as_deref_mut() {
            Some(paid) => match paid.plan.partition_next(program.work(), function.end) {
                Ok(mut quota) => {
                    if quota.ordinal != function.id.0 {
                        let error = paid_state(function.end);
                        program.work().record_error(&error);
                        diagnostics.push(*error);
                        break;
                    }
                    let body_result = {
                        let mut context = BodyPaid {
                            quota: &mut quota,
                            allocator: &mut *paid.allocator,
                            projection_bytes: paid.projection_bytes,
                            observed: &mut *paid.observed,
                        };
                        match session.as_deref_mut() {
                            Some(session) => session.check(program, function, Some(&mut context)),
                            None => check_body(program, function, Some(&mut context)),
                        }
                    };
                    // The context borrow has ended, but the completed body's
                    // buffers remain owned by body_result during completion.
                    if body_result.is_ok() {
                        if let Err(error) = quota.complete(program.work(), function.end) {
                            program.work().record_error(&error);
                            diagnostics.push(*error);
                            break;
                        }
                    }
                    body_result
                }
                Err(error) => {
                    // A failed atomic partition leaves its ordinal unchanged.
                    // Never continue, retry, or reuse those unconsumed rights.
                    program.work().record_error(&error);
                    diagnostics.push(*error);
                    break;
                }
            },
            None => match session.as_deref_mut() {
                Some(session) => session.check(program, function, None),
                None => check_body(program, function, None),
            },
        };
        match checked {
            Ok(body) => {
                if paid.is_some() {
                    if let Err(error) =
                        storage::room(&bodies, program.functions().len(), function.end)
                    {
                        program.work().record_error(&error);
                        diagnostics.push(*error);
                        break;
                    }
                }
                bodies.push(body)
            }
            Err(error) => {
                // Only actual body errors after a consumed partition retain
                // the historical per-function diagnostic continuation.
                program.work().record_error(&error);
                diagnostics.push(*error)
            }
        }
    }
    if diagnostics.is_empty() {
        if let Some(paid) = paid {
            if let Err(error) = paid
                .plan
                .complete(program.work(), program.index().sources().eof())
            {
                program.work().record_error(&error);
                diagnostics.push(*error);
                return Err(diagnostics);
            }
        }
        Ok(bodies)
    } else {
        Err(diagnostics)
    }
}
// Complete new borrowed-core transports. The core's local Bodies header is
// the existing T0 BodiesReserveCarriers caller role and is not added again.
// This bank adds the distinct returned collection and consuming caller receiver.
// The primary owner remains the owner embedded in the existing complete
// TypedOwnedProgram envelope. Its new borrow does not copy that owner.
#[allow(dead_code)]
struct BorrowedCheckCarriers {
    program_borrows: [&'static ResolvedOwnedProgram<'static>; 2],
    functions: &'static [Function],
    iterator: std::slice::Iter<'static, Function>,
    next: Option<&'static Function>,
    function: &'static Function,
    returned: Result<Vec<TypedBody>, Vec<Diagnostic>>,
    caller_bodies: Vec<TypedBody>,
}
#[allow(dead_code)]
struct BorrowedBodyReturnCarriers {
    // check_body's complete construction, fallible return, and success pattern
    // coexist conservatively with the already prepaid retained Bodies slot.
    constructed: TypedBody,
    returned: Result<TypedBody, Box<Diagnostic>>,
    caller: TypedBody,
}
pub(super) const fn borrowed_check_carrier_bytes() -> usize {
    std::mem::size_of::<BorrowedCheckCarriers>()
}
pub(super) const fn borrowed_body_return_carrier_bytes() -> usize {
    std::mem::size_of::<BorrowedBodyReturnCarriers>()
}

// Shared semantic factories make their exact opaque output types available to
// the non-invoking layout witness below. No source owner is made for sizing.
fn projection_start(bound: usize) -> impl FnMut(&Token) -> bool {
    move |token| token.span.end <= bound
}
fn projection_end(end: usize) -> impl FnMut(&&Token) -> bool + Clone {
    move |token| token.span.start < end
}
fn projection_window(tokens: &[Token], end: usize) -> impl Iterator<Item = &Token> + Clone {
    tokens.iter().take_while(projection_end(end))
}
fn projection_identifier() -> impl FnMut(&&Token) -> bool + Clone {
    |token| token.kind == crate::frontend::lexer::Kind::Ident
}
fn projection_identifiers<'a>(
    tokens: impl Iterator<Item = &'a Token> + Clone,
) -> impl Iterator<Item = &'a Token> + Clone {
    tokens.filter(projection_identifier())
}
fn projection_field_predicate<'borrow, 'src: 'borrow>(
    program: &'borrow ResolvedOwnedProgram<'src>,
    spelling: &'borrow str,
) -> impl FnMut(&&Field) -> bool + 'borrow + use<'borrow, 'src> {
    move |field| program.text(field.name_span) == spelling
}
fn borrow_projection_key() -> impl FnMut(&BorrowProjection) -> (usize, usize) {
    |entry| (entry.expression.0, entry.argument)
}

// Exact generic carriers for passive pricing. These W/I/P/S/Z/K/V types
// come from the semantic factories, never from equal-size stand-ins. HirPlan
// pays these checker-only roles passively; none confers typing/source admission.
#[allow(dead_code)]
struct ProjectionIteratorCarriers<W: 'static, I, P, S, Z, K, E, V> {
    // Two window calls (projection and its enclosing array helper): each has
    // a complete factory construction and return, in addition to receivers.
    window_constructions_and_returns: [W; 4],
    window_receiver: W,
    cloned_window_return: W,
    clone_input: &'static W,
    // Filter's by-value input is distinct from its enclosing output payload.
    filter_inputs: [W; 2],
    filter_constructions_and_returns: [I; 4],
    count_input: I,
    identifiers_receiver: I,
    // Captured partition_point predicates for the two actual start searches.
    start_constructions_returns_and_inputs: [S; 6],
    end_constructions_returns_and_inputs: [E; 6],
    window_slice_iterator_inputs: [std::slice::Iter<'static, Token>; 2],
    end_factory_inputs: [usize; 2],
    identifier_constructions_returns_and_inputs: [Z; 6],
    field_construction_return_and_find_input: [P; 3],
    sort_construction_return_and_input: [K; 3],
    scalar_function_item: V,
    token_factory_inputs: [(&'static [Token], usize); 2],
    partition_inputs: [(&'static [Token], usize); 2],
    field_factory_inputs: (&'static ResolvedOwnedProgram<'static>, &'static str),
    token_next: Option<&'static Token>,
    token_current: &'static Token,
    identifier_next: [Option<&'static Token>; 2],
    identifier_current: &'static Token,
    fields: std::slice::Iter<'static, Field>,
    field_found: Option<&'static Field>,
    field_returned: Result<&'static Field, Box<Diagnostic>>,
    field_current: &'static Field,
}
#[allow(dead_code)]
#[allow(clippy::type_complexity)] // The complete actual factory tuple, without erased items.
struct IteratorWitnessCarriers<FW, FI, FP, FS, FZ, FK, FE, V> {
    // Function-item arguments are actual generic types, including their call
    // construction/parameter transfers. None of these factories is invoked.
    factory_items: [(FW, FI, FP, FS, FZ, FK, FE, V); 2],
    // Fixed layout tuple construction, witness return and outer return/caller.
    layout_transports: [[usize; 11]; 4],
}
fn iterator_layout_witness<W, I, P, S, Z, K, E, V, FW, FI, FP, FS, FZ, FK, FE>(
    _factories: (FW, FI, FP, FS, FZ, FK, FE, V),
) -> [usize; 11]
where
    W: Iterator<Item = &'static Token> + Clone + 'static,
    FW: FnOnce(&'static [Token], usize) -> W,
    FI: FnOnce(W) -> I,
    FP: FnOnce(&'static ResolvedOwnedProgram<'static>, &'static str) -> P,
    FS: FnOnce(usize) -> S,
    FZ: FnOnce() -> Z,
    FK: FnOnce() -> K,
    FE: FnOnce(usize) -> E,
    V: FnOnce(Ty) -> ValueTy,
{
    use std::mem::{align_of, size_of};
    [
        size_of::<ProjectionIteratorCarriers<W, I, P, S, Z, K, E, V>>(),
        align_of::<ProjectionIteratorCarriers<W, I, P, S, Z, K, E, V>>(),
        size_of::<IteratorWitnessCarriers<FW, FI, FP, FS, FZ, FK, FE, V>>(),
        size_of::<W>(),
        size_of::<I>(),
        size_of::<P>(),
        size_of::<S>(),
        size_of::<Z>(),
        size_of::<K>(),
        size_of::<V>(),
        size_of::<E>(),
    ]
}
pub(super) fn semantic_iterator_layout() -> [usize; 11] {
    iterator_layout_witness((
        projection_window,
        projection_identifiers,
        projection_field_predicate,
        projection_start,
        projection_identifier,
        borrow_projection_key,
        projection_end,
        ValueTy::Scalar,
    ))
}

// Explicit checker-only banks, passively priced by the enum-selected HirPlan.
// These named construction/return/caller envelopes grant no consumer authority
// and are not machine-stack/RSS or universal inherited-helper accounting.
#[allow(dead_code)]
pub(super) mod semantic_carriers {
    use super::*;
    use crate::frontend::oir::owned_types::DeclarationError;
    use crate::frontend::{ast, declaration_index::SourceOwner, project::ModuleId};
    use std::{
        array,
        iter::{Enumerate, Zip},
        mem::size_of,
        slice, vec,
    };

    type ArrayProjection = (Option<Projection>, AccessBase, Option<ValueTy>);
    type MatchValidationInputs = (
        &'static ResolvedOwnedProgram<'static>,
        &'static Function,
        MatchInput,
        &'static [MatchArm],
        &'static [Option<ParameterTy>],
        &'static [Option<ValueTy>],
        Span,
    );
    type FrameState = (BodyBlockId, usize, FlowSummary, Option<LoopId>);
    type CallComparison =
        Enumerate<Zip<vec::IntoIter<(ParameterTy, Span)>, slice::Iter<'static, ParameterTy>>>;
    type CallComparisonItem = (usize, ((ParameterTy, Span), &'static ParameterTy));

    // One nonrecursive bank: array projection can enclose field projection, but
    // neither helper types a child, and each path is cached before a later child.
    macro_rules! projection_carrier_model {
        ($name:ident, $array:ty, $element:ty, $whole_element:ty, $($extra:tt)*) => {
    pub(in crate::frontend::oir::owned::source) struct $name {
        programs: [&'static ResolvedOwnedProgram<'static>; 2],
        functions: [&'static Function; 2],
        binding_inputs: [BindingId; 2],
        span_inputs: [Span; 4],
        bindings: [&'static [Option<ParameterTy>]; 2],
        contexts: [Option<&'static mut BodyPaid<'static>>; 2],
        context_reborrow: Option<&'static mut BodyPaid<'static>>,
        selected_context: &'static mut BodyPaid<'static>,
        borrow: bool,
        base_selection: (RecordId, AccessBase),
        // Reference/value match-arm patterns precede the outer tuple locals.
        selection_pattern_record: RecordId,
        selection_pattern_kind: BorrowKind,
        selected_record: RecordId,
        selected_base: AccessBase,
        // The loop shadows the base record; never assume its slot is reused.
        loop_record: RecordId,
        binding_option: Option<ParameterTy>,
        binding_value: ParameterTy,
        current: ValueTy,
        requester_returns: [Result<ModuleId, Box<Diagnostic>>; 2],
        requesters: [ModuleId; 2],
        source_owners: [SourceOwner<'static>; 2],
        ast_returns: [Result<&'static ast::Program, Box<Diagnostic>>; 2],
        ast_receivers: [&'static ast::Program; 2],
        starts: [usize; 2],
        length: usize,
        spelling: &'static str,
        permission: Result<Access, Box<Diagnostic>>,
        denied_field: FieldId,
        path: Vec<FieldId>,
        path_last: Option<&'static FieldId>,
        last_return: Result<&'static FieldId, Box<Diagnostic>>,
        final_field: FieldId,
        constructed: Projection,
        returned: Result<Projection, Box<Diagnostic>>,
        nested_receiver: Projection,
        array: FixedArrayTy,
        root_token_return: Result<&'static Token, Box<Diagnostic>>,
        root: Span,
        field_span: Span,
        array_base: AccessBase,
        constructed_option: Option<Projection>,
        constructed_array: $array,
        array_return: Result<$array, Box<Diagnostic>>,
        // FieldRead/FieldAssign are mutually exclusive roles of this type.
        direct_field_caller: Projection,
        array_caller_tuple: $array,
        caller_projection: Option<Projection>,
        caller_access: AccessBase,
        caller_element: $element,
        $($extra)*
        borrow_conversion: Result<Projection, Box<Diagnostic>>,
        borrow_receiver: Projection,
        borrow_row: BorrowProjection,
        cache_transfer: Option<Projection>,
        path_room: Result<(), Box<Diagnostic>>,
        sparse_room: Result<(), Box<Diagnostic>>,
        // Path-free array_access is an explicit alternate helper surface.
        whole_array_input: (
            &'static Function,
            BindingId,
            Span,
            &'static [Option<ParameterTy>],
        ),
        whole_array_parameter: ParameterTy,
        whole_array_constructed: (AccessBase, $whole_element),
        whole_array_returned: Result<(AccessBase, $whole_element), Box<Diagnostic>>,
        // These are the caller's two named pattern values, not another full
        // tuple success carrier (already inside whole_array_returned).
        whole_array_caller_base: AccessBase,
        whole_array_caller_ty: $whole_element,
    }
        };
    }
    projection_carrier_model!(ProjectionSemanticCarriers, ArrayProjection, Option<ValueTy>, ValueTy, indexed_element: ValueTy,);
    // Exact predecessor role types, retained only to explain the physical
    // successor. Runtime/source admission uses the complete current model.
    #[cfg(test)]
    type PreFileArrayProjection = (Option<Projection>, AccessBase, Ty);
    #[cfg(test)]
    type ScalarArrayProjection = (Option<Projection>, AccessBase, Option<Ty>);
    #[cfg(test)]
    projection_carrier_model!(
        PreFileProjectionSemanticCarriers,
        PreFileArrayProjection,
        Ty,
        Ty,
    );
    // R1 retains the File optional element and all original scalar transports.
    // It is a distinct predecessor, not a partly widened current bank.
    #[cfg(test)]
    projection_carrier_model!(ScalarProjectionSemanticCarriers, ScalarArrayProjection, Option<Ty>, Ty, indexed_element: Ty,);
    #[cfg(test)]
    pub(in crate::frontend::oir::owned::source) const fn file_projection_successor_bytes() -> usize
    {
        size_of::<ScalarProjectionSemanticCarriers>()
            - size_of::<PreFileProjectionSemanticCarriers>()
    }
    #[cfg(test)]
    pub(in crate::frontend::oir::owned::source) const fn record_vector_projection_successor_bytes(
    ) -> usize {
        size_of::<ProjectionSemanticCarriers>() - size_of::<ScalarProjectionSemanticCarriers>()
    }

    // Closure invocation values are separate from their opaque object captures.
    // Sort's argument/key result belongs only to BodyFrameSemanticCarriers.
    pub(in crate::frontend::oir::owned::source) struct PredicateInvocationCarriers {
        start_inputs: [&'static Token; 2],
        start_returns: [bool; 2],
        end_inputs: [&'static &'static Token; 2],
        end_returns: [bool; 2],
        identifier_inputs: [&'static &'static Token; 2],
        identifier_returns: [bool; 2],
        field_input: &'static &'static Field,
        field_return: bool,
    }
    pub(in crate::frontend::oir::owned::source) struct CallSemanticCarriers {
        called: &'static Signature,
        target: &'static DefId,
        arguments: &'static Vec<Argument>,
        argument_cursor: Enumerate<slice::Iter<'static, Argument>>,
        argument_next: Option<(usize, &'static Argument)>,
        argument_tuple: (usize, &'static Argument),
        argument_position: usize,
        argument: &'static Argument,
        value_argument: &'static ExprId,
        constructed_actual: (ParameterTy, Span),
        current_actual: (ParameterTy, Span),
        borrowed_kind: &'static BorrowKind,
        borrowed_place: &'static BorrowPlace,
        borrowed_span: &'static Span,
        borrowed_name: &'static Span,
        binding_pattern: &'static BindingId,
        binding: BindingId,
        whole: ParameterTy,
        selected_actual: ParameterTy,
        // Complete cursor includes its owned IntoIter, Zip and parameter cursor
        // once; the source chain names no extra intermediate cursor receivers.
        comparison_cursor: CallComparison,
        comparison_next: Option<CallComparisonItem>,
        comparison_tuple: CallComparisonItem,
        position: usize,
        actual: ParameterTy,
        actual_span: Span,
        expected: &'static ParameterTy,
        mode_input: (ParameterTy, ParameterTy),
        authority: BorrowedTy,
        target_type: BorrowedTy,
        actual_kind: BorrowKind,
        expected_kind: BorrowKind,
        matches: bool,
        borrow_inputs: (
            &'static Function,
            BorrowKind,
            BorrowPlace,
            Span,
            &'static [Option<ParameterTy>],
        ),
        borrow_record: BorrowedTy,
        borrow_constructed: ParameterTy,
        borrow_returned: Result<ParameterTy, Box<Diagnostic>>,
    }
    pub(in crate::frontend::oir::owned::source) struct LiteralSemanticCarriers {
        record: &'static RecordId,
        fields: &'static Vec<FieldInit>,
        declared: &'static Record,
        cursor: slice::Iter<'static, FieldInit>,
        next: Option<&'static FieldInit>,
        field: &'static FieldInit,
        // Recursive callee's complete Result is in the depth bank. Here are
        // only the actual parent's named success receiver and expected value.
        actual: ValueTy,
        expected: ValueTy,
    }
    pub(in crate::frontend::oir::owned::source) struct StatementPatternCarriers {
        // Root-selection match and later semantic match have distinct patterns.
        root_binding: BindingId,
        root_init: ExprId,
        root_value: ExprId,
        root_index: ExprId,
        root_condition: ExprId,
        root_return: Option<ExprId>,
        root_target_span: Span,
        statement_binding: BindingId,
        statement_base: BindingId,
        statement_init: ExprId,
        statement_value: ExprId,
        statement_condition: ExprId,
        statement_base_span: Span,
        statement_field_span: Span,
        statement_target_span: Span,
        statement_return: Option<ExprId>,
        statement_target: LoopId,
        statement_loop: LoopId,
        statement_body: BodyBlockId,
        statement_then: BodyBlockId,
        statement_else: Option<BodyBlockId>,
        // Two ExprId locals, distinct from the frame's usize index as well.
        element_index: ExprId,
        local_index: ExprId,
        otherwise: BodyBlockId,
    }
    // Actual new enum branch controls. Coverage's [u64;4] is already paid per
    // source match in T0, so it is deliberately not duplicated in this bank.
    pub(in crate::frontend::oir::owned::source) struct EnumMatchCarriers {
        validation_inputs: MatchValidationInputs,
        scrutinee_option: Option<ParameterTy>,
        enumeration: crate::frontend::oir::owned_types::EnumId,
        declaration_result:
            Result<crate::frontend::declaration_index::EnumView<'static>, Box<Diagnostic>>,
        declared: crate::frontend::declaration_index::EnumView<'static>,
        variants: usize,
        cursor: slice::Iter<'static, MatchArm>,
        next: Option<&'static MatchArm>,
        arm: &'static MatchArm,
        bit: u64,
        word: &'static mut u64,
        variant_result:
            Result<crate::frontend::declaration_index::VariantView<'static>, Box<Diagnostic>>,
        variant: crate::frontend::declaration_index::VariantView<'static>,
        shape: (Option<Ty>, Option<BindingId>),
        payload: Ty,
        binding: BindingId,
        declaration: &'static Binding,
        coverage_cursor: std::ops::Range<usize>,
        coverage_variant: usize,
        initialize_inputs: (
            &'static ResolvedOwnedProgram<'static>,
            &'static Function,
            &'static MatchArm,
            &'static mut [Option<ParameterTy>],
        ),
        initialized_binding: BindingId,
        initialized_declaration: &'static Binding,
        initialized_payload: Ty,
        slot: &'static mut Option<ParameterTy>,
        helper_returns_and_callers: [Result<(), Box<Diagnostic>>; 4],
        next_arm: usize,
        combined: FlowSummary,
        previous: &'static MatchArm,
        scheduled: &'static MatchArm,
        resumed_statement: &'static Stmt,
        resumed_arms: &'static Vec<MatchArm>,
        statement_scrutinee: MatchInput,
        statement_arms: &'static Vec<MatchArm>,
    }
    pub(in crate::frontend::oir::owned::source) struct EnumConstructorCarriers {
        variant_pattern: &'static VariantId,
        payload_pattern: &'static Option<ExprId>,
        declaration_result:
            Result<crate::frontend::declaration_index::EnumView<'static>, Box<Diagnostic>>,
        enumeration: crate::frontend::declaration_index::EnumView<'static>,
        variant_result:
            Result<crate::frontend::declaration_index::VariantView<'static>, Box<Diagnostic>>,
        declared: crate::frontend::declaration_index::VariantView<'static>,
        shape: (Option<ExprId>, Option<Ty>),
        payload: ExprId,
        expected: Ty,
        actual: ValueTy,
    }
    pub(in crate::frontend::oir::owned::source) struct BodyFrameSemanticCarriers {
        enum_match: EnumMatchCarriers,
        program: &'static ResolvedOwnedProgram<'static>,
        function: &'static Function,
        signature: &'static Signature,
        parameters: Enumerate<slice::Iter<'static, ParameterTy>>,
        parameter_next: Option<(usize, &'static ParameterTy)>,
        parameter_tuple: (usize, &'static ParameterTy),
        parameter_index: usize,
        parameter_type: &'static ParameterTy,
        inserted_binding: Option<ParameterTy>,
        rows: slice::Iter<'static, BodyBlock>,
        row_next: Option<&'static BodyBlock>,
        row: &'static BodyBlock,
        popped: Option<TypeFrame>,
        frame: TypeFrame,
        tuple: FrameState,
        block: BodyBlockId,
        index: usize,
        flow: FlowSummary,
        active_loop: Option<LoopId>,
        // Arm patterns and outer tuple destructuring do not share slots here.
        match_block: BodyBlockId,
        match_index: usize,
        match_active_loop: Option<LoopId>,
        match_block_flow: FlowSummary,
        before: FlowSummary,
        then_flow: FlowSummary,
        else_flow: FlowSummary,
        body_flow: FlowSummary,
        then_block: BodyBlockId,
        else_block: Option<BodyBlockId>,
        loop_body: BodyBlockId,
        pushed: TypeFrame,
        statement_option: Option<&'static Stmt>,
        statement: &'static Stmt,
        root_option: Option<ExprId>,
        root: ExprId,
        indexed_roots: [ExprId; 2],
        indexed_cursor: array::IntoIter<ExprId, 2>,
        indexed_next: Option<ExprId>,
        indexed_root: ExprId,
        declaration: &'static Binding,
        expected_parameter: ParameterTy,
        expected: ValueTy,
        actual: ValueTy,
        index_type: ValueTy,
        transfer: FlowSummary,
        borrow_slots: usize,
        work: usize,
        sort_product: Option<usize>,
        sort_product_return: Result<usize, Box<Diagnostic>>,
        sparse_slice: &'static mut [BorrowProjection],
        sort_argument: &'static BorrowProjection,
        sort_key_return: (usize, usize),
    }
    pub(in crate::frontend::oir::owned::source) struct InitializerSemanticCarriers {
        program: &'static ResolvedOwnedProgram<'static>,
        function: &'static Function,
        initializer: (BindingId, ExprId),
        binding: BindingId,
        root: ExprId,
        bindings: &'static [Option<ParameterTy>],
        expressions: &'static mut [Option<ValueTy>],
        projections: &'static mut [Option<Projection>],
        borrow_projections: &'static mut Vec<BorrowProjection>,
        annotation: Option<ValueTy>,
        array_annotation: FixedArrayTy,
        leaf: ExprId,
        expr: &'static Expr,
        array: FixedArrayTy,
        group_inner: &'static ExprId,
        array_elements: &'static Vec<ExprId>,
        returned: Result<ValueTy, Box<Diagnostic>>,
    }
    pub(in crate::frontend::oir::owned::source) struct ExpressionSemanticCarriers {
        enum_constructor: EnumConstructorCarriers,
        program: &'static ResolvedOwnedProgram<'static>,
        function: &'static Function,
        id: ExprId,
        bindings: &'static [Option<ParameterTy>],
        expressions: &'static mut [Option<ValueTy>],
        projections: &'static mut [Option<Projection>],
        borrow_projections: &'static mut Vec<BorrowProjection>,
        cached: Option<ValueTy>,
        expr: &'static Expr,
        ty: ValueTy,
        // Mutually exclusive inner `ty` roles: Binding's Value(ty) pattern
        // and FieldRead's local ty, both distinct from the outer match ty.
        branch_inner_ty: ValueTy,
        returned: Result<ValueTy, Box<Diagnostic>>,
        binding_pattern: &'static BindingId,
        group_inner: &'static ExprId,
        projected_base: &'static BindingId,
        projected_base_span: &'static Span,
        field_span_pattern: &'static Span,
        index_pattern: &'static ExprId,
        expected: ValueTy,
        first_actual: ValueTy,
        second_comparison_actual: ValueTy,
        comparison_op: &'static ComparisonOp,
        left: &'static ExprId,
        right: &'static ExprId,
        operand: &'static ExprId,
        binary_operands: [&'static ExprId; 2],
        binary_cursor: array::IntoIter<&'static ExprId, 2>,
        binary_next: Option<&'static ExprId>,
        binary_operand: &'static ExprId,
        array_elements: &'static Vec<ExprId>,
        array_cursor: slice::Iter<'static, ExprId>,
        array_next: Option<&'static ExprId>,
        element: &'static ExprId,
        element_type: Option<Ty>,
        scalar_type: Ty,
        expected_element: Ty,
        checked_array: Result<FixedArrayTy, DeclarationError>,
        mapped_array: Result<FixedArrayTy, Box<Diagnostic>>,
        array: FixedArrayTy,
    }
    pub(in crate::frontend::oir::owned::source) struct MapOrSemanticCarriers<E, R> {
        // Object construction, factory return and actual map_or input.
        else_closures: [E; 3],
        return_closures: [R; 3],
        flow_factory_input: &'static [Option<FlowSummary>],
        value_factory_input: &'static [Option<ValueTy>],
        flow_option: Option<BodyBlockId>,
        flow_default: FlowSummary,
        flow_invocation_id: BodyBlockId,
        flow_invocation_return: FlowSummary,
        flow_map_return: FlowSummary,
        value_option: Option<ExprId>,
        value_default: ValueTy,
        value_invocation_id: ExprId,
        value_invocation_return: ValueTy,
        value_map_return: ValueTy,
        // Outer else_flow and actual receivers live in BodyFrameSemanticCarriers.
    }
    pub(in crate::frontend::oir::owned::source) struct MapOrWitnessCarriers<FE, FR> {
        factories: [(FE, FR); 2],
        layouts: [[usize; 5]; 4],
    }

    // Scoped field schemas for the newly authored banks. Offsets alone are not
    // a type check, and total size alone can hide a missing role in padding.
    // Each schema therefore names the field AND its independently explicit type,
    // asserts a frozen role count, and checks the complete occupied composition.
    #[cfg(test)]
    macro_rules! roles {
        ($model:ty, $count:expr, $report:expr; $( $field:ident : $ty:ty ),+ $(,)?) => {{
            $(let _: for<'a> fn(&'a $model) -> &'a $ty = |model| &model.$field;)+
            let roles = [$(
                (std::mem::offset_of!($model, $field), size_of::<$ty>(), std::mem::align_of::<$ty>())
            ),+];
            assert_eq!(roles.len(), $count);
            let mut occupied = 0usize;
            for (position, (offset, bytes, alignment)) in roles.iter().copied().enumerate() {
                assert_eq!(offset % alignment, 0, "{} field {} alignment", stringify!($model), position);
                assert!(offset.checked_add(bytes).unwrap() <= size_of::<$model>());
                occupied = occupied.checked_add(bytes).unwrap();
                for (other, (other_offset, other_bytes, _)) in roles.iter().copied().enumerate() {
                    if other != position && bytes != 0 && other_bytes != 0 {
                        assert!(offset + bytes <= other_offset || other_offset + other_bytes <= offset,
                            "{} fields {} and {} overlap", stringify!($model), position, other);
                    }
                }
            }
            assert!(occupied <= size_of::<$model>());
            if $report {
                println!("C3_T1_ROLE_COMPOSITION {} fields={} typed_bytes={} padding={}",
                    stringify!($model), roles.len(), occupied, size_of::<$model>() - occupied);
            }
        }};
    }
    #[test]
    fn record_vector_projection_transports_preserve_scalar_banks_and_pay_eight_value_roles() {
        use std::mem::align_of;

        // These function items are never called. Their return types check the
        // real helper signatures against the separately declared carrier types.
        type ProjectedHelper =
            for<'a, 'b, 'c, 'd, 'e, 'f> fn(
                &'a ResolvedOwnedProgram<'b>,
                &'c Function,
                BindingId,
                Span,
                Span,
                &'d [Option<ParameterTy>],
                bool,
                Option<&'e mut BodyPaid<'f>>,
            ) -> Result<ArrayProjection, Box<Diagnostic>>;
        type WholeHelper = for<'a, 'b> fn(
            &'a Function,
            BindingId,
            Span,
            &'b [Option<ParameterTy>],
        )
            -> Result<(AccessBase, ValueTy), Box<Diagnostic>>;
        let _: ProjectedHelper = projected_array_access;
        let _: WholeHelper = array_access;

        macro_rules! transport {
            ($field:ident: $before:ty => $after:ty) => {{
                let _: for<'a> fn(&'a ScalarProjectionSemanticCarriers) -> &'a $before =
                    |model| &model.$field;
                let _: for<'a> fn(&'a ProjectionSemanticCarriers) -> &'a $after =
                    |model| &model.$field;
                (
                    size_of::<$before>(),
                    size_of::<$after>(),
                    align_of::<$before>(),
                    align_of::<$after>(),
                )
            }};
        }
        let transports = [
            transport!(constructed_array: ScalarArrayProjection => ArrayProjection),
            transport!(array_return: Result<ScalarArrayProjection, Box<Diagnostic>>
                => Result<ArrayProjection, Box<Diagnostic>>),
            transport!(array_caller_tuple: ScalarArrayProjection => ArrayProjection),
            transport!(caller_element: Option<Ty> => Option<ValueTy>),
            transport!(indexed_element: Ty => ValueTy),
            transport!(whole_array_constructed: (AccessBase, Ty) => (AccessBase, ValueTy)),
            transport!(whole_array_returned: Result<(AccessBase, Ty), Box<Diagnostic>>
                => Result<(AccessBase, ValueTy), Box<Diagnostic>>),
            transport!(whole_array_caller_ty: Ty => ValueTy),
        ];
        // Freeze the pre-File whole-element transports as scalar types too.
        // A shared macro change must not silently reclassify a historical bank.
        let _: for<'a> fn(&'a PreFileProjectionSemanticCarriers) -> &'a (AccessBase, Ty) =
            |model| &model.whole_array_constructed;
        type ScalarWholeArrayReturn = Result<(AccessBase, Ty), Box<Diagnostic>>;
        let _: for<'a> fn(&'a PreFileProjectionSemanticCarriers) -> &'a ScalarWholeArrayReturn =
            |model| &model.whole_array_returned;
        let _: for<'a> fn(&'a PreFileProjectionSemanticCarriers) -> &'a Ty =
            |model| &model.whole_array_caller_ty;

        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(
                transports,
                [
                    (80, 88, 8, 8),
                    (80, 88, 8, 8),
                    (80, 88, 8, 8),
                    (1, 16, 1, 8),
                    (1, 16, 1, 8),
                    (24, 32, 8, 8),
                    (24, 32, 8, 8),
                    (1, 16, 1, 8),
                ]
            );
            assert_eq!(align_of::<ProjectionSemanticCarriers>(), 8);
            assert_eq!(align_of::<ScalarProjectionSemanticCarriers>(), 8);
            // The unchanged non-word roles are borrow:bool, the selected
            // BorrowKind and FixedArrayTy. All other common roles occupy whole
            // eight-byte units, so they do not affect the final rounding delta.
            let common_tail =
                size_of::<bool>() + size_of::<BorrowKind>() + size_of::<FixedArrayTy>();
            assert_eq!(common_tail, 6);
            let before = transports.iter().map(|row| row.0).sum::<usize>();
            let after = transports.iter().map(|row| row.1).sum::<usize>();
            assert_eq!((before, after, after - before), (291, 376, 85));
            let before_padding = (before + common_tail).next_multiple_of(8) - before - common_tail;
            let after_padding = (after + common_tail).next_multiple_of(8) - after - common_tail;
            assert_eq!((before_padding, after_padding), (7, 2));
            let growth = after + after_padding - before - before_padding;
            assert_eq!(growth, 80);
            assert_eq!(record_vector_projection_successor_bytes(), growth);
            // The earlier File optional-element role still spends its own
            // original aligned bank; the record successor cannot absorb it.
            assert_eq!(file_projection_successor_bytes(), 8);
        }
    }
    #[test]
    fn c3_t1_explicit_semantic_role_schemas_cover_each_named_typed_field() {
        roles!(EnumConstructorCarriers, 10, true;
            variant_pattern: &'static VariantId, payload_pattern: &'static Option<ExprId>,
            declaration_result: Result<crate::frontend::declaration_index::EnumView<'static>, Box<Diagnostic>>,
            enumeration: crate::frontend::declaration_index::EnumView<'static>,
            variant_result: Result<crate::frontend::declaration_index::VariantView<'static>, Box<Diagnostic>>,
            declared: crate::frontend::declaration_index::VariantView<'static>,
            shape: (Option<ExprId>, Option<Ty>), payload: ExprId, expected: Ty, actual: ValueTy,
        );
        roles!(EnumMatchCarriers, 33, true;
            validation_inputs: (&'static ResolvedOwnedProgram<'static>, &'static Function,
                MatchInput, &'static [MatchArm], &'static [Option<ParameterTy>],
                &'static [Option<ValueTy>], Span),
            scrutinee_option: Option<ParameterTy>,
            enumeration: crate::frontend::oir::owned_types::EnumId,
            declaration_result: Result<crate::frontend::declaration_index::EnumView<'static>, Box<Diagnostic>>,
            declared: crate::frontend::declaration_index::EnumView<'static>, variants: usize,
            cursor: slice::Iter<'static, MatchArm>, next: Option<&'static MatchArm>, arm: &'static MatchArm,
            bit: u64, word: &'static mut u64,
            variant_result: Result<crate::frontend::declaration_index::VariantView<'static>, Box<Diagnostic>>,
            variant: crate::frontend::declaration_index::VariantView<'static>,
            shape: (Option<Ty>, Option<BindingId>), payload: Ty, binding: BindingId,
            declaration: &'static Binding, coverage_cursor: std::ops::Range<usize>, coverage_variant: usize,
            initialize_inputs: (&'static ResolvedOwnedProgram<'static>, &'static Function,
                &'static MatchArm, &'static mut [Option<ParameterTy>]),
            initialized_binding: BindingId, initialized_declaration: &'static Binding,
            initialized_payload: Ty, slot: &'static mut Option<ParameterTy>,
            helper_returns_and_callers: [Result<(), Box<Diagnostic>>; 4], next_arm: usize,
            combined: FlowSummary, previous: &'static MatchArm, scheduled: &'static MatchArm,
            resumed_statement: &'static Stmt, resumed_arms: &'static Vec<MatchArm>,
            statement_scrutinee: MatchInput, statement_arms: &'static Vec<MatchArm>,
        );
        roles!(ProjectionSemanticCarriers, 61, true;
            programs: [&'static ResolvedOwnedProgram<'static>; 2],
            functions: [&'static Function; 2],
            binding_inputs: [BindingId; 2],
            span_inputs: [Span; 4],
            bindings: [&'static [Option<ParameterTy>]; 2],
            contexts: [Option<&'static mut BodyPaid<'static>>; 2],
            context_reborrow: Option<&'static mut BodyPaid<'static>>,
            selected_context: &'static mut BodyPaid<'static>,
            borrow: bool,
            base_selection: (RecordId, AccessBase),
            selection_pattern_record: RecordId,
            selection_pattern_kind: BorrowKind,
            selected_record: RecordId,
            selected_base: AccessBase,
            loop_record: RecordId,
            binding_option: Option<ParameterTy>,
            binding_value: ParameterTy,
            current: ValueTy,
            requester_returns: [Result<ModuleId, Box<Diagnostic>>; 2],
            requesters: [ModuleId; 2],
            source_owners: [SourceOwner<'static>; 2],
            ast_returns: [Result<&'static ast::Program, Box<Diagnostic>>; 2],
            ast_receivers: [&'static ast::Program; 2],
            starts: [usize; 2],
            length: usize,
            spelling: &'static str,
            permission: Result<Access, Box<Diagnostic>>,
            denied_field: FieldId,
            path: Vec<FieldId>,
            path_last: Option<&'static FieldId>,
            last_return: Result<&'static FieldId, Box<Diagnostic>>,
            final_field: FieldId,
            constructed: Projection,
            returned: Result<Projection, Box<Diagnostic>>,
            nested_receiver: Projection,
            array: FixedArrayTy,
            root_token_return: Result<&'static Token, Box<Diagnostic>>,
            root: Span,
            field_span: Span,
            array_base: AccessBase,
            constructed_option: Option<Projection>,
            constructed_array: ArrayProjection,
            array_return: Result<ArrayProjection, Box<Diagnostic>>,
            direct_field_caller: Projection,
            array_caller_tuple: ArrayProjection,
            caller_projection: Option<Projection>,
            caller_access: AccessBase,
            caller_element: Option<ValueTy>,
            indexed_element: ValueTy,
            borrow_conversion: Result<Projection, Box<Diagnostic>>,
            borrow_receiver: Projection,
            borrow_row: BorrowProjection,
            cache_transfer: Option<Projection>,
            path_room: Result<(), Box<Diagnostic>>,
            sparse_room: Result<(), Box<Diagnostic>>,
            whole_array_input: ( &'static Function, BindingId, Span, &'static [Option<ParameterTy>], ),
            whole_array_parameter: ParameterTy,
            whole_array_constructed: (AccessBase, ValueTy),
            whole_array_returned: Result<(AccessBase, ValueTy), Box<Diagnostic>>,
            whole_array_caller_base: AccessBase,
            whole_array_caller_ty: ValueTy,
        );
        roles!(PredicateInvocationCarriers, 8, true;
            start_inputs: [&'static Token; 2],
            start_returns: [bool; 2],
            end_inputs: [&'static &'static Token; 2],
            end_returns: [bool; 2],
            identifier_inputs: [&'static &'static Token; 2],
            identifier_returns: [bool; 2],
            field_input: &'static &'static Field,
            field_return: bool,
        );
        roles!(CallSemanticCarriers, 36, true;
            called: &'static Signature,
            target: &'static DefId,
            arguments: &'static Vec<Argument>,
            argument_cursor: Enumerate<slice::Iter<'static, Argument>>,
            argument_next: Option<(usize, &'static Argument)>,
            argument_tuple: (usize, &'static Argument),
            argument_position: usize,
            argument: &'static Argument,
            value_argument: &'static ExprId,
            constructed_actual: (ParameterTy, Span),
            current_actual: (ParameterTy, Span),
            borrowed_kind: &'static BorrowKind,
            borrowed_place: &'static BorrowPlace,
            borrowed_span: &'static Span,
            borrowed_name: &'static Span,
            binding_pattern: &'static BindingId,
            binding: BindingId,
            whole: ParameterTy,
            selected_actual: ParameterTy,
            comparison_cursor: CallComparison,
            comparison_next: Option<CallComparisonItem>,
            comparison_tuple: CallComparisonItem,
            position: usize,
            actual: ParameterTy,
            actual_span: Span,
            expected: &'static ParameterTy,
            mode_input: (ParameterTy, ParameterTy),
            authority: BorrowedTy,
            target_type: BorrowedTy,
            actual_kind: BorrowKind,
            expected_kind: BorrowKind,
            matches: bool,
            borrow_inputs: ( &'static Function, BorrowKind, BorrowPlace, Span, &'static [Option<ParameterTy>], ),
            borrow_record: BorrowedTy,
            borrow_constructed: ParameterTy,
            borrow_returned: Result<ParameterTy, Box<Diagnostic>>,
        );
        roles!(LiteralSemanticCarriers, 8, true;
            record: &'static RecordId,
            fields: &'static Vec<FieldInit>,
            declared: &'static Record,
            cursor: slice::Iter<'static, FieldInit>,
            next: Option<&'static FieldInit>,
            field: &'static FieldInit,
            actual: ValueTy,
            expected: ValueTy,
        );
        roles!(StatementPatternCarriers, 24, true;
            root_binding: BindingId,
            root_init: ExprId,
            root_value: ExprId,
            root_index: ExprId,
            root_condition: ExprId,
            root_return: Option<ExprId>,
            root_target_span: Span,
            statement_binding: BindingId,
            statement_base: BindingId,
            statement_init: ExprId,
            statement_value: ExprId,
            statement_condition: ExprId,
            statement_base_span: Span,
            statement_field_span: Span,
            statement_target_span: Span,
            statement_return: Option<ExprId>,
            statement_target: LoopId,
            statement_loop: LoopId,
            statement_body: BodyBlockId,
            statement_then: BodyBlockId,
            statement_else: Option<BodyBlockId>,
            element_index: ExprId,
            local_index: ExprId,
            otherwise: BodyBlockId,
        );
        roles!(BodyFrameSemanticCarriers, 53, true;
            enum_match: EnumMatchCarriers,
            program: &'static ResolvedOwnedProgram<'static>,
            function: &'static Function,
            signature: &'static Signature,
            parameters: Enumerate<slice::Iter<'static, ParameterTy>>,
            parameter_next: Option<(usize, &'static ParameterTy)>,
            parameter_tuple: (usize, &'static ParameterTy),
            parameter_index: usize,
            parameter_type: &'static ParameterTy,
            inserted_binding: Option<ParameterTy>,
            rows: slice::Iter<'static, BodyBlock>,
            row_next: Option<&'static BodyBlock>,
            row: &'static BodyBlock,
            popped: Option<TypeFrame>,
            frame: TypeFrame,
            tuple: FrameState,
            block: BodyBlockId,
            index: usize,
            flow: FlowSummary,
            active_loop: Option<LoopId>,
            match_block: BodyBlockId,
            match_index: usize,
            match_active_loop: Option<LoopId>,
            match_block_flow: FlowSummary,
            before: FlowSummary,
            then_flow: FlowSummary,
            else_flow: FlowSummary,
            body_flow: FlowSummary,
            then_block: BodyBlockId,
            else_block: Option<BodyBlockId>,
            loop_body: BodyBlockId,
            pushed: TypeFrame,
            statement_option: Option<&'static Stmt>,
            statement: &'static Stmt,
            root_option: Option<ExprId>,
            root: ExprId,
            indexed_roots: [ExprId; 2],
            indexed_cursor: array::IntoIter<ExprId, 2>,
            indexed_next: Option<ExprId>,
            indexed_root: ExprId,
            declaration: &'static Binding,
            expected_parameter: ParameterTy,
            expected: ValueTy,
            actual: ValueTy,
            index_type: ValueTy,
            transfer: FlowSummary,
            borrow_slots: usize,
            work: usize,
            sort_product: Option<usize>,
            sort_product_return: Result<usize, Box<Diagnostic>>,
            sparse_slice: &'static mut [BorrowProjection],
            sort_argument: &'static BorrowProjection,
            sort_key_return: (usize, usize),
        );
        roles!(InitializerSemanticCarriers, 17, true;
            program: &'static ResolvedOwnedProgram<'static>,
            function: &'static Function,
            initializer: (BindingId, ExprId),
            binding: BindingId,
            root: ExprId,
            bindings: &'static [Option<ParameterTy>],
            expressions: &'static mut [Option<ValueTy>],
            projections: &'static mut [Option<Projection>],
            borrow_projections: &'static mut Vec<BorrowProjection>,
            annotation: Option<ValueTy>,
            array_annotation: FixedArrayTy,
            leaf: ExprId,
            expr: &'static Expr,
            array: FixedArrayTy,
            group_inner: &'static ExprId,
            array_elements: &'static Vec<ExprId>,
            returned: Result<ValueTy, Box<Diagnostic>>,
        );
        roles!(ExpressionSemanticCarriers, 40, true;
            enum_constructor: EnumConstructorCarriers,
            program: &'static ResolvedOwnedProgram<'static>,
            function: &'static Function,
            id: ExprId,
            bindings: &'static [Option<ParameterTy>],
            expressions: &'static mut [Option<ValueTy>],
            projections: &'static mut [Option<Projection>],
            borrow_projections: &'static mut Vec<BorrowProjection>,
            cached: Option<ValueTy>,
            expr: &'static Expr,
            ty: ValueTy,
            branch_inner_ty: ValueTy,
            returned: Result<ValueTy, Box<Diagnostic>>,
            binding_pattern: &'static BindingId,
            group_inner: &'static ExprId,
            projected_base: &'static BindingId,
            projected_base_span: &'static Span,
            field_span_pattern: &'static Span,
            index_pattern: &'static ExprId,
            expected: ValueTy,
            first_actual: ValueTy,
            second_comparison_actual: ValueTy,
            comparison_op: &'static ComparisonOp,
            left: &'static ExprId,
            right: &'static ExprId,
            operand: &'static ExprId,
            binary_operands: [&'static ExprId; 2],
            binary_cursor: array::IntoIter<&'static ExprId, 2>,
            binary_next: Option<&'static ExprId>,
            binary_operand: &'static ExprId,
            array_elements: &'static Vec<ExprId>,
            array_cursor: slice::Iter<'static, ExprId>,
            array_next: Option<&'static ExprId>,
            element: &'static ExprId,
            element_type: Option<Ty>,
            scalar_type: Ty,
            expected_element: Ty,
            checked_array: Result<FixedArrayTy, DeclarationError>,
            mapped_array: Result<FixedArrayTy, Box<Diagnostic>>,
            array: FixedArrayTy,
        );
    }
    #[cfg(test)]
    pub(super) fn assert_map_or_role_schemas<E, R, FE, FR>() {
        roles!(MapOrSemanticCarriers<E, R>, 14, false;
            else_closures: [E; 3],
            return_closures: [R; 3],
            flow_factory_input: &'static [Option<FlowSummary>],
            value_factory_input: &'static [Option<ValueTy>],
            flow_option: Option<BodyBlockId>,
            flow_default: FlowSummary,
            flow_invocation_id: BodyBlockId,
            flow_invocation_return: FlowSummary,
            flow_map_return: FlowSummary,
            value_option: Option<ExprId>,
            value_default: ValueTy,
            value_invocation_id: ExprId,
            value_invocation_return: ValueTy,
            value_map_return: ValueTy,
        );
        roles!(MapOrWitnessCarriers<FE, FR>, 2, false;
            factories: [(FE, FR); 2],
            layouts: [[usize; 5]; 4],
        );
    }

    pub(super) const fn declared_bank_sizes() -> [usize; 8] {
        [
            size_of::<ProjectionSemanticCarriers>(),
            size_of::<PredicateInvocationCarriers>(),
            size_of::<CallSemanticCarriers>(),
            size_of::<LiteralSemanticCarriers>(),
            size_of::<StatementPatternCarriers>(),
            size_of::<BodyFrameSemanticCarriers>(),
            size_of::<InitializerSemanticCarriers>(),
            size_of::<ExpressionSemanticCarriers>(),
        ]
    }
}
fn else_flow_lookup(flows: &[Option<FlowSummary>]) -> impl FnOnce(BodyBlockId) -> FlowSummary + '_ {
    move |id| flows[id.0].expect("else arm was checked")
}
fn returned_value_lookup(values: &[Option<ValueTy>]) -> impl FnOnce(ExprId) -> ValueTy + '_ {
    move |id| values[id.0].expect("typed return")
}
fn map_or_layout_witness<E, R, FE, FR>(_factories: (FE, FR)) -> [usize; 5]
where
    FE: FnOnce(&'static [Option<FlowSummary>]) -> E,
    FR: FnOnce(&'static [Option<ValueTy>]) -> R,
{
    use std::mem::{align_of, size_of};
    #[cfg(test)]
    semantic_carriers::assert_map_or_role_schemas::<E, R, FE, FR>();
    [
        size_of::<semantic_carriers::MapOrSemanticCarriers<E, R>>(),
        align_of::<semantic_carriers::MapOrSemanticCarriers<E, R>>(),
        size_of::<semantic_carriers::MapOrWitnessCarriers<FE, FR>>(),
        size_of::<E>(),
        size_of::<R>(),
    ]
}
pub(super) fn semantic_map_or_layout() -> [usize; 5] {
    map_or_layout_witness((else_flow_lookup, returned_value_lookup))
}

fn projection(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    binding: BindingId,
    base_span: Span,
    field_span: Span,
    bindings: &[Option<ParameterTy>],
    paid: Option<&mut BodyPaid<'_>>,
) -> Result<Projection, Box<Diagnostic>> {
    projection_with_result(
        program, function, binding, base_span, field_span, bindings, paid, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn projection_with_result(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    binding: BindingId,
    base_span: Span,
    field_span: Span,
    bindings: &[Option<ParameterTy>],
    mut paid: Option<&mut BodyPaid<'_>>,
    result: Option<(DefId, BorrowKind)>,
) -> Result<Projection, Box<Diagnostic>> {
    let (record, base) = match bindings[binding.0].expect("resolved field base initialized") {
        ParameterTy::Value(ValueTy::Owned(AggregateTy::Record(record))) => {
            (record, AccessBase::Owner(binding))
        }
        ParameterTy::Reference {
            referent: BorrowedTy::Exact(AggregateTy::Record(record)),
            kind,
        } => (record, AccessBase::Reference { binding, kind }),
        _ => {
            return Err(
                error("E0305", "field access requires a record binding", base_span)
                    .owned_secondary(function.bindings[binding.0].span, "binding declared here"),
            )
        }
    };
    let requester = program.requester(function.id)?;
    let ast = program.index().sources().ast(requester)?;
    let start = ast
        .tokens
        .partition_point(projection_start(field_span.start));
    let tokens = projection_window(&ast.tokens[start..], field_span.end);
    let mut length = projection_identifiers(tokens.clone()).count();
    // Charge a single path. Its first fields belong to the argument and its
    // remaining fields (if any) are visible to the declaring module.
    let mut tail = None;
    if let Some((target, _)) = result {
        let selected = selection(program.index(), program.work(), target)?
            .ok_or_else(|| error("E0500", "missing reference result", field_span))?;
        if let Some((_, span)) =
            local_fields(program, &program.functions()[target.0], selected.path)?
        {
            let module = program.requester(target)?;
            let syntax = program.index().sources().ast(module)?;
            let start = syntax.tokens.partition_point(projection_start(span.start));
            let extra =
                projection_identifiers(projection_window(&syntax.tokens[start..], span.end))
                    .count();
            length = length
                .checked_add(extra)
                .ok_or_else(|| error("E0400", "record projection length overflow", span))?;
            tail = Some((module, span));
        }
        if length > 64 {
            return Err(error(
                "E0400",
                "record access path depth limit exceeded",
                field_span,
            ));
        }
    }
    let mut path = match paid.as_deref_mut() {
        Some(paid) => storage::projection_fields_metered(
            paid.projection_bytes,
            paid.allocator,
            length,
            program.work(),
            field_span,
        )?,
        None => {
            program.admit_projection(length, field_span)?;
            let mut path = Vec::new();
            path.try_reserve_exact(length)
                .map_err(|_| error("E0400", "record projection allocation failed", field_span))?;
            path
        }
    };
    if let Some(paid) = paid.as_deref_mut() {
        // The successful reserve has len0; sample before semantic field walking.
        paid.observed.path(&path, field_span)?;
    }
    let paid_length = paid.is_some().then_some(length);
    let current = append_fields(
        program,
        requester,
        tokens,
        ValueTy::Owned(AggregateTy::Record(record)),
        &mut path,
        paid_length,
    )?;
    if let Some((target, kind)) = result {
        let ValueTy::Owned(value) = current else {
            return Err(error(
                "E0300",
                "borrowed argument must be an aggregate field",
                field_span,
            ));
        };
        let actual = ParameterTy::Reference {
            kind,
            referent: BorrowedTy::Exact(value),
        };
        if !value.supports_local_field_borrow()
            || program.signatures()[target.0].params.as_slice() != [actual]
        {
            return Err(error(
                "E0300",
                "borrowed field must match the reference parameter exactly",
                field_span,
            ));
        }
        if let Some((module, span)) = tail {
            let syntax = program.index().sources().ast(module)?;
            let start = syntax.tokens.partition_point(projection_start(span.start));
            let suffix = projection_window(&syntax.tokens[start..], span.end);
            append_fields(program, module, suffix, current, &mut path, paid_length)?;
        }
    }
    let field = *path
        .last()
        .ok_or_else(|| error("E0500", "empty resolved field path", field_span))?;
    Ok(Projection { base, field, path })
}

fn append_fields<'a>(
    program: &ResolvedOwnedProgram<'_>,
    requester: crate::frontend::project::ModuleId,
    tokens: impl Iterator<Item = &'a Token>,
    mut current: ValueTy,
    path: &mut Vec<FieldId>,
    paid_length: Option<usize>,
) -> Result<ValueTy, Box<Diagnostic>> {
    for token in tokens {
        if token.kind != crate::frontend::lexer::Kind::Ident {
            continue;
        }
        if path.len() >= 64 {
            return Err(error(
                "E0400",
                "record access path depth limit exceeded",
                token.span,
            ));
        }
        let ValueTy::Owned(AggregateTy::Record(record)) = current else {
            return Err(error(
                "E0305",
                "intermediate field access requires a record",
                token.span,
            ));
        };
        let spelling = program.text(token.span);
        let field = program.records()[record.0]
            .fields
            .iter()
            .find(projection_field_predicate(program, spelling))
            .ok_or_else(|| {
                error(
                    "E0305",
                    format_args!("unknown field `{}`", owned_diagnostic::name(spelling)),
                    token.span,
                )
            })?;
        if let Access::Denied(field) = program.query().field_access(
            requester,
            program.index().template_field_for_instance(field.id)?,
            token.span,
        )? {
            return Err(program
                .query()
                .private_field_diagnostic(field, token.span, "type")?);
        }
        current = field.ty;
        if let Some(length) = paid_length {
            storage::room(path, length, token.span)?;
        }
        path.push(field.id);
    }
    Ok(current)
}

/// Look up fields with the declaring module's visibility. The caller
/// receives the selected authority, never direct access to the other fields.
fn checked_selection(
    program: &ResolvedOwnedProgram<'_>,
    target: DefId,
    selected: &Selection,
    paid: Option<&mut BodyPaid<'_>>,
) -> Result<Option<Projection>, Box<Diagnostic>> {
    let function = &program.functions()[target.0];
    let [receiver @ ParameterTy::Reference { kind, .. }] =
        program.signatures()[target.0].params.as_slice()
    else {
        return Err(error(
            "E0312",
            "a returned path requires one reference parameter",
            selected.path,
        ));
    };
    let path = local_borrow_projection(
        program,
        function,
        BindingId(0),
        selected.path,
        &[Some(*receiver)],
        paid,
    )?;
    let actual = if let Some(projection) = &path {
        let field = projection.field;
        let ValueTy::Owned(value) = program.records()[field.record.0].fields[field.index].ty else {
            return Err(error(
                "E0300",
                "a returned field reference requires an aggregate",
                selected.path,
            ));
        };
        if !value.supports_local_field_borrow() {
            return Err(error(
                "E0300",
                "this field cannot be returned by reference",
                selected.path,
            ));
        }
        ParameterTy::Reference {
            referent: BorrowedTy::Exact(value),
            kind: *kind,
        }
    } else {
        *receiver
    };
    if actual != selected.result {
        return Err(error(
            "E0300",
            "returned path does not match the declared reference type",
            selected.path,
        ));
    }
    Ok(path)
}

fn local_borrow_projection(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    binding: BindingId,
    borrow_span: Span,
    bindings: &[Option<ParameterTy>],
    paid: Option<&mut BodyPaid<'_>>,
) -> Result<Option<Projection>, Box<Diagnostic>> {
    let Some((root, field_span)) = local_fields(program, function, borrow_span)? else {
        return Ok(None);
    };
    projection(program, function, binding, root, field_span, bindings, paid).map(Some)
}

fn local_fields(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    borrow_span: Span,
) -> Result<Option<(Span, Span)>, Box<Diagnostic>> {
    if !program.text(borrow_span).contains('.') {
        return Ok(None);
    }
    let ast = program
        .index()
        .sources()
        .ast(program.requester(function.id)?)?;
    let start = ast
        .tokens
        .partition_point(projection_start(borrow_span.start));
    let mut identifiers =
        projection_identifiers(projection_window(&ast.tokens[start..], borrow_span.end));
    let root = identifiers
        .next()
        .ok_or_else(|| error("E0500", "missing local reference root", borrow_span))?
        .span;
    let Some(first) = identifiers.next() else {
        return Ok(None);
    };
    let mut field_span = first.span;
    field_span.end = borrow_span.end;
    Ok(Some((root, field_span)))
}
#[allow(clippy::too_many_arguments)] // Existing projection inputs plus the construction-local context.
fn projected_array_access(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    binding: BindingId,
    base_span: Span,
    access_span: Span,
    bindings: &[Option<ParameterTy>],
    borrow: bool,
    paid: Option<&mut BodyPaid<'_>>,
) -> Result<(Option<Projection>, AccessBase, Option<ValueTy>), Box<Diagnostic>> {
    let requester = program.requester(function.id)?;
    let ast = program.index().sources().ast(requester)?;
    let start = ast
        .tokens
        .partition_point(projection_start(base_span.start));
    let mut identifiers =
        projection_identifiers(projection_window(&ast.tokens[start..], base_span.end));
    let root = identifiers
        .next()
        .ok_or_else(|| error("E0500", "missing projection root", base_span))?
        .span;
    let Some(first) = identifiers.next() else {
        let (base, ty) = array_access(function, binding, access_span, bindings)?;
        return Ok((None, base, Some(ty)));
    };
    let mut field_span = first.span;
    field_span.end = base_span.end;
    let projection = projection(program, function, binding, root, field_span, bindings, paid)?;
    let ty = program.records()[projection.field.record.0].fields[projection.field.index].ty;
    let element = projected_element(ty, borrow, base_span)?;
    let base = projection.base;
    Ok((Some(projection), base, element))
}

fn projected_element(
    ty: ValueTy,
    borrow: bool,
    base_span: Span,
) -> Result<Option<ValueTy>, Box<Diagnostic>> {
    Ok(match ty {
        ValueTy::Owned(AggregateTy::FixedArray(array)) => Some(ValueTy::Scalar(array.element())),
        ValueTy::Owned(AggregateTy::ByteBuf) if borrow => Some(ValueTy::Scalar(Ty::U8)),
        ValueTy::Owned(AggregateTy::Vector(element)) => Some(ValueTy::Scalar(element)),
        ValueTy::Owned(AggregateTy::RecordVector(record)) => {
            Some(ValueTy::Owned(AggregateTy::Record(record)))
        }
        ValueTy::Owned(
            AggregateTy::File
            | AggregateTy::Record(_)
            | AggregateTy::OwnedRecordVector(_)
            | AggregateTy::OwnedEnumVector(_),
        ) if borrow => None,
        _ => {
            return Err(error(
                "E0305",
                if borrow {
                    "projected borrowing requires a record, fixed scalar array, ByteBuf, Vec or File field"
                } else {
                    "indexed access requires a fixed scalar array or Vec field"
                },
                base_span,
            ))
        }
    })
}

fn array_access(
    function: &Function,
    binding: BindingId,
    access_span: Span,
    bindings: &[Option<ParameterTy>],
) -> Result<(AccessBase, ValueTy), Box<Diagnostic>> {
    match bindings[binding.0].expect("resolved array base initialized") {
        ParameterTy::Value(ValueTy::Owned(AggregateTy::FixedArray(array))) => {
            Ok((AccessBase::Owner(binding), ValueTy::Scalar(array.element())))
        }
        ParameterTy::Value(ValueTy::Owned(AggregateTy::Vector(element))) => {
            Ok((AccessBase::Owner(binding), ValueTy::Scalar(element)))
        }
        ParameterTy::Value(ValueTy::Owned(AggregateTy::RecordVector(record))) => Ok((
            AccessBase::Owner(binding),
            ValueTy::Owned(AggregateTy::Record(record)),
        )),
        ParameterTy::Reference {
            referent:
                BorrowedTy::RecordSlice(record) | BorrowedTy::Exact(AggregateTy::RecordVector(record)),
            kind,
        } => Ok((
            AccessBase::Reference { binding, kind },
            ValueTy::Owned(AggregateTy::Record(record)),
        )),
        ParameterTy::Reference { referent, kind }
            if referent.element().is_some()
                && referent != BorrowedTy::Exact(AggregateTy::ByteBuf) =>
        {
            Ok((
                AccessBase::Reference { binding, kind },
                ValueTy::Scalar(referent.element().expect("array or slice")),
            ))
        }
        _ => Err(error(
            "E0305",
            "array access requires an array binding",
            access_span,
        )
        .owned_secondary(function.bindings[binding.0].span, "binding declared here")),
    }
}

fn range_type(actual: ParameterTy, span: Span) -> Result<ParameterTy, Box<Diagnostic>> {
    Ok(match actual {
        ParameterTy::Reference { referent, kind } if referent.element() == Some(Ty::U8) => {
            ParameterTy::Reference {
                referent: BorrowedTy::ScalarSlice(Ty::U8),
                kind,
            }
        }
        ParameterTy::Reference {
            referent:
                BorrowedTy::Exact(AggregateTy::Vector(element)) | BorrowedTy::ScalarSlice(element),
            kind,
        } if crate::frontend::builtin_catalog::vector::scalar_admitted(element) => {
            ParameterTy::Reference {
                referent: BorrowedTy::ScalarSlice(element),
                kind,
            }
        }
        ParameterTy::Reference {
            referent:
                BorrowedTy::Exact(AggregateTy::RecordVector(record)) | BorrowedTy::RecordSlice(record),
            kind,
        } => ParameterTy::Reference {
            referent: BorrowedTy::RecordSlice(record),
            kind,
        },
        ParameterTy::Reference {
            referent: BorrowedTy::Exact(AggregateTy::FixedArray(array)),
            kind,
        } if crate::frontend::builtin_catalog::vector::scalar_admitted(array.element()) => {
            ParameterTy::Reference {
                referent: BorrowedTy::ScalarSlice(array.element()),
                kind,
            }
        }
        _ => {
            return Err(error(
                "E0300",
                "element subranges require a scalar array, scalar slice, Vec or ByteBuf",
                span,
            ))
        }
    })
}

fn borrow_type(
    function: &Function,
    kind: BorrowKind,
    place: BorrowPlace,
    span: Span,
    bindings: &[Option<ParameterTy>],
) -> Result<ParameterTy, Box<Diagnostic>> {
    let record = match place {
        BorrowPlace::Owner(binding) => {
            match bindings[binding.0].expect("borrow binding initialized") {
                ParameterTy::Value(ValueTy::Owned(AggregateTy::Enum(_))) => {
                    return Err(error("E0300", "enum owners cannot be borrowed", span));
                }
                ParameterTy::Value(ValueTy::Owned(record)) => {
                    if kind == BorrowKind::Exclusive && !function.bindings[binding.0].mutable {
                        return Err(immutable(function, binding, span));
                    }
                    BorrowedTy::Exact(record)
                }
                ParameterTy::Value(ValueTy::Scalar(_)) => {
                    return Err(error(
                        "E0300",
                        "borrowing requires a whole record owner",
                        span,
                    ))
                }
                ParameterTy::Reference { .. } => {
                    return Err(error(
                        "E0312",
                        "references require explicit &*p or &mut *p forwarding",
                        span,
                    ))
                }
            }
        }
        BorrowPlace::Forwarded(binding) => {
            match bindings[binding.0].expect("borrow binding initialized") {
                ParameterTy::Reference {
                    referent: record, ..
                } => record,
                ParameterTy::Value(_) => {
                    return Err(error(
                        "E0312",
                        "explicit reborrow requires a reference binding",
                        span,
                    ))
                }
            }
        }
    };
    if matches!(record, BorrowedTy::Exact(AggregateTy::Enum(_))) {
        return Err(error("E0300", "enum owners cannot be borrowed", span));
    }
    // Requested permission is retained even if the parent grants only shared.
    // The authoritative raw verifier diagnoses that ownership permission error.
    Ok(ParameterTy::Reference {
        referent: record,
        kind,
    })
}
#[allow(clippy::too_many_arguments)] // Narrow local paid context, unchanged semantic arguments.
fn expression_type(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    id: ExprId,
    bindings: &[Option<ParameterTy>],
    expressions: &mut [Option<ValueTy>],
    projections: &mut [Option<Projection>],
    borrow_projections: &mut Vec<BorrowProjection>,
    mut paid: Option<&mut BodyPaid<'_>>,
) -> Result<ValueTy, Box<Diagnostic>> {
    if let Some(ty) = expressions[id.0] {
        return Ok(ty);
    }
    let expr = &function.expressions[id.0];
    let scalar = ValueTy::Scalar;
    macro_rules! child {
        ($id:expr) => {
            expression_type(
                program,
                function,
                $id,
                bindings,
                expressions,
                projections,
                borrow_projections,
                paid.as_deref_mut(),
            )
        };
    }
    let ty = match &expr.kind {
        ExprKind::ConstructEnum { variant, payload } => {
            program
                .work()
                .debit(1, expr.span, "enum constructor type")?;
            let enumeration = program.index().enum_view(variant.enumeration)?;
            let declared = enumeration.variant(*variant)?;
            if declared.has_owned_payload() {
                let (Some(payload), Some(expected)) =
                    (*payload, declared.value_payload(program.work())?)
                else {
                    return Err(error(
                        "E0300",
                        "enum constructor payload shape differs from declaration",
                        expr.span,
                    ));
                };
                let actual = child!(payload)?;
                if actual != expected {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[payload.0].span,
                    ));
                }
            } else {
                match (*payload, declared.payload()) {
                    (None, None) => {}
                    (Some(payload), Some(expected)) => {
                        let actual = child!(payload)?;
                        if actual != scalar(expected) {
                            return Err(mismatch(
                                program,
                                scalar(expected),
                                actual,
                                function.expressions[payload.0].span,
                            ));
                        }
                    }
                    _ => {
                        return Err(error(
                            "E0300",
                            "enum constructor payload shape differs from declaration",
                            expr.span,
                        ))
                    }
                }
            }
            ValueTy::Owned(AggregateTy::Enum(variant.enumeration))
        }
        ExprKind::Bool(_) => scalar(Ty::Bool),
        ExprKind::Character(_) => scalar(Ty::Char),
        ExprKind::I32(_) => scalar(Ty::I32),
        ExprKind::I64(_) => scalar(Ty::I64),
        ExprKind::Float { ty, .. }
        | ExprKind::Integer { ty, .. }
        | ExprKind::Integer128 { ty, .. } => scalar(*ty),
        ExprKind::Unit => scalar(Ty::Unit),
        ExprKind::Binding(binding) => {
            match bindings[binding.0].expect("resolved binding initialized") {
                ParameterTy::Value(ty) => ty,
                ParameterTy::Reference { .. } => {
                    return Err(error(
                        "E0312",
                        "reference cannot be used as a value; use a field or explicit reborrow",
                        expr.span,
                    ))
                }
            }
        }
        ExprKind::Conversion { op, operand, .. } => {
            let actual = child!(*operand)?;
            let (accepted, input, output) = match op {
                operation @ (ConversionOp::ToCharChecked | ConversionOp::CharToU32) => {
                    let result = if let ValueTy::Scalar(ty) = actual {
                        ty.character_conversion(*operation)
                    } else {
                        None
                    };
                    let input = if *operation == ConversionOp::CharToU32 {
                        Ty::Char
                    } else {
                        Ty::U32
                    };
                    (result.is_some(), input, result.unwrap_or(Ty::Char))
                }
                operation @ (ConversionOp::ToFloat(_)
                | ConversionOp::FloatToBits
                | ConversionOp::FloatSqrt
                | ConversionOp::FloatFromBits(_)) => {
                    let result = if let ValueTy::Scalar(ty) = actual {
                        ty.float_conversion(*operation)
                    } else {
                        None
                    };
                    let input = match operation {
                        ConversionOp::FloatFromBits(crate::frontend::ast::FloatTypeSyntax::F32) => {
                            Ty::U32
                        }
                        ConversionOp::FloatFromBits(_) => Ty::U64,
                        ConversionOp::FloatToBits | ConversionOp::FloatSqrt => Ty::F64,
                        _ => Ty::I32,
                    };
                    (result.is_some(), input, result.unwrap_or(Ty::F64))
                }
                ConversionOp::ToU8Checked => (
                    matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some()),
                    Ty::I32,
                    Ty::U8,
                ),
                ConversionOp::ToI32 => (actual == scalar(Ty::U8), Ty::U8, Ty::I32),
                ConversionOp::ToI64 => (
                    matches!(actual, ValueTy::Scalar(Ty::I32 | Ty::U8)),
                    Ty::I32,
                    Ty::I64,
                ),
                ConversionOp::ToI32Checked => (
                    matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some()),
                    Ty::I64,
                    Ty::I32,
                ),
                ConversionOp::ToIntegerChecked(kind) => (
                    matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some()),
                    Ty::I32,
                    Ty::from_extended_integer(*kind),
                ),
            };
            if !accepted {
                return Err(mismatch(
                    program,
                    scalar(input),
                    actual,
                    function.expressions[operand.0].span,
                ));
            }
            scalar(output)
        }
        ExprKind::Group(inner) => child!(*inner)?,
        ExprKind::Negate { operand, .. } => {
            let actual = child!(*operand)?;
            if !matches!(actual, ValueTy::Scalar(ty) if ty.signed_integer() || ty.floating()) {
                return Err(mismatch(
                    program,
                    scalar(Ty::I32),
                    actual,
                    function.expressions[operand.0].span,
                ));
            }
            actual
        }
        ExprKind::BitNot { operand, .. } => {
            let actual = child!(*operand)?;
            if !matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some()) {
                return Err(mismatch(
                    program,
                    scalar(Ty::I32),
                    actual,
                    function.expressions[operand.0].span,
                ));
            }
            actual
        }
        ExprKind::Bitwise {
            op, left, right, ..
        } => {
            let actual = child!(*left)?;
            if !matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some()) {
                return Err(mismatch(
                    program,
                    scalar(Ty::I32),
                    actual,
                    function.expressions[left.0].span,
                ));
            }
            let rhs = child!(*right)?;
            if (op.shift() && !matches!(rhs, ValueTy::Scalar(ty) if ty.integer_bits().is_some()))
                || (!op.shift() && rhs != actual)
            {
                return Err(mismatch(
                    program,
                    actual,
                    rhs,
                    function.expressions[right.0].span,
                ));
            }
            actual
        }
        ExprKind::Not { operand, .. } => {
            let actual = child!(*operand)?;
            if actual != scalar(Ty::Bool) {
                return Err(mismatch(
                    program,
                    scalar(Ty::Bool),
                    actual,
                    function.expressions[operand.0].span,
                ));
            }
            scalar(Ty::Bool)
        }
        ExprKind::Arithmetic { left, right, .. } | ExprKind::Logical { left, right, .. } => {
            let actual = child!(*left)?;
            let expected = if matches!(expr.kind, ExprKind::Logical { .. }) {
                scalar(Ty::Bool)
            } else if matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some() || ty.floating())
            {
                actual
            } else {
                scalar(Ty::I32)
            };
            if actual != expected {
                return Err(mismatch(
                    program,
                    expected,
                    actual,
                    function.expressions[left.0].span,
                ));
            }
            let actual = child!(*right)?;
            if actual != expected {
                return Err(mismatch(
                    program,
                    expected,
                    actual,
                    function.expressions[right.0].span,
                ));
            }
            expected
        }
        ExprKind::Comparison {
            op, left, right, ..
        } => {
            let actual = child!(*left)?;
            let expected = match op {
                ComparisonOp::Equal | ComparisonOp::NotEqual => {
                    if !matches!(
                        actual,
                        ValueTy::Scalar(ty) if ty == Ty::Bool || ty.integer_bits().is_some() || ty.floating() || ty == Ty::Char
                    ) {
                        return Err(error(
                            "E0300",
                            "equality requires i32 or bool operands",
                            function.expressions[left.0].span,
                        ));
                    }
                    actual
                }
                _ => {
                    if !matches!(actual, ValueTy::Scalar(ty) if ty.integer_bits().is_some() || ty.floating() || ty == Ty::Char)
                    {
                        return Err(mismatch(
                            program,
                            scalar(Ty::I32),
                            actual,
                            function.expressions[left.0].span,
                        ));
                    }
                    actual
                }
            };
            let actual = child!(*right)?;
            if actual != expected {
                return Err(mismatch(
                    program,
                    expected,
                    actual,
                    function.expressions[right.0].span,
                ));
            }
            scalar(Ty::Bool)
        }
        ExprKind::Call { target, args } => {
            let called = &program.signatures()[target.0];
            if selection(program.index(), program.work(), *target)?.is_some() {
                return Err(error(
                    "E0312",
                    "bind a returned reference with let before using it",
                    expr.span,
                ));
            }
            // Visit all well-formed argument values in source order, including
            // statically skipped logical branches and ignored helper results.
            let mut actuals = match paid.as_deref_mut() {
                Some(paid) => paid.quota.storage.reserve(
                    paid.allocator,
                    Kind::CallActuals,
                    args.len(),
                    args.len(),
                    expr.span,
                )?,
                None => Vec::with_capacity(args.len()),
            };
            if let Some(paid) = paid.as_deref_mut() {
                paid.observed
                    .materialized(Kind::CallActuals, &actuals, expr.span)?;
            }
            for (argument, arg) in args.iter().enumerate() {
                let actual = match arg {
                    Argument::Value(value) => (
                        ParameterTy::Value(expression_type(
                            program,
                            function,
                            *value,
                            bindings,
                            expressions,
                            projections,
                            borrow_projections,
                            paid.as_deref_mut(),
                        )?),
                        function.expressions[value.0].span,
                    ),
                    Argument::Borrow {
                        kind,
                        place,
                        span,
                        name_span,
                        ..
                    }
                    | Argument::BorrowRange {
                        kind,
                        place,
                        span,
                        name_span,
                        ..
                    } => {
                        if let Argument::BorrowRange { start, end, .. } = arg {
                            for endpoint in [*start, *end] {
                                let actual = expression_type(
                                    program,
                                    function,
                                    endpoint,
                                    bindings,
                                    expressions,
                                    projections,
                                    borrow_projections,
                                    paid.as_deref_mut(),
                                )?;
                                if actual != ValueTy::Scalar(Ty::I32) {
                                    return Err(mismatch(
                                        program,
                                        ValueTy::Scalar(Ty::I32),
                                        actual,
                                        function.expressions[endpoint.0].span,
                                    ));
                                }
                            }
                        }
                        let whole = borrow_type(function, *kind, *place, *span, bindings)?;
                        let actual = if program.text(*name_span).contains('.') {
                            let binding = match place {
                                BorrowPlace::Owner(binding) | BorrowPlace::Forwarded(binding) => {
                                    *binding
                                }
                            };
                            let (projected, _, element) = projected_array_access(
                                program,
                                function,
                                binding,
                                *name_span,
                                *span,
                                bindings,
                                true,
                                paid.as_deref_mut(),
                            )?;
                            let projection = projected.ok_or_else(|| {
                                error("E0500", "missing projected borrow path", *span)
                            })?;
                            if let Some(paid) = paid.as_deref_mut() {
                                storage::room(
                                    borrow_projections,
                                    paid.quota.counts.borrow_arguments,
                                    *span,
                                )?;
                            } else if borrow_projections.len() == borrow_projections.capacity() {
                                // Geometric, fallible growth avoids repeated quadratic copies.
                                // Charge the entire requested capacity increase before reserving.
                                let growth = borrow_projections.capacity().max(1);
                                let bytes = growth
                                    .checked_mul(std::mem::size_of::<BorrowProjection>())
                                    .ok_or_else(|| {
                                        error("E0400", "projected borrow inventory overflow", *span)
                                    })?;
                                program.admit_projection_metadata(bytes, *span)?;
                                program.work().debit(
                                    growth as u64,
                                    *span,
                                    "projected borrow inventory growth",
                                )?;
                                borrow_projections.try_reserve_exact(growth).map_err(|_| {
                                    error(
                                        "E0400",
                                        "projected borrow inventory allocation failed",
                                        *span,
                                    )
                                })?;
                            }
                            let projected_type = program.records()[projection.field.record.0]
                                .fields[projection.field.index]
                                .ty;
                            borrow_projections.push(BorrowProjection {
                                expression: id,
                                argument,
                                projection,
                            });
                            // Arrays retain slice erasure; records and resources
                            // preserve their exact nominal borrowed identity.
                            ParameterTy::Reference {
                                referent: match projected_type {
                                    ValueTy::Owned(
                                        resource @ (AggregateTy::Record(_)
                                        | AggregateTy::ByteBuf
                                        | AggregateTy::Vector(_)
                                        | AggregateTy::RecordVector(_)
                                        | AggregateTy::OwnedRecordVector(_)
                                        | AggregateTy::OwnedEnumVector(_)
                                        | AggregateTy::File),
                                    ) => BorrowedTy::Exact(resource),
                                    _ => match element.expect("array borrowing has an element") {
                                        ValueTy::Scalar(ty) => BorrowedTy::ScalarSlice(ty),
                                        ValueTy::Owned(AggregateTy::Record(id)) => {
                                            BorrowedTy::RecordSlice(id)
                                        }
                                        _ => {
                                            return Err(error(
                                                "E0500",
                                                "invalid indexed borrow element",
                                                *span,
                                            ))
                                        }
                                    },
                                },
                                kind: *kind,
                            }
                        } else {
                            whole
                        };
                        let actual = if matches!(arg, Argument::BorrowRange { .. }) {
                            range_type(actual, *span)?
                        } else {
                            actual
                        };
                        (actual, *span)
                    }
                };
                if paid.is_some() {
                    storage::room(&actuals, args.len(), expr.span)?;
                }
                actuals.push(actual);
            }
            if let Some(paid) = paid {
                paid.observed
                    .scratch_endpoint(Kind::CallActuals, &actuals, expr.span)?;
            }
            if args.len() != called.params.len() {
                return Err(error(
                    "E0301",
                    format_args!(
                        "wrong argument count: expected {}, found {}",
                        called.params.len(),
                        args.len()
                    ),
                    expr.span,
                )
                .owned_secondary(called.span, "function declared here"));
            }
            #[allow(clippy::unused_enumerate_index)]
            // Position is used only by passive test observation.
            for (_position, ((actual, span), expected)) in
                actuals.into_iter().zip(&called.params).enumerate()
            {
                let matches = match (actual, *expected) {
                    (
                        ParameterTy::Reference {
                            referent: authority,
                            kind: actual_kind,
                        },
                        ParameterTy::Reference {
                            referent: target,
                            kind: expected_kind,
                        },
                    ) => actual_kind == expected_kind && target.accepts(authority),
                    _ => actual == *expected,
                };
                if !matches {
                    return Err(error(
                        "E0300",
                        "call argument type or borrow mode does not match parameter",
                        span,
                    )
                    .owned_secondary(called.span, "function declared here"));
                }
                #[cfg(test)]
                if let Argument::Borrow { place, .. } | Argument::BorrowRange { place, .. } =
                    args[_position]
                {
                    let binding = match place {
                        BorrowPlace::Owner(binding) | BorrowPlace::Forwarded(binding) => binding,
                    };
                    program.work().observe(
                        crate::frontend::declaration_index::Observation::BorrowArgument {
                            function: function.id,
                            origin: span,
                            binding: binding.0,
                            ty: *expected,
                        },
                    );
                }
            }
            called.result
        }
        ExprKind::StructLiteral { record, fields } => {
            let declared = &program.records()[record.0];
            let mut present = match paid.as_deref_mut() {
                Some(paid) => {
                    paid.quota
                        .storage
                        .presence(paid.allocator, declared.fields.len(), expr.span)?
                }
                None => vec![false; declared.fields.len()],
            };
            if let Some(paid) = paid.as_deref_mut() {
                paid.observed
                    .materialized(Kind::RecordPresence, &present, expr.span)?;
            }
            for field in fields {
                present[field.field.index] = true;
                let actual = child!(field.value)?;
                let expected = declared.fields[field.field.index].ty;
                if actual != expected {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[field.value.0].span,
                    ));
                }
            }
            if let Some(paid) = paid {
                paid.observed
                    .scratch_endpoint(Kind::RecordPresence, &present, expr.span)?;
            }
            if fields.len() != declared.fields.len() {
                return Err(owned_diagnostic::missing_fields(
                    "E0300",
                    "type",
                    declared
                        .fields
                        .iter()
                        .filter(|decl| !present[decl.id.index])
                        .map(|field| program.text(field.name_span)),
                    Some(expr.span),
                ));
            }
            ValueTy::Owned(AggregateTy::Record(*record))
        }
        ExprKind::ByteString { bytes } => {
            program.work().debit(1, expr.span, "byte string type")?;
            let array = FixedArrayTy::check(Ty::U8, bytes.len())
                .map_err(|_| error("E0500", "invalid byte string array length", expr.span))?;
            ValueTy::Owned(AggregateTy::FixedArray(array))
        }
        ExprKind::ArrayLiteral { elements } => {
            program.work().debit(1, expr.span, "array type literal")?;
            if elements.is_empty() {
                return Err(error("E0300", "empty array literal requires an explicit array annotation on its local initializer", expr.span));
            }
            let mut element_type = None;
            for element in elements {
                program.work().debit(1, expr.span, "array type edge")?;
                let actual = child!(*element)?;
                let ValueTy::Scalar(scalar_type) = actual else {
                    return Err(error(
                        "E0300",
                        "array elements must have scalar bool, i32 or () type",
                        function.expressions[element.0].span,
                    ));
                };
                if let Some(expected) = element_type {
                    if scalar_type != expected {
                        return Err(mismatch(
                            program,
                            scalar(expected),
                            actual,
                            function.expressions[element.0].span,
                        ));
                    }
                } else {
                    element_type = Some(scalar_type);
                }
            }
            let array =
                FixedArrayTy::check(element_type.expect("nonempty literal"), elements.len())
                    .map_err(|_| error("E0500", "invalid resolved array length", expr.span))?;
            ValueTy::Owned(AggregateTy::FixedArray(array))
        }
        ExprKind::IndexRead {
            base,
            base_span,
            index,
        } => {
            program.work().debit(1, expr.span, "array type read")?;
            let actual = child!(*index)?;
            program.work().debit(1, expr.span, "array type access")?;
            let (projection, _, element) = projected_array_access(
                program,
                function,
                *base,
                *base_span,
                expr.span,
                bindings,
                false,
                paid.as_deref_mut(),
            )?;
            projections[id.0] = projection;
            let element = element.expect("indexed access has an element");
            if actual != scalar(Ty::I32) {
                return Err(mismatch(
                    program,
                    scalar(Ty::I32),
                    actual,
                    function.expressions[index.0].span,
                ));
            }
            element
        }
        ExprKind::ArrayLength { base, base_span } => {
            program.work().debit(1, expr.span, "array type length")?;
            program.work().debit(1, expr.span, "array type access")?;
            let (projection, _, _) = projected_array_access(
                program,
                function,
                *base,
                *base_span,
                expr.span,
                bindings,
                false,
                paid.as_deref_mut(),
            )?;
            projections[id.0] = projection;
            scalar(Ty::I32)
        }
        ExprKind::FieldRead {
            base,
            base_span,
            field_span,
        } => {
            let projection = projection(
                program,
                function,
                *base,
                *base_span,
                *field_span,
                bindings,
                paid,
            )?;
            let ty = program.records()[projection.field.record.0].fields[projection.field.index].ty;
            if !copy_field(program, ty) && !matches!(projection.base, AccessBase::Owner(_)) {
                return Err(error(
                    "E0305",
                    "cannot move a field out of a borrowed record",
                    *field_span,
                ));
            }
            #[cfg(test)]
            program.work().observe(
                crate::frontend::declaration_index::Observation::Projection {
                    operation: "read",
                    function: function.id,
                    origin: *field_span,
                    field: projection.field,
                    ty,
                },
            );
            projections[id.0] = Some(projection);
            ty
        }
    };
    finish_expression_type(program, function, id, ty, expressions, projections);
    Ok(ty)
}
fn copy_field(program: &ResolvedOwnedProgram<'_>, ty: ValueTy) -> bool {
    match ty {
        ValueTy::Scalar(_) => true,
        ValueTy::Owned(AggregateTy::Record(id)) => program.records()[id.0].is_copy,
        _ => false,
    }
}
fn finish_expression_type(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    id: ExprId,
    ty: ValueTy,
    expressions: &mut [Option<ValueTy>],
    projections: &[Option<Projection>],
) {
    assert!(expressions[id.0].is_none(), "type slot finalized once");
    expressions[id.0] = Some(ty);
    #[cfg(test)]
    program.work().observe(
        crate::frontend::declaration_index::Observation::Expression {
            function: function.id,
            origin: function.expressions[id.0].span,
            ty,
            field: projections[id.0].as_ref().map(|p| p.field),
        },
    );
    #[cfg(not(test))]
    let _ = (program, function, projections);
}
#[allow(clippy::too_many_arguments)] // Narrow local paid context, unchanged semantic arguments.
fn initializer_type(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    initializer: (BindingId, ExprId),
    bindings: &[Option<ParameterTy>],
    expressions: &mut [Option<ValueTy>],
    projections: &mut [Option<Projection>],
    borrow_projections: &mut Vec<BorrowProjection>,
    paid: Option<&mut BodyPaid<'_>>,
) -> Result<ValueTy, Box<Diagnostic>> {
    let (binding, root) = initializer;
    if let Some(ValueTy::Owned(AggregateTy::FixedArray(annotation))) =
        function.bindings[binding.0].annotation
    {
        let mut leaf = root;
        loop {
            let expr = &function.expressions[leaf.0];
            program
                .work()
                .debit(1, expr.span, "array initializer peel")?;
            match &expr.kind {
                ExprKind::Group(inner) => leaf = *inner,
                ExprKind::ArrayLiteral { elements } if elements.is_empty() => {
                    program.work().debit(1, expr.span, "array type literal")?;
                    let array = FixedArrayTy::check(annotation.element(), 0)
                        .expect("zero is a checked fixed-array length");
                    finish_expression_type(
                        program,
                        function,
                        leaf,
                        ValueTy::Owned(AggregateTy::FixedArray(array)),
                        expressions,
                        projections,
                    );
                    break;
                }
                _ => break,
            }
        }
    }
    expression_type(
        program,
        function,
        root,
        bindings,
        expressions,
        projections,
        borrow_projections,
        paid,
    )
}
/// Independent typed coverage uses the scrutinee's actual nominal identity.
/// The fixed bitmap is already charged per source Match by HirPlan.
fn check_enum_match(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    scrutinee: MatchInput,
    arms: &[MatchArm],
    bindings: &[Option<ParameterTy>],
    expressions: &[Option<ValueTy>],
    span: Span,
) -> Result<(), Box<Diagnostic>> {
    program.work().debit(1, span, "enum match type")?;
    let input = match scrutinee {
        MatchInput::Binding(binding) => bindings.get(binding.0).copied().flatten(),
        MatchInput::Value(value) => expressions
            .get(value.0)
            .copied()
            .flatten()
            .map(ParameterTy::Value),
    };
    let Some(ParameterTy::Value(ValueTy::Owned(AggregateTy::Enum(enumeration)))) = input else {
        return Err(match scrutinee {
            MatchInput::Binding(_) => {
                error("E0300", "match requires a by-value enum binding", span)
            }
            MatchInput::Value(value) => error(
                "E0300",
                "match requires an enum value",
                function
                    .expressions
                    .get(value.0)
                    .ok_or_else(|| paid_state(span))?
                    .span,
            ),
        });
    };
    let declared = program.index().enum_view(enumeration)?;
    let variants = declared.variant_count();
    if variants == 0 || variants > 256 || arms.len() > 256 {
        return Err(paid_state(span));
    }
    let mut covered = [0_u64; 4];
    for arm in arms {
        program.work().debit(1, arm.span, "enum match coverage")?;
        if arm.variant.enumeration != enumeration {
            return Err(error(
                "E0300",
                "match arm belongs to a different enum",
                arm.span,
            ));
        }
        if arm.variant.index >= variants {
            return Err(paid_state(arm.span));
        }
        let bit = 1_u64 << (arm.variant.index % 64);
        let word = &mut covered[arm.variant.index / 64];
        if *word & bit != 0 {
            return Err(error("E0300", "duplicate enum match arm", arm.span));
        }
        *word |= bit;
        let variant = declared.variant(arm.variant)?;
        if variant.has_owned_payload() {
            let (Some(payload), Some(binding)) =
                (variant.value_payload(program.work())?, arm.binding)
            else {
                return Err(error(
                    "E0300",
                    "match arm payload binding differs from declaration",
                    arm.span,
                ));
            };
            let declaration = function
                .bindings
                .get(binding.0)
                .ok_or_else(|| paid_state(arm.span))?;
            if declaration.scope != arm.body
                || declaration.parameter_position.is_some()
                || declaration.mutable
                || declaration.annotation != Some(payload)
            {
                return Err(paid_state(arm.span));
            }
            continue;
        }
        match (variant.payload(), arm.binding) {
            (None, None) => {}
            (Some(payload), Some(binding)) => {
                let declaration = function
                    .bindings
                    .get(binding.0)
                    .ok_or_else(|| paid_state(arm.span))?;
                if declaration.scope != arm.body
                    || declaration.parameter_position.is_some()
                    || declaration.annotation != Some(ValueTy::Scalar(payload))
                {
                    return Err(paid_state(arm.span));
                }
            }
            _ => {
                return Err(error(
                    "E0300",
                    "match arm payload binding differs from declaration",
                    arm.span,
                ))
            }
        }
    }
    for variant in 0..variants {
        program.work().debit(1, span, "enum match exhaustiveness")?;
        if covered[variant / 64] & (1_u64 << (variant % 64)) == 0 {
            return Err(error("E0300", "enum match is not exhaustive", span));
        }
    }
    Ok(())
}

fn initialize_enum_arm(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    arm: &MatchArm,
    bindings: &mut [Option<ParameterTy>],
) -> Result<(), Box<Diagnostic>> {
    program.work().debit(1, arm.span, "enum match arm type")?;
    if let Some(binding) = arm.binding {
        let declaration = function
            .bindings
            .get(binding.0)
            .ok_or_else(|| paid_state(arm.span))?;
        if let Some(ValueTy::Owned(payload)) = declaration.annotation {
            let slot = bindings
                .get_mut(binding.0)
                .ok_or_else(|| paid_state(arm.span))?;
            if slot.is_some() {
                return Err(paid_state(arm.span));
            }
            *slot = Some(ParameterTy::Value(ValueTy::Owned(payload)));
            #[cfg(test)]
            program
                .work()
                .observe(crate::frontend::declaration_index::Observation::Binding {
                    function: function.id,
                    origin: declaration.span,
                    ty: ParameterTy::Value(ValueTy::Owned(payload)),
                });
            return Ok(());
        }
        let Some(ValueTy::Scalar(payload)) = declaration.annotation else {
            return Err(paid_state(arm.span));
        };
        let slot = bindings
            .get_mut(binding.0)
            .ok_or_else(|| paid_state(arm.span))?;
        if slot.is_some() {
            return Err(paid_state(arm.span));
        }
        *slot = Some(ParameterTy::Value(ValueTy::Scalar(payload)));
        #[cfg(test)]
        program
            .work()
            .observe(crate::frontend::declaration_index::Observation::Binding {
                function: function.id,
                origin: declaration.span,
                ty: ParameterTy::Value(ValueTy::Scalar(payload)),
            });
    }
    Ok(())
}

pub(super) enum TypeFrame {
    Block {
        block: BodyBlockId,
        index: usize,
        flow: FlowSummary,
        active_loop: Option<LoopId>,
    },
    IfJoin {
        block: BodyBlockId,
        index: usize,
        before: FlowSummary,
        active_loop: Option<LoopId>,
        then_block: BodyBlockId,
        else_block: Option<BodyBlockId>,
    },
    WhileJoin {
        block: BodyBlockId,
        index: usize,
        before: FlowSummary,
        active_loop: Option<LoopId>,
        body: BodyBlockId,
    },
    MatchContinue {
        block: BodyBlockId,
        index: usize,
        before: FlowSummary,
        active_loop: Option<LoopId>,
        next_arm: usize,
        combined: FlowSummary,
    },
}
fn check_body(
    program: &ResolvedOwnedProgram<'_>,
    function: &Function,
    mut paid: Option<&mut BodyPaid<'_>>,
) -> Result<TypedBody, Box<Diagnostic>> {
    let signature = &program.signatures()[function.id.0];
    let mut bindings = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.none(
            paid.allocator,
            Kind::BindingStage,
            function.bindings.len(),
            function.end,
        )?,
        None => vec![None; function.bindings.len()],
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::BindingStage, &bindings, function.end)?;
    }
    if paid.is_some() && signature.params.len() > bindings.len() {
        return Err(paid_state(function.end));
    }
    for (index, ty) in signature.params.iter().enumerate() {
        bindings[index] = Some(*ty);
        #[cfg(test)]
        program
            .work()
            .observe(crate::frontend::declaration_index::Observation::Binding {
                function: function.id,
                origin: function.bindings[index].span,
                ty: *ty,
            });
    }
    let mut expressions = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.none(
            paid.allocator,
            Kind::ExpressionStage,
            function.expressions.len(),
            function.end,
        )?,
        None => vec![None; function.expressions.len()],
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::ExpressionStage, &expressions, function.end)?;
    }
    let mut projections = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.none(
            paid.allocator,
            Kind::ExpressionProjections,
            function.expressions.len(),
            function.end,
        )?,
        None => vec![None; function.expressions.len()],
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::ExpressionProjections, &projections, function.end)?;
    }
    let mut borrow_projections = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.reserve(
            paid.allocator,
            Kind::BorrowProjections,
            paid.quota.counts.borrow_arguments,
            paid.quota.counts.borrow_arguments,
            function.end,
        )?,
        None => {
            // Preserve the ordinary enclosing-header charge and sparse growth.
            program.admit_projection_metadata(
                std::mem::size_of::<Vec<BorrowProjection>>(),
                function.end,
            )?;
            Vec::new()
        }
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::BorrowProjections, &borrow_projections, function.end)?;
    }
    let mut statement_projections: Vec<Vec<Option<Projection>>> = match paid.as_deref_mut() {
        Some(paid) => {
            let mut rows = paid.quota.storage.reserve(
                paid.allocator,
                Kind::StatementRows,
                function.blocks.len(),
                function.blocks.len(),
                function.end,
            )?;
            paid.observed
                .materialized(Kind::StatementRows, &rows, function.end)?;
            for block in &function.blocks {
                let row = paid.quota.storage.none(
                    paid.allocator,
                    Kind::StatementProjections,
                    block.body.len(),
                    function.end,
                )?;
                paid.observed
                    .materialized(Kind::StatementProjections, &row, function.end)?;
                storage::room(&rows, function.blocks.len(), function.end)?;
                rows.push(row);
            }
            rows
        }
        None => function
            .blocks
            .iter()
            .map(|block| vec![None; block.body.len()])
            .collect(),
    };
    // A continuation frame records each statement-list result without Rust
    // recursion. Both children complete before their parent's flow is resumed.
    let mut block_flows: Vec<Option<FlowSummary>> = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.none(
            paid.allocator,
            Kind::FlowStage,
            function.blocks.len(),
            function.end,
        )?,
        None => vec![None; function.blocks.len()],
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::FlowStage, &block_flows, function.end)?;
    }
    let mut frames = match paid.as_deref_mut() {
        Some(paid) => paid.quota.storage.reserve(
            paid.allocator,
            Kind::TypeFrames,
            paid.quota.counts.type_frames,
            paid.quota.counts.type_frames,
            function.end,
        )?,
        // The historical vec![root] asks for exactly one initial slot.
        None => Vec::with_capacity(1),
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::TypeFrames, &frames, function.end)?;
    }
    if let Some(paid) = paid.as_deref() {
        storage::room(&frames, paid.quota.counts.type_frames, function.end)?;
    }
    frames.push(TypeFrame::Block {
        block: function.body,
        index: 0,
        flow: FlowSummary::FALLTHROUGH,
        active_loop: None,
    });
    while let Some(frame) = frames.pop() {
        let (block, index, mut flow, active_loop) = match frame {
            TypeFrame::Block {
                block,
                index,
                flow,
                active_loop,
            } => (block, index, flow, active_loop),
            TypeFrame::IfJoin {
                block,
                index,
                before,
                active_loop,
                then_block,
                else_block,
            } => {
                let then_flow = block_flows[then_block.0].expect("then arm was checked");
                let else_flow =
                    else_block.map_or(FlowSummary::FALLTHROUGH, else_flow_lookup(&block_flows));
                (
                    block,
                    index,
                    before.then(then_flow.union(else_flow)),
                    active_loop,
                )
            }
            TypeFrame::MatchContinue {
                block,
                index,
                before,
                active_loop,
                next_arm,
                mut combined,
            } => {
                let statement = &function.blocks[block.0].body[index];
                let StmtKind::Match { arms, .. } = &statement.kind else {
                    return Err(paid_state(statement.span));
                };
                if next_arm != 0 {
                    let previous = arms
                        .get(next_arm - 1)
                        .ok_or_else(|| paid_state(statement.span))?;
                    combined = combined.union(
                        block_flows[previous.body.0].ok_or_else(|| paid_state(previous.span))?,
                    );
                }
                if let Some(arm) = arms.get(next_arm) {
                    initialize_enum_arm(program, function, arm, &mut bindings)?;
                    if let Some(paid) = paid.as_deref() {
                        storage::room(&frames, paid.quota.counts.type_frames, arm.span)?;
                    }
                    frames.push(TypeFrame::MatchContinue {
                        block,
                        index,
                        before,
                        active_loop,
                        next_arm: next_arm + 1,
                        combined,
                    });
                    if let Some(paid) = paid.as_deref() {
                        storage::room(&frames, paid.quota.counts.type_frames, arm.span)?;
                    }
                    frames.push(TypeFrame::Block {
                        block: arm.body,
                        index: 0,
                        flow: FlowSummary::FALLTHROUGH,
                        active_loop,
                    });
                    continue;
                }
                (block, index + 1, before.then(combined), active_loop)
            }
            TypeFrame::WhileJoin {
                block,
                index,
                before,
                active_loop,
                body,
            } => {
                let body_flow = block_flows[body.0].expect("while body was checked");
                (
                    block,
                    index,
                    before.then(body_flow.after_while()),
                    active_loop,
                )
            }
        };
        let Some(statement) = function.blocks[block.0].body.get(index) else {
            block_flows[block.0] = Some(flow);
            continue;
        };
        if !flow.falls_through() {
            return Err(diagnostic(
                "E0303",
                "type",
                if flow.returns_only() {
                    "statement after terminal return is unavailable in typed-preview"
                } else {
                    "statement after terminal control transfer is unavailable in typed-preview"
                },
                Some(statement.span),
            ));
        }
        let root = match statement.kind {
            StmtKind::BorrowLet { .. } => None,
            StmtKind::BorrowElementLet {
                index, range_end, ..
            } => {
                for root in [Some(index), range_end].into_iter().flatten() {
                    expression_type(
                        program,
                        function,
                        root,
                        &bindings,
                        &mut expressions,
                        &mut projections,
                        &mut borrow_projections,
                        paid.as_deref_mut(),
                    )?;
                }
                None
            }
            StmtKind::Match { scrutinee, .. } => match scrutinee {
                MatchInput::Binding(_) => None,
                MatchInput::Value(input) => Some(input),
            },
            StmtKind::ForRange { start, end, .. } => {
                for root in start.into_iter().chain([end]) {
                    expression_type(
                        program,
                        function,
                        root,
                        &bindings,
                        &mut expressions,
                        &mut projections,
                        &mut borrow_projections,
                        paid.as_deref_mut(),
                    )?;
                }
                None
            }
            StmtKind::Let { binding, init } => {
                initializer_type(
                    program,
                    function,
                    (binding, init),
                    &bindings,
                    &mut expressions,
                    &mut projections,
                    &mut borrow_projections,
                    paid.as_deref_mut(),
                )?;
                None
            }
            StmtKind::IndexAssign {
                value,
                index,
                target_span,
                ..
            } => {
                program.work().debit(1, target_span, "array type store")?;
                for root in [value, index] {
                    expression_type(
                        program,
                        function,
                        root,
                        &bindings,
                        &mut expressions,
                        &mut projections,
                        &mut borrow_projections,
                        paid.as_deref_mut(),
                    )?;
                }
                None
            }
            StmtKind::DestructureRecord { init, .. }
            | StmtKind::Assign { value: init, .. }
            | StmtKind::FieldAssign { value: init, .. }
            | StmtKind::Expr(init) => Some(init),
            StmtKind::Return(value) => value,
            StmtKind::Break { .. } | StmtKind::Continue { .. } => None,
            StmtKind::If { condition, .. } | StmtKind::While { condition, .. } => Some(condition),
        };
        if let Some(root) = root {
            expression_type(
                program,
                function,
                root,
                &bindings,
                &mut expressions,
                &mut projections,
                &mut borrow_projections,
                paid.as_deref_mut(),
            )?;
        }
        match statement.kind {
            StmtKind::DestructureRecord {
                record,
                ref fields,
                rest,
                init,
            } => {
                let actual = expressions[init.0].expect("typed record pattern initializer");
                let expected = ValueTy::Owned(AggregateTy::Record(record));
                if actual != expected {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[init.0].span,
                    ));
                }
                let declared = program.records().get(record.0).ok_or_else(|| {
                    error("E0500", "invalid record pattern identity", statement.span)
                })?;
                if let Some(at) = rest {
                    // Count and emit passes each walk the declaration and
                    // compare the named fields before retiring the rest.
                    program.work().debit(
                        (declared.fields.len() as u64 + 1)
                            .saturating_mul(fields.len() as u64 + 1)
                            .saturating_mul(3),
                        at,
                        "record pattern omitted fields",
                    )?;
                } else if fields.len() != declared.fields.len() {
                    return Err(error(
                        "E0300",
                        "record pattern must bind every field",
                        statement.span,
                    ));
                }
                for (position, field) in fields.iter().enumerate() {
                    program.work().debit(
                        position as u64 + 1,
                        field.span,
                        "record pattern binding type",
                    )?;
                    if field.field.record != record
                        || fields[..position].iter().any(|other| {
                            other.field == field.field || other.binding == field.binding
                        })
                    {
                        return Err(error(
                            "E0500",
                            "invalid record pattern field mapping",
                            field.span,
                        ));
                    }
                    let member = declared.fields.get(field.field.index).ok_or_else(|| {
                        error("E0500", "invalid record pattern field", field.span)
                    })?;
                    let binding = function.bindings.get(field.binding.0).ok_or_else(|| {
                        error("E0500", "invalid record pattern binding", field.span)
                    })?;
                    if binding.mutable
                        || binding.parameter_position.is_some()
                        || binding.annotation != Some(member.ty)
                        || bindings[field.binding.0].is_some()
                    {
                        return Err(error(
                            "E0500",
                            "invalid record pattern destination",
                            field.span,
                        ));
                    }
                    bindings[field.binding.0] = Some(ParameterTy::Value(member.ty));
                }
            }
            StmtKind::Match {
                scrutinee,
                ref arms,
            } => {
                check_enum_match(
                    program,
                    function,
                    scrutinee,
                    arms,
                    &bindings,
                    &expressions,
                    statement.span,
                )?;
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::MatchContinue {
                    block,
                    index,
                    before: flow,
                    active_loop,
                    next_arm: 0,
                    combined: FlowSummary::new(false, false, false, false),
                });
                continue;
            }
            StmtKind::BorrowElementLet {
                binding,
                kind,
                place,
                index,
                range_end,
                borrow_span,
                annotation,
            } => {
                if expressions[index.0] != Some(ValueTy::Scalar(Ty::I32)) {
                    return Err(error(
                        "E0300",
                        "element reference index must be i32",
                        function.expressions[index.0].span,
                    ));
                }
                let whole = borrow_type(function, kind, place, borrow_span, &bindings)?;
                let actual = if let Some(end) = range_end {
                    if expressions[end.0] != Some(ValueTy::Scalar(Ty::I32)) {
                        return Err(error(
                            "E0300",
                            "slice end must be i32",
                            function.expressions[end.0].span,
                        ));
                    }
                    range_type(whole, borrow_span)?
                } else {
                    let ParameterTy::Reference {
                        referent: BorrowedTy::Exact(AggregateTy::OwnedRecordVector(record)),
                        ..
                    } = whole
                    else {
                        return Err(error(
                            "E0300",
                            "local element references require a concrete non-Copy record vector",
                            borrow_span,
                        ));
                    };
                    if program.admission() != SourceAdmission::OwnedVectorPipeline
                        || !program.index().is_owned_vector_candidate_pipeline()
                    {
                        return Err(error(
                            "E0300",
                            "local element references require checked owned vector source",
                            borrow_span,
                        ));
                    }
                    ParameterTy::Reference {
                        referent: BorrowedTy::Exact(AggregateTy::Record(record)),
                        kind,
                    }
                };
                if annotation.is_some_and(|expected| expected != actual) {
                    return Err(error(
                        "E0300",
                        "reference annotation does not match its initializer",
                        borrow_span,
                    ));
                }
                bindings[binding.0] = Some(actual);
                #[cfg(test)]
                program
                    .work()
                    .observe(crate::frontend::declaration_index::Observation::Binding {
                        function: function.id,
                        origin: function.bindings[binding.0].span,
                        ty: actual,
                    });
            }
            StmtKind::BorrowLet {
                binding,
                kind,
                place,
                borrow_span,
                annotation,
                selector,
            } => {
                let mut actual = borrow_type(function, kind, place, borrow_span, &bindings)?;
                let root = match place {
                    BorrowPlace::Owner(id) | BorrowPlace::Forwarded(id) => id,
                };
                let projection = if let Some((target, argument)) = selector {
                    if let Some((base, fields)) = local_fields(program, function, argument)? {
                        Some(projection_with_result(
                            program,
                            function,
                            root,
                            base,
                            fields,
                            &bindings,
                            paid.as_deref_mut(),
                            Some((target, kind)),
                        )?)
                    } else {
                        if program.signatures()[target.0].params.as_slice() != [actual] {
                            return Err(error(
                                "E0300",
                                "borrowed argument must match the reference parameter exactly",
                                borrow_span,
                            ));
                        }
                        let selected = selection(program.index(), program.work(), target)?
                            .ok_or_else(|| {
                                error("E0500", "missing reference result", borrow_span)
                            })?;
                        let mut projection =
                            checked_selection(program, target, &selected, paid.as_deref_mut())?;
                        if let Some(path) = projection.as_mut() {
                            path.base = match place {
                                BorrowPlace::Owner(binding) => AccessBase::Owner(binding),
                                BorrowPlace::Forwarded(binding) => {
                                    let Some(ParameterTy::Reference { kind, .. }) =
                                        bindings[binding.0]
                                    else {
                                        return Err(error(
                                            "E0312",
                                            "reborrow requires a reference",
                                            borrow_span,
                                        ));
                                    };
                                    AccessBase::Reference { binding, kind }
                                }
                            };
                        }
                        actual = selected.result;
                        projection
                    }
                } else {
                    local_borrow_projection(
                        program,
                        function,
                        root,
                        borrow_span,
                        &bindings,
                        paid.as_deref_mut(),
                    )?
                };
                if let Some(projection) = projection {
                    let selected = projection.field;
                    let ValueTy::Owned(field) =
                        program.records()[selected.record.0].fields[selected.index].ty
                    else {
                        return Err(error(
                            "E0300",
                            "local field references require a borrowable aggregate field",
                            borrow_span,
                        ));
                    };
                    if !field.supports_local_field_borrow() {
                        return Err(error(
                            "E0300",
                            "this field type cannot be borrowed into a local reference",
                            borrow_span,
                        ));
                    }
                    actual = ParameterTy::Reference {
                        referent: BorrowedTy::Exact(field),
                        kind,
                    };
                    statement_projections[block.0][index] = Some(projection);
                }
                if let Some(expected) = annotation {
                    // A named view can narrow an array or buffer to a slice.
                    // It cannot recover a container or change the requested permission.
                    match (actual, expected) {
                        (
                            ParameterTy::Reference {
                                referent: authority,
                                kind: granted,
                            },
                            ParameterTy::Reference {
                                referent: target,
                                kind: requested,
                            },
                        ) if granted == requested && target.accepts(authority) => {
                            actual = expected;
                        }
                        _ => {
                            return Err(error(
                                "E0300",
                                "reference annotation does not match its initializer",
                                borrow_span,
                            ));
                        }
                    }
                }
                bindings[binding.0] = Some(actual);
                #[cfg(test)]
                program
                    .work()
                    .observe(crate::frontend::declaration_index::Observation::Binding {
                        function: function.id,
                        origin: function.bindings[binding.0].span,
                        ty: actual,
                    });
            }
            StmtKind::Let { binding, init } => {
                let actual = expressions[init.0].expect("typed initializer");
                if let Some(expected) = function.bindings[binding.0].annotation {
                    if expected != actual {
                        return Err(mismatch(
                            program,
                            expected,
                            actual,
                            function.expressions[init.0].span,
                        )
                        .owned_secondary(
                            function.bindings[binding.0].span,
                            "binding declared here",
                        ));
                    }
                }
                bindings[binding.0] = Some(ParameterTy::Value(actual));
                #[cfg(test)]
                program
                    .work()
                    .observe(crate::frontend::declaration_index::Observation::Binding {
                        function: function.id,
                        origin: function.bindings[binding.0].span,
                        ty: ParameterTy::Value(actual),
                    });
            }
            StmtKind::Assign {
                binding,
                target_span,
                value,
                ..
            } => {
                let declaration = &function.bindings[binding.0];
                if !declaration.mutable {
                    return Err(diagnostic(
                        "E0304",
                        "type",
                        "assignment requires a mutable binding",
                        Some(target_span),
                    )
                    .owned_secondary(declaration.span, "immutable binding declared here"));
                }
                let expected =
                    bindings[binding.0].expect("resolved assignment target has an initializer");
                let ParameterTy::Value(expected) = expected else {
                    return Err(error(
                        "E0312",
                        "reference bindings cannot be assigned",
                        target_span,
                    ));
                };
                let actual = expressions[value.0].expect("typed assignment");
                if actual != expected {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[value.0].span,
                    )
                    .owned_secondary(declaration.span, "binding declared here"));
                }
            }
            StmtKind::FieldAssign {
                base,
                base_span,
                field_span,
                target_span,
                value,
                ..
            } => {
                let projection = projection(
                    program,
                    function,
                    base,
                    base_span,
                    field_span,
                    &bindings,
                    paid.as_deref_mut(),
                )?;
                if matches!(projection.base, AccessBase::Owner(_))
                    && !function.bindings[base.0].mutable
                {
                    return Err(immutable(function, base, target_span));
                }
                let expected =
                    program.records()[projection.field.record.0].fields[projection.field.index].ty;
                let actual = expressions[value.0].expect("typed field assignment");
                if expected != actual {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[value.0].span,
                    ));
                }
                #[cfg(test)]
                program.work().observe(
                    crate::frontend::declaration_index::Observation::Projection {
                        operation: "write",
                        function: function.id,
                        origin: field_span,
                        field: projection.field,
                        ty: expected,
                    },
                );
                statement_projections[block.0][index] = Some(projection);
            }
            StmtKind::IndexAssign {
                base,
                base_span,
                target_span,
                value,
                index: element_index,
                ..
            } => {
                program.work().debit(1, target_span, "array type access")?;
                let (projection, access, element) = projected_array_access(
                    program,
                    function,
                    base,
                    base_span,
                    target_span,
                    &bindings,
                    false,
                    paid.as_deref_mut(),
                )?;
                statement_projections[block.0][index] = projection;
                let element = element.expect("indexed access has an element");
                let index = element_index;
                let index_ty = expressions[index.0].expect("typed store index");
                if index_ty != ValueTy::Scalar(Ty::I32) {
                    return Err(mismatch(
                        program,
                        ValueTy::Scalar(Ty::I32),
                        index_ty,
                        function.expressions[index.0].span,
                    ));
                }
                let actual = expressions[value.0].expect("typed store value");
                let expected = element;
                if actual != expected {
                    return Err(mismatch(
                        program,
                        expected,
                        actual,
                        function.expressions[value.0].span,
                    ));
                }
                if matches!(access, AccessBase::Owner(_)) && !function.bindings[base.0].mutable {
                    return Err(immutable(function, base, target_span));
                }
            }
            StmtKind::Expr(_) => {}
            StmtKind::Return(value) => {
                if let Some(selected) = selection(program.index(), program.work(), function.id)? {
                    statement_projections[block.0][index] =
                        checked_selection(program, function.id, &selected, paid.as_deref_mut())?;
                }
                let actual = value.map_or(
                    ValueTy::Scalar(Ty::Unit),
                    returned_value_lookup(&expressions),
                );
                if signature.result != actual {
                    return Err(mismatch(
                        program,
                        signature.result,
                        actual,
                        value.map_or(statement.span, |id| function.expressions[id.0].span),
                    ));
                }
                flow = flow.then(FlowSummary::RETURN);
            }
            StmtKind::Break { target } | StmtKind::Continue { target } => {
                assert_eq!(
                    active_loop,
                    Some(target),
                    "resolved transfer targets the nearest active loop"
                );
                assert!(target.0 < function.blocks.len());
                let transfer = if matches!(statement.kind, StmtKind::Break { .. }) {
                    FlowSummary::BREAK
                } else {
                    FlowSummary::CONTINUE
                };
                flow = flow.then(transfer);
            }
            StmtKind::ForRange {
                loop_id,
                binding,
                start,
                end,
                body,
            } => {
                let item = if let Some(start) = start {
                    let expected = expressions[start.0].expect("typed range bound");
                    if !matches!(expected, ValueTy::Scalar(ty) if ty.integer_bits().is_some()) {
                        return Err(diagnostic(
                            "E0300",
                            "type",
                            "range bounds require matching integer types",
                            Some(function.expressions[start.0].span),
                        ));
                    }
                    for root in [start, end] {
                        let actual = expressions[root.0].expect("typed range bound");
                        if actual != expected {
                            return Err(mismatch(
                                program,
                                expected,
                                actual,
                                function.expressions[root.0].span,
                            ));
                        }
                    }
                    expected
                } else {
                    let expr = &function.expressions[end.0];
                    let ExprKind::ArrayLength { base, base_span } = expr.kind else {
                        return Err(error("E0500", "invalid collection length", expr.span));
                    };
                    program
                        .work()
                        .debit(1, base_span, "collection element type")?;
                    if let Some(projection) = &projections[end.0] {
                        let field = projection.field;
                        let ty = program.records()[field.record.0].fields[field.index].ty;
                        projected_element(ty, false, base_span)?.expect("indexed collection")
                    } else {
                        array_access(function, base, base_span, &bindings)?.1
                    }
                };
                bindings[binding.0] = Some(ParameterTy::Value(item));
                assert_eq!(
                    loop_id.0, body.0,
                    "resolved range loop ID is its unique body block"
                );
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::WhileJoin {
                    block,
                    index: index + 1,
                    before: flow,
                    active_loop,
                    body,
                });
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::Block {
                    block: body,
                    index: 0,
                    flow: FlowSummary::FALLTHROUGH,
                    active_loop: Some(loop_id),
                });
                continue;
            }
            StmtKind::While {
                loop_id,
                condition,
                body,
            } => {
                let actual = expressions[condition.0].expect("typed condition");
                if actual != ValueTy::Scalar(Ty::Bool) {
                    return Err(mismatch(
                        program,
                        ValueTy::Scalar(Ty::Bool),
                        actual,
                        function.expressions[condition.0].span,
                    ));
                }
                assert_eq!(
                    loop_id.0, body.0,
                    "resolved loop ID is its unique body block"
                );
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::WhileJoin {
                    block,
                    index: index + 1,
                    before: flow,
                    active_loop,
                    body,
                });
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::Block {
                    block: body,
                    index: 0,
                    flow: FlowSummary::FALLTHROUGH,
                    active_loop: Some(loop_id),
                });
                continue;
            }
            StmtKind::If {
                condition,
                then_block,
                else_block,
            } => {
                let actual = expressions[condition.0].expect("typed condition");
                if actual != ValueTy::Scalar(Ty::Bool) {
                    return Err(mismatch(
                        program,
                        ValueTy::Scalar(Ty::Bool),
                        actual,
                        function.expressions[condition.0].span,
                    ));
                }
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::IfJoin {
                    block,
                    index: index + 1,
                    before: flow,
                    active_loop,
                    then_block,
                    else_block,
                });
                if let Some(otherwise) = else_block {
                    if let Some(paid) = paid.as_deref() {
                        storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                    }
                    frames.push(TypeFrame::Block {
                        block: otherwise,
                        index: 0,
                        flow: FlowSummary::FALLTHROUGH,
                        active_loop,
                    });
                }
                if let Some(paid) = paid.as_deref() {
                    storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
                }
                frames.push(TypeFrame::Block {
                    block: then_block,
                    index: 0,
                    flow: FlowSummary::FALLTHROUGH,
                    active_loop,
                });
                continue;
            }
        }
        if let Some(paid) = paid.as_deref() {
            storage::room(&frames, paid.quota.counts.type_frames, statement.span)?;
        }
        frames.push(TypeFrame::Block {
            block,
            index: index + 1,
            flow,
            active_loop,
        });
    }
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .scratch_endpoint(Kind::TypeFrames, &frames, function.end)?;
    }
    if !block_flows[function.body.0]
        .expect("function body was checked")
        .returns_only()
    {
        return Err(diagnostic(
            "E0302",
            "type",
            "function requires an explicit terminal return",
            Some(function.end),
        ));
    }
    let final_bindings = match paid.as_deref_mut() {
        Some(paid) => {
            paid.observed
                .scratch_endpoint(Kind::BindingStage, &bindings, function.end)?;
            paid.quota.storage.finalize(
                paid.allocator,
                Kind::BindingFinal,
                &bindings,
                function.end,
            )?
        }
        None => bindings
            .into_iter()
            .map(|ty| ty.expect("all resolved bindings have typed initializers"))
            .collect(),
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::BindingFinal, &final_bindings, function.end)?;
    }
    let final_flows = match paid.as_deref_mut() {
        Some(paid) => {
            paid.observed
                .scratch_endpoint(Kind::FlowStage, &block_flows, function.end)?;
            paid.quota.storage.finalize(
                paid.allocator,
                Kind::FlowFinal,
                &block_flows,
                function.end,
            )?
        }
        None => block_flows
            .into_iter()
            .map(|flow| flow.expect("all resolved blocks have checked flow"))
            .collect(),
    };
    if let Some(paid) = paid.as_deref_mut() {
        paid.observed
            .materialized(Kind::FlowFinal, &final_flows, function.end)?;
    }
    // Borrow typing follows source evaluation order, which can interleave nested
    // call sites. Sort the sparse table for bounded binary lookup during lowering.
    let borrow_slots = borrow_projections.len();
    if borrow_slots > 0 {
        let work = borrow_slots
            .checked_mul(borrow_slots.ilog2() as usize + 1)
            .ok_or_else(|| {
                error(
                    "E0400",
                    "projected borrow lookup work overflow",
                    function.end,
                )
            })?;
        program.work().debit(
            work as u64,
            function.end,
            "projected borrow lookup ordering",
        )?;
        borrow_projections.sort_unstable_by_key(borrow_projection_key());
    }
    let final_expressions = match paid.as_deref_mut() {
        Some(paid) => {
            paid.observed
                .scratch_endpoint(Kind::ExpressionStage, &expressions, function.end)?;
            paid.quota.storage.finalize(
                paid.allocator,
                Kind::ExpressionFinal,
                &expressions,
                function.end,
            )?
        }
        None => expressions
            .into_iter()
            .map(|ty| ty.expect("every expression was typed"))
            .collect(),
    };
    if let Some(paid) = paid {
        paid.observed
            .materialized(Kind::ExpressionFinal, &final_expressions, function.end)?;
    }
    Ok(TypedBody {
        borrow_projections,
        expressions: final_expressions,
        projections,
        statement_projections,
        bindings: final_bindings,
        block_flows: final_flows,
    })
}

#[cfg(test)]
mod array_type_layout_tests {
    use super::*;
    #[test]
    fn projected_slice_retained_source_layouts() {
        use std::mem::size_of;
        // AST and resolved borrow arguments retain spans rather than new vectors.
        // The only new per-body enclosing allocation carrier is this sixth Vec.
        assert_eq!(size_of::<TypedBody>(), 6 * size_of::<Vec<()>>());
        println!("projected-slice-layout ast-borrow={} ast-argument={} hir-borrow={} hir-argument={} resolved-program={} typed-body={} typed-function={} sparse-entry={} field-id={} body-growth={}",
            size_of::<crate::frontend::ast::BorrowPlace>(),
            size_of::<crate::frontend::ast::Argument>(),
            size_of::<BorrowPlace>(), size_of::<Argument>(),
            size_of::<ResolvedOwnedProgram<'_>>(), size_of::<TypedBody>(),
            size_of::<TypedOwnedFunction<'_>>(), size_of::<BorrowProjection>(),
            size_of::<FieldId>(), size_of::<Vec<BorrowProjection>>());
    }
    #[test]
    fn unit3b1_owner_slot_layouts() {
        use std::mem::size_of;
        macro_rules! sizes { ($($ty:ty),* $(,)?) => { $(println!("layout {} {}", stringify!($ty), size_of::<$ty>());)* }; }
        sizes!(
            ResolvedOwnedProgram<'_>,
            TypedOwnedProgram<'_>,
            TypedOwnedFunction<'_>,
            TypedBody,
            SourceAdmission,
            Record,
            Field,
            BodyBlock,
            Argument,
            FieldInit,
            ValueTy,
            Option<ValueTy>,
            ParameterTy,
            Option<ParameterTy>,
            Projection,
            Option<Projection>,
            FlowSummary,
            Option<FlowSummary>,
            FixedArrayTy,
            Vec<ValueTy>,
            crate::frontend::project::budget::Allocator,
            crate::frontend::project::budget::ReserveEvent,
            crate::frontend::declaration_index::WorkMeter,
            (ParameterTy, Span),
            std::collections::HashMap<&str, (BindingId, Span)>
        );
    }
}

#[cfg(test)]
mod enum_source_gate_tests {
    use super::*;
    use crate::frontend::oir::owned_types::EnumId;
    use crate::frontend::{lexer, parser, source::SourceMap};

    #[test]
    fn bounded_enum_source_borrow_fence_rejects_owned_and_forwarded_types() {
        let mut sources = SourceMap::new();
        let file = sources.add(
            "enum-borrow-gate.ox".into(),
            "fn f(x:i32)->(){return;}".into(),
        );
        let source = sources.get(file);
        let ast = parser::parse_with_mode(
            source,
            lexer::lex(source).unwrap(),
            parser::SourceMode::OwnedCandidate,
        )
        .unwrap();
        let resolved = super::super::resolve::resolve(source, &ast).unwrap();
        let function = &resolved.functions()[0];
        for id in [0, usize::MAX] {
            let ty = AggregateTy::Enum(EnumId(id));
            for kind in [BorrowKind::Shared, BorrowKind::Exclusive] {
                for (place, binding) in [
                    (
                        BorrowPlace::Owner(BindingId(0)),
                        ParameterTy::Value(ValueTy::Owned(ty)),
                    ),
                    (
                        BorrowPlace::Forwarded(BindingId(0)),
                        ParameterTy::Reference {
                            referent: BorrowedTy::Exact(ty),
                            kind,
                        },
                    ),
                ] {
                    let error = borrow_type(function, kind, place, function.end, &[Some(binding)])
                        .unwrap_err();
                    assert_eq!(error.code, "E0300");
                    assert_eq!(error.primary, Some(function.end));
                }
            }
        }
    }
}

#[test]
fn c3_t1_borrowed_checker_actual_carrier_components() {
    use std::mem::{align_of, size_of};
    let core = 2 * size_of::<&ResolvedOwnedProgram<'_>>()
        + size_of::<&[Function]>()
        + size_of::<std::slice::Iter<'_, Function>>()
        + size_of::<Option<&Function>>()
        + size_of::<&Function>()
        + size_of::<Result<Vec<TypedBody>, Vec<Diagnostic>>>()
        + size_of::<Vec<TypedBody>>();
    let body = 2 * size_of::<TypedBody>() + size_of::<Result<TypedBody, Box<Diagnostic>>>();
    assert!(borrowed_check_carrier_bytes() >= core);
    assert!(borrowed_body_return_carrier_bytes() >= body);
    println!(
        "C3_T1_EARLY_LAYOUT BorrowedCheckCarriers {} {}",
        size_of::<BorrowedCheckCarriers>(),
        align_of::<BorrowedCheckCarriers>()
    );
    println!(
        "C3_T1_EARLY_LAYOUT BorrowedBodyReturnCarriers {} {}",
        size_of::<BorrowedBodyReturnCarriers>(),
        align_of::<BorrowedBodyReturnCarriers>()
    );
    println!(
        "C3_T1_EARLY_LAYOUT TypedOwnedProgram {} {}",
        size_of::<TypedOwnedProgram<'_>>(),
        align_of::<TypedOwnedProgram<'_>>()
    );
    println!(
        "C3_T1_EARLY_LAYOUT TypedOwnedFunction {} {}",
        size_of::<TypedOwnedFunction<'_>>(),
        align_of::<TypedOwnedFunction<'_>>()
    );
}

/// Assertion-only synthetic admission control. This helper never runs a paid
/// checker, establishes source provenance, or returns any owner/view/witness.
#[cfg(test)]
pub(super) fn assert_enum_observation_downstream_fences(program: ResolvedOwnedProgram<'_>) {
    use super::{budget, diagnostic as source_diagnostic, lower};
    use crate::frontend::source::SourceView;

    assert_eq!(program.admission(), SourceAdmission::ObserveEnumTypes);
    assert!(!program.admission().executable());
    assert!(!program.admission().allows_lowering());
    let errors = check_bodies(&program, None).unwrap_err();
    assert_eq!(errors.len(), 1);
    assert_eq!((errors[0].code, errors[0].stage), ("E0500", "type"));
    assert_eq!(
        errors[0].message,
        "paid checker admission and storage disagree"
    );
    let SourceView::Map(sources) = program.index().sources().view() else {
        panic!("synthetic fence fixture must retain its own source map");
    };
    let eof = program.index().sources().eof();
    let bodies = if let Some(function) = program.functions().first() {
        assert_eq!(program.functions().len(), 1);
        assert_eq!(function.id, DefId(0));
        assert!(function.bindings.is_empty());
        assert!(function.expressions.is_empty());
        assert_eq!(function.body, BodyBlockId(0));
        assert_eq!(function.blocks.len(), 1);
        assert_eq!(function.blocks[0].body.len(), 1);
        assert!(matches!(
            function.blocks[0].body[0].kind,
            StmtKind::Return(None)
        ));
        let signature = &program.signatures()[0];
        assert!(signature.params.is_empty());
        assert_eq!(signature.result, ValueTy::Scalar(Ty::Unit));
        vec![TypedBody {
            expressions: Vec::new(),
            bindings: Vec::new(),
            block_flows: vec![FlowSummary::RETURN],
            projections: Vec::new(),
            statement_projections: vec![vec![None]],
            borrow_projections: Vec::new(),
        }]
    } else {
        assert!(program.signatures().is_empty());
        Vec::new()
    };
    let typed = TypedOwnedProgram { program, bodies };
    fn assert_fence(error: &Diagnostic, expected: Span) {
        assert_eq!(
            (
                error.code,
                error.stage,
                error.message.as_str(),
                error.primary
            ),
            (
                "E0500",
                "oir-owned-lower",
                "internal compiler error: owned invariant violation",
                Some(expected)
            ),
        );
        assert!(error.notes.is_empty());
        assert!(error.secondary.is_empty());
    }
    budget::reset_guard_counts();
    budget::fail_allocation_after(0, || {
        let errors = super::program::check_typed(&typed).unwrap_err();
        assert_eq!(errors.len(), 1);
        assert_fence(&errors[0], eof);
    });
    assert_eq!(budget::guard_counts(), [0; 7]);
    for preflight in [true, false] {
        budget::reset_guard_counts();
        let failure = budget::fail_allocation_after(0, || {
            if preflight {
                budget::preflight(&typed, budget::Limits::DEFAULT).unwrap_err()
            } else {
                lower::lower(&typed).unwrap_err()
            }
        });
        assert_fence(&source_diagnostic::lower(&failure, sources), eof);
        assert_eq!(budget::guard_counts(), [0; 7]);
    }
    for view in typed.functions() {
        budget::reset_guard_counts();
        let failure = budget::fail_allocation_after(0, || {
            lower::count_preflight_function(&view).unwrap_err()
        });
        assert_fence(
            &source_diagnostic::lower(&failure, sources),
            view.signature().span,
        );
        assert_eq!(budget::guard_counts(), [0; 7]);
        for per_block in [false, true] {
            let mut blocks = [usize::MAX; 1];
            budget::reset_guard_counts();
            let failure = budget::fail_allocation_after(0, || {
                lower::count_function(&view, per_block.then_some(&mut blocks[..])).unwrap_err()
            });
            assert_fence(
                &source_diagnostic::lower(&failure, sources),
                view.signature().span,
            );
            assert_eq!(blocks, [usize::MAX; 1]);
            assert_eq!(budget::guard_counts(), [0; 7]);
        }
        budget::reset_guard_counts();
        let failure = budget::fail_allocation_after(0, || {
            lower::check_array_type_emission_fence(&view).unwrap_err()
        });
        assert_fence(
            &source_diagnostic::lower(&failure, sources),
            view.signature().span,
        );
        assert_eq!(budget::guard_counts(), [0; 7]);
    }
    drop(typed);
}

#[test]
fn c3_t1_disconnected_paid_context_actual_layouts() {
    use std::mem::{align_of, size_of};
    macro_rules! layout {
        ($($ty:ty),* $(,)?) => { $(
            println!("C3_T1_PAID_CONTEXT_LAYOUT {} {} {}", stringify!($ty), size_of::<$ty>(), align_of::<$ty>());
        )* };
    }
    layout!(
        ProgramPaid<'static, 'static>,
        BodyPaid<'static>,
        Option<&'static mut ProgramPaid<'static, 'static>>,
        Option<&'static mut BodyPaid<'static>>,
        PaidProgramControls,
        PaidBodyControls,
        PaidBodyReceivers,
        PaidRowReceiver,
        PaidExpressionReborrows,
        ProgramObservationControls,
        BodyCompletionControls,
        BodySamplingControls,
        CallSamplingControls,
        LiteralSamplingControls,
        ProjectionSamplingControls,
        BorrowedTypeObservationCarriers,
        Result<storage::TypeStorageObservation, Vec<Diagnostic>>,
    );
    assert_eq!(
        size_of::<ProgramPaid<'_, '_>>(),
        size_of::<&mut storage::TypePlan<'_>>()
            + size_of::<&mut Allocator>()
            + size_of::<&std::cell::Cell<usize>>()
            + size_of::<&mut storage::TypedObserved>()
    );
    assert_eq!(
        size_of::<BodyPaid<'_>>(),
        size_of::<&mut storage::FunctionQuota>()
            + size_of::<&mut Allocator>()
            + size_of::<&std::cell::Cell<usize>>()
            + size_of::<&mut storage::TypedObserved>()
    );
    assert_eq!(
        size_of::<PaidBodyReceivers>(),
        size_of::<Vec<Option<Projection>>>()
            + 2 * size_of::<Vec<Vec<Option<Projection>>>>()
            + size_of::<Vec<BorrowProjection>>()
            + size_of::<Vec<ParameterTy>>()
            + size_of::<Vec<FlowSummary>>()
            + size_of::<Vec<ValueTy>>()
    );
    assert_eq!(
        size_of::<PaidRowReceiver>(),
        size_of::<Vec<Option<Projection>>>()
    );
}

#[test]
fn c3_t1_exact_semantic_iterator_factories_are_sized_without_invocation_or_heap() {
    let (layout, measured) = super::reviewer_source::integration_measured(semantic_iterator_layout);
    assert_eq!(measured, (0, 0, 0));
    assert!(layout[0] > layout[3] + layout[4] + layout[5] + layout[6]);
    assert_eq!((layout[7], layout[8], layout[9]), (0, 0, 0));
    assert_eq!(layout[2], 4 * std::mem::size_of::<[usize; 11]>());
    println!("C3_T1_SEMANTIC_ITERATOR_LAYOUT bank={} align={} witness={} window={} identifiers={} field_predicate={} start_predicate={} identifier_predicate={} sort_key={} scalar_item={} end_predicate={}",
        layout[0], layout[1], layout[2], layout[3], layout[4], layout[5], layout[6], layout[7], layout[8], layout[9], layout[10]);
}

#[test]
fn c3_t1_remaining_explicit_semantic_banks_are_measurement_only() {
    use semantic_carriers::*;
    use std::mem::{align_of, size_of};
    macro_rules! layout {
        ($($ty:ty),* $(,)?) => { $(
            println!("C3_T1_SEMANTIC_BANK_LAYOUT {} {} {}", stringify!($ty), size_of::<$ty>(), align_of::<$ty>());
        )* };
    }
    layout!(
        ProjectionSemanticCarriers,
        PredicateInvocationCarriers,
        CallSemanticCarriers,
        LiteralSemanticCarriers,
        StatementPatternCarriers,
        BodyFrameSemanticCarriers,
        InitializerSemanticCarriers,
        ExpressionSemanticCarriers
    );
    let (banks, measured) = super::reviewer_source::integration_measured(declared_bank_sizes);
    assert_eq!(measured, (0, 0, 0));
    assert!(banks.iter().all(|bytes| *bytes > 0));
    let (map_or, measured) = super::reviewer_source::integration_measured(semantic_map_or_layout);
    assert_eq!(measured, (0, 0, 0));
    assert_eq!(map_or[2], 4 * size_of::<[usize; 5]>());
    assert_eq!(map_or[3], size_of::<&[Option<FlowSummary>]>());
    assert_eq!(map_or[4], size_of::<&[Option<ValueTy>]>());
    println!("C3_T1_SEMANTIC_BANK_LAYOUT map_or={} align={} witness={} else_closure={} return_closure={}",
        map_or[0], map_or[1], map_or[2], map_or[3], map_or[4]);
}

#[test]
fn c3_t1_actual_retained_shapes_and_nonempty_frame_endpoint_use_valid_values() {
    // Private FlowSummary values stay in their owning module. These are only
    // standalone sample buffers, never a resolved/typed owner or paid context.
    let at = Span {
        file: crate::frontend::source::SourceFileId(0),
        start: 0,
        end: 1,
    };
    let mut observed = storage::TypedObserved::new();
    macro_rules! retained {
        ($kind:ident, $values:expr) => {{
            let values = $values;
            let capacity = values.capacity();
            assert!(capacity > 0);
            let (result, measured) = super::reviewer_source::integration_measured(|| {
                observed.materialized(Kind::$kind, &values, at)
            });
            result.unwrap();
            assert_eq!(measured, (0, 0, 0));
            assert_eq!(observed.materialized_vectors[Kind::$kind as usize], 1);
            assert_eq!(
                observed.materialized_capacity[Kind::$kind as usize],
                capacity
            );
        }};
    }
    retained!(Bodies, Vec::<TypedBody>::with_capacity(2));
    retained!(ExpressionProjections, vec![None::<Projection>; 3]);
    retained!(
        StatementRows,
        Vec::<Vec<Option<Projection>>>::with_capacity(4)
    );
    retained!(StatementProjections, vec![None::<Projection>; 5]);
    retained!(BorrowProjections, Vec::<BorrowProjection>::with_capacity(6));
    retained!(
        BindingFinal,
        vec![ParameterTy::Value(ValueTy::Scalar(Ty::I32)); 7]
    );
    retained!(FlowFinal, vec![FlowSummary::RETURN; 8]);
    retained!(ExpressionFinal, vec![ValueTy::Scalar(Ty::Bool); 9]);
    let before = (
        observed.materialized_vectors,
        observed.materialized_capacity,
        observed.scratch_endpoints,
        observed.scratch_endpoint_capacity,
        observed.path_vectors,
        observed.path_capacity_fields,
    );
    // Correct element widths ensure these exercise shape denial specifically.
    let unfilled = Vec::<Option<Projection>>::with_capacity(1);
    assert_eq!(
        observed
            .materialized(Kind::ExpressionProjections, &unfilled, at)
            .unwrap_err()
            .code,
        "E0500"
    );
    let filled_rows = vec![Vec::<Option<Projection>>::new()];
    assert_eq!(
        observed
            .materialized(Kind::StatementRows, &filled_rows, at)
            .unwrap_err()
            .code,
        "E0500"
    );
    let frames = vec![TypeFrame::Block {
        block: BodyBlockId(0),
        index: 0,
        flow: FlowSummary::FALLTHROUGH,
        active_loop: None,
    }];
    assert_eq!(
        observed
            .scratch_endpoint(Kind::TypeFrames, &frames, at)
            .unwrap_err()
            .code,
        "E0500"
    );
    assert_eq!(
        (
            observed.materialized_vectors,
            observed.materialized_capacity,
            observed.scratch_endpoints,
            observed.scratch_endpoint_capacity,
            observed.path_vectors,
            observed.path_capacity_fields
        ),
        before
    );
}

// Stage B retained walk only: no caller, owner fixture or source gate reaches
// this module. Its scalar equality checks cannot prove fresh source provenance.
#[allow(dead_code)]
mod typed_inventory {
    use super::*;
    use crate::frontend::declaration_index::WorkMeter;

    fn invalid(at: Span) -> Box<Diagnostic> {
        error("E0500", "invalid typed retained inventory", at)
    }
    fn sum(left: usize, right: usize, at: Span) -> Result<usize, Box<Diagnostic>> {
        left.checked_add(right)
            .ok_or_else(|| error("E0400", "typed retained inventory overflow", at))
    }
    fn projection(
        inventory: &mut storage::TypedInventory,
        value: &Projection,
        records: &[Record],
        work: &WorkMeter,
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        work.debit(1, at, "typed retained path")?;
        let length = value.path.len();
        let capacity = value.path.capacity();
        if !(1..=64).contains(&length)
            || capacity != length
            || value.path.last() != Some(&value.field)
        {
            return Err(invalid(at));
        }
        for field in &value.path {
            work.debit(1, at, "typed retained path field")?;
            let record = records.get(field.record.0).ok_or_else(|| invalid(at))?;
            let declared = record.fields.get(field.index).ok_or_else(|| invalid(at))?;
            if record.id != field.record || declared.id != *field {
                return Err(invalid(at));
            }
        }
        let vectors = sum(inventory.path_vectors, 1, at)?;
        let lengths = sum(inventory.path_length_fields, length, at)?;
        let capacities = sum(inventory.path_capacity_fields, capacity, at)?;
        inventory.path_vectors = vectors;
        inventory.path_length_fields = lengths;
        inventory.path_capacity_fields = capacities;
        Ok(())
    }
    pub(super) fn bodies(
        program: &ResolvedOwnedProgram<'_>,
        bodies: &Vec<TypedBody>,
    ) -> Result<storage::TypedInventory, Box<Diagnostic>> {
        let work = program.work();
        let at = program.index().sources().eof();
        work.debit(1, at, "typed retained inventory")?;
        if bodies.len() != program.functions().len() || bodies.capacity() != bodies.len() {
            return Err(invalid(at));
        }
        let mut inventory = storage::TypedInventory::new();
        inventory.retained(Kind::Bodies, bodies, work, at)?;
        for (ordinal, function) in program.functions().iter().enumerate() {
            work.debit(1, at, "typed retained function")?;
            let body = bodies.get(ordinal).ok_or_else(|| invalid(at))?;
            let origin = function.end;
            if body.bindings.len() != function.bindings.len()
                || body.expressions.len() != function.expressions.len()
                || body.block_flows.len() != function.blocks.len()
                || body.projections.len() != function.expressions.len()
                || body.statement_projections.len() != function.blocks.len()
            {
                return Err(invalid(origin));
            }
            inventory.retained(Kind::BindingFinal, &body.bindings, work, origin)?;
            inventory.retained(Kind::ExpressionFinal, &body.expressions, work, origin)?;
            inventory.retained(Kind::FlowFinal, &body.block_flows, work, origin)?;
            inventory.retained(Kind::ExpressionProjections, &body.projections, work, origin)?;
            inventory.retained(
                Kind::StatementRows,
                &body.statement_projections,
                work,
                origin,
            )?;
            inventory.retained(
                Kind::BorrowProjections,
                &body.borrow_projections,
                work,
                origin,
            )?;
            for slot in &body.projections {
                work.debit(1, origin, "typed retained projection slot")?;
                if let Some(value) = slot {
                    projection(&mut inventory, value, program.records(), work, origin)?;
                }
            }
            for (block, row) in body.statement_projections.iter().enumerate() {
                // The vector visit pays this row before its shape/source read.
                inventory.retained(Kind::StatementProjections, row, work, origin)?;
                let source = function.blocks.get(block).ok_or_else(|| invalid(origin))?;
                if row.len() != source.body.len() {
                    return Err(invalid(origin));
                }
                for slot in row {
                    work.debit(1, origin, "typed retained projection slot")?;
                    if let Some(value) = slot {
                        projection(&mut inventory, value, program.records(), work, origin)?;
                    }
                }
            }
            let mut previous = None;
            for entry in &body.borrow_projections {
                work.debit(1, origin, "typed retained borrow row")?;
                let key = (entry.expression.0, entry.argument);
                if let Some(previous) = previous {
                    if previous >= key {
                        return Err(invalid(origin));
                    }
                }
                let expression = function
                    .expressions
                    .get(entry.expression.0)
                    .ok_or_else(|| invalid(origin))?;
                let ExprKind::Call { args, .. } = &expression.kind else {
                    return Err(invalid(origin));
                };
                if !matches!(
                    args.get(entry.argument),
                    Some(Argument::Borrow { .. } | Argument::BorrowRange { .. })
                ) {
                    return Err(invalid(origin));
                }
                projection(
                    &mut inventory,
                    &entry.projection,
                    program.records(),
                    work,
                    origin,
                )?;
                previous = Some(key);
            }
        }
        Ok(inventory)
    }
    // Complete actual walk controls, not universal inherited helper internals.
    // The separate whole caller is in BorrowedTypeObservationCarriers, not here.
    struct PathInventoryCarriers {
        inventory: &'static mut storage::TypedInventory,
        value: &'static Projection,
        records: &'static [Record],
        work: &'static WorkMeter,
        origin: Span,
        length: usize,
        capacity: usize,
        range: std::ops::RangeInclusive<usize>,
        range_input: &'static usize,
        range_return: bool,
        last: Option<&'static FieldId>,
        expected_last: Option<&'static FieldId>,
        fields: std::slice::Iter<'static, FieldId>,
        next: Option<&'static FieldId>,
        field: &'static FieldId,
        record_option: Option<&'static Record>,
        record_return: Result<&'static Record, Box<Diagnostic>>,
        record: &'static Record,
        declared_option: Option<&'static Field>,
        declared_return: Result<&'static Field, Box<Diagnostic>>,
        declared: &'static Field,
        debit_returns: [Result<(), Box<Diagnostic>>; 2],
        sum_returns: [Result<usize, Box<Diagnostic>>; 3],
        vectors: usize,
        lengths: usize,
        capacities: usize,
        returned: Result<(), Box<Diagnostic>>,
        caller_result: Result<(), Box<Diagnostic>>,
    }
    struct BodyInventoryCarriers {
        program: &'static ResolvedOwnedProgram<'static>,
        bodies: &'static Vec<TypedBody>,
        work_return: &'static WorkMeter,
        work: &'static WorkMeter,
        source_owner: crate::frontend::declaration_index::SourceOwner<'static>,
        origin: Span,
        inventory: storage::TypedInventory,
        functions: std::iter::Enumerate<std::slice::Iter<'static, Function>>,
        function_next: Option<(usize, &'static Function)>,
        function_tuple: (usize, &'static Function),
        ordinal: usize,
        function: &'static Function,
        body_option: Option<&'static TypedBody>,
        body_return: Result<&'static TypedBody, Box<Diagnostic>>,
        body: &'static TypedBody,
        function_origin: Span,
        expression_slots: std::slice::Iter<'static, Option<Projection>>,
        expression_next: Option<&'static Option<Projection>>,
        expression_slot: &'static Option<Projection>,
        expression_projection: &'static Projection,
        rows: std::iter::Enumerate<std::slice::Iter<'static, Vec<Option<Projection>>>>,
        row_next: Option<(usize, &'static Vec<Option<Projection>>)>,
        row_tuple: (usize, &'static Vec<Option<Projection>>),
        block: usize,
        row: &'static Vec<Option<Projection>>,
        source_option: Option<&'static BodyBlock>,
        source_return: Result<&'static BodyBlock, Box<Diagnostic>>,
        source: &'static BodyBlock,
        statement_slots: std::slice::Iter<'static, Option<Projection>>,
        statement_next: Option<&'static Option<Projection>>,
        statement_slot: &'static Option<Projection>,
        statement_projection: &'static Projection,
        previous: Option<(usize, usize)>,
        entries: std::slice::Iter<'static, BorrowProjection>,
        entry_next: Option<&'static BorrowProjection>,
        entry: &'static BorrowProjection,
        key: (usize, usize),
        previous_pattern: (usize, usize),
        expression_option: Option<&'static Expr>,
        expression_return: Result<&'static Expr, Box<Diagnostic>>,
        expression: &'static Expr,
        arguments: &'static Vec<Argument>,
        argument_option: Option<&'static Argument>,
        previous_assignment: Option<(usize, usize)>,
        debit_returns: [Result<(), Box<Diagnostic>>; 5],
        returned: Result<storage::TypedInventory, Box<Diagnostic>>,
    }
    struct SumCarriers {
        left: usize,
        right: usize,
        origin: Span,
        addition: Option<usize>,
        returned: Result<usize, Box<Diagnostic>>,
    }
    pub(in crate::frontend::oir::owned::source) const fn path_carrier_bytes() -> usize {
        std::mem::size_of::<PathInventoryCarriers>()
    }
    pub(in crate::frontend::oir::owned::source) const fn bodies_carrier_bytes() -> usize {
        std::mem::size_of::<BodyInventoryCarriers>()
    }
    pub(in crate::frontend::oir::owned::source) const fn sum_carrier_bytes() -> usize {
        std::mem::size_of::<SumCarriers>()
    }
    #[test]
    fn c3_t1_retained_walk_carriers_are_measured_without_an_owner_fixture() {
        macro_rules! layout {
            ($($ty:ty),* $(,)?) => { $(
                println!("C3_T1_INVENTORY_LAYOUT {} {} {}", stringify!($ty), std::mem::size_of::<$ty>(), std::mem::align_of::<$ty>());
            )* };
        }
        layout!(PathInventoryCarriers, BodyInventoryCarriers, SumCarriers);
        assert_eq!(
            path_carrier_bytes(),
            std::mem::size_of::<PathInventoryCarriers>()
        );
        assert_eq!(
            bodies_carrier_bytes(),
            std::mem::size_of::<BodyInventoryCarriers>()
        );
        assert_eq!(sum_carrier_bytes(), std::mem::size_of::<SumCarriers>());
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::frontend::source::SourceFileId;
        use std::mem::{align_of, size_of};

        fn at() -> Span {
            Span {
                file: SourceFileId(0),
                start: 0,
                end: 1,
            }
        }
        fn id() -> FieldId {
            FieldId {
                record: RecordId(0),
                index: 0,
            }
        }
        fn records() -> [Record; 1] {
            [Record {
                is_copy: false,
                id: RecordId(0),
                name_span: at(),
                span: at(),
                end: at(),
                fields: vec![Field {
                    id: id(),
                    ty: ValueTy::Scalar(Ty::I32),
                    name_span: at(),
                    span: at(),
                }],
            }]
        }
        fn path(length: usize) -> Projection {
            let path = vec![id(); length].into_boxed_slice().into_vec();
            assert_eq!(path.len(), path.capacity());
            Projection {
                base: AccessBase::Owner(BindingId(0)),
                field: id(),
                path,
            }
        }
        fn snapshot(
            value: &storage::TypedInventory,
        ) -> ([usize; 8], [usize; 8], [usize; 8], usize, usize, usize) {
            (
                value.retained_vectors,
                value.retained_lengths,
                value.retained_capacities,
                value.path_vectors,
                value.path_length_fields,
                value.path_capacity_fields,
            )
        }
        #[test]
        fn c3_t1_retained_sparse_sample_preserves_nonzero_slack() {
            let mut rows = Vec::with_capacity(3);
            rows.push(BorrowProjection {
                expression: ExprId(0),
                argument: 0,
                projection: path(1),
            });
            assert!(rows.capacity() > rows.len());
            let mut inventory = storage::TypedInventory::new();
            inventory
                .retained(Kind::BorrowProjections, &rows, &WorkMeter::new(1), at())
                .unwrap();
            assert_eq!(inventory.retained_vectors, [0, 0, 0, 0, 1, 0, 0, 0]);
            assert_eq!(inventory.retained_lengths, [0, 0, 0, 0, 1, 0, 0, 0]);
            assert_eq!(
                inventory.retained_capacities,
                [0, 0, 0, 0, rows.capacity(), 0, 0, 0]
            );
        }
        #[test]
        fn c3_t1_retained_path_shapes_and_stored_identities_are_independent() {
            for length in [1, 64] {
                let mut inventory = storage::TypedInventory::new();
                let work = WorkMeter::new(1 + length as u64);
                let value = path(length);
                let records = records();
                // Fixtures are already allocated and work tracing stays off.
                let (result, measured) =
                    super::super::super::reviewer_source::integration_measured(|| {
                        projection(&mut inventory, &value, &records, &work, at())
                    });
                result.unwrap();
                assert_eq!(measured, (0, 0, 0));
                assert_eq!(
                    (
                        inventory.path_vectors,
                        inventory.path_length_fields,
                        inventory.path_capacity_fields
                    ),
                    (1, length, length)
                );
                assert_eq!(work.used(), 1 + length as u64);
            }
            // Each malformed ordinary value keeps unrelated prerequisites valid.
            for mutant in 0..9 {
                let mut value = path(1);
                let mut records = records();
                match mutant {
                    0 => value.path.clear(),
                    1 => value = path(65),
                    2 => {
                        value.path = Vec::with_capacity(2);
                        value.path.push(id());
                        assert!(value.path.capacity() > value.path.len());
                    }
                    3 => value.field.index = 1,
                    4 => {
                        value.path[0].record = RecordId(1);
                        value.field = value.path[0];
                    }
                    5 => {
                        value.path[0].index = 1;
                        value.field = value.path[0];
                    }
                    6 => records[0].id = RecordId(1),
                    7 => records[0].fields[0].id.record = RecordId(1),
                    _ => records[0].fields[0].id.index = 1,
                }
                let mut inventory = storage::TypedInventory::new();
                let before = snapshot(&inventory);
                let work = WorkMeter::new(100);
                assert_eq!(
                    projection(&mut inventory, &value, &records, &work, at())
                        .unwrap_err()
                        .code,
                    "E0500"
                );
                assert_eq!(snapshot(&inventory), before);
                assert_eq!(work.used(), if mutant < 4 { 1 } else { 2 });
            }
        }
        #[test]
        fn c3_t1_retained_path_work_precedes_inspection_and_counters_commit_atomically() {
            let records = records();
            let value = path(2);
            for limit in 0..3 {
                let mut inventory = storage::TypedInventory::new();
                let before = snapshot(&inventory);
                let work = WorkMeter::new(limit);
                let error = projection(&mut inventory, &value, &records, &work, at()).unwrap_err();
                assert_eq!(error.message, "declaration index work limit exceeded");
                assert_eq!(work.used(), limit);
                assert_eq!(snapshot(&inventory), before);
            }
            let mut inventory = storage::TypedInventory::new();
            for (value, records, limit) in [(path(0), &records[..], 0), (path(1), &[][..], 1)] {
                let error = projection(
                    &mut inventory,
                    &value,
                    records,
                    &WorkMeter::new(limit),
                    at(),
                )
                .unwrap_err();
                assert_eq!(error.message, "declaration index work limit exceeded");
            }
            assert_eq!(
                projection(&mut inventory, &path(1), &[], &WorkMeter::new(2), at())
                    .unwrap_err()
                    .code,
                "E0500"
            );
            for mutant in 0..3 {
                let mut inventory = storage::TypedInventory::new();
                inventory.path_vectors = if mutant == 0 { usize::MAX } else { 3 };
                inventory.path_length_fields = if mutant == 1 { usize::MAX } else { 5 };
                inventory.path_capacity_fields = if mutant == 2 { usize::MAX } else { 5 };
                let before = snapshot(&inventory);
                let work = WorkMeter::new(3);
                assert_eq!(
                    projection(&mut inventory, &value, &records, &work, at())
                        .unwrap_err()
                        .code,
                    "E0400"
                );
                assert_eq!(work.used(), 3);
                assert_eq!(snapshot(&inventory), before);
            }
            inventory.path_vectors = 3;
            inventory.path_length_fields = 5;
            inventory.path_capacity_fields = 5;
            let work = WorkMeter::new(3);
            work.enable_observation();
            projection(&mut inventory, &value, &records, &work, at()).unwrap();
            assert_eq!(
                (
                    inventory.path_vectors,
                    inventory.path_length_fields,
                    inventory.path_capacity_fields
                ),
                (4, 7, 7)
            );
            let events = work.events.borrow();
            assert_eq!(events.len(), 3);
            for (index, event) in events.iter().enumerate() {
                assert_eq!(
                    event.operation,
                    if index == 0 {
                        "typed retained path"
                    } else {
                        "typed retained path field"
                    }
                );
                assert_eq!(event.units, 1);
                assert_eq!(event.origin, at());
            }
        }

        macro_rules! roles {
            ($model:ty, $count:expr; $( $field:ident : $ty:ty ),+ $(,)?) => {{
                $(let _: for<'a> fn(&'a $model) -> &'a $ty = |model| &model.$field;)+
                let roles = [$( (std::mem::offset_of!($model, $field), size_of::<$ty>(), align_of::<$ty>()) ),+];
                assert_eq!(roles.len(), $count);
                let mut occupied = 0;
                for (i, (offset, bytes, alignment)) in roles.iter().copied().enumerate() {
                    assert_eq!(offset % alignment, 0);
                    assert!(offset + bytes <= size_of::<$model>());
                    occupied += bytes;
                    for (j, (other, width, _)) in roles.iter().copied().enumerate() {
                        if i != j && bytes != 0 && width != 0 {
                            assert!(offset + bytes <= other || other + width <= offset);
                        }
                    }
                }
                assert!(occupied <= size_of::<$model>());
                println!("C3_T1_INVENTORY_ROLES {} fields={} typed_bytes={} padding={}", stringify!($model), roles.len(), occupied, size_of::<$model>() - occupied);
            }};
        }
        #[test]
        fn c3_t1_retained_walk_role_schemas_cover_actual_transport_fields() {
            roles!(PathInventoryCarriers, 28;
                inventory: &'static mut storage::TypedInventory, value: &'static Projection,
                records: &'static [Record], work: &'static WorkMeter, origin: Span,
                length: usize, capacity: usize, range: std::ops::RangeInclusive<usize>,
                range_input: &'static usize, range_return: bool, last: Option<&'static FieldId>,
                expected_last: Option<&'static FieldId>, fields: std::slice::Iter<'static, FieldId>,
                next: Option<&'static FieldId>, field: &'static FieldId,
                record_option: Option<&'static Record>, record_return: Result<&'static Record, Box<Diagnostic>>,
                record: &'static Record, declared_option: Option<&'static Field>,
                declared_return: Result<&'static Field, Box<Diagnostic>>, declared: &'static Field,
                debit_returns: [Result<(), Box<Diagnostic>>; 2], sum_returns: [Result<usize, Box<Diagnostic>>; 3],
                vectors: usize, lengths: usize, capacities: usize,
                returned: Result<(), Box<Diagnostic>>, caller_result: Result<(), Box<Diagnostic>>);
            roles!(BodyInventoryCarriers, 46;
                program: &'static ResolvedOwnedProgram<'static>, bodies: &'static Vec<TypedBody>,
                work_return: &'static WorkMeter, work: &'static WorkMeter,
                source_owner: crate::frontend::declaration_index::SourceOwner<'static>, origin: Span,
                inventory: storage::TypedInventory, functions: std::iter::Enumerate<std::slice::Iter<'static, Function>>,
                function_next: Option<(usize, &'static Function)>, function_tuple: (usize, &'static Function),
                ordinal: usize, function: &'static Function, body_option: Option<&'static TypedBody>,
                body_return: Result<&'static TypedBody, Box<Diagnostic>>, body: &'static TypedBody,
                function_origin: Span, expression_slots: std::slice::Iter<'static, Option<Projection>>,
                expression_next: Option<&'static Option<Projection>>, expression_slot: &'static Option<Projection>,
                expression_projection: &'static Projection,
                rows: std::iter::Enumerate<std::slice::Iter<'static, Vec<Option<Projection>>>>,
                row_next: Option<(usize, &'static Vec<Option<Projection>>)>, row_tuple: (usize, &'static Vec<Option<Projection>>),
                block: usize, row: &'static Vec<Option<Projection>>, source_option: Option<&'static BodyBlock>,
                source_return: Result<&'static BodyBlock, Box<Diagnostic>>, source: &'static BodyBlock,
                statement_slots: std::slice::Iter<'static, Option<Projection>>, statement_next: Option<&'static Option<Projection>>,
                statement_slot: &'static Option<Projection>, statement_projection: &'static Projection,
                previous: Option<(usize, usize)>, entries: std::slice::Iter<'static, BorrowProjection>,
                entry_next: Option<&'static BorrowProjection>, entry: &'static BorrowProjection, key: (usize, usize),
                previous_pattern: (usize, usize), expression_option: Option<&'static Expr>,
                expression_return: Result<&'static Expr, Box<Diagnostic>>, expression: &'static Expr,
                arguments: &'static Vec<Argument>, argument_option: Option<&'static Argument>,
                previous_assignment: Option<(usize, usize)>, debit_returns: [Result<(), Box<Diagnostic>>; 5],
                returned: Result<storage::TypedInventory, Box<Diagnostic>>);
            roles!(SumCarriers, 5; left: usize, right: usize, origin: Span,
                addition: Option<usize>, returned: Result<usize, Box<Diagnostic>>);
        }
    }
    // Only the getter's existing plain-return role is used here. A later pricing
    // caller or whole observation receiver is a separately authored obligation.
}

#[test]
fn c3_t1_disconnected_observation_context_and_completion_roles_are_explicit() {
    use crate::frontend::declaration_index::{SourceOwner, WorkMeter};
    use std::mem::{align_of, size_of};
    // No context values or checker calls: complete concrete types and fields
    // alone establish these bounded model compositions.
    macro_rules! roles {
        ($model:ty, $count:expr; $( $field:ident : $ty:ty ),+ $(,)?) => {{
            $(let _: for<'a> fn(&'a $model) -> &'a $ty = |model| &model.$field;)+
            let roles = [$( (std::mem::offset_of!($model, $field), size_of::<$ty>(), align_of::<$ty>()) ),+];
            assert_eq!(roles.len(), $count);
            let mut occupied = 0;
            for (i, (offset, bytes, alignment)) in roles.iter().copied().enumerate() {
                assert_eq!(offset % alignment, 0);
                assert!(offset + bytes <= size_of::<$model>());
                occupied += bytes;
                for (j, (other, width, _)) in roles.iter().copied().enumerate() {
                    if i != j && bytes != 0 && width != 0 {
                        assert!(offset + bytes <= other || other + width <= offset);
                    }
                }
            }
            assert!(occupied <= size_of::<$model>());
            println!("C3_T1_CONTEXT_ROLES {} fields={} typed_bytes={} padding={}",
                stringify!($model), roles.len(), occupied, size_of::<$model>() - occupied);
        }};
    }
    roles!(ProgramPaid<'static, 'static>, 4;
        plan: &'static mut storage::TypePlan<'static>, allocator: &'static mut Allocator,
        projection_bytes: &'static std::cell::Cell<usize>, observed: &'static mut storage::TypedObserved);
    roles!(BodyPaid<'static>, 4;
        quota: &'static mut storage::FunctionQuota, allocator: &'static mut Allocator,
        projection_bytes: &'static std::cell::Cell<usize>, observed: &'static mut storage::TypedObserved);
    roles!(ProgramObservationControls, 8;
        bodies_reborrow: Option<&'static mut ProgramPaid<'static, 'static>>,
        bodies_selected: &'static mut ProgramPaid<'static, 'static>, bodies_source: SourceOwner<'static>,
        bodies_origin: Span, plan_selected: &'static mut ProgramPaid<'static, 'static>,
        plan_work_return: &'static WorkMeter, plan_source: SourceOwner<'static>, plan_origin: Span);
    roles!(BodyCompletionControls, 3;
        body_result: Result<TypedBody, Box<Diagnostic>>, body_succeeded: bool,
        quota_work_return: &'static WorkMeter);
    roles!(BodySamplingControls, 3;
        reborrows: [Option<&'static mut BodyPaid<'static>>; 9],
        selected: [&'static mut BodyPaid<'static>; 10],
        final_expression_reborrow: Option<&'static mut BodyPaid<'static>>);
    roles!(CallSamplingControls, 2;
        materialized_reborrow: Option<&'static mut BodyPaid<'static>>,
        selected: [&'static mut BodyPaid<'static>; 2]);
    roles!(LiteralSamplingControls, 2;
        materialized_reborrow: Option<&'static mut BodyPaid<'static>>,
        selected: [&'static mut BodyPaid<'static>; 2]);
    roles!(ProjectionSamplingControls, 2;
        reborrow: Option<&'static mut BodyPaid<'static>>,
        selected: &'static mut BodyPaid<'static>);
    assert_eq!(
        body_sampling_control_bytes(),
        size_of::<BodySamplingControls>()
    );
    assert_eq!(
        call_sampling_control_bytes(),
        size_of::<CallSamplingControls>()
    );
    assert_eq!(
        literal_sampling_control_bytes(),
        size_of::<LiteralSamplingControls>()
    );
    assert_eq!(
        projection_sampling_control_bytes(),
        size_of::<ProjectionSamplingControls>()
    );
    roles!(BorrowedTypeObservationCarriers, 29;
        program: &'static ResolvedOwnedProgram<'static>, source: &'static super::hir_budget::HirPlan,
        allocator: &'static mut Allocator, work_return: &'static WorkMeter, work: &'static WorkMeter,
        sources: SourceOwner<'static>, origin: Span, admission_return: SourceAdmission,
        admission_mismatch: bool, initial_cell: usize, seed_mismatch: bool, attempts_before: usize,
        records_return: &'static [Record], signatures_return: &'static [Signature], functions_return: &'static [Function],
        observed: storage::TypedObserved, context: ProgramPaid<'static, 'static>,
        context_borrow: &'static mut ProgramPaid<'static, 'static>,
        context_option: Option<&'static mut ProgramPaid<'static, 'static>>,
        inventory_bodies_borrow: &'static Vec<TypedBody>,
        inventory: storage::TypedInventory, observed_borrow: &'static storage::TypedObserved,
        inventory_borrow: &'static storage::TypedInventory, attempts_after: usize,
        delta_option: Option<usize>, delta: usize,
        observation_pattern: storage::TypeStorageObservation, typed_observation: storage::TypeStorageObservation,
        returned: Result<storage::TypeStorageObservation, Vec<Diagnostic>>);
    assert_eq!(
        borrowed_type_observation_carrier_bytes(),
        size_of::<BorrowedTypeObservationCarriers>()
    );
    assert_eq!(
        borrowed_type_observation_return_bytes(),
        size_of::<Result<storage::TypeStorageObservation, Vec<Diagnostic>>>()
    );
    let _: for<'a> fn(&'a PaidBodyControls) -> &'a Result<TypedBody, Box<Diagnostic>> =
        |model| &model.checked;
    let _: for<'a> fn(&'a PaidBodyControls) -> &'a BodyPaid<'static> = |model| &model.constructed;
    assert_eq!(
        program_observation_control_bytes(),
        size_of::<ProgramObservationControls>()
    );
    assert_eq!(
        body_completion_control_bytes(),
        size_of::<BodyCompletionControls>()
    );
    assert_eq!(
        observed_program_context_bytes(),
        size_of::<ProgramPaid<'static, 'static>>()
    );
    assert_eq!(
        observed_body_context_bytes(),
        size_of::<BodyPaid<'static>>()
    );
}

#[cfg(test)]
#[path = "enum_type_tests.rs"]
mod enum_type_tests;

// New named continuation controls only. The fresh source model pays the owned
// input; existing T0/BorrowedTypeObservation banks pay preparation, buffers,
// inventory/reconciliation and the one primary complete TypedOwnedProgram.
#[allow(dead_code)]
struct EnumPipelineTypeCarriers {
    requests: [super::resolve::EnumPipelineRequest; 2],
    enum_count: usize,
    enum_empty: bool,
    typed_borrow: &'static TypedOwnedProgram<'static>,
    pipeline_return: Result<super::program::EnumPipelineProgramOutput, Vec<Diagnostic>>,
    pipeline: super::program::EnumPipelineProgramOutput,
    constructed: EnumPipelineTypedOutput,
    returned: Result<EnumPipelineTypedOutput, Vec<Diagnostic>>,
}
pub(super) const fn enum_pipeline_type_carrier_bytes() -> usize {
    std::mem::size_of::<EnumPipelineTypeCarriers>()
}

// The ordinary complete TypedOwnedProgram bank pays its construction once.
// This adds the new owned callee input and complete typed-owner return; neither
// is paid by an unrelated private artifact result merely because it is larger.
#[allow(dead_code)]
struct ProductionTypeCarriers {
    owned_argument: ResolvedOwnedProgram<'static>,
    checkpoint: usize,
    checkpoint_mismatch: bool,
    enum_count: usize,
    enum_empty: bool,
    returned: Result<TypedOwnedProgram<'static>, Vec<Diagnostic>>,
    // The checked production/private wrappers transfer this second owned
    // argument to the shared paid body and retain its complete return carrier.
    dispatch_argument: ResolvedOwnedProgram<'static>,
    dispatch_inputs: (
        &'static super::hir_budget::HirPlan,
        &'static mut Allocator,
        usize,
    ),
    dispatch_return: Result<TypedOwnedProgram<'static>, Vec<Diagnostic>>,
    provenance_return: Result<(), Box<Diagnostic>>,
    provenance_normalized: Result<(), Vec<Diagnostic>>,
    admission_guard: super::resolve::PaidSourceAdmissionCarriers,
}

#[allow(dead_code)]
struct OwnedVectorFormatterCarriers {
    program: &'static ResolvedOwnedProgram<'static>,
    admission: SourceAdmission,
    index: &'static crate::frontend::declaration_index::DeclarationIndex<'static>,
    origin: bool,
    record: RecordId,
    enumeration: EnumId,
    enum_template: Result<EnumId, Box<Diagnostic>>,
    span: Span,
    prepared:
        Result<crate::frontend::declaration_index::PreparedTypeName<'static>, Box<Diagnostic>>,
    returned: Result<TypeName<'static>, Box<Diagnostic>>,
}
pub(super) const fn owned_vector_formatter_carrier_bytes() -> usize {
    std::mem::size_of::<OwnedVectorFormatterCarriers>()
}
pub(super) const fn production_type_carrier_bytes() -> usize {
    std::mem::size_of::<ProductionTypeCarriers>()
}

#[test]
fn bounded_enum_production_type_envelopes_are_separate_and_observers_stay_closed() {
    use std::mem::{align_of, size_of};
    let _: for<'a> fn(&'a ProductionTypeCarriers) -> &'a ResolvedOwnedProgram<'static> =
        |model| &model.owned_argument;
    let _: for<'a> fn(
        &'a ProductionTypeCarriers,
    ) -> &'a Result<TypedOwnedProgram<'static>, Vec<Diagnostic>> = |model| &model.returned;
    assert!(
        production_type_carrier_bytes()
            >= size_of::<ResolvedOwnedProgram<'static>>()
                + size_of::<Result<TypedOwnedProgram<'static>, Vec<Diagnostic>>>()
    );
    assert!(!SourceAdmission::ObserveEnumTypes.allows_lowering());
    assert!(!SourceAdmission::EnumPipeline.executable());
    println!(
        "ENUM_PRODUCTION_TYPE_LAYOUT source={} type={} resolved={}/{} typed={}/{} typed_return={}",
        super::resolve::production_source_carrier_bytes(),
        production_type_carrier_bytes(),
        size_of::<ResolvedOwnedProgram<'static>>(),
        align_of::<ResolvedOwnedProgram<'static>>(),
        size_of::<TypedOwnedProgram<'static>>(),
        align_of::<TypedOwnedProgram<'static>>(),
        size_of::<Result<TypedOwnedProgram<'static>, Vec<Diagnostic>>>()
    );
}

#[cfg(test)]
mod conversion_capacity_tests {
    use super::*;
    use crate::frontend::{lexer, parser, source::SourceMap};
    #[test]
    fn owned_u8_capacity_overlay_reads_observable_spare_rows() {
        let mut sources = SourceMap::new();
        let file = sources.add(
            "u8-spare-capacity.ox".into(),
            "struct R{} fn main()->i32{let x=1;let b=x.to_u8_checked();return b.to_i32();}".into(),
        );
        let source = sources.get(file);
        let ast = parser::parse_with_mode(
            source,
            lexer::lex(source).unwrap(),
            parser::SourceMode::OwnedCandidate,
        )
        .unwrap();
        let mut typed =
            check(super::super::resolve::resolve_in_map(source, &ast, &sources).unwrap()).unwrap();
        let before = typed.conversion_capacity_excess().unwrap();
        let old = typed.bodies[0].expressions.capacity();
        typed.bodies[0].expressions.reserve_exact(old + 257);
        let new = typed.bodies[0].expressions.capacity();
        let after = typed.conversion_capacity_excess().unwrap();
        assert_eq!(after - before, (new - old) * std::mem::size_of::<ValueTy>());
        let plan = super::super::hir_budget::preflight_conversion_hir(typed.index(), typed.work())
            .unwrap();
        assert_eq!(
            typed.conversion_association_storage_bytes().unwrap(),
            plan.total + typed.program.type_storage_cell().get() + after
        );
        println!("RFC0030 ordinary live capacity before={before} after={after} actual_extra_slots={} element_width={}",new-old,std::mem::size_of::<ValueTy>());
    }
}
