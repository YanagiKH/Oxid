use super::*;
use std::mem::size_of;
#[derive(Clone, Copy)]
pub(super) struct Limits {
    pub owners: usize,
    pub events: usize,
    pub work: usize,
    pub scratch: usize,
    pub metadata: usize,
}
impl Limits {
    pub const DEFAULT: Self = Self {
        owners: MAX_LOCALS,
        events: MAX_ASSIGNMENTS,
        work: 100_000_000,
        scratch: 32 * 1024 * 1024,
        metadata: 32 * 1024 * 1024,
    };
    // Only authenticated source programs can distribute events over files.
    // An unassociated raw program is still clamped to DEFAULT in preflight.
    pub const SOURCE: Self = Self {
        events: 2 * MAX_ASSIGNMENTS,
        ..Self::DEFAULT
    };
    fn bounded(self) -> Self {
        let d = Self::DEFAULT;
        Self {
            owners: self.owners.min(d.owners),
            events: self.events.min(d.events),
            work: self.work.min(d.work),
            scratch: self.scratch.min(d.scratch),
            metadata: self.metadata.min(d.metadata),
        }
    }
}
pub(super) fn add(a: usize, b: usize) -> Result<usize, OwnedFailure> {
    a.checked_add(b)
        .ok_or_else(|| OwnedFailure::resource("count overflow"))
}
pub(super) fn mul(a: usize, b: usize) -> Result<usize, OwnedFailure> {
    a.checked_mul(b)
        .ok_or_else(|| OwnedFailure::resource("count overflow"))
}
fn cap(value: usize, limit: usize, name: &'static str) -> Result<usize, OwnedFailure> {
    if value > limit {
        Err(OwnedFailure::resource(name))
    } else {
        Ok(value)
    }
}
pub(super) fn reserve<T>(count: usize) -> Result<Vec<T>, OwnedFailure> {
    #[cfg(test)]
    allocation_test_point()?;
    let mut v = Vec::new();
    v.try_reserve_exact(count)
        .map_err(|_| OwnedFailure::resource("allocation"))?;
    Ok(v)
}
pub(super) fn filled<T: Clone>(count: usize, value: T) -> Result<Vec<T>, OwnedFailure> {
    let mut v = reserve(count)?;
    v.resize(count, value);
    Ok(v)
}
pub(super) fn active(f: &RawOwnedFunction) -> bool {
    !f.owners.is_empty()
        || !f.references.is_empty()
        || !f.calls.is_empty()
        || !f.loans.is_empty()
        || !f.matches.is_empty()
        || f.blocks.iter().any(|b| {
            b.statements
                .iter()
                .any(|s| !matches!(s.kind, OwnedInstruction::Scalar(_)))
                || matches!(
                    b.terminator.as_ref().map(|e| &e.kind),
                    Some(
                        OwnedTerminatorKind::ReturnOwned(_)
                            | OwnedTerminatorKind::Invoke { .. }
                            | OwnedTerminatorKind::MatchDispatch { .. }
                    )
                )
        })
}
/// Plain unprivileged inventory. Producers and raw verification derive these
/// independently; using this arithmetic does not validate or seal a program.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct FunctionCounts {
    pub locals: usize,
    pub places: usize,
    pub owners: usize,
    pub references: usize,
    pub parameters: usize,
    pub calls: usize,
    pub loans: usize,
    pub matches: usize,
    pub match_arms: usize,
    pub max_match_arms: usize,
    pub blocks: usize,
    pub edges: usize,
    pub statements: usize,
    pub merges: usize,
    pub descriptor_arguments: usize,
    pub preparations: usize,
    pub constructed_fields: usize,
    pub constructed_elements: usize,
    pub composite_fields: usize,
    pub projection_fields: usize,
    pub diagnostic_origins: usize,
    pub max_constructor_fields: usize,
    pub ownership_active: bool,
    pub moves_fields: bool,
    pub destructured_fields: u32,
    // Only the bounded ancestry multiplier is retained, not a second exact
    // declaration count. Every descriptor is still independently inventoried.
    pub local_loan_depth_bound: u8,
    pub projected_local_loans: bool,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct ProgramCounts {
    functions: usize,
    slots: usize,
    blocks: usize,
    statements: usize,
    usage: OwnershipUsage,
    // Source admission has already established file identities. An untrusted
    // raw program has no file authority and retains the original single budget.
    modules: Option<[[u32; 3]; crate::frontend::project::MAX_MODULES]>,
}
impl ProgramCounts {
    pub(super) fn for_source() -> Self {
        Self {
            modules: Some([[0; 3]; crate::frontend::project::MAX_MODULES]),
            ..Self::default()
        }
    }

