//! Closed language facts. Catalog identity is neither source admission nor an
//! executable capability; the index and raw validators prove those separately.
#![allow(dead_code)]
use super::{
    hir::Ty,
    oir::owned_types::{AggregateTy, BorrowKind, BorrowedTy, EnumId, ParameterTy, ValueTy},
};

#[path = "experimental_builtins.rs"]
pub(super) mod experimental;
#[path = "owned_vector_builtins.rs"]
pub(super) mod owned_vector;
#[path = "termination_builtins.rs"]
pub(super) mod termination;
#[path = "vector_builtins.rs"]
pub(super) mod vector;

/// Eight catalog bytes include the four-bit selector for the nine legacy
/// input/output combinations. The final byte holds the process operations.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct BuiltinSet {
    packed: [u8; 9],
}

#[allow(non_upper_case_globals)]
impl BuiltinSet {
    const fn legacy_set(tag: u8) -> Self {
        assert!(tag < 9);
        let mut packed = [0; 9];
        packed[experimental::SELECTOR_BYTE] = tag;
        Self { packed }
    }

    pub const None: Self = Self::legacy_set(0);
    pub const ReadStatus: Self = Self::legacy_set(1);
    pub const ReadStdin: Self = Self::legacy_set(2);
    pub const WriteStatus: Self = Self::legacy_set(3);
    pub const WriteStdout: Self = Self::legacy_set(4);
    pub const ReadStatusWriteStatus: Self = Self::legacy_set(5);
    pub const ReadStatusWriteStdout: Self = Self::legacy_set(6);
    pub const ReadStdinWriteStatus: Self = Self::legacy_set(7);
    pub const ReadStdinWriteStdout: Self = Self::legacy_set(8);
}

