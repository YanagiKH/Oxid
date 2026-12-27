//! A reference result is a checked reborrow of a single parameter path.
//! Nothing may run before or after its selection. At each call the path is
//! borrowed in the caller, so no reference points into a returned frame.
use super::*;

pub(in super::super) fn reference_result(ty: ast::TypeSyntax) -> bool {
    ty.named_reference_mode().is_some()
}

pub(in super::super) struct Selection {
    pub(in super::super) path: Span,
    pub(in super::super) result: ParameterTy,
}

pub(in super::super) fn selection(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    id: DefId,
) -> Result<Option<Selection>, Box<Diagnostic>> {
    if id.0 >= index.source_function_count() {
        return Ok(None);
    }
    let (key, module) = index.function(id)?;
    let ast = index.sources().ast(module)?;
    let f = &ast.functions[key.index];
    if !reference_result(f.result) {
        return Ok(None);
    }
    let path = index::returned_path(index.sources(), ast, f, work)?;
    let param = &f.params[0];
    let receiver = index.instantiated_parameter(id, param.ty, work)?;
    let result = index.instantiated_parameter(id, f.result, work)?;
    let kind = if f.result.named_reference_mode() == Some(true) {
        BorrowKind::Exclusive
    } else {
        BorrowKind::Shared
    };
    if !matches!(receiver, ParameterTy::Reference { kind: k, referent: BorrowedTy::Exact(_), .. } if k == kind)
        || !matches!(result, ParameterTy::Reference { kind: k, referent: BorrowedTy::Exact(_), .. } if k == kind)
    {
        return Err(error(
            "E0312",
            format_args!(
                "the parameter, return type and returned path must use the same borrow mode"
            ),
            path,
        ));
    }
    Ok(Some(Selection { path, result }))
}

pub(in super::super) fn runtime_result(
    index: &DeclarationIndex<'_>,
    work: &WorkMeter,
    id: DefId,
    syntax: ast::TypeSyntax,
) -> Result<ValueTy, Box<Diagnostic>> {
    if reference_result(syntax) {
        // The only operation is a caller-side projection. Ordinary runtime
        // calls to this signature are rejected by the expression checker.
        selection(index, work, id)?.ok_or_else(|| invalid_signature_identity(syntax.span))?;
        Ok(ValueTy::Scalar(Ty::Unit))
    } else {
        index.instantiated_value(id, syntax, work)
    }
}

pub(super) struct BorrowCall {
    pub(super) target: DefId,
    pub(super) place: BorrowPlace,
    pub(super) kind: BorrowKind,
}

impl Resolver<'_, '_> {
    pub(super) fn returned_borrow(
        &mut self,
        init: ast::ExprId,
        enabled: bool,
    ) -> Result<Option<BorrowCall>, Box<Diagnostic>> {
        if !enabled {
            return Ok(None);
        }
        let expr = &self.ast.expressions[init.0];
        let (template, args) = match &expr.kind {
            ast::ExprKind::Call { callee, args } => (
                self.index.query(self.work).callee(
                    self.context.module(),
                    ItemPathRef {
                        file: expr.span.file,
                        path: *callee,
                    },
                    false,
                )?,
                args,
            ),
            ast::ExprKind::QualifiedValue {
                path,
                args: Some(args),
            } => {
                let endpoint = self.qualified_endpoint(*path, true, expr.span)?;
                let QualifiedValueEndpoint::Function(target) = endpoint else {
                    return Ok(None);
                };
                (target, args)
            }
            _ => return Ok(None),
        };
        let target = self
            .index
            .instantiated_call(self.context.function(), init, template)?;
        if selection(self.index, self.work, target)?.is_none() {
            return Ok(None);
        }
        let invalid = || {
            error(
                "E0300",
                format_args!("a reference result requires one whole borrowed argument"),
                expr.span,
            )
        };
        let [arg @ ast::Argument::Borrow { place, .. }] = args.as_slice() else {
            return Err(invalid());
        };
        if matches!(place, ast::BorrowPlace::Range { .. }) {
            return Err(invalid());
        }
        let Argument::Borrow {
            kind,
            place,
            name_span,
            ..
        } = self.argument(arg)?
        else {
            return Err(invalid());
        };
        if self.text(name_span).contains('.') {
            return Err(invalid());
        }
        Ok(Some(BorrowCall {
            target,
            kind,
            place,
        }))
    }
}
