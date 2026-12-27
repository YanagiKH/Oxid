//! Checked, immutable source/AST associations; constructor authority is local.
use super::*;
use crate::frontend::project::QualifiedPathRef;

/// A borrowed view from this exact source/AST owner, never a second path row.
pub(in crate::frontend) struct QualifiedPathView<'s> {
    root: ast::PathRoot,
    span: Span,
    segments: &'s [Span],
}
impl<'s> QualifiedPathView<'s> {
    pub fn root(&self) -> ast::PathRoot {
        self.root
    }
    pub fn span(&self) -> Span {
        self.span
    }
    pub fn segments(&self) -> &'s [Span] {
        self.segments
    }
}

/// No owning source copy. The legacy adapter binds the exact source allocation
/// recorded by the real parser, and validates the enclosing map association.
#[derive(Clone, Copy, Debug)]
enum Kind<'s> {
    Project(&'s ProjectSources),
    Package(
        &'s ProjectSources,
        &'s crate::frontend::project::packages::PackageContext<'s>,
    ),
    Original {
        file: &'s SourceFile,
        ast: &'s ast::Program,
        view: SourceView<'s>,
    },
}
#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) struct SourceOwner<'s> {
    kind: Kind<'s>,
}
impl<'s> SourceOwner<'s> {
    pub fn original(
        file: &'s SourceFile,
        ast: &'s ast::Program,
        view: SourceView<'s>,
    ) -> Result<Self, Box<Diagnostic>> {
        let at = file.span(0, 0);
        let same = match view {
            SourceView::Single(other) => std::ptr::eq(file, other),
            SourceView::Map(map) => map
                .files()
                .get(at.file.0)
                .is_some_and(|other| std::ptr::eq(file, other)),
        };
        if !same || !ast.belongs_to(file) {
            // No supplied origin is authorized until both actual-map membership
            // and parser identity agree, even if a substitute map has that range.
            return Err(Diagnostic::new(
                "E0500",
                "resolve-project",
                "invalid declaration index source or identity",
                None,
            ));
        }
        Ok(Self {
            kind: Kind::Original { file, ast, view },
        })
    }
    pub fn project(sources: &'s ProjectSources) -> Self {
        Self {
            kind: Kind::Project(sources),
        }
    }
    pub fn packaged(sources: &'s crate::frontend::project::packages::PackageSources<'s>) -> Self {
        Self {
            kind: Kind::Package(&sources.project, &sources.context),
        }
    }
    pub(super) fn package_root(self, module: ModuleId) -> Result<ModuleId, Box<Diagnostic>> {
        match self.kind {
            Kind::Package(_, context) => context.root(module).ok_or_else(|| bad(self.eof())),
            _ => Ok(ModuleId(0)),
        }
    }
    pub(super) fn package_roots(self) -> usize {
        match self.kind {
            Kind::Package(_, context) => context.roots(),
            _ => 1,
        }
    }
    pub(super) fn dependency_root(
        self,
        requester: ModuleId,
        name: Span,
        work: &WorkMeter,
    ) -> Result<Option<ModuleId>, Box<Diagnostic>> {
        let Kind::Package(_, context) = self.kind else {
            return Ok(None);
        };
        let spelling = self.text(name)?;
        let dependencies = context.dependencies(requester).ok_or_else(|| bad(name))?;
        for dependency in dependencies {
            work.debit(1, name, "package dependency lookup")?;
            if compare_bytes(&dependency.alias, spelling, work, name)? == Ordering::Equal {
                return context
                    .target(dependency.package)
                    .map(Some)
                    .ok_or_else(|| bad(name));
            }
        }
        Ok(None)
    }
    pub(in crate::frontend) fn as_project(self) -> Option<&'s ProjectSources> {
        match self.kind {
            Kind::Project(p) | Kind::Package(p, _) => Some(p),
            Kind::Original { .. } => None,
        }
    }
    pub(super) fn is_original_adapter(self) -> bool {
        matches!(self.kind, Kind::Original { .. })
    }
    pub fn flavor(self) -> SyntaxFlavor {
        match self.kind {
            Kind::Project(p) | Kind::Package(p, _) => p.syntax_flavor(),
            Kind::Original { .. } => SyntaxFlavor::OriginalSingleFile,
        }
    }
    pub fn count(self) -> usize {
        match self.kind {
            Kind::Project(p) | Kind::Package(p, _) => p.modules().len(),
            Kind::Original { .. } => 1,
        }
    }
    pub fn file(self, module: ModuleId) -> Result<&'s SourceFile, Box<Diagnostic>> {
        match self.kind {
            Kind::Original { file, .. } if module.0 == 0 => Ok(file),
            Kind::Project(p) | Kind::Package(p, _) => p
                .modules()
                .get(module.0)
                .and_then(|h| p.sources().files().get(h.file.0))
                .ok_or_else(|| bad(self.eof())),
            _ => Err(bad(self.eof())),
        }
    }
    pub fn ast(self, module: ModuleId) -> Result<&'s ast::Program, Box<Diagnostic>> {
        let result = match self.kind {
            Kind::Original { ast, .. } if module.0 == 0 => Some(ast),
            Kind::Project(p) | Kind::Package(p, _) => p
                .modules()
                .get(module.0)
                .and_then(|h| p.try_file_ast(h.file)),
            _ => None,
        }
        .ok_or_else(|| bad(self.eof()))?;
        if !result.belongs_to(self.file(module)?) {
            return Err(bad(self.eof()));
        }
        Ok(result)
    }
    pub fn module_for_file(self, file: SourceFileId) -> Result<ModuleId, Box<Diagnostic>> {
        match self.kind {
            Kind::Original { file: source, .. } if source.span(0, 0).file == file => {
                Ok(ModuleId(0))
            }
            Kind::Project(p) | Kind::Package(p, _)
                if p.modules().get(file.0).is_some_and(|h| h.file == file) =>
            {
                Ok(ModuleId(file.0))
            }
            _ => Err(bad(self.eof())),
        }
    }
    pub fn text(self, span: Span) -> Result<&'s str, Box<Diagnostic>> {
        match self.kind {
            Kind::Original { file, .. } => file.try_text(span),
            Kind::Project(p) | Kind::Package(p, _) => p.try_text(span),
        }
        .ok_or_else(|| bad(self.eof()))
    }
    /// Only prepared names from this immutable owner use this projection.
    /// Preparation already checked file membership and UTF-8 boundaries. Keep
    /// safe source access, without constructing a fallible diagnostic transport.
    pub(super) fn prepared_text(&self, name: CompactSpan) -> &'s str {
        self.frozen_text(name.span())
    }
    /// Frozen view constructors already validated this exact row key and source
    /// association. Safe projections retain bounds/file checks without minting
    /// a new boxed-error return inside each infallible getter.
    pub(super) fn frozen_enum(&self, key: EnumAstKey) -> &'s ast::EnumDecl {
        match &self.kind {
            Kind::Original { ast, .. } => &ast.enums[key.index],
            Kind::Project(project) | Kind::Package(project, _) => {
                project.try_enum(key).expect("frozen enum association")
            }
        }
    }
    /// Internal projection of a span already checked against this immutable
    /// owner. This accepts no spelling as declaration or execution authority.
    pub(super) fn frozen_text(&self, span: Span) -> &'s str {
        match &self.kind {
            Kind::Original { file, .. } => file.text_at(span),
            Kind::Project(project) | Kind::Package(project, _) => project.sources().text(span),
        }
    }
    pub fn view(self) -> SourceView<'s> {
        match self.kind {
            Kind::Original { view, .. } => view,
            Kind::Project(p) | Kind::Package(p, _) => SourceView::Map(p.sources()),
        }
    }
    pub fn eof(self) -> Span {
        let file = match self.kind {
            Kind::Original { file, .. } => file,
            Kind::Project(p) | Kind::Package(p, _) => p.sources().get(SourceFileId(0)),
        };
        file.span(file.text().len(), file.text().len())
    }
    pub fn path_span(self, path: ItemPathRef) -> Result<Span, Box<Diagnostic>> {
        if let ast::ItemPath::Absolute(id) = path.path {
            let view = self.qualified_path(QualifiedPathRef {
                file: path.file,
                path: id,
            })?;
            if view.root != ast::PathRoot::Crate {
                return Err(bad(self.eof()));
            }
            return Ok(view.span);
        }
        let module = self.module_for_file(path.file)?;
        let span = self
            .ast(module)?
            .item_path_span(path.path)
            .ok_or_else(|| bad(self.eof()))?;
        if span.file != path.file {
            return Err(bad(self.eof()));
        }
        self.text(span)?;
        Ok(span)
    }
    pub(super) fn segments(self, path: ItemPathRef) -> Result<&'s [Span], Box<Diagnostic>> {
        let ast::ItemPath::Absolute(id) = path.path else {
            return Err(bad(self.eof()));
        };
        let view = self.qualified_path(QualifiedPathRef {
            file: path.file,
            path: id,
        })?;
        if view.root != ast::PathRoot::Crate {
            return Err(bad(self.eof()));
        }
        // Collection checks every segment's file/span once before using this
        // access. Immutable source/AST borrows preserve that association; do not
        // rescan full paths inside each prefix comparison or semantic lookup.
        Ok(view.segments)
    }
    pub fn import_path(
        self,
        path: QualifiedPathRef,
    ) -> Result<QualifiedPathView<'s>, Box<Diagnostic>> {
        let view = self.qualified_path(path)?;
        if !matches!(view.root, ast::PathRoot::Crate | ast::PathRoot::Std) {
            return Err(bad(self.eof()));
        }
        Ok(view)
    }
    pub fn qualified_path(
        self,
        path: QualifiedPathRef,
    ) -> Result<QualifiedPathView<'s>, Box<Diagnostic>> {
        let ast = self.ast(self.module_for_file(path.file)?)?;
        let row = ast.paths.get(path.path.0).ok_or_else(|| bad(self.eof()))?;
        let segments = ast
            .path_segments(path.path)
            .ok_or_else(|| bad(self.eof()))?;
        if row.span.file != path.file
            || !(2..=crate::frontend::parser::MAX_PATH_SEGMENTS).contains(&segments.len())
            || (row.root == ast::PathRoot::LocalType && segments.len() != 2)
        {
            return Err(bad(self.eof()));
        }
        self.text(row.span)?;
        let first = segments.first().ok_or_else(|| bad(self.eof()))?;
        let last = segments.last().ok_or_else(|| bad(self.eof()))?;
        if first.file != path.file
            || last.file != path.file
            || first.start != row.span.start
            || last.end != row.span.end
            || (row.root == ast::PathRoot::Crate && self.text(*first)? != "crate")
            || (row.root == ast::PathRoot::Std && !matches!(self.text(*first)?, "std" | "alloc"))
        {
            return Err(bad(self.eof()));
        }
        Ok(QualifiedPathView {
            root: row.root,
            span: row.span,
            segments,
        })
    }
    pub fn owned(self, work: &WorkMeter) -> Result<bool, Box<Diagnostic>> {
        let mut owned = false;
        for m in 0..self.count() {
            let module = ModuleId(m);
            let program = self.ast(module)?;
            work.preflight(self.file(module)?.span(0, 0))?;
            if !program.records.is_empty()
                || !program.enums.is_empty()
                || program.has_generics()
                || program.has_parsed_copy_records()
            {
                owned = true;
                continue;
            }
            // The private parsed summary avoids charging old crate imports for
            // stdin discovery. Collection rechecks the summary before allocation.
            if program.uses_std_imports() {
                for import in &program.imports {
                    work.preflight(import.span)?;
                    owned |= self
                        .import_path(QualifiedPathRef {
                            file: import.span.file,
                            path: import.path,
                        })?
                        .root()
                        == ast::PathRoot::Std;
                }
            }
            for function in &program.functions {
                work.preflight(function.name)?;
                owned |= self.owned_type(function.result, work)?;
                for parameter in &function.params {
                    work.preflight(parameter.name)?;
                    owned |= self.owned_type(parameter.ty, work)?;
                }
                for block in &function.blocks {
                    work.preflight(block.span)?;
                    for statement in &block.body {
                        work.preflight(statement.span)?;
                        match statement.kind {
                            ast::StmtKind::Let {
                                annotation: Some(ty),
                                ..
                            } => owned |= self.owned_type(ty, work)?,
                            ast::StmtKind::DestructureRecord { .. }
                            | ast::StmtKind::FieldAssign { .. }
                            | ast::StmtKind::IndexAssign { .. }
                            | ast::StmtKind::ForRange { .. }
                            | ast::StmtKind::Match { .. } => owned = true,
                            _ => (),
                        }
                    }
                }
            }
            for expression in &program.expressions {
                work.preflight(expression.span)?;
                match &expression.kind {
                    ast::ExprKind::Borrow { .. }
                    | ast::ExprKind::BorrowElement { .. }
                    | ast::ExprKind::StructLiteral { .. }
                    | ast::ExprKind::FieldRead { .. }
                    | ast::ExprKind::ArrayLiteral { .. }
                    | ast::ExprKind::IndexRead { .. }
                    | ast::ExprKind::ArrayLength { .. }
                    | ast::ExprKind::ByteString { .. }
                    | ast::ExprKind::I64Number { .. }
                    | ast::ExprKind::FloatNumber { .. }
                    | ast::ExprKind::Character(_)
                    | ast::ExprKind::IntegerNumber { .. }
                    | ast::ExprKind::Bitwise { .. }
                    | ast::ExprKind::BitNot { .. }
                    | ast::ExprKind::Conversion { .. } => owned = true,
                    ast::ExprKind::Call { args, .. } => {
                        for argument in args {
                            work.preflight(expression.span)?;
                            owned |= matches!(argument, ast::Argument::Borrow { .. });
                        }
                    }
                    ast::ExprKind::QualifiedValue { path, args } => {
                        let path = self.qualified_path(QualifiedPathRef {
                            file: expression.span.file,
                            path: *path,
                        })?;
                        owned |= path.root == ast::PathRoot::LocalType;
                        for argument in args.iter().flatten() {
                            work.preflight(expression.span)?;
                            owned |= matches!(argument, ast::Argument::Borrow { .. });
                        }
                    }
                    _ => (),
                }
            }
        }
        Ok(owned)
    }
    fn owned_type(self, ty: ast::TypeSyntax, work: &WorkMeter) -> Result<bool, Box<Diagnostic>> {
        work.preflight(ty.span)?;
        match ty.kind {
            ast::TypeSyntaxKind::Unit => Ok(false),
            ast::TypeSyntaxKind::GenericSliceReference { element, .. } => {
                match element {
                    ast::ItemPath::Unqualified(name) => {
                        work.preflight(name)?;
                        self.text(name)?;
                    }
                    ast::ItemPath::Absolute(id) => {
                        work.preflight(ty.span)?;
                        let path = self.qualified_path(QualifiedPathRef {
                            file: ty.span.file,
                            path: id,
                        })?;
                        if path.root() != ast::PathRoot::Crate {
                            return Err(bad(ty.span));
                        }
                        for &segment in path.segments() {
                            work.preflight(segment)?;
                            self.text(segment)?;
                        }
                    }
                }
                // Routing inspects syntax only. A name never admits an owned
                // slice element; scalar/Copy checks belong to type resolution.
                Ok(true)
            }
            ast::TypeSyntaxKind::Reference { .. }
            | ast::TypeSyntaxKind::Applied(_)
            | ast::TypeSyntaxKind::AppliedReference { .. }
            | ast::TypeSyntaxKind::Array(_)
            | ast::TypeSyntaxKind::ArrayReference { .. }
            | ast::TypeSyntaxKind::SliceReference { .. }
            | ast::TypeSyntaxKind::Name(ast::ItemPath::Absolute(_)) => Ok(true),
            ast::TypeSyntaxKind::Name(ast::ItemPath::Unqualified(name)) => {
                let text = self.text(name)?;
                for spelling in ["bool", "i32", "u8"] {
                    work.preflight(name)?;
                    let mut equal = text.len() == spelling.len();
                    if equal {
                        for (a, b) in text.bytes().zip(spelling.bytes()) {
                            work.preflight(name)?;
                            if a != b {
                                equal = false;
                                break;
                            }
                        }
                    }
                    if equal {
                        return Ok(spelling == "u8");
                    }
                }
                Ok(true)
            }
        }
    }
}