/// Complete current by-value catalog transports, including the empty case.
/// The collector pays this separate row; no opaque historical bank is credited.
#[allow(dead_code)]
struct BuiltinSetControls {
    admission_legacy_choice: BuiltinSet,
    admission_set_return: BuiltinSet,
    with_experimental_receiver: BuiltinSet,
    with_experimental_legacy: BuiltinSet,
    legacy_receiver: BuiltinSet,
    legacy_return: BuiltinSet,
    experimental_receiver: BuiltinSet,
    set_caller_result: BuiltinSet,
    admission_inventory_argument: experimental::Inventory,
    with_experimental_inventory: experimental::Inventory,
    empty_return_inventory: experimental::Inventory,
    inventory_caller_result: experimental::Inventory,
}
pub(in crate::frontend) const fn builtin_set_control_bytes() -> usize {
    std::mem::size_of::<BuiltinSetControls>() + termination::shared_selector_bytes()
}
impl BuiltinSet {
    pub fn legacy(self) -> Self {
        Self::legacy_set(self.packed[experimental::SELECTOR_BYTE] & 15)
    }
    pub fn experimental(self) -> experimental::Inventory {
        experimental::Inventory::unpack(self.packed).0
    }
    pub fn with_experimental(self, experimental: experimental::Inventory) -> Self {
        let mut packed = experimental.pack(self.packed[experimental::SELECTOR_BYTE] & 15);
        packed[8] = self.packed[8];
        Self { packed }
    }
    pub(in crate::frontend) fn with_process_bits(mut self, bits: u8) -> Self {
        self.packed[8] = bits;
        self
    }
    pub fn has_extensions(self) -> bool {
        !self.experimental().is_empty() || !self.process().is_empty()
    }
    pub fn union(self, other: Self) -> Self {
        Self::None
            .with_enum(
                BuiltinEnum::ReadStatus,
                self.contains_enum(BuiltinEnum::ReadStatus)
                    || other.contains_enum(BuiltinEnum::ReadStatus),
            )
            .with_function(
                BuiltinFunction::ReadStdin,
                self.contains_function(BuiltinFunction::ReadStdin)
                    || other.contains_function(BuiltinFunction::ReadStdin),
            )
            .with_enum(
                BuiltinEnum::WriteStatus,
                self.contains_enum(BuiltinEnum::WriteStatus)
                    || other.contains_enum(BuiltinEnum::WriteStatus),
            )
            .with_function(
                BuiltinFunction::WriteStdout,
                self.contains_function(BuiltinFunction::WriteStdout)
                    || other.contains_function(BuiltinFunction::WriteStdout),
            )
            .with_experimental(self.experimental().union(other.experimental()))
            .with_process_bits(self.packed[8] | other.packed[8])
    }
    fn with_enum(self, item: BuiltinEnum, present: bool) -> Self {
        if !present {
            return self;
        }
        let value = match (self.legacy(), item) {
            (Self::None, BuiltinEnum::ReadStatus) => Self::ReadStatus,
            (Self::WriteStatus, BuiltinEnum::ReadStatus) => Self::ReadStatusWriteStatus,
            (Self::WriteStdout, BuiltinEnum::ReadStatus) => Self::ReadStatusWriteStdout,
            (Self::None, BuiltinEnum::WriteStatus) => Self::WriteStatus,
            (Self::ReadStatus, BuiltinEnum::WriteStatus) => Self::ReadStatusWriteStatus,
            (Self::ReadStdin, BuiltinEnum::WriteStatus) => Self::ReadStdinWriteStatus,
            _ => self.legacy(),
        };
        value
            .with_experimental(self.experimental())
            .with_process_bits(self.packed[8])
    }
    fn with_function(self, item: BuiltinFunction, present: bool) -> Self {
        if !present {
            return self;
        }
        let value = match (self.legacy(), item) {
            (Self::None | Self::ReadStatus, BuiltinFunction::ReadStdin) => Self::ReadStdin,
            (Self::WriteStatus | Self::ReadStatusWriteStatus, BuiltinFunction::ReadStdin) => {
                Self::ReadStdinWriteStatus
            }
            (Self::WriteStdout | Self::ReadStatusWriteStdout, BuiltinFunction::ReadStdin) => {
                Self::ReadStdinWriteStdout
            }
            (Self::None | Self::WriteStatus, BuiltinFunction::WriteStdout) => Self::WriteStdout,
            (Self::ReadStatus | Self::ReadStatusWriteStatus, BuiltinFunction::WriteStdout) => {
                Self::ReadStatusWriteStdout
            }
            (Self::ReadStdin | Self::ReadStdinWriteStatus, BuiltinFunction::WriteStdout) => {
                Self::ReadStdinWriteStdout
            }
            _ => self.legacy(),
        };
        value
            .with_experimental(self.experimental())
            .with_process_bits(self.packed[8])
    }
    pub fn admit(self, item: BuiltinItem) -> Self {
        match item {
            BuiltinItem::Enum(item) => self.with_enum(item, true),
            BuiltinItem::Function(item) => self.with_function(item, true),
            BuiltinItem::Experimental(item) => {
                self.with_experimental(self.experimental().admit(item))
            }
            BuiltinItem::Vector(item) => {
                self.with_experimental(self.experimental().admit_vector(item))
            }
            BuiltinItem::Process(item) => {
                self.with_process_bits(self.packed[8] | (1 << item as u8))
            }
        }
    }
    pub fn contains_enum(self, item: BuiltinEnum) -> bool {
        match item {
            BuiltinEnum::ReadStatus => !matches!(
                self.legacy(),
                Self::None | Self::WriteStatus | Self::WriteStdout
            ),
            BuiltinEnum::WriteStatus => self.has_output(),
        }
    }
    pub fn contains_function(self, item: BuiltinFunction) -> bool {
        match item {
            BuiltinFunction::ReadStdin => matches!(
                self.legacy(),
                Self::ReadStdin | Self::ReadStdinWriteStatus | Self::ReadStdinWriteStdout
            ),
            BuiltinFunction::WriteStdout => self.has_output_function(),
        }
    }
    pub fn extra_enums(self) -> usize {
        usize::from(self.contains_enum(BuiltinEnum::ReadStatus))
            + usize::from(self.has_output())
            + self.experimental().enums()
    }
    pub fn extra_functions(self) -> usize {
        usize::from(self.contains_function(BuiltinFunction::ReadStdin))
            + usize::from(self.has_output_function())
            + self.experimental().functions()
    }
    pub fn process(self) -> termination::Inventory {
        termination::Inventory::from_bits(self.packed[8])
    }
    pub fn contains_vector(self, item: vector::Item) -> bool {
        self.experimental().contains_vector(item)
    }
    pub fn vector_templates(self) -> usize {
        self.experimental().vector_templates()
    }
    pub fn vector_template_rank(self, operation: vector::Operation) -> Option<usize> {
        self.experimental()
            .vector_template_rank(operation)
            .map(|rank| self.extra_functions() + rank)
    }
    pub fn extra_template_functions(self) -> usize {
        self.extra_functions()
            + self.vector_templates()
            + self.experimental().owned_vector_templates()
    }
    pub fn experimental_enum_rank(self, item: experimental::Enumeration) -> Option<usize> {
        self.experimental()
            .enum_rank(item)
            .map(|rank| self.legacy().extra_enums() + rank)
    }
    pub fn experimental_function_rank(self, item: experimental::Function) -> Option<usize> {
        self.experimental()
            .function_rank(item)
            .map(|rank| self.legacy().extra_functions() + rank)
    }
    pub fn enum_rank(self, item: BuiltinEnum) -> Option<usize> {
        if !self.contains_enum(item) {
            return None;
        }
        Some(match item {
            BuiltinEnum::ReadStatus => 0,
            BuiltinEnum::WriteStatus => usize::from(self.contains_enum(BuiltinEnum::ReadStatus)),
        })
    }
    pub fn function_rank(self, item: BuiltinFunction) -> Option<usize> {
        if !self.contains_function(item) {
            return None;
        }
        Some(match item {
            BuiltinFunction::ReadStdin => 0,
            BuiltinFunction::WriteStdout => {
                usize::from(self.contains_function(BuiltinFunction::ReadStdin))
            }
        })
    }
    pub fn has_output(self) -> bool {
        !matches!(
            self.legacy(),
            Self::None | Self::ReadStatus | Self::ReadStdin
        )
    }
    pub fn has_output_function(self) -> bool {
        matches!(
            self.legacy(),
            Self::WriteStdout | Self::ReadStatusWriteStdout | Self::ReadStdinWriteStdout
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BuiltinItem {
    Enum(BuiltinEnum),
    Function(BuiltinFunction),
    Experimental(experimental::Item),
    Vector(vector::Item),
    Process(termination::Function),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BuiltinEnum {
    ReadStatus,
    WriteStatus,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BuiltinFunction {
    ReadStdin,
    WriteStdout,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum DeclarationOrigin {
    Source,
    Builtin(BuiltinItem),
}
impl BuiltinItem {
    pub fn variant_count(self) -> usize {
        match self {
            Self::Enum(item) => item.variant_count(),
            Self::Experimental(item) => item.enumeration().map_or(0, |item| item.members().len()),
            Self::Function(_) | Self::Vector(_) | Self::Process(_) => 0,
        }
    }
    pub fn member_name(self, index: usize) -> Option<&'static str> {
        match self {
            Self::Enum(item) => item.member_name(index),
            Self::Experimental(item) => item.enumeration()?.members().get(index).copied(),
            Self::Function(_) | Self::Vector(_) | Self::Process(_) => None,
        }
    }
    pub fn member_payload(self, index: usize) -> Option<Ty> {
        match self {
            Self::Enum(item) => item.member_payload(index),
            Self::Experimental(item) => item.enumeration()?.payload(index),
            Self::Function(_) | Self::Vector(_) | Self::Process(_) => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Enum(item) => item.name(),
            Self::Function(item) => item.name(),
            Self::Experimental(item) => item.name(),
            Self::Vector(item) => item.name(),
            Self::Process(item) => item.name(),
        }
    }
    pub fn path(self) -> [&'static str; 3] {
        match self {
            Self::Experimental(item) => item.path(),
            Self::Vector(item) => item.path(),
            Self::Process(item) => item.path(),
            _ => ["std", "io", self.name()],
        }
    }
}
impl BuiltinEnum {
    pub const ALL: [Self; 2] = [Self::ReadStatus, Self::WriteStatus];
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadStatus => "ReadStatus",
            Self::WriteStatus => "WriteStatus",
        }
    }
    pub fn variant_count(self) -> usize {
        3
    }
    pub fn member_name(self, member: usize) -> Option<&'static str> {
        match self {
            Self::ReadStatus => ["Eof", "Full", "IoError"],
            Self::WriteStatus => ["Complete", "InvalidInput", "IoError"],
        }
        .get(member)
        .copied()
    }
    pub fn member_payload(self, member: usize) -> Option<Ty> {
        (member
            == match self {
                Self::ReadStatus => 0,
                Self::WriteStatus => 2,
            })
        .then_some(Ty::I32)
    }
}
impl BuiltinFunction {
    pub const ALL: [Self; 2] = [Self::ReadStdin, Self::WriteStdout];
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadStdin => "read_stdin",
            Self::WriteStdout => "write_stdout",
        }
    }
    pub fn signature(self, enumeration: EnumId) -> (ParameterTy, ValueTy) {
        (
            ParameterTy::Reference {
                referent: BorrowedTy::ScalarSlice(Ty::I32),
                kind: match self {
                    Self::ReadStdin => BorrowKind::Exclusive,
                    Self::WriteStdout => BorrowKind::Shared,
                },
            },
            ValueTy::Owned(AggregateTy::Enum(enumeration)),
        )
    }
}

