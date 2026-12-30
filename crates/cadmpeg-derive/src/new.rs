// SPDX-License-Identifier: Apache-2.0
//! `#[derive(New)]`: the constructor that takes what a record must state and
//! leaves everything else unstated.
//!
//! An optional field is one whose type is written as `Option`, `Vec`,
//! `BTreeMap`, `BTreeSet` or `NativeOptions`. A record gains an optional field
//! without a change at a place that builds it as `..Record::new(..)`.

use proc_macro::{Delimiter, TokenStream, TokenTree};

use super::attrs::{split, unwrapped};
use super::structural::{clause, generics, skip_attributes, skip_visibility};
use super::tagged::closing_angle;

const OPTIONAL: [(&str, &str); 5] = [
    ("Option", "::core::option::Option::None"),
    ("Vec", "::std::vec::Vec::new()"),
    ("BTreeMap", "::std::collections::BTreeMap::new()"),
    ("BTreeSet", "::std::collections::BTreeSet::new()"),
    ("NativeOptions", "::std::collections::BTreeMap::new()"),
];
/// Past this number a position no longer says what an argument is.
const MOST_ARGUMENTS: usize = 7;

enum Value {
    /// The type of a required field.
    Required(String),
    /// The value that leaves an optional field unstated.
    Unstated(&'static str),
}

struct Field {
    name: String,
    value: Value,
}

pub(super) fn derive(input: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let keyword = tokens
        .iter()
        .position(|token| matches!(unwrapped(token), TokenTree::Ident(ident) if ident.to_string() == "struct"))
        .ok_or("New builds a struct with named fields")?;
    let Some(TokenTree::Ident(name)) = tokens.get(keyword + 1).map(unwrapped) else {
        return Err("New cannot read the type's name".to_owned());
    };
    let name = name.to_string();
    let mut at = keyword + 2;
    let (mut declared, mut arguments) = (String::new(), String::new());
    if matches!(tokens.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == '<') {
        let end = closing_angle(&tokens, at)
            .map_err(|_| format!("New cannot read the generic parameters of {name}"))?;
        (declared, arguments) = generics(&name, &tokens[at + 1..end], None, "New")?;
        at = end + 1;
    }
    let rest = &tokens[at..];
    let Some((position, body)) = rest.iter().enumerate().find_map(|(at, token)| match token {
        TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => Some((at, group)),
        _ => None,
    }) else {
        return Err(format!(
            "New builds a struct with named fields; {name} has none"
        ));
    };
    let clause = clause(&rest[..position]);
    let clause = if clause.is_empty() {
        clause
    } else {
        format!("where {clause}")
    };
    let fields = fields(&name, body.stream())?;
    let required: Vec<_> = fields
        .iter()
        .filter_map(|field| match &field.value {
            Value::Required(kind) => Some((&field.name, kind)),
            Value::Unstated(_) => None,
        })
        .collect();
    if required.len() == fields.len() {
        return Err(format!(
            "{name} has no optional field, so a literal says the same as `new`"
        ));
    }
    if required.len() > MOST_ARGUMENTS {
        return Err(format!(
            "`new` of {name} would take {} arguments; group the required fields into records",
            required.len()
        ));
    }
    let doc = if required.is_empty() {
        "A record that states nothing.".to_owned()
    } else {
        let names: Vec<_> = required
            .iter()
            .map(|(name, _)| format!("`{name}`"))
            .collect();
        format!(
            "A record that states {} and nothing else.",
            names.join(", ")
        )
    };
    let parameters: Vec<_> = required
        .iter()
        .map(|(name, kind)| format!("{name}: {kind}"))
        .collect();
    let values: Vec<_> = fields
        .iter()
        .map(|field| match field.value {
            Value::Required(_) => field.name.clone(),
            Value::Unstated(value) => format!("{}: {value}", field.name),
        })
        .collect();
    Ok(format!(
        "#[automatically_derived]
#[allow(clippy::new_without_default)]
impl{declared} {name}{arguments} {clause} {{
    #[doc = {doc:?}]
    #[must_use]
    pub const fn new({}) -> Self {{ Self {{ {} }} }}
}}",
        parameters.join(", "),
        values.join(", ")
    ))
}

fn fields(owner: &str, stream: TokenStream) -> Result<Vec<Field>, String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let mut found = Vec::new();
    for part in split(&tokens, true) {
        let mut at = 0;
        skip_attributes(part, &mut at, "New")?;
        skip_visibility(part, &mut at);
        let Some(TokenTree::Ident(name)) = part.get(at).map(unwrapped) else {
            return Err(format!("New cannot read a field of {owner}"));
        };
        let kind = part.get(at + 2..).unwrap_or_default();
        let unstated = head(kind)
            .and_then(|head| OPTIONAL.iter().find(|(optional, _)| *optional == head))
            .map(|(_, value)| *value);
        found.push(Field {
            name: name.to_string(),
            value: unstated.map_or_else(
                || Value::Required(kind.iter().cloned().collect::<TokenStream>().to_string()),
                Value::Unstated,
            ),
        });
    }
    Ok(found)
}

/// The last name of the path that starts a type, without its arguments.
fn head(kind: &[TokenTree]) -> Option<String> {
    let mut name = None;
    for token in kind {
        match unwrapped(token) {
            TokenTree::Ident(ident) => name = Some(ident.to_string()),
            TokenTree::Punct(punct) if punct.as_char() == ':' => {}
            _ => break,
        }
    }
    name
}