#[cfg(test)]
mod enum_carrier_tests {
    use super::*;
    use crate::frontend::{lexer, parser, source::SourceMap};

    #[test]
    fn u8_route_type_exact_work_successors() {
        // Type visit + spelling visits + compared bytes. Earlier primitive
        // matches stop in place. u8 adds one spelling and its two bytes;
        // a differently sized nominal adds only the final spelling visit.
        for (name, owned, predecessor, added) in [
            ("bool", false, 1 + 1 + 4, 0),
            ("i32", false, 1 + 1 + 1 + 3, 0),
            ("u8", true, 1 + 1 + 1, 1 + 2),
            ("Zebra", true, 1 + 1 + 1, 1),
        ] {
            let mut sources = SourceMap::new();
            let id = sources.add("route.ox".into(), format!("fn f()->{name}{{return;}}"));
            let source = sources.get(id);
            let ast = parser::parse(source, lexer::lex(source).unwrap()).unwrap();
            let owner = SourceOwner::original(source, &ast, SourceView::Single(source)).unwrap();
            let exact = predecessor + added;
            let work = WorkMeter::new(exact);
            assert_eq!(
                owner.owned_type(ast.functions[0].result, &work).unwrap(),
                owned
            );
            assert_eq!(work.used(), exact);
            work.debit(0, ast.functions[0].name, "test deferred route admission")
                .unwrap();
            // Route discovery is count-only until the ordered I/J/W gates.
            // It must not prematurely select a work error before those gates.
            let short = WorkMeter::new(exact - 1);
            assert_eq!(
                owner.owned_type(ast.functions[0].result, &short).unwrap(),
                owned
            );
            assert_eq!(
                short
                    .debit(0, ast.functions[0].name, "test deferred route admission")
                    .unwrap_err()
                    .code,
                "E0400"
            );
        }
    }

