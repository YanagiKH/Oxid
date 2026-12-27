//! Translate closed scalar functions. Validate the entire result before emitting it.
mod libraries;
mod modules;
use proc_macro2::{TokenStream, TokenTree};
use std::{collections::BTreeMap, fs, io::Read, path::Path};
use syn::{visit::Visit, BinOp, Expr, FnArg, Item, Lit, Pat, ReturnType, Stmt, Type, UnOp};

const MAX_BYTES: u64 = 64 * 1024;
type Unsupported<T> = Result<T, &'static str>;

fn read_file(path: &Path) -> Result<syn::File, String> {
    if path.extension().is_none_or(|ext| ext != "rs") || !path.is_file() {
        return Err("expected a regular .rs file".into());
    }
    let mut input = String::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_BYTES + 1).read_to_string(&mut input))
        .map_err(|error| error.to_string())?;
    if input.len() as u64 > MAX_BYTES {
        return Err("split the source into files of at most 64 KiB".into());
    }
    let tokens = input
        .parse::<TokenStream>()
        .map_err(|e| format!("line {}: {e}", e.span().start().line))?;
    limit_syntax(tokens.clone(), 0, &mut 0)?;
    let file: syn::File =
        syn::parse2(tokens).map_err(|e| format!("line {}: {e}", e.span().start().line))?;
    let mut attributes = Attributes::default();
    attributes.visit_file(&file);
    if let Some(line) = attributes.0 {
        return Err(format!(
            "line {line}: attributes and documentation comments require manual review"
        ));
    }
    Ok(file)
}

pub(super) fn module(path: &Path, checked: bool, include_modules: bool) -> Result<String, String> {
    let output = if include_modules {
        modules::convert(path, checked)?
    } else {
        standalone(read_file(path)?, checked)?
    };
    validate(output)
}

pub(super) fn library(
    manifest: &Path,
    metadata: &serde_json::Value,
    checked: bool,
) -> Result<String, String> {
    let libraries = libraries::resolve(manifest, metadata)?;
    validate(modules::libraries(libraries, checked)?)
}

fn validate(output: String) -> Result<String, String> {
    crate::frontend::check_generated_module(&output)
        .map_err(|e| format!("generated Oxid failed type checking\n{e}"))?;
    Ok(output)
}

fn standalone(file: syn::File, checked: bool) -> Result<String, String> {
    if file.items.is_empty() {
        return Err("expected at least one function".into());
    }
    // Collect the whole file first so a forward call has the same meaning
    // as a call to a preceding declaration. No dependencies are loaded.
    let mut signatures = BTreeMap::new();
    let mut functions = Vec::new();
    for item in &file.items {
        let Item::Fn(function) = item else {
            return Err("only standalone functions can be converted. Move imports, types, constants and macros to a separate file".into());
        };
        let id = &function.sig.ident;
        if signatures
            .insert(id.to_string(), function.sig.inputs.len())
            .is_some()
        {
            return Err(format!(
                "line {}: duplicate function {id}",
                id.span().start().line
            ));
        }
        functions.push(function);
    }
    let mut output = String::new();
    for function in functions {
        let name = &function.sig.ident;
        if !output.is_empty() {
            output.push('\n');
        }
        emit_function(function, checked, &signatures, None, &mut output)
            .map_err(|e| format!("line {}: function {name}: {e}", name.span().start().line))?;
    }
    Ok(output)
}

// Bound recursive parsing and expression lowering before handing the tokens to syn.
fn limit_syntax(tokens: TokenStream, depth: usize, count: &mut usize) -> Unsupported<()> {
    if depth > 24 {
        return Err("source exceeds 24 nested groups");
    }
    for token in tokens {
        *count += 1;
        if *count > 256 {
            return Err("split the source into files of at most 256 tokens");
        }
        if let TokenTree::Group(group) = token {
            limit_syntax(group.stream(), depth + 1, count)?;
        }
    }
    Ok(())
}

