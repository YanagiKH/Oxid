//! Editor queries reuse the retained AST and ordinary namespace permissions.
use super::*;
use crate::frontend::{
    ast,
    declaration_index::{self as index, IndexLimits, SourceOwner, WorkMeter},
    project::{ItemPathRef, ModuleId, QualifiedPathRef},
};

fn contains(span: Span, offset: usize) -> bool {
    span.start <= offset && offset < span.end
}
fn same_path(source: &str, path: &Path) -> bool {
    let source = Path::new(source);
    source == path || source.canonicalize().is_ok_and(|source| source == path)
}

fn matching_module<'a>(
    owner: SourceOwner<'a>,
    path: &Path,
) -> Option<(ModuleId, &'a crate::frontend::source::SourceFile)> {
    (0..owner.count()).find_map(|ordinal| {
        let module = ModuleId(ordinal);
        let source = owner.file(module).ok()?;
        same_path(source.path(), path).then_some((module, source))
    })
}

fn path_name(syntax: &ast::Program, path: ast::ItemPath) -> Option<Span> {
    match path {
        ast::ItemPath::Unqualified(span) => Some(span),
        ast::ItemPath::Absolute(id) => {
            let path = syntax.paths.get(id.0)?;
            let end = path
                .segment_start
                .checked_add(usize::from(path.segment_len))?;
            syntax
                .path_segments
                .get(path.segment_start..end)?
                .last()
                .copied()
        }
    }
}

fn type_path(
    syntax: &ast::Program,
    mut ty: ast::TypeSyntax,
    offset: usize,
) -> Option<ast::ItemPath> {
    while contains(ty.span, offset) {
        let path = match ty.kind {
            ast::TypeSyntaxKind::Name(path)
            | ast::TypeSyntaxKind::Reference { referent: path, .. } => path,
            ast::TypeSyntaxKind::Applied(id)
            | ast::TypeSyntaxKind::AppliedReference {
                application: id, ..
            } => {
                let application = syntax.generic_application(id)?;
                if path_name(syntax, application.path).is_some_and(|name| contains(name, offset)) {
                    return Some(application.path);
                }
                ty = application
                    .arguments
                    .iter()
                    .copied()
                    .find(|arg| contains(arg.span, offset))?;
                continue;
            }
            _ => return None,
        };
        return path_name(syntax, path)
            .filter(|span| contains(*span, offset))
            .map(|_| path);
    }
    None
}

fn type_use(syntax: &ast::Program, offset: usize) -> Option<(ast::ItemPath, Span)> {
    for function in &syntax.functions {
        if offset < function.name.start || offset >= function.end.end {
            continue;
        }
        let types = function
            .params
            .iter()
            .map(|parameter| parameter.ty)
            .chain(std::iter::once(function.result))
            .chain(
                function
                    .blocks
                    .iter()
                    .flat_map(|block| &block.body)
                    .filter_map(|statement| match statement.kind {
                        ast::StmtKind::Let { annotation, .. } => annotation,
                        _ => None,
                    }),
            );
        for ty in types {
            if let Some(path) = type_path(syntax, ty, offset) {
                return Some((path, function.name));
            }
        }
        for expression in &syntax.expressions {
            if contains(expression.span, offset) {
                if let ast::ExprKind::StructLiteral { record, .. } = expression.kind {
                    if path_name(syntax, record).is_some_and(|name| contains(name, offset)) {
                        return Some((record, function.name));
                    }
                }
            }
        }
    }
    for record in &syntax.records {
        for field in &record.fields {
            if let Some(path) = type_path(syntax, field.ty, offset) {
                return Some((path, record.name));
            }
        }
    }
    for enumeration in &syntax.enums {
        for variant in &enumeration.variants {
            if let Some(path) = variant
                .payload
                .and_then(|payload| type_path(syntax, payload.value_type(), offset))
            {
                return Some((path, enumeration.name));
            }
        }
    }
    None
}

enum ValueUse {
    Call(ast::ItemPath),
    Qualified(ast::PathId),
    VariantPattern(ast::PathId),
    GenericVariant(ast::ItemPath, Span),
    TypeName(ast::ItemPath),
    RecordField(ast::ItemPath, Span),
}

