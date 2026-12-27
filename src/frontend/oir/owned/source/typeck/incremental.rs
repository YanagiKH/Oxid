//! Reuse function-local type tables in an interactive build. Resolution,
//! lowering, loan checks, cleanup and the raw verifier still run on this input.
use super::super::{
    budget::MAX_RAW_BYTES,
    program::{check_typed, SourceProgram},
};
use super::{
    check_body, check_ordinary, DefId, Diagnostic, Function, ResolvedOwnedProgram, TypedBody,
};
use crate::frontend::{
    project::{ModuleId, SyntaxFlavor},
    typeck::FunctionCache,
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
struct Input {
    module: ModuleId,
    body: Range<usize>,
    returns_reference: bool,
    cost: Cost,
}

#[derive(Debug)]
struct Snapshot {
    flavor: SyntaxFlavor,
    text: Vec<u8>,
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
        let mut bytes = size_of::<OwnedCache>()
            .checked_add(count.checked_mul(size_of::<Input>() + size_of::<TypedBody>())?)?;
        let mut length = 0usize;
        for ordinal in 0..sources.count() {
            let module = ModuleId(ordinal);
            // A generic instantiation can change the numbering of declarations
            // when another function body changes.
            if sources.ast(module).ok()?.has_generics() {
                return None;
            }
            let file = sources.file(module).ok()?;
            length = length.checked_add(file.text().len())?.checked_add(1)?;
        }
        bytes = bytes.checked_add(length)?;
        if bytes > limit || count == 0 || index.has_generic_instances() {
            return None;
        }
        let mut text = Vec::new();
        text.try_reserve_exact(length).ok()?;
        let mut functions = Vec::new();
        functions.try_reserve_exact(count).ok()?;
        for ordinal in 0..sources.count() {
            let module = ModuleId(ordinal);
            let source = sources.file(module).ok()?;
            let ast = sources.ast(module).ok()?;
            let base = text.len();
            text.extend_from_slice(source.text().as_bytes());
            // No UTF-8 file can contain this separator. Moving a declaration
            // between modules can never look like an ordinary body edit.
            text.push(0xff);
            for (position, function) in ast.functions.iter().enumerate() {
                let id = DefId(functions.len());
                let resolved = program.functions().get(id.0)?;
                let (key, owner) = index.function(id).ok()?;
                let span = function.blocks.get(function.body.0)?.span;
                let body = base.checked_add(span.start)?..base.checked_add(span.end)?;
                if key.index != position
                    || key.file != span.file
                    || module != owner
                    || resolved.id != id
                    || span.file != resolved.end.file
                    || span.end != resolved.end.end
                    || span.start >= span.end
                    || span.end > source.text().len()
                    || functions
                        .last()
                        .is_some_and(|prior: &Input| prior.body.end > body.start)
                {
                    return None;
                }
                functions.push(Input {
                    module,
                    body,
                    returns_reference: function.result.named_reference_mode().is_some(),
                    cost: Cost::default(),
                });
            }
        }
        (functions.len() == count).then_some(Self {
            flavor: sources.flavor(),
            text,
            functions,
        })
    }

    // The build session already binds package roots, aliases, edges and module
    // paths. Compare every other byte outside ordinary bodies, including
    // visibility, field order, signatures, and imports. A returned borrow is
    // projected at the call site, so its body is part of that interface too.
    fn compatible(&self, old: &Self) -> bool {
        if self.flavor != old.flavor || self.functions.len() != old.functions.len() {
            return false;
        }
        let (mut start, mut old_start) = (0, 0);
        for (current, prior) in self.functions.iter().zip(&old.functions) {
            if current.module != prior.module
                || current.returns_reference != prior.returns_reference
                || self.text[start..current.body.start] != old.text[old_start..prior.body.start]
                || (current.returns_reference
                    && self.text[current.body.clone()] != old.text[prior.body.clone()])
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

impl OwnedCache {
    pub(in crate::frontend) fn bytes(&self) -> usize {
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
}

impl Session {
    fn new(
        program: &ResolvedOwnedProgram<'_>,
        limit: usize,
        cache: Option<Box<OwnedCache>>,
    ) -> Option<Self> {
        let current = Snapshot::capture(program, limit)?;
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
        })
    }

    pub(super) fn check(
        &mut self,
        program: &ResolvedOwnedProgram<'_>,
        function: &Function,
    ) -> Result<TypedBody, Box<Diagnostic>> {
        let ordinal = function.id.0;
        let key = &mut self.current.functions[ordinal];
        let start = Cost::read(program);
        if let Some(previous) = &mut self.previous {
            let old = &previous.source.functions[ordinal];
            let body = previous.bodies.next().expect("one typed body per function");
            if self.current.text[key.body.clone()] == previous.source.text[old.body.clone()]
                && body.expressions.len() == function.expressions.len()
                && body.bindings.len() == function.bindings.len()
                && body.block_flows.len() == function.blocks.len()
                && old.cost.fits(start, program.work().limit())
            {
                program.admit_projection_metadata(old.cost.projections, function.end)?;
                program
                    .work()
                    .debit(old.cost.work, function.end, "cached function types")?;
                key.cost = old.cost;
                self.reused += 1;
                return Ok(body);
            }
        }
        let result = check_body(program, function, None)?;
        key.cost = Cost::read(program).since(start);
        Ok(result)
    }

    fn finish(self, bodies: Vec<TypedBody>, limit: usize) -> Option<Box<OwnedCache>> {
        let mut retained = size_of::<OwnedCache>();
        let mut add = |n| retained = retained.saturating_add(n);
        add(vector_bytes(&self.current.text));
        add(vector_bytes(&self.current.functions));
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

pub(in crate::frontend::oir) fn check_session(
    program: ResolvedOwnedProgram<'_>,
    cache: &mut FunctionCache,
) -> Result<(SourceProgram, Option<DefId>), Vec<Diagnostic>> {
    let (limit, previous) = cache.take_owned();
    let mut session = Session::new(&program, limit, previous);
    let typed = check_ordinary(program, session.as_mut())?;
    let entry = typed.entry();
    let verified = check_typed(&typed)?;
    if let Some(session) = session {
        let reused = session.reused;
        cache.retain_owned(session.finish(typed.bodies, limit), reused);
    }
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
        let (ast, _) = parser::parse_counted_with_arrays(
            file,
            lexer::lex(file).unwrap(),
            parser::SourceMode::OwnedCandidate,
            parser::MAX_NODES,
            &mut allocator,
            parser::ArraySyntaxPolicy::Enabled,
        )
        .unwrap();
        let owner = SourceOwner::original(file, &ast, SourceView::Map(&sources)).unwrap();
        let work = WorkMeter::default();
        let originals =
            index::collect_originals(owner, IndexLimits::default(), &work, &mut allocator)
                .map_err(|e| vec![*e])?;
        let index = originals.finish(&work, &mut allocator)?;
        assert!(!resolve::requires_paid_source(&index));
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
