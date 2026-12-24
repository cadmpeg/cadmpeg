// SPDX-License-Identifier: Apache-2.0
//! What a source states in tokens the item walk does not read: the token trees
//! macros read, every trait impl header wherever it sits, and every `use`
//! rename.
//!
//! The census expands no macro. A token tree that names a trait or a generic
//! declaration can expand to an impl or an instantiation no parsed item states,
//! so the census reads the trees themselves and fails a proof that one of them
//! could change.

use crate::flatten_tokens;
use proc_macro2::{Delimiter, TokenStream, TokenTree};

/// Keywords that can stand before a `!` that negates a parenthesized operand.
const NEGATING_KEYWORDS: &[&str] = &[
    "if", "while", "match", "return", "in", "else", "let", "mut", "ref", "move", "as", "break",
    "yield", "where", "for", "loop", "unsafe",
];

/// Standard macros that expand to an expression and declare no item.
const EXPRESSION_MACROS: &[&str] = &[
    "assert",
    "assert_eq",
    "assert_ne",
    "cfg",
    "column",
    "compile_error",
    "concat",
    "dbg",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "env",
    "eprint",
    "eprintln",
    "file",
    "format",
    "format_args",
    "line",
    "matches",
    "module_path",
    "option_env",
    "panic",
    "print",
    "println",
    "stringify",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
    "writeln",
];

/// What reads a token tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TreeKind {
    /// A `macro_rules!` body.
    Definition,
    /// The input of a macro call.
    Call,
    /// An attribute, which a derive or attribute macro reads.
    Attribute,
}

/// One token tree a macro reads.
pub(super) struct MacroTree {
    pub(super) kind: TreeKind,
    /// The defined or called macro; a call through a metavariable keeps its
    /// `$`.
    pub(super) name: String,
    pub(super) line: usize,
    /// Module scope from the crate root where this tree appears.
    pub(super) scope: Vec<String>,
    /// Every token of the tree, groups flattened.
    pub(super) tokens: Vec<String>,
    /// The tree itself, delimiters kept.
    pub(super) stream: TokenStream,
    /// Whether the tree sits in a function body.
    pub(super) in_function: bool,
    /// The macros called inside the tree.
    pub(super) calls: Vec<String>,
}

impl MacroTree {
    /// Where the tree is, for an offender line.
    pub(super) fn describe(&self, relative: &str) -> String {
        match self.kind {
            TreeKind::Definition => {
                format!("the macro_rules! {} at {relative}:{}", self.name, self.line)
            }
            TreeKind::Call => format!("the call to {}! at {relative}:{}", self.name, self.line),
            TreeKind::Attribute => format!("the attribute at {relative}:{}", self.line),
        }
    }

    /// Whether every impl this macro's body spells names its trait in the
    /// body. A metavariable in a trait's place, an attribute and a macro
    /// defined in the body each leave the trait to the caller.
    pub(super) fn states_its_traits(&self) -> bool {
        !self.spells_any(&["#", "macro_rules"]) && states_traits(self.stream.clone())
    }

    /// Whether the tree has one of `tokens` at any depth.
    pub(super) fn spells_any(&self, tokens: &[&str]) -> bool {
        self.tokens
            .iter()
            .any(|token| tokens.contains(&token.as_str()))
    }

    /// Whether the tree's own tokens spell a keyword that binds a name a type
    /// argument can spell: `struct`, `enum`, `union`, `type`, `use`, `mod`,
    /// `extern` or `trait` that is no metavariable.
    pub(super) fn spells_binding(&self) -> bool {
        self.tokens.iter().enumerate().any(|(index, token)| {
            matches!(
                token.as_str(),
                "struct" | "enum" | "union" | "type" | "use" | "mod" | "extern" | "trait"
            ) && (index == 0 || self.tokens[index - 1] != "$")
        })
    }
}

/// A position in a source, as (line, column).
pub(super) type Position = (usize, usize);

/// Where a token starts.
pub(super) fn position(span: proc_macro2::Span) -> Position {
    let start = span.start();
    (start.line, start.column)
}

/// One trait impl header outside a token tree: an `impl` whose tokens up to
/// its body spell `for`.
pub(super) struct ImplHeader {
    /// Tokens of the trait path between `impl[<...>]` and `for`.
    pub(super) trait_stream: TokenStream,
    /// Module scope from the crate root where this impl header appears.
    pub(super) scope: Vec<String>,
    /// Where its `impl` keyword starts.
    pub(super) at: Position,
}

