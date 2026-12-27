//! Owned-source producer. The raw verifier alone certifies ownership.
pub(super) mod association;
mod budget;
mod builtin_lower;
mod byte_string_resources;
mod experimental_lower;
pub(super) mod hir;
mod hir_budget;
pub(super) mod lower;
mod owned_enum_resources;
pub(super) mod owned_vector_source;
mod process_lower;
mod program;
#[cfg(test)]
mod record_enum_field_tests;
mod record_enum_layouts;
pub(in crate::frontend::oir) mod resolve;
mod resolver_storage;
#[cfg(test)]
mod tests;
mod type_storage;
pub(in crate::frontend::oir) mod typeck;
mod vector_lower;
mod vector_source;
#[cfg(test)]
mod vector_source_tests;
#[cfg(test)]
pub(in crate::frontend::oir) use program::check_owned_vector_typed;
pub(in crate::frontend::oir) use program::{
    check_enum_session, check_enum_source, check_owned_vector_candidate_typed, check_typed,
    CandidateSourceProgram, OwnedVectorSourceProgram, SourceProgram,
};
mod diagnostic;
#[cfg(test)]
mod range_for_tests;

/// Test subprocesses reuse the authoritative denial presentation. This exposes
/// no source producer, owner, proof or execution capability.
#[cfg(test)]
pub(super) fn raw_verification_diagnostic(
    error: &super::OwnedFailure,
    sources: &super::SourceMap,
) -> Box<super::Diagnostic> {
    diagnostic::verify(error, sources)
}

#[cfg(test)]
mod diagnostic_tests;

#[cfg(test)]
mod integer_width_tests;

#[cfg(test)]
mod byte_integer_tests;

#[cfg(test)]
mod budget_tests;
#[cfg(test)]
mod lower_tests;
#[cfg(all(test, target_os = "linux", target_arch = "x86_64"))]
mod resource_native_tests;

#[cfg(test)]
mod reviewer_heldout;

#[cfg(test)]
pub(super) mod reviewer_source;

#[cfg(test)]
pub(in crate::frontend::oir::owned) mod resource_fixtures;

#[cfg(test)]
mod array_types_tests;

#[cfg(test)]
mod array_type_controls;

#[cfg(test)]
mod array_pipeline;

#[cfg(test)]
mod array_consumer_tests;

#[cfg(test)]
mod slice_raw_tests;
#[cfg(test)]
mod slice_tests;

#[cfg(test)]
mod borrowed_result_tests;
#[cfg(test)]
mod projected_slice_raw_tests;

#[cfg(test)]
mod builtin_source_tests;
#[cfg(test)]
mod enum_native_source_tests;

#[cfg(test)]
mod output_source_tests;

#[cfg(test)]
pub(super) mod u8_tests;

mod u8_resources;

#[cfg(test)]
pub(super) mod byte_storage_tests;

#[cfg(test)]
mod byte_storage_raw_tests;

#[cfg(test)]
pub(super) mod byte_storage_native_fixture;

#[cfg(test)]
mod byte_storage_trust_tests;

#[cfg(test)]
mod byte_storage_fuel_tests;

#[cfg(test)]
mod byte_storage_authority_tests;

#[cfg(test)]
mod integer128_tests;

#[cfg(test)]
mod integer_bit_tests;

#[cfg(test)]
mod float_tests;

#[cfg(test)]
mod character_tests;

#[cfg(test)]
mod record_pattern_tests;

#[cfg(test)]
pub(super) mod copy_record_tests;

#[cfg(test)]
mod record_vector_shape_tests;
