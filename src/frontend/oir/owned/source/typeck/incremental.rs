//! Reuse function-local type tables in an interactive build. Resolution,
//! lowering, loan checks, cleanup and the raw verifier still run on this input.
use super::super::{
    budget::MAX_RAW_BYTES,
    program::{check_typed, SourceProgram},
    resolve,
    type_storage::ReusedStorage,
};
use super::{
    check_body, check_ordinary, BodyPaid, DefId, Diagnostic, Function, ResolvedOwnedProgram,
    TypedBody,
};
use crate::frontend::{
    builtin_catalog::BuiltinSet,
    declaration_index::{DeclarationIndex, SessionTypes, WorkMeter},
    oir::FunctionCache,
    project::{budget::Allocator, ModuleId, SyntaxFlavor},
    typeck::Retained,
};
use std::mem::size_of;
use std::ops::Range;

#[derive(Default, Debug, Clone, Copy)]
struct Cost {
    work: u64,
    projections: usize,
}

impl Cost {
    fn read(program: &ResolvedOwnedProgram<'_>) -> Self {
        Self {
            work: program.work().used(),
            projections: program.type_storage_cell().get(),
        }
    }

    fn since(self, start: Self) -> Self {
        Self {
            work: self.work - start.work,
            projections: self.projections - start.projections,
        }
    }

    // If the unchanged function would exceed either limit, check it normally.
    // This preserves the original failing operation and its current source span.
    fn fits(self, current: Self, work_limit: u64) -> bool {
        current
            .work
            .checked_add(self.work)
            .is_some_and(|n| n <= work_limit)
            && current
                .projections
                .checked_add(self.projections)
                .is_some_and(|n| n <= MAX_RAW_BYTES)
    }
}

#[derive(Debug)]
struct Declaration {
    module: ModuleId,
    position: usize,
    body: Range<usize>,
    returns_reference: bool,
    unchanged: bool,
}

#[derive(Debug)]
struct Input {
    declaration: usize,
    cost: Cost,
    paths: usize,
}

#[derive(Debug)]
struct Snapshot {
    flavor: SyntaxFlavor,
    admission: resolve::SourceAdmission,
    paid: bool,
    builtins: BuiltinSet,
    types: SessionTypes,
    text: Vec<u8>,
    declarations: Vec<Declaration>,
    functions: Vec<Input>,
}

fn vector_bytes<T>(v: &Vec<T>) -> usize {
    v.capacity().saturating_mul(size_of::<T>())
}

