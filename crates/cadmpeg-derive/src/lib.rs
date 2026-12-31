// SPDX-License-Identifier: Apache-2.0
//! Derive macros for cadmpeg wire types.
//!
//! - `#[derive(DeserializeName)]` generates `serde::Deserialize` for data-free
//!   enums accepting only the variant name as a JSON string (rejecting serde's
//!   `{"variant": null}` spelling per `docs/cadir-v11.md` section 2.5) while
//!   preserving `#[serde(...)]` naming attributes.
//! - `#[derive(DeserializeTagged)]` generates `serde::Deserialize` for enums
//!   using `#[serde(tag = ...)]` or `#[serde(tag = ..., content = ...)]`,
//!   reading payloads through `cadmpeg_core::tagged`.
//! - `#[derive(StructuralOrd)]` derives
//!   `cadmpeg_ir::structural_order::StructuralOrd` from the type declaration.
//! - `#[derive(Identities)]` generates the walks over the identities and the
//!   numbers of a CADIR record.
//! - `#[derive(New)]` generates the constructor `new`, which takes the fields
//!   that a record must state and leaves each optional field unstated.
//! - `#[derive(WireCode)]` generates ordinal/wire-code accessors, `From<Self>`,
//!   and `TryFrom<Wire>` for data-free enums.

use proc_macro::{Delimiter, LexError, TokenStream, TokenTree};

mod attrs;
mod identities;
mod lanes;
mod new;
mod structural;
mod tagged;
mod variant_name;
mod wire_code;

/// Derives a `Deserialize` that reads a data-free enum from its variant's
/// name alone.
///
/// Refuses serde attributes that give the enum another wire form:
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::DeserializeName)]
/// #[serde(tag = "kind")]
/// enum Tagged {
///     A,
/// }
/// ```
///
/// The same holds for an attribute of a variant:
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::DeserializeName)]
/// enum Variant {
///     A,
///     #[serde(untagged)]
///     B,
/// }
/// ```
#[proc_macro_derive(DeserializeName, attributes(serde))]
pub fn deserialize_name(input: TokenStream) -> TokenStream {
    tokens(parse(input).map(|enumeration| expand(&enumeration)))
}

/// Derives a `const fn` that gives the name serde writes for a data-free enum:
/// `as_str`, or the name that `#[variant_name(..)]` states.
///
/// ```
/// #[derive(Clone, Copy, serde::Serialize, cadmpeg_derive::VariantName)]
/// #[serde(rename_all = "snake_case")]
/// #[variant_name(label)]
/// enum Kind {
///     HiddenSeam,
///     #[serde(rename = "Other")]
///     Rest,
/// }
///
/// assert_eq!([Kind::HiddenSeam.label(), Kind::Rest.label()], ["hidden_seam", "Other"]);
/// ```
#[proc_macro_derive(VariantName, attributes(serde, variant_name))]
pub fn variant_name(input: TokenStream) -> TokenStream {
    tokens(variant_name::derive(input))
}

/// Derives a `Deserialize` for an enum tagged by serde's `tag`, or by `tag`
/// and `content`, that reads each payload from JSON text.
#[proc_macro_derive(DeserializeTagged, attributes(serde))]
pub fn deserialize_tagged(input: TokenStream) -> TokenStream {
    tokens(tagged::derive(input))
}

/// Derives the structural order of §2.5 from a struct's or an enum's
/// declaration.
#[proc_macro_derive(StructuralOrd, attributes(serde))]
pub fn structural_ord(input: TokenStream) -> TokenStream {
    tokens(structural::derive(input))
}

/// Derives the in-place floating-point zero walk of every field.
#[proc_macro_derive(OneZero, attributes(one_zero))]
pub fn one_zero(input: TokenStream) -> TokenStream {
    tokens(structural::derive_one_zero(input))
}

/// Derives the walks of `cadmpeg_ir` over the identities and the numbers of a
/// record. `#[identities(none)]` on a type states that it holds no identity;
/// its numbers then need `OneZero`. `#[identities(literal)]` on a field keeps
/// the field's text when identities are renamed.
#[proc_macro_derive(Identities, attributes(identities))]
pub fn identities(input: TokenStream) -> TokenStream {
    tokens(identities::derive(input))
}

