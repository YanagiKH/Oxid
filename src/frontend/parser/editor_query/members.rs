//! Lazy, source-bound member queries over the already admitted editor tokens.
//! These handles describe names; they cannot become executable syntax or types.
use super::{DeclarationKind, EditorFile};
use crate::frontend::{
    ast::{FloatTypeSyntax, IntegerTypeSyntax},
    declaration_index::WorkMeter,
    diagnostic::Diagnostic,
    lexer::{Kind, Token},
    parser::{MAX_BLOCK_NESTING, MAX_PARAMS, MAX_PATH_SEGMENTS},
    source::{SourceFile, Span},
};

type Answer<T> = Result<T, Box<Diagnostic>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::frontend) struct TypePath {
    identity: u64,
    bytes: usize,
    span: Span,
}

/// Only spans and token positions from this editor file are retained. The
/// arguments identify scalar spellings without instantiating compiler types.
#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) struct RecordType {
    path: TypePath,
    first_argument: usize,
    arity: usize,
}

#[derive(Clone, Copy)]
pub(in crate::frontend) enum TypeSite {
    Parameter,
    Annotation,
    Constructor,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) enum Receiver {
    Float(FloatTypeSyntax),
    Record(TypePath),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) struct Call {
    pub(in crate::frontend) callee: TypePath,
    arguments: [usize; 2],
    mutable_binding: bool,
    annotation: Option<RecordType>,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) enum Binding {
    Direct(Receiver, usize),
    Call(Call),
}

#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) struct MemberQuery {
    receiver: Binding,
    pub(in crate::frontend) followed_by_call: bool,
    annotation: Option<TypePath>,
    constructor: Option<Span>,
    projections: [Span; MAX_PATH_SEGMENTS],
    first_projection: usize,
    replacement: Span,
    cursor: usize,
}
impl MemberQuery {
    pub(in crate::frontend) fn receiver(&self) -> Binding {
        self.receiver
    }
    pub(in crate::frontend) fn annotation(&self) -> Option<TypePath> {
        self.annotation
    }
    pub(in crate::frontend) fn constructor(&self) -> Option<Span> {
        self.constructor
    }
    pub(in crate::frontend) fn projections(&self) -> &[Span] {
        &self.projections[self.first_projection..]
    }
    pub(in crate::frontend) fn replacement(&self) -> Span {
        self.replacement
    }
    pub(in crate::frontend) fn cursor(&self) -> usize {
        self.cursor
    }
}

impl TypePath {
    pub(in crate::frontend) fn span(self) -> Span {
        self.span
    }
    fn belongs_to(self, source: &SourceFile) -> bool {
        self.identity == source.identity()
            && self.bytes == source.text().len()
            && self.span.file == source.span(0, 0).file
    }
}

fn invalid() -> Box<Diagnostic> {
    Diagnostic::new(
        "E0500",
        "editor",
        "editor member source identity changed",
        None,
    )
}
fn limit(at: Span) -> Box<Diagnostic> {
    Diagnostic::new(
        "E0400",
        "editor",
        "editor member nesting limit exceeded",
        Some(at),
    )
}

