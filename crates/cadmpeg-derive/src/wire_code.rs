// SPDX-License-Identifier: Apache-2.0
//! `#[derive(WireCode)]`: generates ordinal/wire-code accessors, `From<Self>`,
//! and `TryFrom<Wire>` for data-free enums.
//!
//! Container attribute: `#[wire(repr = T, ...)]`
//! - `repr = T` (required): wire/ordinal type (`u8`, `u32`, `usize`, `char`, ...).
//! - `start = N` (optional): sequential integer codes starting at `N`.
//! - `method = ident` (optional): generates `<vis> const fn <ident>(self) -> T`.
//! - `try_from = U` (optional): input type for `TryFrom<U>` (defaults to `repr`).
//! - `error = "..."` (optional): generates `TryFrom` with `Error = &'static str`.
//! - `error_fmt = "..."` (optional): generates `TryFrom` with `Error = String`
//!   using `format!("...")` where the input binding is `value`.
//!
//! Each variant's code comes from `#[wire(code = lit)]`, its explicit `= expr`
//! discriminant, or the sequence started by `start = N`. `From<Self> for T` is
//! generated when `error`/`error_fmt` is present and `try_from` equals `repr`
//! (or is omitted).

use proc_macro::{Delimiter, TokenStream, TokenTree};

use super::attrs::{items, outer_attrs, unwrapped};

const NAME: &str = "WireCode";

enum ErrorSpec {
    Static(String),
    Formatted(String),
}

#[derive(Default)]
struct Config {
    repr: Option<String>,
    start: Option<u128>,
    method: Option<String>,
    try_from: Option<String>,
    error: Option<ErrorSpec>,
}

struct WireVariant {
    name: String,
    code: String,
}

pub(super) fn derive(input: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut at = 0;
    let wire_attrs = outer_attrs(&tokens, &mut at, "wire", NAME)?;
    let config = parse_config(wire_attrs)?;
    let repr = config
        .repr
        .as_deref()
        .ok_or_else(|| format!("{NAME} requires `#[wire(repr = ...)]`"))?;
    let enum_pos = tokens[at..].iter().position(|token| {
        matches!(unwrapped(token), TokenTree::Ident(ident)
            if matches!(ident.to_string().as_str(), "enum" | "struct" | "union"))
    });
    let Some(offset) = enum_pos else {
        return Err(format!("{NAME} derives conversions for a data-free enum"));
    };
    let vis_tokens: TokenStream = tokens[at..at + offset].iter().cloned().collect();
    let vis = vis_tokens.to_string();
    at += offset;
    if tokens[at].to_string() != "enum" {
        return Err(format!("{NAME} derives conversions for a data-free enum"));
    }
    let name = match tokens.get(at + 1).map(unwrapped) {
        Some(TokenTree::Ident(ident)) => ident.to_string(),
        _ => return Err(format!("{NAME} cannot read the enum's name")),
    };
    let body = match tokens.get(at + 2) {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => group.stream(),
        _ => {
            return Err(format!(
                "{NAME} requires a non-generic enum body; {name} has none"
            ))
        }
    };
    let variants = parse_variants(&name, body, config.start)?;
    Ok(expand(&name, &vis, repr, &config, &variants))
}

fn parse_config(attrs: Vec<(String, TokenStream)>) -> Result<Config, String> {
    if attrs.is_empty() {
        return Err(format!("{NAME} requires a `#[wire(...)]` attribute"));
    }
    let mut config = Config::default();
    for (_, stream) in attrs {
        for item in items(stream, NAME)? {
            let value = item
                .value
                .ok_or_else(|| format!("{NAME} expects a value for `{}`", item.key))?;
            let text = unwrapped(&value).to_string();
            match item.key.as_str() {
                "repr" => config.repr = Some(text),
                "method" => config.method = Some(text),
                "try_from" => config.try_from = Some(text),
                "start" => {
                    config.start = Some(parse_uint(&text).ok_or_else(|| {
                        format!("{NAME} expects an integer literal for `start`, got `{text}`")
                    })?);
                }
                "error" => {
                    if config.error.is_some() {
                        return Err(format!(
                            "{NAME} accepts at most one of `error` or `error_fmt`"
                        ));
                    }
                    config.error = Some(ErrorSpec::Static(text));
                }
                "error_fmt" => {
                    if config.error.is_some() {
                        return Err(format!(
                            "{NAME} accepts at most one of `error` or `error_fmt`"
                        ));
                    }
                    config.error = Some(ErrorSpec::Formatted(text));
                }
                other => return Err(format!("{NAME} does not recognize `wire({other})`")),
            }
        }
    }
    Ok(config)
}

fn parse_uint(raw: &str) -> Option<u128> {
    let clean = raw.replace('_', "");
    if let Some(hex) = clean
        .strip_prefix("0x")
        .or_else(|| clean.strip_prefix("0X"))
    {
        u128::from_str_radix(hex, 16).ok()
    } else if let Some(bin) = clean
        .strip_prefix("0b")
        .or_else(|| clean.strip_prefix("0B"))
    {
        u128::from_str_radix(bin, 2).ok()
    } else if let Some(oct) = clean
        .strip_prefix("0o")
        .or_else(|| clean.strip_prefix("0O"))
    {
        u128::from_str_radix(oct, 8).ok()
    } else {
        clean.parse().ok()
    }
}

