// SPDX-License-Identifier: Apache-2.0
//! Shared outer-attribute and token-list helpers for `cadmpeg-derive`.

use proc_macro::{Delimiter, Spacing, TokenStream, TokenTree};

pub(crate) struct Item {
    pub(crate) key: String,
    pub(crate) text: String,
    pub(crate) value: Option<TokenTree>,
}

pub(crate) struct SerdeAttr {
    pub(crate) raw: String,
    pub(crate) items: Vec<Item>,
}

pub(crate) fn transparent(stream: TokenStream) -> TokenStream {
    let mut tokens = stream.clone().into_iter();
    match (tokens.next(), tokens.next()) {
        (Some(TokenTree::Group(group)), None) if group.delimiter() == Delimiter::None => {
            transparent(group.stream())
        }
        _ => stream,
    }
}

pub(crate) fn unwrapped(token: &TokenTree) -> TokenTree {
    let mut tokens = transparent(token.clone().into()).into_iter();
    match (tokens.next(), tokens.next()) {
        (Some(only), None) => only,
        _ => token.clone(),
    }
}

pub(crate) fn split(tokens: &[TokenTree], angles: bool) -> Vec<&[TokenTree]> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let mut arrow = false;
    for (index, token) in tokens.iter().enumerate() {
        if let TokenTree::Punct(punct) = token {
            match punct.as_char() {
                '<' if angles => depth += 1,
                '>' if angles && !arrow && depth > 0 => depth -= 1,
                ',' if depth == 0 => {
                    parts.push(&tokens[start..index]);
                    start = index + 1;
                }
                _ => {}
            }
            arrow = punct.as_char() == '-' && punct.spacing() == Spacing::Joint;
        } else {
            arrow = false;
        }
    }
    parts.push(&tokens[start..]);
    parts.retain(|part| !part.is_empty());
    parts
}

pub(crate) fn items(stream: TokenStream, macro_name: &str) -> Result<Vec<Item>, String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut found = Vec::new();
    for part in split(&tokens, false) {
        let Some(TokenTree::Ident(key)) = part.first().map(unwrapped) else {
            return Err(format!("{macro_name} cannot read a serde argument"));
        };
        let value = match part {
            [_] => None,
            [_, TokenTree::Punct(punct), value] if punct.as_char() == '=' => Some(value.clone()),
            [_, group @ TokenTree::Group(_)] => Some(group.clone()),
            _ => return Err(format!("{macro_name} cannot read serde `{key}`")),
        };
        found.push(Item {
            key: key.to_string(),
            text: part.iter().cloned().collect::<TokenStream>().to_string(),
            value,
        });
    }
    Ok(found)
}

/// Reads the outer attributes at `tokens[*at..]`, advancing `at` past them, and
/// returns each `#[serde(...)]` attribute with its parsed top-level items.
pub(crate) fn outer_serde_attrs(
    tokens: &[TokenTree],
    at: &mut usize,
    macro_name: &str,
) -> Result<Vec<SerdeAttr>, String> {
    outer_attrs(tokens, at, "serde", macro_name)?
        .into_iter()
        .map(|(raw, arguments)| {
            Ok(SerdeAttr {
                raw,
                items: items(arguments, macro_name)?,
            })
        })
        .collect()
}

/// Reads the outer attributes at `tokens[*at..]`, advancing `at` past them, and
/// returns the text and the arguments of each `#[name(...)]` attribute. The
/// compiler expands `cfg` and `cfg_attr` before it calls a derive macro.
pub(crate) fn outer_attrs(
    tokens: &[TokenTree],
    at: &mut usize,
    name: &str,
    macro_name: &str,
) -> Result<Vec<(String, TokenStream)>, String> {
    let mut found = Vec::new();
    while matches!(tokens.get(*at), Some(TokenTree::Punct(punct)) if punct.as_char() == '#') {
        let Some(TokenTree::Group(group)) = tokens.get(*at + 1) else {
            return Err(format!("{macro_name} cannot read an attribute"));
        };
        if group.delimiter() != Delimiter::Bracket {
            return Err(format!("{macro_name} cannot read an attribute"));
        }
        *at += 2;
        let meta = transparent(group.stream());
        let mut parts = meta.clone().into_iter();
        if parts
            .next()
            .map(|token| unwrapped(&token).to_string())
            .as_deref()
            != Some(name)
        {
            continue;
        }
        match (parts.next().map(|token| unwrapped(&token)), parts.next()) {
            (Some(TokenTree::Group(arguments)), None)
                if arguments.delimiter() == Delimiter::Parenthesis =>
            {
                found.push((format!("#[{meta}]"), arguments.stream()));
            }
            _ => return Err(format!("{macro_name} cannot read a {name} attribute")),
        }
    }
    Ok(found)
}