struct ReferenceSite {
    value: ValueUse,
    name: Span,
    alias: Option<Span>,
}

fn value_sites(syntax: &ast::Program) -> impl Iterator<Item = ReferenceSite> + '_ {
    let expressions = syntax.expressions.iter().filter_map(|expression| {
        let (value, name) = match expression.kind {
            ast::ExprKind::Call { callee, .. } => {
                (ValueUse::Call(callee), path_name(syntax, callee)?)
            }
            ast::ExprKind::QualifiedValue { path, .. }
                if syntax.paths.get(path.0)?.root != ast::PathRoot::Std =>
            {
                (
                    ValueUse::Qualified(path),
                    path_name(syntax, ast::ItemPath::Absolute(path))?,
                )
            }
            ast::ExprKind::GenericVariant {
                application,
                variant: Some(variant),
                ..
            } => (
                ValueUse::GenericVariant(syntax.generic_application(application)?.path, variant),
                variant,
            ),
            _ => return None,
        };
        Some(ReferenceSite {
            value,
            name,
            alias: None,
        })
    });
    let patterns = syntax
        .functions
        .iter()
        .flat_map(|function| &function.blocks)
        .flat_map(|block| &block.body)
        .filter_map(|statement| match &statement.kind {
            ast::StmtKind::Match { arms, .. } => Some(arms),
            _ => None,
        })
        .flatten()
        .filter_map(|arm| {
            let ast::MatchPattern::Named(path) = arm.variant else {
                return None;
            };
            Some(ReferenceSite {
                value: ValueUse::VariantPattern(path),
                name: path_name(syntax, ast::ItemPath::Absolute(path))?,
                alias: None,
            })
        });
    expressions.chain(patterns)
}

fn value_use(syntax: &ast::Program, offset: usize) -> Option<ValueUse> {
    if let Some(site) = value_sites(syntax).find(|site| contains(site.name, offset)) {
        return Some(site.value);
    }
    record_use(syntax, offset)
}

fn record_use(syntax: &ast::Program, offset: usize) -> Option<ValueUse> {
    syntax
        .expressions
        .iter()
        .find_map(|expression| match expression.kind {
            ast::ExprKind::StructLiteral { record, ref fields }
                if contains(expression.span, offset) =>
            {
                fields.iter().find_map(|field| {
                    contains(field.name, offset)
                        .then_some(ValueUse::RecordField(record, field.name))
                })
            }
            _ => None,
        })
        .or_else(|| {
            syntax
                .functions
                .iter()
                .flat_map(|function| &function.blocks)
                .flat_map(|block| &block.body)
                .filter(|statement| contains(statement.span, offset))
                .find_map(|statement| match &statement.kind {
                    ast::StmtKind::DestructureRecord { record, fields, .. } => {
                        if path_name(syntax, *record).is_some_and(|name| contains(name, offset)) {
                            return Some(ValueUse::TypeName(*record));
                        }
                        fields.iter().find_map(|field| {
                            contains(field.field, offset)
                                .then_some(ValueUse::RecordField(*record, field.field))
                        })
                    }
                    _ => None,
                })
        })
}

fn borrow_path(argument: &ast::Argument) -> Option<Span> {
    let ast::Argument::Borrow { place, .. } = argument else {
        return None;
    };
    Some(match *place {
        ast::BorrowPlace::OwnerName(name)
        | ast::BorrowPlace::ForwardedParameter { name, .. }
        | ast::BorrowPlace::Range { name, .. } => name,
    })
}

fn path_root(syntax: &ast::Program, path: Span) -> Option<Span> {
    let index = syntax
        .tokens
        .partition_point(|token| token.span.end <= path.start);
    let root = syntax.tokens.get(index)?;
    (root.kind == crate::frontend::lexer::Kind::Ident && contains(path, root.span.start))
        .then_some(root.span)
}

fn has_field_at(syntax: &ast::Program, path: Span, offset: usize) -> bool {
    contains(path, offset) && path_root(syntax, path).is_some_and(|root| offset >= root.end)
}