#[derive(Default)]
struct Attributes(Option<usize>);

impl Visit<'_> for Attributes {
    fn visit_attribute(&mut self, attr: &syn::Attribute) {
        self.0.get_or_insert(attr.pound_token.span.start().line);
    }
}

fn name(ident: &syn::Ident) -> Unsupported<String> {
    let value = ident.to_string();
    if value.starts_with("r#") || !value.is_ascii() {
        return Err("use ASCII identifiers without raw prefixes");
    }
    Ok(value)
}

fn scalar(ty: &Type) -> Unsupported<&'static str> {
    if let Type::Path(path) = ty {
        if path.qself.is_none() {
            if path.path.is_ident("i32") {
                return Ok("i32");
            }
            if path.path.is_ident("bool") {
                return Ok("bool");
            }
        }
    }
    Err("only i32 and bool values are supported. Review references, lifetimes and ownership manually")
}

fn binding(pat: &Pat) -> Unsupported<String> {
    if let Pat::Ident(id) = pat {
        if id.by_ref.is_none() && id.mutability.is_none() && id.subpat.is_none() {
            return name(&id.ident);
        }
    }
    Err("use an immutable name without a pattern")
}

#[derive(Clone)]
struct Scope<'a> {
    checked: bool,
    functions: &'a BTreeMap<String, usize>,
    context: Option<modules::Context<'a>>,
    locals: BTreeMap<String, bool>,
}

impl Scope<'_> {
    fn local_name<'b>(&'b self, original: &'b str) -> &'b str {
        if self.locals.contains_key(original) {
            if let Some(name) = self.context.and_then(|ctx| ctx.local_name(original)) {
                return name;
            }
        }
        original
    }
}

fn emit_function(
    f: &syn::ItemFn,
    checked: bool,
    functions: &BTreeMap<String, usize>,
    context: Option<modules::Context<'_>>,
    out: &mut String,
) -> Unsupported<()> {
    let mut scope = Scope {
        checked,
        functions,
        context,
        locals: BTreeMap::new(),
    };
    let sig = &f.sig;
    if !matches!(sig.safety, syn::Safety::Default) || sig.abi.is_some() || sig.variadic.is_some() {
        return Err("unsafe code and external calling conventions require manual review");
    }
    if sig.asyncness.is_some() || sig.constness.is_some() || f.modifiers.require_empty().is_err() {
        return Err("async, const and specialized functions require manual review");
    }
    if !sig.generics.params.is_empty() || sig.generics.where_clause.is_some() {
        return Err("generics, lifetimes and trait bounds require manual review");
    }
    let visibility = match f.vis {
        syn::Visibility::Public(_) if context.is_some_and(|c| c.private_helper()) => "",
        syn::Visibility::Public(_) => "pub ",
        syn::Visibility::Inherited => "",
        _ => return Err("restricted visibility requires manual review"),
    };
    let mut params = Vec::new();
    for input in &sig.inputs {
        let FnArg::Typed(arg) = input else {
            return Err("methods require manual review");
        };
        let param = binding(&arg.pat)?;
        if scope.locals.insert(param.clone(), false).is_some() {
            return Err("duplicate parameter name");
        }
        let param = scope.local_name(&param);
        params.push(format!("{param}: {}", scalar(&arg.ty)?));
    }
    let ReturnType::Type(_, ty) = &sig.output else {
        return Err("specify an i32 or bool return type");
    };
    out.push_str(&format!(
        "{visibility}fn {}({}) -> {} {{\n",
        match context {
            Some(context) => context.emitted.to_owned(),
            None => name(&sig.ident)?,
        },
        params.join(", "),
        scalar(ty)?
    ));
    emit_block(&f.block, &scope, "    ", out)?;
    out.push_str("}\n");
    Ok(())
}

