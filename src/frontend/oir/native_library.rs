//! Returning scalar-library ABI. No executable emission or runtime is reused.
//! Source authority stays in source::sealed; this child sees immutable verified OIR.
use super::*;
use crate::frontend::{
    declaration_index::{IndexLimits, WorkMeter},
    native_library::{
        Delivery, Invocation, ScalarResult, BATCH_SYMBOL, CALLBACK_SYMBOL, HOST_SYMBOL,
        OWNED_BATCH_SYMBOL, RELEASE_SYMBOL,
    },
    project::budget::Allocator,
};
use std::mem::size_of;

const OVERFLOW: i32 = 1;
const DIVISION_BY_ZERO: i32 = 2;
const FUEL: i32 = 3;
pub(in crate::frontend::oir) const MAX_LIBRARY_PARAMS: usize = MAX_PARAMS;
const LONGEST_ERROR: &str = "scalar libraries do not support recursive call graphs, including unused functions and unchosen branches";

#[derive(Clone, Copy, Default)]
struct LibraryBound {
    cost: usize,
    depth: usize,
    slots: usize,
    cyclic: bool,
    calls_host: bool,
}
// Limit code growth from the second copy of a small, acyclic call graph.
// This only controls specialization. Larger programs keep per-operation checks.
const MAX_SPECIALIZED_COST: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fuel {
    Metered,
    Prepaid,
}
impl Fuel {
    fn prefix(self) -> &'static str {
        match self {
            Self::Metered => "",
            Self::Prepaid => "prepaid_",
        }
    }
}

#[derive(Clone, Copy)]
struct BatchBudget {
    fuel: usize,
    covered_rows: usize,
}

struct BatchPlan {
    covered_rows: usize,
    reachable: [bool; MAX_FUNCTIONS],
}

struct Graph {
    incoming: [usize; MAX_NATIVE_BLOCKS],
    ready: [usize; MAX_NATIVE_BLOCKS],
}

