//! Exact, span-independent identities for type tables retained by a build
//! session. The declaration index is always rebuilt before considering reuse.
use super::{DeclarationIndex, DefId, EnumId, RecordId, Value};
use crate::frontend::builtin_catalog::{owned_vector, vector};

#[derive(Debug, PartialEq, Eq)]
enum Key {
    Functions,
    Function(DefId),
    Record(RecordId, Option<RecordId>, bool),
    Enumeration(EnumId, Option<EnumId>),
    Argument(Value),
    Field(Value),
    Variant(Option<Value>),
    Vector(vector::Function),
    OwnedVector(owned_vector::Function),
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::frontend) struct SessionTypes(Vec<Key>);

impl SessionTypes {
    pub(in crate::frontend) fn bytes(&self) -> usize {
        self.0.capacity() * size_of::<Key>()
    }

    // A changed use of a type in one body can renumber unrelated functions,
    // records, fields, variants and builtins. Compare the full ordered tables,
    // including type parameters that do not appear in a public signature.
    pub(in crate::frontend) fn capture(index: &DeclarationIndex<'_>, limit: usize) -> Option<Self> {
        let Some(plan) = index.generic_plan() else {
            return Some(Self(Vec::new()));
        };
        let mut count = 1usize;
        let mut include = |n| {
            count = count.checked_add(n)?;
            (count <= limit / size_of::<Key>()).then_some(())
        };
        include(plan.instances.len())?;
        for instance in &plan.instances {
            include(instance.arguments.len())?;
        }
        include(plan.nominals.records.len())?;
        for record in &plan.nominals.records {
            include(record.arguments.len())?;
            include(record.fields.len())?;
        }
        include(plan.nominals.enumerations.len())?;
        for enumeration in &plan.nominals.enumerations {
            include(enumeration.arguments.len())?;
            include(enumeration.variants.len())?;
        }
        include(index.vector_functions().len())?;
        include(index.owned_vector_functions().len())?;

        let mut keys = Vec::new();
        keys.try_reserve_exact(count).ok()?;
        if keys.capacity() > limit / size_of::<Key>() {
            return None;
        }
        keys.push(Key::Functions);
        for instance in &plan.instances {
            keys.push(Key::Function(instance.definition));
            keys.extend(instance.arguments.iter().copied().map(Key::Argument));
        }
        for record in &plan.nominals.records {
            keys.push(Key::Record(record.template, record.emitted, record.is_copy));
            keys.extend(record.arguments.iter().copied().map(Key::Argument));
            keys.extend(record.fields.iter().copied().map(Key::Field));
        }
        for enumeration in &plan.nominals.enumerations {
            keys.push(Key::Enumeration(enumeration.template, enumeration.emitted));
            keys.extend(enumeration.arguments.iter().copied().map(Key::Argument));
            keys.extend(enumeration.variants.iter().copied().map(Key::Variant));
        }
        keys.extend(index.vector_functions().iter().copied().map(Key::Vector));
        keys.extend(
            index
                .owned_vector_functions()
                .iter()
                .copied()
                .map(Key::OwnedVector),
        );
        (keys.len() == count).then_some(Self(keys))
    }
}
