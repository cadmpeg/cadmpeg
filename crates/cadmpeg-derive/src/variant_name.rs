// SPDX-License-Identifier: Apache-2.0
//! The `VariantName` derive.

use crate::attrs;
use proc_macro::{Delimiter, TokenStream, TokenTree};

const MACRO: &str = "VariantName";

pub(crate) fn derive(input: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut at = 0;
    let mut outer = at;
    let serde = attrs::outer_serde_attrs(&tokens, &mut at, MACRO)?;
    let method = attrs::outer_attrs(&tokens, &mut outer, "variant_name", MACRO)?
        .first()
        .map_or_else(|| "as_str".to_owned(), |(_, name)| name.to_string());
    let rule = value(&serde, "rename_all");
    let keyword = tokens[at..]
        .iter()
        .position(|token| attrs::unwrapped(token).to_string() == "enum")
        .ok_or("VariantName derives the names of an enum")?;
    at += keyword + 1;
    let (Some(name), Some(TokenTree::Group(body))) = (tokens.get(at), tokens.get(at + 1)) else {
        return Err("VariantName reads an enum with no generic parameter".to_owned());
    };
    if body.delimiter() != Delimiter::Brace {
        return Err("VariantName reads an enum with no generic parameter".to_owned());
    }
    let variants: Vec<TokenTree> = body.stream().into_iter().collect();
    let mut arms = String::new();
    for part in attrs::split(&variants, false) {
        let mut at = 0;
        let serde = attrs::outer_serde_attrs(part, &mut at, MACRO)?;
        let (Some(variant), None) = (part.get(at), part.get(at + 1)) else {
            return Err(format!(
                "VariantName reads a data-free enum; {name} is not one"
            ));
        };
        let variant = variant.to_string();
        let written = match value(&serde, "rename") {
            Some(written) => written,
            None => renamed(&variant, rule.as_deref())?,
        };
        arms.extend(["Self::", &variant, " => ", &format!("{written:?}"), ","]);
    }
    Ok(format!(
        "#[automatically_derived]
        impl {name} {{
            /// The name serde writes for the variant.
            #[must_use]
            pub const fn {method}(self) -> &'static str {{
                match self {{ {arms} }}
            }}
        }}"
    ))
}

/// The string that serde's `key` states.
fn value(serde: &[attrs::SerdeAttr], key: &str) -> Option<String> {
    serde
        .iter()
        .flat_map(|attribute| &attribute.items)
        .find(|item| item.key == key)
        .and_then(|item| item.value.as_ref())
        .map(|value| value.to_string().trim_matches('"').to_owned())
}

/// Serde's `rename_all` of a variant.
fn renamed(variant: &str, rule: Option<&str>) -> Result<String, String> {
    let separated = |separator| {
        let mut written = String::new();
        for (position, letter) in variant.chars().enumerate() {
            if position > 0 && letter.is_uppercase() {
                written.push(separator);
            }
            written.push(letter.to_ascii_lowercase());
        }
        written
    };
    match rule {
        None => Ok(variant.to_owned()),
        Some("lowercase") => Ok(variant.to_ascii_lowercase()),
        Some("snake_case") => Ok(separated('_')),
        Some("kebab-case") => Ok(separated('-')),
        Some(other) => Err(format!(
            "VariantName does not read rename_all = \"{other}\""
        )),
    }
}