#[cfg(test)]
mod compact_inventory_tests {
    use super::*;

    #[test]
    fn every_process_subset_survives_catalog_union_and_import_order() {
        let net = [
            experimental::Item::ConnectIpv4,
            experimental::Item::PollConnect,
            experimental::Item::ConnectTlsIpv4,
            experimental::Item::ConnectTlsHost,
            experimental::Item::ConnectTlsHostAsync,
        ];
        for mask in 0..=u8::MAX {
            let mut process = BuiltinSet::None;
            for item in termination::Function::ALL {
                if mask & (1 << item as u8) != 0 {
                    process = process.admit(BuiltinItem::Process(item));
                }
            }
            assert_eq!(process.process(), termination::Inventory::from_bits(mask));
            assert_eq!(process.has_extensions(), mask != 0);
            assert!(process.experimental().is_empty());
            for legacy in 0..9 {
                let base = BuiltinSet::legacy_set(legacy);
                for subset in 0..(1 << net.len()) {
                    let mut selected = base;
                    let mut mixed = process.union(base);
                    for (i, item) in net.into_iter().enumerate() {
                        if subset & (1 << i) != 0 {
                            selected = selected.admit(BuiltinItem::Experimental(item));
                            mixed = mixed.admit(BuiltinItem::Experimental(item));
                        }
                    }
                    assert_eq!(mixed.legacy(), base);
                    assert_eq!(mixed.process(), process.process());
                    assert_eq!(mixed.experimental(), selected.experimental());
                    assert_eq!(mixed, selected.union(process));
                    assert_eq!(mixed, process.union(selected));
                }
            }
        }
    }

