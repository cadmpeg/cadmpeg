// SPDX-License-Identifier: Apache-2.0
//! `OpenSCAD` `.csg` and `.scad` content detection, bounded lexer, recursive-descent
//! parser, and container summary construction.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::ast::{
    BinaryOp, BuiltinKind, CallArg, CallModifiers, CallStmt, ControlKind, Expr, FormalParam,
    ListCompElem, ParseStats, ParsedDocument, Span, Stmt, UnaryOp,
};
use crate::dialect::{self, OpenScadKind};
use crate::lexer::{inc_usize, lex_text, Token, TokenKind};
use crate::loss::OpenScadLossCode;

pub(crate) use crate::lexer::detect;

/// Maximum tokens produced when parsing a full document.
// resource-cap: MAX_TOKENS = 2
const MAX_TOKENS: usize = 2_000_000;

/// Maximum AST statements retained across a single document.
// resource-cap: MAX_STATEMENTS = 2
const MAX_STATEMENTS: usize = 250_000;

/// Maximum expression nodes allocated across a single document.
// resource-cap: MAX_EXPR_NODES = 2
const MAX_EXPR_NODES: usize = 1_000_000;

/// Maximum recursive nesting depth for blocks, chained calls, and expressions.
// resource-cap: MAX_NESTING_DEPTH = 2
const MAX_NESTING_DEPTH: usize = 64;

/// Base work allowance for scanning and parsing; larger inputs scale with length.
// resource-cap: MAX_PARSE_WORK = 4
pub(crate) const MAX_PARSE_WORK: usize = 256 * 1024;

/// Maximum noncanonical syntax notes recorded per document.
// resource-cap: MAX_SYNTAX_NOTES = 2
const MAX_SYNTAX_NOTES: usize = 16;

/// Inspects an `OpenSCAD` stream and builds a [`ContainerSummary`].
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let work_bytes = root
        .window()
        .len()
        .checked_mul(4)
        .ok_or_else(|| CodecError::Malformed("OpenSCAD input length overflow".to_owned()))?;
    let work = WorkBudget::new(MAX_PARSE_WORK.max(work_bytes));
    let parsed = parse(ctx, root, &work)?;
    let declared = declared_entries(&parsed);

    let mut entries = Vec::new();
    let total_bytes = u64_from_index(root.window().len());
    let mut root_attrs = BTreeMap::new();
    root_attrs.insert("kind".to_owned(), parsed.kind.tag().to_owned());
    root_attrs.insert("units".to_owned(), "mm".to_owned());
    root_attrs.insert(
        "statements".to_owned(),
        parsed.stats.statement_count.to_string(),
    );
    entries.push(ContainerEntry {
        name: match parsed.kind {
            OpenScadKind::Csg => "csg-tree".to_owned(),
            OpenScadKind::Scad => "scad-script".to_owned(),
        },
        role: ContainerRole::ModelData,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, total_bytes),
        attributes: root_attrs,
    });

    if parsed.stats.assign_count > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert("records".to_owned(), parsed.stats.assign_count.to_string());
        entries.push(ContainerEntry {
            name: "parameters".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }
    if parsed.stats.module_decl_count > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "records".to_owned(),
            parsed.stats.module_decl_count.to_string(),
        );
        entries.push(ContainerEntry {
            name: "modules".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }
    if parsed.stats.function_decl_count > 0 {
        let mut attrs = BTreeMap::new();
        attrs.insert(
            "records".to_owned(),
            parsed.stats.function_decl_count.to_string(),
        );
        entries.push(ContainerEntry {
            name: "functions".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::Directory,
            attributes: attrs,
        });
    }

    let mut seen_refs = BTreeSet::new();
    collect_external_paths(&parsed.statements, &mut seen_refs, 0);
    for path in seen_refs {
        entries.push(ContainerEntry {
            name: path,
            role: ContainerRole::ExternalReference,
            storage: EntryStorage::Directory,
            attributes: BTreeMap::new(),
        });
    }

    let notes = vec![format!(
        "{} ({} statement(s), {} parameter(s), {} module(s), {} function(s))",
        parsed.kind.label(),
        parsed.stats.statement_count,
        parsed.stats.assign_count,
        parsed.stats.module_decl_count,
        parsed.stats.function_decl_count,
    )];

    Ok(ContainerSummary::new(
        dialect::layers(parsed.kind, declared),
        ContainerKind::Flat,
        entries,
        parsed.losses,
        notes,
    ))
}

/// Declared dialect attributes recorded on `DialectMatch`.
pub(crate) fn declared_entries(parsed: &ParsedDocument) -> Vec<(NonBlankString, String)> {
    vec![(
        cadmpeg_core::nonblank_const!("openscad.kind"),
        parsed.kind.tag().to_owned(),
    )]
}