impl Snapshot {
    fn capture(program: &ResolvedOwnedProgram<'_>, limit: usize) -> Option<Self> {
        let index = program.index();
        let sources = index.sources();
        let count = program.functions().len();
        if count == 0 {
            return None;
        }
        let mut length = 0usize;
        let mut declared = 0usize;
        for ordinal in 0..sources.count() {
            let module = ModuleId(ordinal);
            declared = declared.checked_add(sources.ast(module).ok()?.functions.len())?;
            let file = sources.file(module).ok()?;
            length = length.checked_add(file.text().len())?.checked_add(1)?;
        }
        let bytes = size_of::<OwnedCache>()
            .checked_add(count.checked_mul(size_of::<Input>() + size_of::<TypedBody>())?)?
            .checked_add(declared.checked_mul(size_of::<Declaration>())?)?
            .checked_add(length)?;
        let types = SessionTypes::capture(index, limit.checked_sub(bytes)?)?;
        let mut text = Vec::new();
        text.try_reserve_exact(length).ok()?;
        let mut declarations = Vec::new();
        declarations.try_reserve_exact(declared).ok()?;
        for ordinal in 0..sources.count() {
            let module = ModuleId(ordinal);
            let source = sources.file(module).ok()?;
            let ast = sources.ast(module).ok()?;
            let base = text.len();
            text.extend_from_slice(source.text().as_bytes());
            // Separate UTF-8 sources even when an edit moves a declaration.
            text.push(0xff);
            for (position, function) in ast.functions.iter().enumerate() {
                let span = function.blocks.get(function.body.0)?.span;
                let body = base.checked_add(span.start)?..base.checked_add(span.end)?;
                if span.start >= span.end
                    || span.end > source.text().len()
                    || declarations
                        .last()
                        .is_some_and(|prior: &Declaration| prior.body.end > body.start)
                {
                    return None;
                }
                declarations.push(Declaration {
                    module,
                    position,
                    body,
                    returns_reference: function.result.named_reference_mode().is_some(),
                    unchanged: false,
                });
            }
        }
        // A generic declaration can have no executable instance or many.
        // Never infer its ordinal from the array of concrete functions.
        let mut functions = Vec::new();
        functions.try_reserve_exact(count).ok()?;
        for (ordinal, resolved) in program.functions().iter().enumerate() {
            let id = DefId(ordinal);
            let declaration = index.template_for_instance(id).ok()?.0;
            let template = declarations.get(declaration)?;
            let (key, owner) = index.function(id).ok()?;
            let function = sources.ast(owner).ok()?.functions.get(key.index)?;
            let span = function.blocks.get(function.body.0)?.span;
            if key.index != template.position
                || key.file != span.file
                || owner != template.module
                || resolved.id != id
                || span.file != resolved.end.file
                || span.end != resolved.end.end
            {
                return None;
            }
            functions.push(Input {
                declaration,
                cost: Cost::default(),
                paths: 0,
            });
        }
        Some(Self {
            flavor: sources.flavor(),
            admission: program.admission(),
            paid: resolve::requires_paid_source(index),
            builtins: index.builtin_set(),
            types,
            text,
            declarations,
            functions,
        })
    }

    // Package roots, aliases, dependencies and paths are already bound by
    // the build session. Check the other declaration bytes once per template.
    // A returned borrow is projected at the call site, so its selector must
    // remain unchanged too.
    fn compatible(&mut self, old: &Self) -> bool {
        if self.flavor != old.flavor
            || self.admission != old.admission
            || self.paid != old.paid
            || self.builtins != old.builtins
            || self.types != old.types
            || self.declarations.len() != old.declarations.len()
            || self.functions.len() != old.functions.len()
        {
            return false;
        }
        let (mut start, mut old_start) = (0, 0);
        for (current, prior) in self.declarations.iter_mut().zip(&old.declarations) {
            current.unchanged = self.text[current.body.clone()] == old.text[prior.body.clone()];
            if current.module != prior.module
                || current.position != prior.position
                || current.returns_reference != prior.returns_reference
                || self.text[start..current.body.start] != old.text[old_start..prior.body.start]
                || (current.returns_reference && !current.unchanged)
            {
                return false;
            }
            start = current.body.end;
            old_start = prior.body.end;
        }
        self.text[start..] == old.text[old_start..]
    }
}

#[derive(Debug)]
pub(in crate::frontend) struct OwnedCache {
    source: Snapshot,
    bodies: Vec<TypedBody>,
    retained: usize,
}

impl Retained for OwnedCache {
    fn bytes(&self) -> usize {
        self.retained
    }
}

struct Prior {
    source: Snapshot,
    bodies: std::vec::IntoIter<TypedBody>,
}

pub(super) struct Session {
    current: Snapshot,
    previous: Option<Prior>,
    reused: usize,
    pub(super) transferred: ReusedStorage,
}

impl Session {
    fn new(
        program: &ResolvedOwnedProgram<'_>,
        limit: usize,
        cache: Option<Box<OwnedCache>>,
    ) -> Option<Self> {
        let mut current = Snapshot::capture(program, limit)?;
        let previous = cache
            .filter(|old| {
                old.bodies.len() == current.functions.len() && current.compatible(&old.source)
            })
            .map(|old| Prior {
                source: old.source,
                bodies: old.bodies.into_iter(),
            });
        Some(Self {
            current,
            previous,
            reused: 0,
            transferred: ReusedStorage::default(),
        })
    }

