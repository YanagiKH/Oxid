//! Source-only generic checking and bounded concrete function instantiation.
//! Template identities always refer to the original frozen declaration index.
mod flow;
mod inference;
mod nominal;
pub(in crate::frontend) use session::SessionTypes;
pub(super) mod owned_candidate;
#[cfg(test)]
mod vector_tests;
use super::*;
use crate::frontend::ast::{self, Argument, ExprId, ExprKind, StmtKind, TypeSyntaxKind};
use crate::frontend::builtin_catalog::vector;
use crate::frontend::lexer::{Kind as TokenKind, Token};
use crate::frontend::oir::owned_types::FixedArrayTy;
use nominal::Nominals;

type SourcePattern<'a> = (RecordId, &'a [ast::RecordPatternField], Option<Span>, Span);
const MAX_INSTANCES: usize = 1024;
const MAX_DEPTH: usize = 64;
const MAX_STORAGE: usize = 8 * 1024 * 1024;

fn error(message: &'static str, at: Span) -> Box<Diagnostic> {
    diagnostic("E0300", "generics", message, at)
}
fn private_field(message: &'static str, at: Span) -> Box<Diagnostic> {
    diagnostic("E0207", "resolve", message, at)
}
fn exhausted(at: Span) -> Box<Diagnostic> {
    diagnostic(
        "E0400",
        "generics",
        "generic instantiation resource limit exceeded",
        at,
    )
}

fn reject_parameter_base(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    module: ModuleId,
    declaration: Span,
    path: ast::ItemPath,
    at: Span,
) -> Result<(), Box<Diagnostic>> {
    let program = index.sources().ast(module)?;
    let name = match path {
        ast::ItemPath::Unqualified(name) => name,
        ast::ItemPath::Absolute(path) if program.paths[path.0].root == ast::PathRoot::LocalType => {
            *program
                .path_segments(path)
                .and_then(|segments| segments.first())
                .ok_or_else(|| bad(at))?
        }
        _ => return Ok(()),
    };
    for parameter in program.generic_parameters(declaration) {
        work.debit(1, at, "generic parameter base resolution")?;
        if index.sources().text(name)? == index.sources().text(parameter.name)? {
            return Err(error(
                "a type parameter cannot be used as a nominal constructor or type application",
                at,
            ));
        }
    }
    Ok(())
}

