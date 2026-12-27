//! A successful typed program has no holes: construction is private to this pass.
use super::{diagnostic::Diagnostic, hir::*, parser::MAX_DIAGNOSTICS};
#[cfg(test)]
#[path = "typeck_measurement.rs"]
pub(in crate::frontend) mod measurement;
#[derive(Debug)]
pub struct TypedProgram {
    program: Program,
    bodies: Vec<TypedBody>,
}
#[derive(Debug)]
struct TypedBody {
    expressions: Vec<Ty>,
    locals: Vec<Ty>,
    block_flows: Vec<FlowSummary>,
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
    /// Immutable projection in fallthrough, return, break, continue order.
    pub(super) fn outcomes(self) -> (bool, bool, bool, bool) {
        (self.fallthrough, self.returns, self.breaks, self.continues)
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
/// Immutable frontend-only view; successful construction remains in this pass.
pub(super) struct TypedFunction<'a> {
    function: &'a Function,
    signature: &'a Signature,
    body: &'a TypedBody,
}
impl TypedProgram {
    pub(super) fn functions(&self) -> impl ExactSizeIterator<Item = TypedFunction<'_>> {
        // These are producer invariants, checked in release too. Raw OIR verification
        // below the lowering boundary never relies on these assertions.
        assert_eq!(self.program.functions.len(), self.program.signatures.len());
        assert_eq!(self.program.functions.len(), self.bodies.len());
        self.program
            .functions
            .iter()
            .enumerate()
            .map(|(index, function)| {
                let body = &self.bodies[index];
                let signature = &self.program.signatures[index];
                assert_eq!(function.id, DefId(index));
                assert_eq!(function.expressions.len(), body.expressions.len());
                assert_eq!(function.locals.len(), body.locals.len());
                assert_eq!(function.blocks.len(), body.block_flows.len());
                assert!(body.block_flows[function.body.0].returns_only());
                assert!(signature.params.len() <= body.locals.len());
                assert_eq!(&body.locals[..signature.params.len()], &signature.params);
                TypedFunction {
                    function,
                    signature,
                    body,
                }
            })
    }
}
impl<'a> TypedFunction<'a> {
    pub(super) fn hir(&self) -> &'a Function {
        self.function
    }
    pub(super) fn signature(&self) -> &'a Signature {
        self.signature
    }
    pub(super) fn expression_ty(&self, id: ExprId) -> Ty {
        self.body.expressions[id.0]
    }
    pub(super) fn local_ty(&self, id: LocalId) -> Ty {
        self.body.locals[id.0]
    }
    pub(super) fn block_flow(&self, id: BodyBlockId) -> FlowSummary {
        self.body.block_flows[id.0]
    }
}

fn mismatch(expected: Ty, actual: Ty, span: super::source::Span) -> Box<Diagnostic> {
    Diagnostic::new(
        "E0300",
        "type",
        format!("type mismatch: expected {expected}, found {actual}"),
        Some(span),
    )
}
/// Function-local facts from a successful build session. No borrowed source,
/// symbol table or verification authority survives into the next request.
#[derive(Debug)]
pub(super) struct FunctionCache<T> {
    previous: Option<(usize, Box<TypedProgram>)>,
    owned: Option<Box<T>>,
    limit: usize,
    reused: usize,
}

// The scalar checker can be built independently of the owned backend.
pub(super) trait Retained {
    fn bytes(&self) -> usize;
}

#[cfg(test)]
impl Retained for () {
    fn bytes(&self) -> usize {
        0
    }
}

impl<T> Default for FunctionCache<T> {
    fn default() -> Self {
        Self {
            previous: None,
            owned: None,
            limit: 0,
            reused: 0,
        }
    }
}

impl<T> FunctionCache<T> {
    pub(super) fn begin(&mut self, limit: usize)
    where
        T: Retained,
    {
        self.reused = 0;
        self.limit = limit;
        if self
            .previous
            .as_ref()
            .is_some_and(|(bytes, _)| *bytes > limit)
        {
            self.previous = None;
        }
        if self
            .owned
            .as_ref()
            .is_some_and(|cache| cache.bytes() > limit)
        {
            self.owned = None;
        }
    }

    pub(super) fn take_owned(&mut self) -> (usize, Option<Box<T>>) {
        self.previous = None;
        (self.limit, self.owned.take())
    }

    pub(super) fn retain_owned(&mut self, retained: Option<Box<T>>, reused: usize) {
        self.owned = retained;
        self.reused = reused;
    }

    pub(super) fn reused(&self) -> usize {
        self.reused
    }

    pub(super) fn retain(&mut self, program: TypedProgram) {
        self.owned = None;
        let bytes = program.retained_bytes();
        self.previous = (bytes <= self.limit).then(|| (bytes, Box::new(program)));
    }
}