    pub(super) fn check(
        &mut self,
        program: &ResolvedOwnedProgram<'_>,
        function: &Function,
        mut paid: Option<&mut BodyPaid<'_>>,
    ) -> Result<TypedBody, Box<Diagnostic>> {
        let ordinal = function.id.0;
        let key = &mut self.current.functions[ordinal];
        let start = Cost::read(program);
        if let Some(previous) = &mut self.previous {
            let old = &previous.source.functions[ordinal];
            let body = previous.bodies.next().expect("one typed body per function");
            if key.declaration == old.declaration
                && self.current.declarations[key.declaration].unchanged
                && body.expressions.len() == function.expressions.len()
                && body.bindings.len() == function.bindings.len()
                && body.block_flows.len() == function.blocks.len()
                && old.cost.fits(start, program.work().limit())
            {
                if let Some(context) = paid.as_deref_mut() {
                    context.quota.transfer(
                        &mut self.transferred,
                        old.paths,
                        old.cost.projections,
                        function.end,
                    )?;
                }
                program.admit_projection_metadata(old.cost.projections, function.end)?;
                program
                    .work()
                    .debit(old.cost.work, function.end, "cached function types")?;
                key.cost = old.cost;
                key.paths = old.paths;
                self.reused += 1;
                return Ok(body);
            }
        }
        let paths = paid.as_ref().map_or(0, |c| c.observed.path_vectors);
        let result = check_body(program, function, paid.as_deref_mut())?;
        key.paths = paid.map_or(0, |c| c.observed.path_vectors - paths);
        key.cost = Cost::read(program).since(start);
        Ok(result)
    }

    fn finish(self, bodies: Vec<TypedBody>, limit: usize) -> Option<Box<OwnedCache>> {
        let mut retained = size_of::<OwnedCache>();
        let mut add = |n| retained = retained.saturating_add(n);
        add(vector_bytes(&self.current.text));
        add(vector_bytes(&self.current.functions));
        add(vector_bytes(&self.current.declarations));
        add(self.current.types.bytes());
        add(vector_bytes(&bodies));
        for body in &bodies {
            add(vector_bytes(&body.expressions));
            add(vector_bytes(&body.bindings));
            add(vector_bytes(&body.block_flows));
            add(vector_bytes(&body.projections));
            add(vector_bytes(&body.statement_projections));
            add(vector_bytes(&body.borrow_projections));
            for row in &body.statement_projections {
                add(vector_bytes(row));
            }
            for projection in body
                .projections
                .iter()
                .chain(body.statement_projections.iter().flatten())
                .flatten()
            {
                add(vector_bytes(&projection.path));
            }
            for borrow in &body.borrow_projections {
                add(vector_bytes(&borrow.projection.path));
            }
        }
        (retained <= limit).then(|| {
            Box::new(OwnedCache {
                source: self.current,
                bodies,
                retained,
            })
        })
    }
}

/// Only a public build request can open a session. Resolution, current-source
/// admission and the complete HIR preflight precede capture of a paid input.
pub(in crate::frontend::oir) struct Pending {
    limit: usize,
    previous: Option<Box<OwnedCache>>,
    active: Option<Session>,
}

impl Pending {
    pub(in crate::frontend::oir) fn take(cache: &mut FunctionCache) -> Self {
        let (limit, previous) = cache.take_owned();
        Self {
            limit,
            previous,
            active: None,
        }
    }

    // Only invoked after association, ownership verification and successful
    // construction of the current executable body. A failed request drops it.
    pub(in crate::frontend::oir) fn retain(
        self,
        typed: super::TypedOwnedProgram<'_>,
        cache: &mut FunctionCache,
    ) {
        if let Some(session) = self.active {
            let reused = session.reused;
            cache.retain_owned(session.finish(typed.bodies, self.limit), reused);
        }
    }

    pub(super) fn start(&mut self, program: &ResolvedOwnedProgram<'_>) -> Option<&mut Session> {
        self.active = Session::new(program, self.limit, self.previous.take());
        self.active.as_mut()
    }
}

