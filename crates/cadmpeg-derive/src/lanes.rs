// SPDX-License-Identifier: Apache-2.0
//! `#[derive(LaneRecord)]`: generate `LaneValue` plus paired `admit` and
//! `to_raw` methods from a struct or enum declaration in `cadmpeg-ir`.
//!
//! Generic parameters whose default type is `f64`, `Vector3`, or `Point3` are
//! treated as lane parameters and mapped to `FiniteReal`, `FiniteVector3`, or
//! `FinitePoint3`. Other type parameters are kept as-is (`Clone` for `to_raw`).

use proc_macro::{Delimiter, TokenStream, TokenTree};

use super::attrs::{split, unwrapped};
use super::structural::{skip_attributes, skip_visibility};
use super::tagged::{closing_angle, default_at};

struct GenericParam {
    name: String,
    declaration: String,
    raw: String,
    admitted: String,
    is_lane: bool,
    is_const: bool,
}

pub(super) fn derive(input: TokenStream) -> Result<String, String> {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    let keyword = tokens
        .iter()
        .position(|token| {
            matches!(unwrapped(token), TokenTree::Ident(ident)
                if ["struct", "enum"].contains(&&*ident.to_string()))
        })
        .ok_or("LaneRecord derives a struct or an enum")?;
    let is_enum = tokens[keyword].to_string() == "enum";
    let Some(TokenTree::Ident(name)) = tokens.get(keyword + 1).map(unwrapped) else {
        return Err("LaneRecord cannot read the type's name".to_owned());
    };
    let name = name.to_string();
    let mut at = keyword + 2;
    let params = if matches!(tokens.get(at), Some(TokenTree::Punct(punct)) if punct.as_char() == '<')
    {
        let end = closing_angle(&tokens, at)
            .map_err(|_| format!("LaneRecord cannot read the generic parameters of {name}"))?;
        let parsed = parse_generics(&name, &tokens[at + 1..end])?;
        at = end + 1;
        parsed
    } else {
        Vec::new()
    };
    let body = tokens[at..]
        .iter()
        .find_map(|token| match token {
            TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => Some(group),
            _ => None,
        })
        .ok_or_else(|| format!("LaneRecord expects a braced struct or enum for {name}"))?;
    let inside: Vec<TokenTree> = body.stream().into_iter().collect();
    let kept: Vec<&str> = params
        .iter()
        .filter(|p| !p.is_lane && !p.is_const)
        .map(|p| p.name.as_str())
        .collect();
    let lane_names: Vec<&str> = params
        .iter()
        .filter(|p| p.is_lane)
        .map(|p| p.name.as_str())
        .collect();

    let raw_args = format_args(params.iter().map(|p| p.raw.as_str()));
    let admitted_args = format_args(params.iter().map(|p| p.admitted.as_str()));
    let raw_turbofish = if raw_args.is_empty() {
        String::new()
    } else {
        format!("::{raw_args}")
    };
    let admitted_turbofish = if admitted_args.is_empty() {
        String::new()
    } else {
        format!("::{admitted_args}")
    };

    let (admit_body, raw_body) = if is_enum {
        let mut admit_arms = Vec::new();
        let mut raw_arms = Vec::new();
        for part in split(&inside, false) {
            let (admit_arm, raw_arm) = enum_variant(
                &name,
                &admitted_turbofish,
                &raw_turbofish,
                part,
                &kept,
                &lane_names,
            )?;
            admit_arms.push(admit_arm);
            raw_arms.push(raw_arm);
        }
        (
            format!(
                "::core::option::Option::Some(match self {{ {} }})",
                admit_arms.join(" ")
            ),
            format!("match admitted {{ {} }}", raw_arms.join(" ")),
        )
    } else {
        let fields = struct_fields(&name, &inside, &kept, &lane_names)?;
        let admit_fields: Vec<_> = fields
            .iter()
            .map(|(f, keep)| {
                if *keep {
                    format!("{f}: self.{f},")
                } else {
                    format!("{f}: crate::geometry::lanes::LaneValue::admit_lane(self.{f})?,")
                }
            })
            .collect();
        let raw_fields: Vec<_> = fields
            .iter()
            .map(|(f, keep)| {
                if *keep {
                    format!("{f}: ::core::clone::Clone::clone(&admitted.{f}),")
                } else {
                    format!("{f}: crate::geometry::lanes::LaneValue::to_raw_lane(&admitted.{f}),")
                }
            })
            .collect();
        (
            format!(
                "::core::option::Option::Some({name}{admitted_turbofish} {{ {} }})",
                admit_fields.join(" ")
            ),
            format!("{name}{raw_turbofish} {{ {} }}", raw_fields.join(" ")),
        )
    };

    let impl_params: Vec<String> = params
        .iter()
        .filter(|p| !p.is_lane)
        .map(|p| {
            if p.is_const {
                p.declaration.clone()
            } else if p.declaration.contains(':') {
                format!("{} + ::core::clone::Clone", p.declaration)
            } else {
                format!("{}: ::core::clone::Clone", p.declaration)
            }
        })
        .collect();
    let impl_header = if impl_params.is_empty() {
        String::new()
    } else {
        format!("<{}>", impl_params.join(", "))
    };

    Ok(format!(
        r"
#[automatically_derived]
impl{impl_header} crate::geometry::lanes::LaneValue for {name}{raw_args} {{
    type Admitted = {name}{admitted_args};

    fn admit_lane(self) -> ::core::option::Option<Self::Admitted> {{
        {admit_body}
    }}

    fn to_raw_lane(admitted: &Self::Admitted) -> Self {{
        {raw_body}
    }}
}}

#[automatically_derived]
impl{impl_header} {name}{raw_args} {{
    #[allow(dead_code)]
    pub(crate) fn admit(self) -> ::core::option::Option<{name}{admitted_args}> {{
        crate::geometry::lanes::LaneValue::admit_lane(self)
    }}
}}

#[automatically_derived]
impl{impl_header} {name}{admitted_args} {{
    /// The record with raw scalars, vectors, and points.
    #[allow(dead_code)]
    #[must_use]
    pub fn to_raw(&self) -> {name}{raw_args} {{
        crate::geometry::lanes::LaneValue::to_raw_lane(self)
    }}
}}
"
    ))
}

