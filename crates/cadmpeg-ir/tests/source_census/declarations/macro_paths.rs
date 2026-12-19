// SPDX-License-Identifier: Apache-2.0
//! Module-path matching for macro token trees and impl headers.

use proc_macro2::{TokenStream, TokenTree};

use super::tokens::{ImplHeader, MacroTree, TreeKind};
use super::{Declaration, Declarations};
use crate::reader_routes::DeclarationResolver;

#[derive(Clone, Copy)]
enum Context<'a> {
    Wire {
        relative: &'a str,
        scope: &'a [String],
        kind: TreeKind,
        in_function: bool,
    },
    Foreign,
}

impl Declarations {
    /// The first of `names` that `tree` can name as `target`, resolving paths
    /// from `(relative, &tree.scope)`.
    pub(super) fn tree_names_declaration(
        &self,
        relative: &str,
        tree: &MacroTree,
        target: &Declaration,
        names: &[String],
    ) -> Option<String> {
        stream_names_declaration(
            self.resolver(),
            Context::Wire {
                relative,
                scope: &tree.scope,
                kind: tree.kind,
                in_function: tree.in_function,
            },
            &tree.stream,
            target,
            names,
        )
    }

    /// The first of `names` that `header`'s trait path can name as `target`,
    /// resolving from `(relative, &header.scope)`.
    pub(super) fn header_names_trait(
        &self,
        relative: &str,
        header: &ImplHeader,
        target: &Declaration,
        names: &[String],
    ) -> Option<String> {
        stream_names_declaration(
            self.resolver(),
            Context::Wire {
                relative,
                scope: &header.scope,
                kind: TreeKind::Call,
                in_function: false,
            },
            &header.trait_stream,
            target,
            names,
        )
    }

    /// The first of `names` that a foreign `MacroTree` can name as `target`.
    pub(super) fn foreign_tree_names_trait(
        &self,
        tree: &MacroTree,
        target: &Declaration,
        names: &[String],
    ) -> Option<String> {
        stream_names_declaration(
            self.resolver(),
            Context::Foreign,
            &tree.stream,
            target,
            names,
        )
    }

    /// The first of `names` that a foreign `ImplHeader` trait path can name
    /// as `target`.
    pub(super) fn foreign_header_names_trait(
        &self,
        header: &ImplHeader,
        target: &Declaration,
        names: &[String],
    ) -> Option<String> {
        stream_names_declaration(
            self.resolver(),
            Context::Foreign,
            &header.trait_stream,
            target,
            names,
        )
    }

    /// Whether a qualified path `path` in `(file, scope)` is an associated item
    /// or variant on a non-module prefix (such as `Enum::Variant`).
    pub(super) fn has_non_module_prefix(
        &self,
        file: &str,
        scope: &[String],
        path: &syn::Path,
    ) -> bool {
        let segments: Vec<String> = path
            .segments
            .iter()
            .map(|segment| segment.ident.to_string())
            .collect();
        has_non_module_prefix(
            self.resolver(),
            file,
            scope,
            path.leading_colon.is_some(),
            &segments,
        )
    }
}

fn stream_names_declaration(
    resolver: &DeclarationResolver,
    context: Context<'_>,
    stream: &TokenStream,
    target: &Declaration,
    names: &[String],
) -> Option<String> {
    let trees: Vec<TokenTree> = stream.clone().into_iter().collect();
    for (index, tree) in trees.iter().enumerate() {
        if let TokenTree::Group(group) = tree {
            if let Some(hit) =
                stream_names_declaration(resolver, context, &group.stream(), target, names)
            {
                return Some(hit);
            }
            continue;
        }
        let TokenTree::Ident(ident) = tree else {
            continue;
        };
        let name = ident.to_string();
        if !names.contains(&name) {
            continue;
        }
        if index > 0 && (is_punct(trees.get(index - 1), '$') || is_punct(trees.get(index - 1), '.'))
        {
            continue;
        }
        if is_punct(trees.get(index + 1), '!') {
            continue;
        }
        if index >= 2
            && matches!(trees.get(index - 2), Some(TokenTree::Ident(kw)) if kw == "macro_rules")
            && is_punct(trees.get(index - 1), '!')
        {
            continue;
        }
        let (start, mut segments, dollar_crate, meta_prefix, associated_on_type) =
            extract_path_prefix(&trees, index, &name);
        if associated_on_type {
            continue;
        }
        if meta_prefix {
            return Some(name);
        }
        let absolute = !dollar_crate
            && start >= 2
            && is_punct(trees.get(start - 1), ':')
            && is_punct(trees.get(start - 2), ':')
            && !matches!(trees.get(start - 3), Some(TokenTree::Punct(p)) if p.as_char() == '>')
            && !matches!(trees.get(start - 3), Some(TokenTree::Ident(_)))
            && !matches!(trees.get(start - 3), Some(TokenTree::Group(_)));
        segments.reverse();
        if dollar_crate {
            segments.insert(0, "crate".to_owned());
        }
        let Ok(path) = build_path(absolute, &segments) else {
            return Some(name);
        };
        match context {
            Context::Foreign => {
                if foreign_occurrence_names(resolver, &path, &segments, target) {
                    return Some(name);
                }
            }
            Context::Wire {
                relative,
                scope,
                kind,
                in_function,
            } => {
                if wire_occurrence_names(
                    resolver,
                    relative,
                    scope,
                    kind,
                    in_function,
                    &path,
                    absolute,
                    dollar_crate,
                    &segments,
                    target,
                ) {
                    return Some(name);
                }
            }
        }
    }
    None
}

