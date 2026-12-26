//! Closed builtin descriptor checks. These facts are inert: they grant neither
//! source provenance nor an executable witness, and do not replace the ordinary
//! declaration, shape, CFG, or ownership proof.
use super::*;
use crate::frontend::builtin_catalog::{experimental, BuiltinEnum, BuiltinFunction};

pub(super) const INPUT_SCRATCH_BYTES: usize = 1024;
pub(super) const OUTPUT_SCRATCH_BYTES: usize = 1024;

/// The closed scalar/operation domain bounds duplicate comparisons before
/// any canonical row is inspected. This never synthesizes unused functions.
pub(super) fn vector_descriptor_visits(
    keys: &[crate::frontend::builtin_catalog::vector::Function],
    records: usize,
) -> Result<usize, OwnedFailure> {
    // Scalar claims keep their153-key bound even when nominal declarations
    // exist. Only real declaration ordinals contribute a separate record domain.
    if records > 4096 || keys.len() > 9 * (17 + records) {
        return Err(missing());
    }
    let mut visits = keys.len() * keys.len().saturating_sub(1) / 2;
    let (mut scalars, mut record_keys) = (0usize, 0usize);
    for key in keys {
        if let Some(record) = key.record_id() {
            record_keys += 1;
            if record.0 >= records || record_keys > 9 * records {
                return Err(missing());
            }
        } else {
            scalars += 1;
            if scalars > 153 {
                return Err(missing());
            }
        }
        let signature = key.signature(EnumId(0));
        visits += 7
            + 2 * signature.parameters().len()
            + if matches!(signature.result, ValueTy::Owned(_)) {
                2
            } else {
                1
            };
    }
    Ok(visits)
}