fn format_args<'a>(args: impl Iterator<Item = &'a str>) -> String {
    let list: Vec<_> = args.collect();
    if list.is_empty() {
        String::new()
    } else {
        format!("<{}>", list.join(", "))
    }
}

fn parse_generics(owner: &str, tokens: &[TokenTree]) -> Result<Vec<GenericParam>, String> {
    let mut params = Vec::new();
    for part in split(tokens, true) {
        if matches!(part.first().map(unwrapped), Some(TokenTree::Ident(id)) if id.to_string() == "const")
        {
            let Some(TokenTree::Ident(name)) = part.get(1).map(unwrapped) else {
                return Err(format!("LaneRecord cannot read const generic of {owner}"));
            };
            let decl = part.iter().cloned().collect::<TokenStream>().to_string();
            params.push(GenericParam {
                name: name.to_string(),
                declaration: decl,
                raw: name.to_string(),
                admitted: name.to_string(),
                is_lane: false,
                is_const: true,
            });
            continue;
        }
        let default_index = default_at(part);
        let head = &part[..default_index.unwrap_or(part.len())];
        let Some(TokenTree::Ident(name)) = head.first().map(unwrapped) else {
            return Err(format!(
                "LaneRecord reads type and const generics only on {owner}"
            ));
        };
        let default_tokens = default_index.map(|idx| &part[idx + 1..]);
        let default_text =
            default_tokens.map(|toks| toks.iter().cloned().collect::<TokenStream>().to_string());
        let admitted = match default_text.as_deref().map(str::trim) {
            Some("f64") => Some("crate::scalar::FiniteReal"),
            Some("Vector3") | Some("crate::math::Vector3") => Some("crate::units::FiniteVector3"),
            Some("Point3") | Some("crate::math::Point3") => Some("crate::units::FinitePoint3"),
            _ => None,
        };
        let decl = head.iter().cloned().collect::<TokenStream>().to_string();
        if let Some(admitted) = admitted {
            params.push(GenericParam {
                name: name.to_string(),
                declaration: decl,
                raw: default_text.unwrap(),
                admitted: admitted.to_owned(),
                is_lane: true,
                is_const: false,
            });
        } else {
            params.push(GenericParam {
                name: name.to_string(),
                declaration: decl,
                raw: name.to_string(),
                admitted: name.to_string(),
                is_lane: false,
                is_const: false,
            });
        }
    }
    Ok(params)
}