/// Parses an `OpenSCAD` `.csg` or `.scad` document from a root [`View`].
pub(crate) fn parse(
    _ctx: &DecodeContext<'_>,
    root: View<'_>,
    work: &WorkBudget,
) -> Result<ParsedDocument, CodecError> {
    let raw = root.window();
    if detect(root) == Confidence::No {
        return Err(CodecError::WrongFormat(
            "input is not a recognized OpenSCAD .csg or .scad document".to_owned(),
        ));
    }

    let mut losses = Vec::new();
    let (text, utf8_noncanonical) = match std::str::from_utf8(raw) {
        Ok(s) => (s.to_owned(), false),
        Err(_) => {
            losses
                .push(OpenScadLossCode::ContainerNoncanonical.note(
                    "input contains invalid UTF-8 sequences; decoded with lossy replacement",
                ));
            (String::from_utf8_lossy(raw).into_owned(), true)
        }
    };
    let text_str = text.strip_prefix('\u{feff}').unwrap_or(text.as_str());

    let lexed = lex_text(text_str, MAX_TOKENS, Some(work));
    if lexed.capped {
        losses.push(OpenScadLossCode::BodyScanCapped.note(format!(
            "stopped lexing OpenSCAD tokens after {MAX_TOKENS} tokens or work budget exhaustion"
        )));
    }
    if lexed.noncanonical_count > 0 {
        losses.push(OpenScadLossCode::ContainerNoncanonical.note(format!(
            "{} noncanonical lexical token(s) encountered while lexing OpenSCAD input",
            lexed.noncanonical_count
        )));
    }

    let mut parser = Parser {
        source: text_str,
        tokens: &lexed.tokens,
        pos: 0,
        work,
        stats: ParseStats {
            token_count: lexed.tokens.len(),
            noncanonical_count: lexed
                .noncanonical_count
                .checked_add(usize::from(utf8_noncanonical))
                .unwrap_or(lexed.noncanonical_count),
            capped: lexed.capped
                || lexed
                    .noncanonical_count
                    .checked_add(usize::from(utf8_noncanonical))
                    .is_none(),
            ..ParseStats::default()
        },
        syntax_notes: 0,
        losses,
    };

    let statements = parser.parse_program();
    let kind = classify_document_kind(&statements);

    Ok(ParsedDocument {
        kind,
        statements,
        stats: parser.stats,
        losses: parser.losses,
    })
}

struct Parser<'a> {
    source: &'a str,
    tokens: &'a [Token],
    pos: usize,
    work: &'a WorkBudget,
    stats: ParseStats,
    syntax_notes: usize,
    losses: Vec<LossNote>,
}

impl<'a> Parser<'a> {
    fn bump_pos(&mut self, step: usize) {
        if let Some(next) = self.pos.checked_add(step) {
            self.pos = next;
        } else {
            self.note_capped("OpenSCAD token position overflow");
            self.pos = self.tokens.len();
        }
    }

    fn bump_noncanonical(&mut self) {
        if !inc_usize(&mut self.stats.noncanonical_count) {
            self.note_capped("OpenSCAD noncanonical counter overflow");
        }
    }

    fn bump_stat_count(&mut self, field: fn(&mut ParseStats) -> &mut usize) {
        if !inc_usize(field(&mut self.stats)) {
            self.note_capped("OpenSCAD statement counter overflow");
        }
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn peek_kind(&self) -> Option<&'a TokenKind> {
        self.peek().map(|t| &t.kind)
    }