    #[test]
    fn enum_carrier_qualified_path_view_layout_is_explicit() {
        use std::mem::{align_of, size_of};
        println!(
            "qualified-path-state view={} align={} handle={} align={}",
            size_of::<QualifiedPathView<'static>>(),
            align_of::<QualifiedPathView<'static>>(),
            size_of::<QualifiedPathRef>(),
            align_of::<QualifiedPathRef>(),
        );
        #[cfg(target_pointer_width = "64")]
        assert_eq!(
            (
                size_of::<QualifiedPathView<'static>>(),
                size_of::<QualifiedPathRef>()
            ),
            (48, 16),
        );
    }

    #[test]
    fn enum_carrier_absolute_segments_reject_local_and_forged_roots() {
        let mut sources = SourceMap::new();
        let file = sources.add("paths.ox".into(), "/* E::V */ fn f()->(){return;}".into());
        let source = sources.get(file);
        let mut ast = parser::parse(source, lexer::lex(source).unwrap()).unwrap();
        let start = source.text().find("E::V").unwrap();
        ast.paths.push(ast::QualifiedPath {
            span: source.span(start, start + 4),
            segment_start: 0,
            segment_len: 2,
            root: ast::PathRoot::LocalType,
        });
        ast.path_segments.extend([
            source.span(start, start + 1),
            source.span(start + 3, start + 4),
        ]);
        let handle = ItemPathRef {
            file,
            path: ast::ItemPath::Absolute(ast::PathId(0)),
        };
        for root in [
            ast::PathRoot::LocalType,
            ast::PathRoot::Crate,
            ast::PathRoot::Std,
        ] {
            ast.paths[0].root = root;
            let owner = SourceOwner::original(source, &ast, SourceView::Single(source)).unwrap();
            assert!(owner.segments(handle).is_err(), "{root:?}");
        }
    }
}