fn projection_use(syntax: &ast::Program, offset: usize) -> Option<Span> {
    let field_use = syntax
        .expressions
        .iter()
        .find_map(|expression| match &expression.kind {
            ast::ExprKind::FieldRead { field, .. } => contains(*field, offset).then_some(*field),
            ast::ExprKind::Borrow { name, .. } if has_field_at(syntax, *name, offset) => {
                Some(expression.span)
            }
            ast::ExprKind::Call { args, .. }
            | ast::ExprKind::QualifiedValue {
                args: Some(args), ..
            } => args
                .iter()
                .filter_map(borrow_path)
                .find(|path| has_field_at(syntax, *path, offset)),
            _ => None,
        });
    field_use.or_else(|| {
        syntax
            .functions
            .iter()
            .flat_map(|function| &function.blocks)
            .flat_map(|block| &block.body)
            .find_map(|statement| {
                if let ast::StmtKind::FieldAssign { field, .. } = statement.kind {
                    return contains(field, offset).then_some(field);
                }
                None
            })
    })
}

pub(in crate::frontend) fn declaration_target(
    owner: SourceOwner<'_>,
    project: &crate::frontend::project::ProjectSources,
    path: &Path,
    offset: usize,
    include_preview: bool,
) -> Result<Option<Span>, Vec<Diagnostic>> {
    let Some((module, source)) = matching_module(owner, path) else {
        return Ok(None);
    };
    if offset > source.text().len() || !source.text().is_char_boundary(offset) {
        return Ok(None);
    }
    let syntax = owner.ast(module).map_err(|error| vec![*error])?;
    if include_preview {
        if let Some(span) = declared_name_at(syntax, offset) {
            return Ok(Some(span));
        }
    }
    for function in &syntax.functions {
        if contains(function.name, offset) {
            return Ok(Some(function.name));
        }
        if let Some(span) = local_definition(source, syntax, function, offset) {
            return Ok(Some(span));
        }
    }
    if let Some(path) = projection_use(syntax, offset) {
        return match crate::frontend::oir::record_projection_definition(
            project, owner, path, offset,
        ) {
            Ok(target) => Ok(target),
            Err(errors)
                if errors
                    .iter()
                    .any(|error| matches!(error.code, "E0400" | "E0500")) =>
            {
                Err(errors)
            }
            Err(_) => Ok(None),
        };
    }
    let selected_type = type_use(syntax, offset);
    if let Some((ast::ItemPath::Unqualified(name), declaration)) = selected_type {
        if let Some(parameter) = syntax
            .generic_parameters(declaration)
            .iter()
            .find(|parameter| source.text_at(parameter.name) == source.text_at(name))
        {
            return Ok(Some(parameter.name));
        }
    }
    let selected_value = value_use(syntax, offset);
    if selected_type.is_none() && selected_value.is_none() {
        return Ok(None);
    }
    let limits = IndexLimits::default();
    let work = WorkMeter::new(limits.work);
    let mut allocator = Allocator::default();
    let facts = index::collect_originals(owner, limits, &work, &mut allocator)
        .map_err(|error| vec![*error])?;
    let index = facts.finish(&work, &mut allocator)?;
    let value = match (selected_type, selected_value) {
        (Some((path, _)), _) => ValueUse::TypeName(path),
        (_, Some(value)) => value,
        _ => return Ok(None),
    };
    value_target(&index, &work, module, source.span(0, 0).file, value)
}

fn value_target(
    index: &index::DeclarationIndex<'_>,
    work: &WorkMeter,
    module: ModuleId,
    file: crate::frontend::source::SourceFileId,
    value: ValueUse,
) -> Result<Option<Span>, Vec<Diagnostic>> {
    let mut query = index.query(work);
    let target = match value {
        ValueUse::Call(path) => query
            .callee(module, ItemPathRef { file, path }, false)
            .and_then(|target| query.function_declaration_name(target)),
        ValueUse::Qualified(path) => query
            .qualified_value_endpoint(module, QualifiedPathRef { file, path })
            .and_then(|target| match target {
                index::QualifiedValueEndpoint::Function(id) => query.function_declaration_name(id),
                index::QualifiedValueEndpoint::Variant(id) => query.variant_declaration_name(id),
            }),
        ValueUse::VariantPattern(path) => query
            .variant(module, QualifiedPathRef { file, path })
            .and_then(|target| query.variant_declaration_name(target)),
        ValueUse::GenericVariant(path, name) => index
            .generic_variant_template(module, path, name, work)
            .and_then(|target| query.variant_declaration_name(target)),
        ValueUse::TypeName(path) => query.type_declaration_name(module, ItemPathRef { file, path }),
        ValueUse::RecordField(path, field) => {
            query.record_field_declaration_name(module, ItemPathRef { file, path }, field)
        }
    };
    match target {
        Ok(target) => Ok(target),
        Err(error) if matches!(error.code, "E0400" | "E0500") => Err(vec![*error]),
        Err(_) => Ok(None),
    }
}

