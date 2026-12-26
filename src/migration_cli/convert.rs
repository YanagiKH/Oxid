//! Translate only closed scalar functions. Unsupported syntax rejects the entire file.
use proc_macro2::{TokenStream, TokenTree};
use std::{fs, io::Read, path::Path};
use syn::{visit::Visit, BinOp, Expr, FnArg, Item, Lit, Pat, ReturnType, Stmt, Type, UnOp};

const MAX_BYTES: u64 = 64 * 1024;
type Unsupported<T> = Result<T, &'static str>;

pub(super) fn module(path: &Path, checked: bool) -> Result<String, String> {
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
    if file.items.is_empty() {
        return Err("expected at least one function".into());
    }
    let mut output = String::new();
    for item in &file.items {
        let Item::Fn(function) = item else {
            return Err("only standalone functions can be converted. Move imports, types, constants and macros to a separate file".into());
        };
        let name = &function.sig.ident;
        if !output.is_empty() {
            output.push('\n');
        }
        emit_function(function, checked, &mut output)
            .map_err(|e| format!("line {}: function {name}: {e}", name.span().start().line))?;
    }
    crate::frontend::check_generated_module(&output)
        .map_err(|e| format!("generated Oxid failed type checking\n{e}"))?;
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

fn emit_function(f: &syn::ItemFn, checked: bool, out: &mut String) -> Unsupported<()> {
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
        syn::Visibility::Public(_) => "pub ",
        syn::Visibility::Inherited => "",
        _ => return Err("restricted visibility requires manual review"),
    };
    let mut params = Vec::new();
    for input in &sig.inputs {
        let FnArg::Typed(arg) = input else {
            return Err("methods require manual review");
        };
        params.push(format!("{}: {}", binding(&arg.pat)?, scalar(&arg.ty)?));
    }
    let ReturnType::Type(_, ty) = &sig.output else {
        return Err("specify an i32 or bool return type");
    };
    out.push_str(&format!(
        "{visibility}fn {}({}) -> {} {{\n",
        name(&sig.ident)?,
        params.join(", "),
        scalar(ty)?
    ));
    emit_block(&f.block, checked, "    ", out)?;
    out.push_str("}\n");
    Ok(())
}

fn emit_block(
    block: &syn::Block,
    checked: bool,
    indent: &str,
    out: &mut String,
) -> Unsupported<()> {
    let Some((Stmt::Expr(tail, semi), statements)) = block.stmts.split_last() else {
        return Err("end the block with a value or return statement");
    };
    for stmt in statements {
        let Stmt::Local(local) = stmt else {
            return Err("only immutable let bindings may precede the result");
        };
        let init = local.init.as_ref().ok_or("let requires an initializer")?;
        if init.diverge.is_some() || local.modifiers.require_empty().is_err() {
            return Err("let modifiers and let-else require manual review");
        }
        let target = match &local.pat {
            Pat::Type(typed) => format!("{}: {}", binding(&typed.pat)?, scalar(&typed.ty)?),
            pat => binding(pat)?,
        };
        let value = expression(&init.expr, checked)?;
        out.push_str(&format!("{indent}let {target} = {value};\n"));
    }
    let result = match tail {
        Expr::Return(ret) => ret.expr.as_deref().ok_or("return requires a value")?,
        _ if semi.is_none() => tail,
        _ => return Err("remove the final semicolon or use return"),
    };
    emit_result(result, checked, indent, out)
}

fn emit_result(expr: &Expr, checked: bool, indent: &str, out: &mut String) -> Unsupported<()> {
    if let Expr::If(branch) = expr {
        let (_, otherwise) = branch
            .else_branch
            .as_ref()
            .ok_or("a conditional result requires else")?;
        let condition = expression(&branch.cond, checked)?;
        let nested = format!("{indent}    ");
        out.push_str(&format!("{indent}if {condition} {{\n"));
        emit_block(&branch.then_branch, checked, &nested, out)?;
        out.push_str(&format!("{indent}}} else {{\n"));
        match otherwise.as_ref() {
            Expr::Block(block) if block.label.is_none() => {
                emit_block(&block.block, checked, &nested, out)?
            }
            Expr::If(_) => emit_result(otherwise, checked, &nested, out)?,
            _ => return Err("unsupported else expression"),
        }
        out.push_str(&format!("{indent}}}\n"));
    } else {
        out.push_str(&format!("{indent}return {};\n", expression(expr, checked)?));
    }
    Ok(())
}

const ARITHMETIC: &str = "Oxid checks i32 overflow. Use --checked-arithmetic to accept checked addition, subtraction, multiplication, division, remainder and negation";

fn expression(expr: &Expr, checked: bool) -> Unsupported<String> {
    match expr {
        Expr::Paren(inner) => expression(&inner.expr, checked),
        Expr::Path(path) if path.qself.is_none() => name(
            path.path
                .get_ident()
                .ok_or("qualified names require manual review")?,
        ),
        Expr::Lit(lit) => match &lit.lit {
            Lit::Bool(b) => Ok(b.value.to_string()),
            Lit::Int(n) if matches!(n.suffix(), "" | "i32") => Ok(n.base10_digits().to_owned()),
            _ => Err("only i32 and bool literals are supported"),
        },
        Expr::Unary(unary) => {
            let op = match unary.op {
                UnOp::Not(_) => "!",
                UnOp::Neg(_) if matches!(unary.expr.as_ref(), Expr::Lit(_)) => "-",
                UnOp::Neg(_) if checked => "-",
                UnOp::Neg(_) => return Err(ARITHMETIC),
                _ => return Err("pointer operations require manual review"),
            };
            Ok(format!("({op}{})", expression(&unary.expr, checked)?))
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
                    if !checked =>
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
                expression(&binary.left, checked)?,
                expression(&binary.right, checked)?
            ))
        }
        Expr::Unsafe(_) => Err("unsafe blocks require manual review"),
        Expr::Call(_) | Expr::MethodCall(_) => {
            Err("calls, library dependencies and synchronization require manual review")
        }
        _ => Err("expected a scalar value, comparison, logical operation or checked arithmetic"),
    }
}