impl<'s> SourceOwner<'s> {
    /// Same associations as ast(), but no copied owner and no diagnostic calls.
    pub(in crate::frontend) fn try_ast_borrowed(
        &self,
        module: ModuleId,
    ) -> Option<&'s ast::Program> {
        match &self.kind {
            Kind::Original { file, ast, .. } if module.0 == 0 => {
                ast.belongs_to(file).then_some(*ast)
            }
            Kind::Project(project) | Kind::Package(project, _) => {
                let header = project.modules().get(module.0)?;
                let ast = project.try_file_ast(header.file)?;
                let file = project.sources().files().get(header.file.0)?;
                ast.belongs_to(file).then_some(ast)
            }
            _ => None,
        }
    }
    /// One Span copy only at SourceFile::try_text, preserving all range/UTF-8 checks.
    pub(super) fn try_text_borrowed(&self, span: &Span) -> Option<&'s str> {
        match &self.kind {
            Kind::Original { file, .. } => file.try_text(*span),
            Kind::Project(project) | Kind::Package(project, _) => {
                project.sources().files().get(span.file.0)?.try_text(*span)
            }
        }
    }
}

#[cfg(test)]
mod compact_owner_tests {
    use super::*;
    #[test]
    fn original_valid_and_forged_access_parity() {
        let mut map = super::super::super::source::SourceMap::new();
        let a = map.add("a.ox".into(), "// ü\nfn main()->i32{return 0;}".into());
        let b = map.add("b.ox".into(), "// ü\nfn main()->i32{return 0;}".into());
        let ast = super::super::super::parser::parse(
            map.get(a),
            super::super::super::lexer::lex(map.get(a)).unwrap(),
        )
        .unwrap();
        for file in [map.get(a), map.get(b)] {
            // Intentional forgery of the private owner, solely in this module's tests.
            let owner = SourceOwner {
                kind: Kind::Original {
                    file,
                    ast: &ast,
                    view: SourceView::Map(&map),
                },
            };
            for module in [ModuleId(0), ModuleId(1), ModuleId(usize::MAX)] {
                assert_eq!(
                    owner.ast(module).ok().map(|p| p as *const _),
                    owner.try_ast_borrowed(module).map(|p| p as *const _)
                );
            }
            for file_id in [a, b, SourceFileId(usize::MAX)] {
                for (start, end) in [(0, 0), (0, 5), (3, 4), (4, 5), (5, 3), (0, usize::MAX)] {
                    let span = Span {
                        file: file_id,
                        start,
                        end,
                    };
                    assert_eq!(owner.text(span).ok(), owner.try_text_borrowed(&span));
                }
            }
        }
    }
}