/// What one source states in tokens.
#[derive(Default)]
pub(super) struct FileTokens {
    pub(super) trees: Vec<MacroTree>,
    pub(super) impl_headers: Vec<ImplHeader>,
    /// Each `original as alias` a `use` declaration states.
    pub(super) renames: Vec<(String, String)>,
}

/// Reads `text` as tokens, skipping every token that starts in one of
/// `excluded`, the half-open spans of its test modules. `None` when it does
/// not lex.
pub(super) fn scan(
    text: &str,
    base_scope: &[String],
    excluded: &[(Position, Position)],
) -> Option<FileTokens> {
    let stream: TokenStream = text.parse().ok()?;
    let mut found = FileTokens::default();
    walk(stream, excluded, false, base_scope, &mut found);
    Some(found)
}

/// The macro tree that starts at `trees[index]`, as its kind, its name, its
/// tokens and how many trees it spans.
fn tree_at(trees: &[TokenTree], index: usize) -> Option<(TreeKind, String, TokenStream, usize)> {
    let group = |offset: usize| match trees.get(index + offset) {
        Some(TokenTree::Group(group)) => Some(group.stream()),
        _ => None,
    };
    match &trees[index] {
        TokenTree::Ident(called) if is_punct(trees.get(index + 1), '!') => {
            if called == "macro_rules" {
                let Some(TokenTree::Ident(defined)) = trees.get(index + 2) else {
                    return None;
                };
                return Some((TreeKind::Definition, defined.to_string(), group(3)?, 4));
            }
            let called = called.to_string();
            if NEGATING_KEYWORDS.contains(&called.as_str()) {
                return None;
            }
            let input = group(2)?;
            let name = if index > 0 && is_punct(trees.get(index - 1), '$') {
                format!("${called}")
            } else {
                called
            };
            Some((TreeKind::Call, name, input, 3))
        }
        TokenTree::Punct(hash) if hash.as_char() == '#' => {
            let inner = usize::from(is_punct(trees.get(index + 1), '!'));
            match trees.get(index + 1 + inner) {
                Some(TokenTree::Group(attribute))
                    if attribute.delimiter() == Delimiter::Bracket =>
                {
                    Some((
                        TreeKind::Attribute,
                        String::new(),
                        attribute.stream(),
                        2 + inner,
                    ))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Appends the name of every macro called in `stream`, at any depth.
fn called_macros(stream: TokenStream, calls: &mut Vec<String>) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    for (index, tree) in trees.iter().enumerate() {
        if let Some((TreeKind::Call, name, _, _)) = tree_at(&trees, index) {
            calls.push(name);
        }
        if let TokenTree::Group(group) = tree {
            called_macros(group.stream(), calls);
        }
    }
}

fn walk(
    stream: TokenStream,
    excluded: &[(Position, Position)],
    in_function: bool,
    scope: &[String],
    found: &mut FileTokens,
) {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    let mut index = 0;
    // Whether a `fn` keyword opened a signature whose body is the next brace.
    let mut signature = false;
    while index < trees.len() {
        let at = position(trees[index].span());
        let line = at.0;
        if excluded
            .iter()
            .any(|(start, end)| (start..end).contains(&&at))
        {
            index += 1;
            continue;
        }
        if let Some((kind, name, stream, width)) = tree_at(&trees, index) {
            let mut tokens = Vec::new();
            flatten_tokens(&stream, &mut tokens);
            let mut calls = Vec::new();
            called_macros(stream.clone(), &mut calls);
            found.trees.push(MacroTree {
                kind,
                name,
                line,
                scope: scope.to_vec(),
                tokens,
                stream,
                in_function,
                calls,
            });
            index += width;
            continue;
        }
        match &trees[index] {
            TokenTree::Ident(keyword) if !in_function && keyword == "mod" => {
                if let (Some(TokenTree::Ident(name)), Some(TokenTree::Group(nested))) =
                    (trees.get(index + 1), trees.get(index + 2))
                {
                    if nested.delimiter() == Delimiter::Brace {
                        let mut nested_scope = scope.to_vec();
                        nested_scope.push(name.to_string());
                        walk(nested.stream(), excluded, false, &nested_scope, found);
                        index += 3;
                        continue;
                    }
                }
            }
            TokenTree::Ident(keyword) if keyword == "use" => {
                renames(&trees[index + 1..], &mut found.renames);
            }
            TokenTree::Ident(keyword) if keyword == "impl" => {
                if let Some(trait_stream) = impl_header_trait(&trees[index + 1..]) {
                    found.impl_headers.push(ImplHeader {
                        trait_stream,
                        scope: scope.to_vec(),
                        at,
                    });
                }
            }
            TokenTree::Ident(keyword) if keyword == "fn" => signature = true,
            TokenTree::Punct(punct) if punct.as_char() == ';' => signature = false,
            TokenTree::Group(nested) => {
                let body = signature && nested.delimiter() == Delimiter::Brace;
                if body {
                    signature = false;
                }
                walk(nested.stream(), excluded, in_function || body, scope, found);
            }
            _ => {}
        }
        index += 1;
    }
}

/// Records each `original as alias` of the `use` tree that `after` starts.
fn renames(after: &[TokenTree], found: &mut Vec<(String, String)>) {
    let mut tokens = Vec::new();
    for tree in after {
        if matches!(tree, TokenTree::Punct(punct) if punct.as_char() == ';') {
            break;
        }
        flatten_tokens(&tree.clone().into(), &mut tokens);
    }
    for window in tokens.windows(3) {
        if window[1] == "as" && window[2] != "_" {
            found.push((window[0].clone(), window[2].clone()));
        }
    }
}

/// The tokens after an `impl` keyword up to its body: the first brace group, a
/// `;` or the end of the enclosing group.
fn header_trees(after: &[TokenTree]) -> impl Iterator<Item = &TokenTree> {
    after.iter().take_while(|tree| match tree {
        TokenTree::Group(group) => group.delimiter() != Delimiter::Brace,
        TokenTree::Punct(punct) => punct.as_char() != ';',
        _ => true,
    })
}

/// The trait tokens between `impl[<...>]` and `for`, when the tokens after an
/// `impl` keyword up to its body spell `for`, as every trait impl header does;
/// `None` otherwise.
///
/// No other shape is required, so a header no parser reads is still a header.
fn impl_header_trait(after: &[TokenTree]) -> Option<TokenStream> {
    let header_trees: Vec<TokenTree> = header_trees(after).cloned().collect();
    let spells_for = header_trees
        .iter()
        .any(|tree| matches!(tree, TokenTree::Ident(ident) if ident == "for"));
    if !spells_for {
        return None;
    }
    let mut cursor = 0;
    if is_punct(header_trees.first(), '<') {
        let mut depth = 0_usize;
        for (at, tree) in header_trees.iter().enumerate() {
            if let TokenTree::Punct(punct) = tree {
                match punct.as_char() {
                    '<' => depth += 1,
                    '>' if at == 0 || !is_punct(header_trees.get(at - 1), '-') => {
                        depth -= 1;
                        if depth == 0 {
                            cursor = at + 1;
                            break;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let trait_end = header_trees[cursor..]
        .iter()
        .position(|tree| matches!(tree, TokenTree::Ident(ident) if ident == "for"))
        .map_or(header_trees.len(), |offset| cursor + offset);
    Some(header_trees[cursor..trait_end].iter().cloned().collect())
}

/// Whether each `impl` header in `stream`, at any depth, spells its trait with
/// no metavariable but `$crate`. A header with no `for` spells none, so a
/// metavariable anywhere in it can bring the trait.
fn states_traits(stream: TokenStream) -> bool {
    let trees: Vec<TokenTree> = stream.into_iter().collect();
    trees.iter().enumerate().all(|(index, tree)| match tree {
        TokenTree::Group(group) => states_traits(group.stream()),
        TokenTree::Ident(keyword) if keyword == "impl" => {
            let after = &trees[index + 1..];
            let stated = impl_header_trait(after).map_or_else(
                || header_trees(after).cloned().collect(),
                |stated| stated.into_iter().collect::<Vec<_>>(),
            );
            !has_metavariable(&stated)
        }
        _ => true,
    })
}

/// Whether `trees` spell a `$` that no `crate` follows, at any depth.
fn has_metavariable(trees: &[TokenTree]) -> bool {
    trees.iter().enumerate().any(|(index, tree)| match tree {
        TokenTree::Group(group) => {
            has_metavariable(&group.stream().into_iter().collect::<Vec<_>>())
        }
        TokenTree::Punct(punct) if punct.as_char() == '$' => {
            !matches!(trees.get(index + 1), Some(TokenTree::Ident(next)) if next == "crate")
        }
        _ => false,
    })
}

fn is_punct(tree: Option<&TokenTree>, wanted: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == wanted)
}

/// Whether `name` is a standard macro that declares no item.
pub(super) fn expands_to_expression(name: &str) -> bool {
    EXPRESSION_MACROS.contains(&name)
}

/// Whether a call to the macro `name` can bind a name a type argument can
/// spell.
///
/// `definitions` holds every wire-crate `macro_rules!` tree. A macro with no
/// definition there, other than a standard expression macro, can write
/// anything; one whose body spells a binding keyword, or calls a macro that
/// can bind, binds. A call through a metavariable can reach any macro.
pub(super) fn binding_macro(
    name: &str,
    definitions: &[&MacroTree],
    seen: &mut Vec<String>,
) -> bool {
    if name.starts_with('$') {
        return true;
    }
    let defined: Vec<&&MacroTree> = definitions
        .iter()
        .filter(|tree| tree.name == name)
        .collect();
    if defined.is_empty() {
        return !expands_to_expression(name);
    }
    seen.push(name.to_owned());
    defined.iter().any(|tree| {
        tree.spells_binding()
            || tree
                .calls
                .iter()
                .any(|called| !seen.contains(called) && binding_macro(called, definitions, seen))
    })
}

/// Each `[path::]Name<..>` with `Name` one of `names` that `stream` spells, at
/// any depth, as the type the path and its arguments parse as, or `Err` with
/// the name when the arguments do not parse as a type.
pub(super) fn spelled_uses(
    stream: &TokenStream,
    names: &[String],
) -> Vec<Result<syn::Type, String>> {
    let trees: Vec<TokenTree> = stream.clone().into_iter().collect();
    let mut found = Vec::new();
    for (index, tree) in trees.iter().enumerate() {
        if let TokenTree::Group(group) = tree {
            found.extend(spelled_uses(&group.stream(), names));
            continue;
        }
        let TokenTree::Ident(ident) = tree else {
            continue;
        };
        if index > 0 && (is_punct(trees.get(index - 1), '.') || is_punct(trees.get(index - 1), '$'))
        {
            continue;
        }
        let name = ident.to_string();
        if !names.contains(&name) {
            continue;
        }
        let mut open = index + 1;
        if is_punct(trees.get(open), ':') && is_punct(trees.get(open + 1), ':') {
            open += 2;
        }
        if !is_punct(trees.get(open), '<') {
            continue;
        }
        let mut depth = 0_usize;
        let mut close = None;
        for (at, tree) in trees.iter().enumerate().skip(open) {
            let TokenTree::Punct(punct) = tree else {
                continue;
            };
            match punct.as_char() {
                '<' => depth += 1,
                '>' if !is_punct(trees.get(at - 1), '-') => {
                    depth -= 1;
                    if depth == 0 {
                        close = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let mut start = index;
        let mut associated_on_type = false;
        while start >= 3
            && is_punct(trees.get(start - 1), ':')
            && is_punct(trees.get(start - 2), ':')
        {
            match &trees[start - 3] {
                TokenTree::Ident(_) if !(start >= 4 && is_punct(trees.get(start - 4), '$')) => {
                    start -= 3;
                }
                TokenTree::Punct(p) if p.as_char() == '>' => {
                    associated_on_type = true;
                    break;
                }
                _ => break,
            }
        }
        if associated_on_type {
            continue;
        }
        if start >= 2
            && is_punct(trees.get(start - 1), ':')
            && is_punct(trees.get(start - 2), ':')
            && !matches!(trees.get(start - 3), Some(TokenTree::Punct(p)) if p.as_char() == '>')
            && !matches!(trees.get(start - 3), Some(TokenTree::Ident(_)))
            && !matches!(trees.get(start - 3), Some(TokenTree::Group(_)))
        {
            start -= 2;
        }
        let parsed = close.and_then(|close| {
            let spelled: TokenStream = trees[start..=close].iter().cloned().collect();
            syn::parse2::<syn::Type>(spelled).ok()
        });
        found.push(parsed.ok_or(name));
    }
    found
}
