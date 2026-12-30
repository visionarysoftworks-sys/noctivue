//! Recursive-descent grammar productions for the Noctivue parser.
//!
//! Implements the EBNF from SYNTAX.md §10.
//!
//! ## Three-rule parsing strategy (COMPILER_ARCHITECTURE.md §4)
//!
//! 1. **Reserved control-flow keyword** at head of statement → parse that construct.
//! 2. **Explicit declaration keyword** (`fn`, `struct`, `enum`, …) → parse directly.
//! 3. **Everything else** → bare `Identifier [(params)] [-> Type] :` → `BareDecl`.
//!
//! The parser NEVER peeks at identifier casing to make a decision.

use crate::ast::*;
use crate::diagnostics::{Diagnostic, DiagnosticSink, Span, Suggestion};
use crate::lexer::{Spanned, Token};
use std::collections::HashSet;

// ─────────────────────────────────────────────────────────────────────────────
// Parser state
// ─────────────────────────────────────────────────────────────────────────────

pub struct Parser<'a> {
    tokens: &'a [Spanned<Token>],
    pos: usize,
    pub sink: &'a mut DiagnosticSink,
    known_types: HashSet<String>,
    pending_gt_count: usize,
    ui_capture_expr_end: Option<usize>,
    /// Depth at which `ident: expr` single-argument call sugar is
    /// suspended because the enclosing expression is a control-flow header
    /// whose terminating `:` belongs to the statement/expression body.
    suppress_colon_call: usize,
    private_decl: bool,
    ui_provider_enabled: bool,
}

impl<'a> Parser<'a> {
    pub fn new(
        tokens: &'a [Spanned<Token>],
        sink: &'a mut DiagnosticSink,
        known_types: HashSet<String>,
    ) -> Self {
        Parser {
            tokens,
            pos: 0,
            sink,
            known_types,
            pending_gt_count: 0,
            ui_capture_expr_end: None,
            suppress_colon_call: 0,
            private_decl: false,
            ui_provider_enabled: false,
        }
    }

    /// Parse a control-flow header expression where a trailing `:` starts
    /// the construct body rather than single-argument call sugar.
    fn parse_header_expr(&mut self) -> Option<Expr> {
        self.suppress_colon_call += 1;
        let result = self.parse_expr();
        self.suppress_colon_call -= 1;
        result
    }

    // ── Token navigation ──────────────────────────────────────────────────

    fn peek(&self) -> &Token {
        if self.pending_gt_count > 0 {
            return &Token::Gt;
        }
        if self.ui_capture_expr_end == Some(self.pos) {
            return &Token::Eof;
        }
        self.tokens
            .get(self.pos)
            .map(|s| &s.node)
            .unwrap_or(&Token::Eof)
    }

    fn peek_spanned(&self) -> &Spanned<Token> {
        if self.pending_gt_count > 0 {
            static SYNTHETIC_GT: Spanned<Token> = Spanned {
                node: Token::Gt,
                span: Span { start: 0, end: 0 },
            };
            return &SYNTHETIC_GT;
        }
        static EOF: Spanned<Token> = Spanned {
            node: Token::Eof,
            span: Span { start: 0, end: 0 },
        };
        self.tokens.get(self.pos).unwrap_or(&EOF)
    }

    fn peek2(&self) -> &Token {
        if self
            .ui_capture_expr_end
            .is_some_and(|end| self.pos + 1 >= end)
        {
            return &Token::Eof;
        }
        self.tokens
            .get(self.pos + 1)
            .map(|s| &s.node)
            .unwrap_or(&Token::Eof)
    }

    fn peek3(&self) -> &Token {
        if self
            .ui_capture_expr_end
            .is_some_and(|end| self.pos + 2 >= end)
        {
            return &Token::Eof;
        }
        self.tokens
            .get(self.pos + 2)
            .map(|s| &s.node)
            .unwrap_or(&Token::Eof)
    }

    fn peek4(&self) -> &Token {
        if self
            .ui_capture_expr_end
            .is_some_and(|end| self.pos + 3 >= end)
        {
            return &Token::Eof;
        }
        self.tokens
            .get(self.pos + 3)
            .map(|s| &s.node)
            .unwrap_or(&Token::Eof)
    }

    fn peek5(&self) -> &Token {
        if self
            .ui_capture_expr_end
            .is_some_and(|end| self.pos + 4 >= end)
        {
            return &Token::Eof;
        }
        self.tokens
            .get(self.pos + 4)
            .map(|s| &s.node)
            .unwrap_or(&Token::Eof)
    }

    fn has_left_arrow_before_line_end(&self) -> bool {
        for i in self.pos..self.tokens.len() {
            match &self.tokens[i].node {
                Token::LeftArrow => return true,
                Token::Newline | Token::Indent | Token::Dedent | Token::Eof => return false,
                _ => {}
            }
        }
        false
    }

    fn has_eq_before_line_end(&self) -> bool {
        for i in self.pos..self.tokens.len() {
            match &self.tokens[i].node {
                Token::Eq => return true,
                Token::Newline | Token::Indent | Token::Dedent | Token::Eof => return false,
                _ => {}
            }
        }
        false
    }

    fn route_body_colon_ahead(&self) -> bool {
        let mut closers = Vec::new();
        let mut has_scrutinee = false;
        for token in self
            .tokens
            .iter()
            .skip(self.pos + 1)
            .map(|token| &token.node)
        {
            match token {
                Token::LParen => closers.push(Token::RParen),
                Token::LBracket => closers.push(Token::RBracket),
                Token::LBrace => closers.push(Token::RBrace),
                Token::RParen | Token::RBracket | Token::RBrace => {
                    if closers.pop().is_none() {
                        return false;
                    }
                }
                Token::Colon if closers.is_empty() => return has_scrutinee,
                Token::Newline | Token::Indent | Token::Dedent | Token::Eof
                    if closers.is_empty() =>
                {
                    return false;
                }
                Token::Comma | Token::Semi if closers.is_empty() => return false,
                _ => has_scrutinee = true,
            }
        }
        false
    }

    fn current_span(&self) -> Span {
        self.peek_spanned().span.clone()
    }

    fn advance(&mut self) -> &Spanned<Token> {
        if self.pending_gt_count > 0 {
            self.pending_gt_count -= 1;
            static SYNTHETIC_GT: Spanned<Token> = Spanned {
                node: Token::Gt,
                span: Span { start: 0, end: 0 },
            };
            return &SYNTHETIC_GT;
        }
        let s = self.tokens.get(self.pos).unwrap_or_else(|| {
            static EOF: Spanned<Token> = Spanned {
                node: Token::Eof,
                span: Span { start: 0, end: 0 },
            };
            &EOF
        });
        if self.pos < self.tokens.len() {
            self.pos += 1;
        }
        s
    }

    fn consume_generic_close(&mut self) -> Option<Span> {
        if self.pending_gt_count > 0 {
            let span = self.current_span();
            self.advance();
            return Some(span);
        }
        if *self.peek() == Token::Shr {
            let span = self.current_span();
            self.advance();
            self.pending_gt_count = 2;
            self.advance();
            return Some(span);
        }
        self.expect(&Token::Gt)
    }