fn reference_sites(syntax: &ast::Program) -> impl Iterator<Item = ReferenceSite> + '_ {
    let imports = syntax.imports.iter().filter_map(|import| {
        if syntax.paths.get(import.path.0)?.root != ast::PathRoot::Crate {
            return None;
        }
        let path = ast::ItemPath::Absolute(import.path);
        Some(ReferenceSite {
            value: ValueUse::Call(path),
            name: path_name(syntax, path)?,
            alias: Some(import.alias),
        })
    });
    imports.chain(value_sites(syntax))
}

pub(in crate::frontend) fn references(
    owner: SourceOwner<'_>,
    project: &crate::frontend::project::ProjectSources,
    path: &Path,
    offset: usize,
    include_declaration: bool,
) -> Result<Vec<Span>, Vec<Diagnostic>> {
    let Some((module, source)) = matching_module(owner, path) else {
        return Ok(Vec::new());
    };
    if offset > source.text().len() || !source.text().is_char_boundary(offset) {
        return Ok(Vec::new());
    }
    let syntax = owner.ast(module).map_err(|error| vec![*error])?;
    if let Some(local) = local_references(source, syntax, offset, include_declaration)? {
        return Ok(local.references);
    }
    let field = syntax
        .records
        .iter()
        .flat_map(|record| &record.fields)
        .find(|field| contains(field.name, offset))
        .map(|field| FieldSelection::Declaration(field.name))
        .or_else(|| {
            let path =
                projection_use(syntax, offset).or_else(|| match record_use(syntax, offset) {
                    Some(ValueUse::RecordField(_, name)) => Some(name),
                    _ => None,
                })?;
            Some(FieldSelection::Use { path, offset })
        });
    if let Some(selection) = field {
        return match crate::frontend::oir::record_field_references(
            project,
            owner,
            selection,
            include_declaration,
        ) {
            Ok(locations) => Ok(locations),
            Err(errors)
                if errors
                    .iter()
                    .any(|error| matches!(error.code, "E0400" | "E0500")) =>
            {
                Err(errors)
            }
            Err(_) => Ok(Vec::new()),
        };
    }
    let declared = syntax
        .functions
        .iter()
        .map(|function| function.name)
        .chain(
            syntax
                .enums
                .iter()
                .flat_map(|enumeration| &enumeration.variants)
                .map(|variant| variant.name),
        )
        .find(|name| contains(*name, offset));
    let selected = reference_sites(syntax).find(|site| {
        contains(site.name, offset) || site.alias.is_some_and(|alias| contains(alias, offset))
    });
    if declared.is_none() && selected.is_none() {
        return Ok(Vec::new());
    }
    let limits = IndexLimits::default();
    let work = WorkMeter::new(limits.work);
    let mut allocator = Allocator::default();
    let facts = index::collect_originals(owner, limits, &work, &mut allocator)
        .map_err(|error| vec![*error])?;
    let index = facts.finish(&work, &mut allocator)?;
    let target = if let Some(declared) = declared {
        Some(declared)
    } else if let Some(site) = selected {
        value_target(&index, &work, module, site.name.file, site.value)?
    } else {
        None
    };
    let Some(target) = target else {
        return Ok(Vec::new());
    };

    let mut references = Vec::new();
    if include_declaration {
        references.push(target);
    }
    for ordinal in 0..owner.count() {
        let module = ModuleId(ordinal);
        let syntax = owner.ast(module).map_err(|error| vec![*error])?;
        for site in reference_sites(syntax) {
            if value_target(&index, &work, module, site.name.file, site.value)? == Some(target) {
                if references.len() >= MAX_REFERENCES {
                    return Err(vec![*Diagnostic::new(
                        "E0400",
                        "editor",
                        "symbol references exceed the result limit",
                        Some(target),
                    )]);
                }
                references.push(site.name);
            }
        }
    }
    references.sort_unstable_by_key(|span| (span.file.0, span.start, span.end));
    Ok(references)
}