fn emit_block(
    block: &syn::Block,
    scope: &Scope<'_>,
    indent: &str,
    out: &mut String,
) -> Unsupported<()> {
    let Some((Stmt::Expr(tail, semi), statements)) = block.stmts.split_last() else {
        return Err("end the block with a value or return statement");
    };
    let mut block_scope = scope.clone();
    statements_into(statements, &mut block_scope, indent, out, false)?;
    let result = match tail {
        Expr::Return(ret) => ret.expr.as_deref().ok_or("return requires a value")?,
        _ if semi.is_none() => tail,
        _ => return Err("remove the final semicolon or use return"),
    };
    emit_result(result, &block_scope, indent, out)
}

fn statements_into(
    statements: &[Stmt],
    scope: &mut Scope<'_>,
    indent: &str,
    out: &mut String,
    in_loop: bool,
) -> Unsupported<()> {
    for statement in statements {
        match statement {
            Stmt::Local(local) => {
                let init = local.init.as_ref().ok_or("let requires an initializer")?;
                if init.diverge.is_some() || local.modifiers.require_empty().is_err() {
                    return Err("let modifiers and let-else require manual review");
                }
                let (pattern, annotation) = match &local.pat {
                    Pat::Type(typed) => (&*typed.pat, format!(": {}", scalar(&typed.ty)?)),
                    pat => (pat, String::new()),
                };
                let Pat::Ident(id) = pattern else {
                    return Err("let requires a single name without a pattern");
                };
                if id.by_ref.is_some() || id.subpat.is_some() {
                    return Err("let requires a single name without a pattern");
                }
                let local = name(&id.ident)?;
                let value = expression(&init.expr, scope)?;
                let mutable = id.mutability.is_some();
                if scope.locals.insert(local.clone(), mutable).is_some() {
                    return Err("rename the shadowed local before conversion");
                }
                let local = scope.local_name(&local);
                let mode = if mutable { "mut " } else { "" };
                out.push_str(&format!(
                    "{indent}let {mode}{local}{annotation} = {value};\n"
                ));
            }
            Stmt::Expr(expr, _) => statement_into(expr, scope, indent, out, in_loop)?,
            _ => return Err("nested declarations and macros require manual review"),
        }
    }
    Ok(())
}