    fn slot_limit(&self) -> usize {
        if self.modules.is_some() {
            2 * MAX_LOCALS
        } else {
            MAX_LOCALS
        }
    }

    fn statement_limit(&self) -> usize {
        if self.modules.is_some() {
            2 * MAX_ASSIGNMENTS
        } else {
            MAX_ASSIGNMENTS
        }
    }

    fn charge_module(
        &mut self,
        file: usize,
        slots: usize,
        statements: usize,
    ) -> Result<(), OwnedFailure> {
        if let Some(modules) = &mut self.modules {
            let [used_slots, used_statements, _] = modules
                .get_mut(file)
                .ok_or_else(|| OwnedFailure::resource("modules"))?;
            const _: () =
                assert!(MAX_LOCALS <= u32::MAX as usize && MAX_ASSIGNMENTS <= u32::MAX as usize);
            *used_slots = cap(add(*used_slots as usize, slots)?, MAX_LOCALS, "locals")? as u32;
            *used_statements = cap(
                add(*used_statements as usize, statements)?,
                MAX_ASSIGNMENTS,
                "assignments",
            )? as u32;
        }
        Ok(())
    }

    fn charge_events(
        &mut self,
        file: usize,
        events: usize,
        limit: usize,
    ) -> Result<(), OwnedFailure> {
        const NAME: &str = "expanded ownership events";
        let total = cap(
            add(self.usage.expanded_events, events)?,
            self.statement_limit().min(limit),
            NAME,
        )?;
        if let Some(modules) = &mut self.modules {
            let [_, _, used] = modules
                .get_mut(file)
                .ok_or_else(|| OwnedFailure::resource("modules"))?;
            *used = cap(add(*used as usize, events)?, MAX_ASSIGNMENTS, NAME)? as u32;
        }
        self.usage.expanded_events = total;
        Ok(())
    }