/// Derives `new`, which takes each required field in declared order and leaves
/// each optional one unstated.
///
/// ```
/// #[derive(cadmpeg_derive::New)]
/// struct Edge {
///     id: u32,
///     name: Option<String>,
///     uses: Vec<u32>,
/// }
///
/// let edge = Edge { uses: vec![1], ..Edge::new(7) };
/// assert_eq!((edge.id, edge.name, edge.uses), (7, None, vec![1]));
/// ```
///
/// A record without an optional field has no use for it:
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::New)]
/// struct Point {
///     x: f64,
/// }
/// ```
#[proc_macro_derive(New)]
pub fn new_record(input: TokenStream) -> TokenStream {
    tokens(new::derive(input))
}

/// Derives `LaneValue`, `admit`, and `to_raw` for a raw/finite construction
/// record in `cadmpeg-ir`.
#[proc_macro_derive(LaneRecord)]
pub fn lane_record(input: TokenStream) -> TokenStream {
    tokens(lanes::derive(input))
}

/// Derives ordinal/wire-code accessors, `From<Self>`, and `TryFrom<Wire>` for a
/// data-free enum from `#[wire(repr = ..., ...)]`.
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::WireCode)]
/// enum MissingAttr {
///     A,
/// }
/// ```
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::WireCode)]
/// #[wire(repr = u8, start = 0)]
/// enum HoldsData {
///     A(u8),
/// }
/// ```
///
/// An implicit variant after a non-integer code is rejected instead of reusing
/// a stale counter:
///
/// ```compile_fail
/// #[derive(cadmpeg_derive::WireCode)]
/// #[wire(repr = u8, start = 0x5b, error = "bad code")]
/// enum StaleCounter {
///     A,
///     #[wire(code = b'S')]
///     Solid,
///     C,
/// }
/// ```
#[proc_macro_derive(WireCode, attributes(wire))]
pub fn wire_code(input: TokenStream) -> TokenStream {
    tokens(wire_code::derive(input))
}

fn tokens(expanded: Result<String, String>) -> TokenStream {
    expanded
        .unwrap_or_else(|message| compile_error(&message))
        .parse()
        .or_else(|error: LexError| compile_error(&error.to_string()).parse())
        .unwrap_or_default()
}

fn compile_error(message: &str) -> String {
    format!("::core::compile_error!({message:?});")
}

const REFUSED_KEYS: [&str; 12] = [
    "tag",
    "content",
    "untagged",
    "from",
    "try_from",
    "remote",
    "transparent",
    "variant_identifier",
    "field_identifier",
    "with",
    "serialize_with",
    "deserialize_with",
];

struct Enumeration {
    name: String,
    serde: Vec<String>,
    variants: Vec<Variant>,
}

struct Variant {
    name: String,
    serde: Vec<String>,
}

/// The `#[serde(...)]` attributes at `tokens[*at..]`, all of which keep a
/// variant's name as its wire form.
fn naming_attrs(tokens: &[TokenTree], at: &mut usize) -> Result<Vec<String>, String> {
    attrs::outer_serde_attrs(tokens, at, "DeserializeName")?
        .into_iter()
        .map(|attribute| {
            let refused = attribute
                .items
                .iter()
                .find(|item| REFUSED_KEYS.contains(&item.key.as_str()));
            match refused {
                Some(item) => Err(format!(
                    "DeserializeName reads the variant's name; serde `{}` gives the enum another wire form",
                    item.key
                )),
                None => Ok(attribute.raw),
            }
        })
        .collect()
}