impl TypedProgram {
    fn retained_bytes(&self) -> usize {
        fn storage<T>(values: &Vec<T>) -> usize {
            values.capacity().saturating_mul(std::mem::size_of::<T>())
        }
        let mut bytes = std::mem::size_of::<Self>();
        let mut charge = |n| bytes = bytes.saturating_add(n);
        charge(storage(&self.program.signatures));
        charge(storage(&self.program.functions));
        charge(storage(&self.bodies));
        for signature in &self.program.signatures {
            charge(storage(&signature.params));
        }
        for function in &self.program.functions {
            charge(storage(&function.locals));
            charge(storage(&function.expressions));
            for expression in &function.expressions {
                if let ExprKind::Call { args, .. } = &expression.kind {
                    charge(storage(args));
                }
            }
            charge(storage(&function.blocks));
            for block in &function.blocks {
                charge(storage(&block.body));
            }
        }
        for body in &self.bodies {
            charge(storage(&body.expressions));
            charge(storage(&body.locals));
            charge(storage(&body.block_flows));
        }
        bytes
    }
}

// The reused tables hold only types and control-flow summaries. Keep the
// freshly resolved nodes, including their current file IDs, operator locations
// and AST ordinals, for diagnostics, lowering and source association.
fn same_expression(a: &Expr, b: &Expr) -> bool {
    use ExprKind::*;
    match (&a.kind, &b.kind) {
        (
            Conversion { op, operand, .. },
            Conversion {
                op: other,
                operand: rhs,
                ..
            },
        ) => op == other && operand == rhs,
        (Negate { operand, .. }, Negate { operand: other, .. })
        | (Not { operand, .. }, Not { operand: other, .. }) => operand == other,
        (
            Logical {
                op, left, right, ..
            },
            Logical {
                op: other,
                left: l,
                right: r,
                ..
            },
        ) => op == other && left == l && right == r,
        (
            Comparison {
                op, left, right, ..
            },
            Comparison {
                op: other,
                left: l,
                right: r,
                ..
            },
        ) => op == other && left == l && right == r,
        (
            Arithmetic {
                op, left, right, ..
            },
            Arithmetic {
                op: other,
                left: l,
                right: r,
                ..
            },
        ) => op == other && left == l && right == r,
        _ => a.kind == b.kind,
    }
}

fn same_body(before: &Function, after: &Function) -> bool {
    let locals = |local: &Local| (local.mutable, local.annotation);
    before.id == after.id
        && before.body == after.body
        && before
            .locals
            .iter()
            .map(locals)
            .eq(after.locals.iter().map(locals))
        && before.expressions.len() == after.expressions.len()
        && before
            .expressions
            .iter()
            .zip(&after.expressions)
            .all(|(a, b)| same_expression(a, b))
        && before.blocks.len() == after.blocks.len()
        && before.blocks.iter().zip(&after.blocks).all(|(a, b)| {
            a.body.len() == b.body.len()
                && a.body
                    .iter()
                    .zip(&b.body)
                    .all(|(a, b)| match (&a.kind, &b.kind) {
                        (
                            StmtKind::Assign { local, value, .. },
                            StmtKind::Assign {
                                local: target,
                                value: rhs,
                                ..
                            },
                        ) => local == target && value == rhs,
                        _ => a.kind == b.kind,
                    })
        })
}

// check_body reads this resolved function, its signature and the signatures
// of its direct callees. Type facts contain no source references. Compare the
// actual inputs, including local IDs, control flow and call targets, after
// resolving the current project. A changed implementation alone cannot alter
// the type of a call.
fn reusable(function: &Function, new: &Program, old: &Program) -> bool {
    let signature_matches = |id: DefId| {
        matches!((old.signatures.get(id.0), new.signatures.get(id.0)),
            (Some(before), Some(after)) if before.params == after.params && before.result == after.result)
    };
    old.functions
        .get(function.id.0)
        .is_some_and(|before| same_body(before, function))
        && signature_matches(function.id)
        && function.expressions.iter().all(|expr| match expr.kind {
            ExprKind::Call { target, .. } => signature_matches(target),
            _ => true,
        })
}

pub fn check(program: Program) -> Result<TypedProgram, Vec<Diagnostic>> {
    check_with_cache::<()>(program, None)
}

