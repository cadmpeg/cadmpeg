// SPDX-License-Identifier: Apache-2.0
//! `#[derive(Identities)]`: the walks over the identities and the numbers of a
//! CADIR record, from its declaration.
//!
//! The expansion names the fields for the macros of
//! `cadmpeg_ir::identity_rewrite`, which hold the code of the walks. The
//! derive therefore works in `cadmpeg-ir` only.

use proc_macro::{Delimiter, TokenStream, TokenTree};

use super::attrs::{split, unwrapped};
use super::structural::{skip_attributes, skip_visibility};
use super::tagged::{closing_angle, default_at};

pub(super) fn derive(input: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let keyword = tokens
        .iter()
        .position(|token| {
            matches!(unwrapped(token), TokenTree::Ident(ident)
                if ["struct", "enum"].contains(&&*ident.to_string()))
        })
        .ok_or("Identities walks a struct or an enum")?;
    let Some(TokenTree::Ident(name)) = tokens.get(keyword + 1).map(unwrapped) else {
        return Err("Identities cannot read the type's name".to_owned());
    };
    let name = name.to_string();
    let mut at = keyword + 2;
    let (mut arguments, mut bounds) = (String::new(), String::new());
    if matches!(tokens.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == '<') {
        let end = closing_angle(&tokens, at)
            .map_err(|_| format!("Identities cannot read the generic parameters of {name}"))?;
        (arguments, bounds) = generics(&name, &tokens[at + 1..end])?;
        at = end + 1;
    }
    if marked(&tokens[..keyword], "none") {
        return Ok(format!("rewrite_scalar!({name}{arguments});"));
    }
    let body = tokens[at..].iter().find_map(|token| match token {
        TokenTree::Group(group) if group.delimiter() != Delimiter::Bracket => Some(group),
        _ => None,
    });
    let Some(body) = body else {
        return Err(format!("{name} holds nothing; state `#[identities(none)]`"));
    };
    let inside: Vec<TokenTree> = body.stream().into_iter().collect();
    if tokens[keyword].to_string() == "enum" {
        let variants = split(&inside, false)
            .into_iter()
            .map(|part| variant(&name, part))
            .collect::<Result<Vec<_>, _>>()?;
        return Ok(format!(
            "rewrite_enum!({name}{arguments}, [{bounds}]; {{ {} }});",
            variants.join(", ")
        ));
    }
    if body.delimiter() == Delimiter::Parenthesis {
        return Ok(format!(
            "rewrite_record!({name}{arguments}, [{bounds}]; ({}));",
            positions(&inside).join(", ")
        ));
    }
    let (kept, walked): (Vec<_>, Vec<_>) = named(&name, &inside)?
        .into_iter()
        .partition(|(_, literal)| *literal);
    let list = |fields: Vec<(String, bool)>| {
        let names: Vec<_> = fields.into_iter().map(|(name, _)| name).collect();
        names.join(", ")
    };
    let literal = if kept.is_empty() {
        String::new()
    } else {
        format!("; literal {{ {} }}", list(kept))
    };
    Ok(format!(
        "rewrite_record!({name}{arguments}, [{bounds}]; {{ {} }}{literal});",
        list(walked)
    ))
}

fn variant(owner: &str, tokens: &[TokenTree]) -> Result<String, String> {
    let mut at = 0;
    skip_attributes(tokens, &mut at, "Identities")?;
    let Some(TokenTree::Ident(name)) = tokens.get(at).map(unwrapped) else {
        return Err(format!("Identities cannot read a variant of {owner}"));
    };
    let Some(TokenTree::Group(group)) = tokens.get(at + 1) else {
        return Ok(name.to_string());
    };
    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
    if group.delimiter() == Delimiter::Parenthesis {
        return Ok(format!("{name}({})", positions(&inside).join(", ")));
    }
    let fields = named(owner, &inside)?;
    if fields.iter().any(|(_, literal)| *literal) {
        return Err(format!(
            "{owner}::{name}: a named field of a variant is always walked; move the fields into a record"
        ));
    }
    let names: Vec<_> = fields.into_iter().map(|(name, _)| name).collect();
    Ok(format!("{name} {{ {} }}", names.join(", ")))
}

/// The bindings of a tuple. The macros keep one named `literal` as it is.
fn positions(tokens: &[TokenTree]) -> Vec<String> {
    split(tokens, true)
        .into_iter()
        .enumerate()
        .map(|(index, part)| {
            if marked(part, "literal") {
                "literal".to_owned()
            } else {
                format!("field{index}")
            }
        })
        .collect()
}

fn named(owner: &str, tokens: &[TokenTree]) -> Result<Vec<(String, bool)>, String> {
    split(tokens, true)
        .into_iter()
        .map(|part| {
            let mut at = 0;
            skip_attributes(part, &mut at, "Identities")?;
            skip_visibility(part, &mut at);
            match part.get(at).map(unwrapped) {
                Some(TokenTree::Ident(name)) => Ok((name.to_string(), marked(part, "literal"))),
                _ => Err(format!("Identities cannot read a field of {owner}")),
            }
        })
        .collect()
}

/// Whether an attribute `#[identities(word)]` is at the top of `tokens`.
fn marked(tokens: &[TokenTree], word: &str) -> bool {
    tokens.windows(2).any(|pair| {
        let [TokenTree::Punct(hash), TokenTree::Group(attribute)] = pair else {
            return false;
        };
        let meta: Vec<_> = attribute.stream().into_iter().collect();
        matches!(meta.as_slice(), [TokenTree::Ident(name), TokenTree::Group(stated)]
            if hash.as_char() == '#'
                && name.to_string() == "identities"
                && stated.stream().to_string() == word)
    })
}

fn generics(owner: &str, tokens: &[TokenTree]) -> Result<(String, String), String> {
    let (mut arguments, mut bounds) = (Vec::new(), Vec::new());
    for part in split(tokens, true) {
        let part = &part[..default_at(part).unwrap_or(part.len())];
        let Some(TokenTree::Ident(name)) = part.first().map(unwrapped) else {
            return Err(format!(
                "Identities reads type parameters only; {owner} has another"
            ));
        };
        arguments.push(name.to_string());
        bounds.push(part.iter().cloned().collect::<TokenStream>().to_string());
    }
    Ok((format!("<{}>", arguments.join(", ")), bounds.join(", ")))
}