pub(in crate::frontend) fn signature_help(
    owner: SourceOwner<'_>,
    path: &Path,
    offset: usize,
) -> Result<Option<EditorSignature>, Vec<Diagnostic>> {
    use crate::frontend::lexer::Kind;

    let Some((module, source)) = matching_module(owner, path) else {
        return Ok(None);
    };
    if !source.text().is_char_boundary(offset) {
        return Ok(None);
    }
    let syntax = owner.ast(module).map_err(|error| vec![*error])?;
    let call = syntax
        .expressions
        .iter()
        .filter_map(|expression| {
            if !contains(expression.span, offset) {
                return None;
            }
            let (value, item, args) = match &expression.kind {
                ast::ExprKind::Call { callee, args } => (ValueUse::Call(*callee), *callee, args),
                ast::ExprKind::QualifiedValue {
                    path,
                    args: Some(args),
                } => (
                    ValueUse::Qualified(*path),
                    ast::ItemPath::Absolute(*path),
                    args,
                ),
                _ => return None,
            };
            let name = path_name(syntax, item)?;
            let after_name = syntax
                .tokens
                .partition_point(|token| token.span.end <= name.end);
            let open = syntax.tokens[after_name..]
                .iter()
                .find(|token| token.kind != Kind::Trivia)?;
            if open.kind != Kind::LParen || open.span.end > offset {
                return None;
            }
            let site = ReferenceSite {
                value,
                name,
                alias: None,
            };
            Some((expression.span.end - expression.span.start, site, args))
        })
        .min_by_key(|(width, _, _)| *width);
    let Some((_, call, arguments)) = call else {
        return Ok(None);
    };

    let limits = IndexLimits::default();
    let work = WorkMeter::new(limits.work);
    let mut allocator = Allocator::default();
    let facts = index::collect_originals(owner, limits, &work, &mut allocator)
        .map_err(|error| vec![*error])?;
    let index = facts.finish(&work, &mut allocator)?;
    let Some(target) = value_target(&index, &work, module, call.name.file, call.value)? else {
        return Ok(None);
    };
    let declaring_module = owner
        .module_for_file(target.file)
        .map_err(|error| vec![*error])?;
    let declaring_source = owner.file(declaring_module).map_err(|error| vec![*error])?;
    let declaring_syntax = owner.ast(declaring_module).map_err(|error| vec![*error])?;
    let Some(declaration) = declaring_syntax
        .functions
        .iter()
        .find(|function| function.name == target)
    else {
        return Ok(None);
    };
    let header =
        declaring_source.text_at(declaring_source.span(target.start, declaration.result.span.end));
    if header.len() > 8192 {
        return Ok(None);
    }
    let parameters: Vec<_> = declaration
        .params
        .iter()
        .map(|param| {
            declaring_source
                .text_at(declaring_source.span(param.name.start, param.ty.span.end))
                .into()
        })
        .collect();

    let mut argument_index = 0;
    for argument in arguments.iter().take(arguments.len().saturating_sub(1)) {
        let span = match argument {
            ast::Argument::Value(id) => syntax.expressions[id.0].span,
            ast::Argument::Borrow { span, .. } => *span,
        };
        let after_argument = syntax
            .tokens
            .partition_point(|token| token.span.end <= span.end);
        let separator = syntax.tokens[after_argument..]
            .iter()
            .find(|token| token.kind != Kind::Trivia);
        if !separator.is_some_and(|token| token.kind == Kind::Comma && token.span.end <= offset) {
            break;
        }
        argument_index += 1;
    }
    let active_parameter = parameters
        .len()
        .checked_sub(1)
        .map(|last| last.min(argument_index));
    Ok(Some(EditorSignature {
        label: format!("fn {header}"),
        parameters,
        active_parameter,
    }))
}