    pub(super) fn usage(&self) -> OwnershipUsage {
        self.usage
    }
}
/// Fixed descriptor inventory, shared arithmetic only. Each producer supplies
/// its independently established origin; this does not check a descriptor.
pub(super) fn account_builtin_descriptors(
    origin: BuiltinOrigins,
    limits: Limits,
    program: &mut ProgramCounts,
) -> Result<(), OwnedFailure> {
    // Shared absent-family selectors precede the conditional descriptor banks.
    program.usage.metadata_bytes = cap(
        add(
            program.usage.metadata_bytes,
            add(
                crate::frontend::builtin_catalog::termination::shared_selector_bytes(),
                super::termination_queries::raw_bytes(),
            )?,
        )?,
        limits.bounded().metadata,
        "ownership metadata",
    )?;
    if origin.has_extensions() {
        program.usage.metadata_bytes = cap(
            add(
                program.usage.metadata_bytes,
                crate::frontend::builtin_catalog::experimental::compiler_carrier_bytes(),
            )?,
            limits.bounded().metadata,
            "ownership metadata",
        )?;
    }
    if !origin.process().is_empty() {
        program.usage.metadata_bytes = cap(
            add(
                program.usage.metadata_bytes,
                crate::frontend::builtin_catalog::termination::compiler_carrier_bytes(),
            )?,
            limits.bounded().metadata,
            "ownership metadata",
        )?;
    }
    program.usage.work = cap(
        add(program.usage.work, builtins::descriptor_visits(origin))?,
        limits.bounded().work,
        "ownership work",
    )?;
    Ok(())
}
/// The raw carrier header is already charged by account_enum_declarations.
/// Each producer establishes its own concrete keys; no descriptors are inferred.
pub(super) fn account_vector_descriptors(
    keys: &[crate::frontend::builtin_catalog::vector::Function],
    records: usize,
    limits: Limits,
    program: &mut ProgramCounts,
) -> Result<(), OwnedFailure> {
    let limits = limits.bounded();
    program.usage.metadata_bytes = cap(
        add(
            program.usage.metadata_bytes,
            add(
                mul(
                    keys.len(),
                    size_of::<crate::frontend::builtin_catalog::vector::Function>(),
                )?,
                if keys.is_empty() {
                    0
                } else {
                    super::vector_descriptors::carrier_bytes()
                },
            )?,
        )?,
        limits.metadata,
        "ownership metadata",
    )?;
    program.usage.work = cap(
        add(
            program.usage.work,
            builtins::vector_descriptor_visits(keys, records)?,
        )?,
        limits.work,
        "ownership work",
    )?;
    Ok(())
}
/// Additional raw declaration storage, independently inventoried from actual
/// nested lengths. The enum vector header is retained even for old programs.
/// Checked enum tables (including their headers) have their own 8 MiB gate.
pub(super) fn account_enum_declarations(
    enums: EnumUsage,
    limits: Limits,
    program: &mut ProgramCounts,
) -> Result<(), OwnedFailure> {
    let limits = limits.bounded();
    let events = add(enums.enums, enums.variants)?;
    let bytes = add(
        add(
            size_of::<Vec<RawEnumDecl>>(),
            // Charge complete padded header growth beyond the three existing
            // Vec headers. Source raw-byte admission counts the full carrier.
            size_of::<RawOwnedProgram>() - 3 * size_of::<Vec<()>>(),
        )?,
        add(
            mul(enums.enums, size_of::<RawEnumDecl>())?,
            mul(enums.variants, size_of::<RawVariantDecl>())?,
        )?,
    )?;
    // Check shared declarations against every file's ceiling, but charge
    // them only once in the program total. Both inventories visit them first.
    program.usage.expanded_events = cap(
        add(program.usage.expanded_events, events)?,
        limits.events,
        "expanded ownership events",
    )?;
    if let Some(modules) = &mut program.modules {
        for [_, _, used] in modules {
            *used = cap(
                add(*used as usize, events)?,
                MAX_ASSIGNMENTS,
                "expanded ownership events",
            )? as u32;
        }
    }
    program.usage.metadata_bytes = cap(
        add(program.usage.metadata_bytes, bytes)?,
        limits.metadata,
        "ownership metadata",
    )?;
    program.usage.work = cap(
        add(program.usage.work, mul(4, events)?)?,
        limits.work,
        "ownership work",
    )?;
    Ok(())
}

/// Shared checked counts only: no ownership state, witness, or allocations.
pub(super) fn account_function(
    c: FunctionCounts,
    limits: Limits,
    program: &mut ProgramCounts,
) -> Result<(), OwnedFailure> {
    account_module_function(c, limits, program, 0)
}

