// SPDX-License-Identifier: Apache-2.0
//! `#[derive(StructuralOrd)]`: the derived structural order of
//! `docs/cadir-v11.md` §2.5, as `cadmpeg_ir::structural_order::StructuralOrd`.
//!
//! A struct compares its fields in declared order and an enum its variants in
//! declared order, then the payload's fields in declared order. A field that
//! serde never writes (`#[serde(skip)]`, `#[serde(skip_serializing)]`) is not
//! part of the value and is not compared. Each type parameter is bounded by
//! the trait.

use proc_macro::{Delimiter, Spacing, TokenStream, TokenTree};

use super::attrs::{outer_attrs, outer_serde_attrs, split, unwrapped};
use super::tagged::{closing_angle, default_at};

const TRAIT: &str = "::cadmpeg_ir::structural_order::StructuralOrd";

struct Item {
    name: String,
    declared: String,
    arguments: String,
    clause: String,
    body: Body,
}

enum Body {
    Struct(Fields),
    Enum(Vec<(String, Fields)>),
}

enum Fields {
    Unit,
    Named(Vec<Option<String>>),
    Tuple(Vec<bool>),
}

pub(super) fn derive(input: TokenStream) -> Result<String, String> {
    parse(input, TRAIT, "StructuralOrd", false).map(|item| expand(&item))
}

pub(super) fn derive_nodes(input: TokenStream) -> Result<String, String> {
    const ZERO: &str = "::cadmpeg_ir::nodes::Nodes";
    let mut item = parse(input.clone(), ZERO, "Nodes", true)?;
    let parameters: Vec<_> = item
        .arguments
        .trim_matches(['<', '>'])
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    let (predicates, paths) = explicit_bounds(input.clone())?;
    for path in associated_types(input, &parameters)
        .into_iter()
        .chain(paths)
    {
        item.clause.push_str(&path);
        item.clause.push_str(": ");
        item.clause.push_str(ZERO);
        item.clause.push(',');
    }
    for predicate in predicates {
        item.clause.push_str(&predicate);
        item.clause.push(',');
    }
    Ok(expand_nodes(&item, ZERO))
}

/// The parts of `#[nodes(..)]`: whole predicates, such as `Q: Serialize`,
/// and paths that only need `Nodes`.
fn explicit_bounds(input: TokenStream) -> Result<(Vec<String>, Vec<String>), String> {
    let tokens: Vec<_> = input.into_iter().collect();
    let (mut predicates, mut paths) = (Vec::new(), Vec::new());
    for (_, arguments) in outer_attrs(&tokens, &mut 0, "nodes", "Nodes")? {
        let arguments: Vec<_> = arguments.into_iter().collect();
        for part in split(&arguments, true) {
            let predicate = matches!(part.get(1), Some(TokenTree::Punct(colon))
                if colon.as_char() == ':' && colon.spacing() == Spacing::Alone);
            let text = part.iter().cloned().collect::<TokenStream>().to_string();
            if predicate {
                predicates.push(text);
            } else {
                paths.push(text);
            }
        }
    }
    Ok((predicates, paths))
}

fn associated_types(input: TokenStream, parameters: &[&str]) -> std::collections::BTreeSet<String> {
    let mut result = std::collections::BTreeSet::new();
    let mut pending = vec![input];
    while let Some(stream) = pending.pop() {
        let tokens: Vec<_> = stream.into_iter().collect();
        for window in tokens.windows(4) {
            if let [TokenTree::Ident(base), TokenTree::Punct(first), TokenTree::Punct(second), TokenTree::Ident(item)] =
                window
            {
                if parameters.contains(&base.to_string().as_str())
                    && first.as_char() == ':'
                    && second.as_char() == ':'
                {
                    result.insert(format!("{base}::{item}"));
                }
            }
        }
        pending.extend(tokens.into_iter().filter_map(|token| match token {
            TokenTree::Group(group) => Some(group.stream()),
            _ => None,
        }));
    }
    result
}