fn declared_name_at(syntax: &ast::Program, offset: usize) -> Option<Span> {
    let fields = syntax.records.iter().flat_map(|record| {
        std::iter::once(record.name).chain(record.fields.iter().map(|field| field.name))
    });
    let variants = syntax.enums.iter().flat_map(|enumeration| {
        std::iter::once(enumeration.name)
            .chain(enumeration.variants.iter().map(|variant| variant.name))
    });
    let bindings = syntax.functions.iter().flat_map(|function| {
        function
            .params
            .iter()
            .map(|parameter| parameter.name)
            .chain(function.blocks.iter().flat_map(|block| {
                block
                    .body
                    .iter()
                    .filter_map(|statement| match statement.kind {
                        ast::StmtKind::Let { name, .. } | ast::StmtKind::ForRange { name, .. } => {
                            Some(name)
                        }
                        _ => None,
                    })
            }))
    });
    fields
        .chain(variants)
        .chain(bindings)
        .find(|span| contains(*span, offset))
}

pub(in crate::frontend) fn declaration_text(owner: SourceOwner<'_>, name: Span) -> Option<String> {
    let module = owner.module_for_file(name.file).ok()?;
    let syntax = owner.ast(module).ok()?;
    let source = owner.file(module).ok()?;
    let preview = |start, end| clipped(source.text_at(source.span(start, end)), 2048);
    let visibility = |public: Option<Span>| if public.is_some() { "pub " } else { "" };
    for function in &syntax.functions {
        if function.name == name {
            return Some(format!(
                "{}fn {}",
                visibility(function.public),
                preview(name.start, function.result.span.end)
            ));
        }
        for parameter in &function.params {
            if parameter.name == name {
                return Some(preview(name.start, parameter.ty.span.end).into());
            }
        }
        for statement in function.blocks.iter().flat_map(|block| &block.body) {
            if let ast::StmtKind::Let {
                name: binding,
                annotation,
                ..
            } = statement.kind
            {
                if binding == name {
                    let end = annotation.map_or(name.end, |ty| ty.span.end);
                    return Some(preview(statement.span.start, end).into());
                }
            }
            if let ast::StmtKind::ForRange { name: binding, .. } = statement.kind {
                if binding == name {
                    return Some(format!("for {}", preview(name.start, name.end)));
                }
            }
        }
    }
    for record in &syntax.records {
        if record.name == name {
            return Some(format!(
                "{}struct {}",
                visibility(record.public),
                preview(name.start, name.end)
            ));
        }
        for field in &record.fields {
            if field.name == name {
                return Some(preview(field.span.start, field.ty.span.end).into());
            }
        }
    }
    for enumeration in &syntax.enums {
        if enumeration.name == name {
            return Some(format!(
                "{}enum {}",
                visibility(enumeration.public),
                preview(name.start, name.end)
            ));
        }
        for variant in &enumeration.variants {
            if variant.name == name {
                return Some(preview(variant.span.start, variant.span.end).into());
            }
        }
    }
    None
}

struct LocalBinding {
    name: Span,
    start: usize,
    end: usize,
}