pub(super) fn account_module_function(
    c: FunctionCounts,
    limits: Limits,
    program: &mut ProgramCounts,
    file: usize,
) -> Result<(), OwnedFailure> {
    let event_limit = limits.events;
    let limits = limits.bounded();
    program.functions = cap(add(program.functions, 1)?, MAX_BLOCKS, "functions")?;
    let slots = add(add(c.locals, c.places)?, c.owners)?;
    program.slots = cap(add(program.slots, slots)?, program.slot_limit(), "locals")?;
    program.blocks = cap(add(program.blocks, c.blocks)?, MAX_BLOCKS, "blocks")?;
    cap(
        c.parameters,
        super::super::super::parser::MAX_PARAMS,
        "parameters",
    )?;
    let s = add(c.statements, c.merges)?;
    program.statements = cap(
        add(program.statements, s)?,
        program.statement_limit(),
        "assignments",
    )?;
    program.charge_module(file, slots, s)?;
    // The new vector header is retained even by scalar-only old functions.
    let match_metadata = add(
        size_of::<Vec<MatchDecl>>(),
        add(
            mul(c.matches, size_of::<MatchDecl>())?,
            mul(c.match_arms, size_of::<MatchArm>())?,
        )?,
    )?;
    program.usage.metadata_bytes = cap(
        add(program.usage.metadata_bytes, match_metadata)?,
        limits.metadata,
        "ownership metadata",
    )?;
    cap(c.max_match_arms, 256, "match arms")?;
    let ownership_active = c.ownership_active || c.matches != 0 || c.match_arms != 0;
    if !ownership_active && c.diagnostic_origins == 0 {
        return Ok(());
    }
    let mut work = mul(if ownership_active { 4 } else { 2 }, c.diagnostic_origins)?;
    let mut metadata = mul(
        add(c.statements, c.blocks)?,
        size_of::<Option<DiagnosticOrigins>>(),
    )?;
    if ownership_active {
        let a = add(c.descriptor_arguments, c.preparations)?;
        let composition = add(
            add(c.composite_fields, c.projection_fields)?,
            c.destructured_fields as usize,
        )?;
        program.usage.owners = cap(
            add(program.usage.owners, c.owners)?,
            limits.owners,
            "owners",
        )?;
        let events = add(
            add(add(s, a)?, c.constructed_fields)?,
            add(
                add(c.constructed_elements, composition)?,
                add(c.matches, c.match_arms)?,
            )?,
        )?;
        program.charge_events(file, events, event_limit)?;
        let mut n = 1;
        for count in [
            mul(2, c.blocks)?,
            c.edges,
            s,
            a,
            c.constructed_fields,
            c.constructed_elements,
            composition,
            c.matches,
            mul(3, c.match_arms)?,
            c.owners,
            c.loans,
            c.calls,
            c.parameters,
            c.references,
            c.locals,
            c.places,
        ] {
            n = add(n, count)?;
        }
        let multiplier = add(add(add(mul(4, c.owners)?, c.loans)?, c.calls)?, 32)?;
        work = add(work, mul(multiplier, n)?)?;
        if c.moves_fields {
            // Every move has a unique destination. Its missing-field walk
            // visits the suffix of one block and every reachable block at
            // most once. Charge statements, successors and complete paths.
            work = add(work, mul(mul(4, c.owners)?, n)?)?;
        }
        if c.local_loan_depth_bound != 0 {
            // Each local authority chain is bounded before flow. Pay for both
            // root comparisons and parent-use checks in every loan walk.
            let ancestry = usize::from(c.local_loan_depth_bound).min(MAX_LOCAL_REFERENCE_DEPTH);
            work = add(work, mul(mul(mul(8, c.loans)?, ancestry)?, n)?)?;
        }
        if c.projected_local_loans {
            // A local reference can contribute its path to every descendant
            // use. Each comparison follows at most one nominal containment chain.
            work = add(work, mul(mul(c.loans, n)?, MAX_CONTAINMENT_DEPTH)?)?;
        }
        // Retained acquisition sites are included here once. Their lifetime
        // extends through flow; no duplicate loan-origin vector is allocated.
        for (count, size) in [
            (c.owners, size_of::<shape::OwnerSites>()),
            (c.calls, size_of::<shape::CallSites>()),
            (c.descriptor_arguments, size_of::<Option<shape::Site>>()),
            (c.loans, size_of::<Option<shape::Site>>()),
            (c.calls, 2 * size_of::<usize>() + size_of::<(usize, bool)>()),
            (c.parameters, size_of::<ParameterBinding>()),
            (c.references, size_of::<ReferenceDecl>()),
            (c.loans, size_of::<LoanDecl>()),
            (c.constructed_fields, size_of::<(FieldId, Operand)>()),
            (c.constructed_elements, size_of::<Operand>()),
            (c.composite_fields, size_of::<(FieldId, FieldInitializer)>()),
            (
                c.destructured_fields as usize,
                size_of::<(FieldId, OwnerPlaceId)>(),
            ),
            (c.projection_fields, size_of::<FieldId>()),
        ] {
            metadata = add(metadata, mul(count, size)?)?;
        }
    }
    program.usage.work = cap(
        add(program.usage.work, work)?,
        limits.work,
        "ownership work",
    )?;
    program.usage.metadata_bytes = cap(
        add(program.usage.metadata_bytes, metadata)?,
        limits.metadata,
        "ownership metadata",
    )?;
    if ownership_active {
        // Availability queue is dropped before reverse-path reconstruction.
        let mut availability = mul(c.blocks, 1 + 4 * size_of::<usize>())?;
        if c.projected_local_loans {
            availability = add(availability, flow::projected_region_scratch_bytes())?;
        }
        let reconstruction = add(
            mul(2, c.blocks)?,
            mul(
                add(add(mul(2, c.blocks)?, 1)?, c.edges)?,
                size_of::<usize>(),
            )?,
        )?;
        let match_scratch = if c.matches == 0 {
            0
        } else {
            add(
                mul(c.blocks, size_of::<shape::MatchBlockRole>())?,
                c.max_match_arms,
            )?
        };
        let scratch = availability
            .max(reconstruction)
            .max(c.max_constructor_fields.min(1024))
            .max(match_scratch);
        program.usage.scratch_bytes = cap(
            program.usage.scratch_bytes.max(scratch),
            limits.scratch,
            "ownership scratch",
        )?;
    }
    Ok(())
}
/// Preflight actual raw nested lengths before validation or analysis allocation.
/// Work units are inventory/statement/block/edge visits, not CPU instructions.
pub(super) fn preflight(
    raw: &RawOwnedProgram,
    limits: Limits,
) -> Result<OwnershipUsage, OwnedFailure> {
    preflight_counts(raw, limits, ProgramCounts::default())
}