fn parse(
    input: TokenStream,
    trait_name: &str,
    macro_name: &str,
    include_skipped: bool,
) -> Result<Item, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut at = 0;
    skip_attributes(&tokens, &mut at, macro_name)?;
    let keyword = tokens[at..].iter().position(|token| {
        matches!(unwrapped(token), TokenTree::Ident(ident)
            if ["enum", "struct", "union"].contains(&&*ident.to_string()))
    });
    let Some(offset) = keyword else {
        return Err(format!("{macro_name} derives a struct or an enum"));
    };
    at += offset;
    let keyword = tokens[at].to_string();
    if keyword == "union" {
        return Err(format!("{macro_name} derives a struct or an enum"));
    }
    at += 1;
    let name = match tokens.get(at).map(unwrapped) {
        Some(TokenTree::Ident(ident)) => ident.to_string(),
        _ => return Err(format!("{macro_name} cannot read the type's name")),
    };
    at += 1;
    let (mut declared, mut arguments) = (String::new(), String::new());
    if matches!(tokens.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == '<') {
        let end = closing_angle(&tokens, at)
            .map_err(|_| format!("{macro_name} cannot read the generic parameters of {name}"))?;
        (declared, arguments) =
            generics(&name, &tokens[at + 1..end], Some(trait_name), macro_name)?;
        at = end + 1;
    }
    let rest = &tokens[at..];
    let Some((position, group)) =
        rest.iter()
            .enumerate()
            .find_map(|(position, token)| match token {
                TokenTree::Group(group)
                    if matches!(group.delimiter(), Delimiter::Brace | Delimiter::Parenthesis) =>
                {
                    Some((position, group))
                }
                _ => None,
            })
    else {
        let clause = clause(before_semicolon(rest));
        return Ok(Item {
            name,
            declared,
            arguments,
            clause,
            body: Body::Struct(Fields::Unit),
        });
    };
    let clause = if group.delimiter() == Delimiter::Brace {
        clause(&rest[..position])
    } else {
        clause(before_semicolon(&rest[position + 1..]))
    };
    let body = if keyword == "enum" {
        Body::Enum(variants(
            &name,
            group.stream(),
            macro_name,
            include_skipped,
        )?)
    } else if group.delimiter() == Delimiter::Brace {
        Body::Struct(named(&name, group.stream(), macro_name, include_skipped)?)
    } else {
        Body::Struct(tuple(&name, group.stream(), macro_name, include_skipped)?)
    };
    Ok(Item {
        name,
        declared,
        arguments,
        clause,
        body,
    })
}

fn before_semicolon(tokens: &[TokenTree]) -> &[TokenTree] {
    tokens.split_last().map_or(tokens, |(_, head)| head)
}

pub(super) fn clause(tokens: &[TokenTree]) -> String {
    match tokens.split_first() {
        Some((TokenTree::Ident(keyword), predicates)) if keyword.to_string() == "where" => {
            let text = predicates
                .iter()
                .cloned()
                .collect::<TokenStream>()
                .to_string();
            let text = text.trim().trim_end_matches(',').to_owned();
            if text.is_empty() {
                text
            } else {
                format!("{text},")
            }
        }
        _ => String::new(),
    }
}