pub(super) fn check_with_cache<T>(
    program: Program,
    mut cache: Option<&mut FunctionCache<T>>,
) -> Result<TypedProgram, Vec<Diagnostic>> {
    let mut previous = cache
        .as_deref_mut()
        .and_then(|cache| {
            cache.owned = None;
            cache.previous.take()
        })
        .map(|(_, typed)| (typed.program, typed.bodies.into_iter()));
    let mut reused = 0;
    let mut bodies = Vec::new();
    let mut diagnostics = Vec::new();
    for (position, function) in program.functions.iter().enumerate() {
        let hit = previous.as_mut().and_then(|(old, bodies)| {
            let body = bodies.next()?;
            (function.id.0 == position && reusable(function, &program, old)).then_some(body)
        });
        if let Some(body) = hit {
            reused += 1;
            bodies.push(body);
        } else {
            match check_body(&program, function) {
                Ok(body) => bodies.push(body),
                Err(error) => diagnostics.push(*error),
            }
        }
        if diagnostics.len() >= MAX_DIAGNOSTICS {
            break;
        }
    }
    if let Some(cache) = cache {
        cache.reused = reused;
    }
    #[cfg(test)]
    measurement::bodies_capacity(bodies.capacity());
    if diagnostics.is_empty() {
        Ok(TypedProgram { program, bodies })
    } else {
        Err(diagnostics)
    }
}
fn check_body(program: &Program, function: &Function) -> Result<TypedBody, Box<Diagnostic>> {
    let signature = &program.signatures[function.id.0];
    let mut locals = vec![None; function.locals.len()];
    for (index, ty) in signature.params.iter().enumerate() {
        locals[index] = Some(*ty);
    }
    let mut expressions = Vec::with_capacity(function.expressions.len());
    let mut next_expr = 0;
    // A continuation frame records each statement-list result without Rust
    // recursion. Both children complete before their parent's flow is resumed.
    enum Frame {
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
    }
    #[cfg(test)]
    measurement::frame_layout(
        std::mem::size_of::<Frame>(),
        std::mem::align_of::<Frame>(),
        std::mem::size_of::<Vec<Frame>>(),
    );
    let mut block_flows: Vec<Option<FlowSummary>> = vec![None; function.blocks.len()];
    let mut frames = vec![Frame::Block {
        block: function.body,
        index: 0,
        flow: FlowSummary::FALLTHROUGH,
        active_loop: None,
    }];
    while let Some(frame) = frames.pop() {
        #[cfg(test)]
        measurement::frames_capacity(frames.capacity());
        let (block, index, mut flow, active_loop) = match frame {
            Frame::Block {
                block,
                index,
                flow,
                active_loop,
            } => (block, index, flow, active_loop),
            Frame::IfJoin {
                block,
                index,
                before,
                active_loop,
                then_block,
                else_block,
            } => {
                let then_flow = block_flows[then_block.0].expect("then arm was checked");
                let else_flow = else_block.map_or(FlowSummary::FALLTHROUGH, |id| {
                    block_flows[id.0].expect("else arm was checked")
                });
                (
                    block,
                    index,
                    before.then(then_flow.union(else_flow)),
                    active_loop,
                )
            }
            Frame::WhileJoin {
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
            return Err(Diagnostic::new(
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
            StmtKind::Let { init, .. }
            | StmtKind::Assign { value: init, .. }
            | StmtKind::Expr(init) => Some(init),
            StmtKind::Return(value) => value,
            StmtKind::Break { .. } | StmtKind::Continue { .. } => None,
            StmtKind::If { condition, .. } | StmtKind::While { condition, .. } => Some(condition),
        };
        // Resolver emits children before parents and statement roots in source order.
        if let Some(root) = root {
            while next_expr <= root.0 {
                let expr = &function.expressions[next_expr];
                let ty = match &expr.kind {
                    ExprKind::Bool(value) => {
                        let _literal_value = *value;
                        Ty::Bool
                    }
                    ExprKind::Unit => Ty::Unit,
                    ExprKind::I32(_) => Ty::I32,
                    ExprKind::Local(id) => {
                        locals[id.0].expect("resolved locals are initialized before use")
                    }
                    ExprKind::Group(inner) => expressions[inner.0],
                    ExprKind::Conversion { op, operand, .. } => {
                        let (expected, result) = match op {
                            ConversionOp::ToU8Checked => (Ty::I32, Ty::U8),
                            ConversionOp::ToI32 => (Ty::U8, Ty::I32),
                            ConversionOp::ToI64 => (Ty::I32, Ty::I64),
                            ConversionOp::ToI32Checked => (Ty::I64, Ty::I32),
                            ConversionOp::ToCharChecked | ConversionOp::CharToU32 => {
                                return Err(Diagnostic::new(
                                    "E0300",
                                    "type",
                                    "character conversion requires the owned typed source path",
                                    Some(expr.span),
                                ))
                            }
                            ConversionOp::ToFloat(_)
                            | ConversionOp::FloatToBits
                            | ConversionOp::FloatSqrt
                            | ConversionOp::FloatFromBits(_) => return Err(Diagnostic::new(
                                "E0300",
                                "type",
                                "floating-point conversion requires the owned typed source path",
                                Some(expr.span),
                            )),
                            ConversionOp::ToIntegerChecked(_) => {
                                return Err(Diagnostic::new(
                                    "E0300",
                                    "type",
                                    "integer conversion requires the owned typed source path",
                                    Some(expr.span),
                                ))
                            }
                        };
                        let actual = expressions[operand.0];
                        if actual != expected {
                            return Err(mismatch(
                                expected,
                                actual,
                                function.expressions[operand.0].span,
                            ));
                        }
                        result
                    }
                    ExprKind::Negate { operand, .. } => {
                        let actual = expressions[operand.0];
                        if actual != Ty::I32 {
                            return Err(mismatch(
                                Ty::I32,
                                actual,
                                function.expressions[operand.0].span,
                            ));
                        }
                        Ty::I32
                    }
                    ExprKind::Not { operand, .. } => {
                        let actual = expressions[operand.0];
                        if actual != Ty::Bool {
                            return Err(mismatch(
                                Ty::Bool,
                                actual,
                                function.expressions[operand.0].span,
                            ));
                        }
                        Ty::Bool
                    }
                    ExprKind::Logical { left, right, .. } => {
                        for operand in [left, right] {
                            let actual = expressions[operand.0];
                            if actual != Ty::Bool {
                                return Err(mismatch(
                                    Ty::Bool,
                                    actual,
                                    function.expressions[operand.0].span,
                                ));
                            }
                        }
                        Ty::Bool
                    }
                    ExprKind::Comparison {
                        op, left, right, ..
                    } => {
                        let left_ty = expressions[left.0];
                        let expected = match op {
                            ComparisonOp::Equal | ComparisonOp::NotEqual => {
                                if !matches!(left_ty, Ty::I32 | Ty::Bool | Ty::U8) {
                                    return Err(Diagnostic::new(
                                        "E0300", "type",
                                        format!("equality requires i32 or bool operands, found {left_ty}"),
                                        Some(function.expressions[left.0].span),
                                    ));
                                }
                                left_ty
                            }
                            ComparisonOp::Less
                            | ComparisonOp::LessEqual
                            | ComparisonOp::Greater
                            | ComparisonOp::GreaterEqual => {
                                if !matches!(left_ty, Ty::I32 | Ty::U8) {
                                    return Err(mismatch(
                                        Ty::I32,
                                        left_ty,
                                        function.expressions[left.0].span,
                                    ));
                                }
                                left_ty
                            }
                        };
                        let right_ty = expressions[right.0];
                        if right_ty != expected {
                            return Err(mismatch(
                                expected,
                                right_ty,
                                function.expressions[right.0].span,
                            ));
                        }
                        Ty::Bool
                    }
                    ExprKind::Arithmetic { left, right, .. } => {
                        for operand in [left, right] {
                            let actual = expressions[operand.0];
                            if actual != Ty::I32 {
                                return Err(mismatch(
                                    Ty::I32,
                                    actual,
                                    function.expressions[operand.0].span,
                                ));
                            }
                        }
                        Ty::I32
                    }
                    ExprKind::Call { target, args } => {
                        let called = &program.signatures[target.0];
                        if args.len() != called.params.len() {
                            return Err(Diagnostic::new(
                                "E0301",
                                "type",
                                format!(
                                    "wrong argument count: expected {}, found {}",
                                    called.params.len(),
                                    args.len()
                                ),
                                Some(expr.span),
                            )
                            .secondary(called.span, "function declared here"));
                        }
                        for (arg, expected) in args.iter().zip(&called.params) {
                            let actual = expressions[arg.0];
                            if actual != *expected {
                                return Err(mismatch(
                                    *expected,
                                    actual,
                                    function.expressions[arg.0].span,
                                )
                                .secondary(called.span, "function declared here"));
                            }
                        }
                        called.result
                    }
                };
                expressions.push(ty);
                next_expr += 1;
            }
        }
        match statement.kind {
            StmtKind::Let { local, init } => {
                let actual = expressions[init.0];
                if let Some(expected) = function.locals[local.0].annotation {
                    if expected != actual {
                        return Err(
                            mismatch(expected, actual, function.expressions[init.0].span)
                                .secondary(function.locals[local.0].span, "binding declared here"),
                        );
                    }
                }
                locals[local.0] = Some(actual);
            }
            StmtKind::Assign {
                local,
                target_span,
                value,
                ..
            } => {
                let declaration = &function.locals[local.0];
                if !declaration.mutable {
                    return Err(Diagnostic::new(
                        "E0304",
                        "type",
                        "assignment requires a mutable local",
                        Some(target_span),
                    )
                    .secondary(declaration.span, "immutable binding declared here"));
                }
                let expected =
                    locals[local.0].expect("resolved assignment target has an initializer");
                let actual = expressions[value.0];
                if actual != expected {
                    return Err(
                        mismatch(expected, actual, function.expressions[value.0].span)
                            .secondary(declaration.span, "binding declared here"),
                    );
                }
            }
            StmtKind::Expr(_) => {}
            StmtKind::Return(value) => {
                let actual = value.map_or(Ty::Unit, |id| expressions[id.0]);
                if signature.result != actual {
                    return Err(mismatch(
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
            StmtKind::While {
                loop_id,
                condition,
                body,
            } => {
                let actual = expressions[condition.0];
                if actual != Ty::Bool {
                    return Err(mismatch(
                        Ty::Bool,
                        actual,
                        function.expressions[condition.0].span,
                    ));
                }
                assert_eq!(
                    loop_id.0, body.0,
                    "resolved loop ID is its unique body block"
                );
                frames.push(Frame::WhileJoin {
                    block,
                    index: index + 1,
                    before: flow,
                    active_loop,
                    body,
                });
                frames.push(Frame::Block {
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
                let actual = expressions[condition.0];
                if actual != Ty::Bool {
                    return Err(mismatch(
                        Ty::Bool,
                        actual,
                        function.expressions[condition.0].span,
                    ));
                }
                frames.push(Frame::IfJoin {
                    block,
                    index: index + 1,
                    before: flow,
                    active_loop,
                    then_block,
                    else_block,
                });
                if let Some(otherwise) = else_block {
                    frames.push(Frame::Block {
                        block: otherwise,
                        index: 0,
                        flow: FlowSummary::FALLTHROUGH,
                        active_loop,
                    });
                }
                frames.push(Frame::Block {
                    block: then_block,
                    index: 0,
                    flow: FlowSummary::FALLTHROUGH,
                    active_loop,
                });
                continue;
            }
        }
        frames.push(Frame::Block {
            block,
            index: index + 1,
            flow,
            active_loop,
        });
    }
    if !block_flows[function.body.0]
        .expect("function body was checked")
        .returns_only()
    {
        return Err(Diagnostic::new(
            "E0302",
            "type",
            "function requires an explicit terminal return",
            Some(function.end),
        ));
    }
    #[cfg(test)]
    let locals_source_capacity = locals.capacity();
    let locals: Vec<Ty> = locals
        .into_iter()
        .map(|ty| ty.expect("all resolved locals have typed initializers"))
        .collect();
    #[cfg(test)]
    let locals_destination_capacity = locals.capacity();
    assert_eq!(next_expr, function.expressions.len());
    #[cfg(test)]
    let block_flows_source_capacity = block_flows.capacity();
    let block_flows: Vec<FlowSummary> = block_flows
        .into_iter()
        .map(|flow| flow.expect("all resolved blocks have checked flow"))
        .collect();
    #[cfg(test)]
    measurement::body_finished(
        frames.capacity(),
        expressions.capacity(),
        locals_source_capacity,
        locals_destination_capacity,
        block_flows_source_capacity,
        block_flows.capacity(),
    );
    Ok(TypedBody {
        expressions,
        locals,
        block_flows,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{hir, lexer, parser, source::SourceMap};
    fn checked(text: &str) -> TypedProgram {
        let mut sources = SourceMap::new();
        let id = sources.add("input.ox".into(), text.into());
        let source = sources.get(id);
        let ast = parser::parse(source, lexer::lex(source).unwrap()).unwrap();
        check(hir::resolve(source, &ast).unwrap()).unwrap()
    }
    fn resolved(text: &str) -> Program {
        let mut sources = SourceMap::new();
        let id = sources.add("module.ox".into(), text.into());
        let source = sources.get(id);
        let ast = parser::parse(source, lexer::lex(source).unwrap()).unwrap();
        hir::resolve(source, &ast).unwrap()
    }

    #[test]
    fn cached_type_facts_recheck_direct_calls_and_reject_changed_signatures() {
        let mut cache = FunctionCache::<()>::default();
        let base = "fn a()->i32{return b();}fn b()->i32{return c();}fn c()->i32{return 1;}";
        let first = check(resolved(base)).unwrap();
        cache.begin(first.retained_bytes());
        cache.retain(first);
        let changed = check_with_cache(
            resolved(&base.replace("return 1", "return 2")),
            Some(&mut cache),
        )
        .unwrap();
        assert_eq!(cache.reused(), 2);
        cache.retain(changed);
        let invalid = base.replace("c()->i32{return 1", "c()->bool{return true");
        let cold = check(resolved(&invalid)).unwrap_err();
        let warm = check_with_cache(resolved(&invalid), Some(&mut cache)).unwrap_err();
        assert_eq!(cache.reused(), 1);
        assert_eq!(warm.len(), 1);
        assert_eq!(cold[0].primary, warm[0].primary);
        assert_eq!(cold[0].message, warm[0].message);
        assert_eq!(cold[0].code, warm[0].code);
        assert!(cache.previous.is_none());
    }

    #[test]
    fn cached_function_budget_counts_nested_capacity_and_can_shrink() {
        let text = "fn f(x:i32)->i32{let y=x;return y;}fn main()->i32{return f(42);}";
        let first = check(resolved(text)).unwrap();
        let bytes = first.retained_bytes();
        let mut cache = FunctionCache::<()>::default();
        cache.begin(bytes - 1);
        cache.retain(first);
        assert!(cache.previous.is_none());
        cache.begin(bytes);
        cache.retain(check(resolved(text)).unwrap());
        assert!(cache.previous.is_some());
        cache.begin(bytes - 1);
        assert!(cache.previous.is_none());
        let mut excess = check(resolved(text)).unwrap();
        let call = excess.program.functions[1]
            .expressions
            .iter_mut()
            .find(|e| matches!(e.kind, ExprKind::Call { .. }))
            .unwrap();
        let ExprKind::Call { args, .. } = &mut call.kind else {
            unreachable!()
        };
        args.reserve_exact(128);
        assert!(excess.retained_bytes() > bytes);
        cache.begin(bytes);
        cache.retain(excess);
        assert!(cache.previous.is_none());
    }

    #[test]
    fn function_types_survive_location_changes_but_lowering_uses_new_spans() {
        let base = "fn f(x:i32)->i32{let mut y=x;if x>0{y=x+1;}return y;}";
        let mut cache = FunctionCache::<()>::default();
        cache.begin(1024 * 1024);
        let prior = check(resolved(base)).unwrap();
        let end = prior.program.functions[0].end;
        cache.retain(prior);
        let shifted = check_with_cache(resolved(&format!("\n\n{base}")), Some(&mut cache)).unwrap();
        assert_eq!(cache.reused(), 1);
        assert_eq!(shifted.program.functions[0].end.start, end.start + 2);
        cache.retain(shifted);
        let invalid = format!("\n\n\n{}", base.replace("x+1", "x<1"));
        let warm = check_with_cache(resolved(&invalid), Some(&mut cache)).unwrap_err();
        let cold = check(resolved(&invalid)).unwrap_err();
        assert_eq!(cache.reused(), 0);
        assert_eq!(warm[0].primary, cold[0].primary);
        assert_eq!(warm[0].message, cold[0].message);
    }

    #[test]
    fn cached_locals_and_loop_control_do_not_survive_body_changes() {
        let mut cache = FunctionCache::<()>::default();
        cache.begin(1024 * 1024);
        let base = "fn f()->i32{let mut x=0;while x<2{x=x+1;}return x;}";
        for invalid in [
            base.replace("let mut x", "let     x"),
            base.replace("x=x+1", "x=true"),
            base.replace("x<2", "x+2"),
        ] {
            cache.retain(check(resolved(base)).unwrap());
            let cold = check(resolved(&invalid)).unwrap_err();
            let warm = check_with_cache(resolved(&invalid), Some(&mut cache)).unwrap_err();
            assert_eq!(cache.reused(), 0);
            assert_eq!(warm[0].code, cold[0].code);
            assert_eq!(warm[0].primary, cold[0].primary);
        }
    }

    #[test]
    fn immutable_views_expose_exact_function_signature_and_type_alignment() {
        let typed = checked("fn f(x: bool, u: ()) -> bool { let y = (x); u; return y; }");
        let views: Vec<_> = typed.functions().collect();
        assert_eq!(views.len(), 1);
        let view = &views[0];
        assert_eq!(view.signature().params, [Ty::Bool, Ty::Unit]);
        assert_eq!(view.signature().result, Ty::Bool);
        assert_eq!(view.hir().id, DefId(0));
        assert_eq!(
            (0..3)
                .map(|id| view.local_ty(LocalId(id)))
                .collect::<Vec<_>>(),
            [Ty::Bool, Ty::Unit, Ty::Bool]
        );
        assert_eq!(
            (0..4)
                .map(|id| view.expression_ty(ExprId(id)))
                .collect::<Vec<_>>(),
            [Ty::Bool, Ty::Bool, Ty::Unit, Ty::Bool]
        );
    }
    #[test]
    fn view_boundary_never_silently_truncates_internal_tables() {
        for mutation in 0..9 {
            let mut typed = checked("fn f(x: bool) -> bool { return x; }");
            match mutation {
                0 => {
                    typed.bodies.pop();
                }
                1 => {
                    typed.program.signatures.pop();
                }
                2 => {
                    typed.bodies[0].expressions.pop();
                }
                3 => {
                    typed.bodies[0].locals.pop();
                }
                4 => {
                    typed.program.functions[0].id = DefId(9);
                }
                5 => {
                    typed.bodies[0].locals[0] = Ty::Unit;
                }
                6 => {
                    typed.bodies[0].block_flows.pop();
                }
                7 => {
                    typed.program.functions[0].body = BodyBlockId(99);
                }
                _ => {
                    typed.bodies[0].block_flows[0] = FlowSummary::FALLTHROUGH;
                }
            }
            assert!(std::panic::catch_unwind(|| typed.functions().for_each(|_| {})).is_err());
        }
    }
    #[test]
    fn resolved_ids_and_complete_type_tables_survive_the_pipeline() {
        let text = "fn main() -> () { let answer = identity(true); identity(answer); return (); } fn identity(value: bool) -> bool { let result = (value); return result; }";
        let typed = checked(text);
        assert_eq!(typed.functions().len(), 2);
        assert_eq!(
            typed.bodies[0].expressions,
            [Ty::Bool, Ty::Bool, Ty::Bool, Ty::Bool, Ty::Unit]
        );
        assert_eq!(typed.bodies[0].locals, [Ty::Bool]);
        assert_eq!(typed.bodies[1].expressions, [Ty::Bool, Ty::Bool, Ty::Bool]);
        assert_eq!(typed.bodies[1].locals, [Ty::Bool, Ty::Bool]);
        assert_eq!(typed.program.functions[0].id, DefId(0));
        assert_eq!(typed.program.functions[1].id, DefId(1));
        assert!(matches!(
            typed.program.functions[0].expressions[1].kind,
            ExprKind::Call {
                target: DefId(1),
                ..
            }
        ));
        assert!(matches!(
            typed.program.functions[1].expressions[0].kind,
            ExprKind::Local(LocalId(0))
        ));
        assert!(matches!(
            typed.program.functions[1].expressions[2].kind,
            ExprKind::Local(LocalId(1))
        ));
        let call = &typed.program.functions[0].expressions[1];
        assert_eq!(&text[call.span.start..call.span.end], "identity(true)");
        assert_eq!(format!("{typed:?}"), format!("{:?}", checked(text)));
    }
}

#[cfg(test)]
#[path = "branch_tests.rs"]
mod branch_tests;

#[cfg(test)]
mod loop_flow_tests {
    use super::*;
    use crate::frontend::{lexer, parser, source::SourceMap};

    fn resolved(text: &str) -> Program {
        let mut sources = SourceMap::new();
        let id = sources.add("loop-flow.ox".into(), text.into());
        let source = sources.get(id);
        let ast = parser::parse(source, lexer::lex(source).unwrap()).unwrap();
        super::super::hir::resolve(source, &ast).unwrap()
    }

    #[test]
    fn outcome_projection_preserves_field_order_and_debug_for_all_forms() {
        let expected = [
            (false, false, false, false),
            (true, false, false, false),
            (false, true, false, false),
            (true, true, false, false),
            (false, false, true, false),
            (true, false, true, false),
            (false, true, true, false),
            (true, true, true, false),
            (false, false, false, true),
            (true, false, false, true),
            (false, true, false, true),
            (true, true, false, true),
            (false, false, true, true),
            (true, false, true, true),
            (false, true, true, true),
            (true, true, true, true),
        ];
        for (bits, outcomes) in expected.into_iter().enumerate() {
            let flow = FlowSummary::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
            assert_eq!(flow.outcomes(), outcomes, "{bits:04b}");
            let (fallthrough, returns, breaks, continues) = outcomes;
            assert_eq!(
                format!("{flow:?}"),
                format!(
                    "FlowSummary {{ fallthrough: {fallthrough}, returns: {returns}, breaks: {breaks}, continues: {continues} }}"
                ),
                "{bits:04b}"
            );
        }
    }

    #[test]
    fn outcome_union_and_sequence_cover_the_complete_truth_table() {
        fn outcomes(bits: u8) -> FlowSummary {
            FlowSummary::new(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0)
        }
        for left in 0u8..16 {
            let before = outcomes(left);
            assert_eq!(before.falls_through(), left & 1 != 0);
            assert_eq!(before.returns_only(), left == 2);
            assert_eq!(before.after_while(), outcomes(1 | (left & 2)));
            for right in 0u8..16 {
                let next = outcomes(right);
                assert_eq!(before.union(next), outcomes(left | right));
                // Enumerate individual paths: terminal paths keep their exit;
                // each fallthrough path can take every exit of the next list.
                let mut expected = 0;
                for exit in [1, 2, 4, 8] {
                    if left & exit != 0 {
                        expected |= if exit == 1 { right } else { exit };
                    }
                }
                assert_eq!(
                    before.then(next),
                    outcomes(expected),
                    "{left:04b}; {right:04b}"
                );
            }
        }
    }

    #[test]
    fn partial_branches_keep_prior_exits_and_nested_loops_consume_only_their_exits() {
        let returning = FlowSummary::RETURN;
        let breaking = FlowSummary::BREAK;
        let continuing = FlowSummary::CONTINUE;
        let falling = FlowSummary::FALLTHROUGH;
        for (body, expected) in [
            (
                "if a { return; } if b { break; } continue;",
                returning.union(breaking).union(continuing),
            ),
            (
                "if a { return; } while b { break; } continue;",
                returning.union(continuing),
            ),
            (
                "if a { break; } while b { return; } continue;",
                returning.union(breaking).union(continuing),
            ),
            ("if a { break; }", falling.union(breaking)),
            ("if a { continue; }", falling.union(continuing)),
            (
                "while a { if b { return; } else { break; } } continue;",
                returning.union(continuing),
            ),
            ("while a { continue; } break;", breaking),
            ("if a { return; } if b {} return;", returning),
        ] {
            let text = format!("fn f(a: bool, b: bool) -> () {{ while a {{ {body} }} return; }}");
            let typed = check(resolved(&text)).unwrap();
            let view = typed.functions().next().unwrap();
            assert_eq!(view.block_flow(BodyBlockId(1)), expected, "{body}");
            assert_eq!(view.block_flow(view.hir().body), returning, "{body}");
        }
    }

    #[test]
    fn all_terminal_arm_pairs_reject_following_statements_and_keep_return_only_text() {
        for left in ["return;", "break;", "continue;"] {
            for right in ["return;", "break;", "continue;"] {
                let text = format!("fn f(c: bool) -> () {{ while c {{ if c {{ {left} }} else {{ {right} }} true; }} return; }}");
                let errors = check(resolved(&text)).unwrap_err();
                assert_eq!(errors.len(), 1);
                let error = &errors[0];
                assert_eq!(error.code, "E0303");
                let span = error.primary.unwrap();
                assert_eq!(&text[span.start..span.end], "true;");
                let expected = if left == "return;" && right == "return;" {
                    "statement after terminal return is unavailable in typed-preview"
                } else {
                    "statement after terminal control transfer is unavailable in typed-preview"
                };
                assert_eq!(error.message, expected);
            }
        }
        for body in [
            "break; true;",
            "continue; true;",
            "if c { return; } break; true;",
            "if c { break; } continue; true;",
            "if c { continue; } return; true;",
        ] {
            let text = format!("fn f(c: bool) -> () {{ while c {{ {body} }} return; }}");
            let error = check(resolved(&text)).unwrap_err().remove(0);
            assert_eq!(error.code, "E0303");
            assert_eq!(
                error.message,
                "statement after terminal control transfer is unavailable in typed-preview"
            );
            let span = error.primary.unwrap();
            assert_eq!(&text[span.start..span.end], "true;");
        }
    }

    #[test]
    fn while_keeps_false_edge_and_checks_literal_false_branches() {
        for body in [
            "return;",
            "break;",
            "continue;",
            "if true { break; } else { continue; }",
        ] {
            let text = format!("fn f() -> () {{ while true {{ {body} }} }}");
            assert_eq!(check(resolved(&text)).unwrap_err()[0].code, "E0302");
        }
        for text in [
            "fn f() -> () { while false { if false { break; } else { let x: bool = 1; } } return; }",
            "fn f() -> () { while false { if true { continue; } else { return 1; } } return; }",
        ] {
            assert_eq!(check(resolved(text)).unwrap_err()[0].code, "E0300");
        }
    }

    #[test]
    fn typechecker_rejects_broken_resolved_loop_target_invariants() {
        for replacement in [LoopId(1), LoopId(0), LoopId(99)] {
            let mut program =
                resolved("fn f() -> () { while true { while true { break; } } return; }");
            let StmtKind::Break { target } = &mut program.functions[0].blocks[2].body[0].kind
            else {
                panic!("fixture has the innermost break");
            };
            *target = replacement;
            assert!(std::panic::catch_unwind(|| check(program)).is_err());
        }
    }
}