pub(super) fn preflight_source(
    raw: &RawOwnedProgram,
    limits: Limits,
) -> Result<OwnershipUsage, OwnedFailure> {
    preflight_counts(raw, limits, ProgramCounts::for_source())
}

fn preflight_counts(
    raw: &RawOwnedProgram,
    limits: Limits,
    mut program: ProgramCounts,
) -> Result<OwnershipUsage, OwnedFailure> {
    cap(raw.functions.len(), MAX_BLOCKS, "functions")?;
    let records = admit_declaration_counts(raw.records.iter().map(|record| record.fields.len()))?;
    let enums = admit_enum_counts(
        raw.enums
            .iter()
            .map(|enumeration| enumeration.variants.len()),
        records,
    )
    .map_err(DeclarationError::from)?;
    account_enum_declarations(enums, limits, &mut program)?;
    account_builtin_descriptors(raw.builtins, limits, &mut program)?;
    account_vector_descriptors(
        &raw.vector_functions,
        raw.records.len(),
        limits,
        &mut program,
    )?;
    // Account allocator over-allocation as retained storage too.
    program.usage.metadata_bytes = cap(
        add(
            program.usage.metadata_bytes,
            mul(
                raw.vector_functions.capacity() - raw.vector_functions.len(),
                size_of::<crate::frontend::builtin_catalog::vector::Function>(),
            )?,
        )?,
        limits.bounded().metadata,
        "ownership metadata",
    )?;
    for f in &raw.functions {
        // Preserve the original early general-cap ordering before nested scans.
        cap(
            add(
                program.slots,
                add(add(f.locals.len(), f.places.len())?, f.owners.len())?,
            )?,
            program.slot_limit(),
            "locals",
        )?;
        cap(add(program.blocks, f.blocks.len())?, MAX_BLOCKS, "blocks")?;
        cap(
            f.parameters.len(),
            super::super::super::parser::MAX_PARAMS,
            "parameters",
        )?;
        let mut c = FunctionCounts {
            locals: f.locals.len(),
            places: f.places.len(),
            owners: f.owners.len(),
            references: f.references.len(),
            parameters: f.parameters.len(),
            calls: f.calls.len(),
            loans: f.loans.len(),
            matches: f.matches.len(),
            blocks: f.blocks.len(),
            ownership_active: !f.owners.is_empty()
                || !f.references.is_empty()
                || !f.calls.is_empty()
                || !f.loans.is_empty()
                || !f.matches.is_empty(),
            ..FunctionCounts::default()
        };
        cap(
            f.matches.len(),
            limits.bounded().events,
            "expanded ownership events",
        )?;
        for descriptor in &f.matches {
            cap(descriptor.arms.len(), 256, "match arms")?;
            c.match_arms = add(c.match_arms, descriptor.arms.len())?;
            c.max_match_arms = c.max_match_arms.max(descriptor.arms.len());
        }
        for loan in &f.loans {
            if loan.region == LoanRegion::Local {
                c.local_loan_depth_bound = c
                    .local_loan_depth_bound
                    .saturating_add(1)
                    .min(MAX_LOCAL_REFERENCE_DEPTH as u8);
                c.projected_local_loans |= !loan.projection.is_empty();
            }
            cap(
                loan.projection.len(),
                MAX_CONTAINMENT_DEPTH,
                "loan projection depth",
            )?;
            c.projection_fields = add(c.projection_fields, loan.projection.len())?;
        }
        for call in &f.calls {
            cap(
                call.arguments.len(),
                super::super::super::parser::MAX_PARAMS,
                "call arguments",
            )?;
            c.descriptor_arguments = add(c.descriptor_arguments, call.arguments.len())?;
        }
        for b in &f.blocks {
            c.statements = add(c.statements, b.statements.len())?;
            c.merges = add(c.merges, usize::from(b.merge.is_some()))?;
            if let Some(end) = &b.terminator {
                c.diagnostic_origins = add(
                    c.diagnostic_origins,
                    usize::from(end.diagnostic_origins.is_some()),
                )?;
                c.edges = add(
                    c.edges,
                    match end.kind {
                        OwnedTerminatorKind::Branch { .. } => 2,
                        OwnedTerminatorKind::MatchDispatch { match_id, arm } => {
                            // Read only actual carrier lengths; malformed IDs
                            // are rejected later by authoritative shape proof.
                            1 + usize::from(arm.checked_add(1).is_some_and(|next| {
                                f.matches
                                    .get(match_id.0)
                                    .is_some_and(|m| next < m.arms.len())
                            }))
                        }
                        OwnedTerminatorKind::Goto(_) | OwnedTerminatorKind::Invoke { .. } => 1,
                        _ => 0,
                    },
                )?;
                c.ownership_active |= matches!(
                    end.kind,
                    OwnedTerminatorKind::Invoke { .. }
                        | OwnedTerminatorKind::ReturnOwned(_)
                        | OwnedTerminatorKind::MatchDispatch { .. }
                );
            }
            for i in &b.statements {
                c.diagnostic_origins = add(
                    c.diagnostic_origins,
                    usize::from(i.diagnostic_origins.is_some()),
                )?;
                c.ownership_active |= !matches!(i.kind, OwnedInstruction::Scalar(_));
                c.moves_fields |= matches!(i.kind, OwnedInstruction::MoveFieldInitialize { .. });
                match &i.kind {
                    OwnedInstruction::Construct { fields, .. } => {
                        c.constructed_fields = add(c.constructed_fields, fields.len())?;
                        c.max_constructor_fields = c.max_constructor_fields.max(fields.len());
                    }
                    OwnedInstruction::DestructureRecord { fields, .. } => {
                        cap(fields.len(), 1024, "record pattern owned fields")?;
                        c.destructured_fields =
                            u32::try_from(add(c.destructured_fields as usize, fields.len())?)
                                .map_err(|_| OwnedFailure::resource("record pattern fields"))?;
                    }
                    OwnedInstruction::ConstructComposite { fields, .. } => {
                        cap(fields.len(), 1024, "composite constructor fields")?;
                        c.composite_fields = add(c.composite_fields, fields.len())?;
                        c.max_constructor_fields = c.max_constructor_fields.max(fields.len());
                    }
                    OwnedInstruction::CopyFieldInitialize { path, .. }
                    | OwnedInstruction::CopyFieldWrite { path, .. }
                    | OwnedInstruction::ReplaceField { path, .. }
                    | OwnedInstruction::MoveFieldInitialize { path, .. }
                    | OwnedInstruction::CopyIndexInitialize { path, .. }
                    | OwnedInstruction::CopyIndexWrite { path, .. }
                    | OwnedInstruction::ReadProjection { path, .. }
                    | OwnedInstruction::WriteProjection { path, .. }
                    | OwnedInstruction::ProjectionLength { path, .. } => {
                        cap(path.len(), MAX_CONTAINMENT_DEPTH, "record projection depth")?;
                        c.projection_fields = add(c.projection_fields, path.len())?;
                    }
                    OwnedInstruction::ConstructArray { elements, .. } => {
                        // Inspect only the caller-owned vector length here. The
                        // envelope precedes every element/span/type/CFG walk.
                        cap(elements.len(), 1024, "array constructor elements")?;
                        c.constructed_elements = add(c.constructed_elements, elements.len())?;
                    }
                    OwnedInstruction::PrepareScalar { .. }
                    | OwnedInstruction::PrepareOwned { .. }
                    | OwnedInstruction::PrepareBorrow { .. }
                    | OwnedInstruction::PrepareBorrowRange { .. } => {
                        c.preparations = add(c.preparations, 1)?
                    }
                    _ => {}
                }
            }
        }
        account_module_function(c, limits, &mut program, f.span.file.0)?;
    }
    Ok(program.usage())
}
#[derive(Default)]
pub(super) struct Meter {
    pub visits: usize,
    pub ceiling: usize,
}
impl Meter {
    pub fn visit(&mut self) -> Result<(), OwnedFailure> {
        self.visits = add(self.visits, 1)?;
        if self.visits > self.ceiling {
            Err(OwnedFailure::resource("ownership work ledger"))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
thread_local! { static ALLOCATION_FAILURE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
fn allocation_test_point() -> Result<(), OwnedFailure> {
    ALLOCATION_FAILURE.with(|point| match point.get() {
        Some(0) => Err(OwnedFailure::resource("injected allocation failure")),
        Some(n) => {
            point.set(Some(n - 1));
            Ok(())
        }
        None => Ok(()),
    })
}
#[cfg(test)]
pub(super) fn fail_allocation_after<T>(count: usize, operation: impl FnOnce() -> T) -> T {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            ALLOCATION_FAILURE.with(|p| p.set(None));
        }
    }
    ALLOCATION_FAILURE.with(|p| p.set(Some(count)));
    let _reset = Reset;
    operation()
}

#[cfg(test)]
mod module_tests {
    use super::*;

    #[test]
    fn authenticated_bodies_have_separate_slot_budgets_and_shared_ownership_limits() {
        let full = FunctionCounts {
            locals: MAX_LOCALS,
            statements: MAX_ASSIGNMENTS,
            ..FunctionCounts::default()
        };
        let count = |program: &mut ProgramCounts, file, function| {
            account_module_function(function, Limits::DEFAULT, program, file)
        };
        let mut source = ProgramCounts::for_source();
        let last = crate::frontend::project::MAX_MODULES - 1;
        count(&mut source, last, full).unwrap();
        count(&mut source, 0, full).unwrap();
        for (kind, extra) in [
            (
                "locals",
                FunctionCounts {
                    places: 1,
                    ..FunctionCounts::default()
                },
            ),
            (
                "assignments",
                FunctionCounts {
                    merges: 1,
                    ..FunctionCounts::default()
                },
            ),
        ] {
            let mut total = source;
            assert_eq!(
                count(&mut total, 1, extra),
                Err(OwnedFailure::resource(kind))
            );
            let mut same = ProgramCounts::for_source();
            count(&mut same, last, full).unwrap();
            count(&mut same, 0, FunctionCounts::default()).unwrap();
            assert_eq!(
                count(&mut same, last, extra),
                Err(OwnedFailure::resource(kind))
            );

            // A raw program cannot obtain another allowance with a forged file ID.
            let mut raw = ProgramCounts::default();
            count(&mut raw, 0, full).unwrap();
            assert_eq!(
                count(&mut raw, last, extra),
                Err(OwnedFailure::resource(kind))
            );
        }
        assert_eq!(
            count(&mut source, last + 1, FunctionCounts::default()),
            Err(OwnedFailure::resource("modules"))
        );

        let mut shared = ProgramCounts::for_source();
        let limits = Limits {
            events: 1,
            ..Limits::DEFAULT
        };
        let active = FunctionCounts {
            ownership_active: true,
            statements: 1,
            ..FunctionCounts::default()
        };
        account_module_function(active, limits, &mut shared, 0).unwrap();
        assert_eq!(
            account_module_function(active, limits, &mut shared, last),
            Err(OwnedFailure::resource("expanded ownership events"))
        );
    }

    #[test]
    fn ownership_events_follow_declarations_and_recheck_both_source_limits() {
        let last = crate::frontend::project::MAX_MODULES - 1;
        let active = |fields| FunctionCounts {
            ownership_active: true,
            statements: 1,
            constructed_fields: fields,
            ..FunctionCounts::default()
        };
        let excess = Err(OwnedFailure::resource("expanded ownership events"));
        let count = |program: &mut ProgramCounts, file, events| {
            account_module_function(active(events - 1), Limits::SOURCE, program, file)
        };
        let mut source = ProgramCounts::for_source();
        count(&mut source, last, MAX_ASSIGNMENTS - 1).unwrap();
        count(&mut source, 0, MAX_ASSIGNMENTS).unwrap();
        assert_eq!(count(&mut source, 0, 1), excess);
        count(&mut source, last, 1).unwrap();
        assert_eq!(source.usage().expanded_events, 2 * MAX_ASSIGNMENTS);
        assert_eq!(count(&mut source, 1, 1), excess);

        let mut shared = ProgramCounts::for_source();
        account_enum_declarations(
            EnumUsage {
                enums: 1,
                variants: 2,
                ..EnumUsage::default()
            },
            Limits::SOURCE,
            &mut shared,
        )
        .unwrap();
        for file in [0, last] {
            count(&mut shared, file, MAX_ASSIGNMENTS - 3).unwrap();
            assert_eq!(count(&mut shared, file, 1), excess);
        }
        assert_eq!(shared.usage().expanded_events, 2 * MAX_ASSIGNMENTS - 3);
        count(&mut shared, 1, 3).unwrap();
        assert_eq!(count(&mut shared, 2, 1), excess);

        let mut raw = ProgramCounts::default();
        count(&mut raw, 0, MAX_ASSIGNMENTS).unwrap();
        assert_eq!(count(&mut raw, last, 1), excess);
        assert_eq!(
            source.charge_events(0, usize::MAX, usize::MAX),
            Err(OwnedFailure::resource("count overflow"))
        );
    }
}