#[derive(Default)]
struct Storage {
    bytes: usize,
    // Constructor/vector frames coexist with retained type metadata. Account their
    // live controls in the same ceiling, releasing them on every Result path.
    constructor_scratch: usize,
}
impl Storage {
    fn enter_process(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        let bytes = termination::compiler_carrier_bytes();
        if self
            .live_after(bytes)
            .is_none_or(|total| total > MAX_STORAGE)
        {
            return Err(exhausted(at));
        }
        self.constructor_scratch = self
            .constructor_scratch
            .checked_add(bytes)
            .ok_or_else(|| exhausted(at))?;
        Ok(())
    }
    fn leave_process(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        self.constructor_scratch = self
            .constructor_scratch
            .checked_sub(termination::compiler_carrier_bytes())
            .ok_or_else(|| bad(at))?;
        Ok(())
    }
    fn live_after(&self, additional: usize) -> Option<usize> {
        self.bytes
            .checked_add(self.constructor_scratch)?
            .checked_add(additional)
    }
    fn push<T>(
        &mut self,
        values: &mut Vec<T>,
        value: T,
        allocator: &mut Allocator,
        work: &WorkMeter,
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        work.debit(1, at, "generic metadata")?;
        if values.len() == values.capacity() {
            let size = size_of::<T>();
            if self
                .live_after(size)
                .is_none_or(|bytes| bytes > MAX_STORAGE)
            {
                return Err(exhausted(at));
            }
            let before = values.capacity();
            allocator
                .vector_exact(values, 1, "generic metadata")
                .map_err(|_| exhausted(at))?;
            self.bytes = self
                .bytes
                .checked_add(
                    (values.capacity() - before)
                        .checked_mul(size)
                        .ok_or_else(|| exhausted(at))?,
                )
                .ok_or_else(|| exhausted(at))?;
            if self.live_after(0).is_none_or(|bytes| bytes > MAX_STORAGE) {
                return Err(exhausted(at));
            }
        }
        values.push(value);
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum ExposureOwner {
    Function(DefId),
    Enumeration(EnumId),
    Field(FieldId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Value {
    Concrete(ValueTy),
    Parameter { position: usize, copy: bool },
    Record(usize),
    Enumeration(usize),
    Vector(Element),
}

/// Generic vector element identities. Copy parameters retain their position
/// until substitution; private owned candidates use a separate key domain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Element {
    Concrete(Ty),
    CopyParameter(usize),
    // Abstract function Vec<T> only. Never an executable element or key.
    OwnedParameter(usize),
    RecordApplication(usize),
    ConcreteRecord(RecordId),
    OwnedRecordApplication(usize),
    OwnedConcreteRecord(RecordId),
    OwnedEnumApplication(usize),
    OwnedBuiltinEnum(EnumId),
}
impl Element {
    fn check(value: Value, at: Span) -> Result<Self, Box<Diagnostic>> {
        match value {
            Value::Concrete(ValueTy::Scalar(ty)) if vector::scalar_admitted(ty) => {
                Ok(Self::Concrete(ty))
            }
            Value::Parameter {
                position,
                copy: true,
            } => Ok(Self::CopyParameter(position)),
            _ => Err(error(
                "vector and slice elements require a scalar or Copy-bound parameter",
                at,
            )),
        }
    }
    fn value(self) -> Value {
        match self {
            Self::Concrete(ty) => Value::Concrete(ValueTy::Scalar(ty)),
            Self::CopyParameter(position) => Value::Parameter {
                position,
                copy: true,
            },
            Self::OwnedParameter(position) => Value::Parameter {
                position,
                copy: false,
            },
            Self::RecordApplication(id) => Value::Record(id),
            Self::ConcreteRecord(id) => Value::Concrete(ValueTy::Owned(AggregateTy::Record(id))),
            Self::OwnedRecordApplication(id) => Value::Record(id),
            Self::OwnedConcreteRecord(id) => {
                Value::Concrete(ValueTy::Owned(AggregateTy::Record(id)))
            }
            Self::OwnedEnumApplication(id) => Value::Enumeration(id),
            Self::OwnedBuiltinEnum(id) => Value::Concrete(ValueTy::Owned(AggregateTy::Enum(id))),
        }
    }
    fn checked(value: Value, nominals: &Nominals, at: Span) -> Result<Self, Box<Diagnostic>> {
        if let Value::Concrete(ValueTy::Owned(AggregateTy::Record(id))) = value {
            if nominals.copy(value) {
                return Ok(Self::ConcreteRecord(id));
            }
            return Err(error(
                "vector and slice record elements require checked Copy",
                at,
            ));
        }
        if let Value::Record(id) = value {
            if nominals.copy(value) {
                return Ok(Self::RecordApplication(id));
            }
            return Err(error(
                "vector and slice record elements require checked Copy",
                at,
            ));
        }
        Self::check(value, at)
    }
    fn borrowed(self, at: Span) -> Result<BorrowedTy, Box<Diagnostic>> {
        match self {
            Self::ConcreteRecord(id) => Ok(BorrowedTy::RecordSlice(id)),
            _ => Ok(BorrowedTy::ScalarSlice(self.scalar(at)?)),
        }
    }
    fn scalar(self, at: Span) -> Result<Ty, Box<Diagnostic>> {
        match self {
            Self::Concrete(ty) if vector::scalar_admitted(ty) => Ok(ty),
            _ => Err(bad(at)),
        }
    }
}
impl Value {
    fn concrete(ty: ValueTy) -> Self {
        match ty {
            ValueTy::Owned(AggregateTy::Vector(element)) => {
                Self::Vector(Element::Concrete(element))
            }
            ValueTy::Owned(AggregateTy::RecordVector(id)) => {
                Self::Vector(Element::ConcreteRecord(id))
            }
            _ => Self::Concrete(ty),
        }
    }
    fn vector_element(self) -> Option<Element> {
        match self {
            Self::Vector(element) => Some(element),
            _ => None,
        }
    }
}
impl Element {
    fn owned(self) -> bool {
        matches!(
            self,
            Self::OwnedParameter(_)
                | Self::OwnedRecordApplication(_)
                | Self::OwnedConcreteRecord(_)
                | Self::OwnedEnumApplication(_)
                | Self::OwnedBuiltinEnum(_)
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Type {
    Value(Value),
    Reference { value: Value, kind: BorrowKind },
    Slice { element: Element, kind: BorrowKind },
}
impl Type {
    fn scalar(ty: Ty) -> Self {
        Self::Value(Value::Concrete(ValueTy::Scalar(ty)))
    }
    fn concrete(ty: ParameterTy) -> Self {
        match ty {
            ParameterTy::Value(ty) => Self::Value(Value::concrete(ty)),
            ParameterTy::Reference {
                referent: BorrowedTy::Exact(ty),
                kind,
            } => Self::Reference {
                value: Value::concrete(ValueTy::Owned(ty)),
                kind,
            },
            ParameterTy::Reference {
                referent: BorrowedTy::RecordSlice(id),
                kind,
            } => Self::Slice {
                element: Element::ConcreteRecord(id),
                kind,
            },
            ParameterTy::Reference {
                referent: BorrowedTy::ScalarSlice(element),
                kind,
            } => Self::Slice {
                element: Element::Concrete(element),
                kind,
            },
        }
    }
    fn parameter(self, at: Span) -> Result<ParameterTy, Box<Diagnostic>> {
        Ok(match self {
            Self::Value(Value::Concrete(ty)) => ParameterTy::Value(ty),
            Self::Reference {
                value: Value::Concrete(ValueTy::Owned(AggregateTy::Enum(_))),
                ..
            } => {
                return Err(error(
                    "enum references are not supported by this parameter",
                    at,
                ))
            }
            Self::Reference {
                value: Value::Concrete(ValueTy::Owned(ty)),
                kind,
            } => ParameterTy::Reference {
                referent: BorrowedTy::Exact(ty),
                kind,
            },
            Self::Slice { element, kind } => ParameterTy::Reference {
                referent: element.borrowed(at)?,
                kind,
            },
            _ => {
                return Err(error(
                    "a concrete owned type is required for this reference",
                    at,
                ))
            }
        })
    }
    fn value(self, at: Span) -> Result<Value, Box<Diagnostic>> {
        match self {
            Self::Value(value) => Ok(value),
            _ => Err(error("a reference cannot be used as an owned value", at)),
        }
    }
}

/// Complete additional synchronous roles for vector syntax, call typing,
/// specialization lookup/registration, and freeze. Sequential roles are summed;
/// nested vector calls and constructor frames remain live independently.
#[allow(dead_code)]
struct VectorFrame {
    operation: vector::Operation,
    function: vector::Function,
    pending: Option<vector::Function>,
    signature: vector::Signature,
    abstract_signature: ([Type; 3], Type),
    type_inputs: [Type; 3],
    type_results: [Result<Type, Box<Diagnostic>>; 3],
    actuals: [Option<Type>; 3],
    elements: [Element; 2],
    element_result: Result<Element, Box<Diagnostic>>,
    scalar_result: Result<Ty, Box<Diagnostic>>,
    value: Value,
    value_result: Result<Value, Box<Diagnostic>>,
    syntax: ast::TypeSyntax,
    explicit: Option<&'static [ast::TypeSyntax]>,
    arguments: &'static [Argument],
    argument_iterator: std::slice::Iter<'static, Argument>,
    argument: Option<&'static Argument>,
    keys: &'static [vector::Function],
    key_iterator: std::iter::Enumerate<std::slice::Iter<'static, vector::Function>>,
    selected_key: Option<(usize, &'static vector::Function)>,
    instance_iterator: std::slice::IterMut<'static, Instance>,
    selected_instance: Option<&'static mut Instance>,
    call_iterator: std::slice::IterMut<'static, Call>,
    selected_call: Option<&'static mut Call>,
    rank: Option<usize>,
    rank_lookup_result: Result<Option<usize>, Box<Diagnostic>>,
    rank_result: Result<usize, Box<Diagnostic>>,
    id: DefId,
    id_result: Result<DefId, Box<Diagnostic>>,
    checked_ids: [Option<usize>; 2],
    enum_result: Result<EnumId, Box<Diagnostic>>,
    call: Call,
    paths: [ItemPathRef; 2],
    source_span: Result<Span, Box<Diagnostic>>,
    parameters: &'static [ast::GenericParam],
    parameter_iterator: std::iter::Enumerate<std::slice::Iter<'static, ast::GenericParam>>,
    origins: [Span; 3],
    counts: [usize; 4],
    unit_result: Result<(), Box<Diagnostic>>,
}
const VECTOR_FRAME_BYTES: usize = size_of::<VectorFrame>();

// Local element reference checking owns no new retained generic rows. Its
// separate scratch request covers recursion into the index expression and
// whole-vector source-flow admission, including both return transports.
#[allow(dead_code)]
struct LocalElementBorrowCarriers {
    receiver: &'static mut Walker<'static, 'static>,
    mutable: bool,
    forwarded: bool,
    spans: [Span; 2],
    index: ExprId,
    selected_place: (usize, Type),
    place_return: Result<(usize, Type), Box<Diagnostic>>,
    element: Element,
    ordinal: Type,
    expression_return: Result<Type, Box<Diagnostic>>,
    place: ast::BorrowPlace,
    argument: Argument,
    reference: Type,
    argument_return: Result<Type, Box<Diagnostic>>,
    result: Result<Type, Box<Diagnostic>>,
    caller_result: Result<Type, Box<Diagnostic>>,
    checked_scratch: [Option<usize>; 2],
    admission: Result<(), Box<Diagnostic>>,
}
const LOCAL_ELEMENT_BORROW_BYTES: usize = size_of::<LocalElementBorrowCarriers>();

impl Storage {
    fn enter_element_borrow(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        if self
            .live_after(LOCAL_ELEMENT_BORROW_BYTES)
            .is_none_or(|bytes| bytes > MAX_STORAGE)
        {
            return Err(exhausted(at));
        }
        self.constructor_scratch = self
            .constructor_scratch
            .checked_add(LOCAL_ELEMENT_BORROW_BYTES)
            .ok_or_else(|| exhausted(at))?;
        Ok(())
    }
    fn leave_element_borrow(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        self.constructor_scratch = self
            .constructor_scratch
            .checked_sub(LOCAL_ELEMENT_BORROW_BYTES)
            .ok_or_else(|| bad(at))?;
        Ok(())
    }
    fn enter_vector(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        if self
            .live_after(VECTOR_FRAME_BYTES)
            .is_none_or(|bytes| bytes > MAX_STORAGE)
        {
            return Err(exhausted(at));
        }
        self.constructor_scratch = self
            .constructor_scratch
            .checked_add(VECTOR_FRAME_BYTES)
            .ok_or_else(|| exhausted(at))?;
        Ok(())
    }
    fn leave_vector(&mut self, at: Span) -> Result<(), Box<Diagnostic>> {
        self.constructor_scratch = self
            .constructor_scratch
            .checked_sub(VECTOR_FRAME_BYTES)
            .ok_or_else(|| bad(at))?;
        Ok(())
    }
}

fn vector_rank(
    functions: &[vector::Function],
    key: vector::Function,
    work: &WorkMeter,
    at: Span,
) -> Result<Option<usize>, Box<Diagnostic>> {
    for (rank, candidate) in functions.iter().enumerate() {
        work.debit(1, at, "vector specialization lookup")?;
        if *candidate == key {
            return Ok(Some(rank));
        }
    }
    Ok(None)
}

fn vector_id(users: usize, fixed: usize, rank: usize, at: Span) -> Result<DefId, Box<Diagnostic>> {
    users
        .checked_add(fixed)
        .and_then(|base| base.checked_add(rank))
        .map(DefId)
        .ok_or_else(|| exhausted(at))
}

/// The source checker's abstract relation. Concrete instances are independently
/// compared with the closed catalog by the downstream descriptor proof.
fn vector_signature(
    operation: vector::Operation,
    element: Element,
    grow: EnumId,
) -> ([Type; 3], Type) {
    use vector::Operation::*;
    let unit = Type::scalar(Ty::Unit);
    let count = Type::scalar(Ty::I32);
    let shared = Type::Reference {
        value: Value::Vector(element),
        kind: BorrowKind::Shared,
    };
    let exclusive = Type::Reference {
        value: Value::Vector(element),
        kind: BorrowKind::Exclusive,
    };
    let value = Type::Value(element.value());
    let elements = Type::Slice {
        element,
        kind: BorrowKind::Shared,
    };
    let parameters = match operation {
        New => [unit; 3],
        Len | Capacity => [shared, unit, unit],
        Take => [exclusive, unit, unit],
        TryReserve | Truncate => [exclusive, count, unit],
        TryPush => [exclusive, value, unit],
        TryExtend => [exclusive, elements, unit],
        TryResize => [exclusive, count, value],
    };
    let result = match operation {
        New | Take => Type::Value(Value::Vector(element)),
        Len | Capacity => count,
        Truncate => unit,
        TryReserve | TryPush | TryExtend | TryResize => {
            Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::Enum(grow))))
        }
    };
    (parameters, result)
}

#[derive(Debug, PartialEq, Eq)]
struct Call {
    expression: ExprId,
    template: DefId,
    target: DefId,
    // Keep the imported template independently of its eventual executable ID.
    // A pending vector target is rewritten only after user discovery freezes.
    vector: Option<vector::Function>,
}
#[derive(Debug, PartialEq, Eq)]
struct Instance {
    definition: DefId,
    arguments: Vec<Value>,
    calls: Vec<Call>,
    types: Vec<(Span, Type)>,
    constructors: Vec<(ExprId, Value)>,
    matches: Vec<(Span, Value)>,
    depth: usize,
}
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plan {
    instances: Vec<Instance>,
    ordinary: Vec<Option<DefId>>,
    template_count: usize,
    nominals: Nominals,
    vector_functions: Vec<vector::Function>,
}
impl Plan {
    pub(super) fn vector_functions(&self) -> &[vector::Function] {
        &self.vector_functions
    }
    // Read-only observation; paid query callers must debit each comparison.
    pub(super) fn vector_function_rank(&self, key: vector::Function) -> Option<usize> {
        self.vector_functions
            .iter()
            .position(|candidate| *candidate == key)
    }
    pub(super) fn vector_count(&self) -> usize {
        self.vector_functions.len()
    }
    pub(super) fn vector_function(&self, rank: usize) -> Option<vector::Function> {
        self.vector_functions.get(rank).copied()
    }
    pub(super) fn enum_count(&self) -> usize {
        self.nominals.enum_count()
    }
    pub(super) fn record_count(&self) -> usize {
        self.nominals.record_count()
    }
    pub(super) fn len(&self) -> usize {
        self.instances.len()
    }
    pub(super) fn definition(&self, id: DefId) -> Result<DefId, Box<Diagnostic>> {
        self.instances
            .get(id.0)
            .map(|instance| instance.definition)
            .ok_or_else(|| {
                Diagnostic::new(
                    "E0500",
                    "generics",
                    "invalid generic function identity",
                    None,
                )
            })
    }
    pub(super) fn non_generic(&self, id: DefId) -> Option<DefId> {
        self.ordinary.get(id.0).copied().flatten()
    }
    pub(super) fn build(
        index: &DeclarationIndex<'_>,
        work: &WorkMeter,
        allocator: &mut Allocator,
    ) -> Result<Self, Box<Diagnostic>> {
        authenticate_syntax(index, work, allocator)?;
        let mut storage = Storage {
            bytes: size_of::<Plan>()
                .checked_add(termination::shared_selector_bytes())
                .ok_or_else(|| exhausted(index.sources().eof()))?,
            ..Default::default()
        };
        index.activate_owned_storage(&mut storage, work)?;
        index.record_owned_sources(&mut storage, allocator, work)?;
        let mut plan = Self {
            instances: Vec::new(),
            ordinary: Vec::new(),
            template_count: index.template_function_count(),
            nominals: Nominals::default(),
            vector_functions: Vec::new(),
        };
        let mut nominals = Nominals::default();
        nominals.template_enum_count = index.template_enum_count();
        for id in 0..index.template_record_count() {
            let record = RecordId(id);
            let (key, module) = index.template_record(record)?;
            let program = index.sources().ast(module)?;
            let declaration = &program.records[key.index];
            let parameters = program.generic_parameters(declaration.name);
            validate_parameters(index, work, parameters)?;
            let mut arguments = Vec::new();
            for (position, parameter) in parameters.iter().enumerate() {
                storage.push(
                    &mut arguments,
                    Value::Parameter {
                        position,
                        copy: !parameter.bounds.is_empty(),
                    },
                    allocator,
                    work,
                    parameter.name,
                )?;
            }
            let value = nominals.record(
                index,
                work,
                &mut storage,
                allocator,
                record,
                arguments,
                declaration.name,
                0,
            )?;
            let Value::Record(application) = value else {
                return Err(bad(declaration.name));
            };
            for (position, (field, value)) in declaration
                .fields
                .iter()
                .zip(&nominals.records[application].fields)
                .enumerate()
            {
                if matches!(
                    value,
                    Value::Record(_)
                        | Value::Enumeration(_)
                        | Value::Vector(_)
                        | Value::Concrete(ValueTy::Owned(
                            AggregateTy::Record(_)
                                | AggregateTy::Enum(_)
                                | AggregateTy::ByteBuf
                                | AggregateTy::File
                        ))
                ) {
                    nominals.exposure(
                        index,
                        work,
                        ExposureOwner::Field(FieldId {
                            record,
                            index: position,
                        }),
                        *value,
                        field.ty.span,
                        0,
                    )?;
                }
            }
        }
        for id in 0..index.template_enum_count() {
            let enumeration = EnumId(id);
            let (key, module) = index.template_enumeration(enumeration)?;
            let program = index.sources().ast(module)?;
            let declaration = &program.enums[key.index];
            let parameters = program.generic_parameters(declaration.name);
            validate_parameters(index, work, parameters)?;
            let mut arguments = Vec::new();
            for (position, parameter) in parameters.iter().enumerate() {
                storage.push(
                    &mut arguments,
                    Value::Parameter {
                        position,
                        copy: !parameter.bounds.is_empty(),
                    },
                    allocator,
                    work,
                    parameter.name,
                )?;
            }
            let value = nominals.enumeration(
                index,
                work,
                &mut storage,
                allocator,
                enumeration,
                arguments,
                declaration.name,
                0,
            )?;
            let Value::Enumeration(id) = value else {
                return Err(bad(declaration.name));
            };
            for (variant, payload) in declaration
                .variants
                .iter()
                .zip(&nominals.enumerations[id].variants)
            {
                if let Some(value) = payload {
                    nominals.exposure(
                        index,
                        work,
                        ExposureOwner::Enumeration(enumeration),
                        *value,
                        variant.payload.map_or(variant.name, |payload| payload.span),
                        0,
                    )?;
                }
            }
        }
        // Check definitions with distinct opaque parameters before considering
        // concrete call sites. Scalar instantiations cannot hide invalid moves.
        for id in 0..plan.template_count {
            let definition = DefId(id);
            let (key, module) = index.template_function(definition)?;
            let program = index.sources().ast(module)?;
            let function = &program.functions[key.index];
            let parameters = program.generic_parameters(function.name);
            validate_parameters(index, work, parameters)?;
            storage.push(&mut plan.ordinary, None, allocator, work, function.name)?;
            if parameters.is_empty() {
                let target = DefId(plan.instances.len());
                plan.ordinary[id] = Some(target);
                storage.push(
                    &mut plan.instances,
                    Instance {
                        definition,
                        arguments: Vec::new(),
                        calls: Vec::new(),
                        types: Vec::new(),
                        constructors: Vec::new(),
                        matches: Vec::new(),
                        depth: 0,
                    },
                    allocator,
                    work,
                    function.name,
                )?;
            } else {
                if module == ModuleId(0) && index.sources().text(function.name)? == "main" {
                    return Err(error(
                        "the entry function cannot have type parameters",
                        function.name,
                    ));
                }
                let mut arguments = Vec::new();
                for (position, parameter) in parameters.iter().enumerate() {
                    storage.push(
                        &mut arguments,
                        Value::Parameter {
                            position,
                            copy: !parameter.bounds.is_empty(),
                        },
                        allocator,
                        work,
                        parameter.name,
                    )?;
                }
                Walker::new(
                    index,
                    work,
                    allocator,
                    &mut storage,
                    &mut nominals,
                    None,
                    definition,
                    arguments,
                    None,
                )?
                .check()?;
            }
        }
        let mut next = 0usize;
        while next < plan.instances.len() {
            let definition = plan.instances[next].definition;
            let mut arguments = Vec::new();
            for argument in &plan.instances[next].arguments {
                storage.push(
                    &mut arguments,
                    *argument,
                    allocator,
                    work,
                    index.sources().eof(),
                )?;
            }
            let checked = Walker::new(
                index,
                work,
                allocator,
                &mut storage,
                &mut nominals,
                Some(&mut plan),
                definition,
                arguments,
                Some(DefId(next)),
            )?
            .check()?;
            plan.instances[next].calls = checked.calls;
            plan.instances[next].types = checked.types;
            plan.instances[next].constructors = checked.constructors;
            plan.instances[next].matches = checked.matches;
            next += 1;
        }
        index.freeze_owned_builtin_enum_keys(&nominals, &mut storage, work)?;
        plan.freeze_calls(index, &mut storage, work)?;
        nominals.finish(&mut storage, allocator, work, index.sources().eof())?;
        plan.nominals = nominals;
        index.finish_owned_storage(&storage)?;
        Ok(plan)
    }
    fn register_vector(
        &mut self,
        key: vector::Function,
        storage: &mut Storage,
        allocator: &mut Allocator,
        work: &WorkMeter,
        at: Span,
    ) -> Result<usize, Box<Diagnostic>> {
        storage.enter_vector(at)?;
        let result = (|| {
            work.debit(1, at, "vector specialization admission")?;
            if key.record_id().is_none() && !vector::scalar_admitted(key.element()) {
                return Err(error("vector specialization requires a scalar element", at));
            }
            if let Some(rank) = vector_rank(&self.vector_functions, key, work, at)? {
                return Ok(rank);
            }
            let rank = self.vector_functions.len();
            storage.push(&mut self.vector_functions, key, allocator, work, at)?;
            Ok(rank)
        })();
        storage.leave_vector(at)?;
        result
    }
    fn freeze_calls(
        &mut self,
        index: &DeclarationIndex<'_>,
        storage: &mut Storage,
        work: &WorkMeter,
    ) -> Result<(), Box<Diagnostic>> {
        if !index.builtin_set().process().is_empty() {
            return self.freeze_calls_with_process(index, storage, work);
        }
        if index.owned_vector_builder().is_some() {
            return index.freeze_owned_calls(self, storage, work);
        }
        let at = index.sources().eof();
        // The existing fixed-builtin rewrite does not reserve vector controls
        // or spend vector freeze work when no concrete vector key exists.
        if self.vector_functions.is_empty() {
            let count = self.instances.len();
            for instance in &mut self.instances {
                for call in &mut instance.calls {
                    if call.vector.is_some() {
                        return Err(bad(at));
                    }
                    if call.template.0 >= self.template_count {
                        call.target = DefId(count + call.template.0 - self.template_count);
                    }
                }
            }
            return Ok(());
        }
        storage.enter_vector(at)?;
        let result = (|| {
            let users = self.instances.len();
            let fixed = index.builtin_set().extra_functions();
            let functions = &self.vector_functions;
            for instance in &mut self.instances {
                for call in &mut instance.calls {
                    work.debit(1, at, "vector call identity freeze")?;
                    if let Some(key) = call.vector {
                        if index.vector_template(call.template, work, at)? != Some(key.operation())
                        {
                            return Err(bad(at));
                        }
                        let rank = vector_rank(functions, key, work, at)?.ok_or_else(|| bad(at))?;
                        call.target = vector_id(users, fixed, rank, at)?;
                    } else if call.template.0 >= self.template_count {
                        let rank = call.template.0 - self.template_count;
                        if rank >= fixed
                            || index.vector_template(call.template, work, at)?.is_some()
                        {
                            return Err(bad(at));
                        }
                        call.target = users
                            .checked_add(rank)
                            .map(DefId)
                            .ok_or_else(|| exhausted(at))?;
                    }
                }
            }
            Ok(())
        })();
        storage.leave_vector(at)?;
        result
    }
    fn freeze_calls_with_process(
        &mut self,
        index: &DeclarationIndex<'_>,
        storage: &mut Storage,
        work: &WorkMeter,
    ) -> Result<(), Box<Diagnostic>> {
        let origin = index.sources().eof();
        storage.enter_process(origin)?;
        let result = (|| {
            if index.owned_vector_builder().is_some() {
                return index.freeze_owned_calls(self, storage, work);
            }
            let at = index.sources().eof();
            // The existing fixed-builtin rewrite does not reserve vector controls
            // or spend vector freeze work when no concrete vector key exists.
            if self.vector_functions.is_empty() {
                let count = self.instances.len();
                for instance in &mut self.instances {
                    for call in &mut instance.calls {
                        if let Some(item) = index.process_template(call.template) {
                            if call.vector.is_some() {
                                return Err(bad(at));
                            }
                            call.target = index.frozen_process_id(item, count, 0, 0, work, at)?;
                            continue;
                        }
                        if call.vector.is_some() {
                            return Err(bad(at));
                        }
                        if call.template.0 >= self.template_count {
                            call.target = DefId(count + call.template.0 - self.template_count);
                        }
                    }
                }
                return Ok(());
            }
            storage.enter_vector(at)?;
            let result = (|| {
                let users = self.instances.len();
                let fixed = index.builtin_set().extra_functions();
                let functions = &self.vector_functions;
                for instance in &mut self.instances {
                    for call in &mut instance.calls {
                        work.debit(1, at, "vector call identity freeze")?;
                        if let Some(item) = index.process_template(call.template) {
                            if call.vector.is_some() {
                                return Err(bad(at));
                            }
                            call.target = index.frozen_process_id(
                                item,
                                users,
                                functions.len(),
                                0,
                                work,
                                at,
                            )?;
                            continue;
                        }
                        if let Some(key) = call.vector {
                            if index.vector_template(call.template, work, at)?
                                != Some(key.operation())
                            {
                                return Err(bad(at));
                            }
                            let rank =
                                vector_rank(functions, key, work, at)?.ok_or_else(|| bad(at))?;
                            call.target = vector_id(users, fixed, rank, at)?;
                        } else if call.template.0 >= self.template_count {
                            let rank = call.template.0 - self.template_count;
                            if rank >= fixed
                                || index.vector_template(call.template, work, at)?.is_some()
                            {
                                return Err(bad(at));
                            }
                            call.target = users
                                .checked_add(rank)
                                .map(DefId)
                                .ok_or_else(|| exhausted(at))?;
                        }
                    }
                }
                Ok(())
            })();
            storage.leave_vector(at)?;
            result
        })();
        storage.leave_process(origin)?;
        result
    }

    // Keep the caller's shared storage budget, failure seam and work meter explicit.
    #[allow(clippy::too_many_arguments)]
    fn instantiate(
        &mut self,
        definition: DefId,
        arguments: Vec<Value>,
        depth: usize,
        storage: &mut Storage,
        allocator: &mut Allocator,
        work: &WorkMeter,
        at: Span,
    ) -> Result<DefId, Box<Diagnostic>> {
        let mut specializations = 0usize;
        for (id, instance) in self.instances.iter().enumerate() {
            specializations += usize::from(!instance.arguments.is_empty());
            work.debit((1 + arguments.len()) as u64, at, "generic instance lookup")?;
            if instance.definition == definition && instance.arguments == arguments {
                return Ok(DefId(id));
            }
        }
        if specializations >= MAX_INSTANCES || depth > MAX_DEPTH {
            return Err(exhausted(at));
        }
        let id = DefId(self.instances.len());
        storage.push(
            &mut self.instances,
            Instance {
                definition,
                arguments,
                calls: Vec::new(),
                types: Vec::new(),
                constructors: Vec::new(),
                matches: Vec::new(),
                depth,
            },
            allocator,
            work,
            at,
        )?;
        Ok(id)
    }
}

fn authenticate_syntax(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    allocator: &mut Allocator,
) -> Result<(), Box<Diagnostic>> {
    use crate::frontend::{lexer, parser};
    for module in 0..index.sources().count() {
        let module = ModuleId(module);
        let file = index.sources().file(module)?;
        if file.text().len() > crate::frontend::source::MAX_SOURCE_BYTES {
            return Err(exhausted(file.span(0, 0)));
        }
        let tokens = lexer::lex_current_with_allocator(file, lexer::MAX_TOKENS, allocator)
            .map_err(|failure| failure.diagnostic())?;
        work.debit(
            file.text().len() as u64 + 32 * tokens.len() as u64,
            file.span(0, 0),
            "generic syntax authentication",
        )?;
        let (fresh, _) = parser::parse_typed_counted(
            file,
            tokens,
            parser::SourceMode::ProjectCandidate,
            parser::MAX_NODES,
            allocator,
            &mut Default::default(),
        )
        .map_err(|errors| {
            errors
                .into_iter()
                .next()
                .map(Box::new)
                .unwrap_or_else(|| bad(file.span(0, 0)))
        })?;
        if !index.sources().ast(module)?.syntax_matches(&fresh) {
            return Err(bad(file.span(0, 0)));
        }
    }
    Ok(())
}

fn validate_parameters(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    parameters: &[ast::GenericParam],
) -> Result<(), Box<Diagnostic>> {
    for (position, parameter) in parameters.iter().enumerate() {
        let name = index.sources().text(parameter.name)?;
        work.debit(
            (1 + name.len()) as u64,
            parameter.name,
            "type parameter name",
        )?;
        if matches!(name, "bool" | "char" | "f32" | "f64" | "Copy")
            || ast::IntegerTypeSyntax::from_spelling(name).is_some()
        {
            return Err(error(
                "a type parameter cannot replace a built-in type or bound",
                parameter.name,
            ));
        }
        for earlier in &parameters[..position] {
            work.debit(1, parameter.name, "type parameter uniqueness")?;
            if index.sources().text(earlier.name)? == name {
                return Err(duplicate(parameter.name, earlier.name));
            }
        }
        for (position, bound) in parameter.bounds.iter().enumerate() {
            work.debit(1, parameter.name, "generic bound")?;
            if position != 0
                || !matches!(bound, ast::ItemPath::Unqualified(span) if index.sources().text(*span)? == "Copy")
            {
                return Err(error("unknown or repeated trait bound", parameter.span));
            }
        }
    }
    Ok(())
}

fn syntax_type(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    module: ModuleId,
    declaration: Span,
    arguments: &[Value],
    syntax: ast::TypeSyntax,
) -> Result<Type, Box<Diagnostic>> {
    if let TypeSyntaxKind::GenericSliceReference { mutable, element } = syntax.kind {
        let span = index.sources().path_span(ItemPathRef {
            file: syntax.span.file,
            path: element,
        })?;
        let value = syntax_type(
            index,
            work,
            module,
            declaration,
            arguments,
            ast::TypeSyntax {
                kind: TypeSyntaxKind::Name(element),
                span,
            },
        )?
        .value(span)?;
        return Ok(Type::Slice {
            element: Element::check(value, span)?,
            kind: if mutable {
                BorrowKind::Exclusive
            } else {
                BorrowKind::Shared
            },
        });
    }
    let parameters = index.sources().ast(module)?.generic_parameters(declaration);
    let path = match syntax.kind {
        TypeSyntaxKind::Name(path) => Some((path, None)),
        TypeSyntaxKind::Reference { mutable, referent } => Some((
            referent,
            Some(if mutable {
                BorrowKind::Exclusive
            } else {
                BorrowKind::Shared
            }),
        )),
        _ => None,
    };
    if let Some((ast::ItemPath::Unqualified(name), reference)) = path {
        for (position, parameter) in parameters.iter().enumerate() {
            work.debit(1, syntax.span, "generic type substitution")?;
            if index.sources().text(name)? == index.sources().text(parameter.name)? {
                let value = *arguments.get(position).ok_or_else(|| bad(syntax.span))?;
                return Ok(match reference {
                    None => Type::Value(value),
                    Some(kind) => Type::Reference { value, kind },
                });
            }
        }
    }
    index
        .query(work)
        .parameter_type(module, syntax)
        .map(Type::concrete)
}

impl DeclarationIndex<'_> {
    pub fn template_enum_for_instance(
        &self,
        enumeration: EnumId,
    ) -> Result<EnumId, Box<Diagnostic>> {
        self.generic_plan().map_or(Ok(enumeration), |plan| {
            plan.nominals
                .enum_definition(enumeration, self.sources().eof())
        })
    }
    pub fn ordinary_enum_instance(&self, template: EnumId) -> Result<EnumId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        plan.nominals
            .enumerations
            .iter()
            .find(|enumeration| {
                enumeration.template == template && enumeration.arguments.is_empty()
            })
            .and_then(|enumeration| enumeration.emitted)
            .ok_or_else(|| bad(self.sources().eof()))
    }
    pub fn template_nominal_for_instance(
        &self,
        nominal: NominalId,
    ) -> Result<NominalId, Box<Diagnostic>> {
        Ok(match nominal {
            NominalId::Record(record) => {
                NominalId::Record(self.template_record_for_instance(record)?)
            }
            NominalId::Enum(enumeration) => {
                NominalId::Enum(self.template_enum_for_instance(enumeration)?)
            }
            _ => nominal,
        })
    }
    pub(super) fn generic_enum_payload(&self, variant: VariantId) -> Option<Option<ValueTy>> {
        let plan = self.generic_plan()?;
        if variant.enumeration.0 >= plan.nominals.enum_count() {
            return None;
        }
        Some(
            plan.nominals
                .payload(variant, self.sources().eof())
                .expect("completed source enum application"),
        )
    }
    fn generic_enum_template(
        &self,
        module: ModuleId,
        path: ast::ItemPath,
        name: Span,
        work: &WorkMeter,
    ) -> Result<EnumId, Box<Diagnostic>> {
        let nominal = self.query(work).nominal_type(
            module,
            ItemPathRef {
                file: name.file,
                path,
            },
            TypeContext::Constructor,
        )?;
        let NominalId::Enum(enumeration) = nominal else {
            return Err(error("variant construction requires an enum type", name));
        };
        if enumeration.0 >= self.template_enum_count() {
            return Err(error("this enum does not accept type arguments", name));
        }
        Ok(enumeration)
    }
    pub fn generic_variant_template(
        &self,
        module: ModuleId,
        path: ast::ItemPath,
        name: Span,
        work: &WorkMeter,
    ) -> Result<VariantId, Box<Diagnostic>> {
        let enumeration = self.generic_enum_template(module, path, name, work)?;
        let (key, module) = self.template_enumeration(enumeration)?;
        for (index, variant) in self.sources().ast(module)?.enums[key.index]
            .variants
            .iter()
            .enumerate()
        {
            work.debit(1, name, "generic enum variant lookup")?;
            if self.sources().text(variant.name)? == self.sources().text(name)? {
                return Ok(VariantId { enumeration, index });
            }
        }
        Err(error("unknown enum variant", name))
    }
    /// Resolve the definition, not the local import name or variant order.
    /// Check both payload positions even for an uninstantiated generic body.
    fn propagation_variant(
        &self,
        module: ModuleId,
        application: &ast::GenericArguments,
        success: bool,
        at: Span,
        work: &WorkMeter,
    ) -> Result<VariantId, Box<Diagnostic>> {
        if application.context != ast::GenericArgumentContext::Type {
            return Err(bad(at));
        }
        let enumeration = self.generic_enum_template(module, application.path, at, work)?;
        let (key, owner) = self.template_enumeration(enumeration)?;
        let syntax = self.sources().ast(owner)?;
        let decl = &syntax.enums[key.index];
        let parameters = syntax.generic_parameters(decl.name);
        let invalid = || {
            error("`?` requires Result<T, E> with Ok(T) and Err(E), or Option<T> with Some(T) and None", at)
        };
        let (present, absent) = match (self.sources().text(decl.name)?, parameters.len()) {
            ("Result", 2) => ("Ok", "Err"),
            ("Option", 1) => ("Some", "None"),
            _ => return Err(invalid()),
        };
        if decl.variants.len() != 2 || application.arguments.len() != parameters.len() {
            return Err(invalid());
        }
        let mut selected = None;
        for (index, variant) in decl.variants.iter().enumerate() {
            work.debit(1, at, "propagation variant lookup")?;
            let is_present = match self.sources().text(variant.name)? {
                name if name == present => true,
                name if name == absent => false,
                _ => return Err(invalid()),
            };
            let parameter = parameters.get(usize::from(!is_present));
            match (parameter, variant.payload) {
                (Some(expected), Some(payload))
                    if matches!(payload.kind, ast::ScalarTypeSyntax::Name)
                        && self.sources().text(payload.span)?
                            == self.sources().text(expected.name)? => {}
                (None, None) => (),
                _ => return Err(invalid()),
            }
            if success == is_present && selected.replace(index).is_some() {
                return Err(invalid());
            }
        }
        Ok(VariantId {
            enumeration,
            index: selected.ok_or_else(invalid)?,
        })
    }
    pub fn constructor_template(
        &self,
        module: ModuleId,
        application: &ast::GenericArguments,
        name: Option<Span>,
        at: Span,
        work: &WorkMeter,
    ) -> Result<VariantId, Box<Diagnostic>> {
        match name {
            Some(name) if application.context == ast::GenericArgumentContext::Expression => {
                self.generic_variant_template(module, application.path, name, work)
            }
            None if self.sources().text(at)? == "?" => {
                self.propagation_variant(module, application, false, at, work)
            }
            _ => Err(bad(at)),
        }
    }
    pub fn match_pattern_template(
        &self,
        module: ModuleId,
        arm: &ast::MatchArmSyntax,
        work: &WorkMeter,
    ) -> Result<VariantId, Box<Diagnostic>> {
        match arm.variant {
            ast::MatchPattern::Named(path) => self.query(work).variant(
                module,
                QualifiedPathRef {
                    file: arm.span.file,
                    path,
                },
            ),
            ast::MatchPattern::Residual(id) | ast::MatchPattern::Success(id) => {
                let application = self
                    .sources()
                    .ast(module)?
                    .generic_application(id)
                    .ok_or_else(|| bad(arm.span))?;
                self.propagation_variant(
                    module,
                    application,
                    matches!(arm.variant, ast::MatchPattern::Success(_)),
                    arm.span,
                    work,
                )
            }
        }
    }
    fn lowered_variant(
        &self,
        value: Value,
        template: VariantId,
    ) -> Result<VariantId, Box<Diagnostic>> {
        let plan = self
            .generic_plan()
            .ok_or_else(|| bad(self.sources().eof()))?;
        let ValueTy::Owned(AggregateTy::Enum(enumeration)) =
            plan.nominals.value(value, self.sources().eof())?
        else {
            return Err(bad(self.sources().eof()));
        };
        if self.template_enum_for_instance(enumeration)? != template.enumeration {
            return Err(bad(self.sources().eof()));
        }
        Ok(VariantId {
            enumeration,
            index: template.index,
        })
    }
    pub fn instantiated_variant(
        &self,
        caller: DefId,
        expression: ExprId,
        template: VariantId,
    ) -> Result<VariantId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        let instance = plan
            .instances
            .get(caller.0)
            .ok_or_else(|| bad(self.sources().eof()))?;
        let value = instance
            .constructors
            .iter()
            .find(|(id, _)| *id == expression)
            .map(|(_, value)| *value)
            .ok_or_else(|| bad(self.sources().eof()))?;
        self.lowered_variant(value, template)
    }
    pub fn instantiated_match_variant(
        &self,
        caller: DefId,
        arm: Span,
        template: VariantId,
    ) -> Result<VariantId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        let instance = plan.instances.get(caller.0).ok_or_else(|| bad(arm))?;
        let value = instance
            .matches
            .iter()
            .find(|(span, _)| *span == arm)
            .map(|(_, value)| *value)
            .ok_or_else(|| bad(arm))?;
        self.lowered_variant(value, template)
    }
    pub fn template_record_for_instance(
        &self,
        record: RecordId,
    ) -> Result<RecordId, Box<Diagnostic>> {
        self.generic_plan().map_or(Ok(record), |plan| {
            plan.nominals.template(record, self.sources().eof())
        })
    }
    pub fn record_is_copy(&self, record: RecordId) -> Result<bool, Box<Diagnostic>> {
        self.generic_plan().map_or(Ok(false), |plan| {
            plan.nominals.record_is_copy(record, self.sources().eof())
        })
    }
    pub fn ordinary_record_instance(
        &self,
        template: RecordId,
    ) -> Result<RecordId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        plan.nominals
            .records
            .iter()
            .find(|record| record.template == template && record.arguments.is_empty())
            .and_then(|record| record.emitted)
            .ok_or_else(|| bad(self.sources().eof()))
    }
    pub fn template_field_for_instance(&self, field: FieldId) -> Result<FieldId, Box<Diagnostic>> {
        Ok(FieldId {
            record: self.template_record_for_instance(field.record)?,
            index: field.index,
        })
    }
    pub fn instantiated_record_field(
        &self,
        field: FieldId,
        syntax: ast::TypeSyntax,
        work: &WorkMeter,
    ) -> Result<ParameterTy, Box<Diagnostic>> {
        if let Some(plan) = self.generic_plan() {
            work.debit(1, syntax.span, "instantiated record field")?;
            return plan
                .nominals
                .field(field.record, field.index, syntax.span)
                .map(ParameterTy::Value);
        }
        let (_, module) = self.record(field.record)?;
        self.query(work).parameter_type(module, syntax)
    }
    pub fn source_record_pattern(
        &self,
        caller: DefId,
        span: Span,
        work: &WorkMeter,
    ) -> Result<SourcePattern<'_>, Box<Diagnostic>> {
        let (key, module) = self.function(caller)?;
        let program = self.sources().ast(module)?;
        for block in &program.functions[key.index].blocks {
            for statement in &block.body {
                work.debit(1, span, "record pattern source identity")?;
                if statement.span != span {
                    continue;
                }
                let StmtKind::DestructureRecord {
                    record,
                    fields,
                    rest,
                    init,
                } = &statement.kind
                else {
                    return Err(bad(span));
                };
                let template = self.query(work).record_type(
                    module,
                    ItemPathRef {
                        file: span.file,
                        path: *record,
                    },
                    TypeContext::Value,
                )?;
                let mut initializer = *init;
                let initializer = loop {
                    work.debit(1, span, "record pattern initializer origin")?;
                    let expression = program
                        .expressions
                        .get(initializer.0)
                        .ok_or_else(|| bad(span))?;
                    match expression.kind {
                        ExprKind::Group(inner) => initializer = inner,
                        _ => break expression.span,
                    }
                };
                return Ok((
                    self.instantiated_record_pattern(caller, span, template, work)?,
                    fields,
                    *rest,
                    initializer,
                ));
            }
        }
        Err(bad(span))
    }
    pub fn instantiated_record_pattern(
        &self,
        caller: DefId,
        span: Span,
        template: RecordId,
        work: &WorkMeter,
    ) -> Result<RecordId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        let instance = plan.instances.get(caller.0).ok_or_else(|| bad(span))?;
        work.debit(
            instance.matches.len() as u64 + 1,
            span,
            "record pattern source type",
        )?;
        let value = instance
            .matches
            .iter()
            .find(|(at, _)| *at == span)
            .map(|(_, value)| *value)
            .ok_or_else(|| bad(span))?;
        let ValueTy::Owned(AggregateTy::Record(record)) = plan.nominals.value(value, span)? else {
            return Err(bad(span));
        };
        if self.template_record_for_instance(record)? != template {
            return Err(bad(span));
        }
        Ok(record)
    }
    pub fn instantiated_constructor(
        &self,
        caller: DefId,
        expression: ExprId,
        template: RecordId,
    ) -> Result<RecordId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        let instance = plan
            .instances
            .get(caller.0)
            .ok_or_else(|| bad(self.sources().eof()))?;
        let value = instance
            .constructors
            .iter()
            .find(|(id, _)| *id == expression)
            .map(|(_, value)| *value)
            .ok_or_else(|| bad(self.sources().eof()))?;
        let ValueTy::Owned(AggregateTy::Record(record)) =
            plan.nominals.value(value, self.sources().eof())?
        else {
            return Err(bad(self.sources().eof()));
        };
        if self.template_record_for_instance(record)? != template {
            return Err(bad(self.sources().eof()));
        }
        Ok(record)
    }
    pub fn template_for_instance(&self, function: DefId) -> Result<DefId, Box<Diagnostic>> {
        match self.generic_plan() {
            Some(plan) => plan.definition(function),
            None => Ok(function),
        }
    }
    pub fn is_type_parameter(
        &self,
        function: DefId,
        syntax: ast::TypeSyntax,
    ) -> Result<bool, Box<Diagnostic>> {
        if self.generic_plan().is_none() {
            return Ok(false);
        }
        let (key, module) = self.function(function)?;
        let program = self.sources().ast(module)?;
        let path = match syntax.kind {
            TypeSyntaxKind::Name(path)
            | TypeSyntaxKind::Reference { referent: path, .. }
            | TypeSyntaxKind::GenericSliceReference { element: path, .. } => path,
            _ => return Ok(false),
        };
        let ast::ItemPath::Unqualified(name) = path else {
            return Ok(false);
        };
        let name = self.sources().text(name)?;
        for parameter in program.generic_parameters(program.functions[key.index].name) {
            if self.sources().text(parameter.name)? == name {
                return Ok(true);
            }
        }
        Ok(false)
    }
    pub fn instantiated_parameter(
        &self,
        function: DefId,
        syntax: ast::TypeSyntax,
        work: &WorkMeter,
    ) -> Result<ParameterTy, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            let (_, module) = self.function(function)?;
            return self.query(work).parameter_type(module, syntax);
        };
        let instance = plan
            .instances
            .get(function.0)
            .ok_or_else(|| bad(syntax.span))?;
        work.debit(
            instance.types.len() as u64 + 1,
            syntax.span,
            "instantiated source type",
        )?;
        let ty = instance
            .types
            .iter()
            .find(|(span, _)| *span == syntax.span)
            .map(|(_, ty)| *ty)
            .ok_or_else(|| bad(syntax.span))?;
        plan.nominals.parameter(ty, syntax.span)
    }
    pub fn instantiated_value(
        &self,
        function: DefId,
        syntax: ast::TypeSyntax,
        work: &WorkMeter,
    ) -> Result<ValueTy, Box<Diagnostic>> {
        if self.generic_plan().is_none() {
            let (_, module) = self.function(function)?;
            return self
                .query(work)
                .value_type(module, syntax, TypeContext::Value);
        }
        match self.instantiated_parameter(function, syntax, work)? {
            ParameterTy::Value(ty) => Ok(ty),
            _ => Err(error("a reference type cannot be used here", syntax.span)),
        }
    }
    pub fn instantiated_call(
        &self,
        caller: DefId,
        expression: ExprId,
        template: DefId,
    ) -> Result<DefId, Box<Diagnostic>> {
        let Some(plan) = self.generic_plan() else {
            return Ok(template);
        };
        let instance = plan
            .instances
            .get(caller.0)
            .ok_or_else(|| bad(self.sources().eof()))?;
        let row = instance
            .calls
            .binary_search_by_key(&expression.0, |call| call.expression.0)
            .ok()
            .and_then(|position| instance.calls.get(position))
            .ok_or_else(|| bad(self.sources().eof()))?;
        if row.template != template {
            return Err(bad(self.sources().eof()));
        }
        Ok(row.target)
    }
    pub fn validate_generic_source(&self, work: &WorkMeter) -> Result<(), Box<Diagnostic>> {
        if let Some(plan) = self.generic_plan() {
            let expected = Plan::build(self, work, &mut Allocator::default())?;
            if *plan != expected {
                return Err(bad(self.sources().eof()));
            }
        }
        Ok(())
    }
    pub fn has_generic_instances(&self) -> bool {
        self.generic_plan().is_some()
    }
    pub fn expected_generic_construction(
        &self,
        caller: DefId,
        span: Span,
        work: &WorkMeter,
    ) -> Result<(ValueTy, Option<VariantId>), Box<Diagnostic>> {
        let plan = self.generic_plan().ok_or_else(|| bad(span))?;
        let instance = plan.instances.get(caller.0).ok_or_else(|| bad(span))?;
        let (_, module) = self.template_function(instance.definition)?;
        let ast = self.sources().ast(module)?;
        for (id, value) in &instance.constructors {
            work.debit(1, span, "generic constructor source identity")?;
            let expression = &ast.expressions[id.0];
            if expression.span != span {
                continue;
            }
            let variant = match expression.kind {
                ExprKind::GenericVariant {
                    application,
                    variant,
                    ..
                } => {
                    let application = ast
                        .generic_application(application)
                        .ok_or_else(|| bad(span))?;
                    Some(self.constructor_template(module, application, variant, span, work)?)
                }
                ExprKind::QualifiedValue { path, .. } => Some(self.query(work).variant(
                    module,
                    QualifiedPathRef {
                        file: span.file,
                        path,
                    },
                )?),
                ExprKind::StructLiteral { .. } => None,
                _ => return Err(bad(span)),
            };
            return Ok((
                plan.nominals.value(*value, span)?,
                variant
                    .map(|variant| self.lowered_variant(*value, variant))
                    .transpose()?,
            ));
        }
        Err(bad(span))
    }
    pub fn expected_generic_match(
        &self,
        caller: DefId,
        span: Span,
        work: &WorkMeter,
    ) -> Result<EnumId, Box<Diagnostic>> {
        let plan = self.generic_plan().ok_or_else(|| bad(span))?;
        let instance = plan.instances.get(caller.0).ok_or_else(|| bad(span))?;
        work.debit(
            instance.matches.len() as u64 + 1,
            span,
            "generic match source identity",
        )?;
        let value = instance
            .matches
            .iter()
            .find(|(at, _)| *at == span)
            .map(|(_, value)| *value)
            .ok_or_else(|| bad(span))?;
        match plan.nominals.value(value, span)? {
            ValueTy::Owned(AggregateTy::Enum(enumeration)) => Ok(enumeration),
            _ => Err(bad(span)),
        }
    }
    pub fn expected_generic_call(
        &self,
        caller: DefId,
        span: Span,
        work: &WorkMeter,
    ) -> Result<DefId, Box<Diagnostic>> {
        let plan = self.generic_plan().ok_or_else(|| bad(span))?;
        let instance = plan.instances.get(caller.0).ok_or_else(|| bad(span))?;
        let (_, module) = self.template_function(instance.definition)?;
        let program = self.sources().ast(module)?;
        for call in &instance.calls {
            work.debit(1, span, "generic call source identity")?;
            if program.expressions[call.expression.0].span == span {
                return Ok(call.target);
            }
        }
        Err(bad(span))
    }
}