pub(in crate::frontend::oir) fn check_index_session<'s>(
    index: &'s DeclarationIndex<'s>,
    work: &'s WorkMeter,
    allocator: &mut Allocator,
    cache: &mut FunctionCache,
) -> Result<(SourceProgram, Option<DefId>), Vec<Diagnostic>> {
    if !resolve::requires_paid_source(index) {
        return check_session(resolve::resolve_project(index, work)?, cache);
    }
    let mut request = Pending::take(cache);
    let typed = resolve::type_enum_session(index, work, allocator, Some(&mut request))?;
    verified(typed, request, cache)
}

fn check_session(
    program: ResolvedOwnedProgram<'_>,
    cache: &mut FunctionCache,
) -> Result<(SourceProgram, Option<DefId>), Vec<Diagnostic>> {
    let mut request = Pending::take(cache);
    let session = request.start(&program);
    let typed = check_ordinary(program, session)?;
    verified(typed, request, cache)
}

fn verified(
    typed: super::TypedOwnedProgram<'_>,
    request: Pending,
    cache: &mut FunctionCache,
) -> Result<(SourceProgram, Option<DefId>), Vec<Diagnostic>> {
    let entry = typed.entry();
    let verified = check_typed(&typed)?;
    request.retain(typed, cache);
    Ok((verified, entry))
}

#[cfg(test)]
mod tests {
    use super::super::super::resolve;
    use super::*;
    use crate::frontend::{
        declaration_index::{self as index, IndexLimits, SourceOwner, WorkMeter},
        lexer, parser,
        project::budget::Allocator,
        source::{SourceMap, SourceView},
    };

    const PROGRAM: &str = "struct Point{x:i32}struct Pair{a:Point,b:Point}
fn get(p:&Pair)->i32{return p.a.x;}
fn price()->i32{return 7;}
fn main()->i32{let pair=Pair{a:Point{x:1},b:Point{x:2}};return get(&pair)+price();}";

    fn build(
        text: &str,
        cache: &mut FunctionCache,
        limit: usize,
        work_limit: u64,
    ) -> Result<u64, Vec<Diagnostic>> {
        cache.begin(limit);
        let mut sources = SourceMap::new();
        let id = sources.add("rates.ox".into(), text.into());
        let file = sources.get(id);
        let mut allocator = Allocator::default();
        let (ast, _) = parser::parse_typed_counted(
            file,
            lexer::lex(file).unwrap(),
            parser::SourceMode::OwnedCandidate,
            parser::MAX_NODES,
            &mut allocator,
            &mut Default::default(),
        )
        .unwrap();
        let owner = SourceOwner::original(file, &ast, SourceView::Map(&sources)).unwrap();
        let work = WorkMeter::default();
        let originals =
            index::collect_originals(owner, IndexLimits::default(), &work, &mut allocator)
                .map_err(|e| vec![*e])?;
        let index = originals.finish(&work, &mut allocator)?;
        if resolve::requires_paid_source(&index) {
            let before = work.used();
            let padding = (work.limit() - before).saturating_sub(work_limit);
            work.debit(padding, ast.functions[0].name, "prior work")
                .map_err(|e| vec![*e])?;
            check_index_session(&index, &work, &mut allocator, cache)?;
            return Ok(work.used() - before - padding);
        }
        let resolved = resolve::resolve_project(&index, &work)?;
        // Index construction reserves a worst-case allowance independently
        // of its final usage. Exercise the exact boundary at type checking.
        let before_types = work.used();
        let padding = (work.limit() - before_types).saturating_sub(work_limit);
        work.debit(padding, ast.functions[0].name, "prior work")
            .map_err(|e| vec![*e])?;
        check_session(resolved, cache)?;
        Ok(work.used() - before_types - padding)
    }