fn local_bindings(
    source: &super::super::source::SourceFile,
    syntax: &ast::Program,
    function: &ast::Function,
    name: Span,
) -> Vec<LocalBinding> {
    let mut bindings = Vec::new();
    let spelling = source.text_at(name);
    let mut add = |name, start, end| {
        if source.text_at(name) == spelling {
            bindings.push(LocalBinding { name, start, end });
        }
    };
    if let Some(body) = function.blocks.get(function.body.0) {
        for parameter in &function.params {
            add(parameter.name, body.span.start, body.end.end);
        }
    }
    for block in &function.blocks {
        for statement in &block.body {
            match &statement.kind {
                ast::StmtKind::Let { name, init, .. } => {
                    if let Some(init) = syntax.expressions.get(init.0) {
                        add(*name, init.span.end, block.end.end);
                    }
                }
                ast::StmtKind::DestructureRecord { fields, init, .. } => {
                    if let Some(init) = syntax.expressions.get(init.0) {
                        for field in fields {
                            add(field.binding, init.span.end, block.end.end);
                        }
                    }
                }
                ast::StmtKind::ForRange { name, body, .. } => {
                    if let Some(body) = function.blocks.get(body.0) {
                        add(*name, body.span.start, body.end.end);
                    }
                }
                ast::StmtKind::Match { arms, .. } => {
                    for arm in arms {
                        if !matches!(arm.variant, ast::MatchPattern::Named(_)) {
                            continue;
                        }
                        if let (Some(name), Some(body)) =
                            (arm.binding, function.blocks.get(arm.body.0))
                        {
                            add(name, body.span.start, body.end.end);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    bindings
}

fn visible_local(bindings: &[LocalBinding], name: Span) -> Option<Span> {
    bindings
        .iter()
        .filter(|binding| binding.start <= name.start && name.start < binding.end)
        .max_by_key(|binding| binding.name.start)
        .map(|binding| binding.name)
}

fn local_uses<'a>(
    syntax: &'a ast::Program,
    function: &'a ast::Function,
) -> impl Iterator<Item = Span> + 'a {
    let body_start = function
        .blocks
        .get(function.body.0)
        .map_or(function.end.end, |body| body.span.start);
    let expressions = syntax
        .expressions
        .iter()
        .filter(move |expression| {
            expression.span.start >= body_start && expression.span.end <= function.end.end
        })
        .flat_map(move |expression| {
            let (direct, arguments): (_, &[_]) = match &expression.kind {
                ast::ExprKind::Name(name)
                | ast::ExprKind::Borrow { name, .. }
                | ast::ExprKind::BorrowElement { name, .. } => (Some(*name), &[]),
                ast::ExprKind::FieldRead { base, .. }
                | ast::ExprKind::IndexRead { base, .. }
                | ast::ExprKind::ArrayLength { base } => (Some(*base), &[]),
                ast::ExprKind::Call { args, .. }
                | ast::ExprKind::QualifiedValue {
                    args: Some(args), ..
                }
                | ast::ExprKind::GenericVariant {
                    args: Some(args), ..
                } => (None, args),
                _ => (None, &[]),
            };
            direct
                .into_iter()
                .chain(arguments.iter().filter_map(borrow_path))
                .filter_map(|name| path_root(syntax, name))
        });
    let statements = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter_map(move |statement| {
            let name = match &statement.kind {
                ast::StmtKind::Assign { name, .. }
                | ast::StmtKind::FieldAssign { base: name, .. }
                | ast::StmtKind::Match {
                    scrutinee: ast::MatchInput::Binding(name),
                    ..
                } => *name,
                _ => return None,
            };
            path_root(syntax, name)
        });
    expressions.chain(statements)
}

fn local_definition(
    source: &super::super::source::SourceFile,
    syntax: &ast::Program,
    function: &ast::Function,
    offset: usize,
) -> Option<Span> {
    let body = function.blocks.get(function.body.0)?;
    if offset < body.span.start || offset >= function.end.end {
        return None;
    }
    let name = local_uses(syntax, function).find(|name| contains(*name, offset))?;
    visible_local(&local_bindings(source, syntax, function, name), name)
}

pub(in crate::frontend) struct LocalReferences {
    pub name: Span,
    pub declaration: Span,
    pub references: Vec<Span>,
    pub shorthand: bool,
}

fn local_references(
    source: &super::super::source::SourceFile,
    syntax: &ast::Program,
    offset: usize,
    include_declaration: bool,
) -> Result<Option<LocalReferences>, Vec<Diagnostic>> {
    let Some(function) = syntax
        .functions
        .iter()
        .find(|function| function.name.start <= offset && offset < function.end.end)
    else {
        return Ok(None);
    };
    let token = syntax.tokens.get(
        syntax
            .tokens
            .partition_point(|token| token.span.end <= offset),
    );
    let Some(name) = token
        .filter(|token| {
            token.kind == crate::frontend::lexer::Kind::Ident && contains(token.span, offset)
        })
        .map(|token| token.span)
    else {
        return Ok(None);
    };
    let bindings = local_bindings(source, syntax, function, name);
    if bindings.is_empty() {
        return Ok(None);
    }
    let target = if bindings.iter().any(|binding| binding.name == name) {
        Some(name)
    } else if local_uses(syntax, function).any(|site| site == name) {
        visible_local(&bindings, name)
    } else {
        None
    };
    let Some(target) = target else {
        return Ok(None);
    };

    let work = WorkMeter::default();
    let mut references = Vec::new();
    if include_declaration {
        references.push(target);
    }
    for site in local_uses(syntax, function) {
        if source.text_at(site) != source.text_at(name) {
            continue;
        }
        work.debit(bindings.len() as u64, site, "local references")
            .map_err(|error| vec![*error])?;
        if visible_local(&bindings, site) == Some(target) {
            if references.len() >= MAX_REFERENCES {
                return Err(vec![*Diagnostic::new(
                    "E0400",
                    "editor",
                    "local references exceed the result limit",
                    Some(target),
                )]);
            }
            references.push(site);
        }
    }
    references.sort_unstable_by_key(|span| (span.start, span.end));
    references.dedup();
    let shorthand = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .any(|statement| {
            if let ast::StmtKind::DestructureRecord { fields, .. } = &statement.kind {
                fields
                    .iter()
                    .any(|field| field.binding == target && field.field == target)
            } else {
                false
            }
        });
    Ok(Some(LocalReferences {
        name,
        declaration: target,
        references,
        shorthand,
    }))
}

pub(in crate::frontend) fn local_at(
    owner: SourceOwner<'_>,
    path: &Path,
    offset: usize,
) -> Result<Option<LocalReferences>, Vec<Diagnostic>> {
    let Some((module, source)) = matching_module(owner, path) else {
        return Ok(None);
    };
    let syntax = owner.ast(module).map_err(|error| vec![*error])?;
    local_references(source, syntax, offset, true)
}

pub(in crate::frontend) fn symbols(
    owner: SourceOwner<'_>,
    sources: &SourceMap,
    path: Option<&Path>,
    query: &str,
) -> Result<EditorSymbols, Vec<Diagnostic>> {
    let mut entries = Vec::new();
    let mut bytes = 0;
    for ordinal in 0..owner.count() {
        let module = ModuleId(ordinal);
        let source = owner.file(module).map_err(|error| vec![*error])?;
        if path.is_some_and(|path| !same_path(source.path(), path)) {
            continue;
        }
        let syntax = owner.ast(module).map_err(|error| vec![*error])?;
        let positions = super::positions::Positions::new(source.text()).map_err(|_| {
            vec![*Diagnostic::new(
                "E0400",
                "editor",
                "cannot reserve editor position index",
                None,
            )]
        })?;
        let mut add = |name: Span, kind, container: Option<Span>| -> Result<(), Vec<Diagnostic>> {
            if name.file != source.span(0, 0).file || !sources.is_valid_span(name) {
                return Err(vec![*Diagnostic::new(
                    "E0500",
                    "editor",
                    "invalid source symbol location",
                    None,
                )]);
            }
            let spelling = source.text_at(name);
            if !spelling.contains(query) {
                return Ok(());
            }
            let location = EditorLocation {
                path: source.path().into(),
                start: positions.at(name.start),
                end: positions.at(name.end),
            };
            let name = spelling;
            let container = container.map(|span| source.text_at(span));
            bytes += name.len() + location.path.len() + container.map_or(0, str::len);
            if entries.len() >= 4096 || bytes > 8 * 1024 * 1024 {
                return Err(vec![*Diagnostic::new(
                    "E0400",
                    "editor",
                    "too many symbols; narrow the workspace query",
                    None,
                )]);
            }
            entries.try_reserve(1).map_err(|_| {
                vec![*Diagnostic::new(
                    "E0400",
                    "editor",
                    "cannot reserve editor symbols",
                    None,
                )]
            })?;
            entries.push(EditorSymbol {
                name: name.to_owned(),
                kind,
                location,
                container: container.map(str::to_owned),
            });
            Ok(())
        };
        for module in &syntax.modules {
            add(module.name, 2, None)?;
        }
        for function in &syntax.functions {
            add(function.name, 12, None)?;
        }
        for record in &syntax.records {
            add(record.name, 23, None)?;
            for field in &record.fields {
                add(field.name, 8, Some(record.name))?;
            }
        }
        for enumeration in &syntax.enums {
            add(enumeration.name, 10, None)?;
            for variant in &enumeration.variants {
                add(variant.name, 22, Some(enumeration.name))?;
            }
        }
    }
    Ok(EditorSymbols {
        entries,
        files: sources.files().len(),
        bytes: sources
            .files()
            .iter()
            .map(|source| source.text().len())
            .sum(),
    })
}