fn mentions_any(tokens: &[TokenTree], names: &[&str]) -> bool {
    if names.is_empty() {
        return false;
    }
    tokens.iter().any(|token| match unwrapped(token) {
        TokenTree::Ident(ident) => names.contains(&ident.to_string().as_str()),
        TokenTree::Group(group) => {
            let inner: Vec<TokenTree> = group.stream().into_iter().collect();
            mentions_any(&inner, names)
        }
        _ => false,
    })
}

fn is_kept_field(ty: &[TokenTree], kept: &[&str], lane_names: &[&str]) -> bool {
    mentions_any(ty, kept) && !mentions_any(ty, lane_names)
}

fn struct_fields(
    owner: &str,
    tokens: &[TokenTree],
    kept: &[&str],
    lane_names: &[&str],
) -> Result<Vec<(String, bool)>, String> {
    split(tokens, true)
        .into_iter()
        .map(|part| {
            let mut at = 0;
            skip_attributes(part, &mut at, "LaneRecord")?;
            skip_visibility(part, &mut at);
            let Some(TokenTree::Ident(name)) = part.get(at).map(unwrapped) else {
                return Err(format!("LaneRecord cannot read a field of {owner}"));
            };
            let ty_start = at + 2;
            let keep = part
                .get(ty_start..)
                .is_some_and(|ty| is_kept_field(ty, kept, lane_names));
            Ok((name.to_string(), keep))
        })
        .collect()
}

fn enum_variant(
    owner: &str,
    admitted_turbofish: &str,
    raw_turbofish: &str,
    tokens: &[TokenTree],
    kept: &[&str],
    lane_names: &[&str],
) -> Result<(String, String), String> {
    let mut at = 0;
    skip_attributes(tokens, &mut at, "LaneRecord")?;
    let Some(TokenTree::Ident(name)) = tokens.get(at).map(unwrapped) else {
        return Err(format!("LaneRecord cannot read a variant of {owner}"));
    };
    let name = name.to_string();
    let Some(TokenTree::Group(group)) = tokens.get(at + 1) else {
        return Ok((
            format!("Self::{name} => {owner}{admitted_turbofish}::{name},"),
            format!("{owner}{admitted_turbofish}::{name} => {owner}{raw_turbofish}::{name},"),
        ));
    };
    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
    if group.delimiter() == Delimiter::Parenthesis {
        let fields: Vec<(String, bool)> = split(&inside, true)
            .into_iter()
            .enumerate()
            .map(|(index, part)| {
                let mut fat = 0;
                skip_attributes(part, &mut fat, "LaneRecord")?;
                skip_visibility(part, &mut fat);
                let keep = part
                    .get(fat..)
                    .is_some_and(|ty| is_kept_field(ty, kept, lane_names));
                Ok((format!("f{index}"), keep))
            })
            .collect::<Result<Vec<_>, String>>()?;
        let pat = fields
            .iter()
            .map(|(f, _)| f.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        let admit_vals = fields
            .iter()
            .map(|(f, keep)| {
                if *keep {
                    f.clone()
                } else {
                    format!("crate::geometry::lanes::LaneValue::admit_lane({f})?")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let raw_vals = fields
            .iter()
            .map(|(f, keep)| {
                if *keep {
                    format!("::core::clone::Clone::clone({f})")
                } else {
                    format!("crate::geometry::lanes::LaneValue::to_raw_lane({f})")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Ok((
            format!("Self::{name}({pat}) => {owner}{admitted_turbofish}::{name}({admit_vals}),"),
            format!(
                "{owner}{admitted_turbofish}::{name}({pat}) => {owner}{raw_turbofish}::{name}({raw_vals}),"
            ),
        ));
    }
    let fields = struct_fields(owner, &inside, kept, lane_names)?;
    let pat = fields
        .iter()
        .map(|(f, _)| f.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let admit_vals = fields
        .iter()
        .map(|(f, keep)| {
            if *keep {
                format!("{f},")
            } else {
                format!("{f}: crate::geometry::lanes::LaneValue::admit_lane({f})?,")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    let raw_vals = fields
        .iter()
        .map(|(f, keep)| {
            if *keep {
                format!("{f}: ::core::clone::Clone::clone({f}),")
            } else {
                format!("{f}: crate::geometry::lanes::LaneValue::to_raw_lane({f}),")
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    Ok((
        format!(
            "Self::{name} {{ {pat} }} => {owner}{admitted_turbofish}::{name} {{ {admit_vals} }},"
        ),
        format!(
            "{owner}{admitted_turbofish}::{name} {{ {pat} }} => {owner}{raw_turbofish}::{name} {{ {raw_vals} }},"
        ),
    ))
}