fn extract_path_prefix(
    trees: &[TokenTree],
    index: usize,
    name: &str,
) -> (usize, Vec<String>, bool, bool, bool) {
    let mut start = index;
    let mut segments = vec![name.to_owned()];
    let mut dollar_crate = false;
    let mut meta_prefix = false;
    let mut associated_on_type = false;
    while start >= 3 && is_punct(trees.get(start - 1), ':') && is_punct(trees.get(start - 2), ':') {
        match &trees[start - 3] {
            TokenTree::Ident(prev) => {
                if start >= 4 && is_punct(trees.get(start - 4), '$') {
                    if prev == "crate" {
                        dollar_crate = true;
                        start -= 4;
                    } else {
                        meta_prefix = true;
                    }
                    break;
                }
                segments.push(prev.to_string());
                start -= 3;
            }
            TokenTree::Punct(p) if p.as_char() == '>' => {
                associated_on_type = true;
                break;
            }
            _ => break,
        }
    }
    (
        start,
        segments,
        dollar_crate,
        meta_prefix,
        associated_on_type,
    )
}

#[expect(clippy::too_many_arguments)]
fn wire_occurrence_names(
    resolver: &DeclarationResolver,
    relative: &str,
    scope: &[String],
    kind: TreeKind,
    in_function: bool,
    path: &syn::Path,
    absolute: bool,
    dollar_crate: bool,
    segments: &[String],
    target: &Declaration,
) -> bool {
    let qualified = segments.len() >= 2 || absolute || dollar_crate;
    if qualified {
        if let Some((path, scope, name)) = resolver.resolve_across_crates(relative, scope, path) {
            return Declaration { path, scope, name } == *target;
        }
        if resolver.is_external(relative, scope, path) {
            return false;
        }
        if has_non_module_prefix(resolver, relative, scope, absolute, segments) {
            return false;
        }
        return true;
    }
    if kind == TreeKind::Definition && !in_function {
        return true;
    }
    if let Some((path, scope, name)) = resolver.resolve_across_crates(relative, scope, path) {
        return Declaration { path, scope, name } == *target;
    }
    if resolver.is_external(relative, scope, path) {
        return false;
    }
    if resolver.resolves_to_non_module(relative, scope, path) {
        return false;
    }
    true
}

fn foreign_occurrence_names(
    resolver: &DeclarationResolver,
    path: &syn::Path,
    segments: &[String],
    target: &Declaration,
) -> bool {
    let Some(first) = segments.first() else {
        return true;
    };
    if matches!(
        first.as_str(),
        "cadmpeg_ir" | "cadmpeg_core" | "cadmpeg_asm"
    ) && segments.len() >= 2
    {
        if let Some((path, scope, name)) = resolver.resolve_wire_crate_qualified(path) {
            return Declaration { path, scope, name } == *target;
        }
        for len in 2..segments.len() {
            if let Ok(prefix) = build_path(false, &segments[..len]) {
                if resolver.wire_crate_qualified_non_module(&prefix) {
                    return false;
                }
            }
        }
    }
    true
}

fn has_non_module_prefix(
    resolver: &DeclarationResolver,
    relative: &str,
    scope: &[String],
    absolute: bool,
    segments: &[String],
) -> bool {
    for len in 1..segments.len() {
        let Ok(prefix) = build_path(absolute, &segments[..len]) else {
            continue;
        };
        if resolver.resolves_to_non_module(relative, scope, &prefix) {
            return true;
        }
    }
    false
}

fn build_path(absolute: bool, segments: &[String]) -> Result<syn::Path, ()> {
    let joined = segments.join("::");
    let text = if absolute {
        format!("::{joined}")
    } else {
        joined
    };
    syn::parse_str(&text).map_err(|_| ())
}

fn is_punct(tree: Option<&TokenTree>, wanted: char) -> bool {
    matches!(tree, Some(TokenTree::Punct(punct)) if punct.as_char() == wanted)
}