/// A cursor never owns or reparses a replacement source buffer. Every token
/// inspection, including trivia and failed lookahead, consumes query work.
#[derive(Clone, Copy)]
pub(in crate::frontend) struct Reader<'a> {
    file: &'a EditorFile,
    source: &'a SourceFile,
    work: &'a WorkMeter,
    position: usize,
    end: usize,
}
impl<'a> Reader<'a> {
    fn previous(&self, end: &mut usize) -> Answer<Option<Token>> {
        while *end > 0 {
            *end -= 1;
            let token = self.file.tokens[*end];
            self.work.debit(1, token.span, "editor member receiver")?;
            if token.kind != Kind::Trivia && token.kind != Kind::Eof {
                return Ok(Some(token));
            }
        }
        Ok(None)
    }
    fn peek(&mut self) -> Answer<Option<Token>> {
        while self.position < self.end {
            let token = self.file.tokens[self.position];
            self.work.debit(1, token.span, "editor member token")?;
            if token.kind != Kind::Trivia {
                return Ok(Some(token));
            }
            self.position += 1;
        }
        Ok(None)
    }
    fn next(&mut self) -> Answer<Option<Token>> {
        let token = self.peek()?;
        if token.is_some() {
            self.position += 1;
        }
        Ok(token)
    }
    fn take(&mut self, kind: Kind) -> Answer<bool> {
        if self.peek()?.is_some_and(|token| token.kind == kind) {
            self.position += 1;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    fn same_name(&self, a: Span, b: Span) -> Answer<bool> {
        let (a, b) = (self.source.text_at(a), self.source.text_at(b));
        self.work.debit(
            (a.len().min(b.len()) + 1) as u64,
            self.source.span(0, 0),
            "editor member name",
        )?;
        Ok(a == b)
    }
    fn between(self, start: usize, end: usize) -> Self {
        Self {
            position: start,
            end,
            ..self
        }
    }

    /// Delimiters are inspected from canonical tokens. The fixed stack is
    /// bounded by the existing parser block nesting cap, not by input length.
    fn value_end(&mut self, terminator: Kind, type_syntax: bool) -> Answer<Option<usize>> {
        self.delimited_end(terminator, Kind::RBrace, type_syntax)
    }

    fn delimited_end(
        &mut self,
        terminator: Kind,
        close: Kind,
        type_syntax: bool,
    ) -> Answer<Option<usize>> {
        let mut closes = [Kind::Eof; MAX_BLOCK_NESTING];
        let mut depth = 0usize;
        let mut any = false;
        while let Some(token) = self.peek()? {
            if depth == 0 && (token.kind == terminator || token.kind == close) {
                return Ok(any.then_some(self.position));
            }
            let text = self.source.text_at(token.span);
            let closing = match token.kind {
                Kind::LParen => Some(Kind::RParen),
                Kind::LBrace => Some(Kind::RBrace),
                Kind::Less if type_syntax => Some(Kind::Greater),
                Kind::Unsupported if text == "[" => Some(Kind::Unsupported),
                _ => None,
            };
            if let Some(close) = closing {
                if depth == closes.len() {
                    return Err(limit(token.span));
                }
                closes[depth] = close;
                depth += 1;
            } else if matches!(token.kind, Kind::RParen | Kind::RBrace)
                || (type_syntax && token.kind == Kind::Greater)
                || (token.kind == Kind::Unsupported && text == "]")
            {
                if depth == 0 || closes[depth - 1] != token.kind {
                    return Ok(None);
                }
                depth -= 1;
            }
            if !type_syntax
                && (matches!(
                    token.kind,
                    Kind::If
                        | Kind::While
                        | Kind::Else
                        | Kind::Fn
                        | Kind::Return
                        | Kind::Break
                        | Kind::Continue
                ) || (token.kind == Kind::Ident && matches!(text, "for" | "match" | "loop")))
            {
                return Ok(None);
            }
            any = true;
            self.position += 1;
        }
        Ok(None)
    }

    fn borrow_mode(&mut self) -> Answer<Option<bool>> {
        if self.take(Kind::Ampersand)? {
            Ok(Some(self.take(Kind::Mut)?))
        } else {
            Ok(None)
        }
    }

    fn call_initializer(
        mut self,
        mutable_binding: bool,
        annotation: Option<RecordType>,
    ) -> Answer<Option<Call>> {
        let start = self.position;
        while let Some(token) = self.peek()? {
            if token.kind == Kind::LParen {
                let Some(callee) = self.between(start, self.position).type_path(false)? else {
                    return Ok(None);
                };
                return Ok(Some(Call {
                    callee,
                    arguments: [self.position, self.end],
                    mutable_binding,
                    annotation,
                }));
            }
            if !matches!(token.kind, Kind::Ident | Kind::Colon) {
                return Ok(None);
            }
            self.position += 1;
        }
        Ok(None)
    }

    fn float_initializer(mut self) -> Answer<Option<FloatTypeSyntax>> {
        self.take(Kind::Minus)?;
        let Some(first) = self.next()?.filter(|t| t.kind == Kind::Number) else {
            return Ok(None);
        };
        let mut number = first.span;
        if let Some(sign) = self.next()? {
            if !matches!(sign.kind, Kind::Plus | Kind::Minus)
                || sign.span.start != number.end
                || !self.source.text_at(number).ends_with(['e', 'E'])
            {
                return Ok(None);
            }
            let Some(exponent) = self.next()? else {
                return Ok(None);
            };
            if exponent.kind != Kind::Number
                || exponent.span.start != sign.span.end
                || self.peek()?.is_some()
            {
                return Ok(None);
            }
            number.end = exponent.span.end;
        }
        let text = self.source.text_at(number);
        self.work
            .debit(text.len() as u64 + 1, number, "editor decimal literal")?;
        Ok(super::super::decimal_float(text)
            .ok()
            .flatten()
            .map(|(kind, _)| kind))
    }

    fn record_type(mut self, site: TypeSite) -> Answer<Option<RecordType>> {
        let start = self.position;
        let mut end = self.end;
        while let Some(token) = self.peek()? {
            if token.kind == Kind::Less {
                end = self.position;
                break;
            }
            self.position += 1;
        }
        let applied = self.take(Kind::Less)?;
        if applied && matches!(site, TypeSite::Constructor) {
            // Value positions require the explicit type separator in Pair::<T>.
            let Some(right) = self.previous(&mut end)? else {
                return Ok(None);
            };
            let Some(left) = self.previous(&mut end)? else {
                return Ok(None);
            };
            if end < start
                || left.kind != Kind::Colon
                || right.kind != Kind::Colon
                || left.span.end != right.span.start
            {
                return Ok(None);
            }
        }
        let Some(path) = self
            .between(start, end)
            .type_path(matches!(site, TypeSite::Parameter))?
        else {
            return Ok(None);
        };
        let first_argument = self.position;
        let mut arity = 0;
        if applied {
            loop {
                let Some(argument) = self.next()? else {
                    return Ok(None);
                };
                let name = self.source.text_at(argument.span);
                if argument.kind != Kind::Ident
                    || arity == MAX_PARAMS
                    || !(matches!(name, "bool" | "char" | "f32" | "f64")
                        || IntegerTypeSyntax::from_spelling(name).is_some())
                {
                    return Ok(None);
                }
                arity += 1;
                if self.take(Kind::Greater)? {
                    break;
                }
                if !self.take(Kind::Comma)? {
                    return Ok(None);
                }
                if self.take(Kind::Greater)? {
                    break;
                }
            }
            if self.peek()?.is_some() {
                return Ok(None);
            }
        }
        Ok(Some(RecordType {
            path,
            first_argument,
            arity,
        }))
    }

    fn same_arguments(&self, a: RecordType, other: Self, b: RecordType) -> Answer<bool> {
        if a.arity != b.arity {
            return Ok(false);
        }
        let mut left = self.between(a.first_argument, self.end);
        let mut right = other.between(b.first_argument, other.end);
        for index in 0..a.arity {
            if index > 0 && (!left.take(Kind::Comma)? || !right.take(Kind::Comma)?) {
                return Err(invalid());
            }
            let a = left.next()?.ok_or_else(invalid)?;
            let b = right.next()?.ok_or_else(invalid)?;
            let left = self.source.text_at(a.span);
            let right = other.source.text_at(b.span);
            self.work.debit(
                (left.len().min(right.len()) + 1) as u64,
                a.span,
                "editor type argument",
            )?;
            if left != right {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn record_parameters(&mut self, arity: usize) -> Answer<bool> {
        if arity == 0 {
            return Ok(!self.take(Kind::Less)?);
        }
        if !self.take(Kind::Less)? {
            return Ok(false);
        }
        let first = self.position;
        for position in 0..arity {
            if position > 0 && !self.take(Kind::Comma)? {
                return Ok(false);
            }
            let mut previous = self.between(first, self.position);
            let Some(name) = self.next()? else {
                return Ok(false);
            };
            if name.kind != Kind::Ident {
                return Ok(false);
            }
            // Revisit only the already parsed parameter prefix. The work
            // meter covers comparisons, including comments and long names.
            for _ in 0..position {
                let earlier = previous.next()?.ok_or_else(invalid)?;
                if self.same_name(earlier.span, name.span)? {
                    return Ok(false);
                }
                if previous.take(Kind::Colon)? {
                    previous.next()?.ok_or_else(invalid)?;
                }
                if !previous.take(Kind::Comma)? {
                    return Err(invalid());
                }
            }
            if self.take(Kind::Colon)? {
                let Some(bound) = self.next()? else {
                    return Ok(false);
                };
                if bound.kind != Kind::Ident || self.source.text_at(bound.span) != "Copy" {
                    return Ok(false);
                }
            }
        }
        self.take(Kind::Comma)?;
        self.take(Kind::Greater)
    }

    fn type_path(mut self, allow_reference: bool) -> Answer<Option<TypePath>> {
        let reference = allow_reference && self.take(Kind::Ampersand)?;
        if reference {
            self.take(Kind::Mut)?;
        }
        let Some(first) = self.next()? else {
            return Ok(None);
        };
        if first.kind != Kind::Ident {
            return Ok(None);
        }
        let mut last = first;
        let mut count = 1usize;
        while let Some(colon) = self.next()? {
            if colon.kind != Kind::Colon {
                return Ok(None);
            }
            let Some(second) = self.next()? else {
                return Ok(None);
            };
            if second.kind != Kind::Colon || colon.span.end != second.span.start {
                return Ok(None);
            }
            let Some(name) = self.next()? else {
                return Ok(None);
            };
            if name.kind != Kind::Ident || count == MAX_PATH_SEGMENTS {
                return Ok(None);
            }
            count += 1;
            last = name;
        }
        if reference
            && count == 1
            && FloatTypeSyntax::from_spelling(self.source.text_at(first.span)).is_some()
        {
            return Ok(None);
        }
        if count > 1 && self.source.text_at(first.span) != "crate" {
            return Ok(None);
        }
        Ok(Some(TypePath {
            identity: self.source.identity(),
            bytes: self.source.text().len(),
            span: self.source.span(first.span.start, last.span.end),
        }))
    }
}

#[derive(Clone, Copy, Debug)]
pub(in crate::frontend) struct FieldName {
    pub name: Span,
    pub public: bool,
}

/// Declaration types and initializer values have different delimiter rules;
/// neither iterator invents a field or changes the editor file's retained AST.
pub(in crate::frontend) struct Fields<'a> {
    reader: Reader<'a>,
    declaration: bool,
    last_type: Option<(usize, usize)>,
    done: bool,
}
impl Fields<'_> {
    fn malformed(&self) -> Box<Diagnostic> {
        if self.declaration {
            invalid()
        } else {
            Diagnostic::new(
                "E0101",
                "editor",
                "record initializer is outside member completion syntax",
                None,
            )
        }
    }
    /// Interpret only the selected declaration's type, in its original file.
    pub(in crate::frontend) fn record_type(&self) -> Answer<Option<(TypePath, usize)>> {
        let Some((start, end)) = self.last_type else {
            return Ok(None);
        };
        Ok(self
            .reader
            .between(start, end)
            .record_type(TypeSite::Annotation)?
            .map(|ty| (ty.path, ty.arity)))
    }
    pub(in crate::frontend) fn next(&mut self) -> Answer<Option<FieldName>> {
        self.last_type = None;
        if self.done {
            return Ok(None);
        }
        if self.reader.take(Kind::RBrace)? {
            self.done = true;
            return Ok(None);
        }
        let public = self.declaration && self.reader.take(Kind::Pub)?;
        let Some(name) = self.reader.next()? else {
            return Err(self.malformed());
        };
        if name.kind != Kind::Ident || !self.reader.take(Kind::Colon)? {
            return Err(self.malformed());
        }
        let start = self.reader.position;
        let Some(end) = self.reader.value_end(Kind::Comma, self.declaration)? else {
            return Err(self.malformed());
        };
        if self.declaration {
            self.last_type = Some((start, end));
        }
        if !self.reader.take(Kind::Comma)? {
            if !self.reader.take(Kind::RBrace)? {
                return Err(self.malformed());
            }
            self.done = true;
        }
        Ok(Some(FieldName {
            name: name.span,
            public,
        }))
    }
}

pub(in crate::frontend) struct PathNames<'a> {
    reader: Reader<'a>,
}
impl PathNames<'_> {
    pub(in crate::frontend) fn next(&mut self) -> Answer<Option<Span>> {
        while let Some(token) = self.reader.next()? {
            if token.kind == Kind::Ident {
                return Ok(Some(token.span));
            }
            if token.kind != Kind::Colon {
                return Err(invalid());
            }
        }
        Ok(None)
    }
}

impl EditorFile {
    fn member_reader<'a>(
        &'a self,
        source: &'a SourceFile,
        work: &'a WorkMeter,
    ) -> Answer<Reader<'a>> {
        if !self.belongs_to(source) {
            return Err(invalid());
        }
        Ok(Reader {
            file: self,
            source,
            work,
            position: 0,
            end: self.tokens.len(),
        })
    }
    fn token_at(&self, at: Span, work: &WorkMeter) -> Answer<Option<usize>> {
        for (index, token) in self.tokens.iter().enumerate() {
            work.debit(1, token.span, "editor member anchor")?;
            if token.span == at {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }
    pub(in crate::frontend) fn member_path<'a>(
        &'a self,
        source: &'a SourceFile,
        path: TypePath,
        work: &'a WorkMeter,
    ) -> Answer<PathNames<'a>> {
        if !path.belongs_to(source) {
            return Err(invalid());
        }
        let mut reader = self.member_reader(source, work)?;
        while let Some(token) = reader.peek()? {
            if token.span.start >= path.span.start {
                break;
            }
            reader.position += 1;
        }
        let start = reader.position;
        while let Some(token) = reader.peek()? {
            if token.span.end > path.span.end {
                break;
            }
            reader.position += 1;
        }
        reader = reader.between(start, reader.position);
        if reader.type_path(false)? != Some(path) {
            return Err(invalid());
        }
        Ok(PathNames { reader })
    }
    pub(in crate::frontend) fn member_fields<'a>(
        &'a self,
        source: &'a SourceFile,
        name: Span,
        arity: usize,
        work: &'a WorkMeter,
    ) -> Answer<Option<Fields<'a>>> {
        let mut reader = self.member_reader(source, work)?;
        let mut found = false;
        for declaration in &self.declarations {
            work.debit(1, declaration.name, "editor member record")?;
            if declaration.name == name && declaration.kind == DeclarationKind::Record {
                found = true;
            }
        }
        if !found {
            return Err(invalid());
        }
        reader.position = self.token_at(name, work)?.ok_or_else(invalid)? + 1;
        if !reader.record_parameters(arity)? || !reader.take(Kind::LBrace)? {
            return Ok(None);
        }
        Ok(Some(Fields {
            reader,
            declaration: true,
            last_type: None,
            done: false,
        }))
    }
    pub(in crate::frontend) fn constructor_fields<'a>(
        &'a self,
        source: &'a SourceFile,
        span: Span,
        work: &'a WorkMeter,
    ) -> Answer<Fields<'a>> {
        let mut reader = self.member_reader(source, work)?;
        reader.position = self
            .token_at(source.span(span.start, span.start + 1), work)?
            .ok_or_else(invalid)?;
        if !reader.take(Kind::LBrace)? {
            return Err(invalid());
        }
        let start = reader.position;
        while let Some(token) = reader.peek()? {
            if token.span.end > span.end {
                break;
            }
            reader.position += 1;
        }
        reader = reader.between(start, reader.position);
        Ok(Fields {
            reader,
            declaration: false,
            last_type: None,
            done: false,
        })
    }

    pub(in crate::frontend) fn arguments<'a>(
        &'a self,
        source: &'a SourceFile,
        call: Call,
        work: &'a WorkMeter,
    ) -> Answer<Reader<'a>> {
        let [start, end] = call.arguments;
        if !call.callee.belongs_to(source) || start >= end || end > self.tokens.len() {
            return Err(invalid());
        }
        Ok(self.member_reader(source, work)?.between(start, end))
    }

    /// Match a complete direct call to a parsed header. Bodies may still be
    /// incomplete. Neither the call nor the declaration is executed.
    pub(in crate::frontend) fn call_result(
        &self,
        source: &SourceFile,
        name: Span,
        mut args: Reader<'_>,
        call: Call,
        work: &WorkMeter,
    ) -> Answer<Option<(Receiver, usize)>> {
        let mut header = self.member_reader(source, work)?;
        header.position = self.token_at(name, work)?.ok_or_else(invalid)? + 1;
        if !header.take(Kind::LParen)? || !args.take(Kind::LParen)? {
            return Ok(None);
        }
        let mut count = 0;
        let mut mode = None;
        let mut whole = false;
        loop {
            let header_end = header.take(Kind::RParen)?;
            let call_end = args.take(Kind::RParen)?;
            if header_end || call_end {
                if !header_end || !call_end {
                    return Ok(None);
                }
                break;
            }
            if count == MAX_PARAMS || !header.take(Kind::Ident)? || !header.take(Kind::Colon)? {
                return Ok(None);
            }
            count += 1;
            mode = header.borrow_mode()?;
            if mode != args.borrow_mode()? {
                return Ok(None);
            }
            if mode.is_some() {
                args.take(Kind::Star)?;
            }
            let mut single = args;
            if header
                .delimited_end(Kind::Comma, Kind::RParen, true)?
                .is_none()
                || args
                    .delimited_end(Kind::Comma, Kind::RParen, false)?
                    .is_none()
            {
                return Ok(None);
            }
            whole = single.take(Kind::Ident)?
                && single
                    .peek()?
                    .is_some_and(|t| matches!(t.kind, Kind::Comma | Kind::RParen));
            header.take(Kind::Comma)?;
            args.take(Kind::Comma)?;
        }
        if args.peek()?.is_some() || !header.take(Kind::Arrow)? {
            return Ok(None);
        }
        let start = header.position;
        if let Some(mutable) = header.borrow_mode()? {
            if count != 1
                || mode != Some(mutable)
                || !whole
                || call.mutable_binding
                || call.annotation.is_some()
            {
                return Ok(None);
            }
        }
        let Some(end) = header.delimited_end(Kind::LBrace, Kind::Eof, true)? else {
            return Ok(None);
        };
        if !header.take(Kind::LBrace)? {
            return Ok(None);
        }
        let Some(ty) = header
            .between(start, end)
            .record_type(TypeSite::Parameter)?
        else {
            return Ok(None);
        };
        if let Some(annotation) = call.annotation {
            if !header.same_arguments(ty, args, annotation)? {
                return Ok(None);
            }
        }
        if let Some(kind) = FloatTypeSyntax::from_spelling(source.text_at(ty.path.span())) {
            if call
                .annotation
                .is_some_and(|a| args.source.text_at(a.path.span()) != kind.spelling())
            {
                return Ok(None);
            }
            return Ok((ty.arity == 0).then_some((Receiver::Float(kind), 0)));
        }
        Ok(Some((Receiver::Record(ty.path), ty.arity)))
    }

    pub(in crate::frontend) fn member_query(
        &self,
        source: &SourceFile,
        cursor: usize,
        work: &WorkMeter,
    ) -> Answer<Option<MemberQuery>> {
        let all = self.member_reader(source, work)?;
        if cursor > source.text().len() || !source.text().is_char_boundary(cursor) {
            return Ok(None);
        }
        let mut replacement = source.span(cursor, cursor);
        let mut before = 0usize;
        for (index, token) in self.tokens.iter().enumerate() {
            work.debit(1, token.span, "editor member cursor")?;
            if token.span.start > cursor {
                break;
            }
            let text = source.text_at(token.span);
            if token.span.start <= cursor
                && (cursor < token.span.end || (text.starts_with("//") && cursor == token.span.end))
                && (matches!(
                    token.kind,
                    Kind::String | Kind::Number | Kind::Unsupported | Kind::Invalid
                ) || text.starts_with('\'')
                    || (token.kind == Kind::Trivia
                        && (text.starts_with("//") || text.starts_with("/*"))))
            {
                return Ok(None);
            }
            if token.kind == Kind::Ident && token.span.start <= cursor && cursor <= token.span.end {
                replacement = token.span;
                before = index;
                break;
            }
            if token.span.end <= cursor {
                before = index + 1;
            }
        }
        let after = before + usize::from(replacement.start != replacement.end);
        let followed_by_call = all.between(after, all.end).take(Kind::LParen)?;
        if !all
            .previous(&mut before)?
            .is_some_and(|token| token.kind == Kind::Dot)
        {
            return Ok(None);
        }
        // Walk back from the cursor to the binding. A call, index expression,
        // or malformed separator cannot supply a receiver by suffix alone.
        let mut projections = [replacement; MAX_PATH_SEGMENTS];
        let mut first_projection = projections.len();
        let (receiver, receiver_index) = loop {
            let Some(name) = all.previous(&mut before)? else {
                return Ok(None);
            };
            if name.kind != Kind::Ident {
                return Ok(None);
            }
            let index = before;
            if !all
                .previous(&mut before)?
                .is_some_and(|t| t.kind == Kind::Dot)
            {
                break (name, index);
            }
            let Some(slot) = first_projection.checked_sub(1) else {
                return Ok(None);
            };
            first_projection = slot;
            projections[slot] = name.span;
        };
        let mut opening = None;
        for region in &self.regions {
            work.debit(1, region.span, "editor member body")?;
            if region.span.start <= receiver.span.start && cursor <= region.span.end {
                for (index, token) in self.tokens.iter().enumerate() {
                    work.debit(1, token.span, "editor member body anchor")?;
                    if token.kind == Kind::LBrace && token.span.end == region.span.start {
                        opening = Some(index);
                        break;
                    }
                }
            }
        }
        let Some(opening) = opening else {
            return Ok(None);
        };
        let mut function = None;
        for declaration in &self.declarations {
            work.debit(1, declaration.name, "editor member function")?;
            if declaration.name.end < self.tokens[opening].span.start {
                function =
                    (declaration.kind == DeclarationKind::Function).then_some(declaration.name);
            }
        }
        let Some(function) = function else {
            return Ok(None);
        };
        let function = self.token_at(function, work)?.ok_or_else(invalid)?;
        let mut header = all.between(function + 1, opening);
        if !header.take(Kind::LParen)? {
            return Ok(None);
        }
        let mut bound = false;
        let mut path = None;
        let mut reference = None;
        let mut call = None;
        while !header.take(Kind::RParen)? {
            let Some(name) = header.next()? else {
                return Ok(None);
            };
            if name.kind != Kind::Ident || !header.take(Kind::Colon)? {
                return Ok(None);
            }
            let start = header.position;
            // Function headers were parsed by the ordinary parser. Only commas
            // at the parameter level delimit a type; nested types remain opaque.
            let mut depth = 0usize;
            while let Some(token) = header.peek()? {
                let text = source.text_at(token.span);
                if depth == 0 && matches!(token.kind, Kind::Comma | Kind::RParen) {
                    break;
                }
                if matches!(token.kind, Kind::LParen | Kind::Less) || text == "[" {
                    depth += 1;
                }
                if matches!(token.kind, Kind::RParen | Kind::Greater) || text == "]" {
                    depth = depth.saturating_sub(1);
                }
                header.position += 1;
            }
            if all.same_name(name.span, receiver.span)? {
                if bound {
                    return Ok(None);
                }
                bound = true;
                reference = all.between(start, header.position).borrow_mode()?;
                path = all
                    .between(start, header.position)
                    .record_type(TypeSite::Parameter)?;
            }
            if !header.take(Kind::Comma)? {
                if !header.take(Kind::RParen)? {
                    return Ok(None);
                }
                break;
            }
        }
        let mut literal = None;
        let mut annotation = None;
        let mut constructor = None;
        let mut body = all.between(opening + 1, receiver_index);
        while let Some(token) = body.peek()? {
            if token.kind == Kind::Return {
                body.position += 1;
                if let Some(mode) = body.borrow_mode()? {
                    if reference != Some(mode)
                        || !header.take(Kind::Arrow)?
                        || header.borrow_mode()? != reference
                    {
                        return Ok(None);
                    }
                    body.take(Kind::Star)?;
                }
                if body.peek()?.is_some() {
                    return Ok(None);
                }
                break;
            }
            if !body.take(Kind::Let)? {
                return Ok(None);
            }
            let mutable_binding = body.take(Kind::Mut)?;
            let Some(name) = body.next()? else {
                return Ok(None);
            };
            if name.kind != Kind::Ident {
                return Ok(None);
            }
            let same = all.same_name(name.span, receiver.span)?;
            let mut declared = None;
            if body.take(Kind::Colon)? {
                let start = body.position;
                while let Some(token) = body.peek()? {
                    if token.kind == Kind::Equal {
                        break;
                    }
                    body.position += 1;
                }
                declared = all
                    .between(start, body.position)
                    .record_type(TypeSite::Annotation)?;
                if declared.is_none() && same {
                    return Ok(None);
                }
            }
            if !body.take(Kind::Equal)? {
                return Ok(None);
            }
            if body.peek()?.is_none() {
                // A new binding is not visible inside its own initializer.
                if same {
                    return Ok(None);
                }
                break;
            }
            let start = body.position;
            let Some(end) = body.value_end(Kind::Semi, false)? else {
                return Ok(None);
            };
            let mut value = all.between(start, end);
            while let Some(token) = value.next()? {
                if token.kind == Kind::Ident && all.same_name(token.span, receiver.span)? {
                    // No flow or borrow proof is fabricated for a preceding use.
                    return Ok(None);
                }
            }
            if same {
                if bound {
                    return Ok(None);
                }
                bound = true;
                let mut value = all.between(start, end);
                if let Some(kind) = value.float_initializer()? {
                    if let Some(ty) = declared {
                        if ty.arity != 0 || source.text_at(ty.path.span()) != kind.spelling() {
                            return Ok(None);
                        }
                    }
                    literal = Some(kind);
                    if !body.take(Kind::Semi)? {
                        return Ok(None);
                    }
                    continue;
                }
                if let Some(callee) = value.call_initializer(mutable_binding, declared)? {
                    annotation = declared;
                    call = Some(callee);
                    if !body.take(Kind::Semi)? {
                        return Ok(None);
                    }
                    continue;
                }
                let path_start = value.position;
                while let Some(token) = value.peek()? {
                    if token.kind == Kind::LBrace {
                        break;
                    }
                    value.position += 1;
                }
                path = all
                    .between(path_start, value.position)
                    .record_type(TypeSite::Constructor)?;
                annotation = declared;
                let Some(open) = value.next()? else {
                    return Ok(None);
                };
                if open.kind != Kind::LBrace {
                    return Ok(None);
                }
                let mut depth = 1usize;
                let mut close = None;
                while let Some(token) = value.next()? {
                    if token.kind == Kind::LBrace {
                        depth += 1;
                    }
                    if token.kind == Kind::RBrace {
                        depth -= 1;
                    }
                    if depth == 0 {
                        close = Some(token);
                        break;
                    }
                }
                if depth != 0 || value.peek()?.is_some() {
                    return Ok(None);
                }
                constructor = close.map(|close| source.span(open.span.start, close.span.end));
            }
            if !body.take(Kind::Semi)? {
                return Ok(None);
            }
        }
        let receiver = if let Some(call) = call {
            Binding::Call(call)
        } else if let Some(kind) = literal {
            Binding::Direct(Receiver::Float(kind), 0)
        } else {
            let Some(path) = path else {
                return Ok(None);
            };
            if let Some(declared) = annotation {
                if !all.same_arguments(path, all, declared)? {
                    return Ok(None);
                }
            }
            if let Some(kind) = FloatTypeSyntax::from_spelling(source.text_at(path.path.span())) {
                if path.arity != 0 || constructor.is_some() {
                    return Ok(None);
                }
                Binding::Direct(Receiver::Float(kind), 0)
            } else {
                Binding::Direct(Receiver::Record(path.path), path.arity)
            }
        };
        Ok(Some(MemberQuery {
            receiver,
            followed_by_call,
            annotation: annotation.map(|ty| ty.path),
            constructor,
            projections,
            first_projection,
            replacement,
            cursor,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::{lexer, project::budget::Allocator, source::SourceMap};

    #[test]
    fn member_sidecars_reject_equal_spelling_from_another_source_generation() {
        let text = "struct Point{value:i32}fn read(point:&Point)->i32{return point.;}";
        let mut first = SourceMap::new();
        let id = first.add("main.ox".into(), text.into());
        let source = first.get(id);
        let (file, _) = EditorFile::parse(
            source,
            lexer::lex(source).unwrap(),
            100_000,
            &mut Allocator::default(),
        )
        .unwrap();
        let offset = text.find("point.").unwrap() + 6;
        let work = WorkMeter::default();
        let query = file.member_query(source, offset, &work).unwrap().unwrap();
        let Binding::Direct(Receiver::Record(path), _) = query.receiver() else {
            panic!("expected record")
        };
        let mut second = SourceMap::new();
        let other = second.add("main.ox".into(), text.into());
        assert_eq!(id, other);
        assert!(file
            .member_query(second.get(other), offset, &work)
            .err()
            .is_some_and(|error| error.code == "E0500"));
        assert!(file
            .member_path(second.get(other), path, &work)
            .err()
            .is_some_and(|error| error.code == "E0500"));
        let (other_file, _) = EditorFile::parse(
            second.get(other),
            lexer::lex(second.get(other)).unwrap(),
            100_000,
            &mut Allocator::default(),
        )
        .unwrap();
        assert!(other_file
            .member_path(second.get(other), path, &work)
            .err()
            .is_some_and(|error| error.code == "E0500"));
        let mut names = file.member_path(source, path, &work).unwrap();
        assert_eq!(source.text_at(names.next().unwrap().unwrap()), "Point");
        assert!(names.next().unwrap().is_none());
    }
}