// The generated formatting argument type is private to std. Match the same
// two-pointer carrier used by the existing qualified scalar emitter inventory.
#[allow(dead_code)]
#[repr(C)]
struct FormatArgument {
    value: *const (),
    formatter: *const (),
}
#[allow(dead_code)]
struct FormatBank {
    returns: [FormatArgument; 16],
    backing: [FormatArgument; 16],
    borrows: [[*const (); 16]; 4],
    arguments: [std::fmt::Arguments<'static>; 3],
    forwarded: [(&'static mut Sink<'static>, std::fmt::Arguments<'static>); 2],
}
#[allow(dead_code)]
struct CompilerBank {
    graph: Graph,
    host_functions: [Option<hir::DefId>; 8],
    host_arguments: [&'static str; 4],
    bounds: [LibraryBound; MAX_FUNCTIONS],
    status: [i32; 5],
    format: FormatBank,
    sinks: [Sink<'static>; 2],
    input: [(
        &'static VerifiedProgram,
        hir::DefId,
        &'static SourceMap,
        Invocation,
        IndexLimits,
        &'static WorkMeter,
        &'static mut Allocator,
    ); 2],
    functions: [&'static Function; 3],
    blocks: [&'static BasicBlock; 3],
    statements: [&'static Statement; 3],
    assignments: [&'static Assign; 3],
    terminators: [&'static Terminator; 3],
    node_ids: [usize; 16],
    arithmetic: [Option<usize>; 8],
    returned: [Result<String, Box<Diagnostic>>; 3],
    scalar_names: [&'static str; 6],
    scalar_results: [ScalarResult; 3],
    operand: [Operand; 3],
    batch_inputs: [(
        &'static mut Sink<'static>,
        &'static Function,
        ScalarResult,
        usize,
    ); 2],
    batch_indices: [usize; 6],
    batch_estimates: [usize; 6],
    batch_budgets: [BatchBudget; 4],
    batch_modes: [Fuel; 5],
    batch_plan: BatchPlan,
    plan_borrows: [&'static BatchPlan; 4],
    dependency_order: [usize; MAX_FUNCTIONS],
    order_iterator: std::iter::Rev<std::slice::Iter<'static, usize>>,
    batch_labels: [&'static str; 5],
    batch_names: [&'static str; 3],
    call_inputs: [(&'static Function, &'static str, usize, usize); 2],
    node_inputs: [(&'static mut Sink<'static>, Span); 2],
    admission_inputs: [(&'static Program, &'static WorkMeter, Span); 2],
    function_iterators: [std::slice::Iter<'static, Function>; 2],
    block_iterators: [std::slice::Iter<'static, BasicBlock>; 3],
    statement_iterators: [std::slice::Iter<'static, Statement>; 2],
    local_iterator: std::slice::Iter<'static, LocalDecl>,
    place_iterator: std::slice::Iter<'static, PlaceDecl>,
    argument_iterators: [std::slice::Iter<'static, Operand>; 2],
    failure_payloads: [Diagnostic; 2],
    failure_messages: [[u8; LONGEST_ERROR.len()]; 2],
}
pub(in crate::frontend::oir) const CONTROL_BYTES: usize = size_of::<CompilerBank>();

fn error(message: &'static str) -> Box<Diagnostic> {
    let message = if message.len() <= LONGEST_ERROR.len() {
        message
    } else {
        "internal compiler error: unpriced library diagnostic"
    };
    Diagnostic::new("E0700", "native-library", message, None)
}
fn visit(work: &WorkMeter, origin: Span) -> Result<(), Box<Diagnostic>> {
    // One closed node dispatch plus its fixed field/checked-arithmetic roles.
    // Output byte/format visits have their own exact debits in Sink::write_str.
    work.debit(128, origin, "scalar library node")
}
fn narrow(ty: hir::Ty) -> bool {
    matches!(ty, hir::Ty::Bool | hir::Ty::I32 | hir::Ty::Unit)
}

fn cyclic(f: &Function, graph: &mut Graph, work: &WorkMeter) -> Result<bool, Box<Diagnostic>> {
    graph.incoming[..f.blocks.len()].fill(0);
    for block in &f.blocks {
        visit(work, block.span)?;
        for target in successors(&block.terminator.as_ref().expect("verified terminator").kind) {
            visit(work, block.span)?;
            graph.incoming[target.0] += 1;
        }
    }
    let mut end = 0;
    for (id, &count) in graph.incoming[..f.blocks.len()].iter().enumerate() {
        visit(work, f.span)?;
        if count == 0 {
            graph.ready[end] = id;
            end += 1;
        }
    }
    let mut next = 0;
    while next < end {
        let id = graph.ready[next];
        next += 1;
        visit(work, f.span)?;
        for target in successors(
            &f.blocks[id]
                .terminator
                .as_ref()
                .expect("verified terminator")
                .kind,
        ) {
            visit(work, f.blocks[id].span)?;
            graph.incoming[target.0] -= 1;
            if graph.incoming[target.0] == 0 {
                graph.ready[end] = target.0;
                end += 1;
            }
        }
    }
    Ok(next != f.blocks.len())
}

fn admission(
    program: &Program,
    work: &WorkMeter,
    origin: Span,
    entry: hir::DefId,
    host: Option<hir::DefId>,
    invocation: Invocation,
    plan: &mut BatchPlan,
) -> Result<(), Box<Diagnostic>> {
    limit(
        program.functions.len(),
        MAX_FUNCTIONS,
        "function count",
        origin,
    )?;
    let mut graph = Graph {
        incoming: [0; MAX_NATIVE_BLOCKS],
        ready: [0; MAX_NATIVE_BLOCKS],
    };
    let mut bounds = [LibraryBound::default(); MAX_FUNCTIONS];
    let (mut locals, mut blocks) = (0usize, 0usize);
    for f in &program.functions {
        visit(work, f.span)?;
        limit(f.param_count, MAX_PARAMS, "parameter count", f.span)?;
        limit(
            f.slot_count(),
            MAX_FUNCTION_LOCALS,
            "locals per function",
            f.span,
        )?;
        locals = locals
            .checked_add(f.slot_count())
            .ok_or_else(|| error("library local count overflow"))?;
        blocks = blocks
            .checked_add(f.blocks.len())
            .ok_or_else(|| error("library block count overflow"))?;
        limit(blocks, MAX_NATIVE_BLOCKS, "aggregate blocks", origin)?;
        for local in &f.locals {
            visit(work, local.span)?;
            if !narrow(local.ty) {
                return Err(error(
                    "scalar libraries support only bool, i32 and unit helper bodies",
                ));
            }
        }
        for place in &f.places {
            visit(work, place.span)?;
            if !narrow(place.ty) {
                return Err(error(
                    "scalar libraries support only bool, i32 and unit helper bodies",
                ));
            }
        }
        if !narrow(f.result) {
            return Err(error(
                "scalar libraries support only bool, i32 and unit helper bodies",
            ));
        }
        for block in &f.blocks {
            visit(work, block.span)?;
            for statement in &block.statements {
                visit(work, statement.span())?;
                if let Statement::Assign(a) = statement {
                    // The shared scalar type-admission helper's existing
                    // independently derived tariff is 4*128 (RFC0030).
                    work.debit(4 * 128, a.span, "library scalar type admission")?;
                    admit_assignment(f, a)?;
                    if !matches!(
                        a.value,
                        Rvalue::Bool(_)
                            | Rvalue::I32(_)
                            | Rvalue::Unit
                            | Rvalue::Copy(_)
                            | Rvalue::Load(_)
                            | Rvalue::NotBool { .. }
                            | Rvalue::CompareScalar { .. }
                            | Rvalue::CheckedI32 { .. }
                            | Rvalue::CheckedNegateI32 { .. }
                    ) {
                        return Err(error("scalar library operation is unsupported"));
                    }
                }
            }
        }
    }
    limit(locals, MAX_NATIVE_LOCALS, "aggregate locals", origin)?;
    // Allocation-free reverse topological admission. An unused recursive call
    // graph is rejected exactly as for the old bounded scalar native consumer.
    let mut order = [0usize; MAX_FUNCTIONS];
    let mut complete = 0;
    while complete < program.functions.len() {
        let previous = complete;
        for f in &program.functions {
            visit(work, f.span)?;
            if bounds[f.id.0].depth != 0 {
                continue;
            }
            let mut ready = true;
            for block in &f.blocks {
                visit(work, block.span)?;
                if let TerminatorKind::Call { target, .. } =
                    &block.terminator.as_ref().expect("verified terminator").kind
                {
                    ready &= bounds[target.0].depth != 0;
                }
            }
            if !ready {
                continue;
            }
            let mut bound = LibraryBound {
                cost: f.slot_count(),
                depth: 1,
                slots: f.slot_count(),
                cyclic: cyclic(f, &mut graph, work)?,
                calls_host: host == Some(f.id),
            };
            for block in &f.blocks {
                visit(work, block.span)?;
                bound.cost = bound.cost.saturating_add(
                    block.statements.len() + 1 + usize::from(block.merge.is_some()),
                );
                if let TerminatorKind::Call { target, args, .. } =
                    &block.terminator.as_ref().expect("verified terminator").kind
                {
                    let child = bounds[target.0];
                    bound.cyclic |= child.cyclic;
                    bound.calls_host |= child.calls_host;
                    bound.cost = bound
                        .cost
                        .saturating_add(args.len())
                        .saturating_add(child.cost);
                    bound.depth = bound.depth.max(1 + child.depth);
                    bound.slots = bound.slots.max(f.slot_count() + child.slots);
                }
            }
            if !bound.cyclic {
                limit(
                    bound.cost.saturating_add(1),
                    MAX_COST,
                    "reference fuel upper bound",
                    f.span,
                )?;
            }
            limit(bound.depth, MAX_DEPTH, "call depth", f.span)?;
            limit(bound.slots, MAX_NATIVE_LOCALS, "live local slots", f.span)?;
            order[complete] = f.id.0;
            bounds[f.id.0] = bound;
            complete += 1;
        }
        if previous == complete {
            return Err(error("scalar libraries do not support recursive call graphs, including unused functions and unchosen branches"));
        }
    }
    if host.is_some() && !bounds[entry.0].calls_host {
        return Err(error(
            "the export must call the host function directly or through a helper",
        ));
    }
    // The initial unit is charged by the caller. cost includes the frame,
    // all blocks (both sides of branches), merges, arguments and all callees.
    let root = bounds[entry.0];
    if matches!(invocation.delivery, Delivery::Batch | Delivery::OwnedBatch)
        && !root.cyclic
        && root.cost <= MAX_SPECIALIZED_COST
    {
        plan.covered_rows = invocation.fuel / (1 + root.cost);
        if plan.covered_rows > 0 {
            // Admission visited callees first. Walk callers first now to
            // specialize only the acyclic portion reachable from this export.
            plan.reachable[entry.0] = true;
            for &id in order[..complete].iter().rev() {
                visit(work, origin)?;
                if !plan.reachable[id] {
                    continue;
                }
                for block in &program.functions[id].blocks {
                    visit(work, block.span)?;
                    if let TerminatorKind::Call { target, .. } =
                        &block.terminator.as_ref().expect("verified terminator").kind
                    {
                        plan.reachable[target.0] = true;
                    }
                }
            }
        }
    }
    Ok(())
}

struct Sink<'a> {
    text: Option<String>,
    length: usize,
    maximum: usize,
    work: &'a WorkMeter,
    origin: Span,
    failure: Option<Box<Diagnostic>>,
}
impl Sink<'_> {
    fn node(&mut self, origin: Span) -> std::fmt::Result {
        if self.failure.is_some() {
            return Err(std::fmt::Error);
        }
        if let Err(error) = visit(self.work, origin) {
            self.failure = Some(error);
            return Err(std::fmt::Error);
        }
        Ok(())
    }
}
impl Write for Sink<'_> {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        if self.failure.is_some() {
            return Err(std::fmt::Error);
        }
        let next = self
            .length
            .checked_add(text.len())
            .filter(|&n| n <= self.maximum);
        if next.is_none()
            || self
                .text
                .as_ref()
                .is_some_and(|s| next.unwrap() > s.capacity())
        {
            self.failure = Some(error("library LLVM byte budget exceeded"));
            return Err(std::fmt::Error);
        }
        if let Err(e) = self
            .work
            .debit(1 + text.len() as u64, self.origin, "scalar library text")
        {
            self.failure = Some(e);
            return Err(std::fmt::Error);
        }
        self.length = next.unwrap();
        if let Some(output) = &mut self.text {
            output.push_str(text);
        }
        Ok(())
    }
}

#[cfg(test)]
fn module(
    witness: &VerifiedProgram,
    entry: hir::DefId,
    sources: &SourceMap,
    fuel: usize,
    work: &WorkMeter,
    allocator: &mut Allocator,
) -> Result<String, Box<Diagnostic>> {
    module_with_limits(
        witness,
        (entry, None),
        sources,
        Invocation {
            fuel,
            delivery: Delivery::Output,
        },
        IndexLimits::default(),
        work,
        allocator,
    )
}

pub(in crate::frontend::oir) fn module_with_limits(
    witness: &VerifiedProgram,
    targets: (hir::DefId, Option<hir::DefId>),
    sources: &SourceMap,
    invocation: Invocation,
    limits: IndexLimits,
    work: &WorkMeter,
    allocator: &mut Allocator,
) -> Result<String, Box<Diagnostic>> {
    crate::frontend::native_library::require_host()?;
    if invocation.fuel > execute::MAX_FUEL {
        return Err(error("library fuel exceeds the existing bounded maximum"));
    }
    let (entry, host) = targets;
    if (invocation.delivery == Delivery::Host) != host.is_some() {
        return Err(error(
            "host function binding does not match the selected library ABI",
        ));
    }
    if let Some(id) = host {
        let target = witness
            .program
            .functions
            .get(id.0)
            .filter(|f| f.id == id && id != entry)
            .ok_or_else(|| error("invalid sealed host function"))?;
        if target.param_count != 1
            || target
                .locals
                .first()
                .is_none_or(|arg| arg.ty != hir::Ty::I32)
            || target.result != hir::Ty::I32
            || !sources.is_valid_span(target.span)
        {
            return Err(error(
                "host function requires one i32 parameter and an i32 result",
            ));
        }
    }
    let root = witness
        .program
        .functions
        .get(entry.0)
        .filter(|f| f.id == entry)
        .ok_or_else(|| error("invalid sealed library export"))?;
    let result = ScalarResult::from_type(root.result)
        .ok_or_else(|| error("library export requires an authenticated scalar signature"))?;
    if root
        .locals
        .iter()
        .take(root.param_count)
        .any(|p| p.ty != hir::Ty::I32)
        || !sources.is_valid_span(root.span)
    {
        return Err(error(
            "library export requires an authenticated scalar signature",
        ));
    }
    let retained = usize::try_from(limits.retained.min(IndexLimits::default().retained))
        .map_err(|_| error("library carrier size overflow"))?;
    if CONTROL_BYTES > limits.scratch.min(IndexLimits::default().scratch) as usize {
        return Err(error("library native carrier budget exceeded"));
    }
    let maximum = MAX_GUARDED_IR_BYTES.min(
        retained
            .checked_sub(CONTROL_BYTES)
            .ok_or_else(|| error("library native carrier budget exceeded"))?,
    );
    let mut plan = BatchPlan {
        covered_rows: 0,
        reachable: [false; MAX_FUNCTIONS],
    };
    admission(
        &witness.program,
        work,
        root.span,
        entry,
        host,
        invocation,
        &mut plan,
    )?;
    let mut count = Sink {
        text: None,
        length: 0,
        maximum,
        work,
        origin: root.span,
        failure: None,
    };
    let emitted = emit_library(
        &witness.program,
        entry,
        host,
        result,
        invocation,
        &plan,
        &mut count,
    );
    if let Some(e) = count.failure {
        return Err(e);
    }
    emitted.map_err(|_| error("library count emission failed"))?;
    let expected = count.length;
    let mut text = String::new();
    allocator
        .string(&mut text, expected, "scalar library LLVM")
        .map_err(|_| error("cannot allocate scalar library LLVM"))?;
    // Capacity excess cannot be borrowed from any old bank.
    if text
        .capacity()
        .checked_add(CONTROL_BYTES)
        .is_none_or(|n| n > retained)
    {
        return Err(error("library LLVM capacity exceeds paid carrier budget"));
    }
    let mut render = Sink {
        text: Some(text),
        length: 0,
        maximum: expected,
        work,
        origin: root.span,
        failure: None,
    };
    let emitted = emit_library(
        &witness.program,
        entry,
        host,
        result,
        invocation,
        &plan,
        &mut render,
    );
    if let Some(e) = render.failure {
        return Err(e);
    }
    emitted.map_err(|_| error("library render emission failed"))?;
    if render.length != expected {
        return Err(error("library count/render mismatch"));
    }
    Ok(render.text.expect("render owns admitted string"))
}

fn failure(out: &mut Sink<'_>, result: hir::Ty, status: i32) -> std::fmt::Result {
    writeln!(
        out,
        "  ret {{ i32, {} }} {{ i32 {status}, {} 0 }}",
        ty(result),
        ty(result)
    )
}
fn guard(
    out: &mut Sink<'_>,
    f: &Function,
    block: usize,
    operation: usize,
    cost: usize,
) -> std::fmt::Result {
    writeln!(out, "  %g{block}_{operation} = call i1 @__oxid_library_debit(ptr %fuel, i64 {cost})\n  br i1 %g{block}_{operation}, label %g{block}_{operation}_ok, label %g{block}_{operation}_failed\ng{block}_{operation}_failed:")?;
    failure(out, f.result, FUEL)?;
    writeln!(out, "g{block}_{operation}_ok:")
}

fn assignment(out: &mut Sink<'_>, f: &Function, a: &Assign) -> std::fmt::Result {
    out.node(a.span)?;
    let n = a.destination.0;
    let t = ty(f.locals[n].ty);
    match a.value {
        Rvalue::Bool(v) => writeln!(out, "  %v{n} = or i1 {}, false", u8::from(v)),
        Rvalue::I32(v) => writeln!(out, "  %v{n} = or i32 {v}, 0"),
        Rvalue::Unit => writeln!(out, "  %v{n} = or i8 0, 0"),
        Rvalue::Copy(v) => writeln!(out, "  %v{n} = or {t} %v{}, 0", v.local.0),
        Rvalue::Load(place) => writeln!(out, "  %v{n} = load {t}, ptr %p{}", place.id.0),
        Rvalue::NotBool { operand, .. } => {
            writeln!(out, "  %v{n} = xor i1 %v{}, true", operand.local.0)
        }
        Rvalue::CompareScalar {
            op, left, right, ..
        } => {
            let predicate = match op {
                hir::ComparisonOp::Equal => "eq",
                hir::ComparisonOp::NotEqual => "ne",
                hir::ComparisonOp::Less => "slt",
                hir::ComparisonOp::LessEqual => "sle",
                hir::ComparisonOp::Greater => "sgt",
                hir::ComparisonOp::GreaterEqual => "sge",
            };
            writeln!(
                out,
                "  %v{n} = icmp {predicate} {} %v{}, %v{}",
                ty(f.locals[left.local.0].ty),
                left.local.0,
                right.local.0
            )
        }
        Rvalue::CheckedNegateI32 { operand, .. } => {
            writeln!(
                out,
                "  %checked{n} = call {{ i32, i1 }} @llvm.ssub.with.overflow.i32(i32 0, i32 %v{})",
                operand.local.0
            )?;
            arithmetic_result(out, f, n)
        }
        Rvalue::CheckedI32 {
            op, left, right, ..
        } => {
            if matches!(op, hir::ArithmeticOp::Divide | hir::ArithmeticOp::Remainder) {
                writeln!(out, "  %zero{n} = icmp eq i32 %v{}, 0\n  br i1 %zero{n}, label %division{n}_failed, label %division{n}_nonzero\ndivision{n}_failed:", right.local.0)?;
                failure(out, f.result, DIVISION_BY_ZERO)?;
                writeln!(out, "division{n}_nonzero:\n  %min{n} = icmp eq i32 %v{}, -2147483648\n  %minus_one{n} = icmp eq i32 %v{}, -1\n  %overflow{n} = and i1 %min{n}, %minus_one{n}\n  br i1 %overflow{n}, label %overflow{n}_failed, label %checked{n}_ok\noverflow{n}_failed:", left.local.0, right.local.0)?;
                failure(out, f.result, OVERFLOW)?;
                let instruction = if op == hir::ArithmeticOp::Divide {
                    "sdiv"
                } else {
                    "srem"
                };
                writeln!(
                    out,
                    "checked{n}_ok:\n  %v{n} = {instruction} i32 %v{}, %v{}",
                    left.local.0, right.local.0
                )
            } else {
                let intrinsic = match op {
                    hir::ArithmeticOp::Add => "sadd",
                    hir::ArithmeticOp::Subtract => "ssub",
                    hir::ArithmeticOp::Multiply => "smul",
                    _ => unreachable!("closed arithmetic"),
                };
                writeln!(out, "  %checked{n} = call {{ i32, i1 }} @llvm.{intrinsic}.with.overflow.i32(i32 %v{}, i32 %v{})", left.local.0, right.local.0)?;
                arithmetic_result(out, f, n)
            }
        }
        _ => unreachable!("closed library admission"),
    }
}

fn arithmetic_result(out: &mut Sink<'_>, f: &Function, n: usize) -> std::fmt::Result {
    writeln!(out, "  %overflow{n} = extractvalue {{ i32, i1 }} %checked{n}, 1\n  br i1 %overflow{n}, label %overflow{n}_failed, label %checked{n}_ok\noverflow{n}_failed:")?;
    failure(out, f.result, OVERFLOW)?;
    writeln!(
        out,
        "checked{n}_ok:\n  %v{n} = extractvalue {{ i32, i1 }} %checked{n}, 0"
    )
}

fn function(
    out: &mut Sink<'_>,
    program: &Program,
    f: &Function,
    host: Option<hir::DefId>,
    fuel: Fuel,
) -> std::fmt::Result {
    out.node(f.span)?;
    let prefix = fuel.prefix();
    let t = ty(f.result);
    write!(
        out,
        "define internal {{ i32, {t} }} @__oxid_library_{prefix}fn_{}(ptr %fuel",
        f.id.0
    )?;
    if host.is_some() {
        out.write_str(", ptr %host, ptr %context")?;
    }
    for (i, p) in f.locals.iter().take(f.param_count).enumerate() {
        out.node(p.span)?;
        write!(out, ", {} %v{i}", ty(p.ty))?;
    }
    let attribute = match fuel {
        Fuel::Metered => "noinline",
        Fuel::Prepaid => "inlinehint",
    };
    writeln!(out, ") {attribute} {{\nentry:")?;
    if host == Some(f.id) {
        // The result cell belongs to this invocation. Even a host that
        // returns success without writing it cannot expose uninitialized IR.
        return out.write_str(HOST_BODY);
    }
    for (i, place) in f.places.iter().enumerate() {
        out.node(place.span)?;
        writeln!(out, "  %p{i} = alloca {}", ty(place.ty))?;
    }
    writeln!(out, "  br label %b{}", f.entry.0)?;
    for (i, block) in f.blocks.iter().enumerate() {
        out.node(block.span)?;
        writeln!(out, "b{i}:")?;
        if let Some(merge) = &block.merge {
            out.node(merge.span)?;
            let [a, b] = merge.incoming;
            writeln!(
                out,
                "  %v{} = phi i1 [ %v{}, %exit{} ], [ %v{}, %exit{} ]",
                merge.destination.0,
                a.value.local.0,
                a.predecessor.0,
                b.value.local.0,
                b.predecessor.0
            )?;
            if fuel == Fuel::Metered {
                guard(out, f, i, 0, 1)?;
            }
        }
        for (j, statement) in block.statements.iter().enumerate() {
            out.node(statement.span())?;
            if fuel == Fuel::Metered {
                guard(out, f, i, j + 1, 1)?;
            }
            match statement {
                Statement::Assign(a) => assignment(out, f, a)?,
                Statement::Initialize { place, value, .. }
                | Statement::Store { place, value, .. } => writeln!(
                    out,
                    "  store {} %v{}, ptr %p{}",
                    ty(f.places[place.id.0].ty),
                    value.local.0,
                    place.id.0
                )?,
            }
        }
        let terminator = block.terminator.as_ref().expect("verified terminator");
        out.node(terminator.span)?;
        let term = &terminator.kind;
        let cost = if let TerminatorKind::Call { target, args, .. } = term {
            1 + args.len() + program.functions[target.0].slot_count()
        } else {
            1
        };
        if fuel == Fuel::Metered {
            guard(out, f, i, block.statements.len() + 1, cost)?;
        }
        if let TerminatorKind::Call {
            target,
            args,
            destination,
            ..
        } = term
        {
            let child = &program.functions[target.0];
            let ct = ty(child.result);
            write!(
                out,
                "  %call{i} = call {{ i32, {ct} }} @__oxid_library_{prefix}fn_{}(ptr %fuel",
                target.0
            )?;
            if host.is_some() {
                out.write_str(", ptr %host, ptr %context")?;
            }
            for arg in args {
                out.node(arg.span)?;
                write!(out, ", {} %v{}", ty(f.locals[arg.local.0].ty), arg.local.0)?;
            }
            writeln!(out, ")\n  %status{i} = extractvalue {{ i32, {ct} }} %call{i}, 0\n  %success{i} = icmp eq i32 %status{i}, 0\n  br i1 %success{i}, label %exit{i}, label %call{i}_failed\ncall{i}_failed:\n  %failed{i} = insertvalue {{ i32, {t} }} zeroinitializer, i32 %status{i}, 0\n  ret {{ i32, {t} }} %failed{i}\nexit{i}:\n  %v{} = extractvalue {{ i32, {ct} }} %call{i}, 1", destination.0)?;
        } else {
            writeln!(out, "  br label %exit{i}\nexit{i}:")?;
        }
        match term {
            TerminatorKind::Return(value) => writeln!(out, "  %returned{i} = insertvalue {{ i32, {t} }} zeroinitializer, {t} %v{}, 1\n  ret {{ i32, {t} }} %returned{i}", value.local.0)?,
            TerminatorKind::Goto { target } => writeln!(out, "  br label %b{}", target.0)?,
            TerminatorKind::Branch { condition, then_block, else_block } => writeln!(out, "  br i1 %v{}, label %b{}, label %b{}", condition.local.0, then_block.0, else_block.0)?,
            TerminatorKind::Call { continuation, .. } => writeln!(out, "  br label %b{}", continuation.0)?,
        }
    }
    writeln!(out, "}}")
}

// The host transfers one completion context for the whole call. All paths
// after acceptance converge at finish; nothing accesses host storage later.
// The public owner is a C struct (pointer, u64, pointer, function pointer).
// On every admitted 64-bit host it has an 8-byte alignment. Keep the helper
// private so static archives cannot interpose another library's batch code.
fn emit_owned_batch(
    out: &mut Sink<'_>,
    root: &Function,
    result: ScalarResult,
    budget: BatchBudget,
) -> std::fmt::Result {
    emit_batch(out, root, result, budget, "internal ")?;
    let arity = root.param_count;
    writeln!(
        out,
        "%oxid_results = type {{ ptr, i64, ptr, ptr }}
define internal void @__oxid_batch_finish(ptr %context, i32 %status, i64 %count) {{
  ret void
}}
define internal i1 @__oxid_aligned_owner(ptr %owner) {{
  %live = icmp ne ptr %owner, null
  %addr = ptrtoint ptr %owner to i64
  %bits = and i64 %addr, 7
  %aligned = icmp eq i64 %bits, 0
  %valid = and i1 %live, %aligned
  ret i1 %valid
}}
define i32 @{RELEASE_SYMBOL}(ptr %owner) {{
entry:
  %valid = call i1 @__oxid_aligned_owner(ptr %owner)
  br i1 %valid, label %inspect, label %reject
inspect:
  %record = load %oxid_results, ptr %owner, align 8
  %data = extractvalue %oxid_results %record, 0
  %rows = extractvalue %oxid_results %record, 1
  %context = extractvalue %oxid_results %record, 2
  %release = extractvalue %oxid_results %record, 3
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %done, label %check
check:
  %missing = icmp eq ptr %release, null
  br i1 %missing, label %reject, label %drop
drop:
  store %oxid_results zeroinitializer, ptr %owner, align 8
  call void %release(ptr %context, ptr %data, i64 %rows)
  br label %done
done:
  ret i32 0
reject:
  ret i32 4
}}
define i32 @{OWNED_BATCH_SYMBOL}(ptr %args, i64 %arg_count, i64 %rows, ptr %owner, ptr %allocate, ptr %release, ptr %context) {{
entry:
  %valid = call i1 @__oxid_aligned_owner(ptr %owner)
  br i1 %valid, label %inspect, label %reject
inspect:
  %old = load ptr, ptr %owner, align 8
  %occupied = icmp ne ptr %old, null
  %no_alloc = icmp eq ptr %allocate, null
  %no_release = icmp eq ptr %release, null
  %missing = or i1 %no_alloc, %no_release
  %invalid = or i1 %missing, %occupied
  %oversize = icmp ugt i64 %rows, 1000000
  %required = mul i64 %rows, {arity}
  %wrong_count = icmp ne i64 %required, %arg_count
  %bad_shape = or i1 %oversize, %wrong_count
  %bad = or i1 %invalid, %bad_shape
  br i1 %bad, label %reject, label %shape
shape:
  %empty = icmp eq i64 %rows, 0
  br i1 %empty, label %done, label %validate
validate:
  %has_args = icmp ne i64 %arg_count, 0
  %null = icmp eq ptr %args, null
  %address = ptrtoint ptr %args to i64
  %bits = and i64 %address, 3
  %misaligned = icmp ne i64 %bits, 0
  %unreadable = or i1 %null, %misaligned
  %bad_input = and i1 %has_args, %unreadable
  br i1 %bad_input, label %reject, label %reserve
reserve:
  %data = call ptr %allocate(ptr %context, i64 %rows)
  %failed = icmp eq ptr %data, null
  br i1 %failed, label %unavailable, label %invoke
invoke:
  %status = call i32 @{BATCH_SYMBOL}(ptr %args, i64 %arg_count, i64 %rows, ptr %data, ptr @__oxid_batch_finish, ptr null)
  %ok = icmp eq i32 %status, 0
  br i1 %ok, label %publish, label %discard
discard:
  call void %release(ptr %context, ptr %data, i64 %rows)
  ret i32 %status
publish:
  %buffer = insertvalue %oxid_results zeroinitializer, ptr %data, 0
  %sized = insertvalue %oxid_results %buffer, i64 %rows, 1
  %tagged = insertvalue %oxid_results %sized, ptr %context, 2
  %owned = insertvalue %oxid_results %tagged, ptr %release, 3
  store %oxid_results %owned, ptr %owner, align 8
  br label %done
done:
  ret i32 0
reject:
  ret i32 4
unavailable:
  ret i32 5
}}"
    )
}

fn emit_batch(
    out: &mut Sink<'_>,
    root: &Function,
    result: ScalarResult,
    budget: BatchBudget,
    linkage: &str,
) -> std::fmt::Result {
    let arity = root.param_count;
    let max_rows = i64::MAX as usize / size_of::<i32>() / arity.max(1);
    let BatchBudget { fuel, covered_rows } = budget;
    emit_rows(out, root, result, fuel, Fuel::Metered)?;
    if covered_rows > 0 {
        emit_rows(out, root, result, fuel, Fuel::Prepaid)?;
    }
    writeln!(
        out,
        "define {linkage}i32 @{BATCH_SYMBOL}(ptr %args, i64 %arg_count, i64 %rows, ptr %out, ptr %finish, ptr %context) {{
entry:
  %missing = icmp eq ptr %finish, null
  br i1 %missing, label %reject, label %accept
reject:
  ret i32 4
accept:
  %oversize = icmp ugt i64 %rows, {max_rows}
  %required = mul i64 %rows, {arity}
  %wrong_size = icmp ne i64 %required, %arg_count
  %bad_shape = or i1 %oversize, %wrong_size
  br i1 %bad_shape, label %complete, label %shape
shape:
  %empty = icmp eq i64 %rows, 0
  br i1 %empty, label %complete, label %validate
validate:
  %out_null = icmp eq ptr %out, null
  %out_addr = ptrtoint ptr %out to i64
  %out_bits = and i64 %out_addr, 3
  %out_unaligned = icmp ne i64 %out_bits, 0
  %invalid = or i1 %out_null, %out_unaligned"
    )?;
    let invalid = if arity > 0 {
        out.write_str(
            "  %args_null = icmp eq ptr %args, null
  %args_addr = ptrtoint ptr %args to i64
  %args_bits = and i64 %args_addr, 3
  %args_unaligned = icmp ne i64 %args_bits, 0
  %bad_args = or i1 %args_null, %args_unaligned
  %bad = or i1 %invalid, %bad_args
",
        )?;
        "%bad"
    } else {
        "%invalid"
    };
    writeln!(
        out,
        "  br i1 {invalid}, label %complete, label %begin
begin:"
    )?;
    // Compare against a quotient so even a hostile row count cannot wrap.
    // Never precharge part of a batch. If the bound is too large, the whole
    // call takes the exact path, preserving short branches and partial output.
    let (status, completed) = if covered_rows > 0 {
        writeln!(
            out,
            "  %covered = icmp ule i64 %rows, {covered_rows}
  br i1 %covered, label %prepaid, label %metered
prepaid:
  %fast = call {{ i32, i64 }} @__oxid_library_prepaid_rows(ptr %args, i64 %rows, ptr %out)
  %fast_code = extractvalue {{ i32, i64 }} %fast, 0
  %fast_count = extractvalue {{ i32, i64 }} %fast, 1
  br label %complete
metered:"
        )?;
        (
            "[ %fast_code, %prepaid ], [ %slow_code, %metered ]",
            "[ %fast_count, %prepaid ], [ %slow_count, %metered ]",
        )
    } else {
        ("[ %slow_code, %begin ]", "[ %slow_count, %begin ]")
    };
    writeln!(
        out,
        "  %slow = call {{ i32, i64 }} @__oxid_library_rows(ptr %args, i64 %rows, ptr %out)
  %slow_code = extractvalue {{ i32, i64 }} %slow, 0
  %slow_count = extractvalue {{ i32, i64 }} %slow, 1
  br label %complete
complete:
  %code = phi i32 [ 4, %accept ], [ 0, %shape ], [ 4, %validate ], {status}
  %count = phi i64 [ 0, %accept ], [ 0, %shape ], [ 0, %validate ], {completed}
  call void %finish(ptr %context, i32 %code, i64 %count)
  ret i32 %code
}}"
    )
}

fn emit_rows(
    out: &mut Sink<'_>,
    root: &Function,
    result: ScalarResult,
    fuel: usize,
    mode: Fuel,
) -> std::fmt::Result {
    let prefix = mode.prefix();
    let arity = root.param_count;
    let result_type = ty(root.result);
    let charge = 1 + root.slot_count();
    writeln!(out, "define internal {{ i32, i64 }} @__oxid_library_{prefix}rows(ptr %args, i64 %rows, ptr %out) {{
begin:
  %fuel = alloca i64, align 8
  store i64 {fuel}, ptr %fuel, align 8
  br label %row
row:
  %index = phi i64 [ 0, %begin ], [ %next, %publish ]")?;
    let (exhausted, count) = match mode {
        Fuel::Metered => {
            writeln!(
                out,
                "  %ready = call i1 @__oxid_library_debit(ptr %fuel, i64 {charge})
  br i1 %ready, label %invoke, label %complete"
            )?;
            ("[ 3, %row ], ", "[ %index, %row ], ")
        }
        Fuel::Prepaid => {
            writeln!(out, "  br label %invoke")?;
            ("", "")
        }
    };
    writeln!(
        out,
        "invoke:
  %base = mul i64 %index, {arity}"
    )?;
    for i in 0..arity {
        writeln!(
            out,
            "  %offset{i} = add i64 %base, {i}
  %addr{i} = getelementptr i32, ptr %args, i64 %offset{i}
  %arg{i} = load i32, ptr %addr{i}, align 4"
        )?;
    }
    write!(
        out,
        "  %answer = call {{ i32, {result_type} }} @__oxid_library_{prefix}fn_{}(ptr %fuel",
        root.id.0
    )?;
    for i in 0..arity {
        write!(out, ", i32 %arg{i}")?;
    }
    writeln!(
        out,
        ")
  %status = extractvalue {{ i32, {result_type} }} %answer, 0
  %ok = icmp eq i32 %status, 0
  br i1 %ok, label %publish, label %complete
publish:
  %value = extractvalue {{ i32, {result_type} }} %answer, 1"
    )?;
    let value = match result {
        ScalarResult::I32 => "%value",
        ScalarResult::Bool => {
            out.write_str("  %flag = zext i1 %value to i32\n")?;
            "%flag"
        }
    };
    writeln!(
        out,
        "  %slot = getelementptr i32, ptr %out, i64 %index
  store i32 {value}, ptr %slot, align 4
  %next = add i64 %index, 1
  %done = icmp eq i64 %next, %rows
  br i1 %done, label %complete, label %row
complete:
  %code = phi i32 {exhausted}[ %status, %invoke ], [ 0, %publish ]
  %count = phi i64 {count}[ %index, %invoke ], [ %next, %publish ]
  %partial = insertvalue {{ i32, i64 }} zeroinitializer, i32 %code, 0
  %completed = insertvalue {{ i32, i64 }} %partial, i64 %count, 1
  ret {{ i32, i64 }} %completed
}}"
    )
}

const HOST_BODY: &str = "  %result = alloca i32, align 4
  store i32 0, ptr %result, align 4
  %status = call i32 %host(ptr %context, i32 %v0, ptr %result)
  %succeeded = icmp eq i32 %status, 0
  br i1 %succeeded, label %done, label %failed
failed:
  ret { i32, i32 } { i32 5, i32 0 }
done:
  %value = load i32, ptr %result, align 4
  %answer = insertvalue { i32, i32 } zeroinitializer, i32 %value, 1
  ret { i32, i32 } %answer
}
";

fn emit_library(
    program: &Program,
    entry: hir::DefId,
    host: Option<hir::DefId>,
    result: ScalarResult,
    invocation: Invocation,
    plan: &BatchPlan,
    out: &mut Sink<'_>,
) -> std::fmt::Result {
    writeln!(out, "; Oxid scalar library ABI 1\nsource_filename = \"oxid-library\"\ntarget triple = \"{}\"\ndeclare {{ i32, i1 }} @llvm.sadd.with.overflow.i32(i32, i32)\ndeclare {{ i32, i1 }} @llvm.ssub.with.overflow.i32(i32, i32)\ndeclare {{ i32, i1 }} @llvm.smul.with.overflow.i32(i32, i32)", crate::frontend::build_config::NativeBuildSettings::new(false).target_triple())?;
    out.write_str(DEBIT)?;
    for f in &program.functions {
        function(out, program, f, host, Fuel::Metered)?;
        if plan.reachable[f.id.0] {
            function(out, program, f, None, Fuel::Prepaid)?;
        }
    }
    let root = &program.functions[entry.0];
    let Invocation { fuel, delivery } = invocation;
    out.write_str("define i32 @oxid_library_abi_version() {\nentry:\n  ret i32 1\n}\n")?;
    let budget = BatchBudget {
        fuel,
        covered_rows: plan.covered_rows,
    };
    let symbol = match delivery {
        Delivery::OwnedBatch => return emit_owned_batch(out, root, result, budget),
        Delivery::Batch => return emit_batch(out, root, result, budget, ""),
        Delivery::Host => HOST_SYMBOL,
        Delivery::Callback => CALLBACK_SYMBOL,
        Delivery::Output => result.symbol(),
    };
    let callback = delivery == Delivery::Callback;
    let result_type = ty(root.result);
    write!(out, "define i32 @{symbol}(")?;
    for i in 0..root.param_count {
        write!(out, "i32 %arg{i}, ")?;
    }
    let invalid = if delivery == Delivery::Host {
        out.write_str("ptr %host, ptr %context, ptr %out) {\nentry:\n  %no_host = icmp eq ptr %host, null\n  %no_out = icmp eq ptr %out, null\n  %null = or i1 %no_host, %no_out\n  %address = ptrtoint ptr %out to i64\n  %low_bits = and i64 %address, 3\n  %misaligned = icmp ne i64 %low_bits, 0\n  %invalid = or i1 %null, %misaligned\n")?;
        "%invalid"
    } else if callback {
        out.write_str("ptr %visit, ptr %context) {\nentry:\n  %null = icmp eq ptr %visit, null\n")?;
        "%null"
    } else {
        out.write_str("ptr %out) {\nentry:\n  %null = icmp eq ptr %out, null\n")?;
        match result {
            ScalarResult::I32 => {
                out.write_str("  %address = ptrtoint ptr %out to i64\n  %low_bits = and i64 %address, 3\n  %misaligned = icmp ne i64 %low_bits, 0\n  %invalid = or i1 %null, %misaligned\n")?;
                "%invalid"
            }
            ScalarResult::Bool => "%null",
        }
    };
    writeln!(out, "  br i1 {invalid}, label %invalid_output, label %begin\ninvalid_output:\n  ret i32 4\nbegin:")?;
    writeln!(out, "  %fuel = alloca i64, align 8\n  store i64 {fuel}, ptr %fuel, align 8\n  %root_ready = call i1 @__oxid_library_debit(ptr %fuel, i64 {})\n  br i1 %root_ready, label %invoke, label %exhausted\nexhausted:\n  ret i32 {FUEL}\ninvoke:\n  %answer = call {{ i32, {result_type} }} @__oxid_library_fn_{}(ptr %fuel", 1 + root.slot_count(), entry.0)?;
    if delivery == Delivery::Host {
        out.write_str(", ptr %host, ptr %context")?;
    }
    for i in 0..root.param_count {
        write!(out, ", i32 %arg{i}")?;
    }
    writeln!(out, ")\n  %status = extractvalue {{ i32, {result_type} }} %answer, 0\n  %ok = icmp eq i32 %status, 0\n  br i1 %ok, label %publish, label %failed\nfailed:\n  ret i32 %status\npublish:\n  %value = extractvalue {{ i32, {result_type} }} %answer, 1")?;
    if callback || delivery == Delivery::Host {
        let value = match result {
            ScalarResult::I32 => "%value",
            ScalarResult::Bool => {
                out.write_str("  %flag = zext i1 %value to i32\n")?;
                "%flag"
            }
        };
        if callback {
            writeln!(out, "  call void %visit(ptr %context, i32 {value})")?;
        } else {
            writeln!(out, "  store i32 {value}, ptr %out, align 4")?;
        }
    } else {
        match result {
            ScalarResult::I32 => out.write_str("  store i32 %value, ptr %out, align 4\n")?,
            ScalarResult::Bool => out.write_str(
                "  %byte = zext i1 %value to i8\n  store i8 %byte, ptr %out, align 1\n",
            )?,
        }
    }
    out.write_str("  ret i32 0\n}\n")
}

const DEBIT: &str = "define internal i1 @__oxid_library_debit(ptr %fuel, i64 %cost) {\nentry:\n  %remaining = load i64, ptr %fuel, align 8\n  %ready = icmp uge i64 %remaining, %cost\n  br i1 %ready, label %charge, label %failed\nfailed:\n  ret i1 false\ncharge:\n  %next = sub i64 %remaining, %cost\n  store i64 %next, ptr %fuel, align 8\n  ret i1 true\n}\n";

#[cfg(test)]
#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
mod tests {
    use super::*;

    fn verified(text: &str) -> (VerifiedProgram, SourceMap) {
        super::super::tests::verified_with_sources(text)
    }

    #[test]
    fn literal_fuel_has_independent_four_and_three_boundaries() {
        let (program, sources) = verified("fn main()->i32{return 42;}");
        let root = &program.program.functions[0];
        // Independent logical-machine oracle: activation 1+one slot, one
        // literal statement, one return. No emitted counter is the oracle.
        assert_eq!(root.slot_count(), 1);
        assert_eq!(root.blocks.len(), 1);
        assert_eq!(root.blocks[0].statements.len(), 1);
        assert!(matches!(
            root.blocks[0].statements[0],
            Statement::Assign(Assign {
                value: Rvalue::I32(42),
                ..
            })
        ));
        assert_eq!(
            execute::run_with_fuel(&program, hir::DefId(0), 4),
            Ok(Scalar::I32(42))
        );
        assert!(matches!(
            execute::run_with_fuel(&program, hir::DefId(0), 3),
            Err(RunFailure::Fuel(_))
        ));
        for fuel in [4, 3] {
            let work = WorkMeter::new(IndexLimits::default().work);
            let text = module(
                &program,
                hir::DefId(0),
                &sources,
                fuel,
                &work,
                &mut Allocator::default(),
            )
            .unwrap();
            assert!(text.contains(&format!("store i64 {fuel}, ptr %fuel")));
            assert!(text.contains("@__oxid_library_debit(ptr %fuel, i64 2)"));
            assert!(text.contains("ret { i32, i32 } { i32 3, i32 0 }"));
            for forbidden in [
                "@main",
                "noreturn",
                "unreachable",
                "__oxid_overflow",
                "__oxid_process",
                "__oxid_bytebuf",
                "thread_local",
            ] {
                assert!(!text.contains(forbidden), "{forbidden}");
            }
        }
    }

    fn batch_ir(source: &str, entry: usize, delivery: Delivery, fuel: usize) -> String {
        let (program, sources) = verified(source);
        module_with_limits(
            &program,
            (hir::DefId(entry), None),
            &sources,
            Invocation { fuel, delivery },
            IndexLimits::default(),
            &WorkMeter::new(IndexLimits::default().work),
            &mut Allocator::default(),
        )
        .unwrap()
    }

    #[test]
    fn batches_require_a_bound_for_every_row_before_eliding_fuel_checks() {
        for delivery in [Delivery::Batch, Delivery::OwnedBatch] {
            for (fuel, rows) in [(0, 0), (3, 0), (4, 1), (7, 1), (8, 2), (999999, 249999)] {
                let text = batch_ir("fn main()->i32{return 42;}", 0, delivery, fuel);
                assert!(text.contains("@__oxid_library_debit(ptr %fuel, i64 2)"));
                assert_eq!(text.matches("call void %finish(").count(), 1);
                if rows == 0 {
                    assert!(!text.contains("prepaid"));
                } else {
                    assert!(text.contains(&format!("icmp ule i64 %rows, {rows}\n")));
                    let fast = text
                        .split_once("@__oxid_library_prepaid_fn_0(")
                        .unwrap()
                        .1
                        .split_once("\n}")
                        .unwrap()
                        .0;
                    assert!(!fast.contains("__oxid_library_debit"));
                    assert!(text.contains("call { i32, i64 } @__oxid_library_rows("));
                }
            }
        }
    }

    #[test]
    fn batch_specialization_follows_calls_and_never_elides_a_loop() {
        let source = "fn step(n:i32)->i32{return 42/n;}
            fn repeat(n:i32)->i32{let mut i=0;while i<n {i=i+1;}return i;}
            fn call(n:i32)->i32{return step(n);}
            fn main()->i32{return call(0);}";
        let text = batch_ir(source, 3, Delivery::Batch, execute::MAX_FUEL);
        for id in [0, 2, 3] {
            assert!(text.contains(&format!(
                "define internal {{ i32, i32 }} @__oxid_library_prepaid_fn_{id}("
            )));
        }
        assert!(!text.contains("__oxid_library_prepaid_fn_1"));
        assert_eq!(text.matches("ret { i32, i32 } { i32 2, i32 0 }").count(), 2);
        let text = batch_ir(source, 1, Delivery::Batch, execute::MAX_FUEL);
        assert!(!text.contains("prepaid"));
        let text = batch_ir(
            "fn step()->i32{let mut i=0;while i<3 {i=i+1;}return i;}
            fn main()->i32{return step();}",
            1,
            Delivery::Batch,
            execute::MAX_FUEL,
        );
        assert!(!text.contains("prepaid"));
    }

    #[test]
    fn nested_errors_propagate_before_result_extraction_or_publication() {
        let (program, sources) =
            verified("fn divide(x:i32)->i32{return 10/x;}fn main()->i32{return divide(0)+1;}");
        assert!(matches!(
            program.run(Some(hir::DefId(1))),
            Err(RunFailure::DivisionByZero(_))
        ));
        let work = WorkMeter::new(IndexLimits::default().work);
        let text = module(
            &program,
            hir::DefId(1),
            &sources,
            execute::MAX_FUEL,
            &work,
            &mut Allocator::default(),
        )
        .unwrap();
        assert!(text.contains("ret { i32, i32 } { i32 2, i32 0 }"));
        assert!(text.contains("ret { i32, i32 } %failed"));
        assert_eq!(
            text.matches("store i32 %value, ptr %out, align 4").count(),
            1
        );
        let wrapper = text
            .split("define i32 @oxid_library_call_v1")
            .nth(1)
            .unwrap();
        assert!(
            wrapper.find("failed:\n  ret i32 %status").unwrap() < wrapper.find("publish:").unwrap()
        );
        assert_eq!(
            wrapper.matches("store i64 ").count(),
            1,
            "one invocation fuel word"
        );
        assert!(!text.contains("call void"));
    }

    #[test]
    fn helper_graphs_keep_bounded_recursion_denial_and_unused_admission() {
        let (program, sources) =
            verified("fn recurse()->i32{return recurse();}fn main()->i32{return 42;}");
        let work = WorkMeter::new(IndexLimits::default().work);
        let mut allocator = Allocator::default();
        let result = module(
            &program,
            hir::DefId(1),
            &sources,
            execute::MAX_FUEL,
            &work,
            &mut allocator,
        );
        assert!(result
            .unwrap_err()
            .message
            .contains("recursive call graphs"));
        assert_eq!(allocator.attempts, 0);
    }

    #[test]
    fn emission_reservation_failure_returns_without_a_partial_module() {
        let (program, sources) = verified("fn main()->i32{return 42;}");
        let work = WorkMeter::new(IndexLimits::default().work);
        let mut allocator = Allocator {
            fail_at: Some(1),
            ..Allocator::default()
        };
        assert!(module(
            &program,
            hir::DefId(0),
            &sources,
            execute::MAX_FUEL,
            &work,
            &mut allocator
        )
        .is_err());
        assert_eq!(allocator.attempts, 1);
    }

    #[test]
    fn explicit_carriers_and_output_have_exact_and_one_less_admission() {
        let (program, sources) = verified("fn main()->i32{return 42;}");
        let work = WorkMeter::new(IndexLimits::default().work);
        let rendered = module(
            &program,
            hir::DefId(0),
            &sources,
            4,
            &work,
            &mut Allocator::default(),
        )
        .unwrap();
        // Endpoint is the complete, independently named carrier bank plus the
        // actual counted output, never a newly raised absolute memory limit.
        let exact = CONTROL_BYTES + rendered.len();
        let limits = IndexLimits {
            retained: exact as u64,
            scratch: CONTROL_BYTES as u64,
            ..IndexLimits::default()
        };
        let work = WorkMeter::new(limits.work);
        let actual = module_with_limits(
            &program,
            (hir::DefId(0), None),
            &sources,
            Invocation {
                fuel: 4,
                delivery: Delivery::Output,
            },
            limits,
            &work,
            &mut Allocator::default(),
        )
        .unwrap();
        assert_eq!(actual, rendered);
        for lower in [
            IndexLimits {
                retained: exact as u64 - 1,
                ..limits
            },
            IndexLimits {
                scratch: CONTROL_BYTES as u64 - 1,
                ..limits
            },
            IndexLimits {
                retained: 0,
                scratch: 0,
                ..limits
            },
        ] {
            let work = WorkMeter::new(lower.work);
            let mut allocator = Allocator::default();
            assert!(module_with_limits(
                &program,
                (hir::DefId(0), None),
                &sources,
                Invocation {
                    fuel: 4,
                    delivery: Delivery::Output
                },
                lower,
                &work,
                &mut allocator
            )
            .is_err());
            assert_eq!(allocator.attempts, 0, "refusal precedes output reservation");
        }
    }
}