    #[test]
    fn enum_edits_transfer_whole_partitions_and_keep_fresh_work_and_diagnostics() {
        let mut cache = FunctionCache::default();
        let source = format!("enum Fee{{Free,Price(i32)}}{PROGRAM}");
        let price = source.replace(
            "return 7;",
            "let fee=Fee::Price(8);match fee{Fee::Free=>{return 0;},Fee::Price(n)=>{return n;},}",
        );
        let changed = price.replace("Price(8)", "Price(9)");
        let cold = build(&source, &mut cache, MAX_RAW_BYTES, u64::MAX).unwrap();
        assert_eq!(cache.reused(), 0);
        let stored = cache.take_owned().1.unwrap();
        assert!(stored.source.paid);
        assert!(stored.source.functions.iter().any(|f| f.paths > 0));
        let exact = stored.bytes();
        cache.retain_owned(Some(stored), 0);
        assert_eq!(build(&source, &mut cache, exact, u64::MAX).unwrap(), cold);
        assert_eq!(cache.reused(), 3);

        let mut update = |text: &str| {
            let fresh = build(text, &mut FunctionCache::default(), 0, u64::MAX);
            let result = build(text, &mut cache, MAX_RAW_BYTES, u64::MAX);
            assert_eq!(format!("{result:?}"), format!("{fresh:?}"));
            (result.is_ok(), cache.reused())
        };
        assert_eq!(update(&price), (true, 2));
        assert_eq!(update(&changed), (true, 2));
        assert_eq!(
            update(&changed.replace("Free,Price(i32)", "Price(i32),Free")),
            (true, 0)
        );
        assert_eq!(update(&changed), (true, 0));
        assert_eq!(
            update(&changed.replace("Price(9)", "Price(true)")),
            (false, 0)
        );
        assert_eq!(update(&changed), (true, 0));
        assert_eq!(
            update(&changed.replace("return get", "let old=pair;return get")),
            (false, 0)
        );
        assert_eq!(update(&source), (true, 0));
        assert_eq!(update(PROGRAM), (true, 0));
        assert_eq!(update(&source), (true, 0));

        // A short budget must fail at the same current operation even if
        // another build already typed every body.
        for budget in [cold - 1, cold / 2, 1] {
            build(&source, &mut cache, exact, u64::MAX).unwrap();
            let error = build(&source, &mut cache, exact, budget).unwrap_err();
            let fresh = build(&source, &mut FunctionCache::default(), 0, budget).unwrap_err();
            assert_eq!(format!("{error:?}"), format!("{fresh:?}"));
        }
    }

    #[test]
    fn changing_the_first_or_last_range_loop_rechecks_the_typing_policy() {
        let mut cache = FunctionCache::default();
        let with_loop = PROGRAM.replace("return 7;", "let mut n=0;for i in 0..5{n=n+i;}return n;");
        for (text, expected) in [(PROGRAM, 0), (&with_loop, 0), (&with_loop, 3), (PROGRAM, 0)] {
            build(text, &mut cache, MAX_RAW_BYTES, u64::MAX).unwrap();
            assert_eq!(cache.reused(), expected);
        }
    }

    #[test]
    fn specialized_type_tables_are_charged_and_old_instances_cannot_alias_new_ones() {
        let original = "struct Cell<T>{value:T}
fn id<T>(x:T)->T{return x;}
fn price()->i32{return 40;}
fn main()->i32{
    let product=Cell::<i32>{value:id(price())};
    let flag=Cell::<bool>{value:id(true)};
    if flag.value{return product.value+2;}
    return 0;
}";
        let edited = original.replace("return 40;", "return 51;");
        let other = edited
            .replace("Cell::<bool>{value:id(true)}", "Cell::<u8>{value:id(7u8)}")
            .replace("if flag.value{", "if flag.value==7u8{");
        let mut cache = FunctionCache::default();
        let cold = build(original, &mut cache, MAX_RAW_BYTES, u64::MAX).unwrap();
        let saved = cache.take_owned().1.unwrap();
        assert!(saved.source.types.bytes() > 0);
        assert_eq!(saved.source.functions.len(), 4);
        assert_eq!(saved.source.declarations.len(), 3);
        let exact = saved.bytes();
        cache.retain_owned(Some(saved), 0);
        assert_eq!(build(original, &mut cache, exact, u64::MAX).unwrap(), cold);
        assert_eq!(cache.reused(), 4);
        assert_eq!(
            build(original, &mut cache, exact - 1, u64::MAX).unwrap(),
            cold
        );
        assert_eq!(cache.reused(), 0);
        assert!(cache.take_owned().1.is_none());

        for (source, expected) in [(original, 0), (&edited, 3), (&other, 0), (&edited, 0)] {
            let actual = build(source, &mut cache, MAX_RAW_BYTES, u64::MAX).unwrap();
            assert_eq!(cache.reused(), expected);
            let fresh = build(source, &mut FunctionCache::default(), 0, u64::MAX).unwrap();
            assert_eq!(actual, fresh);
        }
    }