#[derive(Clone, Copy)]
struct Binding {
    name: Span,
    ty: Type,
    mutable: bool,
    moved: flow::Moved,
}
struct Loan {
    binding: usize,
    kind: BorrowKind,
    path: Span,
}
struct Checked {
    calls: Vec<Call>,
    types: Vec<(Span, Type)>,
    constructors: Vec<(ExprId, Value)>,
    matches: Vec<(Span, Value)>,
}
// Definitions need the moved paths for abstract ownership checks. Concrete
// instances need the selected calls for lowering. Their storage is disjoint
// in time and each vector grows through the same metered allocator.
// An explicit discriminant preserves the historical walker layout even
// when the plan pointer has a niche for the definition case.
#[repr(u8)]
enum WalkMode<'a> {
    Definition {
        moved: Vec<flow::Missing>,
    },
    Instance {
        plan: &'a mut Plan,
        id: DefId,
        calls: Vec<Call>,
    },
}
struct Walker<'a, 's> {
    index: &'a DeclarationIndex<'s>,
    work: &'a WorkMeter,
    allocator: &'a mut Allocator,
    storage: &'a mut Storage,
    nominals: &'a mut Nominals,
    mode: WalkMode<'a>,
    definition: DefId,
    program: &'s ast::Program,
    function: &'s ast::Function,
    module: ModuleId,
    arguments: Vec<Value>,
    bindings: Vec<Binding>,
    types: Vec<(Span, Type)>,
    constructors: Vec<(ExprId, Value)>,
    matches: Vec<(Span, Value)>,
    loans: Vec<Loan>,
    reachable: bool,
    loop_frames: Vec<flow::LoopFrame>,
}