fn statement_into(
    expr: &Expr,
    scope: &Scope<'_>,
    indent: &str,
    out: &mut String,
    in_loop: bool,
) -> Unsupported<()> {
    let nested = format!("{indent}    ");
    match expr {
        Expr::While(repeat) if repeat.label.is_none() => {
            let condition = expression(&repeat.cond, scope)?;
            out.push_str(&format!("{indent}while {condition} {{\n"));
            statements_into(&repeat.body.stmts, &mut scope.clone(), &nested, out, true)?;
            out.push_str(&format!("{indent}}}\n"));
        }
        Expr::ForLoop(repeat) if repeat.label.is_none() => {
            let Expr::Range(range) = repeat.expr.as_ref() else {
                return Err("for requires a half-open integer range");
            };
            let (Some(start), Some(end), syn::RangeLimits::HalfOpen(_)) =
                (&range.start, &range.end, &range.limits)
            else {
                return Err("for requires a half-open integer range");
            };
            let start = expression(start, scope)?;
            let end = expression(end, scope)?;
            let index = binding(&repeat.pat)?;
            let mut body = scope.clone();
            if body.locals.insert(index.clone(), false).is_some() {
                return Err("rename the shadowed loop variable before conversion");
            }
            let index = body.local_name(&index);
            out.push_str(&format!("{indent}for {index} in {start}..{end} {{\n"));
            statements_into(&repeat.body.stmts, &mut body, &nested, out, true)?;
            out.push_str(&format!("{indent}}}\n"));
        }
        Expr::If(branch) => {
            let condition = expression(&branch.cond, scope)?;
            out.push_str(&format!("{indent}if {condition} {{\n"));
            statements_into(
                &branch.then_branch.stmts,
                &mut scope.clone(),
                &nested,
                out,
                in_loop,
            )?;
            if let Some((_, other)) = &branch.else_branch {
                out.push_str(&format!("{indent}}} else {{\n"));
                match other.as_ref() {
                    Expr::Block(block) if block.label.is_none() => {
                        statements_into(
                            &block.block.stmts,
                            &mut scope.clone(),
                            &nested,
                            out,
                            in_loop,
                        )?;
                    }
                    Expr::If(_) => statement_into(other, scope, &nested, out, in_loop)?,
                    _ => return Err("unsupported else expression"),
                }
            }
            out.push_str(&format!("{indent}}}\n"));
        }
        Expr::Break(exit) if in_loop && exit.label.is_none() && exit.expr.is_none() => {
            out.push_str(&format!("{indent}break;\n"));
        }
        Expr::Continue(next) if in_loop && next.label.is_none() => {
            out.push_str(&format!("{indent}continue;\n"));
        }
        Expr::Return(ret) => {
            emit_result(
                ret.expr.as_deref().ok_or("return requires a value")?,
                scope,
                indent,
                out,
            )?;
        }
        Expr::Assign(assignment) => {
            assignment_into(
                &assignment.left,
                &assignment.right,
                None,
                scope,
                indent,
                out,
            )?;
        }
        Expr::Binary(binary) => {
            let operator = match binary.op {
                BinOp::AddAssign(_) => "+",
                BinOp::SubAssign(_) => "-",
                BinOp::MulAssign(_) => "*",
                BinOp::DivAssign(_) => "/",
                BinOp::RemAssign(_) => "%",
                _ => return Err("unsupported statement operator"),
            };
            if !scope.checked {
                return Err(ARITHMETIC);
            }
            assignment_into(
                &binary.left,
                &binary.right,
                Some(operator),
                scope,
                indent,
                out,
            )?;
        }
        _ => return Err("unsupported statement or labeled loop requires manual review"),
    }
    Ok(())
}

fn assignment_into(
    left: &Expr,
    right: &Expr,
    operator: Option<&str>,
    scope: &Scope<'_>,
    indent: &str,
    out: &mut String,
) -> Unsupported<()> {
    let Expr::Path(path) = left else {
        return Err("assignment requires a mutable scalar local");
    };
    let id = name(
        path.path
            .get_ident()
            .filter(|_| path.qself.is_none())
            .ok_or("assignment requires a mutable scalar local")?,
    )?;
    if scope.locals.get(&id) != Some(&true) {
        return Err("assignment requires a mutable scalar local");
    }
    let id = scope.local_name(&id);
    let value = expression(right, scope)?;
    if let Some(op) = operator {
        out.push_str(&format!("{indent}{id} = ({id} {op} {value});\n"));
    } else {
        out.push_str(&format!("{indent}{id} = {value};\n"));
    }
    Ok(())
}

fn emit_result(expr: &Expr, scope: &Scope<'_>, indent: &str, out: &mut String) -> Unsupported<()> {
    if let Expr::If(branch) = expr {
        let (_, otherwise) = branch
            .else_branch
            .as_ref()
            .ok_or("a conditional result requires else")?;
        let condition = expression(&branch.cond, scope)?;
        let nested = format!("{indent}    ");
        out.push_str(&format!("{indent}if {condition} {{\n"));
        emit_block(&branch.then_branch, scope, &nested, out)?;
        out.push_str(&format!("{indent}}} else {{\n"));
        match otherwise.as_ref() {
            Expr::Block(block) if block.label.is_none() => {
                emit_block(&block.block, scope, &nested, out)?
            }
            Expr::If(_) => emit_result(otherwise, scope, &nested, out)?,
            _ => return Err("unsupported else expression"),
        }
        out.push_str(&format!("{indent}}}\n"));
    } else {
        out.push_str(&format!("{indent}return {};\n", expression(expr, scope)?));
    }
    Ok(())
}