    #[test]
    fn type_tables_fit_at_the_retained_size_and_replay_the_original_cost() {
        let mut cache = FunctionCache::default();
        let cold = build(PROGRAM, &mut cache, MAX_RAW_BYTES, u64::MAX).unwrap();
        assert_eq!(cache.reused(), 0);
        let saved = cache.take_owned().1.unwrap();
        let bytes = saved.bytes();
        assert!(saved
            .source
            .functions
            .iter()
            .any(|i| i.cost.projections > 0));
        assert!(saved.source.functions.iter().any(|i| i.cost.work > 0));
        cache.retain_owned(Some(saved), 0);
        assert_eq!(build(PROGRAM, &mut cache, bytes, cold).unwrap(), cold);
        assert_eq!(cache.reused(), 3);
        assert_eq!(build(PROGRAM, &mut cache, bytes - 1, cold).unwrap(), cold);
        assert_eq!(cache.reused(), 0);
        assert!(cache.take_owned().1.is_none());

        build(PROGRAM, &mut cache, bytes, cold).unwrap();
        let error = build(PROGRAM, &mut cache, bytes, cold - 1).unwrap_err();
        let reference = build(PROGRAM, &mut FunctionCache::default(), 0, cold - 1).unwrap_err();
        assert_eq!(format!("{error:?}"), format!("{reference:?}"));
        assert_eq!(cache.reused(), 0);
        assert!(cache.take_owned().1.is_none());
        let current = Cost {
            work: 11,
            projections: MAX_RAW_BYTES - 5,
        };
        assert!(Cost {
            work: 2,
            projections: 5
        }
        .fits(current, 13));
        assert!(!Cost {
            work: 2,
            projections: 6
        }
        .fits(current, 13));
        assert!(!Cost {
            work: 3,
            projections: 5
        }
        .fits(current, 13));
        assert!(!Cost {
            work: u64::MAX,
            projections: 0
        }
        .fits(current, u64::MAX));
        assert!(!Cost {
            work: 0,
            projections: usize::MAX
        }
        .fits(current, 13));
    }

    #[test]
    fn changed_bodies_can_move_spans_but_interface_edits_require_fresh_types() {
        let mut cache = FunctionCache::default();
        let mut update = |text: &str| {
            let fresh = build(text, &mut FunctionCache::default(), 0, u64::MAX);
            let result = build(text, &mut cache, MAX_RAW_BYTES, u64::MAX);
            assert_eq!(format!("{result:?}"), format!("{fresh:?}"));
            (result.is_ok(), cache.reused())
        };
        assert_eq!(update(PROGRAM), (true, 0));
        assert_eq!(
            update(&PROGRAM.replace("return 7;", "let n=18;\nreturn n;")),
            (true, 2)
        );
        assert_eq!(
            update(&PROGRAM.replace("a:Point,b:Point", "b:Point,a:Point")),
            (true, 0)
        );
        assert_eq!(update(PROGRAM), (true, 0));
        assert_eq!(update(&PROGRAM.replace("x:i32", "x:bool")), (false, 0));
        assert_eq!(update(PROGRAM), (true, 0));
        assert_eq!(
            update(&PROGRAM.replace("return 7;", "return true;")),
            (false, 0)
        );
        assert_eq!(update(PROGRAM), (true, 0));
    }
}