pub(super) fn generics(
    owner: &str,
    tokens: &[TokenTree],
    trait_name: Option<&str>,
    macro_name: &str,
) -> Result<(String, String), String> {
    let mut declared = Vec::new();
    let mut arguments = Vec::new();
    for part in split(tokens, true) {
        let end = default_at(part).unwrap_or(part.len());
        let part = &part[..end];
        let text = part.iter().cloned().collect::<TokenStream>().to_string();
        match part.first().map(unwrapped) {
            Some(TokenTree::Punct(punct)) if punct.as_char() == '\'' => {
                let Some(TokenTree::Ident(lifetime)) = part.get(1).map(unwrapped) else {
                    return Err(format!("{macro_name} cannot read a lifetime of {owner}"));
                };
                arguments.push(format!("'{lifetime}"));
                declared.push(text);
            }
            Some(TokenTree::Ident(keyword)) if keyword.to_string() == "const" => {
                let Some(TokenTree::Ident(constant)) = part.get(1).map(unwrapped) else {
                    return Err(format!(
                        "{macro_name} cannot read a const parameter of {owner}"
                    ));
                };
                arguments.push(constant.to_string());
                declared.push(text);
            }
            Some(TokenTree::Ident(parameter)) => {
                arguments.push(parameter.to_string());
                declared.push(match trait_name {
                    None => text,
                    Some(bound) if part.len() > 1 => format!("{text} + {bound}"),
                    Some(bound) => format!("{parameter}: {bound}"),
                });
            }
            _ => {
                return Err(format!(
                    "{macro_name} cannot read a generic parameter of {owner}"
                ))
            }
        }
    }
    Ok((
        format!("<{}>", declared.join(", ")),
        format!("<{}>", arguments.join(", ")),
    ))
}

/// Advances `at` past the outer attributes at `tokens[*at..]` and returns
/// whether one of them is a serde argument that leaves the item unwritten.
pub(super) fn skip_attributes(
    tokens: &[TokenTree],
    at: &mut usize,
    macro_name: &str,
) -> Result<bool, String> {
    let serde = outer_serde_attrs(tokens, at, macro_name)?;
    Ok(serde.into_iter().flat_map(|attr| attr.items).any(|item| {
        item.value.is_none() && matches!(item.key.as_str(), "skip" | "skip_serializing")
    }))
}

pub(super) fn skip_visibility(tokens: &[TokenTree], at: &mut usize) {
    if matches!(tokens.get(*at).map(unwrapped), Some(TokenTree::Ident(ident)) if ident.to_string() == "pub")
    {
        *at += 1;
        if matches!(tokens.get(*at), Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis)
        {
            *at += 1;
        }
    }
}

fn named(
    owner: &str,
    stream: TokenStream,
    macro_name: &str,
    include_skipped: bool,
) -> Result<Fields, String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut found = Vec::new();
    for part in split(&tokens, true) {
        let mut at = 0;
        let skipped = skip_attributes(part, &mut at, macro_name)?;
        skip_visibility(part, &mut at);
        let name = match part.get(at).map(unwrapped) {
            Some(TokenTree::Ident(ident)) => ident.to_string(),
            _ => return Err(format!("{macro_name} cannot read a field of {owner}")),
        };
        if !matches!(part.get(at + 1), Some(TokenTree::Punct(punct)) if punct.as_char() == ':') {
            return Err(format!("{macro_name} cannot read {owner}::{name}"));
        }
        found.push((include_skipped || !skipped).then_some(name));
    }
    Ok(Fields::Named(found))
}

fn tuple(
    owner: &str,
    stream: TokenStream,
    macro_name: &str,
    include_skipped: bool,
) -> Result<Fields, String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut found = Vec::new();
    for part in split(&tokens, true) {
        let mut at = 0;
        let skipped = skip_attributes(part, &mut at, macro_name)?;
        skip_visibility(part, &mut at);
        if at >= part.len() {
            return Err(format!("{macro_name} cannot read a field of {owner}"));
        }
        found.push(include_skipped || !skipped);
    }
    Ok(Fields::Tuple(found))
}

fn variants(
    owner: &str,
    body: TokenStream,
    macro_name: &str,
    include_skipped: bool,
) -> Result<Vec<(String, Fields)>, String> {
    let tokens: Vec<TokenTree> = body.into_iter().collect();
    let mut found = Vec::new();
    for part in split(&tokens, false) {
        let mut at = 0;
        skip_attributes(part, &mut at, macro_name)?;
        let name = match part.get(at).map(unwrapped) {
            Some(TokenTree::Ident(ident)) => ident.to_string(),
            _ => return Err(format!("{macro_name} cannot read a variant of {owner}")),
        };
        let fields = match part.get(at + 1) {
            Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => {
                named(owner, group.stream(), macro_name, include_skipped)?
            }
            Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Parenthesis => {
                tuple(owner, group.stream(), macro_name, include_skipped)?
            }
            _ => Fields::Unit,
        };
        found.push((name, fields));
    }
    Ok(found)
}