    fn eat(&mut self, expected: &Token) -> bool {
        if self.peek() == expected {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: &Token) -> Option<Span> {
        if self.peek() == expected {
            let span = self.current_span();
            self.advance();
            Some(span)
        } else {
            let span = self.current_span();
            let mut diagnostic = Diagnostic::error(format!(
                "expected `{expected:?}`, found `{:?}`",
                self.peek()
            ))
            .with_span(span.clone(), "here")
            .with_code("E0100");
            let closing_delimiter = match expected {
                Token::RParen => Some((")", "Insert the missing closing `)` here.")),
                Token::RBracket => Some(("]", "Insert the missing closing `]` here.")),
                Token::RBrace => Some(("}", "Insert the missing closing `}` here.")),
                _ => None,
            };
            if let Some((replacement, message)) = closing_delimiter {
                diagnostic = diagnostic.with_suggestion(Suggestion {
                    message: message.to_string(),
                    replacement: replacement.to_string(),
                    span: Span {
                        start: span.start,
                        end: span.start,
                    },
                });
            }
            self.sink.emit(diagnostic);
            None
        }
    }

    /// Skip newlines (statement separators between items).
    fn skip_newlines(&mut self) {
        while matches!(self.peek(), Token::Newline) {
            self.advance();
        }
    }

    fn skip_newlines_and_semis(&mut self) {
        while matches!(self.peek(), Token::Newline | Token::Semi) {
            self.advance();
        }
    }

    /// Skip comment tokens and blank lines that may appear between items.
    fn skip_trivia(&mut self) {
        loop {
            match self.peek() {
                Token::Newline
                | Token::Semi
                | Token::LineComment(_)
                | Token::BlockComment(_)
                | Token::DocComment(_)
                | Token::ModDocComment(_)
                | Token::Dedent  // stray dedents from malformed blocks
                => { self.advance(); }
                _ => break,
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Top-level program
    // ─────────────────────────────────────────────────────────────────────────

    pub fn parse_program(&mut self) -> Program {
        let mut imports = Vec::new();
        let mut items = Vec::new();

        self.skip_trivia();

        // Collect import declarations first.
        while *self.peek() == Token::Import {
            if let Some(imp) = self.parse_import() {
                self.ui_provider_enabled |=
                    imp.path.len() == 1 && imp.path[0] == "@ui";
                imports.push(imp);
            }
            self.skip_trivia();
        }

        // Then top-level items.
        while *self.peek() != Token::Eof {
            self.skip_trivia();
            if *self.peek() == Token::Eof {
                break;
            }
            // Imports are accepted between declarations as well as in the
            // conventional header position. This matters when independent
            // module files are linked into one source-backed diagnostic unit.
            if *self.peek() == Token::Import {
                if let Some(imp) = self.parse_import() {
                    self.ui_provider_enabled |=
                        imp.path.len() == 1 && imp.path[0] == "@ui";
                    imports.push(imp);
                }
                self.skip_trivia();
                continue;
            }
            if let Some(item) = self.parse_top_decl() {
                items.push(item);
            } else {
                // Error recovery: skip one token and try again.
                self.advance();
            }
        }

        Program { imports, items }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Import declarations
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_import(&mut self) -> Option<ImportDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Import)?;

        let mut path = if *self.peek() == Token::At {
            self.advance();
            vec![format!("@{}", self.parse_ident()?)]
        } else {
            vec![self.parse_ident()?]
        };
        while *self.peek() == Token::ColonColon {
            self.advance();
            path.push(self.parse_ident()?);
        }

        let alias = if *self.peek() == Token::As {
            self.advance();
            Some(self.parse_ident()?)
        } else {
            None
        };

        // End at the last consumed token (the final path/alias
        // identifier). `current_span()` would name the *next*
        // unconsumed token (often a zero-width newline), which used
        // to produce empty or inverted import spans in E0101 labels.
        let end = if self.pos > 0 {
            self.tokens
                .get(self.pos - 1)
                .map(|s| s.span.end)
                .unwrap_or(start)
        } else {
            start
        };
        self.skip_newlines();
        Some(ImportDecl {
            path,
            alias,
            span: Span { start, end },
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Top-level declaration dispatch
    // ─────────────────────────────────────────────────────────────────────────

    fn mark_async_shift(item: &mut Item) -> bool {
        match item {
            Item::Function(function)
                if function.effect == FunctionEffect::Effectful
                    && function.extern_abi.is_none()
                    && !function.is_c_abi_export =>
            {
                function.is_async = true;
                true
            }
            Item::Export(inner) | Item::Public(inner) | Item::Private(inner) => {
                Self::mark_async_shift(inner)
            }
            _ => false,
        }
    }

    fn parse_top_decl(&mut self) -> Option<Item> {
        match self.peek() {
            Token::Hash => {
                self.advance();
                self.expect(&Token::LBracket)?;
                let attribute = self.parse_ident()?;
                let link_name = if attribute == "link" {
                    self.expect(&Token::LParen)?;
                    let name_key = self.parse_ident()?;
                    self.expect(&Token::Eq)?;
                    let name = match self.peek().clone() {
                        Token::StringLit(name) => {
                            self.advance();
                            name
                        }
                        _ => {
                            self.sink.emit(
                                Diagnostic::error("expected a string library name in `#[link]`")
                                    .with_span(self.current_span(), "expected string literal")
                                    .with_code("E0101"),
                            );
                            return None;
                        }
                    };
                    self.expect(&Token::RParen)?;
                    if name.is_empty()
                        || !name.bytes().all(|byte| {
                            byte.is_ascii_alphanumeric()
                                || matches!(byte, b'_' | b'.' | b'-' | b'+')
                        })
                    {
                        self.sink.emit(
                            Diagnostic::error(format!(
                                "native link library `{name}` must be a plain library name"
                            ))
                            .with_span(self.current_span(), "invalid library name")
                            .with_code("E0101"),
                        );
                        return None;
                    }
                    if name_key != "name" {
                        self.sink.emit(
                            Diagnostic::error("`#[link]` only supports the `name` argument")
                                .with_span(self.current_span(), "unsupported link argument")
                                .with_code("E0101"),
                        );
                        return None;
                    }
                    Some(name)
                } else {
                    self.expect(&Token::LParen)?;
                    let argument = self.parse_ident()?;
                    self.expect(&Token::RParen)?;
                    if attribute != "repr" || argument != "C" {
                        self.sink.emit(
                            Diagnostic::error(
                                "only `#[repr(C)]` and `#[link(name = \"...\")]` are supported",
                            )
                            .with_span(self.current_span(), "unsupported attribute")
                            .with_code("E0101"),
                        );
                        return None;
                    }
                    None
                };
                self.expect(&Token::RBracket)?;
                self.skip_newlines();
                let mut item = self.parse_top_decl()?;
                if let Some(link_name) = link_name {
                    if !mark_native_link(&mut item, link_name) {
                        self.sink.emit(
                            Diagnostic::error(
                                "`#[link(name = \"...\")]` can only be applied to an imported `extern \"C\" fn`",
                            )
                            .with_span(self.current_span(), "not an imported function")
                            .with_code("E0101"),
                        );
                        return None;
                    }
                } else if !mark_repr_c(&mut item) {
                    self.sink.emit(
                        Diagnostic::error("`#[repr(C)]` can only be applied to a struct")
                            .with_span(self.current_span(), "not a struct declaration")
                            .with_code("E0101"),
                    );
                    return None;
                }
                Some(item)
            }
            Token::Export => {
                let export_span = self.current_span();
                self.advance();
                // Check for `export *` (export all)
                if matches!(self.peek(), Token::Star) {
                    let star_span = self.current_span();
                    self.advance();
                    // Check for `except` clause
                    if matches!(self.peek(), Token::Ident(ref s) if s == "except") {
                        self.advance(); // consume 'except'
                        let mut excluded = Vec::new();
                        loop {
                            let ident = self.parse_ident()?;
                            excluded.push(ident);
                            if matches!(self.peek(), Token::Comma) {
                                self.advance();
                                continue;
                            }
                            break;
                        }
                        return Some(Item::ExportAllExcept(ExportAllExcept {
                            excluded,
                            span: export_span,
                        }));
                    }
                    return Some(Item::ExportAll(ExportAll { span: export_span }));
                }
                // Check for `export import ...` (re-export)
                if matches!(self.peek(), Token::Import) {
                    let import = self.parse_import()?;
                    return Some(Item::ReExport(import));
                }
                // `export extern "C" fn ...` — exported C ABI definition.
                if matches!(self.peek(), Token::Extern) {
                    let function = self.parse_extern_fn_decl_exported()?;
                    return Some(Item::Function(function));
                }
                let inner = self.parse_top_decl()?;
                Some(Item::Export(Box::new(inner)))
            }
            Token::Fn => Some(Item::Function(self.parse_fn_decl()?)),
            Token::Extern => Some(Item::Function(self.parse_extern_fn_decl()?)),
            Token::Task => Some(Item::Task(self.parse_task_decl()?)),
            Token::Derive => {
                if matches!(self.peek2(), Token::Ident(ref word) if word == "Serialize" || word == "Deserialize") {
                    Some(Item::Derive(self.parse_derive_decl()?))
                } else {
                    let item = Item::Function(self.parse_redesign_derive_decl()?);
                    Some(self.default_public(item))
                }
            }
            Token::Struct => Some(Item::Struct(self.parse_struct_decl()?)),
            Token::Enum => Some(Item::Enum(self.parse_enum_decl()?)),
            Token::Trait => Some(Item::Trait(self.parse_trait_decl()?)),
            Token::Impl => Some(Item::Impl(self.parse_impl_block()?)),
            Token::Const => {
                let item = Item::Const(self.parse_const_decl()?);
                Some(self.default_public(item))
            }
            Token::Static => {
                let item = Item::Static(self.parse_static_decl()?);
                Some(self.default_public(item))
            }
            Token::Mod => Some(Item::Mod(self.parse_mod_decl()?)),
            // Doc/mod-doc comments: attach to next item (skip for now).
            Token::DocComment(_) | Token::ModDocComment(_) => {
                self.advance();
                self.parse_top_decl()
            }
            // `async` is a modifier on an effectful `shift` declaration.
            Token::Async => {
                let span = self.current_span();
                self.advance();
                let mut item = self.parse_top_decl()?;
                if !Self::mark_async_shift(&mut item) {
                    self.sink.emit(
                        Diagnostic::error("`async` may only prefix a `shift` declaration")
                            .with_span(span, "invalid async declaration")
                            .with_code("E0100"),
                    );
                }
                Some(item)
            }
            Token::Managed => {
                // `managed` prefix for managed-mode declarations (UI-S0).
                // Skip and parse the following declaration.
                self.advance();
                self.parse_top_decl()
            }
            Token::Ident(_) => {
                if let Token::Ident(word) = self.peek().clone() {
                    match word.as_str() {
                        "private" => {
                            self.advance();
                            let was_private = self.private_decl;
                            self.private_decl = true;
                            let item = self.parse_top_decl();
                            self.private_decl = was_private;
                            item.map(|item| Item::Private(Box::new(item)))
                        }
                        "archetype" => {
                            let item = Item::Struct(self.parse_archetype_decl()?);
                            Some(self.default_public(item))
                        }
                        "state" => {
                            let item = Item::Enum(self.parse_state_decl()?);
                            Some(self.default_public(item))
                        }
                        "shift" => {
                            let item = Item::Function(self.parse_redesign_shift_decl()?);
                            Some(self.default_public(item))
                        }
                        "contract" => {
                            let item = Item::Trait(self.parse_contract_decl()?);
                            Some(self.default_public(item))
                        }
                        "extend" => {
                            let item = Item::Impl(self.parse_extend_decl()?);
                            Some(self.default_public(item))
                        }
                        "alias" => {
                            let item = Item::Alias(self.parse_alias_decl()?);
                            Some(self.default_public(item))
                        }
                        "ffi" => {
                            let item = Item::BareDecl(self.parse_ffi_as_bare_decl()?);
                            Some(self.default_public(item))
                        }
                        "model" if self.ui_provider_enabled => {
                            let item = Item::UiModel(self.parse_ui_model_decl()?);
                            Some(self.default_public(item))
                        }
                        "model" if self.looks_like_ui_decl("model") => {
                            self.parse_ui_decl_without_provider("model")
                        }
                        "pulse" if self.ui_provider_enabled => {
                            let item = Item::UiPulse(self.parse_ui_pulse_decl()?);
                            Some(self.default_public(item))
                        }
                        "pulse" if self.looks_like_ui_decl("pulse") => {
                            self.parse_ui_decl_without_provider("pulse")
                        }
                        "surface" if self.ui_provider_enabled => {
                            let item = Item::UiSurface(self.parse_ui_surface_decl()?);
                            Some(self.default_public(item))
                        }
                        "surface" if self.looks_like_ui_decl("surface") => {
                            self.parse_ui_decl_without_provider("surface")
                        }
                        "bind" if self.ui_provider_enabled => {
                            let item = Item::UiBind(self.parse_ui_bind_decl()?);
                            Some(self.default_public(item))
                        }
                        "bind" if self.looks_like_ui_decl("bind") => {
                            self.parse_ui_decl_without_provider("bind")
                        }
                        _ => self.parse_bare_decl_or_expr_item(),
                    }
                } else {
                    self.parse_bare_decl_or_expr_item()
                }
            }

            _ => {
                let span = self.current_span();
                self.sink.emit(
                    Diagnostic::error(format!("unexpected token `{:?}` at top level", self.peek()))
                        .with_span(span, "here")
                        .with_code("E0101"),
                );
                None
            }
        }
    }

    fn default_public(&self, item: Item) -> Item {
        if self.private_decl {
            item
        } else {
            Item::Public(Box::new(item))
        }
    }

    fn looks_like_ui_decl(&self, role: &str) -> bool {
        if !matches!(self.peek2(), Token::Ident(_)) {
            return false;
        }
        match role {
            "model" => *self.peek3() == Token::Colon,
            "surface" => matches!(self.peek3(), Token::Colon | Token::LParen),
            "pulse" | "bind" => *self.peek3() == Token::LParen,
            _ => false,
        }
    }

    fn parse_ui_decl_without_provider(&mut self, role: &str) -> Option<Item> {
        let provider_was_enabled = self.ui_provider_enabled;
        self.ui_provider_enabled = true;
        let item = match role {
            "model" => self
                .parse_ui_model_decl()
                .map(|declaration| Item::UiModel(declaration)),
            "pulse" => self
                .parse_ui_pulse_decl()
                .map(|declaration| Item::UiPulse(declaration)),
            "surface" => self
                .parse_ui_surface_decl()
                .map(|declaration| Item::UiSurface(declaration)),
            "bind" => self
                .parse_ui_bind_decl()
                .map(|declaration| Item::UiBind(declaration)),
            _ => None,
        };
        self.ui_provider_enabled = provider_was_enabled;
        item.map(|item| self.default_public(item))
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Bare declaration / expression-item disambiguation (Rule 3)
    // ─────────────────────────────────────────────────────────────────────────

    /// Parses a bare `Identifier [(params)] [-> Type] :` block into a `BareDecl`,
    /// or a standalone expression-statement if no colon-block follows.
    /// Also handles `managed` prefix for managed-mode declarations.
    fn parse_bare_decl_or_expr_item(&mut self) -> Option<Item> {
        let start = self.current_span().start;

        // Check for `managed` prefix
        let is_managed = if *self.peek() == Token::Managed {
            self.advance();
            true
        } else {
            false
        };

        let name = self.parse_ident()?;

        // Optional generic params: `<T, U>`
        // (skip for now — will re-add in a later pass)

        // Optional parameter list: `(params)`
        let params = if *self.peek() == Token::LParen {
            Some(self.parse_param_list()?)
        } else {
            None
        };

        // Optional return type: `-> Type`
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };

        // Must be followed by `:` for a declaration.
        if *self.peek() != Token::Colon {
            // Not a declaration — this was a bare expression statement at top level.
            // Reconstruct as an expression item (unusual at top level, but valid for
            // components in some positions). Error-recover.
            let span = Span {
                start,
                end: self.current_span().end,
            };
            self.sink.emit(
                Diagnostic::error(format!(
                    "expected `:` after `{name}` to begin a declaration block"
                ))
                .with_span(span, "here")
                .with_code("E0102"),
            );
            self.skip_to_next_top_level();
            return None;
        }

        let body = self.parse_colon_block()?;
        let end = body.span.end;

        Some(Item::BareDecl(BareDecl {
            name,
            params,
            return_ty,
            body,
            span: Span { start, end },
            is_managed,
        }))
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Explicit declaration parsers
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_archetype_decl(&mut self) -> Option<StructDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let mut fields = self.parse_field_block().unwrap_or_default();
        let body_is_empty = fields.is_empty();
        let repr_c = if fields
            .first()
            .is_some_and(|field| field.name == "layout")
        {
            let directive = fields.remove(0);
            if !matches!(
                &directive.ty,
                TypeExpr::Named(name, args, _) if name == "C" && args.is_empty()
            ) {
                self.sink.emit(
                    Diagnostic::error("archetype layout directive must be `layout: C`")
                        .with_span(directive.span, "unsupported layout")
                        .with_code("E0100"),
                );
                false
            } else {
                true
            }
        } else {
            false
        };
        if let Some(misplaced) = fields.iter().find(|field| {
            field.name == "layout"
                && matches!(
                    &field.ty,
                    TypeExpr::Named(name, args, _) if name == "C" && args.is_empty()
                )
        }) {
            self.sink.emit(
                Diagnostic::error("`layout: C` must be the first item in an archetype")
                    .with_span(misplaced.span.clone(), "move the layout directive before fields")
                    .with_code("E0100"),
            );
        }
        if body_is_empty {
            self.sink.emit(
                Diagnostic::error("an archetype body cannot be empty")
                    .with_span(
                        Span {
                            start,
                            end: self.current_span().start,
                        },
                        "empty archetype",
                    )
                    .with_code("E0100"),
            );
        }
        Some(StructDecl {
            name,
            generic_params,
            fields,
            repr_c,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_state_decl(&mut self) -> Option<EnumDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let variants = self.parse_enum_body().unwrap_or_default();
        Some(EnumDecl {
            name,
            generic_params,
            variants,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_redesign_derive_decl(&mut self) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Derive)?;
        self.parse_redesign_function_parts(start, FunctionEffect::Pure)
    }

    fn parse_redesign_shift_decl(&mut self) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.advance();
        self.parse_redesign_function_parts(start, FunctionEffect::Effectful)
    }

    fn parse_redesign_function_parts(
        &mut self,
        start: usize,
        effect: FunctionEffect,
    ) -> Option<FunctionDecl> {
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            vec![]
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let body = self.parse_function_body()?;
        Some(FunctionDecl {
            name,
            effect,
            is_async: false,
            generic_params,
            params,
            return_ty,
            body,
            span: Span {
                start,
                end: self.current_span().start,
            },
            extern_abi: None,
            link_name: None,
            is_c_abi_export: false,
            is_managed: false,
        })
    }

    fn parse_ui_model_decl(&mut self) -> Option<UiModelDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let body = self.parse_ui_model_body()?;
        Some(UiModelDecl {
            name,
            span: Span {
                start,
                end: body.span.end,
            },
            body,
        })
    }

    fn parse_ui_model_body(&mut self) -> Option<Block> {
        let colon = self.current_span();
        self.expect(&Token::Colon)?;
        match self.peek() {
            Token::Newline => {
                self.advance();
                let start = self.current_span().start;
                if !self.eat(&Token::Indent) {
                    return Some(Block {
                        stmts: Vec::new(),
                        span: Span { start, end: start },
                    });
                }
                let mut stmts = Vec::new();
                loop {
                    self.skip_newlines_and_semis();
                    if matches!(self.peek(), Token::Dedent | Token::Eof) {
                        break;
                    }
                    if let Some(field) = self.parse_ui_model_field() {
                        stmts.push(field);
                    } else {
                        while !matches!(self.peek(), Token::Newline | Token::Dedent | Token::Eof) {
                            self.advance();
                        }
                    }
                }
                let end = self.current_span().start;
                self.eat(&Token::Dedent);
                Some(Block {
                    stmts,
                    span: Span { start, end },
                })
            }
            Token::LBrace => {
                let start = self.current_span().start;
                self.advance();
                let mut stmts = Vec::new();
                loop {
                    self.skip_newlines_and_semis();
                    if matches!(self.peek(), Token::RBrace | Token::Eof) {
                        break;
                    }
                    if let Some(field) = self.parse_ui_model_field() {
                        stmts.push(field);
                    } else {
                        while !matches!(
                            self.peek(),
                            Token::Semi | Token::Newline | Token::RBrace | Token::Eof
                        ) {
                            self.advance();
                        }
                    }
                }
                let end = self.current_span().end;
                self.expect(&Token::RBrace);
                Some(Block {
                    stmts,
                    span: Span { start, end },
                })
            }
            _ => self.parse_ui_model_field().map(|field| Block {
                stmts: vec![field],
                span: Span {
                    start: colon.start,
                    end: self.current_span().start,
                },
            }),
        }
    }

    fn parse_ui_model_field(&mut self) -> Option<Stmt> {
        let start = self.current_span().start;
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        if self.has_left_arrow_before_line_end() {
            let ty = self.parse_type_expr()?;
            self.expect(&Token::LeftArrow)?;
            let value = self.parse_expr()?;
            Some(Stmt::UiField(UiModelField {
                name,
                ty,
                span: Span {
                    start,
                    end: self.current_span().start,
                },
                value,
            }))
        } else {
            let value = self.parse_expr()?;
            let end = value.span().end;
            Some(Stmt::Decl(DeclStmt {
                name,
                value,
                span: Span { start, end },
            }))
        }
    }

    fn parse_ui_pulse_decl(&mut self) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.advance();
        self.parse_redesign_function_parts(start, FunctionEffect::Pure)
    }

    fn parse_ui_surface_decl(&mut self) -> Option<UiSurfaceDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            Vec::new()
        };
        let body = self.parse_colon_block()?;
        Some(UiSurfaceDecl {
            name,
            params,
            span: Span {
                start,
                end: body.span.end,
            },
            body,
        })
    }

    fn parse_ui_bind_decl(&mut self) -> Option<UiBindDecl> {
        let start = self.current_span().start;
        self.advance();
        let target = self.parse_header_expr()?;
        if *self.peek() != Token::Colon {
            self.sink.emit(
                Diagnostic::error("expected `:` after UI bind target")
                    .with_span(self.current_span(), "expected bind body")
                    .with_code("E0102"),
            );
            return None;
        }
        let body = self.parse_colon_block()?;
        Some(UiBindDecl {
            target,
            span: Span {
                start,
                end: body.span.end,
            },
            body,
        })
    }

    fn parse_contract_decl(&mut self) -> Option<TraitDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let members = self.parse_trait_body().unwrap_or_default();
        Some(TraitDecl {
            name,
            generic_params,
            members,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_extend_decl(&mut self) -> Option<ImplBlock> {
        let start = self.current_span().start;
        self.advance();
        let ty = self.parse_type_expr()?;
        if matches!(self.peek(), Token::Ident(ref word) if word == "with") {
            self.advance();
        }
        let for_trait = self.parse_type_expr();
        self.expect(&Token::Colon)?;
        let methods = self.parse_impl_body(true).unwrap_or_default();
        Some(ImplBlock {
            ty,
            for_trait,
            methods,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_alias_decl(&mut self) -> Option<TypeAliasDecl> {
        let start = self.current_span().start;
        self.advance();
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let target = self.parse_type_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(TypeAliasDecl {
            name,
            generic_params,
            target,
            span: Span { start, end },
        })
    }

    fn parse_ffi_as_bare_decl(&mut self) -> Option<BareDecl> {
        let start = self.current_span().start;
        self.advance();
        self.expect(&Token::Colon)?;
        self.skip_newlines();
        let body_start = self.current_span().start;
        let mut stmts = Vec::new();

        if *self.peek() == Token::LBrace {
            self.advance();
            loop {
                self.skip_newlines_and_semis();
                if matches!(self.peek(), Token::RBrace | Token::Eof) {
                    break;
                }
                let Some(stmt) = self.parse_ffi_item() else {
                    break;
                };
                stmts.push(stmt);
            }
            self.expect(&Token::RBrace)?;
        } else {
            if *self.peek() != Token::Indent {
                return None;
            }
            self.advance();
            loop {
                self.skip_newlines();
                if matches!(self.peek(), Token::Dedent | Token::Eof) {
                    break;
                }
                let Some(stmt) = self.parse_ffi_item() else {
                    break;
                };
                stmts.push(stmt);
            }
            if *self.peek() == Token::Dedent {
                self.advance();
            }
        }

        let body = Block {
            stmts,
            span: Span {
                start: body_start,
                end: self.current_span().start,
            },
        };
        let body_span = body.span.clone();
        Some(BareDecl {
            name: "_ffi".to_string(),
            params: None,
            return_ty: None,
            body,
            span: Span {
                start,
                end: body_span.end,
            },
            is_managed: false,
        })
    }

    fn parse_ffi_item(&mut self) -> Option<Stmt> {
        if *self.peek() == Token::Derive {
            let mut function = self.parse_redesign_derive_decl()?;
            function.is_c_abi_export = true;
            self.skip_newlines();
            return Some(Stmt::Function(function));
        }
        if matches!(self.peek(), Token::Ident(word) if word == "shift") {
            let mut function = self.parse_redesign_shift_decl()?;
            function.is_c_abi_export = true;
            self.skip_newlines();
            return Some(Stmt::Function(function));
        }

        let start = self.current_span().start;
        let name = self.parse_ident()?;
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            Vec::new()
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        self.skip_newlines();
        Some(Stmt::Function(FunctionDecl {
            name,
            effect: FunctionEffect::Effectful,
            is_async: false,
            generic_params: Vec::new(),
            params,
            return_ty,
            body: FunctionBody::Block(Block {
                stmts: Vec::new(),
                span: Span {
                    start,
                    end: self.current_span().start,
                },
            }),
            span: Span {
                start,
                end: self.current_span().start,
            },
            extern_abi: Some("C".to_string()),
            link_name: None,
            is_c_abi_export: false,
            is_managed: false,
        }))
    }

    fn parse_fn_decl(&mut self) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Fn)?;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            vec![]
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let body = self.parse_function_body()?;
        let end = self.current_span().start;
        Some(FunctionDecl {
            name,
            effect: FunctionEffect::Unspecified,
            is_async: false,
            generic_params,
            params,
            return_ty,
            body,
            span: Span { start, end },
            extern_abi: None,
            link_name: None,
            is_c_abi_export: false,
            is_managed: false,
        })
    }

    fn parse_extern_fn_decl(&mut self) -> Option<FunctionDecl> {
        self.parse_extern_fn_decl_with(false)
    }

    /// Parse `export extern "C" fn ...` — the source order whose outer
    /// `export` marks the declaration as an exported C ABI definition.
    fn parse_extern_fn_decl_exported(&mut self) -> Option<FunctionDecl> {
        self.parse_extern_fn_decl_with(true)
    }

    fn parse_extern_fn_decl_with(&mut self, export_prefix: bool) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Extern)?;
        let abi = match self.peek() {
            Token::StringLit(abi) => {
                let abi = abi.clone();
                self.advance();
                abi
            }
            _ => {
                self.sink.emit(
                    Diagnostic::error("expected ABI string after `extern`")
                        .with_span(self.current_span(), "expected `\"C\"`")
                        .with_code("E0101"),
                );
                return None;
            }
        };
        if abi != "C" {
            self.sink.emit(
                Diagnostic::error(format!(
                    "unsupported foreign ABI `{abi}`; only `C` is supported"
                ))
                .with_span(self.current_span(), "unsupported ABI")
                .with_code("E0101"),
            );
            return None;
        }
        let is_c_abi_export = if matches!(self.peek(), Token::Export) {
            self.advance();
            true
        } else {
            export_prefix
        };
        self.expect(&Token::Fn)?;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            vec![]
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let body = if is_c_abi_export {
            if *self.peek() == Token::Colon {
                self.parse_function_body()?
            } else {
                let end = self.current_span().start;
                FunctionBody::Block(Block {
                    stmts: Vec::new(),
                    span: Span { start: end, end },
                })
            }
        } else {
            let end = self.current_span().start;
            FunctionBody::Block(Block {
                stmts: Vec::new(),
                span: Span { start: end, end },
            })
        };
        let end = self.current_span().start;
        Some(FunctionDecl {
            name,
            effect: FunctionEffect::Effectful,
            is_async: false,
            generic_params,
            params,
            return_ty,
            body,
            span: Span { start, end },
            extern_abi: (!is_c_abi_export).then_some(abi),
            link_name: None,
            is_c_abi_export,
            is_managed: false,
        })
    }

    fn parse_struct_decl(&mut self) -> Option<StructDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Struct)?;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let fields = self.parse_field_block()?;
        let end = self.current_span().start;
        Some(StructDecl {
            name,
            generic_params,
            fields,
            repr_c: false,
            span: Span { start, end },
        })
    }

    fn parse_enum_decl(&mut self) -> Option<EnumDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Enum)?;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let variants = self.parse_enum_body()?;
        let end = self.current_span().start;
        Some(EnumDecl {
            name,
            generic_params,
            variants,
            span: Span { start, end },
        })
    }

    fn parse_trait_decl(&mut self) -> Option<TraitDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Trait)?;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        self.expect(&Token::Colon)?;
        let members = self.parse_trait_body()?;
        let end = self.current_span().start;
        Some(TraitDecl {
            name,
            generic_params,
            members,
            span: Span { start, end },
        })
    }

    fn parse_impl_block(&mut self) -> Option<ImplBlock> {
        let start = self.current_span().start;
        self.expect(&Token::Impl)?;
        let ty = self.parse_type_expr()?;
        let for_trait = if *self.peek() == Token::For {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        // Swap: in `impl Trait for Type`, ty is trait and for_trait is the implementing type.
        let (impl_ty, trait_ty) = if for_trait.is_some() {
            (for_trait.unwrap(), Some(ty))
        } else {
            (ty, None)
        };
        self.expect(&Token::Colon)?;
        let methods = self.parse_impl_body(false)?;
        let end = self.current_span().start;
        Some(ImplBlock {
            ty: impl_ty,
            for_trait: trait_ty,
            methods,
            span: Span { start, end },
        })
    }

    fn parse_const_decl(&mut self) -> Option<ConstDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Const)?;
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        let ty = if self.has_left_arrow_before_line_end() || self.has_eq_before_line_end() {
            let ty = self.parse_type_expr()?;
            if self.eat(&Token::LeftArrow) || self.eat(&Token::Eq) {
                Some(ty)
            } else {
                self.expect(&Token::LeftArrow)?;
                Some(ty)
            }
        } else {
            None
        };
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(ConstDecl {
            name,
            ty,
            value,
            span: Span { start, end },
        })
    }

    fn parse_static_decl(&mut self) -> Option<StaticDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Static)?;
        let mutable = if matches!(self.peek(), Token::Ident(name) if name == "mut") {
            self.advance();
            true
        } else {
            false
        };
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        let ty = self.parse_type_expr()?;
        if *self.peek() == Token::LeftArrow {
            self.advance();
        } else {
            self.expect(&Token::Eq)?;
        }
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(StaticDecl {
            name,
            ty,
            value,
            mutable,
            span: Span { start, end },
        })
    }

    fn parse_mod_decl(&mut self) -> Option<ModDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Mod)?;
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        let items = self.parse_colon_block()?.stmts;
        let end = self.current_span().start;
        Some(ModDecl {
            name,
            items,
            span: Span { start, end },
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Blocks
    // ─────────────────────────────────────────────────────────────────────────

    /// Parse a `:` followed by either an indented block, a braced block, or an
    /// inline single-statement block.
    fn parse_colon_block(&mut self) -> Option<Block> {
        let colon_span = self.current_span();
        self.expect(&Token::Colon)?;

        match self.peek() {
            // Braced block: `: { ... }`
            Token::LBrace => {
                let start = self.current_span().start;
                self.advance(); // `{`
                let stmts = self.parse_stmt_list_braced();
                let end = self.current_span().end;
                self.expect(&Token::RBrace);
                Some(Block {
                    stmts,
                    span: Span { start, end },
                })
            }
            // Newline → INDENT block
            Token::Newline => {
                self.advance(); // consume newline
                self.parse_indented_block()
            }
            // Inline single statement (compact form): `: expr` or `: stmt`
            _ => {
                let start = colon_span.start;
                let stmts = self.parse_inline_stmt_list();
                let end = self.current_span().start;
                Some(Block {
                    stmts,
                    span: Span { start, end },
                })
            }
        }
    }

    /// Parse `INDENT { stmt } DEDENT`.
    fn parse_indented_block(&mut self) -> Option<Block> {
        let start = self.current_span().start;
        if *self.peek() != Token::Indent {
            // Empty body — valid (e.g. empty struct, Phase 0 decision: → struct).
            return Some(Block {
                stmts: vec![],
                span: Span { start, end: start },
            });
        }
        self.advance(); // INDENT
        let stmts = self.parse_stmt_list_indented();
        let end = self.current_span().start;
        // Consume DEDENT if present.
        if *self.peek() == Token::Dedent {
            self.advance();
        }
        Some(Block {
            stmts,
            span: Span { start, end },
        })
    }

    fn parse_stmt_list_indented(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines_and_semis();
            match self.peek() {
                Token::Dedent | Token::Eof => break,
                _ => {
                    if let Some(s) = self.parse_stmt() {
                        stmts.push(s);
                    } else {
                        // Error recovery: skip to next newline.
                        while !matches!(self.peek(), Token::Newline | Token::Dedent | Token::Eof) {
                            self.advance();
                        }
                    }
                }
            }
        }
        stmts
    }

    fn parse_stmt_list_braced(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines_and_semis();
            match self.peek() {
                Token::RBrace | Token::Eof => break,
                _ => {
                    if let Some(s) = self.parse_stmt() {
                        stmts.push(s);
                    } else {
                        while !matches!(
                            self.peek(),
                            Token::Semi | Token::Newline | Token::RBrace | Token::Eof
                        ) {
                            self.advance();
                        }
                    }
                }
            }
        }
        stmts
    }

    /// Parse a semicolon-separated inline list of statements on one line.
    fn parse_inline_stmt_list(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        loop {
            self.skip_newlines_and_semis();
            match self.peek() {
                Token::Newline | Token::Eof | Token::Dedent => break,
                Token::Semi => {
                    self.advance();
                }
                _ => {
                    if let Some(s) = self.parse_stmt() {
                        stmts.push(s);
                    } else {
                        break;
                    }
                    if *self.peek() == Token::Semi {
                        self.advance();
                    } else {
                        break;
                    }
                }
            }
        }
        stmts
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Struct field block
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_field_block(&mut self) -> Option<Vec<FieldDecl>> {
        match self.peek() {
            Token::LBrace => {
                self.advance();
                let fields = self.parse_field_list(true);
                self.expect(&Token::RBrace);
                Some(fields)
            }
            Token::Newline => {
                self.advance();
                if *self.peek() == Token::Indent {
                    self.advance(); // INDENT
                    let fields = self.parse_field_list(false);
                    if *self.peek() == Token::Dedent {
                        self.advance();
                    }
                    Some(fields)
                } else {
                    Some(vec![])
                }
            }
            _ => Some(vec![]),
        }
    }

    fn parse_field_list(&mut self, braced: bool) -> Vec<FieldDecl> {
        let mut fields = Vec::new();
        loop {
            self.skip_newlines_and_semis();
            let end_tok = if braced { Token::RBrace } else { Token::Dedent };
            if *self.peek() == end_tok || *self.peek() == Token::Eof {
                break;
            }
            if let Token::Ident(_) = self.peek() {
                let start = self.current_span().start;
                let name = match self.parse_ident() {
                    Some(n) => n,
                    None => break,
                };
                if self.expect(&Token::Colon).is_none() {
                    break;
                }
                let ty = match self.parse_type_expr() {
                    Some(t) => t,
                    None => break,
                };
                let end = self.current_span().start;
                self.skip_newlines();
                fields.push(FieldDecl {
                    name,
                    ty,
                    span: Span { start, end },
                });
            } else {
                break;
            }
        }
        fields
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Enum body
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_enum_body(&mut self) -> Option<Vec<EnumVariant>> {
        let mut variants = Vec::new();
        match self.peek() {
            Token::Newline => {
                self.advance();
                if *self.peek() != Token::Indent {
                    return Some(variants);
                }
                self.advance(); // INDENT
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::Dedent | Token::Eof) {
                        break;
                    }
                    if let Some(v) = self.parse_enum_variant() {
                        variants.push(v);
                    } else {
                        break;
                    }
                }
                if *self.peek() == Token::Dedent {
                    self.advance();
                }
            }
            Token::LBrace => {
                self.advance();
                loop {
                    self.skip_newlines_and_semis();
                    if matches!(self.peek(), Token::RBrace | Token::Eof) {
                        break;
                    }
                    if let Some(v) = self.parse_enum_variant() {
                        variants.push(v);
                    } else {
                        break;
                    }
                }
                self.expect(&Token::RBrace);
            }
            _ => {}
        }
        Some(variants)
    }

    fn parse_enum_variant(&mut self) -> Option<EnumVariant> {
        let start = self.current_span().start;
        let name = self.parse_ident()?;
        let (fields, field_names) = if *self.peek() == Token::LParen {
            self.advance();
            let mut types = Vec::new();
            let mut field_names = Vec::new();
            loop {
                self.skip_newlines();
                if matches!(self.peek(), Token::RParen | Token::Eof) {
                    break;
                }
                let field_name = if matches!(self.peek(), Token::Ident(_))
                    && *self.peek2() == Token::Colon
                {
                    let name = self.parse_ident()?;
                    self.advance();
                    Some(name)
                } else {
                    None
                };
                if let Some(ty) = self.parse_type_expr() {
                    types.push(ty);
                    field_names.push(field_name);
                }
                if !self.eat(&Token::Comma) {
                    break;
                }
            }
            self.expect(&Token::RParen);
            (types, field_names)
        } else {
            (vec![], vec![])
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(EnumVariant {
            name,
            fields,
            field_names,
            span: Span { start, end },
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Trait body
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_trait_body(&mut self) -> Option<Vec<FunctionSig>> {
        let mut members = Vec::new();
        match self.peek() {
            Token::Newline => {
                self.advance();
                if *self.peek() != Token::Indent {
                    return Some(members);
                }
                self.advance();
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::Dedent | Token::Eof) {
                        break;
                    }
                    if let Some(sig) = self.parse_fn_sig() {
                        members.push(sig);
                    } else {
                        break;
                    }
                }
                if *self.peek() == Token::Dedent {
                    self.advance();
                }
            }
            Token::LBrace => {
                self.advance();
                loop {
                    self.skip_newlines_and_semis();
                    if matches!(self.peek(), Token::RBrace | Token::Eof) {
                        break;
                    }
                    if let Some(signature) = self.parse_fn_sig() {
                        members.push(signature);
                    } else {
                        break;
                    }
                }
                self.expect(&Token::RBrace);
            }
            _ => {}
        }
        Some(members)
    }

    fn parse_fn_sig(&mut self) -> Option<FunctionSig> {
        let start = self.current_span().start;
        let has_fn = self.eat(&Token::Fn);
        let _ = has_fn;
        let name = self.parse_ident()?;
        let generic_params = self.parse_generic_params_opt();
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            vec![]
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(FunctionSig {
            name,
            generic_params,
            params,
            return_ty,
            span: Span { start, end },
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Impl body
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_impl_body(&mut self, redesigned: bool) -> Option<Vec<FunctionDecl>> {
        let mut methods = Vec::new();
        match self.peek() {
            Token::Newline => {
                self.advance();
                if *self.peek() != Token::Indent {
                    return Some(methods);
                }
                self.advance();
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::Dedent | Token::Eof) {
                        break;
                    }
                    // Skip doc comments
                    if matches!(self.peek(), Token::DocComment(_)) {
                        self.advance();
                        continue;
                    }
                    let method = if redesigned {
                        self.parse_redesign_method_decl()
                    } else {
                        self.parse_fn_decl()
                    };
                    if let Some(f) = method {
                        methods.push(f);
                    } else {
                        break;
                    }
                }
                if *self.peek() == Token::Dedent {
                    self.advance();
                }
            }
            Token::LBrace => {
                self.advance();
                loop {
                    self.skip_newlines_and_semis();
                    if matches!(self.peek(), Token::RBrace | Token::Eof) {
                        break;
                    }
                    let method = if redesigned {
                        self.parse_redesign_method_decl()
                    } else {
                        self.parse_fn_decl()
                    };
                    if let Some(method) = method {
                        methods.push(method);
                    } else {
                        break;
                    }
                }
                self.expect(&Token::RBrace);
            }
            _ => {}
        }
        Some(methods)
    }

    fn parse_redesign_method_decl(&mut self) -> Option<FunctionDecl> {
        let start = self.current_span().start;
        self.parse_redesign_function_parts(start, FunctionEffect::Unspecified)
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Function body
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_function_body(&mut self) -> Option<FunctionBody> {
        let colon_span = self.current_span();
        self.expect(&Token::Colon)?;

        match self.peek() {
            // Braced body
            Token::LBrace => {
                let start = self.current_span().start;
                self.advance();
                let stmts = self.parse_stmt_list_braced();
                let end = self.current_span().end;
                self.expect(&Token::RBrace);
                Some(FunctionBody::Block(Block {
                    stmts,
                    span: Span { start, end },
                }))
            }
            // Newline → indented block
            Token::Newline => {
                self.advance();
                let block = self.parse_indented_block()?;
                Some(FunctionBody::Block(block))
            }
            // Single-statement body on same line (can be an expr or a control-flow stmt)
            _ => {
                let start = self.current_span().start;
                let mut stmts = self.parse_inline_stmt_list();
                let end = self.current_span().start;
                let _ = colon_span;
                if stmts.len() == 1 {
                    if let Stmt::Expr(_) = &stmts[0] {
                        if let Stmt::Expr(e) = stmts.remove(0) {
                            return Some(FunctionBody::Expr(e));
                        }
                    }
                }
                Some(FunctionBody::Block(Block {
                    stmts,
                    span: Span { start, end },
                }))
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Parameter lists
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_param_list(&mut self) -> Option<Vec<Param>> {
        self.expect(&Token::LParen)?;
        let mut params = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::RParen | Token::Eof) {
                break;
            }
            if let Some(p) = self.parse_param() {
                params.push(p);
            } else {
                break;
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RParen)?;
        Some(params)
    }

    fn parse_param(&mut self) -> Option<Param> {
        let start = self.current_span().start;
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        let ty = self.parse_type_expr()?;
        let default = if *self.peek() == Token::LeftArrow || *self.peek() == Token::Eq {
            self.advance();
            Some(self.parse_expr()?)
        } else {
            None
        };
        let end = self.current_span().start;
        Some(Param {
            name,
            ty,
            default,
            span: Span { start, end },
        })
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Generic parameters
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_generic_params_opt(&mut self) -> Vec<GenericParam> {
        if !matches!(self.peek(), Token::Lt | Token::LBracket) {
            return vec![];
        }
        let closing = if *self.peek() == Token::Lt {
            self.advance();
            Token::Gt
        } else {
            self.advance();
            Token::RBracket
        };
        let mut params = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::Gt | Token::Shr | Token::RBracket | Token::Eof) {
                break;
            }
            let start = self.current_span().start;
            let name = match self.parse_ident() {
                Some(n) => n,
                None => break,
            };
            let bounds = if *self.peek() == Token::Colon {
                self.advance();
                let mut bs = vec![];
                loop {
                    match self.parse_ident() {
                        Some(b) => bs.push(b),
                        None => break,
                    }
                    if *self.peek() == Token::Plus {
                        self.advance();
                    } else {
                        break;
                    }
                }
                bs
            } else {
                vec![]
            };
            let end = self.current_span().start;
            params.push(GenericParam {
                name,
                bounds,
                span: Span { start, end },
            });
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        if closing == Token::Gt {
            self.consume_generic_close();
        } else {
            self.expect(&Token::RBracket);
        }
        params
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Statements
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_stmt(&mut self) -> Option<Stmt> {
        self.skip_newlines_and_semis();
        match self.peek() {
            Token::Let => self.parse_let_stmt().map(Stmt::Let),
            Token::Var => self.parse_var_stmt().map(Stmt::Var),
            Token::Return => self.parse_return_stmt().map(Stmt::Return),
            Token::Break => self.parse_break_stmt().map(Stmt::Break),
            Token::Continue => {
                let span = self.current_span();
                self.advance();
                self.skip_newlines();
                Some(Stmt::Continue(span))
            }
            Token::Defer => {
                let start = self.current_span().start;
                self.advance();
                let value = self.parse_expr()?;
                let end = self.current_span().start;
                self.skip_newlines();
                Some(Stmt::Defer(DeferStmt {
                    value,
                    span: Span { start, end },
                }))
            }
            Token::If => self.parse_if_stmt().map(Stmt::If),
            Token::While => self.parse_while_stmt().map(Stmt::While),
            Token::Loop => self.parse_loop_stmt().map(Stmt::Loop),
            Token::For => self.parse_for_stmt(),
            Token::Match => self.parse_match_stmt().map(Stmt::Match),
            Token::Unsafe => {
                self.advance();
                self.parse_colon_block().map(Stmt::Unsafe)
            }
            Token::Fn => self.parse_fn_decl().map(|f| Stmt::Function(f)),
            Token::Task => self.parse_task_decl().map(|t| Stmt::Task(t)),
            // ADR-018 allows exactly one derive form (top level only):
            // a `derive` inside a block is a loud error, not an expr.
            Token::Derive => {
                let span = self.current_span();
                self.sink.emit(
                    Diagnostic::error("`derive` is only allowed at the top level of a file")
                        .with_span(span, "here")
                        .with_code("E0100"),
                );
                None
            }
            Token::Struct => self.parse_struct_decl().map(|s| Stmt::Struct(s)),
            Token::DocComment(_) | Token::LineComment(_) | Token::BlockComment(_) => {
                self.advance();
                self.parse_stmt()
            }
            Token::Ident(s) if s == "state" => self.parse_state_stmt().map(Stmt::State),
            Token::Ident(s) if s == "task_group" => {
                self.advance();
                self.parse_colon_block().map(Stmt::TaskGroup)
            }
            Token::Ident(s) if s == "on" && self.ui_provider_enabled => {
                self.parse_ui_event_handler().map(Stmt::UiEvent)
            }
            Token::Ident(s) if s == "route" => self
                .parse_expr_or_assign_stmt(),
            Token::Ident(_) => {
                if *self.peek2() == Token::LParen {
                    self.parse_ident_paren_stmt()
                } else if *self.peek2() == Token::Colon {
                    if self.is_bare_decl_ahead_no_parens() {
                        self.parse_bare_decl_stmt()
                    } else if self.is_field_decl_ahead() {
                        self.parse_bare_field_stmt()
                    } else {
                        self.parse_expr_or_assign_stmt()
                    }
                } else {
                    self.parse_expr_or_assign_stmt()
                }
            }
            _ => self.parse_expr_or_assign_stmt(),
        }
    }

    fn parse_ui_event_handler(&mut self) -> Option<UiEventHandler> {
        let start = self.current_span().start;
        self.advance();
        let event = self.parse_ident()?;
        if !matches!(
            event.as_str(),
            "tap" | "change" | "submit" | "focus_change" | "pointer_move"
        ) {
            self.sink.emit(
                Diagnostic::error(format!("unsupported UI event `{event}`"))
                    .with_span(
                        Span {
                            start,
                            end: self.current_span().start,
                        },
                        "not registered by the UI provider",
                    )
                    .with_code("E0101"),
            );
            return None;
        }
        self.expect(&Token::LBracket)?;
        let mut captures = Vec::new();
        let mut copy_captures = Vec::new();
        while *self.peek() != Token::RBracket && *self.peek() != Token::Eof {
            if self.eat(&Token::Comma) {
                continue;
            }
            if matches!(self.peek(), Token::Ident(word) if word == "copy")
                && !matches!(self.peek2(), Token::Comma | Token::RBracket)
            {
                if let Some(capture) = self.parse_ui_copy_capture() {
                    copy_captures.push(capture);
                } else {
                    return None;
                }
                if !self.eat(&Token::Comma) {
                    break;
                }
                continue;
            }
            let capture_start = self.current_span().start;
            let mode = if self.eat(&Token::Amp) {
                if matches!(self.peek(), Token::Ident(word) if word == "mut") {
                    self.advance();
                    CaptureMode::Mutable
                } else {
                    CaptureMode::Shared
                }
            } else {
                CaptureMode::Value
            };
            let name = self.parse_ident()?;
            captures.push(Capture {
                name,
                mode,
                span: Span {
                    start: capture_start,
                    end: self.current_span().start,
                },
            });
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RBracket)?;
        self.expect(&Token::LParen)?;
        let mut params = Vec::new();
        while *self.peek() != Token::RParen && *self.peek() != Token::Eof {
            let param_start = self.current_span().start;
            let name = self.parse_ident()?;
            let ty = if self.eat(&Token::Colon) {
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            params.push(UiEventParam {
                name,
                ty,
                span: Span {
                    start: param_start,
                    end: self.current_span().start,
                },
            });
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RParen)?;
        let body = self.parse_colon_block()?;
        Some(UiEventHandler {
            event,
            captures,
            copy_captures,
            params,
            span: Span {
                start,
                end: body.span.end,
            },
            body,
        })
    }

    fn parse_ui_copy_capture(&mut self) -> Option<UiCopyCapture> {
        let start = self.current_span().start;
        self.advance();

        let token_slice = self.tokens;
        let expression_start = self.pos;
        let mut depth = 0usize;
        let delimiter = (expression_start..token_slice.len()).find(|&index| {
            match &token_slice[index].node {
                Token::LParen | Token::LBracket | Token::LBrace => depth += 1,
                Token::RParen | Token::RBrace => depth = depth.saturating_sub(1),
                Token::RBracket if depth == 0 => return true,
                Token::RBracket => depth = depth.saturating_sub(1),
                Token::As if depth == 0 => return true,
                _ => {}
            }
            false
        });
        let Some(delimiter) = delimiter else {
            self.sink.emit(
                Diagnostic::error("expected `as name` after UI copy capture")
                    .with_span(self.current_span(), "copy capture needs a local name")
                    .with_code("E0102"),
            );
            return None;
        };
        if !matches!(&token_slice[delimiter].node, Token::As) {
            self.sink.emit(
                Diagnostic::error("expected `as name` after UI copy capture")
                    .with_span(token_slice[delimiter].span.clone(), "expected `as`")
                    .with_code("E0102"),
            );
            return None;
        }

        self.ui_capture_expr_end = Some(delimiter);
        let expression = self.parse_expr();
        let consumed = self.pos;
        self.ui_capture_expr_end = None;
        self.pos = delimiter;
        let expression = expression?;
        if consumed != delimiter {
            self.sink.emit(
                Diagnostic::error("unexpected token in UI copy capture expression")
                    .with_span(self.current_span(), "expected `as name`")
                    .with_code("E0102"),
            );
            return None;
        }

        self.expect(&Token::As)?;
        let name = self.parse_ident()?;
        Some(UiCopyCapture {
            expression,
            name,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_ident_paren_stmt(&mut self) -> Option<Stmt> {
        let start = self.current_span().start;
        let is_ui_component = matches!(
            self.peek(),
            Token::Ident(name) if self.ui_provider_enabled && Self::is_ui_component_form(name)
        );

        // Scan forward past balanced parens to see what follows.
        let mut j = self.pos + 1;
        let mut depth = 0u32;
        let mut empty_parens = false;
        let mut looks_like_params = false;
        while j < self.tokens.len() {
            match &self.tokens[j].node {
                Token::LParen => depth += 1,
                Token::RParen => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                Token::Colon if depth == 0 => {
                    let first = self.tokens.get(self.pos + 2).map(|s| &s.node);
                    let second = self.tokens.get(self.pos + 3).map(|s| &s.node);
                    empty_parens = j == self.pos + 2;
                    looks_like_params = matches!(first, Some(Token::Ident(_)))
                        && matches!(second, Some(Token::Colon));
                    break;
                }
                Token::Newline | Token::Semi | Token::Dedent | Token::Eof if depth == 0 => break,
                _ => {}
            }
            j += 1;
        }

        if (empty_parens || looks_like_params) && !is_ui_component {
            let name = self.parse_ident()?;
            let generic_params = Vec::new();
            let params = if *self.peek() == Token::LParen {
                self.parse_param_list()?
            } else {
                Vec::new()
            };
            let return_ty = if *self.peek() == Token::Arrow {
                self.advance();
                Some(self.parse_type_expr()?)
            } else {
                None
            };
            let body = self.parse_colon_block()?;
            let end = body.span.end;
            let func = FunctionDecl {
                name,
                effect: FunctionEffect::Unspecified,
                is_async: false,
                generic_params,
                params,
                return_ty,
                body: FunctionBody::Block(body),
                span: Span { start, end },
                extern_abi: None,
                link_name: None,
                is_c_abi_export: false,
                is_managed: false,
            };
            return Some(Stmt::Function(func));
        }

        self.parse_expr_or_assign_stmt()
    }

    fn is_ui_component_form(name: &str) -> bool {
        matches!(
            name,
            "column"
                | "row"
                | "grid"
                | "stack"
                | "scroll"
                | "lazy_column"
                | "card"
                | "spacer"
                | "positioned"
                | "canvas"
                | "text"
                | "heading"
                | "paragraph"
                | "icon"
                | "image"
                | "divider"
                | "progress"
                | "button"
                | "text_field"
                | "text_area"
                | "check_box"
                | "radio_button"
                | "switch"
                | "slider"
                | "select"
                | "dialog"
        )
    }

    /// Returns true if the next tokens look like `Ident : TypeStart`
    /// where TypeStart is a known type name, a tuple type `(`, or a
    /// collection type `[T]` whose first inner token is a type-like ident
    /// or nested paren. Call expressions and literals are excluded.
    fn is_field_decl_ahead(&self) -> bool {
        if !matches!(self.peek(), Token::Ident(_)) {
            return false;
        }
        if *self.peek2() != Token::Colon {
            return false;
        }
        match self.peek3() {
            Token::Ident(ref name) if self.known_types.contains(name.as_str()) => {
                !matches!(
                    self.peek4(),
                    Token::Dot
                        | Token::LParen
                        | Token::Plus
                        | Token::Minus
                        | Token::Star
                        | Token::Slash
                        | Token::Percent
                        | Token::EqEq
                        | Token::BangEq
                        | Token::Gt
                        | Token::LtEq
                        | Token::GtEq
                )
            }
            Token::LParen => true,
            Token::LBracket => match self.peek4() {
                Token::Ident(_) | Token::LParen => true,
                // Nested collection type (`headers: [[String]]`): only
                // when a known type name follows the inner `[`, so a
                // `matrix: [[1, 2]]` list VALUE still parses as a Decl
                // statement instead of a mistyped field.
                Token::LBracket => match self.peek5() {
                    Token::Ident(ref name) => self.known_types.contains(name.as_str()),
                    Token::LParen => true,
                    _ => false,
                },
                _ => false,
            },
            _ => false,
        }
    }

    /// Returns true if the next tokens look like a bare declaration without
    /// preceding parens: `identifier: block`. This is only checked when the
    /// identifier is directly followed by `:` (no `(` in between).
    fn is_bare_decl_ahead_no_parens(&self) -> bool {
        if !matches!(self.peek(), Token::Ident(_)) {
            return false;
        }
        if *self.peek2() != Token::Colon {
            return false;
        }
        let next = self.peek3();
        matches!(
            next,
            Token::Newline | Token::Indent | Token::LBrace | Token::Dedent | Token::Eof
        )
    }

    fn parse_bare_field_stmt(&mut self) -> Option<Stmt> {
        let start = self.current_span().start;
        let name = self.parse_ident()?;
        self.expect(&Token::Colon)?;
        let ty = self.parse_type_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(Stmt::BareField(FieldDecl {
            name,
            ty,
            span: Span { start, end },
        }))
    }

    fn parse_bare_decl_stmt(&mut self) -> Option<Stmt> {
        let start = self.current_span().start;
        let name = self.parse_ident()?;
        let generic_params = Vec::new();
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            Vec::new()
        };
        let return_ty = if *self.peek() == Token::Arrow {
            self.advance();
            Some(self.parse_type_expr()?)
        } else {
            None
        };
        let body = self.parse_colon_block()?;
        let end = body.span.end;
        let func = FunctionDecl {
            name,
            effect: FunctionEffect::Unspecified,
            is_async: false,
            generic_params,
            params,
            return_ty,
            body: FunctionBody::Block(body),
            span: Span { start, end },
            extern_abi: None,
            link_name: None,
            is_c_abi_export: false,
            is_managed: false,
        };
        Some(Stmt::Function(func))
    }

    /// Parse a task declaration `task name[(params)]: block` into a
    /// `TaskDecl`. Explicit form only (see `ast::TaskDecl`): no
    /// classification, no return-type annotation (calls yield opaque
    /// join handles), always a block body.
    fn parse_task_decl(&mut self) -> Option<TaskDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Task)?;
        let name = self.parse_ident()?;
        let params = if *self.peek() == Token::LParen {
            self.parse_param_list()?
        } else {
            Vec::new()
        };
        let body = self.parse_colon_block()?;
        let end = body.span.end;
        Some(TaskDecl {
            name,
            params,
            body,
            span: Span { start, end },
        })
    }

    /// Parse a derive declaration `derive Serialize for User:` into a
    /// `DeriveDecl` (Phase 5/M4, ADR-018). The trailing block is part
    /// of the form but must be empty — anything inside is a loud
    /// error, not silently ignored settings.
    fn parse_derive_decl(&mut self) -> Option<DeriveDecl> {
        let start = self.current_span().start;
        self.expect(&Token::Derive)?;
        let trait_name = self.parse_ident()?;
        self.expect(&Token::For)?;
        let target = self.parse_ident()?;
        let body = self.parse_colon_block()?;
        let end = body.span.end;
        if !body.stmts.is_empty() {
            let span = body.span.clone();
            self.sink.emit(
                Diagnostic::error(
                    "`derive` blocks take no body: write `derive Serialize for Type:` with an empty block",
                )
                .with_span(span, "here")
                .with_code("E0100"),
            );
            return None;
        }
        Some(DeriveDecl {
            trait_name,
            target,
            span: Span { start, end },
        })
    }

    fn parse_let_stmt(&mut self) -> Option<LetStmt> {
        let start = self.current_span().start;
        self.expect(&Token::Let)?;
        let name = self.parse_ident()?;
        let ty = if *self.peek() == Token::Colon {
            self.advance();
            if self.has_left_arrow_before_line_end() || self.has_eq_before_line_end() {
                Some(self.parse_type_expr()?)
            } else {
                None
            }
        } else {
            None
        };
        if ty.is_some() {
            if *self.peek() == Token::LeftArrow {
                self.advance();
            } else if *self.peek() == Token::Eq {
                self.advance();
            } else {
                self.expect(&Token::LeftArrow)?;
            }
        } else if *self.peek() == Token::Eq {
            self.advance();
        }
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(LetStmt {
            name,
            ty,
            value,
            span: Span { start, end },
        })
    }

    fn parse_var_stmt(&mut self) -> Option<VarStmt> {
        let start = self.current_span().start;
        self.expect(&Token::Var)?;
        let name = self.parse_ident()?;
        let ty = if *self.peek() == Token::Colon {
            self.advance();
            if self.has_left_arrow_before_line_end() || self.has_eq_before_line_end() {
                Some(self.parse_type_expr()?)
            } else {
                None
            }
        } else {
            None
        };
        if ty.is_some() {
            if *self.peek() == Token::LeftArrow {
                self.advance();
            } else if *self.peek() == Token::Eq {
                self.advance();
            } else {
                self.expect(&Token::LeftArrow)?;
            }
        } else if *self.peek() == Token::Eq {
            self.advance();
        }
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(VarStmt {
            name,
            ty,
            value,
            span: Span { start, end },
        })
    }

    fn parse_state_stmt(&mut self) -> Option<StateStmt> {
        let start = self.current_span().start;
        self.advance(); // consume `state` ident
        let name = self.parse_ident()?;
        // Optional type annotation
        if *self.peek() == Token::Colon {
            self.advance();
            self.parse_type_expr(); // consume but discard for now
        }
        self.expect(&Token::Eq)?;
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        self.skip_newlines();
        Some(StateStmt {
            name,
            value,
            span: Span { start, end },
        })
    }

    fn parse_return_stmt(&mut self) -> Option<ReturnStmt> {
        let start = self.current_span().start;
        self.advance(); // `return`
        let value = if !matches!(
            self.peek(),
            Token::Newline | Token::Semi | Token::Eof | Token::Dedent
        ) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(ReturnStmt {
            value,
            span: Span { start, end },
        })
    }

    fn parse_break_stmt(&mut self) -> Option<BreakStmt> {
        let start = self.current_span().start;
        self.advance(); // `break`
        let value = if !matches!(
            self.peek(),
            Token::Newline | Token::Semi | Token::Eof | Token::Dedent
        ) {
            Some(self.parse_expr()?)
        } else {
            None
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(BreakStmt {
            value,
            span: Span { start, end },
        })
    }

    fn parse_if_stmt(&mut self) -> Option<IfStmt> {
        let start = self.current_span().start;
        self.expect(&Token::If)?;

        // Handle `if let Some(x) = expr` pattern — consume `let` but simplify
        // to expression for now.
        if *self.peek() == Token::Let {
            self.advance(); // `let`
                            // parse the pattern loosely as ident or Type(ident)
            self.parse_pattern(); // discard — we just need to consume it
            self.expect(&Token::Eq);
        }

        let condition = self.parse_header_expr()?;
        let then_block = self.parse_colon_block()?;

        let mut else_if_clauses = Vec::new();
        let mut else_block = None;

        loop {
            self.skip_newlines();
            if *self.peek() == Token::Else {
                self.advance();
                if *self.peek() == Token::If {
                    self.advance(); // `if`
                    let cond = self.parse_header_expr()?;
                    let blk = self.parse_colon_block()?;
                    else_if_clauses.push((cond, blk));
                } else {
                    else_block = Some(self.parse_colon_block()?);
                    break;
                }
            } else if matches!(self.peek(), Token::Ident(name) if name == "elif") {
                self.advance();
                let cond = self.parse_header_expr()?;
                let blk = self.parse_colon_block()?;
                else_if_clauses.push((cond, blk));
            } else {
                break;
            }
        }

        let end = self.current_span().start;
        Some(IfStmt {
            condition,
            then_block,
            else_if_clauses,
            else_block,
            span: Span { start, end },
        })
    }

    fn parse_while_stmt(&mut self) -> Option<WhileStmt> {
        let start = self.current_span().start;
        self.expect(&Token::While)?;
        let condition = self.parse_header_expr()?;
        let body = self.parse_colon_block()?;
        let end = self.current_span().start;
        Some(WhileStmt {
            condition,
            body,
            span: Span { start, end },
        })
    }

    fn parse_loop_stmt(&mut self) -> Option<LoopStmt> {
        let start = self.current_span().start;
        self.expect(&Token::Loop)?;
        let body = self.parse_colon_block()?;
        let end = self.current_span().start;
        Some(LoopStmt {
            body,
            span: Span { start, end },
        })
    }

    fn parse_for_stmt(&mut self) -> Option<Stmt> {
        let start = self.current_span().start;
        self.expect(&Token::For)?;
        let binding = self.parse_ident()?;
        self.expect(&Token::In)?;
        let iterable = self.parse_header_expr()?;
        let key = if self.ui_provider_enabled
            && matches!(self.peek(), Token::Ident(word) if word == "key")
        {
            self.advance();
            Some(self.parse_header_expr()?)
        } else {
            None
        };
        let body = self.parse_colon_block()?;
        let end = self.current_span().start;
        let span = Span { start, end };
        if let Some(key) = key {
            Some(Stmt::UiFor(UiForStmt {
                binding,
                iterable,
                key,
                body,
                span,
            }))
        } else {
            Some(Stmt::For(ForStmt {
                binding,
                iterable,
                body,
                span,
            }))
        }
    }

    fn parse_route_expr(&mut self) -> Option<RouteExpr> {
        let start = self.current_span().start;
        self.advance();
        let scrutinee = self.parse_header_expr()?;
        self.expect(&Token::Colon)?;
        self.skip_newlines();
        let mut arms = Vec::new();

        if *self.peek() == Token::LBrace {
            self.advance();
            loop {
                self.skip_newlines_and_semis();
                if matches!(self.peek(), Token::RBrace | Token::Eof) {
                    break;
                }
                arms.push(self.parse_route_arm()?);
            }
            self.expect(&Token::RBrace)?;
        } else {
            if *self.peek() != Token::Indent {
                self.sink.emit(
                    Diagnostic::error("expected an indented or braced suite after `route`")
                        .with_span(self.current_span(), "here")
                        .with_code("E0103"),
                );
                return None;
            }
            self.advance();
            loop {
                self.skip_newlines();
                if matches!(self.peek(), Token::Dedent | Token::Eof) {
                    break;
                }
                arms.push(self.parse_route_arm()?);
            }
            if *self.peek() == Token::Dedent {
                self.advance();
            }
        }
        Some(RouteExpr {
            scrutinee,
            arms,
            span: Span {
                start,
                end: self.current_span().start,
            },
        })
    }

    fn parse_route_arm(&mut self) -> Option<MatchArm> {
        let start = self.current_span().start;
        let is_otherwise = matches!(self.peek(), Token::Ident(word) if word == "otherwise");
        let pattern = if is_otherwise {
            let span = self.current_span();
            self.advance();
            Pattern::Wildcard(span)
        } else {
            self.parse_pattern()?
        };
        let guard = if *self.peek() == Token::If {
            self.advance();
            Some(self.parse_header_expr()?)
        } else {
            None
        };
        if is_otherwise && guard.is_some() {
            self.sink.emit(
                Diagnostic::error("`otherwise` route rows cannot have guards")
                    .with_span(Span { start, end: self.current_span().start }, "guard is not allowed")
                    .with_code("E0104"),
            );
        }
        let body = if *self.peek() == Token::Colon {
            self.advance();
            match self.peek() {
                Token::Newline => {
                    self.advance();
                    MatchBody::Block(self.parse_indented_block()?)
                }
                Token::LBrace => {
                    let block_start = self.current_span().start;
                    self.advance();
                    let stmts = self.parse_stmt_list_braced();
                    let end = self.current_span().end;
                    self.expect(&Token::RBrace)?;
                    MatchBody::Block(Block {
                        stmts,
                        span: Span {
                            start: block_start,
                            end,
                        },
                    })
                }
                _ => MatchBody::Expr(self.parse_expr()?),
            }
        } else {
            self.sink.emit(
                Diagnostic::error("expected `:` after route pattern")
                    .with_span(self.current_span(), "here")
                    .with_code("E0104"),
            );
            return None;
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(MatchArm {
            pattern,
            guard,
            body,
            is_otherwise,
            span: Span { start, end },
        })
    }

    fn parse_match_stmt(&mut self) -> Option<MatchStmt> {
        let start = self.current_span().start;
        self.expect(&Token::Match)?;
        let scrutinee = self.parse_header_expr()?;
        self.expect(&Token::Colon)?;
        self.skip_newlines();
        if *self.peek() != Token::Indent {
            let span = self.current_span();
            self.sink.emit(
                Diagnostic::error("expected indented block after `match`")
                    .with_span(span, "here")
                    .with_code("E0103"),
            );
            return None;
        }
        self.advance(); // INDENT
        let mut arms = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::Dedent | Token::Eof) {
                break;
            }
            if let Some(arm) = self.parse_match_arm() {
                arms.push(arm);
            } else {
                break;
            }
        }
        if *self.peek() == Token::Dedent {
            self.advance();
        }
        let end = self.current_span().start;
        Some(MatchStmt {
            scrutinee,
            arms,
            span: Span { start, end },
        })
    }

    fn parse_match_arm(&mut self) -> Option<MatchArm> {
        let start = self.current_span().start;
        let pattern = self.parse_pattern()?;
        let guard = if *self.peek() == Token::If {
            self.advance();
            Some(self.parse_header_expr()?)
        } else {
            None
        };
        // Body is either `: expr` (inline) or a colon-block.
        let body = if *self.peek() == Token::Colon {
            self.advance();
            match self.peek() {
                Token::Newline => {
                    self.advance();
                    let block = self.parse_indented_block()?;
                    MatchBody::Block(block)
                }
                _ => {
                    let expr = self.parse_expr()?;
                    MatchBody::Expr(expr)
                }
            }
        } else {
            let span = self.current_span();
            self.sink.emit(
                Diagnostic::error("expected `:` after match arm pattern")
                    .with_span(span, "here")
                    .with_code("E0104"),
            );
            return None;
        };
        let end = self.current_span().start;
        self.skip_newlines();
        Some(MatchArm {
            pattern,
            guard,
            body,
            is_otherwise: false,
            span: Span { start, end },
        })
    }

    /// Expression statement or assignment: `expr` or `lvalue op= expr`.
    fn parse_expr_or_assign_stmt(&mut self) -> Option<Stmt> {
        let previous_suppression = self.suppress_colon_call;
        self.suppress_colon_call += 1;
        let parsed = self.parse_expr();
        self.suppress_colon_call = previous_suppression;
        let expr = parsed?;
        let op = match self.peek() {
            Token::Eq => Some(AssignOp::Eq),
            Token::Colon => {
                if let Expr::Call(ref call) = expr {
                    let block = self.parse_colon_block()?;
                    let span = Span {
                        start: expr_span(&expr).start,
                        end: block.span.end,
                    };
                    let expr = Expr::Call(CallExpr {
                        callee: call.callee.clone(),
                        args: call.args.clone(),
                        trailing_block: Some(block),
                        span,
                    });
                    return Some(Stmt::Expr(expr));
                }
                self.advance();
                let value = self.parse_expr()?;
                let end = self.current_span().start;
                self.skip_newlines();
                let target_span = expr_span(&expr);
                return Some(Stmt::Assign(AssignStmt {
                    target: expr.clone(),
                    op: AssignOp::Eq,
                    value,
                    span: Span {
                        start: target_span.start,
                        end,
                    },
                }));
            }
            Token::PlusEq => Some(AssignOp::PlusEq),
            Token::MinusEq => Some(AssignOp::MinusEq),
            Token::StarEq => Some(AssignOp::StarEq),
            Token::SlashEq => Some(AssignOp::SlashEq),
            Token::PercentEq => Some(AssignOp::PercentEq),
            Token::AmpEq => Some(AssignOp::AmpEq),
            Token::PipeEq => Some(AssignOp::PipeEq),
            Token::CaretEq => Some(AssignOp::CaretEq),
            Token::ShlEq => Some(AssignOp::ShlEq),
            Token::ShrEq => Some(AssignOp::ShrEq),
            _ => None,
        };
        if let Some(op) = op {
            let start = expr_span(&expr).start;
            self.advance();
            let value = self.parse_expr()?;
            let end = self.current_span().start;
            self.skip_newlines();
            return Some(Stmt::Assign(AssignStmt {
                target: expr,
                op,
                value,
                span: Span { start, end },
            }));
        }

        // Trailing block on a call expression: `call(args): block`.
        // This is distinct from control-flow `:` (if/match/for) which is
        // consumed by those parsers before we reach here.
        if *self.peek() == Token::Colon {
            if let Expr::Call(ref call) = expr {
                let block = self.parse_colon_block()?;
                let span = Span {
                    start: expr_span(&expr).start,
                    end: block.span.end,
                };
                let expr = Expr::Call(CallExpr {
                    callee: call.callee.clone(),
                    args: call.args.clone(),
                    trailing_block: Some(block),
                    span,
                });
                self.skip_newlines();
                return Some(Stmt::Expr(expr));
            }
        }

        self.skip_newlines();
        Some(Stmt::Expr(expr))
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Patterns
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_pattern(&mut self) -> Option<Pattern> {
        let start = self.current_span().start;
        match self.peek().clone() {
            Token::Ident(ref s) if s == "_" => {
                let span = self.current_span();
                self.advance();
                Some(Pattern::Wildcard(span))
            }
            Token::Ident(_) => {
                let name = self.parse_ident()?;
                let variant = if *self.peek() == Token::Dot {
                    self.advance();
                    format!("{name}.{}", self.parse_ident()?)
                } else {
                    name
                };
                if *self.peek() == Token::LParen {
                    self.parse_variant_pattern(variant, start)
                } else if variant.contains('.') {
                    let end = self.current_span().start;
                    Some(Pattern::Variant(variant, Vec::new(), Span { start, end }))
                } else {
                    let end = self.current_span().start;
                    Some(Pattern::Ident(variant, Span { start, end }))
                }
            }
            Token::IntLit(n) => {
                let n = n;
                let span = self.current_span();
                self.advance();
                Some(Pattern::Literal(Literal::Int(n), span))
            }
            Token::StringLit(ref s) => {
                let s = s.clone();
                let span = self.current_span();
                self.advance();
                Some(Pattern::Literal(Literal::String(s), span))
            }
            Token::BoolLit(b) => {
                let span = self.current_span();
                self.advance();
                Some(Pattern::Literal(Literal::Bool(b), span))
            }
            Token::Null => {
                let span = self.current_span();
                self.advance();
                Some(Pattern::Literal(Literal::Null, span))
            }
            _ => {
                let span = self.current_span();
                self.sink.emit(
                    Diagnostic::error(format!("expected pattern, found `{:?}`", self.peek()))
                        .with_span(span, "here")
                        .with_code("E0105"),
                );
                None
            }
        }
    }

    fn parse_variant_pattern(&mut self, name: String, start: usize) -> Option<Pattern> {
        self.expect(&Token::LParen)?;
        let mut positional = Vec::new();
        let mut named = Vec::new();
        let mut saw_named = false;
        let mut saw_positional = false;
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::RParen | Token::Eof) {
                break;
            }
            let label = if matches!(self.peek(), Token::Ident(_)) && *self.peek2() == Token::Colon {
                let label = self.parse_ident()?;
                self.advance();
                Some(label)
            } else {
                None
            };
            let pattern = self.parse_pattern()?;
            if let Some(label) = label {
                saw_named = true;
                named.push((label, pattern));
            } else {
                saw_positional = true;
                positional.push(pattern);
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RParen)?;
        let end = self.current_span().start;
        if saw_named && saw_positional {
            self.sink.emit(
                Diagnostic::error("variant payload patterns cannot mix named and positional fields")
                    .with_span(Span { start, end }, "use all named fields or all positional fields")
                    .with_code("E0101"),
            );
            return Some(Pattern::Variant(name, positional, Span { start, end }));
        }
        if saw_named {
            Some(Pattern::NamedVariant(name, named, Span { start, end }))
        } else {
            Some(Pattern::Variant(name, positional, Span { start, end }))
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Expressions — precedence climbing (SYNTAX.md §9)
    // ─────────────────────────────────────────────────────────────────────────

    pub fn parse_expr(&mut self) -> Option<Expr> {
        self.parse_pipeline_expr()
    }

    fn parse_pipeline_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_assignment_expr()?;
        while *self.peek() == Token::PipeGreater {
            let span_start = expr_span(&left).start;
            self.advance();
            let mut right = self.parse_assignment_expr()?;
            let span_end = expr_span(&right).end;
            right = match right {
                Expr::Call(mut call) => {
                    call.args.insert(
                        0,
                        Arg {
                            label: None,
                            value: left.clone(),
                            span: Span {
                                start: span_start,
                                end: span_end,
                            },
                        },
                    );
                    call.span = Span {
                        start: span_start,
                        end: span_end,
                    };
                    Expr::Call(call)
                }
                other => Expr::Call(CallExpr {
                    callee: Box::new(other),
                    args: vec![Arg {
                        label: None,
                        value: left,
                        span: Span {
                            start: span_start,
                            end: span_end,
                        },
                    }],
                    trailing_block: None,
                    span: Span {
                        start: span_start,
                        end: span_end,
                    },
                }),
            };
            left = right;
        }
        Some(left)
    }

    fn parse_assignment_expr(&mut self) -> Option<Expr> {
        self.parse_coalesce_expr()
    }

    fn parse_coalesce_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_or_expr()?;
        while *self.peek() == Token::QuestionQuestion {
            let op_span = self.current_span();
            self.advance();
            let right = self.parse_or_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op: BinOp::Coalesce,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
            let _ = op_span;
        }
        Some(left)
    }

    fn parse_or_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_and_expr()?;
        while *self.peek() == Token::PipePipe {
            self.advance();
            let right = self.parse_and_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op: BinOp::Or,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_and_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_bit_or_expr()?;
        while *self.peek() == Token::AmpAmp {
            self.advance();
            let right = self.parse_bit_or_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op: BinOp::And,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_bit_or_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_bit_xor_expr()?;
        while *self.peek() == Token::Pipe {
            self.advance();
            let right = self.parse_bit_xor_expr()?;
            left = make_binop(left, BinOp::BitOr, right);
        }
        Some(left)
    }

    fn parse_bit_xor_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_bit_and_expr()?;
        while *self.peek() == Token::Caret {
            self.advance();
            let right = self.parse_bit_and_expr()?;
            left = make_binop(left, BinOp::BitXor, right);
        }
        Some(left)
    }

    fn parse_bit_and_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_eq_expr()?;
        while *self.peek() == Token::Amp {
            self.advance();
            let right = self.parse_eq_expr()?;
            left = make_binop(left, BinOp::BitAnd, right);
        }
        Some(left)
    }

    fn parse_eq_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_cmp_expr()?;
        loop {
            let op = match self.peek() {
                Token::EqEq => BinOp::Eq,
                Token::BangEq => BinOp::Ne,
                _ => break,
            };
            self.advance();
            let right = self.parse_cmp_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_cmp_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_range_expr()?;
        loop {
            let op = match self.peek() {
                Token::Lt => BinOp::Lt,
                Token::LtEq => BinOp::Le,
                Token::Gt => BinOp::Gt,
                Token::GtEq => BinOp::Ge,
                _ => break,
            };
            self.advance();
            let right = self.parse_range_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_range_expr(&mut self) -> Option<Expr> {
        let left = self.parse_shift_expr()?;
        match self.peek() {
            Token::DotDot | Token::DotDotEq => {
                let inclusive = *self.peek() == Token::DotDotEq;
                self.advance();
                let right = self.parse_shift_expr()?;
                let span = Span {
                    start: expr_span(&left).start,
                    end: expr_span(&right).end,
                };
                Some(Expr::Range(RangeExpr {
                    start: Box::new(left),
                    end: Box::new(right),
                    inclusive,
                    span,
                }))
            }
            _ => Some(left),
        }
    }

    fn parse_shift_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_add_expr()?;
        loop {
            let op = match self.peek() {
                Token::Shl => BinOp::Shl,
                Token::Shr => BinOp::Shr,
                _ => break,
            };
            self.advance();
            let right = self.parse_add_expr()?;
            left = make_binop(left, op, right);
        }
        Some(left)
    }

    fn parse_add_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_mul_expr()?;
        loop {
            let op = match self.peek() {
                Token::Plus => BinOp::Add,
                Token::Minus => BinOp::Sub,
                _ => break,
            };
            self.advance();
            let right = self.parse_mul_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_mul_expr(&mut self) -> Option<Expr> {
        let mut left = self.parse_unary_expr()?;
        loop {
            let op = match self.peek() {
                Token::Star => BinOp::Mul,
                Token::Slash => BinOp::Div,
                Token::Percent => BinOp::Rem,
                _ => break,
            };
            self.advance();
            let right = self.parse_unary_expr()?;
            let span = Span {
                start: expr_span(&left).start,
                end: expr_span(&right).end,
            };
            left = Expr::BinOp(BinOpExpr {
                op,
                left: Box::new(left),
                right: Box::new(right),
                span,
            });
        }
        Some(left)
    }

    fn parse_unary_expr(&mut self) -> Option<Expr> {
        let start = self.current_span().start;
        match self.peek() {
            Token::Minus => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::Neg,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            Token::Bang => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::Not,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            Token::Tilde => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::BitNot,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            Token::Await => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                if let Expr::Try(try_expr) = operand {
                    let awaited_end = expr_span(&try_expr.expr).end;
                    let awaited = Expr::UnaryOp(UnaryOpExpr {
                        op: UnaryOp::Await,
                        operand: try_expr.expr,
                        span: Span {
                            start,
                            end: awaited_end,
                        },
                    });
                    Some(Expr::Try(TryExpr {
                        expr: Box::new(awaited),
                        span: Span {
                            start,
                            end: try_expr.span.end.max(end),
                        },
                    }))
                } else {
                    Some(Expr::UnaryOp(UnaryOpExpr {
                        op: UnaryOp::Await,
                        operand: Box::new(operand),
                        span: Span { start, end },
                    }))
                }
            }
            Token::Spawn => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::Spawn,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            Token::Amp => {
                self.advance();
                let op = if matches!(self.peek(), Token::Ident(name) if name == "raw") {
                    self.advance();
                    if matches!(self.peek(), Token::Ident(name) if name == "mut") {
                        self.advance();
                        UnaryOp::RawAddressOfMut
                    } else {
                        self.expect(&Token::Const)?;
                        UnaryOp::RawAddressOf
                    }
                } else if matches!(self.peek(), Token::Ident(name) if name == "mut") {
                    self.advance();
                    UnaryOp::AddressOfMut
                } else {
                    UnaryOp::AddressOf
                };
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            Token::Star => {
                self.advance();
                let operand = self.parse_unary_expr()?;
                let end = expr_span(&operand).end;
                Some(Expr::UnaryOp(UnaryOpExpr {
                    op: UnaryOp::Deref,
                    operand: Box::new(operand),
                    span: Span { start, end },
                }))
            }
            _ => self.parse_postfix_expr(),
        }
    }

    fn parse_postfix_expr(&mut self) -> Option<Expr> {
        let mut expr = self.parse_primary()?;

        loop {
            match self.peek() {
                // Member access: `expr.field`
                Token::Dot => {
                    self.advance();
                    let field = match self.peek().clone() {
                        Token::Ident(name) => {
                            self.advance();
                            name
                        }
                        Token::IntLit(index) => {
                            self.advance();
                            index.to_string()
                        }
                        _ => {
                            self.sink.emit(
                                Diagnostic::error("expected identifier or tuple index after `.`")
                                    .with_span(self.current_span(), "here")
                                    .with_code("E0108"),
                            );
                            return None;
                        }
                    };
                    let span = Span {
                        start: expr_span(&expr).start,
                        end: self.current_span().start,
                    };
                    expr = Expr::Member(MemberExpr {
                        object: Box::new(expr),
                        field,
                        span,
                    });
                }
                // Call: `expr(args)`
                Token::LParen => {
                    let start = expr_span(&expr).start;
                    let args = self.parse_arg_list()?;
                    // NOTE: trailing blocks (`call(args): block`) are NOT parsed
                    // here in expression context. They are handled at statement
                    // level by `parse_bare_decl_or_expr_item` and
                    // `parse_colon_block`. Parsing them here would be ambiguous
                    // with the colon that follows an `if`/`match`/`for` condition.
                    let end = self.current_span().start;
                    expr = Expr::Call(CallExpr {
                        callee: Box::new(expr),
                        args,
                        trailing_block: None,
                        span: Span { start, end },
                    });
                }
                // Index: `expr[idx]`
                Token::LBracket => {
                    let start = expr_span(&expr).start;
                    self.advance();
                    let index = self.parse_expr()?;
                    self.expect(&Token::RBracket);
                    let end = self.current_span().start;
                    expr = Expr::Index(IndexExpr {
                        object: Box::new(expr),
                        index: Box::new(index),
                        span: Span { start, end },
                    });
                }
                // Try: `expr?`
                Token::Question => {
                    let start = expr_span(&expr).start;
                    let end = self.current_span().end;
                    self.advance();
                    expr = Expr::Try(TryExpr {
                        expr: Box::new(expr),
                        span: Span { start, end },
                    });
                }
                // Cast: `expr as Type`
                Token::As => {
                    let start = expr_span(&expr).start;
                    self.advance();
                    let target = self.parse_type_expr()?;
                    let end = target.span().end;
                    expr = Expr::Cast(CastExpr {
                        expression: Box::new(expr),
                        target,
                        span: Span { start, end },
                    });
                }
                // Path separator: `Name::Variant` → treat as a further member
                Token::ColonColon => {
                    self.advance();
                    let field = self.parse_ident()?;
                    let span = Span {
                        start: expr_span(&expr).start,
                        end: self.current_span().start,
                    };
                    expr = Expr::Member(MemberExpr {
                        object: Box::new(expr),
                        field,
                        span,
                    });
                }
                // Single-argument call sugar: `ident: expr` → `ident(expr)`.
                // Only apply when the token after `:` starts an expression.
                // If `:` is followed by a block-starting token, it belongs to
                // control-flow syntax (`if`/`match`/`for`) and must not be
                // consumed here.
                Token::Colon => {
                    if self.suppress_colon_call == 0 {
                        if let Expr::Ident(ref name, _) = expr {
                            if !matches!(
                                self.peek2(),
                                Token::Newline
                                    | Token::Indent
                                    | Token::LBrace
                                    | Token::Dedent
                                    | Token::Eof
                            ) {
                                self.advance(); // consume `:`
                                let arg = self.parse_expr()?;
                                let arg_span = expr_span(&arg).clone();
                                let span = Span {
                                    start: expr_span(&expr).start,
                                    end: arg_span.end,
                                };
                                expr = Expr::Call(CallExpr {
                                    callee: Box::new(Expr::Ident(
                                        name.clone(),
                                        expr_span(&expr).clone(),
                                    )),
                                    args: vec![Arg {
                                        label: None,
                                        value: arg,
                                        span: arg_span,
                                    }],
                                    trailing_block: None,
                                    span,
                                });
                            } else {
                                break;
                            }
                        } else {
                            break;
                        }
                    } else {
                        break;
                    }
                }
                _ => break,
            }
        }
        Some(expr)
    }

    fn parse_arg_list(&mut self) -> Option<Vec<Arg>> {
        self.expect(&Token::LParen)?;
        let mut args = Vec::new();
        loop {
            self.skip_newlines();
            if matches!(self.peek(), Token::RParen | Token::Eof) {
                break;
            }
            if let Some(a) = self.parse_arg() {
                args.push(a);
            } else {
                break;
            }
            if !self.eat(&Token::Comma) {
                break;
            }
        }
        self.expect(&Token::RParen)?;
        Some(args)
    }

    fn parse_arg(&mut self) -> Option<Arg> {
        let start = self.current_span().start;
        let label = if let Token::Ident(_) = self.peek() {
            if *self.peek2() == Token::Colon {
                let name = self.parse_ident()?;
                self.advance(); // colon
                Some(name)
            } else {
                None
            }
        } else {
            None
        };
        let value = self.parse_expr()?;
        let end = self.current_span().start;
        Some(Arg {
            label,
            value,
            span: Span { start, end },
        })
    }

    fn parse_primary(&mut self) -> Option<Expr> {
        let _start = self.current_span().start;
        match self.peek().clone() {
            Token::Backslash => {
                let start = self.current_span().start;
                self.advance();
                let mut captures = Vec::new();
                if *self.peek() == Token::LBracket {
                    self.advance();
                    while *self.peek() != Token::RBracket && *self.peek() != Token::Eof {
                        if *self.peek() == Token::Comma {
                            self.advance();
                            continue;
                        }
                        let capture_start = self.current_span().start;
                        let mode = if *self.peek() == Token::Amp {
                            self.advance();
                            if matches!(self.peek(), Token::Ident(word) if word == "mut") {
                                self.advance();
                                CaptureMode::Mutable
                            } else {
                                CaptureMode::Shared
                            }
                        } else {
                            CaptureMode::Value
                        };
                        if let Some(name) = self.parse_ident() {
                            captures.push(Capture {
                                name,
                                mode,
                                span: Span {
                                    start: capture_start,
                                    end: self.current_span().start,
                                },
                            });
                        } else {
                            break;
                        }
                        if *self.peek() == Token::Comma {
                            self.advance();
                        }
                    }
                    self.expect(&Token::RBracket);
                }
                let mut params = Vec::new();
                let mut param_mutability = Vec::new();
                let mut param_types = Vec::new();
                if *self.peek() == Token::LParen {
                    self.advance();
                    if *self.peek() != Token::RParen {
                        loop {
                            let is_mutable = self.eat(&Token::Var);
                            let name = self.parse_ident()?;
                            let ty = if self.eat(&Token::Colon) {
                                Some(self.parse_type_expr()?)
                            } else {
                                None
                            };
                            params.push(name);
                            param_mutability.push(is_mutable);
                            param_types.push(ty);
                            if *self.peek() == Token::Comma {
                                self.advance();
                                if *self.peek() == Token::RParen {
                                    break;
                                }
                                continue;
                            }
                            break;
                        }
                    }
                    self.expect(&Token::RParen)?;
                } else {
                    param_mutability.push(false);
                    let name = self.parse_ident()?;
                    params.push(name);
                    param_types.push(None);
                }
                self.expect(&Token::FatArrow)?;
                let body = self.parse_expr()?;
                let body_span = expr_span(&body);
                Some(Expr::Closure(ClosureExpr {
                    captures,
                    legacy_implicit_captures: false,
                    params,
                    param_mutability,
                    param_types,
                    body: Box::new(body.clone()),
                    span: Span {
                        start,
                        end: body_span.end,
                    },
                }))
            }
            Token::IntLit(n) => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::Int(n), span))
            }
            Token::FloatLit(f) => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::Float(f), span))
            }
            Token::BoolLit(b) => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::Bool(b), span))
            }
            Token::Null => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::Null, span))
            }
            Token::CharLit(c) => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::Char(c), span))
            }
            Token::StringLit(ref s) => {
                let s = s.clone();
                let span = self.current_span();
                self.advance();
                Some(Expr::Literal(Literal::String(s), span))
            }
            // Interpolated string: InterpStart … InterpEnd
            Token::InterpStart(ref prefix) => {
                let prefix = prefix.clone();
                let span_start = self.current_span().start;
                self.advance();
                let mut parts = vec![InterpPart::Literal(prefix)];
                // Parse expressions until InterpEnd
                loop {
                    if let Some(expr) = self.parse_expr() {
                        parts.push(InterpPart::Expr(expr));
                    }
                    match self.peek().clone() {
                        Token::InterpMiddle(ref m) => {
                            let m = m.clone();
                            self.advance();
                            parts.push(InterpPart::Literal(m));
                        }
                        Token::InterpEnd(ref e) => {
                            let e = e.clone();
                            let span_end = self.current_span().end;
                            self.advance();
                            parts.push(InterpPart::Literal(e));
                            return Some(Expr::StringInterp(StringInterpExpr {
                                parts,
                                span: Span {
                                    start: span_start,
                                    end: span_end,
                                },
                            }));
                        }
                        _ => break,
                    }
                }
                let end = self.current_span().start;
                Some(Expr::StringInterp(StringInterpExpr {
                    parts,
                    span: Span {
                        start: span_start,
                        end,
                    },
                }))
            }
            Token::Ident(ref s)
                if s == "route"
                    && !matches!(self.peek2(), Token::Dot | Token::ColonColon)
                    && self.route_body_colon_ahead() =>
            {
                self.parse_route_expr()
                    .map(|route| Expr::Route(Box::new(route)))
            }
            Token::If => self
                .parse_if_stmt()
                .map(|if_expr| Expr::If(Box::new(if_expr))),
            Token::Ident(ref s) => {
                let mut s = s.clone();
                let span = self.current_span();
                self.advance();
                // Qualified struct literal (`alias::Name { ... }`),
                // mirroring qualified type paths above: the linker
                // strips a leading import-alias prefix at link time.
                while *self.peek() == Token::ColonColon {
                    // Only treat `::` as a qualifier when an
                    // identifier follows; otherwise leave the tokens
                    // for the enclosing parse (error recovery).
                    if !matches!(self.peek2(), Token::Ident(_)) {
                        break;
                    }
                    self.advance();
                    match self.parse_ident() {
                        Some(next) => {
                            s.push_str("::");
                            s.push_str(&next);
                        }
                        None => break,
                    }
                }
                // Struct literal: `Name { field: val, ... }`
                // Only parse as struct literal when `{` follows immediately
                // (no newline between the ident and the brace).
                if *self.peek() == Token::LBrace {
                    let start = span.start;
                    self.advance(); // `{`
                    let mut fields = Vec::new();
                    loop {
                        self.skip_newlines_and_semis();
                        if matches!(self.peek(), Token::RBrace | Token::Eof) {
                            break;
                        }
                        // Check for spread: `...expr`
                        if matches!(self.peek(), Token::DotDotDot) {
                            self.advance(); // consume `...`
                            let expr = self.parse_expr()?;
                            fields.push(StructField::Spread(Box::new(expr)));
                            self.eat(&Token::Comma);
                            continue;
                        }
                        if let Token::Ident(_) = self.peek() {
                            if *self.peek2() == Token::Colon {
                                let fname = self.parse_ident()?;
                                self.advance(); // colon
                                let fval = self.parse_expr()?;
                                fields.push(StructField::Named(fname, fval));
                                self.eat(&Token::Comma);
                                continue;
                            }
                        }
                        break;
                    }
                    let end = self.current_span().end;
                    self.expect(&Token::RBrace);
                    return Some(Expr::StructLit(StructLitExpr {
                        name: s,
                        fields,
                        span: Span { start, end },
                    }));
                }
                Some(Expr::Ident(s, span))
            }
            Token::Type => {
                let span = self.current_span();
                self.advance();
                Some(Expr::Ident("type".to_string(), span))
            }
            Token::LParen => {
                let start = self.current_span().start;
                self.advance();
                let expr = self.parse_expr()?;
                if self.eat(&Token::Comma) {
                    let mut elems = vec![expr];
                    loop {
                        self.skip_newlines();
                        if matches!(self.peek(), Token::RParen | Token::Eof) {
                            break;
                        }
                        if let Some(e) = self.parse_expr() {
                            elems.push(e);
                        }
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                    let end = self.current_span().end;
                    self.expect(&Token::RParen);
                    return Some(Expr::Tuple(elems, Span { start, end }));
                }
                self.expect(&Token::RParen);
                Some(expr)
            }
            Token::PipePipe => {
                // Zero-argument closure: `|| body`
                let start = self.current_span().start;
                self.advance();
                let body = self.parse_expr()?;
                let end = self.current_span().end;
                Some(Expr::Closure(ClosureExpr {
                    captures: Vec::new(),
                    legacy_implicit_captures: true,
                    param_mutability: Vec::new(),
                    params: Vec::new(),
                    param_types: Vec::new(),
                    body: Box::new(body),
                    span: Span { start, end },
                }))
            }
            Token::Pipe => {
                // Closure: `|params| body`
                let start = self.current_span().start;
                self.advance(); // consume `|`
                let mut params = Vec::new();
                let mut param_mutability = Vec::new();
                let mut param_types = Vec::new();
                // Parse parameters: `|a, b|` or `|x: Int|`
                if *self.peek() != Token::Pipe {
                    loop {
                        self.skip_newlines();
                        if let Token::Ident(ref name) = self.peek() {
                            params.push(name.clone());
                            self.advance();
                            let ty = if *self.peek() == Token::Colon {
                                self.advance();
                                Some(self.parse_type_expr()?)
                            } else {
                                None
                            };
                            param_mutability.push(false);
                            param_types.push(ty);
                        } else {
                            break;
                        }
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                }
                self.expect(&Token::Pipe); // closing `|`
                let body = self.parse_expr()?;
                let end = self.current_span().end;
                Some(Expr::Closure(ClosureExpr {
                    captures: Vec::new(),
                    legacy_implicit_captures: true,
                    param_mutability,
                    params,
                    param_types,
                    body: Box::new(body),
                    span: Span { start, end },
                }))
            }
            Token::DotDotDot => {
                // Spread expression: `...expr`
                let start = self.current_span().start;
                self.advance(); // consume `...`
                let expr = self.parse_expr()?;
                let end = self.current_span().end;
                Some(Expr::Spread(SpreadExpr {
                    expr: Box::new(expr),
                    span: Span { start, end },
                }))
            }
            Token::LBracket => {
                // List literal `[a, b, c]`
                self.advance();
                let start = self.current_span().start;
                let mut elements = Vec::new();
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::RBracket | Token::Eof) {
                        break;
                    }
                    if let Some(e) = self.parse_expr() {
                        elements.push(e);
                    }
                    if !self.eat(&Token::Comma) {
                        break;
                    }
                }
                let end = self.current_span().end;
                self.expect(&Token::RBracket);
                Some(Expr::ListLit(ListLitExpr {
                    elements,
                    span: Span { start, end },
                }))
            }
            _ => {
                let span = self.current_span();
                self.sink.emit(
                    Diagnostic::error(format!("expected expression, found `{:?}`", self.peek()))
                        .with_span(span, "here")
                        .with_code("E0106"),
                );
                None
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Type expressions
    // ─────────────────────────────────────────────────────────────────────────

    pub fn parse_type_expr(&mut self) -> Option<TypeExpr> {
        let start = self.current_span().start;
        match self.peek().clone() {
            Token::Amp => {
                self.advance();
                let mutable = matches!(self.peek(), Token::Ident(name) if name == "mut");
                if mutable {
                    self.advance();
                }
                let referent = self.parse_type_expr()?;
                let end = referent.span().end;
                Some(TypeExpr::Reference(
                    Box::new(referent),
                    mutable,
                    Span { start, end },
                ))
            }
            Token::Star => {
                // `*const T` or `*mut T` — raw pointer type.
                self.advance();
                let mutable = match self.peek() {
                    Token::Const => {
                        self.advance();
                        false
                    }
                    Token::Ident(name) if name == "mut" => {
                        self.advance();
                        true
                    }
                    _ => {
                        self.sink.emit(
                            Diagnostic::error("raw pointer types require `*const` or `*mut`")
                                .with_span(
                                    self.current_span(),
                                    "expected `const` or `mut` after `*`",
                                )
                                .with_code("E0101"),
                        );
                        return None;
                    }
                };
                let pointee = self.parse_type_expr()?;
                let end = pointee.span().end;
                Some(TypeExpr::Pointer(
                    Box::new(pointee),
                    mutable,
                    Span { start, end },
                ))
            }
            Token::Extern => {
                self.advance();
                match self.peek() {
                    Token::StringLit(abi) if abi == "C" => {
                        self.advance();
                    }
                    _ => {
                        self.sink.emit(
                            Diagnostic::error("C function pointer types require `extern \"C\"`")
                                .with_span(self.current_span(), "expected `\"C\"`")
                                .with_code("E0101"),
                        );
                        return None;
                    }
                }
                self.expect(&Token::Fn)?;
                self.expect(&Token::LParen)?;
                let mut params = Vec::new();
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::RParen | Token::Eof) {
                        break;
                    }
                    params.push(self.parse_type_expr()?);
                    if !self.eat(&Token::Comma) {
                        break;
                    }
                }
                self.expect(&Token::RParen)?;
                self.expect(&Token::Arrow)?;
                let ret = self.parse_type_expr()?;
                let end = self.current_span().start;
                Some(TypeExpr::CFunction(
                    params,
                    Box::new(ret),
                    Span { start, end },
                ))
            }
            Token::LBracket => {
                // `[T]` or `[T; N]`
                self.advance();
                let inner = self.parse_type_expr()?;
                if self.eat(&Token::Semi) {
                    let len = match self.peek().clone() {
                        Token::IntLit(value) => {
                            self.advance();
                            usize::try_from(value).ok()
                        }
                        _ => None,
                    };
                    let len = match len {
                        Some(len) => len,
                        None => {
                            self.sink.emit(
                                Diagnostic::error("fixed array length must be a non-negative integer literal")
                                    .with_span(self.current_span(), "invalid fixed array length")
                                    .with_code("E0101"),
                            );
                            0
                        }
                    };
                    self.expect(&Token::RBracket);
                    return Some(TypeExpr::FixedArray(
                        Box::new(inner),
                        len,
                        Span { start, end: self.current_span().start },
                    ));
                }
                let end = self.current_span().end;
                self.expect(&Token::RBracket);
                Some(TypeExpr::Collection(Box::new(inner), Span { start, end }))
            }
            Token::LParen => {
                // Tuple type `(A, B)` or function type `(A, B) -> C`
                self.advance();
                let mut types = Vec::new();
                loop {
                    self.skip_newlines();
                    if matches!(self.peek(), Token::RParen | Token::Eof) {
                        break;
                    }
                    if let Some(t) = self.parse_type_expr() {
                        types.push(t);
                    }
                    if !self.eat(&Token::Comma) {
                        break;
                    }
                }
                self.expect(&Token::RParen);
                if *self.peek() == Token::Arrow {
                    self.advance();
                    let ret = self.parse_type_expr()?;
                    let end = self.current_span().start;
                    Some(TypeExpr::Function(
                        types,
                        Box::new(ret),
                        Span { start, end },
                    ))
                } else {
                    let end = self.current_span().start;
                    Some(TypeExpr::Tuple(types, Span { start, end }))
                }
            }
            Token::Ident(ref name) => {
                let mut name = name.clone();
                self.advance();
                // Qualified type paths (`alias::Item`) for module
                // aliases. The linker strips a leading import-alias
                // prefix once imports are linked (modules.rs), so
                // downstream stages keep seeing plain type names.
                while *self.peek() == Token::ColonColon {
                    self.advance();
                    match self.parse_ident() {
                        Some(next) => {
                            name.push_str("::");
                            name.push_str(&next);
                        }
                        None => break,
                    }
                }
                // Generic args: `Name<T, U>`
                let generic_args = if matches!(self.peek(), Token::Lt | Token::LBracket) {
                    let closing = if *self.peek() == Token::Lt {
                        self.advance();
                        Token::Gt
                    } else {
                        self.advance();
                        Token::RBracket
                    };
                    let mut args = Vec::new();
                    loop {
                        self.skip_newlines();
                        if matches!(self.peek(), Token::Gt | Token::Shr | Token::RBracket | Token::Eof) {
                            break;
                        }
                        if let Some(t) = self.parse_type_expr() {
                            args.push(t);
                        }
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                    if closing == Token::Gt {
                        self.consume_generic_close();
                    } else {
                        self.expect(&Token::RBracket);
                    }
                    args
                } else {
                    vec![]
                };
                let end = self.current_span().start;
                Some(TypeExpr::Named(name, generic_args, Span { start, end }))
            }
            _ => {
                let span = self.current_span();
                let mut diagnostic =
                    Diagnostic::error(format!("expected type, found `{:?}`", self.peek()))
                        .with_span(span.clone(), "here")
                        .with_code("E0107");
                if matches!(self.peek(), Token::RParen) {
                    diagnostic = diagnostic.with_suggestion(Suggestion {
                        message: "Insert a type name (for example `Int`), then adjust it to the intended type."
                            .to_string(),
                        replacement: "Int".to_string(),
                        span: Span {
                            start: span.start,
                            end: span.start,
                        },
                    });
                }
                self.sink.emit(diagnostic);
                None
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Identifier helper
    // ─────────────────────────────────────────────────────────────────────────

    fn parse_ident(&mut self) -> Option<String> {
        match self.peek().clone() {
            Token::Ident(s) => {
                self.advance();
                Some(s)
            }
            _ => {
                let span = self.current_span();
                self.sink.emit(
                    Diagnostic::error(format!("expected identifier, found `{:?}`", self.peek()))
                        .with_span(span, "here")
                        .with_code("E0108"),
                );
                None
            }
        }
    }

    // ─────────────────────────────────────────────────────────────────────────
    // Error recovery
    // ─────────────────────────────────────────────────────────────────────────

    /// Skip forward until we reach something that looks like the start of a new
    /// top-level declaration (Ident at column 0 or an explicit keyword).
    fn skip_to_next_top_level(&mut self) {
        loop {
            match self.peek() {
                Token::Eof => break,
                Token::Fn
                | Token::Struct
                | Token::Enum
                | Token::Trait
                | Token::Impl
                | Token::Const
                | Token::Export => break,
                Token::Newline => {
                    self.advance();
                    // After a newline, if the next token is NOT indented (no Indent token),
                    // it's at the top level.
                    if !matches!(self.peek(), Token::Indent) {
                        break;
                    }
                }
                _ => {
                    self.advance();
                }
            }
        }
    }
}

fn mark_repr_c(item: &mut Item) -> bool {
    match item {
        Item::Struct(struct_decl) => {
            struct_decl.repr_c = true;
            true
        }
        Item::Export(inner) => mark_repr_c(inner),
        _ => false,
    }
}

fn mark_native_link(item: &mut Item, link_name: String) -> bool {
    match item {
        Item::Function(function) if function.extern_abi.is_some() => {
            if function.link_name.is_some() {
                false
            } else {
                function.link_name = Some(link_name);
                true
            }
        }
        Item::Export(inner) => mark_native_link(inner, link_name),
        _ => false,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Span extraction helper
// ─────────────────────────────────────────────────────────────────────────────

fn expr_span(expr: &Expr) -> &Span {
    match expr {
        Expr::Literal(_, s) => s,
        Expr::Ident(_, s) => s,
        Expr::Call(e) => &e.span,
        Expr::Member(e) => &e.span,
        Expr::Index(e) => &e.span,
        Expr::BinOp(e) => &e.span,
        Expr::UnaryOp(e) => &e.span,
        Expr::Cast(e) => &e.span,
        Expr::Try(e) => &e.span,
        Expr::Range(e) => &e.span,
        Expr::StringInterp(e) => &e.span,
        Expr::StructLit(e) => &e.span,
        Expr::ListLit(e) => &e.span,
        Expr::Tuple(_, span) => span,
        Expr::Closure(e) => &e.span,
        Expr::If(e) => &e.span,
        Expr::Route(e) => &e.span,
        Expr::Spread(e) => &e.span,
    }
}

fn make_binop(left: Expr, op: BinOp, right: Expr) -> Expr {
    let span = Span {
        start: expr_span(&left).start,
        end: expr_span(&right).end,
    };
    Expr::BinOp(BinOpExpr {
        op,
        left: Box::new(left),
        right: Box::new(right),
        span,
    })
}