fn parse(input: TokenStream) -> Result<Enumeration, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let mut at = 0;
    let serde = naming_attrs(&tokens, &mut at)?;
    let keyword = tokens[at..].iter().position(|token| {
        matches!(attrs::unwrapped(token), TokenTree::Ident(ident)
            if ["enum", "struct", "union"].contains(&&*ident.to_string()))
    });
    let Some(offset) = keyword else {
        return Err("DeserializeName derives the reader of an enum".to_owned());
    };
    at += offset;
    if tokens[at].to_string() != "enum" {
        return Err("DeserializeName derives the reader of an enum".to_owned());
    }
    at += 1;
    let name = match tokens.get(at).map(attrs::unwrapped) {
        Some(TokenTree::Ident(ident)) => ident.to_string(),
        _ => return Err("DeserializeName derives the reader of an enum".to_owned()),
    };
    at += 1;
    let body = match tokens.get(at) {
        Some(TokenTree::Group(group)) if group.delimiter() == Delimiter::Brace => group.stream(),
        _ => {
            return Err(format!(
                "DeserializeName reads an enum with no generic parameter or where clause; {name} states one"
            ))
        }
    };
    let variants = variants(&name, body)?;
    Ok(Enumeration {
        name,
        serde,
        variants,
    })
}

fn variants(owner: &str, body: TokenStream) -> Result<Vec<Variant>, String> {
    let tokens: Vec<TokenTree> = body.into_iter().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let serde = naming_attrs(&tokens, &mut at)?;
        let name = match tokens.get(at).map(attrs::unwrapped) {
            Some(TokenTree::Ident(ident)) => ident.to_string(),
            _ => return Err(format!("DeserializeName cannot read a variant of {owner}")),
        };
        at += 1;
        match tokens.get(at) {
            Some(TokenTree::Group(_)) => {
                return Err(format!(
                    "DeserializeName reads a data-free enum; {owner}::{name} holds data"
                ));
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == '=' => {
                at += 1;
                while at < tokens.len() {
                    let is_comma =
                        matches!(&tokens[at], TokenTree::Punct(punct) if punct.as_char() == ',');
                    at += 1;
                    if is_comma {
                        break;
                    }
                }
            }
            Some(TokenTree::Punct(punct)) if punct.as_char() == ',' => {
                at += 1;
            }
            None => {}
            Some(_) => return Err(format!("DeserializeName cannot read {owner}::{name}")),
        }
        found.push(Variant { name, serde });
    }
    if found.is_empty() {
        return Err(format!(
            "DeserializeName reads an enum with a variant; {owner} has none"
        ));
    }
    Ok(found)
}

fn expand(enumeration: &Enumeration) -> String {
    let Enumeration {
        name,
        serde,
        variants,
    } = enumeration;
    let mut container = String::new();
    for attribute in serde {
        container.push_str(attribute);
    }
    let mut shadow = String::new();
    let mut arms = String::new();
    for variant in variants {
        for attribute in &variant.serde {
            shadow.push_str(attribute);
        }
        shadow.push_str(&variant.name);
        shadow.push(',');
        for piece in ["__Name::", &variant.name, " => Self::", &variant.name, ","] {
            arms.push_str(piece);
        }
    }
    let expecting = format!("the name of a variant of {name}");
    format!(
        r"
#[automatically_derived]
impl<'de> ::serde::Deserialize<'de> for {name} {{
    fn deserialize<__D>(__deserializer: __D) -> ::core::result::Result<Self, __D::Error>
    where
        __D: ::serde::Deserializer<'de>,
    {{
        #[derive(::serde::Deserialize)]
        {container}
        enum __Name {{ {shadow} }}

        struct __Visitor;

        impl<'de> ::serde::de::Visitor<'de> for __Visitor {{
            type Value = __Name;

            fn expecting(
                &self,
                formatter: &mut ::core::fmt::Formatter<'_>,
            ) -> ::core::fmt::Result {{
                formatter.write_str({expecting:?})
            }}

            fn visit_str<__E>(self, value: &str) -> ::core::result::Result<__Name, __E>
            where
                __E: ::serde::de::Error,
            {{
                <__Name as ::serde::Deserialize>::deserialize(
                    ::serde::de::value::StrDeserializer::<__E>::new(value),
                )
            }}
        }}

        ::core::result::Result::Ok(match __deserializer.deserialize_str(__Visitor)? {{
            {arms}
        }})
    }}
}}
"
    )
}