fn parse_variants(
    owner: &str,
    body: TokenStream,
    start: Option<u128>,
) -> Result<Vec<WireVariant>, String> {
    let tokens: Vec<TokenTree> = body.into_iter().collect();
    let mut found = Vec::new();
    let mut next = start;
    let mut at = 0;
    while at < tokens.len() {
        let variant_attrs = outer_attrs(&tokens, &mut at, "wire", NAME)?;
        let mut attr_code = None;
        for (_, stream) in variant_attrs {
            for item in items(stream, NAME)? {
                if item.key != "code" {
                    return Err(format!(
                        "{NAME} does not recognize variant attribute `wire({})`",
                        item.key
                    ));
                }
                let value = item
                    .value
                    .ok_or_else(|| format!("{NAME} expects a value for `code`"))?;
                attr_code = Some(unwrapped(&value).to_string());
            }
        }
        let name = match tokens.get(at).map(unwrapped) {
            Some(TokenTree::Ident(ident)) => ident.to_string(),
            _ => return Err(format!("{NAME} cannot read a variant of {owner}")),
        };
        at += 1;
        let mut disc = None;
        match tokens.get(at) {
            Some(TokenTree::Group(_)) => {
                return Err(format!(
                    "{NAME} reads a data-free enum; {owner}::{name} holds data"
                ));
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == '=' => {
                at += 1;
                let expr_start = at;
                while at < tokens.len() {
                    let is_comma =
                        matches!(&tokens[at], TokenTree::Punct(punct) if punct.as_char() == ',');
                    if is_comma {
                        break;
                    }
                    at += 1;
                }
                let expr: TokenStream = tokens[expr_start..at].iter().cloned().collect();
                disc = Some(expr.to_string());
                if at < tokens.len() {
                    at += 1;
                }
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => {
                at += 1;
            }
            None => {}
            Some(_) => return Err(format!("{NAME} cannot read {owner}::{name}")),
        }
        let code = match (attr_code, disc, next) {
            (Some(_), Some(_), _) => {
                return Err(format!(
                    "{NAME}: {owner}::{name} has both `#[wire(code = ...)]` and a discriminant"
                ));
            }
            (Some(code), None, _) | (None, Some(code), _) => {
                if let Some(n) = parse_uint(&code) {
                    next = n.checked_add(1);
                }
                code
            }
            (None, None, Some(n)) => {
                next = n.checked_add(1);
                n.to_string()
            }
            (None, None, None) => {
                return Err(format!(
                    "{NAME}: {owner}::{name} needs `#[wire(code = ...)]`, a discriminant, or `start = ...`"
                ));
            }
        };
        found.push(WireVariant { name, code });
    }
    if found.is_empty() {
        return Err(format!("{NAME} requires at least one variant on {owner}"));
    }
    Ok(found)
}

fn expand(name: &str, vis: &str, repr: &str, config: &Config, variants: &[WireVariant]) -> String {
    let mut to_arms = String::new();
    let mut from_arms = String::new();
    for variant in variants {
        for piece in [name, "::", &variant.name, " => ", &variant.code, ","] {
            to_arms.push_str(piece);
        }
        for piece in [
            variant.code.as_str(),
            " => ::core::result::Result::Ok(Self::",
            &variant.name,
            "),",
        ] {
            from_arms.push_str(piece);
        }
    }
    let mut parts = Vec::new();
    if let Some(method) = &config.method {
        let prefix = if vis.is_empty() {
            String::new()
        } else {
            format!("{vis} ")
        };
        parts.push(format!(
            "#[automatically_derived]
impl {name} {{
    /// Returns the wire code or ordinal of this variant.
    #[inline]
    #[must_use]
    {prefix}const fn {method}(self) -> {repr} {{
        match self {{ {to_arms} }}
    }}
}}"
        ));
    }
    if let Some(error) = &config.error {
        let try_from = config.try_from.as_deref().unwrap_or(repr);
        if try_from == repr {
            let body = config.method.as_ref().map_or_else(
                || format!("match value {{ {to_arms} }}"),
                |m| format!("value.{m}()"),
            );
            parts.push(format!(
                "#[automatically_derived]
impl ::core::convert::From<{name}> for {repr} {{
    #[inline]
    fn from(value: {name}) -> Self {{ {body} }}
}}"
            ));
        }
        let (error_type, err_expr) = match error {
            ErrorSpec::Static(msg) => ("&'static str", msg.clone()),
            ErrorSpec::Formatted(fmt) => {
                ("::std::string::String", format!("::std::format!({fmt})"))
            }
        };
        parts.push(format!(
            "#[automatically_derived]
impl ::core::convert::TryFrom<{try_from}> for {name} {{
    type Error = {error_type};
    #[inline]
    fn try_from(value: {try_from}) -> ::core::result::Result<Self, Self::Error> {{
        match value {{ {from_arms} _ => ::core::result::Result::Err({err_expr}), }}
    }}
}}"
        ));
    }
    parts.join("\n")
}