/// Header + enum + three variants; the function adds its declaration,
/// reference, owner, block, two statements and terminator. Work units count
/// these fixed descriptor visits, not individual scalar comparisons. Each
/// family's descriptor has the same finite shape; this grants no admission.
pub(super) fn descriptor_visits(origin: BuiltinOrigins) -> usize {
    if origin == BuiltinOrigins::None {
        0
    } else {
        let mut visits =
            1 + 4 * origin.legacy().extra_enums() + 7 * origin.legacy().extra_functions();
        for item in experimental::Enumeration::ALL {
            if origin.experimental().contains(item.item()) {
                visits += 1 + item.members().len();
            }
        }
        for item in experimental::Function::ALL {
            if origin.experimental().contains(item.item()) {
                let signature = item.signature(|_| EnumId(0));
                visits += 5
                    + 2 * signature.parameters().len()
                    + if matches!(signature.result, ValueTy::Owned(_)) {
                        2
                    } else {
                        1
                    };
            }
        }
        visits + 6 * origin.process().count()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BuiltinIds {
    enumeration_base: EnumId,
    function_base: hir::DefId,
    inventory: BuiltinOrigins,
    vector_count: usize,
}
impl BuiltinIds {
    pub(super) fn process_function(
        &self,
        item: crate::frontend::builtin_catalog::termination::Function,
        total_functions: usize,
    ) -> Option<hir::DefId> {
        total_functions
            .checked_sub(self.inventory.process().count())?
            .checked_add(self.inventory.process().rank(item)?)
            .map(hir::DefId)
    }
    pub(super) fn vector_function_at(&self, rank: usize) -> Option<hir::DefId> {
        if rank >= self.vector_count {
            return None;
        }
        self.function_base
            .0
            .checked_add(self.inventory.extra_functions())?
            .checked_add(rank)
            .map(hir::DefId)
    }
    pub(super) fn experimental_enum(&self, kind: experimental::Enumeration) -> Option<EnumId> {
        self.enumeration_base
            .0
            .checked_add(self.inventory.experimental_enum_rank(kind)?)
            .map(EnumId)
    }
    pub(super) fn experimental_function(&self, kind: experimental::Function) -> Option<hir::DefId> {
        self.function_base
            .0
            .checked_add(self.inventory.experimental_function_rank(kind)?)
            .map(hir::DefId)
    }
    pub(super) fn enumeration(&self, kind: BuiltinEnum) -> Option<EnumId> {
        self.enumeration_base
            .0
            .checked_add(self.inventory.enum_rank(kind)?)
            .map(EnumId)
    }
    pub(super) fn function(&self, kind: BuiltinFunction) -> Option<hir::DefId> {
        self.function_base
            .0
            .checked_add(self.inventory.function_rank(kind)?)
            .map(hir::DefId)
    }
}

/// Inspect only the fixed canonical suffix selected by the explicit origin
/// claim. In particular, ordinary declarations with matching shapes never
/// acquire builtin identity, and the None case does not visit any raw row.
pub(super) fn check(raw: &RawOwnedProgram) -> Result<BuiltinIds, OwnedFailure> {
    // Descriptor identity alone is inert. The ordinary declaration, shape,
    // CFG and ownership proof must still succeed before any witness exists.
    check_candidate(raw)
}

/// Complete inert descriptor validation for both closed builtin families.
/// This cannot produce an executable witness or bypass ordinary proofs. The
/// production entry above remains the sole builtin admission gate.
// Share the complete predicate body without adding another transport frame
// to the existing zero-extension entry's accounting or changing its arguments.
macro_rules! candidate_body {
    ($raw:ident, $base:expr) => {{
        vector_descriptor_visits(&$raw.vector_functions, $raw.records.len())?;
        let ids = BuiltinIds {
            enumeration_base: EnumId(
                $raw.enums
                    .len()
                    .checked_sub($raw.builtins.extra_enums())
                    .ok_or_else(missing)?,
            ),
            function_base: hir::DefId($base.ok_or_else(missing)?),
            inventory: $raw.builtins,
            vector_count: $raw.vector_functions.len(),
        };
        if $raw.builtins == BuiltinOrigins::None {
            if !$raw.vector_functions.is_empty() {
                return Err(missing());
            }
            return Ok(ids);
        }

        for kind in BuiltinEnum::ALL {
            if let Some(id) = ids.enumeration(kind) {
                check_enumeration($raw.enums.get(id.0).ok_or_else(missing)?, id, kind)?;
            }
        }
        for kind in BuiltinFunction::ALL {
            if let Some(id) = ids.function(kind) {
                let enumeration = ids
                    .enumeration(match kind {
                        BuiltinFunction::ReadStdin => BuiltinEnum::ReadStatus,
                        BuiltinFunction::WriteStdout => BuiltinEnum::WriteStatus,
                    })
                    .ok_or_else(missing)?;
                check_function(
                    $raw.functions.get(id.0).ok_or_else(missing)?,
                    id,
                    enumeration,
                    kind,
                )?;
            }
        }
        super::experimental_descriptors::check($raw, &ids)?;
        if !$raw.builtins.process().is_empty() {
            super::experimental_descriptors::check_process($raw, &ids)?;
        }
        super::vector_descriptors::check($raw, &ids)?;
        Ok(ids)
    }};
}

pub(super) fn check_candidate(raw: &RawOwnedProgram) -> Result<BuiltinIds, OwnedFailure> {
    candidate_body!(raw, raw.fixed_builtin_base())
}

/// The extension owns the omitted suffix. This reuses every ordinary old
/// descriptor predicate at its checked actual prefix; it grants no new seal.
pub(super) fn check_candidate_prefix(
    raw: &RawOwnedProgram,
    function_end: usize,
) -> Result<BuiltinIds, OwnedFailure> {
    candidate_body!(raw, raw.fixed_builtin_base_at(function_end))
}

fn check_enumeration(
    enumeration: &RawEnumDecl,
    enumeration_id: EnumId,
    kind: BuiltinEnum,
) -> Result<(), OwnedFailure> {
    if enumeration.id != enumeration_id {
        return Err(OwnedFailure::malformed(
            Malformed::Binding,
            enumeration.span,
        ));
    }
    let [first, second, third] = enumeration.variants.as_slice() else {
        return Err(OwnedFailure::malformed(
            Malformed::Binding,
            enumeration.span,
        ));
    };
    // The catalog's names are not raw data. Identity is the enum plus these
    // three fixed member ordinals, never the diagnostic anchor's spelling.
    let payload_member = match kind {
        BuiltinEnum::ReadStatus => 0,
        BuiltinEnum::WriteStatus => 2,
    };
    for (index, variant) in [first, second, third].into_iter().enumerate() {
        let payload =
            (index == payload_member).then_some(ParameterTy::Value(ValueTy::Scalar(hir::Ty::I32)));
        if variant.id
            != (VariantId {
                enumeration: enumeration_id,
                index,
            })
            || variant.payload != payload
        {
            return Err(OwnedFailure::malformed(Malformed::Binding, variant.span));
        }
        if variant.span != enumeration.span {
            return Err(OwnedFailure::malformed(
                Malformed::CanonicalSite,
                variant.span,
            ));
        }
    }

    Ok(())
}

fn missing() -> OwnedFailure {
    OwnedFailure {
        kind: OwnedFailureKind::Malformed(Malformed::Binding),
        primary: Origin::NONE,
        related: Origin::NONE,
        declaration: Origin::NONE,
        context: None,
    }
}

fn check_function(
    function: &RawOwnedFunction,
    function_id: hir::DefId,
    enumeration_id: EnumId,
    kind: BuiltinFunction,
) -> Result<(), OwnedFailure> {
    let binding = || OwnedFailure::malformed(Malformed::Binding, function.span);
    let site = |span| OwnedFailure::malformed(Malformed::CanonicalSite, span);
    if function.id != function_id
        || function.result != ValueTy::Owned(AggregateTy::Enum(enumeration_id))
        || !matches!(
            function.parameters.as_slice(),
            [ParameterBinding::Reference(ReferenceParamId(0))]
        )
        || !function.locals.is_empty()
        || !function.places.is_empty()
        || !function.calls.is_empty()
        || !function.loans.is_empty()
        || !function.matches.is_empty()
    {
        return Err(binding());
    }
    let [reference] = function.references.as_slice() else {
        return Err(binding());
    };
    let [owner] = function.owners.as_slice() else {
        return Err(binding());
    };
    if reference.position != 0
        || reference.kind
            != match kind {
                BuiltinFunction::ReadStdin => BorrowKind::Exclusive,
                BuiltinFunction::WriteStdout => BorrowKind::Shared,
            }
        || reference.referent() != BorrowedTy::ScalarSlice(hir::Ty::I32)
        || owner.kind != OwnerKind::Temporary
        || owner.aggregate() != AggregateTy::Enum(enumeration_id)
    {
        return Err(binding());
    }
    for span in [reference.span, owner.span] {
        if span != function.span {
            return Err(site(span));
        }
    }

    let [block] = function.blocks.as_slice() else {
        return Err(site(function.span));
    };
    if function.entry != BlockId(0) || block.merge.is_some() {
        return Err(site(block.span));
    }
    if block.span != function.span {
        return Err(site(block.span));
    }
    let [live, operation] = block.statements.as_slice() else {
        return Err(site(block.span));
    };
    if !matches!(live.kind, OwnedInstruction::StorageLive(OwnerPlaceId(0))) {
        return Err(site(live.span));
    }
    if !matches!(
        (kind, &operation.kind),
        (
            BuiltinFunction::ReadStdin,
            OwnedInstruction::ReadStdin {
                buffer: ReferenceParamId(0),
                destination: OwnerPlaceId(0),
            }
        ) | (
            BuiltinFunction::WriteStdout,
            OwnedInstruction::WriteStdout {
                buffer: ReferenceParamId(0),
                destination: OwnerPlaceId(0),
            }
        )
    ) {
        return Err(site(operation.span));
    }
    for statement in [live, operation] {
        if statement.span != function.span || statement.diagnostic_origins.is_some() {
            return Err(site(statement.span));
        }
    }
    let Some(terminator) = &block.terminator else {
        return Err(site(block.span));
    };
    if !matches!(
        terminator.kind,
        OwnedTerminatorKind::ReturnOwned(OwnerPlaceId(0))
    ) || terminator.span != function.span
        || terminator.diagnostic_origins.is_some()
    {
        return Err(site(terminator.span));
    }
    Ok(())
}

#[cfg(test)]
mod transport_tests {
    use super::*;

    #[test]
    fn builtin_ids_nine_closed_inventories_keep_independent_suffix_ranks() {
        use BuiltinOrigins as Origins;
        // Expected identities are independent of the catalog rank helpers.
        // These inert values never enter check(), verification, or a consumer.
        for (inventory, enums, functions, visits) in [
            (
                Origins::None,
                [Option::None, Option::None],
                [Option::None, Option::None],
                0,
            ),
            (
                Origins::ReadStatus,
                [Some(11), Option::None],
                [Option::None, Option::None],
                5,
            ),
            (
                Origins::ReadStdin,
                [Some(11), Option::None],
                [Some(23), Option::None],
                12,
            ),
            (
                Origins::WriteStatus,
                [Option::None, Some(11)],
                [Option::None, Option::None],
                5,
            ),
            (
                Origins::WriteStdout,
                [Option::None, Some(11)],
                [Option::None, Some(23)],
                12,
            ),
            (
                Origins::ReadStatusWriteStatus,
                [Some(11), Some(12)],
                [Option::None, Option::None],
                9,
            ),
            (
                Origins::ReadStatusWriteStdout,
                [Some(11), Some(12)],
                [Option::None, Some(23)],
                16,
            ),
            (
                Origins::ReadStdinWriteStatus,
                [Some(11), Some(12)],
                [Some(23), Option::None],
                16,
            ),
            (
                Origins::ReadStdinWriteStdout,
                [Some(11), Some(12)],
                [Some(23), Some(24)],
                23,
            ),
        ] {
            let ids = BuiltinIds {
                enumeration_base: EnumId(11),
                function_base: hir::DefId(23),
                inventory,
                vector_count: 0,
            };
            assert_eq!(
                ids.enumeration(BuiltinEnum::ReadStatus),
                enums[0].map(EnumId)
            );
            assert_eq!(
                ids.enumeration(BuiltinEnum::WriteStatus),
                enums[1].map(EnumId)
            );
            assert_eq!(
                ids.function(BuiltinFunction::ReadStdin),
                functions[0].map(hir::DefId)
            );
            assert_eq!(
                ids.function(BuiltinFunction::WriteStdout),
                functions[1].map(hir::DefId)
            );
            assert_eq!(descriptor_visits(inventory), visits);
        }
    }

    #[test]
    fn builtin_ids_rank_projection_does_not_wrap() {
        // Even an invalid test-only base cannot wrap a family onto a source ID.
        let ids = BuiltinIds {
            enumeration_base: EnumId(usize::MAX),
            function_base: hir::DefId(usize::MAX),
            inventory: BuiltinOrigins::ReadStdinWriteStdout,
            vector_count: 0,
        };
        assert_eq!(ids.enumeration(BuiltinEnum::WriteStatus), None);
        assert_eq!(ids.function(BuiltinFunction::WriteStdout), None);
    }
}