    #[test]
    fn compact_inventory_preserves_legacy_variants_and_all_extension_bits() {
        assert_eq!(experimental::Item::Take as u8, 14);
        assert_eq!(experimental::Function::Take as u8, 10);
        assert_eq!(std::mem::size_of::<experimental::Inventory>(), 8);
        assert_eq!(std::mem::align_of::<experimental::Inventory>(), 1);
        assert_eq!(std::mem::size_of::<BuiltinSet>(), 8 + 1);
        assert_eq!(std::mem::align_of::<BuiltinSet>(), 1);
        let legacy = [
            BuiltinSet::None,
            BuiltinSet::ReadStatus,
            BuiltinSet::ReadStdin,
            BuiltinSet::WriteStatus,
            BuiltinSet::WriteStdout,
            BuiltinSet::ReadStatusWriteStatus,
            BuiltinSet::ReadStatusWriteStdout,
            BuiltinSet::ReadStdinWriteStatus,
            BuiltinSet::ReadStdinWriteStdout,
        ];
        for original in legacy {
            let mut accumulated = original;
            for item in experimental::Item::ALL {
                let inventory = experimental::Inventory::default().admit(item);
                let extended = original.with_experimental(inventory);
                assert_eq!(extended.legacy(), original);
                assert_eq!(extended.experimental(), inventory);
                assert_eq!(extended.with_experimental(Default::default()), original);
                for kind in BuiltinEnum::ALL {
                    assert_eq!(extended.contains_enum(kind), original.contains_enum(kind));
                }
                for kind in BuiltinFunction::ALL {
                    assert_eq!(
                        extended.contains_function(kind),
                        original.contains_function(kind)
                    );
                }
                accumulated = accumulated.union(extended);
            }
            assert_eq!(accumulated.legacy(), original);
            for item in experimental::Item::ALL {
                assert!(accumulated.experimental().contains(item));
            }
            assert_eq!(accumulated.experimental().enums(), 6);
            assert_eq!(accumulated.experimental().functions(), 47);
        }
    }
}