fn chain(pairs: &[(String, String)]) -> String {
    let links: Vec<String> = pairs
        .iter()
        .map(|(left, right)| format!(".then_with(|| {TRAIT}::structural_cmp({left}, {right}))"))
        .collect();
    format!("::core::cmp::Ordering::Equal{}", links.concat())
}

fn pattern(path: &str, fields: &Fields, prefix: &str) -> (String, Vec<String>) {
    match fields {
        Fields::Unit => (path.to_owned(), Vec::new()),
        Fields::Named(names) => {
            let mut bound = Vec::new();
            let mut parts = Vec::new();
            for (index, name) in names.iter().enumerate() {
                if let Some(name) = name {
                    let binding = format!("{prefix}{index}");
                    parts.push(format!("{name}: {binding}"));
                    bound.push(binding);
                }
            }
            parts.push("..".to_owned());
            (format!("{path} {{ {} }}", parts.join(", ")), bound)
        }
        Fields::Tuple(written) => {
            let mut bound = Vec::new();
            let mut parts = Vec::new();
            for (index, written) in written.iter().enumerate() {
                if *written {
                    let binding = format!("{prefix}{index}");
                    parts.push(binding.clone());
                    bound.push(binding);
                } else {
                    parts.push("_".to_owned());
                }
            }
            (format!("{path}({})", parts.join(", ")), bound)
        }
    }
}

fn wildcard(path: &str, fields: &Fields) -> String {
    match fields {
        Fields::Unit => path.to_owned(),
        Fields::Named(_) => format!("{path} {{ .. }}"),
        Fields::Tuple(_) => format!("{path}(..)"),
    }
}

fn expand(item: &Item) -> String {
    let Item {
        name,
        declared,
        arguments,
        clause,
        body,
    } = item;
    let (other, comparison) = match body {
        Body::Struct(fields) => {
            let pairs: Vec<(String, String)> = match fields {
                Fields::Unit => Vec::new(),
                Fields::Named(names) => names
                    .iter()
                    .flatten()
                    .map(|name| (format!("&self.{name}"), format!("&__other.{name}")))
                    .collect(),
                Fields::Tuple(written) => written
                    .iter()
                    .enumerate()
                    .filter(|(_, written)| **written)
                    .map(|(index, _)| (format!("&self.{index}"), format!("&__other.{index}")))
                    .collect(),
            };
            let other = if pairs.is_empty() { "_" } else { "__other" };
            (other, chain(&pairs))
        }
        Body::Enum(variants) => {
            let mut arms: Vec<String> = variants
                .iter()
                .map(|(variant, fields)| {
                    let path = format!("Self::{variant}");
                    let (left, bound) = pattern(&path, fields, "__left_");
                    let (right, _) = pattern(&path, fields, "__right_");
                    let pairs: Vec<(String, String)> = bound
                        .iter()
                        .map(|left| (left.clone(), left.replacen("__left_", "__right_", 1)))
                        .collect();
                    format!("({left}, {right}) => {},", chain(&pairs))
                })
                .collect();
            if variants.len() > 1 {
                let ranks: Vec<String> = variants
                    .iter()
                    .enumerate()
                    .map(|(rank, (variant, fields))| {
                        format!(
                            "{} => {rank}_usize,",
                            wildcard(&format!("Self::{variant}"), fields)
                        )
                    })
                    .collect();
                arms.push(format!(
                    "_ => {{ let __rank = |__value: &Self| -> usize {{ match __value {{ {} }} }}; \
                     __rank(self).cmp(&__rank(__other)) }}",
                    ranks.concat()
                ));
            }
            (
                "__other",
                format!("match (self, __other) {{ {} }}", arms.concat()),
            )
        }
    };
    let clause = if clause.is_empty() {
        String::new()
    } else {
        format!("where {clause}")
    };
    format!(
        r"
#[automatically_derived]
impl{declared} {TRAIT} for {name}{arguments} {clause} {{
    fn structural_cmp(&self, {other}: &Self) -> ::core::cmp::Ordering {{
        {comparison}
    }}
}}
"
    )
}