const ARITHMETIC: &str = "Oxid checks i32 overflow. Use --checked-arithmetic to accept checked addition, subtraction, multiplication, division, remainder and negation";

fn expression(expr: &Expr, scope: &Scope<'_>) -> Unsupported<String> {
    match expr {
        Expr::Paren(inner) => expression(&inner.expr, scope),
        Expr::Path(path) if path.qself.is_none() => {
            let id = name(
                path.path
                    .get_ident()
                    .ok_or("qualified names require manual review")?,
            )?;
            Ok(scope.local_name(&id).to_owned())
        }
        Expr::Lit(lit) => match &lit.lit {
            Lit::Bool(b) => Ok(b.value.to_string()),
            Lit::Int(n) if matches!(n.suffix(), "" | "i32") => Ok(n.base10_digits().to_owned()),
            _ => Err("only i32 and bool literals are supported"),
        },
        Expr::Unary(unary) => {
            let op = match unary.op {
                UnOp::Not(_) => "!",
                UnOp::Neg(_) if matches!(unary.expr.as_ref(), Expr::Lit(_)) => "-",
                UnOp::Neg(_) if scope.checked => "-",
                UnOp::Neg(_) => return Err(ARITHMETIC),
                _ => return Err("pointer operations require manual review"),
            };
            Ok(format!("({op}{})", expression(&unary.expr, scope)?))
        }
        Expr::Binary(binary) => {
            let op = match binary.op {
                BinOp::Eq(_) => "==",
                BinOp::Ne(_) => "!=",
                BinOp::Lt(_) => "<",
                BinOp::Le(_) => "<=",
                BinOp::Ge(_) => ">=",
                BinOp::Gt(_) => ">",
                BinOp::And(_) => "&&",
                BinOp::Or(_) => "||",
                BinOp::Add(_) | BinOp::Sub(_) | BinOp::Mul(_) | BinOp::Div(_) | BinOp::Rem(_)
                    if !scope.checked =>
                {
                    return Err(ARITHMETIC)
                }
                BinOp::Add(_) => "+",
                BinOp::Sub(_) => "-",
                BinOp::Mul(_) => "*",
                BinOp::Div(_) => "/",
                BinOp::Rem(_) => "%",
                _ => return Err("unsupported binary operator"),
            };
            Ok(format!(
                "({} {op} {})",
                expression(&binary.left, scope)?,
                expression(&binary.right, scope)?
            ))
        }
        Expr::Unsafe(_) => Err("unsafe blocks require manual review"),
        Expr::Call(call) => {
            let Expr::Path(path) = call.func.as_ref() else {
                return Err("indirect calls require manual review");
            };
            if path
                .path
                .get_ident()
                .is_some_and(|id| scope.locals.contains_key(&id.to_string()))
            {
                return Err("calls through local bindings require manual review");
            }
            let callee = if let Some(context) = scope.context {
                context.callee(path)?
            } else {
                let ident = path
                    .path
                    .get_ident()
                    .filter(|_| path.qself.is_none())
                    .ok_or(
                        "qualified calls, dependencies and synchronization require manual review",
                    )?;
                name(ident)?
            };
            if scope.locals.contains_key(&callee) && scope.local_name(&callee) == callee {
                return Err("rename the local that shadows a qualified function");
            }
            let count = scope
                .functions
                .get(&callee)
                .ok_or("call target must be a function declared in this file")?;
            if call.args.len() != *count {
                return Err("call argument count does not match the function declaration");
            }
            let args = call
                .args
                .iter()
                .map(|arg| expression(arg, scope))
                .collect::<Unsupported<Vec<_>>>()?;
            Ok(format!("{callee}({})", args.join(", ")))
        }
        Expr::MethodCall(_) => {
            Err("method calls, dependencies and synchronization require manual review")
        }
        _ => Err("expected a scalar value, comparison, logical operation or checked arithmetic"),
    }
}