    fn peek_kind_at(&self, offset: usize) -> Option<&'a TokenKind> {
        self.pos
            .checked_add(offset)
            .and_then(|idx| self.tokens.get(idx))
            .map(|t| &t.kind)
    }

    fn advance(&mut self) -> Option<&'a Token> {
        let tok = self.tokens.get(self.pos)?;
        self.bump_pos(1);
        Some(tok)
    }

    fn eat(&mut self, expected: &TokenKind) -> bool {
        if self.peek_kind() == Some(expected) {
            self.bump_pos(1);
            true
        } else {
            false
        }
    }

    fn note_syntax(&mut self, msg: impl Into<String>) {
        self.bump_noncanonical();
        if self.syntax_notes < MAX_SYNTAX_NOTES && inc_usize(&mut self.syntax_notes) {
            self.losses
                .push(OpenScadLossCode::ContainerNoncanonical.note(msg));
        }
    }

    fn note_capped(&mut self, msg: impl Into<String>) {
        if !self.stats.capped {
            self.stats.capped = true;
            self.losses.push(OpenScadLossCode::BodyScanCapped.note(msg));
        }
    }

    fn charge_stmt(&mut self) -> bool {
        if !self.work.charge() || self.stats.statement_count >= MAX_STATEMENTS {
            self.note_capped(format!(
                "stopped parsing OpenSCAD statements after {MAX_STATEMENTS} statements or work budget exhaustion"
            ));
            return false;
        }
        if !inc_usize(&mut self.stats.statement_count) {
            self.note_capped("OpenSCAD statement counter overflow");
            return false;
        }
        true
    }

    fn charge_expr(&mut self) -> bool {
        if !self.work.charge() || self.stats.expr_node_count >= MAX_EXPR_NODES {
            self.note_capped(format!(
                "stopped parsing OpenSCAD expressions after {MAX_EXPR_NODES} nodes or work budget exhaustion"
            ));
            return false;
        }
        if !inc_usize(&mut self.stats.expr_node_count) {
            self.note_capped("OpenSCAD expression counter overflow");
            return false;
        }
        true
    }

    fn next_depth(&mut self, depth: usize) -> Option<usize> {
        let Some(next) = depth.checked_add(1) else {
            self.note_capped("OpenSCAD nesting depth overflow");
            return None;
        };
        Some(next)
    }

    fn parse_program(&mut self) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        while self.pos < self.tokens.len() && !self.stats.capped {
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            let before = self.pos;
            if let Some(stmt) = self.parse_stmt(0) {
                stmts.push(stmt);
            } else if self.pos == before {
                self.note_syntax("unexpected token in OpenSCAD top-level statement; skipping");
                self.bump_pos(1);
            }
        }
        stmts
    }

    fn parse_stmt(&mut self, depth: usize) -> Option<Stmt> {
        if depth >= MAX_NESTING_DEPTH {
            self.note_capped(format!(
                "exceeded maximum OpenSCAD statement nesting depth ({MAX_NESTING_DEPTH})"
            ));
            self.skip_stmt_recovery();
            return None;
        }
        while self.eat(&TokenKind::Semi) {}
        let first = self.peek()?;
        if !self.charge_stmt() {
            return None;
        }
        let start = first.span.start;

        // Block `{ ... }`
        if self.eat(&TokenKind::LBrace) {
            let next_depth = self.next_depth(depth)?;
            let statements = self.parse_block_body(next_depth);
            let end = self.prev_end(start);
            return Some(Stmt::Block {
                statements,
                span: Span { start, end },
            });
        }

        // Prefix modifiers `*`, `!`, `#`, `%`
        let modifiers = self.parse_modifiers();

        let Some(tok) = self.peek() else {
            if modifiers.any() {
                self.note_syntax("dangling OpenSCAD modifier without target statement");
            }
            return None;
        };

        let TokenKind::Ident(word) = &tok.kind else {
            if modifiers.any() {
                self.note_syntax("OpenSCAD modifier not followed by a statement identifier");
            } else {
                self.note_syntax("expected OpenSCAD statement");
                self.skip_stmt_recovery();
            }
            return None;
        };

        // `include <...>` / `use <...>`
        if !modifiers.any() && matches!(word.as_str(), "include" | "use") {
            if let Some(TokenKind::AnglePath(path)) = self.peek_kind_at(1) {
                let is_include = word == "include";
                let path = path.clone();
                self.bump_pos(2);
                let end = self.prev_end(start);
                if is_include {
                    self.bump_stat_count(|s| &mut s.include_count);
                    return Some(Stmt::Include {
                        path,
                        span: Span { start, end },
                    });
                }
                self.bump_stat_count(|s| &mut s.use_count);
                return Some(Stmt::Use {
                    path,
                    span: Span { start, end },
                });
            }
        }

        // `module <name>(...) <stmt>`
        if !modifiers.any() && word == "module" {
            if let Some(TokenKind::Ident(name)) = self.peek_kind_at(1) {
                let name = name.clone();
                self.bump_pos(2);
                let next_depth = self.next_depth(depth)?;
                let params = self.parse_formal_params(next_depth);
                let body = self.parse_body_stmts(next_depth);
                let end = self.prev_end(start);
                self.bump_stat_count(|s| &mut s.module_decl_count);
                return Some(Stmt::ModuleDecl {
                    name,
                    params,
                    body,
                    span: Span { start, end },
                });
            }
        }

        // `function <name>(...) = <expr>;`
        if !modifiers.any() && word == "function" {
            if let Some(TokenKind::Ident(name)) = self.peek_kind_at(1) {
                let name = name.clone();
                self.bump_pos(2);
                let next_depth = self.next_depth(depth)?;
                let params = self.parse_formal_params(next_depth);
                if !self.eat(&TokenKind::Assign) {
                    self.note_syntax("expected '=' in OpenSCAD function declaration");
                    self.skip_stmt_recovery();
                    return None;
                }
                let expr_start = self.peek().map_or(start, |t| t.span.start);
                let body = self.parse_expr(next_depth);
                let expr_end = self.prev_end(expr_start);
                let raw_body = self.slice_trimmed(expr_start, expr_end);
                if !self.eat(&TokenKind::Semi) {
                    self.note_syntax("expected ';' after OpenSCAD function declaration");
                }
                let end = self.prev_end(start);
                self.bump_stat_count(|s| &mut s.function_decl_count);
                return Some(Stmt::FunctionDecl {
                    name,
                    params,
                    body,
                    raw_body,
                    span: Span { start, end },
                });
            }
        }

        // Control statements: `if`, `for`, `intersection_for`, `let`, `assign`
        let control_kind = match word.as_str() {
            "if" => Some(ControlKind::If),
            "for" => Some(ControlKind::For),
            "intersection_for" => Some(ControlKind::IntersectionFor),
            "let" => Some(ControlKind::Let),
            "assign" => Some(ControlKind::AssignLegacy),
            _ => None,
        };
        if let Some(kind) = control_kind {
            if matches!(self.peek_kind_at(1), Some(TokenKind::LParen)) {
                self.bump_pos(1);
                let next_depth = self.next_depth(depth)?;
                let header_args = self.parse_call_args(next_depth);
                let body = self.parse_body_stmts(next_depth);
                let else_body = if matches!(kind, ControlKind::If)
                    && matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "else")
                {
                    self.bump_pos(1);
                    Some(self.parse_body_stmts(next_depth))
                } else {
                    None
                };
                let end = self.prev_end(start);
                self.bump_stat_count(|s| &mut s.control_count);
                return Some(Stmt::Control {
                    kind,
                    header_args,
                    body,
                    else_body,
                    span: Span { start, end },
                });
            }
        }

        // Assignment: `<ident> = <expr>;`
        if !modifiers.any() && matches!(self.peek_kind_at(1), Some(TokenKind::Assign)) {
            let name = word.clone();
            self.bump_pos(2);
            let expr_start = self.peek().map_or(start, |t| t.span.start);
            let next_depth = self.next_depth(depth)?;
            let value = self.parse_expr(next_depth);
            let expr_end = self.prev_end(expr_start);
            let raw_expr = self.slice_trimmed(expr_start, expr_end);
            if !self.eat(&TokenKind::Semi) {
                self.note_syntax("expected ';' after OpenSCAD variable assignment");
            }
            let end = self.prev_end(start);
            self.bump_stat_count(|s| &mut s.assign_count);
            if name.starts_with('$') {
                self.bump_stat_count(|s| &mut s.special_assign_count);
            }
            return Some(Stmt::Assign {
                name,
                value,
                raw_expr,
                span: Span { start, end },
            });
        }

        // Module / CSG call: `[modifiers] <ident>(<args>) (; | { ... } | <child>)`
        if matches!(self.peek_kind_at(1), Some(TokenKind::LParen)) {
            let name = word.clone();
            self.bump_pos(1);
            let next_depth = self.next_depth(depth)?;
            let args = self.parse_call_args(next_depth);
            let children = if self.eat(&TokenKind::Semi) {
                Vec::new()
            } else {
                self.parse_body_stmts(next_depth)
            };
            let end = self.prev_end(start);
            self.bump_stat_count(|s| &mut s.call_count);
            return Some(Stmt::Call(CallStmt {
                modifiers,
                name,
                args,
                children,
                span: Span { start, end },
            }));
        }

        self.note_syntax(format!(
            "unrecognized OpenSCAD statement starting with `{word}`"
        ));
        self.skip_stmt_recovery();
        None
    }

    fn parse_modifiers(&mut self) -> CallModifiers {
        let mut mods = CallModifiers::default();
        loop {
            match self.peek_kind() {
                Some(TokenKind::Star) => {
                    mods.set_disable();
                    self.bump_pos(1);
                }
                Some(TokenKind::Bang) => {
                    mods.set_show_only();
                    self.bump_pos(1);
                }
                Some(TokenKind::Hash) => {
                    mods.set_highlight();
                    self.bump_pos(1);
                }
                Some(TokenKind::Percent) => {
                    mods.set_background();
                    self.bump_pos(1);
                }
                _ => break,
            }
        }
        mods
    }

    fn parse_body_stmts(&mut self, depth: usize) -> Vec<Stmt> {
        if self.eat(&TokenKind::Semi) {
            return Vec::new();
        }
        if self.eat(&TokenKind::LBrace) {
            return self.parse_block_body(depth);
        }
        if let Some(child) = self.parse_stmt(depth) {
            vec![child]
        } else {
            Vec::new()
        }
    }

    fn parse_block_body(&mut self, depth: usize) -> Vec<Stmt> {
        let mut stmts = Vec::new();
        while self.pos < self.tokens.len() && !self.stats.capped {
            if self.eat(&TokenKind::RBrace) {
                return stmts;
            }
            if self.eat(&TokenKind::Semi) {
                continue;
            }
            let before = self.pos;
            if let Some(stmt) = self.parse_stmt(depth) {
                stmts.push(stmt);
            } else if self.pos == before {
                self.bump_pos(1);
            }
        }
        if !self.stats.capped {
            self.note_syntax("unterminated '{' block in OpenSCAD document");
        }
        stmts
    }

    fn parse_formal_params(&mut self, depth: usize) -> Vec<FormalParam> {
        let mut params = Vec::new();
        if !self.eat(&TokenKind::LParen) {
            self.note_syntax("expected '(' in OpenSCAD parameter list");
            return params;
        }
        while self.pos < self.tokens.len() && !self.stats.capped {
            if self.eat(&TokenKind::RParen) {
                return params;
            }
            let Some(TokenKind::Ident(name)) = self.peek_kind().cloned() else {
                self.note_syntax("expected parameter name in OpenSCAD parameter list");
                self.skip_to_rparen();
                return params;
            };
            self.bump_pos(1);
            let default = if self.eat(&TokenKind::Assign) {
                Some(self.parse_expr(depth))
            } else {
                None
            };
            params.push(FormalParam { name, default });
            if !self.eat(&TokenKind::Comma) {
                if !self.eat(&TokenKind::RParen) {
                    self.note_syntax("expected ',' or ')' in OpenSCAD parameter list");
                    self.skip_to_rparen();
                }
                return params;
            }
        }
        params
    }

    fn parse_call_args(&mut self, depth: usize) -> Vec<CallArg> {
        let mut args = Vec::new();
        if !self.eat(&TokenKind::LParen) {
            self.note_syntax("expected '(' in OpenSCAD argument list");
            return args;
        }
        while self.pos < self.tokens.len() && !self.stats.capped {
            if self.eat(&TokenKind::RParen) {
                return args;
            }
            let name = match (self.peek_kind(), self.peek_kind_at(1)) {
                (Some(TokenKind::Ident(id)), Some(TokenKind::Assign)) => {
                    let id = id.clone();
                    self.bump_pos(2);
                    Some(id)
                }
                _ => None,
            };
            let value = self.parse_expr(depth);
            args.push(CallArg { name, value });
            if !self.eat(&TokenKind::Comma) {
                if !self.eat(&TokenKind::RParen) {
                    self.note_syntax("expected ',' or ')' in OpenSCAD argument list");
                    self.skip_to_rparen();
                }
                return args;
            }
        }
        args
    }

    fn parse_expr(&mut self, depth: usize) -> Expr {
        if depth >= MAX_NESTING_DEPTH {
            self.note_capped(format!(
                "exceeded maximum OpenSCAD expression nesting depth ({MAX_NESTING_DEPTH})"
            ));
            return Expr::Unsupported("max_depth".to_owned());
        }
        if !self.charge_expr() {
            return Expr::Unsupported("capped".to_owned());
        }
        // `let(...) expr`
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "let")
            && matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
        {
            self.bump_pos(1);
            let Some(next_depth) = self.next_depth(depth) else {
                return Expr::Unsupported("max_depth".to_owned());
            };
            let bindings = self.parse_call_args(next_depth);
            let body = self.parse_expr(next_depth);
            return Expr::Let {
                bindings,
                body: Box::new(body),
            };
        }
        // `function(...) expr` anonymous function literal
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "function")
            && matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
        {
            self.bump_pos(1);
            let Some(next_depth) = self.next_depth(depth) else {
                return Expr::Unsupported("max_depth".to_owned());
            };
            let params = self.parse_formal_params(next_depth);
            let body = self.parse_expr(next_depth);
            return Expr::FunctionLiteral {
                params,
                body: Box::new(body),
            };
        }
        self.parse_ternary(depth)
    }

    fn parse_ternary(&mut self, depth: usize) -> Expr {
        let cond = self.parse_or(depth);
        if self.eat(&TokenKind::Question) {
            let Some(next_depth) = self.next_depth(depth) else {
                return Expr::Unsupported("max_depth".to_owned());
            };
            let then_expr = self.parse_expr(next_depth);
            let else_expr = if self.eat(&TokenKind::Colon) {
                self.parse_expr(next_depth)
            } else {
                self.note_syntax("expected ':' in OpenSCAD ternary expression");
                Expr::Undef
            };
            Expr::Ternary {
                cond: Box::new(cond),
                then_expr: Box::new(then_expr),
                else_expr: Box::new(else_expr),
            }
        } else {
            cond
        }
    }

    fn parse_or(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_and(depth);
        while self.eat(&TokenKind::Or) && !self.stats.capped {
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_and(next_depth);
            lhs = Expr::Binary {
                op: BinaryOp::Or,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_and(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_equality(depth);
        while self.eat(&TokenKind::And) && !self.stats.capped {
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_equality(next_depth);
            lhs = Expr::Binary {
                op: BinaryOp::And,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_equality(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_relational(depth);
        while !self.stats.capped {
            let op = match self.peek_kind() {
                Some(TokenKind::Eq) => BinaryOp::Eq,
                Some(TokenKind::Ne) => BinaryOp::Ne,
                _ => break,
            };
            self.bump_pos(1);
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_relational(next_depth);
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_relational(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_additive(depth);
        while !self.stats.capped {
            let op = match self.peek_kind() {
                Some(TokenKind::Lt) => BinaryOp::Lt,
                Some(TokenKind::Le) => BinaryOp::Le,
                Some(TokenKind::Gt) => BinaryOp::Gt,
                Some(TokenKind::Ge) => BinaryOp::Ge,
                _ => break,
            };
            self.bump_pos(1);
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_additive(next_depth);
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_additive(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_multiplicative(depth);
        while !self.stats.capped {
            let op = match self.peek_kind() {
                Some(TokenKind::Plus) => BinaryOp::Add,
                Some(TokenKind::Minus) => BinaryOp::Sub,
                _ => break,
            };
            self.bump_pos(1);
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_multiplicative(next_depth);
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_multiplicative(&mut self, depth: usize) -> Expr {
        let mut lhs = self.parse_unary(depth);
        while !self.stats.capped {
            let op = match self.peek_kind() {
                Some(TokenKind::Star) => BinaryOp::Mul,
                Some(TokenKind::Slash) => BinaryOp::Div,
                Some(TokenKind::Percent) => BinaryOp::Rem,
                _ => break,
            };
            self.bump_pos(1);
            if !self.charge_expr() {
                break;
            }
            let Some(next_depth) = self.next_depth(depth) else {
                break;
            };
            let rhs = self.parse_unary(next_depth);
            lhs = Expr::Binary {
                op,
                left: Box::new(lhs),
                right: Box::new(rhs),
            };
        }
        lhs
    }

    fn parse_unary(&mut self, depth: usize) -> Expr {
        if depth >= MAX_NESTING_DEPTH {
            self.note_capped(format!(
                "exceeded maximum OpenSCAD expression nesting depth ({MAX_NESTING_DEPTH})"
            ));
            return Expr::Unsupported("max_depth".to_owned());
        }
        let op = match self.peek_kind() {
            Some(TokenKind::Plus) => Some(UnaryOp::Plus),
            Some(TokenKind::Minus) => Some(UnaryOp::Neg),
            Some(TokenKind::Bang) => Some(UnaryOp::Not),
            _ => None,
        };
        if let Some(op) = op {
            self.bump_pos(1);
            let Some(next_depth) = self.next_depth(depth) else {
                return Expr::Unsupported("max_depth".to_owned());
            };
            let operand = self.parse_unary(next_depth);
            return Expr::Unary {
                op,
                operand: Box::new(operand),
            };
        }
        self.parse_power(depth)
    }

    fn parse_power(&mut self, depth: usize) -> Expr {
        let lhs = self.parse_postfix(depth);
        if self.eat(&TokenKind::Caret) && !self.stats.capped {
            let Some(next_depth) = self.next_depth(depth) else {
                return Expr::Unsupported("max_depth".to_owned());
            };
            let rhs = self.parse_unary(next_depth);
            Expr::Binary {
                op: BinaryOp::Pow,
                left: Box::new(lhs),
                right: Box::new(rhs),
            }
        } else {
            lhs
        }
    }

    fn parse_postfix(&mut self, depth: usize) -> Expr {
        let mut expr = self.parse_primary(depth);
        while !self.stats.capped {
            if self.eat(&TokenKind::LBracket) {
                let Some(next_depth) = self.next_depth(depth) else {
                    break;
                };
                let index = self.parse_expr(next_depth);
                if !self.eat(&TokenKind::RBracket) {
                    self.note_syntax("expected ']' in OpenSCAD index expression");
                }
                expr = Expr::Index {
                    target: Box::new(expr),
                    index: Box::new(index),
                };
            } else if self.eat(&TokenKind::Dot) {
                if let Some(TokenKind::Ident(field)) = self.peek_kind().cloned() {
                    self.bump_pos(1);
                    expr = Expr::Member {
                        target: Box::new(expr),
                        field,
                    };
                } else {
                    self.note_syntax("expected field identifier after '.'");
                    break;
                }
            } else if matches!(self.peek_kind(), Some(TokenKind::LParen)) {
                let Some(next_depth) = self.next_depth(depth) else {
                    break;
                };
                let args = self.parse_call_args(next_depth);
                expr = Expr::CallValue {
                    callee: Box::new(expr),
                    args,
                };
            } else {
                break;
            }
        }
        expr
    }

    fn parse_primary(&mut self, depth: usize) -> Expr {
        if depth >= MAX_NESTING_DEPTH {
            self.note_capped(format!(
                "exceeded maximum OpenSCAD expression nesting depth ({MAX_NESTING_DEPTH})"
            ));
            return Expr::Unsupported("max_depth".to_owned());
        }
        let Some(tok) = self.peek().cloned() else {
            self.note_syntax("unexpected end of input in OpenSCAD expression");
            return Expr::Undef;
        };
        match tok.kind {
            TokenKind::Number(n) => {
                self.bump_pos(1);
                Expr::Number(n)
            }
            TokenKind::String(s) => {
                self.bump_pos(1);
                Expr::String(s)
            }
            TokenKind::Ident(name) => {
                self.bump_pos(1);
                match name.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    "undef" => Expr::Undef,
                    _ if matches!(self.peek_kind(), Some(TokenKind::LParen)) => {
                        let Some(next_depth) = self.next_depth(depth) else {
                            return Expr::Unsupported("max_depth".to_owned());
                        };
                        let args = self.parse_call_args(next_depth);
                        Expr::Call { name, args }
                    }
                    _ => Expr::Ident(name),
                }
            }
            TokenKind::LParen => {
                self.bump_pos(1);
                let Some(next_depth) = self.next_depth(depth) else {
                    return Expr::Unsupported("max_depth".to_owned());
                };
                let inner = self.parse_expr(next_depth);
                if !self.eat(&TokenKind::RParen) {
                    self.note_syntax("expected ')' after grouped OpenSCAD expression");
                }
                inner
            }
            TokenKind::LBracket => {
                let Some(next_depth) = self.next_depth(depth) else {
                    return Expr::Unsupported("max_depth".to_owned());
                };
                self.parse_bracket_expr(next_depth)
            }
            _ => {
                self.note_syntax("unexpected token in OpenSCAD expression");
                self.bump_pos(1);
                Expr::Unsupported("unexpected_token".to_owned())
            }
        }
    }

    fn starts_list_comp_elem(&self) -> bool {
        match self.peek_kind() {
            Some(TokenKind::Ident(w)) if matches!(w.as_str(), "for" | "let" | "if") => {
                matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
            }
            Some(TokenKind::Ident(w)) if w == "each" => true,
            _ => false,
        }
    }

    fn parse_list_comp_elem(&mut self, depth: usize) -> Option<ListCompElem> {
        if depth >= MAX_NESTING_DEPTH {
            self.note_capped(format!(
                "exceeded maximum OpenSCAD expression nesting depth ({MAX_NESTING_DEPTH})"
            ));
            return None;
        }
        if !self.charge_expr() {
            return None;
        }
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "for")
            && matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
        {
            self.bump_pos(1);
            let next_depth = self.next_depth(depth)?;
            let bindings = self.parse_call_args(next_depth);
            let body = self.parse_list_comp_elem(next_depth)?;
            return Some(ListCompElem::For {
                bindings,
                body: Box::new(body),
            });
        }
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "let")
            && matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
        {
            self.bump_pos(1);
            let next_depth = self.next_depth(depth)?;
            let bindings = self.parse_call_args(next_depth);
            let body = self.parse_list_comp_elem(next_depth)?;
            return Some(ListCompElem::Let {
                bindings,
                body: Box::new(body),
            });
        }
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "if")
            && matches!(self.peek_kind_at(1), Some(TokenKind::LParen))
        {
            self.bump_pos(1);
            let next_depth = self.next_depth(depth)?;
            let cond_args = self.parse_call_args(next_depth);
            if cond_args.len() != 1 || cond_args[0].name.is_some() {
                self.note_syntax("expected single condition expression in list comprehension 'if'");
                return None;
            }
            let cond = cond_args.into_iter().next()?.value;
            let then_elem = self.parse_list_comp_elem(next_depth)?;
            let else_elem = if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "else")
            {
                self.bump_pos(1);
                Some(Box::new(self.parse_list_comp_elem(next_depth)?))
            } else {
                None
            };
            return Some(ListCompElem::If {
                cond,
                then_elem: Box::new(then_elem),
                else_elem,
            });
        }
        if matches!(self.peek_kind(), Some(TokenKind::Ident(w)) if w == "each") {
            self.bump_pos(1);
            let next_depth = self.next_depth(depth)?;
            let expr = self.parse_expr(next_depth);
            return Some(ListCompElem::Each(expr));
        }
        if self.eat(&TokenKind::LParen) {
            let next_depth = self.next_depth(depth)?;
            if self.starts_list_comp_elem() {
                let inner = self.parse_list_comp_elem(next_depth)?;
                if !self.eat(&TokenKind::RParen) {
                    self.note_syntax("expected ')' in list comprehension element");
                }
                return Some(inner);
            }
            let inner = self.parse_expr(next_depth);
            if !self.eat(&TokenKind::RParen) {
                self.note_syntax("expected ')' after grouped OpenSCAD expression");
            }
            return Some(ListCompElem::Value(inner));
        }
        Some(ListCompElem::Value(self.parse_expr(depth)))
    }

    fn parse_list_comp_tail(&mut self, mut elems: Vec<ListCompElem>, depth: usize) -> Expr {
        while !self.stats.capped {
            if self.eat(&TokenKind::RBracket) {
                return Expr::ListComp(elems);
            }
            if let Some(elem) = self.parse_list_comp_elem(depth) {
                elems.push(elem);
            } else {
                self.skip_balanced_brackets();
                return Expr::Unsupported("list_comprehension".to_owned());
            }
            if !self.eat(&TokenKind::Comma) {
                if !self.eat(&TokenKind::RBracket) {
                    self.note_syntax("expected ']' after OpenSCAD list comprehension");
                }
                return Expr::ListComp(elems);
            }
        }
        Expr::ListComp(elems)
    }

    fn parse_bracket_expr(&mut self, depth: usize) -> Expr {
        self.bump_pos(1); // consume '['
        if self.eat(&TokenKind::RBracket) {
            return Expr::Vector(Vec::new());
        }
        // List comprehension: `[for (...) ...]`, `[let (...) ...]`, `[if (...) ...]`, `[each ...]`
        if self.starts_list_comp_elem() {
            return self.parse_list_comp_tail(Vec::new(), depth);
        }

        let first = self.parse_expr(depth);
        // Range literal: `[start : end]` or `[start : step : end]`
        if self.eat(&TokenKind::Colon) {
            let second = self.parse_expr(depth);
            let (step, end) = if self.eat(&TokenKind::Colon) {
                let third = self.parse_expr(depth);
                (Some(Box::new(second)), Box::new(third))
            } else {
                (None, Box::new(second))
            };
            if !self.eat(&TokenKind::RBracket) {
                self.note_syntax("expected ']' after OpenSCAD range literal");
            }
            return Expr::Range {
                start: Box::new(first),
                step,
                end,
            };
        }

        let mut items = vec![first];
        while self.eat(&TokenKind::Comma) && !self.stats.capped {
            if self.eat(&TokenKind::RBracket) {
                return Expr::Vector(items);
            }
            if self.starts_list_comp_elem() {
                let elems = items.into_iter().map(ListCompElem::Value).collect();
                return self.parse_list_comp_tail(elems, depth);
            }
            items.push(self.parse_expr(depth));
        }
        if !self.eat(&TokenKind::RBracket) {
            self.note_syntax("expected ']' after OpenSCAD vector literal");
        }
        Expr::Vector(items)
    }

    fn skip_balanced_brackets(&mut self) {
        let mut depth = 1usize;
        while let Some(tok) = self.tokens.get(self.pos) {
            if depth == 0 {
                break;
            }
            match tok.kind {
                TokenKind::LBracket => {
                    let Some(next) = depth.checked_add(1) else {
                        self.note_capped("OpenSCAD bracket nesting depth overflow");
                        break;
                    };
                    depth = next;
                }
                TokenKind::RBracket => {
                    let Some(next) = depth.checked_sub(1) else {
                        break;
                    };
                    depth = next;
                }
                _ => {}
            }
            self.bump_pos(1);
        }
    }

    fn skip_to_rparen(&mut self) {
        let mut depth = 1usize;
        while let Some(tok) = self.tokens.get(self.pos) {
            if depth == 0 {
                break;
            }
            match tok.kind {
                TokenKind::LParen => {
                    let Some(next) = depth.checked_add(1) else {
                        self.note_capped("OpenSCAD parenthesis nesting depth overflow");
                        break;
                    };
                    depth = next;
                }
                TokenKind::RParen => {
                    let Some(next) = depth.checked_sub(1) else {
                        break;
                    };
                    depth = next;
                }
                _ => {}
            }
            self.bump_pos(1);
        }
    }

    fn skip_stmt_recovery(&mut self) {
        while let Some(tok) = self.advance() {
            if matches!(tok.kind, TokenKind::Semi | TokenKind::RBrace) {
                break;
            }
        }
    }

    fn prev_end(&self, fallback: usize) -> usize {
        self.pos
            .checked_sub(1)
            .and_then(|idx| self.tokens.get(idx))
            .map_or(fallback, |t| t.span.end)
    }

    fn slice_trimmed(&self, start: usize, end: usize) -> String {
        if start <= end && end <= self.source.len() {
            self.source[start..end].trim().to_owned()
        } else {
            String::new()
        }
    }
}

fn classify_document_kind(stmts: &[Stmt]) -> OpenScadKind {
    if contains_script_construct(stmts, 0) {
        OpenScadKind::Scad
    } else {
        OpenScadKind::Csg
    }
}

fn contains_script_construct(stmts: &[Stmt], depth: usize) -> bool {
    if depth >= MAX_NESTING_DEPTH {
        return false;
    }
    for stmt in stmts {
        match stmt {
            Stmt::Include { .. }
            | Stmt::Use { .. }
            | Stmt::Assign { .. }
            | Stmt::ModuleDecl { .. }
            | Stmt::FunctionDecl { .. }
            | Stmt::Control { .. } => return true,
            Stmt::Block { statements, .. } => {
                if depth
                    .checked_add(1)
                    .is_some_and(|next| contains_script_construct(statements, next))
                {
                    return true;
                }
            }
            Stmt::Call(call) => {
                match BuiltinKind::from_name(&call.name) {
                    Some(b) if b.is_csg_evaluated() => {}
                    _ => return true,
                }
                if depth
                    .checked_add(1)
                    .is_some_and(|next| contains_script_construct(&call.children, next))
                {
                    return true;
                }
            }
        }
    }
    false
}

fn collect_external_paths(stmts: &[Stmt], out: &mut BTreeSet<String>, depth: usize) {
    if depth >= MAX_NESTING_DEPTH {
        return;
    }
    let Some(next_depth) = depth.checked_add(1) else {
        return;
    };
    for stmt in stmts {
        match stmt {
            Stmt::Include { path, .. } | Stmt::Use { path, .. } => {
                if !path.trim().is_empty() {
                    out.insert(path.clone());
                }
            }
            Stmt::Call(call) => {
                if call.name == "import" {
                    if let Some(path) = extract_import_path(&call.args) {
                        out.insert(path);
                    }
                }
                collect_external_paths(&call.children, out, next_depth);
            }
            Stmt::Block { statements, .. }
            | Stmt::ModuleDecl {
                body: statements, ..
            } => {
                collect_external_paths(statements, out, next_depth);
            }
            Stmt::Control {
                body, else_body, ..
            } => {
                collect_external_paths(body, out, next_depth);
                if let Some(eb) = else_body {
                    collect_external_paths(eb, out, next_depth);
                }
            }
            Stmt::Assign { .. } | Stmt::FunctionDecl { .. } => {}
        }
    }
}

pub(crate) fn extract_import_path(args: &[CallArg]) -> Option<String> {
    for arg in args {
        if arg.name.as_deref() == Some("file") {
            if let Expr::String(s) = &arg.value {
                if !s.trim().is_empty() {
                    return Some(s.clone());
                }
            }
        }
    }
    if let Some(first) = args.first() {
        if first.name.is_none() {
            if let Expr::String(s) = &first.value {
                if !s.trim().is_empty() {
                    return Some(s.clone());
                }
            }
        }
    }
    None
}