/// `name` in `snake_case`, as serde writes a variant in a path.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for (at, letter) in name.trim_start_matches("r#").char_indices() {
        if at > 0 && letter.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(letter.to_ascii_lowercase());
    }
    out
}

fn expand_nodes(item: &Item, trait_name: &str) -> String {
    let Item {
        name,
        declared,
        arguments,
        clause,
        body,
    } = item;
    let arm = |path: &str, variant: Option<&str>, fields: &Fields, read: bool| {
        let (pat, bindings) = pattern(path, fields, "__value_");
        let names = match fields {
            Fields::Named(names) => names.iter().flatten().cloned().collect(),
            _ if bindings.len() > 1 => (0..bindings.len()).map(|at| at.to_string()).collect(),
            _ => Vec::new(),
        };
        let mut calls = String::new();
        let enter = |name: &str| format!("::cadmpeg_ir::nodes::Look::enter(__visit, &{name:?});");
        let leave = "::cadmpeg_ir::nodes::Look::leave(__visit);";
        if let (true, Some(variant)) = (read, variant) {
            calls.push_str(&enter(&snake(variant)));
        }
        for (at, binding) in bindings.iter().enumerate() {
            let name = names.get(at).filter(|_| read);
            if let Some(name) = name {
                calls.push_str(&enter(name.trim_start_matches("r#")));
            }
            let method = if read { "look" } else { "nodes" };
            for part in [trait_name, "::", method, "(", binding, ", __visit);"] {
                calls.push_str(part);
            }
            if name.is_some() {
                calls.push_str(leave);
            }
        }
        if read && variant.is_some() {
            calls.push_str(leave);
        }
        format!("{pat} => {{ {calls} }},")
    };
    let arms = |read: bool| match body {
        Body::Struct(fields) => ("self", arm("Self", None, fields, read)),
        Body::Enum(variants) if variants.is_empty() => ("*self", String::new()),
        Body::Enum(variants) => (
            "self",
            variants
                .iter()
                .map(|(variant, fields)| {
                    arm(&format!("Self::{variant}"), Some(variant), fields, read)
                })
                .collect(),
        ),
    };
    let (subject, changing) = arms(false);
    let (_, reading) = arms(true);
    let clause = if clause.is_empty() {
        String::new()
    } else {
        format!("where {clause}")
    };
    // An enum of names alone stands as its name where it keys a map.
    let key = match body {
        Body::Enum(variants)
            if !variants.is_empty()
                && variants
                    .iter()
                    .all(|(_, fields)| matches!(fields, Fields::Unit)) =>
        {
            let arms: String = variants
                .iter()
                .map(|(variant, _)| format!("Self::{variant} => {:?},", snake(variant)))
                .collect();
            format!("fn key(&self) -> ::core::option::Option<&str> {{ ::core::option::Option::Some(match self {{ {arms} }}) }}")
        }
        _ => String::new(),
    };
    format!("#[automatically_derived] impl{declared} {trait_name} for {name}{arguments} {clause} {{ fn fields<__V: ::cadmpeg_ir::nodes::Visit>(&mut self, __visit: &mut __V) {{ match {subject} {{ {changing} }} }} fn look_fields<__L: ::cadmpeg_ir::nodes::Look>(&self, __visit: &mut __L) {{ match {subject} {{ {reading} }} }} fn nodes<__V: ::cadmpeg_ir::nodes::Visit>(&mut self, __visit: &mut __V) {{ if ::cadmpeg_ir::nodes::Visit::node(__visit, self) {{ {trait_name}::fields(self, __visit) }} }} fn look<__L: ::cadmpeg_ir::nodes::Look>(&self, __visit: &mut __L) {{ if ::cadmpeg_ir::nodes::Look::node(__visit, self) {{ {trait_name}::look_fields(self, __visit) }} }} {key} }}")
}