#[derive(Clone, Copy)]
struct Flow {
    falls: bool,
    returns: bool,
    breaks: bool,
    continues: bool,
}
impl Flow {
    const FALL: Self = Self {
        falls: true,
        returns: false,
        breaks: false,
        continues: false,
    };
    fn union(self, other: Self) -> Self {
        Self {
            falls: self.falls || other.falls,
            returns: self.returns || other.returns,
            breaks: self.breaks || other.breaks,
            continues: self.continues || other.continues,
        }
    }
}
impl<'a, 's> Walker<'a, 's> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        index: &'a DeclarationIndex<'s>,
        work: &'a WorkMeter,
        allocator: &'a mut Allocator,
        storage: &'a mut Storage,
        nominals: &'a mut Nominals,
        plan: Option<&'a mut Plan>,
        definition: DefId,
        arguments: Vec<Value>,
        instance: Option<DefId>,
    ) -> Result<Self, Box<Diagnostic>> {
        let (key, module) = index.template_function(definition)?;
        let program = index.sources().ast(module)?;
        Ok(Self {
            index,
            work,
            allocator,
            storage,
            nominals,
            mode: match (plan, instance) {
                (None, None) => WalkMode::Definition { moved: Vec::new() },
                (Some(plan), Some(id)) => WalkMode::Instance {
                    plan,
                    id,
                    calls: Vec::new(),
                },
                _ => return Err(bad(program.functions[key.index].name)),
            },
            definition,
            program,
            function: &program.functions[key.index],
            module,
            arguments,
            bindings: Vec::new(),
            types: Vec::new(),
            constructors: Vec::new(),
            matches: Vec::new(),
            loans: Vec::new(),
            reachable: true,
            loop_frames: Vec::new(),
        })
    }
    fn abstract_body(&self) -> bool {
        matches!(self.mode, WalkMode::Definition { .. })
    }
    fn check(mut self) -> Result<Checked, Box<Diagnostic>> {
        for parameter in &self.function.params {
            let ty = if self.index.owned_vector_builder().is_some() {
                self.signature_ty(parameter.ty)?
            } else {
                self.ty(parameter.ty)?
            };
            self.exposure(ty, parameter.ty.span)?;
            self.bind(parameter.name, ty, false)?;
        }
        let result = if self.index.owned_vector_builder().is_some() {
            self.signature_ty(self.function.result)?
        } else {
            self.ty(self.function.result)?
        };
        self.exposure(result, self.function.result.span)?;
        if self.function.result.named_reference_mode().is_some() {
            returned_path(self.index.sources(), self.program, self.function, self.work)?;
        }
        let flow = self.block(self.function.body, 0)?;
        if flow.falls && self.ty(self.function.result)? != Type::scalar(Ty::Unit) {
            return Err(error("not all paths return a value", self.function.end));
        }
        let mut calls = match self.mode {
            WalkMode::Definition { .. } => Vec::new(),
            WalkMode::Instance { calls, .. } => calls,
        };
        calls.sort_unstable_by_key(|call| call.expression.0);
        if calls
            .windows(2)
            .any(|pair| pair[0].expression == pair[1].expression)
        {
            return Err(bad(self.function.name));
        }
        Ok(Checked {
            calls,
            types: self.types,
            constructors: self.constructors,
            matches: self.matches,
        })
    }
    fn ty(&mut self, syntax: ast::TypeSyntax) -> Result<Type, Box<Diagnostic>> {
        self.work.debit(
            self.types.len() as u64 + 1,
            syntax.span,
            "generic syntax type lookup",
        )?;
        if let Some((_, ty)) = self.types.iter().find(|(span, _)| *span == syntax.span) {
            return Ok(*ty);
        }
        let ty = self.nominals.syntax(
            self.index,
            self.work,
            self.storage,
            self.allocator,
            self.module,
            self.function.name,
            &self.arguments,
            syntax,
            0,
        )?;
        self.storage.push(
            &mut self.types,
            (syntax.span, ty),
            self.allocator,
            self.work,
            syntax.span,
        )?;
        Ok(ty)
    }
    fn signature_ty(&mut self, syntax: ast::TypeSyntax) -> Result<Type, Box<Diagnostic>> {
        #[cfg(test)]
        owned_candidate::record_function_helper(true);
        if self.index.owned_vector_builder().is_none()
            || !matches!(syntax.kind, TypeSyntaxKind::Applied(_))
        {
            return self.ty(syntax);
        }
        self.work.debit(
            self.types.len() as u64 + 1,
            syntax.span,
            "generic signature type lookup",
        )?;
        if let Some((_, ty)) = self.types.iter().find(|(span, _)| *span == syntax.span) {
            return Ok(*ty);
        }
        let ty = self.nominals.function_value_syntax(
            self.index,
            self.work,
            self.storage,
            self.allocator,
            self.module,
            self.function.name,
            &self.arguments,
            syntax,
        )?;
        self.storage.push(
            &mut self.types,
            (syntax.span, ty),
            self.allocator,
            self.work,
            syntax.span,
        )?;
        Ok(ty)
    }
    fn exposure(&self, ty: Type, at: Span) -> Result<(), Box<Diagnostic>> {
        if !self.abstract_body()
            && !self
                .program
                .generic_parameters(self.function.name)
                .is_empty()
        {
            return Ok(());
        }
        let value = match ty {
            Type::Value(value) | Type::Reference { value, .. } => value,
            _ => return Ok(()),
        };
        self.nominals.exposure(
            self.index,
            self.work,
            ExposureOwner::Function(self.definition),
            value,
            at,
            0,
        )
    }
    fn mutable_place(&self, position: usize, at: Span) -> Result<(), Box<Diagnostic>> {
        if self.borrow_conflict(position, true, at)? {
            return Err(error("cannot write a borrowed value", at));
        }
        let binding = self.bindings[position];
        if matches!(
            binding.ty,
            Type::Reference {
                kind: BorrowKind::Exclusive,
                ..
            } | Type::Slice {
                kind: BorrowKind::Exclusive,
                ..
            }
        ) || (matches!(binding.ty, Type::Value(_)) && binding.mutable)
        {
            Ok(())
        } else {
            Err(error("assignment requires mutable access", at))
        }
    }
    fn copy(&self, value: Value) -> bool {
        self.nominals.copy(value)
    }
    fn bind(&mut self, name: Span, ty: Type, mutable: bool) -> Result<(), Box<Diagnostic>> {
        let spelling = self.index.sources().text(name)?;
        for binding in &self.bindings {
            self.work.debit(1, name, "generic local lookup")?;
            if self.index.sources().text(binding.name)? == spelling
                && (spelling != "?" || binding.name == name)
            {
                return Err(duplicate(name, binding.name));
            }
        }
        self.storage.push(
            &mut self.bindings,
            Binding {
                name,
                ty,
                mutable,
                moved: flow::Moved::Available,
            },
            self.allocator,
            self.work,
            name,
        )
    }
    fn local(&self, name: Span) -> Result<usize, Box<Diagnostic>> {
        self.local_path(name, name, false)
    }
    fn local_path(
        &self,
        name: Span,
        path: Span,
        replacing: bool,
    ) -> Result<usize, Box<Diagnostic>> {
        let spelling = self.index.sources().text(name)?;
        for (id, binding) in self.bindings.iter().enumerate().rev() {
            self.work.debit(1, name, "generic local lookup")?;
            if self.index.sources().text(binding.name)? == spelling
                && (spelling != "?" || binding.name == name)
            {
                if self.abstract_body()
                    && self.reachable
                    && self.unavailable(binding.moved, path, replacing)?
                {
                    return Err(error(
                        if self.in_repeated_loop() {
                            "use of a moved value on a previous loop iteration"
                        } else {
                            "use of a moved value in generic function"
                        },
                        name,
                    ));
                }
                return Ok(id);
            }
        }
        if self.index.owned_vector_builder().is_some() {
            return Err(owned_diagnostic::diagnostic(
                "E0200",
                "resolve",
                format_args!("unknown local `{}`", owned_diagnostic::name(spelling)),
                Some(name),
            ));
        }
        Err(error("unknown local variable", name))
    }
    fn expect(&self, actual: Type, expected: Type, at: Span) -> Result<(), Box<Diagnostic>> {
        if actual == expected {
            return Ok(());
        }
        let compatible = match (actual, expected) {
            (
                Type::Reference {
                    value: a,
                    kind: actual_kind,
                },
                Type::Reference {
                    value: b,
                    kind: expected_kind,
                },
            ) => {
                a == b
                    && (actual_kind == BorrowKind::Exclusive || expected_kind == BorrowKind::Shared)
            }
            (
                Type::Reference {
                    value: Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(array))),
                    kind,
                },
                Type::Slice {
                    element,
                    kind: expected,
                },
            ) => {
                Element::Concrete(array.element()) == element
                    && (kind == BorrowKind::Exclusive || expected == BorrowKind::Shared)
            }
            (
                Type::Reference {
                    value: Value::Concrete(ValueTy::Owned(AggregateTy::ByteBuf)),
                    kind,
                },
                Type::Slice {
                    element: Element::Concrete(Ty::U8),
                    kind: expected,
                },
            ) => kind == BorrowKind::Exclusive || expected == BorrowKind::Shared,
            (
                Type::Reference {
                    value: Value::Vector(element),
                    kind,
                },
                Type::Slice {
                    element: expected_element,
                    kind: expected,
                },
            ) => {
                element == expected_element
                    && (kind == BorrowKind::Exclusive || expected == BorrowKind::Shared)
            }
            (
                Type::Slice { element, kind },
                Type::Slice {
                    element: expected,
                    kind: expected_kind,
                },
            ) => {
                element == expected
                    && (kind == BorrowKind::Exclusive || expected_kind == BorrowKind::Shared)
            }
            _ => false,
        };
        if compatible {
            Ok(())
        } else {
            Err(error("generic argument or value type mismatch", at))
        }
    }
    fn snapshot(&mut self) -> Result<Vec<Binding>, Box<Diagnostic>> {
        let mut result = Vec::new();
        for binding in &self.bindings {
            self.storage.push(
                &mut result,
                *binding,
                self.allocator,
                self.work,
                binding.name,
            )?;
        }
        Ok(result)
    }
    fn block(&mut self, id: ast::BodyBlockId, loops: usize) -> Result<Flow, Box<Diagnostic>> {
        let block = &self.function.blocks[id.0];
        let base = self.bindings.len();
        let loan_base = self.loans.len();
        let inherited_reachable = self.reachable;
        let mut flow = Flow::FALL;
        let mut terminal_state = None;
        for (position, statement) in block.body.iter().enumerate() {
            self.reachable = inherited_reachable && flow.falls;
            self.work.debit(1, statement.span, "generic statement")?;
            let next = match &statement.kind {
                StmtKind::DestructureRecord {
                    record,
                    fields,
                    rest,
                    init,
                } => {
                    reject_parameter_base(
                        self.index,
                        self.work,
                        self.module,
                        self.function.name,
                        *record,
                        statement.span,
                    )?;
                    let value = self.expression(*init)?.value(statement.span)?;
                    let Value::Record(application) = value else {
                        return Err(error(
                            "record pattern requires a known owned record",
                            statement.span,
                        ));
                    };
                    let template = self.index.query(self.work).record_type(
                        self.module,
                        ItemPathRef {
                            file: statement.span.file,
                            path: *record,
                        },
                        TypeContext::Value,
                    )?;
                    if self.nominals.records[application].template != template {
                        return Err(error("record pattern type mismatch", statement.span));
                    }
                    let (key, module) = self.index.template_record(template)?;
                    let declaration = &self.index.sources().ast(module)?.records[key.index];
                    if rest.is_none() && fields.len() != declaration.fields.len() {
                        return Err(error(
                            "record pattern must bind every field",
                            statement.span,
                        ));
                    }
                    let mut seen = Vec::new();
                    for _ in &declaration.fields {
                        self.storage.push(
                            &mut seen,
                            false,
                            self.allocator,
                            self.work,
                            statement.span,
                        )?;
                    }
                    for field in fields {
                        self.work.debit(
                            declaration.fields.len() as u64 + 1,
                            field.span,
                            "record pattern field identity",
                        )?;
                        let position = declaration
                            .fields
                            .iter()
                            .position(|member| {
                                self.index.sources().text(member.name).ok()
                                    == self.index.sources().text(field.field).ok()
                            })
                            .ok_or_else(|| error("unknown record pattern field", field.field))?;
                        if seen[position] {
                            return Err(error("duplicate record pattern field", field.field));
                        }
                        seen[position] = true;
                        if !matches!(
                            self.index.query(self.work).field_access(
                                self.module,
                                FieldId {
                                    record: template,
                                    index: position
                                },
                                field.field
                            )?,
                            Access::Allowed
                        ) {
                            return Err(private_field(
                                "record pattern uses a private field",
                                field.field,
                            ));
                        }
                        let ty = Type::Value(self.nominals.records[application].fields[position]);
                        self.bind(field.binding, ty, false)?;
                    }
                    if !self.matches.iter().any(|(span, _)| *span == statement.span) {
                        self.storage.push(
                            &mut self.matches,
                            (statement.span, value),
                            self.allocator,
                            self.work,
                            statement.span,
                        )?;
                    }
                    Flow::FALL
                }
                StmtKind::Let {
                    name,
                    annotation,
                    init,
                    mutable,
                } => {
                    let ty = if matches!(&self.program.expressions[init.0].kind, ExprKind::ArrayLiteral { elements } if elements.is_empty())
                    {
                        let annotation = annotation.ok_or_else(|| {
                            error(
                                "empty array literal requires a local type annotation",
                                statement.span,
                            )
                        })?;
                        let expected = self.ty(annotation)?;
                        if !matches!(expected, Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(array)))) if array.length() == 0)
                        {
                            return Err(error(
                                "empty array annotation requires a zero-length array",
                                annotation.span,
                            ));
                        }
                        expected
                    } else {
                        self.expression(*init)?
                    };
                    let borrowed_call = matches!(ty, Type::Reference { .. })
                        && matches!(
                            self.program.expressions[init.0].kind,
                            ExprKind::Call { .. } | ExprKind::QualifiedValue { args: Some(_), .. }
                        );
                    if !borrowed_call
                        && !matches!(
                            self.program.expressions[init.0].kind,
                            ExprKind::Borrow { .. } | ExprKind::BorrowElement { .. }
                        )
                    {
                        ty.value(statement.span)?;
                    } else if *mutable {
                        return Err(error("reference bindings cannot be reassigned", *name));
                    }
                    let ty = if let Some(annotation) = annotation {
                        let expected = self.ty(*annotation)?;
                        self.expect(ty, expected, annotation.span)?;
                        if let Type::Slice { kind, .. } = expected {
                            if !matches!(ty, Type::Reference { kind: actual, .. } | Type::Slice { kind: actual, .. } if actual == kind)
                            {
                                return Err(error(
                                    "slice binding and initializer require the same borrow mode",
                                    annotation.span,
                                ));
                            }
                            expected
                        } else {
                            ty
                        }
                    } else {
                        ty
                    };
                    self.bind(*name, ty, *mutable)?;
                    Flow::FALL
                }
                StmtKind::Assign { name, value, .. } => {
                    // Assignment is allowed to restore a moved mutable binding.
                    let spelling = self.index.sources().text(*name)?;
                    let position = self
                        .bindings
                        .iter()
                        .position(|binding| {
                            self.index.sources().text(binding.name).ok() == Some(spelling)
                        })
                        .ok_or_else(|| error("unknown assignment target", *name))?;
                    let target = self.bindings[position];
                    if !target.mutable {
                        return Err(error("assignment requires a mutable binding", *name));
                    }
                    if self.borrow_conflict(position, true, *name)? {
                        return Err(error("cannot replace a borrowed value", *name));
                    }
                    let actual = self.expression(*value)?;
                    self.expect(actual, target.ty, *name)?;
                    if self.reachable {
                        self.bindings[position].moved = flow::Moved::Available;
                    }
                    Flow::FALL
                }
                StmtKind::Expr(expression) => {
                    self.expression(*expression)?.value(statement.span)?;
                    Flow::FALL
                }
                StmtKind::Return(expression) => {
                    let ty = if let Some(expression) = expression {
                        self.expression(*expression)?
                    } else {
                        Type::scalar(Ty::Unit)
                    };
                    let expected = self.ty(self.function.result)?;
                    self.expect(ty, expected, statement.span)?;
                    Flow {
                        falls: false,
                        returns: true,
                        breaks: false,
                        continues: false,
                    }
                }
                StmtKind::If {
                    condition,
                    then_block,
                    else_block,
                } => {
                    let condition = self.expression(*condition)?;
                    self.expect(condition, Type::scalar(Ty::Bool), statement.span)?;
                    let before = self.snapshot()?;
                    let then_flow = self.block(*then_block, loops)?;
                    let then_state = self.snapshot()?;
                    self.bindings = before;
                    let else_flow = if let Some(block) = else_block {
                        self.block(*block, loops)?
                    } else {
                        Flow::FALL
                    };
                    if then_flow.falls {
                        for (index, other) in then_state.iter().enumerate() {
                            self.bindings[index].moved = if else_flow.falls {
                                self.join_moves(self.bindings[index].moved, other.moved)?
                            } else {
                                other.moved
                            };
                        }
                    }
                    then_flow.union(else_flow)
                }
                StmtKind::While { condition, body } => {
                    self.check_loop(Some(*condition), *body, loops, statement.span)?
                }
                StmtKind::ForRange {
                    name,
                    start,
                    end,
                    body,
                } => {
                    let item = if let Some(start) = start {
                        let first = self.expression(*start)?;
                        if !matches!(first, Type::Value(Value::Concrete(ValueTy::Scalar(ty))) if ty.integer_bits().is_some())
                        {
                            return Err(error(
                                "range bounds require known integer types",
                                self.program.expressions[start.0].span,
                            ));
                        }
                        let last = self.expression(*end)?;
                        self.expect(last, first, self.program.expressions[end.0].span)?;
                        first
                    } else {
                        let ExprKind::ArrayLength { base } = self.program.expressions[end.0].kind
                        else {
                            return Err(bad(statement.span));
                        };
                        self.work.debit(1, base, "collection element")?;
                        Type::Value(self.element(base)?.value())
                    };
                    let outer = self.bindings.len();
                    self.bind(*name, item, false)?;
                    let flow = self.check_loop(None, *body, loops, statement.span)?;
                    self.bindings.truncate(outer);
                    flow
                }
                StmtKind::Break | StmtKind::Continue => {
                    if loops == 0 {
                        return Err(error("loop transfer outside a loop", statement.span));
                    }
                    self.record_loop_exit(
                        matches!(statement.kind, StmtKind::Break),
                        statement.span,
                    )?;
                    Flow {
                        falls: false,
                        returns: false,
                        breaks: matches!(statement.kind, StmtKind::Break),
                        continues: matches!(statement.kind, StmtKind::Continue),
                    }
                }
                StmtKind::FieldAssign {
                    base, field, value, ..
                } => {
                    let path = Span {
                        start: base.start,
                        ..*field
                    };
                    let position = self.local_path(*base, path, true)?;
                    self.mutable_place(position, path)?;
                    let expected = self.fields(self.bindings[position].ty, *field)?;
                    let actual = self.expression(*value)?;
                    self.expect(actual, expected, statement.span)?;
                    if self.abstract_body() && self.reachable {
                        // The right-hand side may itself have moved this
                        // field, one of its ancestors or the entire owner.
                        let moved = self.bindings[position].moved;
                        if self.unavailable(moved, path, true)? {
                            return Err(error("cannot assign a field of a moved value", path));
                        }
                        self.bindings[position].moved = self.restore_fields(moved, path)?;
                    }
                    Flow::FALL
                }
                StmtKind::IndexAssign { target, value, .. } => {
                    let ExprKind::IndexRead { base, .. } = self.program.expressions[target.0].kind
                    else {
                        return Err(bad(statement.span));
                    };
                    self.mutable_place(self.place(base)?.0, base)?;
                    let expected = self.expression(*target)?;
                    let actual = self.expression(*value)?;
                    self.expect(actual, expected, statement.span)?;
                    Flow::FALL
                }
                StmtKind::Match { scrutinee, arms } => {
                    let (value, at) = match *scrutinee {
                        ast::MatchInput::Binding(name) => {
                            let position = self.local(name)?;
                            let value = self.bindings[position].ty.value(name)?;
                            if self.abstract_body() && self.reachable {
                                self.bindings[position].moved = flow::Moved::Whole;
                            }
                            (value, name)
                        }
                        ast::MatchInput::Value(input) => {
                            let at = self.program.expressions[input.0].span;
                            (self.expression(input)?.value(at)?, at)
                        }
                    };
                    let enumeration = match arms.first() {
                        Some(arm) if matches!(arm.variant, ast::MatchPattern::Residual(_)) => self
                            .nominals
                            .enum_template(value, arm.span)
                            .map_err(|_| error("`?` expects a Result or Option value", arm.span))?,
                        _ => self.nominals.enum_template(value, at)?,
                    };
                    if !self.matches.iter().any(|(span, _)| *span == statement.span) {
                        self.storage.push(
                            &mut self.matches,
                            (statement.span, value),
                            self.allocator,
                            self.work,
                            statement.span,
                        )?;
                    }
                    let before = self.snapshot()?;
                    let mut merged = self.snapshot()?;
                    let mut result = Flow {
                        falls: false,
                        returns: false,
                        breaks: false,
                        continues: false,
                    };
                    let mut seen = [false; crate::frontend::parser::MAX_ENUM_VARIANTS];
                    let mut first_fall = true;
                    for arm in arms {
                        let variant =
                            self.index
                                .match_pattern_template(self.module, arm, self.work)?;
                        if variant.enumeration != enumeration
                            && !matches!(arm.variant, ast::MatchPattern::Named(_))
                        {
                            return Err(error("`?` and the enclosing function must use the same Result or Option definition", arm.span));
                        }
                        if variant.enumeration != enumeration || seen[variant.index] {
                            return Err(error("duplicate or mismatched enum match arm", arm.span));
                        }
                        seen[variant.index] = true;
                        if !self.matches.iter().any(|(span, _)| *span == arm.span) {
                            self.storage.push(
                                &mut self.matches,
                                (arm.span, value),
                                self.allocator,
                                self.work,
                                arm.span,
                            )?;
                        }
                        let payload =
                            self.nominals
                                .variant(self.index, value, variant.index, arm.span)?;
                        self.bindings.clear();
                        for binding in &before {
                            self.storage.push(
                                &mut self.bindings,
                                *binding,
                                self.allocator,
                                self.work,
                                arm.span,
                            )?;
                        }
                        match (arm.binding, payload) {
                            (Some(name), Some(ty)) => self.bind(name, Type::Value(ty), false)?,
                            (None, None) => (),
                            _ => return Err(error("match arm payload binding mismatch", arm.span)),
                        }
                        let flow = self.block(arm.body, loops)?;
                        if flow.falls {
                            for (index, target) in merged.iter_mut().enumerate() {
                                let current = self.bindings[index].moved;
                                target.moved = if first_fall {
                                    current
                                } else {
                                    self.join_moves(target.moved, current)?
                                };
                            }
                            first_fall = false;
                        }
                        result = result.union(flow);
                    }
                    if seen[..self
                        .nominals
                        .variant_count(self.index, value, statement.span)?]
                        .iter()
                        .any(|seen| !seen)
                    {
                        return Err(error("non-exhaustive enum match", statement.span));
                    }
                    self.bindings = merged;
                    result
                }
            };
            if flow.falls {
                flow = Flow {
                    falls: false,
                    ..flow
                }
                .union(next);
                if !flow.falls && position + 1 < block.body.len() {
                    terminal_state = Some(self.snapshot()?);
                }
            }
        }
        if let Some(state) = terminal_state {
            for (binding, terminal) in self.bindings.iter_mut().zip(&state) {
                binding.moved = terminal.moved;
            }
        }
        self.bindings.truncate(base);
        self.loans.truncate(loan_base);
        self.reachable = inherited_reachable;
        Ok(flow)
    }
    fn expression(&mut self, id: ExprId) -> Result<Type, Box<Diagnostic>> {
        let expression = &self.program.expressions[id.0];
        self.work.debit(1, expression.span, "generic expression")?;
        Ok(match &expression.kind {
            ExprKind::GenericVariant {
                application,
                variant,
                args,
            } => {
                let syntax = self
                    .program
                    .generic_application(*application)
                    .ok_or_else(|| bad(expression.span))?;
                reject_parameter_base(
                    self.index,
                    self.work,
                    self.module,
                    self.function.name,
                    syntax.path,
                    expression.span,
                )?;
                let variant = self.index.constructor_template(
                    self.module,
                    syntax,
                    *variant,
                    expression.span,
                    self.work,
                )?;
                self.enum_literal(
                    id,
                    variant,
                    args.as_deref(),
                    Some(&syntax.arguments),
                    expression.span,
                )?
            }
            ExprKind::BorrowElement {
                mutable,
                name,
                forwarded,
                index,
                range_end,
            } => {
                let (mutable, name, forwarded, index, span) =
                    (*mutable, *name, *forwarded, *index, expression.span);
                self.storage.enter_element_borrow(span)?;
                let result = (|| {
                    if let Some(end) = range_end {
                        let kind = if mutable {
                            BorrowKind::Exclusive
                        } else {
                            BorrowKind::Shared
                        };
                        return self.borrow_argument(
                            name,
                            forwarded,
                            Some((index, *end)),
                            kind,
                            &span,
                        );
                    }
                    let (_, target) = self.place(name)?;
                    let element = match target {
                        Type::Value(Value::Vector(element))
                        | Type::Reference {
                            value: Value::Vector(element),
                            ..
                        } if matches!(
                            element,
                            Element::OwnedRecordApplication(_) | Element::OwnedConcreteRecord(_)
                        ) =>
                        {
                            element
                        }
                        _ => return Err(error(
                            "local element references require a concrete non-Copy record vector",
                            span,
                        )),
                    };
                    let ordinal = self.expression(index)?;
                    self.expect(ordinal, Type::scalar(Ty::I32), span)?;
                    let place = if forwarded {
                        ast::BorrowPlace::ForwardedParameter {
                            name,
                            star_span: span,
                        }
                    } else {
                        ast::BorrowPlace::OwnerName(name)
                    };
                    let Type::Reference { kind, .. } = self.argument(&Argument::Borrow {
                        mutable,
                        place,
                        span,
                    })?
                    else {
                        return Err(bad(span));
                    };
                    Ok(Type::Reference {
                        value: element.value(),
                        kind,
                    })
                })();
                self.storage.leave_element_borrow(span)?;
                result?
            }
            ExprKind::Borrow {
                mutable,
                name,
                forwarded,
            } => {
                let place = if *forwarded {
                    ast::BorrowPlace::ForwardedParameter {
                        name: *name,
                        star_span: expression.span,
                    }
                } else {
                    ast::BorrowPlace::OwnerName(*name)
                };
                let borrowed = self.argument(&Argument::Borrow {
                    mutable: *mutable,
                    place,
                    span: expression.span,
                })?;
                if matches!(
                    borrowed,
                    Type::Reference {
                        value: Value::Concrete(
                            ValueTy::Scalar(_) | ValueTy::Owned(AggregateTy::Enum(_))
                        ),
                        ..
                    }
                ) {
                    return Err(error(
                        "local references require an aggregate or a slice",
                        expression.span,
                    ));
                }
                borrowed
            }
            ExprKind::Name(name) => {
                let position = self.local(*name)?;
                let ty = self.bindings[position].ty;
                if let Type::Value(value) = ty {
                    if self.abstract_body() && self.reachable {
                        if self.borrow_conflict(position, !self.copy(value), *name)? {
                            return Err(error("value is borrowed", *name));
                        }
                        if !self.copy(value) {
                            self.bindings[position].moved = flow::Moved::Whole;
                        }
                    }
                }
                ty
            }
            ExprKind::Bool(_) => Type::scalar(Ty::Bool),
            ExprKind::Character(_) => Type::scalar(Ty::Char),
            ExprKind::Number { digits, negative } => {
                self.number(*digits, *negative, Ty::I32)?;
                Type::scalar(Ty::I32)
            }
            ExprKind::I64Number { digits, negative } => {
                self.number(*digits, *negative, Ty::I64)?;
                Type::scalar(Ty::I64)
            }
            ExprKind::IntegerNumber {
                digits,
                negative,
                kind,
            } => {
                let ty = Ty::from_extended_integer(*kind);
                self.number(*digits, *negative, ty)?;
                Type::scalar(ty)
            }
            ExprKind::FloatNumber { digits, kind, .. } => {
                let text = self.index.sources().text(*digits)?;
                let finite = match kind {
                    ast::FloatTypeSyntax::F32 => {
                        text.parse::<f32>().is_ok_and(|value| value.is_finite())
                    }
                    ast::FloatTypeSyntax::F64 => {
                        text.parse::<f64>().is_ok_and(|value| value.is_finite())
                    }
                };
                if !finite {
                    return Err(error(
                        "floating-point literal is outside its finite range",
                        expression.span,
                    ));
                }
                Type::scalar(Ty::from_float(*kind))
            }
            ExprKind::Unit => Type::scalar(Ty::Unit),
            ExprKind::Group(inner) => self.expression(*inner)?,
            ExprKind::Call { callee, args } => {
                let definition = self.index.query(self.work).callee(
                    self.module,
                    ItemPathRef {
                        file: expression.span.file,
                        path: *callee,
                    },
                    false,
                )?;
                self.call(id, definition, args, expression.span)?
            }
            ExprKind::QualifiedValue { path, args } => {
                reject_parameter_base(
                    self.index,
                    self.work,
                    self.module,
                    self.function.name,
                    ast::ItemPath::Absolute(*path),
                    expression.span,
                )?;
                match self.index.query(self.work).qualified_value_endpoint(
                    self.module,
                    QualifiedPathRef {
                        file: expression.span.file,
                        path: *path,
                    },
                )? {
                    QualifiedValueEndpoint::Function(definition) => self.call(
                        id,
                        definition,
                        args.as_deref().unwrap_or(&[]),
                        expression.span,
                    )?,
                    QualifiedValueEndpoint::Variant(variant) => {
                        if self.program.generic_arguments(expression.span).is_some() {
                            return Err(error(
                                "enum variants do not accept function type arguments",
                                expression.span,
                            ));
                        }
                        self.enum_literal(id, variant, args.as_deref(), None, expression.span)?
                    }
                }
            }
            ExprKind::StructLiteral { record, fields } => {
                reject_parameter_base(
                    self.index,
                    self.work,
                    self.module,
                    self.function.name,
                    *record,
                    expression.span,
                )?;
                let path_span = self
                    .program
                    .item_path_span(*record)
                    .ok_or_else(|| bad(expression.span))?;
                let record = self.index.query(self.work).record_type(
                    self.module,
                    ItemPathRef {
                        file: expression.span.file,
                        path: *record,
                    },
                    TypeContext::Constructor,
                )?;
                if self.program.generic_arguments(expression.span).is_none() {
                    if let Some(value) =
                        self.infer_record_constructor(id, record, fields, expression.span)?
                    {
                        return Ok(value);
                    }
                }
                let mut arguments = Vec::new();
                if let Some(explicit) = self.program.generic_arguments(expression.span) {
                    for syntax in explicit {
                        let value = self.ty(*syntax)?.value(syntax.span)?;
                        self.storage.push(
                            &mut arguments,
                            value,
                            self.allocator,
                            self.work,
                            syntax.span,
                        )?;
                    }
                }
                let value = self.nominals.record(
                    self.index,
                    self.work,
                    self.storage,
                    self.allocator,
                    record,
                    arguments,
                    path_span,
                    0,
                )?;
                let Value::Record(application) = value else {
                    return Err(bad(expression.span));
                };
                if !self
                    .constructors
                    .iter()
                    .any(|(expression, _)| *expression == id)
                {
                    self.storage.push(
                        &mut self.constructors,
                        (id, value),
                        self.allocator,
                        self.work,
                        expression.span,
                    )?;
                }
                let (key, module) = self.index.template_record(record)?;
                let declaration = &self.index.sources().ast(module)?.records[key.index];
                if !matches!(
                    self.index.query(self.work).construction_access(
                        self.module,
                        record,
                        expression.span
                    )?,
                    Access::Allowed
                ) {
                    return Err(private_field(
                        "record construction uses a private field",
                        expression.span,
                    ));
                }
                if declaration.fields.len() != fields.len() {
                    return Err(error(
                        "record initializer field count mismatch",
                        expression.span,
                    ));
                }
                for (position, field) in fields.iter().enumerate() {
                    let name = self.index.sources().text(field.name)?;
                    for earlier in &fields[..position] {
                        if self.index.sources().text(earlier.name)? == name {
                            return Err(duplicate(field.name, earlier.name));
                        }
                    }
                    let position = declaration
                        .fields
                        .iter()
                        .position(|candidate| {
                            self.index.sources().text(candidate.name).ok() == Some(name)
                        })
                        .ok_or_else(|| error("unknown record field", field.name))?;
                    let expected = Type::Value(self.nominals.records[application].fields[position]);
                    let actual = self.expression(field.value)?;
                    self.expect(actual, expected, field.span)?;
                }
                Type::Value(value)
            }
            ExprKind::FieldRead { base, field } => self.field(*base, *field)?,
            ExprKind::ArrayLiteral { elements } => {
                if elements.is_empty() {
                    return Err(error(
                        "empty array literal requires a local type annotation",
                        expression.span,
                    ));
                }
                let mut element = None;
                for value in elements {
                    let Type::Value(Value::Concrete(ValueTy::Scalar(ty))) =
                        self.expression(*value)?
                    else {
                        return Err(error(
                            "array elements must have a concrete scalar type",
                            expression.span,
                        ));
                    };
                    if element.is_some_and(|element| element != ty) {
                        return Err(error("array element types differ", expression.span));
                    }
                    element = Some(ty);
                }
                let array = FixedArrayTy::check(element.unwrap_or(Ty::I32), elements.len())
                    .map_err(|_| error("invalid fixed array type", expression.span))?;
                Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(
                    array,
                ))))
            }
            ExprKind::ByteString { length, .. } => {
                Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(
                    FixedArrayTy::check(Ty::U8, usize::from(*length))
                        .map_err(|_| error("invalid byte string type", expression.span))?,
                ))))
            }
            ExprKind::IndexRead { base, index } => {
                let element = self.element(*base)?;
                let index = self.expression(*index)?;
                self.expect(index, Type::scalar(Ty::I32), expression.span)?;
                Type::Value(element.value())
            }
            ExprKind::ArrayLength { base } => {
                self.element(*base)?;
                Type::scalar(Ty::I32)
            }
            ExprKind::Not { operand, .. } => {
                let ty = self.expression(*operand)?;
                self.expect(ty, Type::scalar(Ty::Bool), expression.span)?;
                ty
            }
            ExprKind::Negate { operand, .. } | ExprKind::BitNot { operand, .. } => {
                let ty = self.expression(*operand)?;
                let Type::Value(Value::Concrete(ValueTy::Scalar(scalar))) = ty else {
                    return Err(error(
                        "this operation requires a numeric type bound",
                        expression.span,
                    ));
                };
                if scalar.integer_bits().is_none()
                    && !(scalar.floating() && matches!(expression.kind, ExprKind::Negate { .. }))
                {
                    return Err(error(
                        "numeric operation requires a numeric value",
                        expression.span,
                    ));
                }
                if matches!(expression.kind, ExprKind::Negate { .. })
                    && !scalar.signed_integer()
                    && !scalar.floating()
                {
                    return Err(error(
                        "negation requires a signed numeric type",
                        expression.span,
                    ));
                }
                ty
            }
            ExprKind::Logical { left, right, .. } => {
                let left = self.expression(*left)?;
                let right = self.expression(*right)?;
                self.expect(left, Type::scalar(Ty::Bool), expression.span)?;
                self.expect(right, left, expression.span)?;
                left
            }
            ExprKind::Arithmetic { left, right, .. }
            | ExprKind::Comparison { left, right, .. }
            | ExprKind::Bitwise { left, right, .. } => {
                let left = self.expression(*left)?;
                let right = self.expression(*right)?;
                if matches!(expression.kind, ExprKind::Bitwise { op, .. } if op.shift()) {
                    if !matches!(right, Type::Value(Value::Concrete(ValueTy::Scalar(ty))) if ty.integer_bits().is_some())
                    {
                        return Err(error(
                            "shift count requires a concrete integer",
                            expression.span,
                        ));
                    }
                } else {
                    self.expect(right, left, expression.span)?;
                }
                let Type::Value(Value::Concrete(ValueTy::Scalar(scalar))) = left else {
                    return Err(error(
                        "this operation requires a numeric or comparison type bound",
                        expression.span,
                    ));
                };
                let comparison = matches!(expression.kind, ExprKind::Comparison { .. });
                if scalar.integer_bits().is_none()
                    && !scalar.floating()
                    && !(comparison && matches!(scalar, Ty::Bool | Ty::Char))
                {
                    return Err(error(
                        "operation is not supported by this scalar type",
                        expression.span,
                    ));
                }
                if matches!(expression.kind, ExprKind::Bitwise { .. })
                    && scalar.integer_bits().is_none()
                {
                    return Err(error("bit operations require an integer", expression.span));
                }
                if scalar == Ty::Bool
                    && matches!(expression.kind, ExprKind::Comparison { op, .. } if !matches!(op, ast::ComparisonOp::Equal | ast::ComparisonOp::NotEqual))
                {
                    return Err(error(
                        "ordered comparison requires a numeric or character value",
                        expression.span,
                    ));
                }
                if comparison {
                    Type::scalar(Ty::Bool)
                } else {
                    left
                }
            }
            ExprKind::Conversion { operand, op, .. } => {
                let Type::Value(Value::Concrete(ValueTy::Scalar(input))) =
                    self.expression(*operand)?
                else {
                    return Err(error(
                        "conversion requires a concrete scalar type",
                        expression.span,
                    ));
                };
                let output = match op {
                    ast::ConversionOp::ToU8Checked if input.integer_bits().is_some() => {
                        Some(Ty::U8)
                    }
                    ast::ConversionOp::ToI32 if input == Ty::U8 => Some(Ty::I32),
                    ast::ConversionOp::ToI64 if matches!(input, Ty::U8 | Ty::I32) => Some(Ty::I64),
                    ast::ConversionOp::ToI32Checked if input.integer_bits().is_some() => {
                        Some(Ty::I32)
                    }
                    ast::ConversionOp::ToIntegerChecked(kind) if input.integer_bits().is_some() => {
                        Some(Ty::from_extended_integer(*kind))
                    }
                    _ => input
                        .character_conversion(*op)
                        .or_else(|| input.float_conversion(*op)),
                }
                .ok_or_else(|| error("unsupported scalar conversion", expression.span))?;
                Type::scalar(output)
            }
        })
    }
    fn enum_literal(
        &mut self,
        expression: ExprId,
        variant: VariantId,
        arguments: Option<&[Argument]>,
        explicit: Option<&[ast::TypeSyntax]>,
        at: Span,
    ) -> Result<Type, Box<Diagnostic>> {
        if explicit.is_none() {
            if let Some(value) = self.infer_enum_constructor(expression, variant, arguments, at)? {
                return Ok(value);
            }
        }
        let mut types = Vec::new();
        if let Some(explicit) = explicit {
            for syntax in explicit {
                let value = self.ty(*syntax)?.value(syntax.span)?;
                self.storage
                    .push(&mut types, value, self.allocator, self.work, syntax.span)?;
            }
        }
        let value = if variant.enumeration.0 < self.index.template_enum_count() {
            self.nominals.enumeration(
                self.index,
                self.work,
                self.storage,
                self.allocator,
                variant.enumeration,
                types,
                at,
                0,
            )?
        } else {
            if explicit.is_some() {
                return Err(error("this enum does not accept type arguments", at));
            }
            Value::Concrete(ValueTy::Owned(AggregateTy::Enum(variant.enumeration)))
        };
        let payload = self
            .nominals
            .variant(self.index, value, variant.index, at)?;
        match (payload, arguments) {
            (None, None) => (),
            (Some(expected), Some([Argument::Value(argument)])) => {
                let actual = self.expression(*argument)?;
                if matches!(
                    self.program.expressions[expression.0].kind,
                    ExprKind::GenericVariant { variant: None, .. }
                ) && actual != Type::Value(expected)
                {
                    return Err(error(
                        "`?` requires the same error type as the enclosing function",
                        at,
                    ));
                }
                self.expect(actual, Type::Value(expected), at)?;
            }
            _ => return Err(error("enum variant payload mismatch", at)),
        }
        if !self.constructors.iter().any(|(id, _)| *id == expression) {
            self.storage.push(
                &mut self.constructors,
                (expression, value),
                self.allocator,
                self.work,
                at,
            )?;
        }
        Ok(Type::Value(value))
    }
    fn number(&self, digits: Span, negative: bool, ty: Ty) -> Result<(), Box<Diagnostic>> {
        let magnitude = self
            .index
            .sources()
            .text(digits)?
            .parse::<u128>()
            .map_err(|_| error("integer literal is outside its type range", digits))?;
        let bits = ty.integer_bits().ok_or_else(|| bad(digits))?;
        let limit = if ty.signed_integer() {
            (1u128 << (bits - 1)) - u128::from(!negative)
        } else if negative {
            return Err(error("negative literal requires a signed type", digits));
        } else if bits == 128 {
            u128::MAX
        } else {
            (1u128 << bits) - 1
        };
        if magnitude > limit {
            return Err(error("integer literal is outside its type range", digits));
        }
        Ok(())
    }
    fn field(&mut self, base: Span, fields: Span) -> Result<Type, Box<Diagnostic>> {
        let read = Span {
            start: base.start,
            ..fields
        };
        let position = self.local_path(base, read, false)?;
        let root = self.bindings[position];
        let ty = self.fields(root.ty, fields)?;
        let moving = self.abstract_body() && matches!(ty,Type::Value(value) if !self.copy(value));
        if moving && !matches!(root.ty, Type::Value(_)) {
            return Err(error(
                "cannot move a field out of a borrowed record",
                fields,
            ));
        }
        if self.exclusive_loan(position, read)? {
            return Err(error(
                "record is exclusively borrowed during this call",
                fields,
            ));
        }
        if moving && self.reachable {
            if self.borrow_conflict(position, true, read)? {
                return Err(error("cannot move a borrowed record field", fields));
            }
            self.bindings[position].moved = self.add_move(root.moved, read)?;
        }
        Ok(ty)
    }
    fn fields(&self, mut ty: Type, fields: Span) -> Result<Type, Box<Diagnostic>> {
        let start = self
            .program
            .tokens
            .partition_point(|token| token.span.end <= fields.start);
        for token in self.program.tokens[start..]
            .iter()
            .take_while(|token| token.span.start < fields.end)
            .filter(|token| token.kind == TokenKind::Ident)
        {
            let field = self.index.sources().text(token.span)?;
            self.work
                .debit(1, token.span, "generic record projection")?;
            let record = match ty {
                Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::Record(id))))
                | Type::Reference {
                    value: Value::Concrete(ValueTy::Owned(AggregateTy::Record(id))),
                    ..
                } => id,
                Type::Value(Value::Record(id))
                | Type::Reference {
                    value: Value::Record(id),
                    ..
                } => self.nominals.records[id].template,
                _ => return Err(error("field access requires a known record type", fields)),
            };
            let application = match ty {
                Type::Value(Value::Record(id))
                | Type::Reference {
                    value: Value::Record(id),
                    ..
                } => Some(id),
                _ => None,
            };
            let (key, module) = self.index.template_record(record)?;
            let declaration = &self.index.sources().ast(module)?.records[key.index];
            let (position, member) = declaration
                .fields
                .iter()
                .enumerate()
                .find(|(_, candidate)| {
                    self.index.sources().text(candidate.name).ok() == Some(field)
                })
                .ok_or_else(|| error("unknown record field", fields))?;
            if !matches!(
                self.index.query(self.work).field_access(
                    self.module,
                    FieldId {
                        record,
                        index: position
                    },
                    fields
                )?,
                Access::Allowed
            ) {
                return Err(private_field("field access uses a private field", fields));
            }
            ty = match application {
                Some(id) => Type::Value(self.nominals.records[id].fields[position]),
                None => Type::concrete(
                    self.index
                        .query(self.work)
                        .parameter_type(module, member.ty)?,
                ),
            };
        }
        Ok(ty)
    }
    fn place(&self, path: Span) -> Result<(usize, Type), Box<Diagnostic>> {
        let token = self
            .program
            .tokens
            .binary_search_by_key(&path.start, |token| token.span.start)
            .map_err(|_| bad(path))?;
        let root = self.program.tokens[token];
        if root.kind != TokenKind::Ident || root.span.end > path.end {
            return Err(bad(path));
        }
        let position = self.local_path(root.span, path, false)?;
        let ty = self.fields(
            self.bindings[position].ty,
            Span {
                start: root.span.end,
                ..path
            },
        )?;
        Ok((position, ty))
    }
    fn element(&self, base: Span) -> Result<Element, Box<Diagnostic>> {
        let (position, ty) = self.place(base)?;
        if self.exclusive_loan(position, base)? {
            return Err(error(
                "array is exclusively borrowed during this call",
                base,
            ));
        }
        match ty {
            Type::Slice { element, .. } => Ok(element),
            Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(array))))
            | Type::Reference {
                value: Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(array))),
                ..
            } => Ok(Element::Concrete(array.element())),
            Type::Value(Value::Concrete(ValueTy::Owned(AggregateTy::ByteBuf)))
            | Type::Reference {
                value: Value::Concrete(ValueTy::Owned(AggregateTy::ByteBuf)),
                ..
            } => Ok(Element::Concrete(Ty::U8)),
            Type::Value(Value::Vector(element))
            | Type::Reference {
                value: Value::Vector(element),
                ..
            } => {
                if element.owned() {
                    return Err(error(
                        "owned vector elements must be moved with pop_last",
                        base,
                    ));
                }
                Ok(element)
            }
            _ => Err(error(
                "indexing requires an array, slice, byte buffer or vector",
                base,
            )),
        }
    }
    fn argument(&mut self, argument: &Argument) -> Result<Type, Box<Diagnostic>> {
        let Argument::Borrow {
            mutable,
            place,
            span,
        } = argument
        else {
            let Argument::Value(value) = argument else {
                unreachable!()
            };
            let ty = self.expression(*value)?;
            ty.value(self.program.expressions[value.0].span)?;
            return Ok(ty);
        };
        let kind = if *mutable {
            BorrowKind::Exclusive
        } else {
            BorrowKind::Shared
        };
        let (name, forwarded, range) = match place {
            ast::BorrowPlace::OwnerName(name) => (*name, false, None),
            ast::BorrowPlace::ForwardedParameter { name, .. } => (*name, true, None),
            ast::BorrowPlace::Range {
                name,
                start,
                end,
                star,
            } => (*name, star.is_some(), Some((*start, *end))),
        };
        self.borrow_argument(name, forwarded, range, kind, span)
    }

    fn borrow_argument(
        &mut self,
        name: Span,
        forwarded: bool,
        range: Option<(ExprId, ExprId)>,
        kind: BorrowKind,
        span: &Span,
    ) -> Result<Type, Box<Diagnostic>> {
        let (position, ty) = self.place(name)?;
        let binding = self.bindings[position];
        if kind == BorrowKind::Exclusive
            && ((!forwarded && !binding.mutable)
                || matches!(
                    binding.ty,
                    Type::Reference {
                        kind: BorrowKind::Shared,
                        ..
                    } | Type::Slice {
                        kind: BorrowKind::Shared,
                        ..
                    }
                ))
        {
            return Err(error("exclusive borrow requires mutable access", *span));
        }
        if let Some((start, end)) = range {
            // Forwarding belongs to the root binding, including a projected
            // vector field. Check unused definitions before this early return;
            // keep the existing non-range loan/diagnostic order below.
            if forwarded != matches!(binding.ty, Type::Reference { .. } | Type::Slice { .. }) {
                return Err(error(
                    "borrow requires an owned value or forwarded reference",
                    *span,
                ));
            }
            let element = self.element(name)?;
            let start = self.expression(start)?;
            self.expect(start, Type::scalar(Ty::I32), *span)?;
            let end = self.expression(end)?;
            self.expect(end, Type::scalar(Ty::I32), *span)?;
            self.loan(name, kind, *span)?;
            return Ok(Type::Slice { element, kind });
        }
        self.loan(name, kind, *span)?;
        if forwarded != matches!(binding.ty, Type::Reference { .. } | Type::Slice { .. }) {
            return Err(error(
                "borrow requires an owned value or forwarded reference",
                *span,
            ));
        }
        match ty {
            Type::Value(value) => Ok(Type::Reference { value, kind }),
            Type::Reference { value, .. } if forwarded => Ok(Type::Reference { value, kind }),
            Type::Slice { element, .. } if forwarded => Ok(Type::Slice { element, kind }),
            _ => Err(error(
                "borrow requires an owned value or forwarded reference",
                *span,
            )),
        }
    }
    fn call(
        &mut self,
        expression: ExprId,
        definition: DefId,
        arguments: &[Argument],
        at: Span,
    ) -> Result<Type, Box<Diagnostic>> {
        let before = self.loans.len();
        let result = self.call_inner(expression, definition, arguments, at);
        // A returned loan lives in the receiving block. Generic definitions
        // keep the complete input borrowed until the instance proves a path.
        if !matches!(result, Ok(Type::Reference { .. })) {
            self.loans.truncate(before);
        }
        result
    }
    fn borrow_conflict(
        &self,
        binding: usize,
        write: bool,
        at: Span,
    ) -> Result<bool, Box<Diagnostic>> {
        if self.abstract_body() && self.reachable {
            for loan in &self.loans {
                self.work
                    .debit(1, at, "generic active reference comparison")?;
                if loan.binding == binding
                    && (write || loan.kind == BorrowKind::Exclusive)
                    && self.paths_overlap(loan.path, at)?
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }
    fn exclusive_loan(&self, binding: usize, path: Span) -> Result<bool, Box<Diagnostic>> {
        self.borrow_conflict(binding, false, path)
    }
    fn path_fields(&self, path: Span) -> Result<std::slice::Iter<'_, Token>, Box<Diagnostic>> {
        // Charge a machine-word upper bound before the binary search. The
        // remaining scan visits only this path, including its trivia.
        self.work
            .debit(u64::from(usize::BITS), path, "generic loan path lookup")?;
        let start = self
            .program
            .tokens
            .partition_point(|token| token.span.start < path.start);
        let root = self.program.tokens.get(start).ok_or_else(|| bad(path))?;
        if root.kind != TokenKind::Ident
            || root.span.file != path.file
            || root.span.start != path.start
            || root.span.end > path.end
        {
            return Err(bad(path));
        }
        Ok(self.program.tokens[start + 1..].iter())
    }
    fn next_path_field(
        &self,
        tokens: &mut std::slice::Iter<'_, Token>,
        path: Span,
    ) -> Result<Option<Span>, Box<Diagnostic>> {
        for token in tokens {
            self.work.debit(1, path, "generic loan path token")?;
            if token.span.start >= path.end {
                break;
            }
            if token.span.file != path.file || token.span.end > path.end {
                return Err(bad(path));
            }
            if token.kind == TokenKind::Ident {
                return Ok(Some(token.span));
            }
        }
        Ok(None)
    }
    fn paths_overlap(&self, left: Span, right: Span) -> Result<bool, Box<Diagnostic>> {
        Ok(self.path_order(left, right)?.is_some())
    }
    // Compare the depth of two paths on the same binding. Incomparable
    // paths diverge at a named field and cannot overlap.
    fn path_order(&self, left: Span, right: Span) -> Result<Option<Ordering>, Box<Diagnostic>> {
        if left.file != right.file {
            return Err(bad(right));
        }
        let mut left_tokens = self.path_fields(left)?;
        let mut right_tokens = self.path_fields(right)?;
        loop {
            let left_field = self.next_path_field(&mut left_tokens, left)?;
            let right_field = self.next_path_field(&mut right_tokens, right)?;
            let (left_field, right_field) = match (left_field, right_field) {
                (None, None) => return Ok(Some(Ordering::Equal)),
                (None, Some(_)) => return Ok(Some(Ordering::Less)),
                (Some(_), None) => return Ok(Some(Ordering::Greater)),
                (Some(a), Some(b)) => (a, b),
            };
            if compare_bytes(
                self.index.sources().text(left_field)?,
                self.index.sources().text(right_field)?,
                self.work,
                right,
            )? != Ordering::Equal
            {
                return Ok(None);
            }
        }
    }
    fn loan(&mut self, name: Span, kind: BorrowKind, at: Span) -> Result<(), Box<Diagnostic>> {
        if !self.abstract_body() || !self.reachable {
            return Ok(());
        }
        let binding = self.place(name)?.0;
        for loan in &self.loans {
            self.work
                .debit(1, at, "generic reference acquisition comparison")?;
            if loan.binding == binding
                && (loan.kind == BorrowKind::Exclusive || kind == BorrowKind::Exclusive)
                && self.paths_overlap(loan.path, name)?
            {
                if self.index.owned_vector_builder().is_some() {
                    for path in [name, loan.path] {
                        let mut fields = self.path_fields(path)?;
                        if self.next_path_field(&mut fields, path)?.is_some()
                            && matches!(self.place(path)?.1, Type::Value(Value::Vector(_)))
                        {
                            return Err(diagnostic(
                                "E0311",
                                "generics",
                                "conflicting borrows of the same record field",
                                at,
                            ));
                        }
                    }
                }
                return Err(error("conflicting borrows of the same value", at));
            }
        }
        self.storage.push(
            &mut self.loans,
            Loan {
                binding,
                kind,
                path: name,
            },
            self.allocator,
            self.work,
            at,
        )
    }
    fn call_inner(
        &mut self,
        expression: ExprId,
        definition: DefId,
        arguments: &[Argument],
        at: Span,
    ) -> Result<Type, Box<Diagnostic>> {
        if self.index.owned_vector_builder().is_some() {
            if let Some(operation) = self.index.owned_template(definition, self.work, at)? {
                return self.owned_vector_call(expression, definition, operation, arguments, at);
            }
        }
        if self.index.builtin_set().contains_vector(vector::Item::Vec) {
            if let Some(operation) = self.index.vector_template(definition, self.work, at)? {
                return self.vector_call(expression, definition, operation, arguments, at);
            }
        }
        let explicit = self.program.generic_arguments(at);
        if definition.0 >= self.index.template_function_count() {
            if explicit.is_some() {
                return Err(error("this function does not have type parameters", at));
            }
            let (parameters, result) = self.builtin_signature(definition, at)?;
            if parameters.len() != arguments.len() {
                return Err(error("function argument count mismatch", at));
            }
            for (argument, expected) in arguments.iter().zip(parameters) {
                let actual = self.argument(argument)?;
                self.expect(actual, Type::concrete(expected), at)?;
            }
            if let WalkMode::Instance { calls, .. } = &mut self.mode {
                self.storage.push(
                    calls,
                    Call {
                        expression,
                        template: definition,
                        target: definition,
                        vector: None,
                    },
                    self.allocator,
                    self.work,
                    at,
                )?;
            }
            return Ok(Type::concrete(ParameterTy::Value(result)));
        }
        let (key, module) = self.index.template_function(definition)?;
        let program = self.index.sources().ast(module)?;
        let function = &program.functions[key.index];
        let type_parameters = program.generic_parameters(function.name);
        if explicit.is_some_and(|arguments| arguments.len() != type_parameters.len()) {
            return Err(error("function type argument count mismatch", at));
        }
        if arguments.len() != function.params.len() {
            return Err(error("function argument count mismatch", at));
        }
        let mut inferred = [None; crate::frontend::parser::MAX_PARAMS];
        if let Some(arguments) = explicit {
            for (position, syntax) in arguments.iter().enumerate() {
                inferred[position] = Some(self.ty(*syntax)?.value(syntax.span)?);
            }
        }
        let mut formal_arguments =
            [Value::Concrete(ValueTy::Scalar(Ty::Unit)); crate::frontend::parser::MAX_PARAMS];
        for (position, argument) in formal_arguments[..type_parameters.len()]
            .iter_mut()
            .enumerate()
        {
            *argument = Value::Parameter {
                position,
                copy: !type_parameters[position].bounds.is_empty(),
            };
        }
        for (argument, parameter) in arguments.iter().zip(&function.params) {
            let actual = self.argument(argument)?;
            let formal = if self.index.owned_vector_builder().is_some() {
                self.nominals.function_value_syntax(
                    self.index,
                    self.work,
                    self.storage,
                    self.allocator,
                    module,
                    function.name,
                    &formal_arguments[..type_parameters.len()],
                    parameter.ty,
                )?
            } else {
                self.nominals.syntax(
                    self.index,
                    self.work,
                    self.storage,
                    self.allocator,
                    module,
                    function.name,
                    &formal_arguments[..type_parameters.len()],
                    parameter.ty,
                    0,
                )?
            };
            self.infer(formal, actual, &mut inferred, at)?;
        }
        let mut concrete = Vec::new();
        for (position, parameter) in type_parameters.iter().enumerate() {
            let value = inferred[position]
                .ok_or_else(|| error("cannot infer type parameter from arguments", at))?;
            if !parameter.bounds.is_empty() && !self.copy(value) {
                return Err(error("type argument does not satisfy Copy", at));
            }
            formal_arguments[position] = value;
            if !self.abstract_body() {
                if !self.nominals.concrete(value) {
                    return Err(bad(at));
                }
                self.storage
                    .push(&mut concrete, value, self.allocator, self.work, at)?;
            }
        }
        let result = if self.index.owned_vector_builder().is_some() {
            self.nominals.function_value_syntax(
                self.index,
                self.work,
                self.storage,
                self.allocator,
                module,
                function.name,
                &formal_arguments[..type_parameters.len()],
                function.result,
            )?
        } else {
            self.nominals.syntax(
                self.index,
                self.work,
                self.storage,
                self.allocator,
                module,
                function.name,
                &formal_arguments[..type_parameters.len()],
                function.result,
                0,
            )?
        };
        if let WalkMode::Instance { plan, id, calls } = &mut self.mode {
            let target = if type_parameters.is_empty() {
                plan.non_generic(definition).ok_or_else(|| bad(at))?
            } else {
                let depth = plan.instances.get(id.0).ok_or_else(|| bad(at))?.depth + 1;
                plan.instantiate(
                    definition,
                    concrete,
                    depth,
                    self.storage,
                    self.allocator,
                    self.work,
                    at,
                )?
            };
            self.storage.push(
                calls,
                Call {
                    expression,
                    template: definition,
                    target,
                    vector: None,
                },
                self.allocator,
                self.work,
                at,
            )?;
        }
        Ok(result)
    }
    fn vector_call(
        &mut self,
        expression: ExprId,
        template: DefId,
        operation: vector::Operation,
        arguments: &[Argument],
        at: Span,
    ) -> Result<Type, Box<Diagnostic>> {
        self.storage.enter_vector(at)?;
        let result = self.vector_call_inner(expression, template, operation, arguments, at);
        self.storage.leave_vector(at)?;
        result
    }
    fn vector_call_inner(
        &mut self,
        expression: ExprId,
        template: DefId,
        operation: vector::Operation,
        arguments: &[Argument],
        at: Span,
    ) -> Result<Type, Box<Diagnostic>> {
        self.work.debit(1, at, "vector template call")?;
        if arguments.len() != operation.parameter_count() {
            return Err(error("function argument count mismatch", at));
        }
        let explicit = self.program.generic_arguments(at);
        if explicit.is_some_and(|types| types.len() != 1) {
            return Err(error(
                "vector function requires one element type argument",
                at,
            ));
        }
        let mut element = if let Some(types) = explicit {
            let value = self.ty(types[0])?.value(types[0].span)?;
            let origin = types[0].span;
            let element = if operation == vector::Operation::New {
                self.index
                    .candidate_deferred_element(value, self.nominals, self.work, origin)?
            } else {
                self.index.candidate_element(value, self.nominals, origin)?
            };
            Some(element)
        } else {
            None
        };
        let mut actuals = [None; 3];
        if operation != vector::Operation::New {
            let actual = self.argument(&arguments[0])?;
            let Type::Reference { value, .. } = actual else {
                return Err(error("vector function requires a vector reference", at));
            };
            let inferred = value
                .vector_element()
                .ok_or_else(|| error("vector function requires a vector reference", at))?;
            if element.is_some_and(|explicit| explicit != inferred) {
                return Err(error(
                    "vector element type argument does not match its vector",
                    at,
                ));
            }
            element = Some(inferred);
            actuals[0] = Some(actual);
        }
        let element =
            element.ok_or_else(|| error("cannot infer new element; specify new::<T>", at))?;
        if element.owned() {
            let operation = match operation {
                vector::Operation::New => owned_vector::Operation::New,
                vector::Operation::Len => owned_vector::Operation::Len,
                vector::Operation::Capacity => owned_vector::Operation::Capacity,
                vector::Operation::TryReserve => owned_vector::Operation::TryReserve,
                vector::Operation::Truncate => owned_vector::Operation::Truncate,
                vector::Operation::Take => owned_vector::Operation::Take,
                _ => return Err(error("owned record vectors require push_reserved and pop_last; copying operations remain unavailable", at)),
            };
            return self.owned_vector_selected(
                expression, template, operation, arguments, element, actuals, at,
            );
        }
        let grow = if operation.requires_grow_status() {
            let id = self
                .index
                .experimental_enum_id(experimental::Enumeration::Grow)?;
            self.index.template_enum_for_instance(id)?
        } else {
            // The selected operation never reads a status identity.
            EnumId(0)
        };
        let (parameters, result) = vector_signature(operation, element, grow);
        for (position, argument) in arguments.iter().enumerate() {
            let actual = match actuals[position] {
                Some(actual) => actual,
                None => self.argument(argument)?,
            };
            self.expect(actual, parameters[position], at)?;
        }
        if let WalkMode::Instance { plan, calls, .. } = &mut self.mode {
            let value = element.value();
            let key = match value {
                Value::Concrete(ValueTy::Scalar(ty)) => vector::Function::new(operation, ty),
                Value::Record(_) | Value::Concrete(ValueTy::Owned(AggregateTy::Record(_))) => {
                    vector::Function::record(
                        operation,
                        self.nominals
                            .vector_record_id(value, self.storage, self.work, at)?,
                    )
                }
                _ => None,
            }
            .ok_or_else(|| bad(at))?;
            plan.register_vector(key, self.storage, self.allocator, self.work, at)?;
            self.storage.push(
                calls,
                Call {
                    expression,
                    template,
                    target: DefId(usize::MAX),
                    vector: Some(key),
                },
                self.allocator,
                self.work,
                at,
            )?;
        }
        Ok(result)
    }
    fn infer(
        &self,
        formal: Type,
        actual: Type,
        inferred: &mut [Option<Value>],
        at: Span,
    ) -> Result<(), Box<Diagnostic>> {
        match (formal, actual) {
            (Type::Value(formal), Type::Value(actual)) => {
                self.infer_value(formal, actual, inferred, at, 0)
            }
            (
                Type::Reference {
                    value: formal,
                    kind: expected,
                },
                Type::Reference {
                    value: actual,
                    kind,
                },
            ) if kind == BorrowKind::Exclusive || expected == BorrowKind::Shared => {
                self.infer_value(formal, actual, inferred, at, 0)
            }
            (
                Type::Slice {
                    element: formal,
                    kind: expected,
                },
                Type::Slice {
                    element: actual,
                    kind,
                },
            ) if kind == BorrowKind::Exclusive || expected == BorrowKind::Shared => {
                self.infer_value(formal.value(), actual.value(), inferred, at, 0)
            }
            (
                Type::Slice {
                    element: formal,
                    kind: expected,
                },
                Type::Reference {
                    value: Value::Vector(actual),
                    kind,
                },
            ) if kind == BorrowKind::Exclusive || expected == BorrowKind::Shared => {
                self.infer_value(formal.value(), actual.value(), inferred, at, 0)
            }
            (
                Type::Slice {
                    element: formal,
                    kind: expected,
                },
                Type::Reference {
                    value: Value::Concrete(ValueTy::Owned(AggregateTy::FixedArray(array))),
                    kind,
                },
            ) if kind == BorrowKind::Exclusive || expected == BorrowKind::Shared => self
                .infer_value(
                    formal.value(),
                    Value::Concrete(ValueTy::Scalar(array.element())),
                    inferred,
                    at,
                    0,
                ),
            (
                Type::Slice {
                    element: formal,
                    kind: expected,
                },
                Type::Reference {
                    value: Value::Concrete(ValueTy::Owned(AggregateTy::ByteBuf)),
                    kind,
                },
            ) if kind == BorrowKind::Exclusive || expected == BorrowKind::Shared => self
                .infer_value(
                    formal.value(),
                    Value::Concrete(ValueTy::Scalar(Ty::U8)),
                    inferred,
                    at,
                    0,
                ),
            _ => self.expect(actual, formal, at),
        }
    }
    fn infer_value(
        &self,
        formal: Value,
        actual: Value,
        inferred: &mut [Option<Value>],
        at: Span,
        depth: usize,
    ) -> Result<(), Box<Diagnostic>> {
        if depth > MAX_DEPTH {
            return Err(exhausted(at));
        }
        self.work.debit(1, at, "nominal type inference")?;
        match (formal, actual) {
            (Value::Parameter { position, .. }, value) => {
                if inferred[position].is_some_and(|previous| previous != value) {
                    return Err(error("type parameter inferred as incompatible types", at));
                }
                inferred[position] = Some(value);
                Ok(())
            }
            (Value::Vector(formal), Value::Vector(actual)) => {
                self.infer_value(formal.value(), actual.value(), inferred, at, depth + 1)
            }
            (Value::Record(formal), Value::Record(actual)) => {
                let formal = &self.nominals.records[formal];
                let actual = &self.nominals.records[actual];
                if formal.template != actual.template
                    || formal.arguments.len() != actual.arguments.len()
                {
                    return Err(error("generic nominal type mismatch", at));
                }
                for (formal, actual) in formal.arguments.iter().zip(&actual.arguments) {
                    self.infer_value(*formal, *actual, inferred, at, depth + 1)?;
                }
                Ok(())
            }
            (Value::Enumeration(formal), Value::Enumeration(actual)) => {
                let formal = &self.nominals.enumerations[formal];
                let actual = &self.nominals.enumerations[actual];
                if formal.template != actual.template
                    || formal.arguments.len() != actual.arguments.len()
                {
                    return Err(error("generic nominal type mismatch", at));
                }
                for (formal, actual) in formal.arguments.iter().zip(&actual.arguments) {
                    self.infer_value(*formal, *actual, inferred, at, depth + 1)?;
                }
                Ok(())
            }
            _ if formal == actual => Ok(()),
            _ => Err(error("generic argument or value type mismatch", at)),
        }
    }
    fn builtin_signature(
        &mut self,
        definition: DefId,
        at: Span,
    ) -> Result<(Vec<ParameterTy>, ValueTy), Box<Diagnostic>> {
        if !self.index.builtin_set().process().is_empty() {
            if let Some(item) = self.index.process_template(definition) {
                self.work.debit(1, at, "process generic signature")?;
                if !self.index.builtin_set().process().contains(item) {
                    return Err(bad(at));
                }
                let signature = item.signature();
                let mut parameters = Vec::new();
                for parameter in signature.parameters() {
                    self.storage.push(
                        &mut parameters,
                        *parameter,
                        self.allocator,
                        self.work,
                        at,
                    )?;
                }
                return Ok((parameters, signature.result));
            }
        }
        let rank = definition
            .0
            .checked_sub(self.index.template_function_count())
            .ok_or_else(|| bad(at))?;
        let mut result = None;
        for builtin in BuiltinFunction::ALL {
            if !self.index.builtin_set().contains_function(builtin) {
                continue;
            }
            let id = self.index.builtin_function_id(builtin)?;
            if id.0 - self.index.source_function_count() == rank {
                let enumeration = self.index.builtin_enum_id(match builtin {
                    BuiltinFunction::ReadStdin => BuiltinEnum::ReadStatus,
                    BuiltinFunction::WriteStdout => BuiltinEnum::WriteStatus,
                })?;
                let enumeration = self.index.template_enum_for_instance(enumeration)?;
                let (parameter, ty) = builtin.signature(enumeration);
                let mut parameters = Vec::new();
                self.storage
                    .push(&mut parameters, parameter, self.allocator, self.work, at)?;
                result = Some((parameters, ty));
            }
        }
        for builtin in experimental::Function::ALL {
            if !self
                .index
                .builtin_set()
                .experimental()
                .contains(builtin.item())
            {
                continue;
            }
            let id = self.index.experimental_function_id(builtin)?;
            if id.0 - self.index.source_function_count() == rank {
                let signature = self.index.experimental_signature(builtin)?;
                let mut parameters = Vec::new();
                for parameter in signature.parameters() {
                    self.storage.push(
                        &mut parameters,
                        *parameter,
                        self.allocator,
                        self.work,
                        at,
                    )?;
                }
                let result_ty = match signature.result {
                    ValueTy::Owned(AggregateTy::Enum(id)) => ValueTy::Owned(AggregateTy::Enum(
                        self.index.template_enum_for_instance(id)?,
                    )),
                    _ => signature.result,
                };
                result = Some((parameters, result_ty));
            }
        }
        result.ok_or_else(|| bad(at))
    }
}

mod session {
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
        pub(in crate::frontend) fn capture(
            index: &DeclarationIndex<'_>,
            limit: usize,
        ) -> Option<Self> {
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
}
