// SPDX-License-Identifier: Apache-2.0
#![cfg(test)]

//! Census coverage for hand-written and derived wire readers.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use declarations::{
    check_newtype_holders, initializer_items, module_scope, Declaration, Declarations,
};
use shim_forwards::forwarded_shim;
use writers::{wire_index, HandWrittenKey, WireIndex, HAND_WRITTEN_KEYS};

mod declarations;
mod reader_routes;
mod roots;
mod shim_forwards;
mod writers;

const HAND_IMPL_NULL_REFUSALS: &[(&str, &str, &str, &str)] = &[
    (
        "crates/cadmpeg-ir/src/geometry/sampled.rs",
        "PolygonalSurface",
        "chordal_deflection",
        "PolygonalSurfaceWire",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "cache",
        "ProceduralCurveDefinitionWire::Exact",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "version",
        "ProceduralCurveDefinitionWire::Law",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "cache",
        "ProceduralCurveDefinitionWire::Law",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "asm",
        "ProceduralCurveDefinitionWire::Intersection",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "cache",
        "ProceduralCurveDefinitionWire::Intersection",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "parameterization",
        "ProceduralCurveDefinitionWire::TolerantIntersection",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "cache",
        "ProceduralCurveDefinitionWire::TolerantIntersection",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "fit_tolerance",
        "ProceduralCurveDefinitionWire::SurfaceCurve",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "blend_surface",
        "ProceduralCurveDefinitionWire::BlendSpine",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "native_kind",
        "ProceduralCurveDefinitionWire::Unknown",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "record",
        "ProceduralCurveDefinitionWire::Unknown",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_curves.rs",
        "ProceduralCurveDefinition",
        "cache",
        "ProceduralCurveDefinitionWire::Unknown",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_surfaces.rs",
        "ProceduralSurfaceDefinition",
        "cache",
        "ProceduralSurfaceDefinitionWire::Ruled",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_surfaces.rs",
        "ProceduralSurfaceDefinition",
        "record",
        "ProceduralSurfaceDefinitionWire::Unknown",
    ),
    (
        "crates/cadmpeg-ir/src/geometry/procedural_surfaces.rs",
        "ProceduralSurfaceDefinition",
        "cache",
        "ProceduralSurfaceDefinitionWire::Unknown",
    ),
    (
        "crates/cadmpeg-ir/src/repro.rs",
        "Bundle",
        "incomplete_reason",
        "BundleMetadata",
    ),
    (
        "crates/cadmpeg-ir/src/document.rs",
        "CadIr",
        "source",
        "CadIrReadWire",
    ),
    (
        "crates/cadmpeg-ir/src/document.rs",
        "CadIr",
        "up_axis",
        "CadIrReadWire",
    ),
    (
        "crates/cadmpeg-ir/src/provenance.rs",
        "Provenance",
        "offset",
        "AnnotationProvenanceWire",
    ),
    (
        "crates/cadmpeg-ir/src/provenance.rs",
        "Provenance",
        "tag",
        "AnnotationProvenanceWire",
    ),
    (
        "crates/cadmpeg-ir/src/provenance.rs",
        "Provenance",
        "tag",
        "SourceProvenanceWire",
    ),
    (
        "crates/cadmpeg-asm/src/brep/records.rs",
        "FaceSidedness",
        "containment",
        "FaceSidednessWire",
    ),
    (
        "crates/cadmpeg-ir/src/pmi.rs",
        "TextStyle",
        "font_family",
        "TextStyleWire",
    ),
    (
        "crates/cadmpeg-ir/src/pmi.rs",
        "TextStyle",
        "height",
        "TextStyleWire",
    ),
];

fn helper_at_guard_site(
    items: &[syn::Item],
    scope: &[String],
    site: &str,
    field: &str,
) -> Result<(Vec<String>, String), String> {
    let (type_name, variant_name) = match site.split_once("::") {
        Some((type_name, variant_name)) => (type_name, Some(variant_name)),
        None => (site, None),
    };
    for item in items {
        let fields = match item {
            syn::Item::Struct(declaration) if declaration.ident == type_name => {
                if variant_name.is_some() {
                    return Err(format!(
                        "{site} names a variant, but {type_name} is a struct"
                    ));
                }
                &declaration.fields
            }
            syn::Item::Enum(declaration) if declaration.ident == type_name => {
                let Some(wanted) = variant_name else {
                    return Err(format!(
                        "{site} names no variant, but {type_name} is an enum"
                    ));
                };
                let Some(variant) = declaration
                    .variants
                    .iter()
                    .find(|variant| variant.ident == wanted)
                else {
                    return Err(format!("{type_name} declares no variant {wanted}"));
                };
                &variant.fields
            }
            syn::Item::Mod(module) => {
                if let Some((_, nested)) = &module.content {
                    let mut nested_scope = scope.to_owned();
                    nested_scope.push(module.ident.to_string());
                    if let Ok(found) = helper_at_guard_site(nested, &nested_scope, site, field) {
                        return Ok(found);
                    }
                }
                continue;
            }
            _ => continue,
        };
        let Some(declared) = fields
            .iter()
            .find(|candidate| candidate.ident.as_ref().is_some_and(|name| name == field))
        else {
            return Err(format!("{site} declares no field {field}"));
        };
        let helper = serde_string(&declared.attrs, &["deserialize_with", "with"])
            .ok_or_else(|| format!("{site} field {field} states no deserialize_with"))?;
        return Ok((scope.to_owned(), helper));
    }
    Err(format!("no item named {type_name} was found"))
}

#[test]
fn every_hand_written_deserialize_refuses_a_null_spelling() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the repository root sits two levels above the crate manifest")
        .to_path_buf();
    let declarations = Declarations::read(&root);
    let mut disagreements = Vec::new();
    let hand_impls = hand_written_impls();
    for (path, name, _, _) in HAND_IMPL_NULL_REFUSALS {
        assert!(
            hand_impls
                .iter()
                .any(|(found_path, found_name)| found_path == path && found_name == name),
            "{path} {name}: the listed hand reader is absent"
        );
    }
    for (path, name) in hand_impls {
        if name.starts_with('$') {
            continue;
        }
        let parsed_file = parse_source(&root.join(&path), &path);
        let parsed = &parsed_file.1;
        let mut skipping = Vec::new();
        declared_optional_fields(
            &parsed.items,
            &path,
            &module_scope(&path),
            &name,
            &declarations,
            &mut skipping,
        );
        let mut listed: Vec<String> = HAND_IMPL_NULL_REFUSALS
            .iter()
            .filter(|(listed_path, listed_name, _, _)| *listed_path == path && *listed_name == name)
            .map(|(_, _, field, site)| {
                match helper_at_guard_site(&parsed.items, &module_scope(&path), site, field) {
                    Ok((site_scope, helper)) => assert!(
                        refuses_null(&declarations, &path, &site_scope, &helper)
                            || states_null(&declarations, &path, &site_scope, &helper),
                        "{path} {site} is listed as where {name} states the spelling of null for {field}, but it states the unlisted helper {helper}"
                    ),
                    Err(reason) => panic!(
                        "{path} {site} is listed as where {name} refuses null for {field}, but {reason}"
                    ),
                }
                (*field).to_owned()
            })
            .collect();
        skipping.sort();
        skipping.dedup();
        listed.sort();
        listed.dedup();
        if skipping != listed {
            disagreements.push(format!(
                "{path} {name}: optional fields {skipping:?}, guard sites listed for {listed:?}"
            ));
        }
    }
    assert!(
        disagreements.is_empty(),
        "{} hand-written Deserialize impl(s) disagree with the null-refusal list:\n{}",
        disagreements.len(),
        disagreements.join("\n")
    );
}

fn never_deserialized(field: &syn::Field) -> bool {
    field.attrs.iter().any(|attr| {
        attr.path().is_ident("serde")
            && attr.meta.require_list().is_ok_and(|list| {
                list.tokens
                    .to_string()
                    .split(',')
                    .any(|item| matches!(item.trim(), "skip" | "skip_deserializing"))
            })
    })
}

fn declared_optional_fields(
    items: &[syn::Item],
    relative: &str,
    scope: &[String],
    name: &str,
    declarations: &Declarations,
    found: &mut Vec<String>,
) {
    let owner = Declaration {
        path: relative.to_owned(),
        scope: scope.to_owned(),
        name: name.to_owned(),
    };
    let record = |fields: &syn::Fields, generics: &syn::Generics, found: &mut Vec<String>| {
        for field in fields {
            if never_deserialized(field) {
                continue;
            }
            let field_name = field
                .ident
                .as_ref()
                .map_or_else(|| "<tuple field>".to_owned(), syn::Ident::to_string);
            match declarations.is_optional(&owner, generics, &field.ty) {
                Ok(true) => found.push(field_name),
                Ok(false) => {}
                Err(reason) => found.push(format!("{field_name} ({reason})")),
            }
        }
    };

    for item in items {
        match item {
            syn::Item::Struct(declaration) if declaration.ident == name => {
                record(&declaration.fields, &declaration.generics, found);
            }
            syn::Item::Enum(declaration) if declaration.ident == name => {
                for variant in &declaration.variants {
                    record(&variant.fields, &declaration.generics, found);
                }
            }
            syn::Item::Mod(module) => {
                if let Some((_, nested)) = &module.content {
                    let mut nested_scope = scope.to_owned();
                    nested_scope.push(module.ident.to_string());
                    declared_optional_fields(
                        nested,
                        relative,
                        &nested_scope,
                        name,
                        declarations,
                        found,
                    );
                }
            }
            syn::Item::Const(syn::ItemConst { expr, .. })
            | syn::Item::Static(syn::ItemStatic { expr, .. }) => declared_optional_fields(
                &initializer_items(expr),
                relative,
                scope,
                name,
                declarations,
                found,
            ),
            _ => {}
        }
    }
}

#[test]
fn every_read_optional_field_refuses_a_null_spelling() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the repository root sits two levels above the crate manifest")
        .to_path_buf();
    assert!(
        !null_refusing_helpers(&root).is_empty(),
        "no source defines a named_optional_field! shim, so no key could refuse null"
    );
    let (readable, offenders, matched_hand_keys) =
        optional_absence_census_checked(&root, HAND_WRITTEN_KEYS);
    assert!(
        readable > 0,
        "the optional-field census read no types that derive or implement Deserialize"
    );
    for (index, entry) in HAND_WRITTEN_KEYS.iter().enumerate() {
        assert!(
            matched_hand_keys.contains(&index),
            "{} {}::{}: the listed hand-written key matched no field",
            entry.path,
            entry.reader,
            entry.key
        );
    }
    assert!(
        offenders.is_empty(),
        "{} `Option` field(s) on a read type do not state the one spelling of `None` their writer produces, so a state reaches the reader two ways:\n{}",
        offenders.len(),
        offenders.join("\n")
    );
}

fn shim_definitions(
    root: &Path,
) -> (
    ShimMacros,
    BTreeMap<HelperSite, String>,
    BTreeSet<HelperSite>,
) {
    fn walk(
        items: &[syn::Item],
        relative: &str,
        scope: &[String],
        found: &mut ShimMacros,
        forwarders: &mut BTreeMap<HelperSite, String>,
        non_forwarding: &mut BTreeSet<HelperSite>,
    ) {
        for item in items {
            match item {
                syn::Item::Fn(function) => {
                    let key = (
                        relative.to_owned(),
                        scope.to_owned(),
                        function.sig.ident.to_string(),
                    );
                    if let Some(callee) = forwarded_shim(function) {
                        forwarders.insert(key, callee);
                    } else {
                        non_forwarding.insert(key);
                    }
                }
                syn::Item::Macro(invocation) => {
                    let path = &invocation.mac.path;
                    let Some(macro_name) = path.segments.last() else {
                        continue;
                    };
                    let macro_name = macro_name.ident.to_string();
                    if macro_name != "named_field" && macro_name != "named_optional_field" {
                        continue;
                    }
                    let segments: Vec<String> = path
                        .segments
                        .iter()
                        .map(|segment| segment.ident.to_string())
                        .collect();
                    let leading = if path.leading_colon.is_some() {
                        "::"
                    } else {
                        ""
                    };
                    let Some(shim) = macro_shim_name(&invocation.mac.tokens) else {
                        continue;
                    };
                    found
                        .entry((relative.to_owned(), scope.to_owned(), shim))
                        .or_default()
                        .insert(format!("{leading}{}", segments.join("::")));
                }
                syn::Item::Mod(module) => {
                    if is_test_module(module) {
                        continue;
                    }
                    if let Some((_, nested)) = &module.content {
                        let mut nested_scope = scope.to_owned();
                        nested_scope.push(module.ident.to_string());
                        walk(
                            nested,
                            relative,
                            &nested_scope,
                            found,
                            forwarders,
                            non_forwarding,
                        );
                    }
                }
                syn::Item::Const(syn::ItemConst { expr, .. })
                | syn::Item::Static(syn::ItemStatic { expr, .. }) => walk(
                    &initializer_items(expr),
                    relative,
                    scope,
                    found,
                    forwarders,
                    non_forwarding,
                ),
                _ => {}
            }
        }
    }

    let mut found = BTreeMap::new();
    let mut forwarders = BTreeMap::new();
    let mut non_forwarding = BTreeSet::new();
    for source in [
        "crates/cadmpeg-ir/src",
        "crates/cadmpeg-core/src",
        "crates/cadmpeg-asm/src",
    ] {
        let mut files = Vec::new();
        collect_rust_sources(&root.join(source), &mut files)
            .unwrap_or_else(|error| panic!("cannot collect {source}: {error}"));
        files.sort();
        for file in files {
            let relative = file
                .strip_prefix(root)
                .expect("a collected source sits under the repository root")
                .to_string_lossy()
                .replace('\\', "/");
            if is_test_path(&relative) {
                continue;
            }
            let parsed_file = parse_source(&file, &relative);
            let parsed = &parsed_file.1;
            walk(
                &parsed.items,
                &relative,
                &module_scope(&relative),
                &mut found,
                &mut forwarders,
                &mut non_forwarding,
            );
        }
    }
    (found, forwarders, non_forwarding)
}

fn macro_shim_name(tokens: &proc_macro2::TokenStream) -> Option<String> {
    let mut iter = tokens.clone().into_iter().peekable();
    if let Some(proc_macro2::TokenTree::Ident(ident)) = iter.peek() {
        if ident == "pub" {
            iter.next();
            if let Some(proc_macro2::TokenTree::Group(group)) = iter.peek() {
                if group.delimiter() == proc_macro2::Delimiter::Parenthesis {
                    iter.next();
                }
            }
        }
    }
    match iter.next()? {
        proc_macro2::TokenTree::Ident(ident) => Some(ident.to_string()),
        _ => None,
    }
}

pub(crate) type HelperSite = (String, Vec<String>, String);

type ShimMacros = BTreeMap<HelperSite, BTreeSet<String>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WriteSpelling {
    /// `skip_serializing_if` on the writing field: `None` leaves the key out.
    Omitted,
    /// An optional writing field with no skip: `None` writes the key as `null`.
    Null,
    /// A writing field that is not optional: the key always states a value.
    Always,
}

pub(crate) fn derive_list_names_serialize(attribute: &syn::Attribute) -> bool {
    derive_list_names(attribute, "Serialize")
}

fn optional_absence_census(root: &Path) -> (usize, Vec<String>) {
    let (readable, offenders, _) = optional_absence_census_checked(root, HAND_WRITTEN_KEYS);
    (readable, offenders)
}

fn optional_absence_census_checked(
    root: &Path,
    hand_written_keys: &[HandWrittenKey],
) -> (usize, Vec<String>, BTreeSet<usize>) {
    let index = wire_index(root);
    let mut readable = 0_usize;
    let mut offenders = Vec::new();
    let mut holder_newtypes = BTreeSet::new();
    let mut matched_hand_keys = BTreeSet::new();
    for source in [
        "crates/cadmpeg-ir/src",
        "crates/cadmpeg-core/src",
        "crates/cadmpeg-asm/src",
    ] {
        let mut files = Vec::new();
        collect_rust_sources(&root.join(source), &mut files)
            .unwrap_or_else(|error| panic!("cannot collect {source}: {error}"));
        files.sort();
        for file in files {
            let relative = file
                .strip_prefix(root)
                .expect("a collected source sits under the repository root")
                .to_string_lossy()
                .replace('\\', "/");
            if is_test_path(&relative) {
                continue;
            }
            let parsed_file = parse_source(&file, &relative);
            let parsed = &parsed_file.1;
            collect_optional_fields(
                &parsed.items,
                &relative,
                &module_scope(&relative),
                &index,
                hand_written_keys,
                &mut matched_hand_keys,
                &mut holder_newtypes,
                &mut readable,
                &mut offenders,
            );
        }
    }
    check_newtype_holders(root, &index.declarations, &holder_newtypes, &mut offenders);
    (readable, offenders, matched_hand_keys)
}

#[expect(clippy::too_many_arguments)]
fn collect_optional_fields(
    items: &[syn::Item],
    relative: &str,
    scope: &[String],
    index: &WireIndex,
    hand_written_keys: &[HandWrittenKey],
    matched_hand_keys: &mut BTreeSet<usize>,
    holder_newtypes: &mut BTreeSet<Declaration>,
    readable: &mut usize,
    offenders: &mut Vec<String>,
) {
    let reader = |name: &syn::Ident| Declaration {
        path: relative.to_owned(),
        scope: scope.to_owned(),
        name: name.to_string(),
    };
    for item in items {
        match item {
            syn::Item::Struct(declaration) => {
                if !reads_its_own_keys(&declaration.attrs) {
                    continue;
                }
                *readable += 1;
                let absence = if is_newtype(&declaration.fields) {
                    NewtypeKey::Holder
                } else {
                    NewtypeKey::Own
                };
                record_unguarded_fields(
                    &declaration.fields,
                    absence,
                    &declaration.generics,
                    &reader(&declaration.ident),
                    None,
                    index,
                    hand_written_keys,
                    matched_hand_keys,
                    holder_newtypes,
                    offenders,
                );
            }
            syn::Item::Enum(declaration) => {
                if !reads_its_own_keys(&declaration.attrs) {
                    continue;
                }
                *readable += 1;
                let adjacent = serde_string(&declaration.attrs, &["content"]).is_some();
                for variant in &declaration.variants {
                    let absence = if adjacent
                        && is_newtype(&variant.fields)
                        && !serde_states(&variant.attrs, &["deserialize_with", "with"])
                    {
                        NewtypeKey::Content
                    } else {
                        NewtypeKey::Own
                    };
                    let variant_name = variant.ident.to_string();
                    record_unguarded_fields(
                        &variant.fields,
                        absence,
                        &declaration.generics,
                        &reader(&declaration.ident),
                        Some(variant_name.as_str()),
                        index,
                        hand_written_keys,
                        matched_hand_keys,
                        holder_newtypes,
                        offenders,
                    );
                }
            }
            syn::Item::Mod(module) => {
                if is_test_module(module) {
                    continue;
                }
                if let Some((_, nested)) = &module.content {
                    let mut nested_scope = scope.to_owned();
                    nested_scope.push(module.ident.to_string());
                    collect_optional_fields(
                        nested,
                        relative,
                        &nested_scope,
                        index,
                        hand_written_keys,
                        matched_hand_keys,
                        holder_newtypes,
                        readable,
                        offenders,
                    );
                }
            }
            syn::Item::Const(syn::ItemConst { expr, .. })
            | syn::Item::Static(syn::ItemStatic { expr, .. }) => collect_optional_fields(
                &initializer_items(expr),
                relative,
                scope,
                index,
                hand_written_keys,
                matched_hand_keys,
                holder_newtypes,
                readable,
                offenders,
            ),
            _ => {}
        }
    }
}

fn skip_meta_value(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<()> {
    if meta.input.peek(syn::Token![=]) {
        let _literal: syn::Lit = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        let content;
        syn::parenthesized!(content in meta.input);
        let _rest: proc_macro2::TokenStream = content.parse()?;
    }
    Ok(())
}

fn reads_its_own_keys(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(derive_list_names_deserialize) && !serde_states(attrs, &["try_from", "from"])
}

pub(crate) fn derive_list_names_deserialize(attribute: &syn::Attribute) -> bool {
    derive_list_names(attribute, "Deserialize")
}

/// Whether this attribute derives `DeserializeTagged`, the reader of a
/// tagged enum that reads each variant through serde.
pub(crate) fn derive_list_names_tagged_reader(attribute: &syn::Attribute) -> bool {
    derive_list_names(attribute, "DeserializeTagged")
}

fn derive_list_names(attribute: &syn::Attribute, derived: &str) -> bool {
    if !attribute.path().is_ident("derive") && !attribute.path().is_ident("cfg_attr") {
        return false;
    }
    let Ok(list) = attribute.meta.require_list() else {
        return false;
    };
    let mut flat = Vec::new();
    flatten_tokens(&list.tokens, &mut flat);
    flat.iter().any(|token| token == derived)
}

fn null_refusing_helpers(root: &Path) -> BTreeMap<HelperSite, String> {
    let (macros, forwarders, non_forwarding) = shim_definitions(root);
    let shims: BTreeMap<HelperSite, String> = macros
        .iter()
        .filter_map(|(site, macros)| {
            let [invoked] = macros.iter().collect::<Vec<_>>().try_into().ok()?;
            (invoked.rsplit("::").next() == Some("named_optional_field"))
                .then(|| (site.clone(), invoked.clone()))
        })
        .collect();
    let forwarding: Vec<(HelperSite, String)> = forwarders
        .into_iter()
        .filter(|(site, _)| !macros.contains_key(site) && !non_forwarding.contains(site))
        .filter_map(|(site, callee)| {
            let invoked = shims.get(&(site.0.clone(), site.1.clone(), callee))?;
            Some((site, invoked.clone()))
        })
        .collect();
    shims.into_iter().chain(forwarding).collect()
}

fn resolve_local_helper_key(
    relative: &str,
    scope: &[String],
    helper: &str,
) -> Option<(Vec<String>, String)> {
    let stripped = helper.split('<').next().unwrap_or(helper).trim();
    if stripped.is_empty() || stripped.starts_with("::") {
        return None;
    }
    let parts: Vec<&str> = stripped.split("::").collect();
    let (last, prefix) = parts.split_last()?;
    let min_depth = module_scope(relative).len();
    let mut target_scope = scope.to_vec();
    for segment in prefix {
        match *segment {
            "self" => {}
            "super" => {
                if target_scope.len() <= min_depth {
                    return None;
                }
                target_scope.pop();
            }
            "crate" => return None,
            nested => target_scope.push((*nested).to_owned()),
        }
    }
    Some((target_scope, (*last).to_owned()))
}

fn refuses_null(
    declarations: &Declarations,
    relative: &str,
    scope: &[String],
    helper: &str,
) -> bool {
    let Some((target_scope, target_name)) = resolve_local_helper_key(relative, scope, helper)
    else {
        return false;
    };
    declarations
        .null_refusing_helpers()
        .get(&(relative.to_owned(), target_scope.clone(), target_name))
        .is_some_and(|invoked| {
            declarations.names_external(
                relative,
                &target_scope,
                invoked,
                &["cadmpeg_core", "named_optional_field"],
            ) || (relative.starts_with("crates/cadmpeg-core/src/")
                && matches!(
                    invoked.as_str(),
                    "crate::named_optional_field" | "named_optional_field"
                ))
        })
}

fn states_null(
    declarations: &Declarations,
    relative: &str,
    scope: &[String],
    helper: &str,
) -> bool {
    NULL_STATING_HELPERS
        .iter()
        .any(|expected| declarations.names_external(relative, scope, helper, expected))
}

const NULL_STATING_HELPERS: &[&[&str]] = &[&["cadmpeg_core", "absent_key", "nullable"]];

#[expect(clippy::too_many_arguments)]
fn record_unguarded_fields(
    fields: &syn::Fields,
    absence: NewtypeKey,
    generics: &syn::Generics,
    reader: &Declaration,
    variant: Option<&str>,
    index: &WireIndex,
    hand_written_keys: &[HandWrittenKey],
    matched_hand_keys: &mut BTreeSet<usize>,
    holder_newtypes: &mut BTreeSet<Declaration>,
    offenders: &mut Vec<String>,
) {
    let relative = reader.path.as_str();
    for field in fields {
        let span = field
            .ident
            .as_ref()
            .map_or_else(|| syn::spanned::Spanned::span(&field.ty), syn::Ident::span);
        let name = field
            .ident
            .as_ref()
            .map_or_else(|| "<tuple field>".to_owned(), syn::Ident::to_string);
        let at = format!("{relative}:{} {}.{name}", span.start().line, reader.name);
        if serde_states(&field.attrs, &["skip"])
            || serde_states(&field.attrs, &["skip_deserializing"])
        {
            continue;
        }
        match index.declarations.is_optional(reader, generics, &field.ty) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(reason) => {
                offenders.push(format!("{at} {reason}"));
                continue;
            }
        }
        let helper = serde_string(&field.attrs, &["deserialize_with", "with"]);
        let read = match helper.as_deref() {
            Some(helper) if refuses_null(&index.declarations, relative, &reader.scope, helper) => {
                ReadSpelling::Present
            }
            Some(helper) if states_null(&index.declarations, relative, &reader.scope, helper) => {
                ReadSpelling::Nullable
            }
            Some(helper) => {
                offenders.push(format!("{at} states the unlisted helper {helper}"));
                continue;
            }
            None => {
                offenders.push(format!("{at} states no deserialize_with"));
                continue;
            }
        };
        if read == ReadSpelling::Present && absence == NewtypeKey::Holder {
            holder_newtypes.insert(reader.clone());
            continue;
        }
        let defaulted = states_default(field) || absence == NewtypeKey::Content;
        match (read, defaulted) {
            (ReadSpelling::Present, false) => offenders.push(format!(
                "{at} reads the absent key as its one spelling of None but states no default"
            )),
            (ReadSpelling::Nullable, true) => offenders.push(format!(
                "{at} reads null as its one spelling of None and states a default, which admits the absent key as a second"
            )),
            (ReadSpelling::Present, true) | (ReadSpelling::Nullable, false) => {}
        }
        if !index.derives_serialize(reader) {
            if let Some((entry_index, entry)) =
                hand_written_keys.iter().enumerate().find(|(_, entry)| {
                    entry.path == reader.path
                        && entry
                            .scope
                            .iter()
                            .copied()
                            .eq(reader.scope.iter().map(String::as_str))
                        && entry.reader == reader.name
                        && entry.variant == variant
                        && entry.key == name
                })
            {
                matched_hand_keys.insert(entry_index);
                record_spelling_match(
                    &at,
                    read,
                    entry.spelling,
                    "the hand-written writer",
                    offenders,
                );
                continue;
            }
        }
        let writer = match index.writing_declaration(reader) {
            Ok(writer) => writer,
            Err(reason) => {
                offenders.push(format!("{at} {reason}"));
                continue;
            }
        };
        let written = if writer.owner == *reader && writer.variant.is_none() {
            write_spelling(field, true)
        } else {
            match index.spelling(&writer, &name) {
                Ok(written) => written,
                Err(reason) => {
                    offenders.push(format!("{at} {reason}"));
                    continue;
                }
            }
        };
        let source = match writer.variant {
            Some(variant) => format!("{}::{variant}", writer.owner),
            None => writer.owner.to_string(),
        };
        record_spelling_match(&at, read, written, &source, offenders);
    }
}

fn record_spelling_match(
    at: &str,
    read: ReadSpelling,
    written: WriteSpelling,
    writer: &str,
    offenders: &mut Vec<String>,
) {
    match (read, written) {
        (ReadSpelling::Present, WriteSpelling::Null) => offenders.push(format!(
            "{at} refuses null, but {writer} states no skip_serializing_if and writes null for None"
        )),
        (ReadSpelling::Nullable, WriteSpelling::Omitted) => offenders.push(format!(
            "{at} admits null, but {writer} skips the key for None and never writes null"
        )),
        (ReadSpelling::Nullable, WriteSpelling::Always) => offenders.push(format!(
            "{at} admits null, but {writer} states no optional value there and never writes null"
        )),
        (ReadSpelling::Present, WriteSpelling::Omitted | WriteSpelling::Always)
        | (ReadSpelling::Nullable, WriteSpelling::Null) => {}
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NewtypeKey {
    /// The `Option` is a key of its own declaration.
    Own,
    /// A newtype struct writes its `Option` as itself, so the fields that hold
    /// the struct state its key, and `integration_tests::wire_form_census`
    /// requires each of them to skip `None` and state a default.
    Holder,
    /// An adjacently tagged newtype variant's payload is the `content` key.
    /// When the variant states no reader of its own, serde reads an absent
    /// `content` through `missing_field`, which is `None` for an `Option`.
    Content,
}

fn is_newtype(fields: &syn::Fields) -> bool {
    matches!(fields, syn::Fields::Unnamed(fields) if fields.unnamed.len() == 1)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadSpelling {
    /// The key, when stated, states a value; absence is `None`.
    Present,
    /// The key is required and `null` is `None`.
    Nullable,
}

fn write_spelling(field: &syn::Field, optional: bool) -> WriteSpelling {
    if states_skip(field) {
        WriteSpelling::Omitted
    } else if optional {
        WriteSpelling::Null
    } else {
        WriteSpelling::Always
    }
}

/// Whether this field states a serde `default`.
pub(crate) fn states_default(field: &syn::Field) -> bool {
    serde_states(&field.attrs, &["default"])
}

/// Whether this field states a serde `skip_serializing_if`.
pub(crate) fn states_skip(field: &syn::Field) -> bool {
    serde_states(&field.attrs, &["skip_serializing_if"])
}

/// Whether a `serde` attribute among `attrs` states one of `keys`.
pub(crate) fn serde_states(attrs: &[syn::Attribute], keys: &[&str]) -> bool {
    attrs.iter().any(|attribute| {
        if !attribute.path().is_ident("serde") {
            return false;
        }
        let mut stated = false;
        attribute
            .parse_nested_meta(|meta| {
                if keys.iter().any(|key| meta.path.is_ident(key)) {
                    stated = true;
                }
                skip_meta_value(&meta)?;
                Ok(())
            })
            .expect("every serde attribute in the wire crates parses as a nested meta list");
        stated
    })
}

/// The last string a `serde` attribute among `attrs` gives to one of `keys`.
pub(crate) fn serde_string(attrs: &[syn::Attribute], keys: &[&str]) -> Option<String> {
    let mut named = None;
    for attribute in attrs {
        if !attribute.path().is_ident("serde") {
            continue;
        }
        attribute
            .parse_nested_meta(|meta| {
                let wanted = keys.iter().any(|key| meta.path.is_ident(key));
                if meta.input.peek(syn::Token![=]) {
                    let literal: syn::Lit = meta.value()?.parse()?;
                    if let syn::Lit::Str(text) = &literal {
                        if wanted {
                            named = Some(text.value());
                        }
                    }
                } else {
                    skip_meta_value(&meta)?;
                }
                Ok(())
            })
            .expect("every serde attribute in the wire crates parses as a nested meta list");
    }
    named
}

fn is_option_type(ty: &syn::Type) -> bool {
    if let syn::Type::Reference(borrowed) = ty {
        return is_option_type(&borrowed.elem);
    }
    let syn::Type::Path(path) = ty else {
        return false;
    };
    path.qself.is_none()
        && path
            .path
            .segments
            .last()
            .is_some_and(|segment| segment.ident == "Option")
}

fn hand_written_impls() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("the repository root sits two levels above the crate manifest")
        .to_path_buf();
    let mut found = Vec::new();
    for source in [
        "crates/cadmpeg-ir/src",
        "crates/cadmpeg-core/src",
        "crates/cadmpeg-asm/src",
    ] {
        let mut files = Vec::new();
        collect_rust_sources(&root.join(source), &mut files)
            .unwrap_or_else(|error| panic!("cannot collect {source}: {error}"));
        for file in files {
            let relative = file
                .strip_prefix(&root)
                .expect("a collected source sits under the repository root")
                .to_string_lossy()
                .replace('\\', "/");
            if is_test_path(&relative) {
                continue;
            }
            let parsed_file = parse_source(&file, &relative);
            let parsed = &parsed_file.1;
            collect_hand_impls(&parsed.items, &relative, &mut found);
        }
    }
    found.sort();
    found
}

fn collect_hand_impls(items: &[syn::Item], relative: &str, found: &mut Vec<(String, String)>) {
    for item in items {
        match item {
            syn::Item::Impl(implementation) => {
                if let Some(name) = deserialize_impl_target(implementation) {
                    found.push((relative.to_owned(), name));
                }
            }
            syn::Item::Mod(module) => {
                if is_test_module(module) {
                    continue;
                }
                if let Some((_, nested)) = &module.content {
                    collect_hand_impls(nested, relative, found);
                }
            }
            syn::Item::Macro(macro_item) => {
                for name in macro_body_impl_targets(&macro_item.mac.tokens) {
                    found.push((relative.to_owned(), name));
                }
            }
            _ => {}
        }
    }
}

pub(crate) fn is_test_module(module: &syn::ItemMod) -> bool {
    module.attrs.iter().any(|attribute| {
        if !attribute.path().is_ident("cfg") {
            return false;
        }
        let mut requires_test = false;
        attribute
            .parse_nested_meta(|meta| {
                requires_test = cfg_requires_test(&meta)?;
                Ok(())
            })
            .expect("every cfg attribute in the wire crates parses");
        requires_test
    })
}

fn cfg_requires_test(meta: &syn::meta::ParseNestedMeta<'_>) -> syn::Result<bool> {
    if meta.path.is_ident("test") {
        return Ok(true);
    }
    if meta.path.is_ident("all") {
        let mut has_argument = false;
        let mut requires_test = false;
        meta.parse_nested_meta(|nested| {
            has_argument = true;
            requires_test |= cfg_requires_test(&nested)?;
            Ok(())
        })?;
        return Ok(has_argument && requires_test);
    }
    if meta.path.is_ident("any") {
        let mut has_argument = false;
        let mut every_branch_requires_test = true;
        meta.parse_nested_meta(|nested| {
            has_argument = true;
            every_branch_requires_test &= cfg_requires_test(&nested)?;
            Ok(())
        })?;
        return Ok(has_argument && every_branch_requires_test);
    }
    if meta.path.is_ident("not") {
        meta.parse_nested_meta(|nested| {
            cfg_requires_test(&nested)?;
            Ok(())
        })?;
        return Ok(false);
    }
    if meta.input.peek(syn::Token![=]) {
        let _: syn::Lit = meta.value()?.parse()?;
    } else if meta.input.peek(syn::token::Paren) {
        meta.parse_nested_meta(|nested| {
            cfg_requires_test(&nested)?;
            Ok(())
        })?;
    }
    Ok(false)
}

fn deserialize_impl_target(implementation: &syn::ItemImpl) -> Option<String> {
    let (path, _) = implementation.trait_.as_ref()?;
    let deserialize = path.segments.last()?;
    if deserialize.ident != "Deserialize" {
        return None;
    }
    let syn::PathArguments::AngleBracketed(arguments) = &deserialize.arguments else {
        return None;
    };
    if !arguments
        .args
        .iter()
        .any(|argument| matches!(argument, syn::GenericArgument::Lifetime(_)))
    {
        return None;
    }
    match implementation.self_ty.as_ref() {
        syn::Type::Path(typed) => Some(typed.path.segments.last()?.ident.to_string()),
        _ => None,
    }
}

fn macro_body_impl_targets(tokens: &proc_macro2::TokenStream) -> Vec<String> {
    let mut flat = Vec::new();
    flatten_tokens(tokens, &mut flat);
    let mut targets = Vec::new();
    for index in 0..flat.len() {
        if flat.get(index).map(String::as_str) != Some("Deserialize")
            || flat.get(index + 1).map(String::as_str) != Some("<")
        {
            continue;
        }
        let Some(mut cursor) = index.checked_add(2) else {
            continue;
        };
        if flat
            .get(cursor)
            .is_some_and(|token| token.starts_with('\'') && token.len() > 1)
        {
            cursor += 1;
        } else if flat.get(cursor).map(String::as_str) == Some("'") {
            cursor += 2;
        } else {
            continue;
        }
        if flat.get(cursor).map(String::as_str) != Some(">")
            || flat.get(cursor + 1).map(String::as_str) != Some("for")
        {
            continue;
        }
        let after = cursor + 2;
        let Some(first) = flat.get(after) else {
            continue;
        };
        if first == "$" {
            if let Some(second) = flat.get(after + 1) {
                targets.push(format!("${second}"));
            }
        } else {
            targets.push(first.clone());
        }
    }
    targets
}

pub(crate) fn flatten_tokens(tokens: &proc_macro2::TokenStream, flat: &mut Vec<String>) {
    for tree in tokens.clone() {
        match tree {
            proc_macro2::TokenTree::Group(group) => flatten_tokens(&group.stream(), flat),
            other => flat.push(other.to_string()),
        }
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "crate",
    "do", "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl",
    "in", "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
    "return", "self", "Self", "static", "struct", "super", "trait", "true", "try", "type",
    "typeof", "unsafe", "unsized", "use", "virtual", "where", "while", "yield",
];

fn read_source(file: &Path) -> String {
    unraw(&std::fs::read_to_string(file).expect("read source"))
}

fn repo_root_dir() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .expect("the repository root sits two levels above the crate manifest")
            .to_path_buf()
    })
}

pub(crate) fn parse_source(file: &Path, relative: &str) -> std::rc::Rc<(String, syn::File)> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    thread_local! {
        static CACHE: RefCell<HashMap<PathBuf, Rc<(String, syn::File)>>> = RefCell::new(HashMap::new());
    }

    if file.starts_with(repo_root_dir()) {
        if let Some(cached) = CACHE.with(|cache| cache.borrow().get(file).cloned()) {
            return cached;
        }
        let text = read_source(file);
        let parsed = syn::parse_file(&text)
            .map_err(|error| format!("{relative} does not parse: {error}"))
            .expect("every source file in the wire crates parses");
        let entry = Rc::new((text, parsed));
        CACHE.with(|cache| {
            cache
                .borrow_mut()
                .insert(file.to_path_buf(), Rc::clone(&entry));
        });
        return entry;
    }
    let text = read_source(file);
    let parsed = syn::parse_file(&text)
        .map_err(|error| format!("{relative} does not parse: {error}"))
        .expect("every source file in the wire crates parses");
    Rc::new((text, parsed))
}

fn unraw(text: &str) -> String {
    let is_ident = |c: char| c.is_alphanumeric() || c == '_';
    let mut unrawn = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("r#") {
        unrawn.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let length = after.find(|c: char| !is_ident(c)).unwrap_or(after.len());
        let name = &after[..length];
        let bounded = unrawn
            .chars()
            .next_back()
            .is_none_or(|c| !is_ident(c) && c != '#');
        let starts = name
            .chars()
            .next()
            .is_some_and(|c| c.is_alphabetic() || c == '_');
        if !(bounded && starts) || RUST_KEYWORDS.contains(&name) {
            unrawn.push_str("r#");
        }
        unrawn.push_str(name);
        rest = &after[length..];
    }
    unrawn.push_str(rest);
    unrawn
}

pub(crate) fn is_test_path(relative: &str) -> bool {
    relative.ends_with("/tests.rs")
        || relative.ends_with("_tests.rs")
        || relative.contains("/tests/")
        || relative.contains("/test_support")
}

pub(crate) fn collect_rust_sources(
    directory: &Path,
    found: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(directory)
        .map_err(|error| format!("{}: {error}", directory.display()))?;
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", directory.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rust_sources(&path, found)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod scanner_tests {
    use super::{
        collect_hand_impls, collect_rust_sources, deserialize_impl_target, is_test_module,
        macro_body_impl_targets,
    };

    #[test]
    fn cfg_classification_requires_a_test_only_expression() {
        let feature: syn::ItemMod =
            syn::parse_str(r#"#[cfg(feature = "testing")] mod production {}"#)
                .expect("parse feature-gated module");
        assert!(!is_test_module(&feature));

        let mixed: syn::ItemMod =
            syn::parse_str(r#"#[cfg(any(test, feature = "production"))] mod production {}"#)
                .expect("parse mixed module");
        assert!(!is_test_module(&mixed));

        let test_only: syn::ItemMod =
            syn::parse_str(r#"#[cfg(all(test, feature = "test_helpers"))] mod tests {}"#)
                .expect("parse test-only module");
        assert!(is_test_module(&test_only));

        let production: syn::ItemMod =
            syn::parse_str("#[cfg(not(test))] mod production {}").expect("parse production module");
        assert!(!is_test_module(&production));
    }

    #[test]
    fn manual_deserialize_census_accepts_a_named_lifetime() {
        let implementation: syn::ItemImpl =
            syn::parse_str("impl<'wire> serde::Deserialize<'wire> for Manual {}")
                .expect("parse manual Deserialize impl");
        assert_eq!(
            deserialize_impl_target(&implementation),
            Some("Manual".into())
        );

        let static_impl: syn::ItemImpl =
            syn::parse_str("impl serde::Deserialize<'static> for Manual {}").expect("parse");
        assert_eq!(deserialize_impl_target(&static_impl), Some("Manual".into()));

        let elided_impl: syn::ItemImpl =
            syn::parse_str("impl serde::Deserialize<'_> for Manual {}").expect("parse");
        assert_eq!(deserialize_impl_target(&elided_impl), Some("Manual".into()));
    }

    #[test]
    fn macro_deserialize_census_accepts_a_named_lifetime() {
        let file: syn::File = syn::parse_str(
            r"
                macro_rules! make_reader {
                    ($name:ident) => {
                        impl<'wire> serde::Deserialize<'wire> for $name {}
                    };
                }
            ",
        )
        .expect("parse macro");
        let syn::Item::Macro(item) = &file.items[0] else {
            panic!("the fixture is a macro");
        };
        assert_eq!(macro_body_impl_targets(&item.mac.tokens), vec!["$name"]);
    }

    #[test]
    fn hand_impl_scanner_preserves_duplicate_impls_and_macro_routes() {
        let file: syn::File = syn::parse_str(
            r"
                impl<'wire> serde::Deserialize<'wire> for Manual {}
                impl<'wire> serde::Deserialize<'wire> for Manual {}
                mod nested {
                    impl<'wire> serde::Deserialize<'wire> for Nested {}
                }
                macro_rules! make_reader {
                    ($name:ident) => {
                        impl<'wire> serde::Deserialize<'wire> for $name {}
                    };
                }
            ",
        )
        .expect("parse duplicate reader fixture");
        let mut found = Vec::new();
        collect_hand_impls(&file.items, "fixture.rs", &mut found);
        assert_eq!(
            found,
            vec![
                ("fixture.rs".to_owned(), "Manual".to_owned()),
                ("fixture.rs".to_owned(), "Manual".to_owned()),
                ("fixture.rs".to_owned(), "Nested".to_owned()),
                ("fixture.rs".to_owned(), "$name".to_owned()),
            ]
        );
    }

    #[test]
    fn source_collector_reports_a_missing_root() {
        let missing = std::env::temp_dir().join(format!(
            "cadmpeg-unknown-key-sweep-missing-{}",
            std::process::id()
        ));
        assert!(
            !missing.exists(),
            "test path unexpectedly exists: {missing:?}"
        );

        let mut found = Vec::new();
        let error = collect_rust_sources(&missing, &mut found)
            .expect_err("a missing source root must fail the census");
        assert!(error.contains(&missing.display().to_string()));
        let cause = std::fs::read_dir(&missing).expect_err("the source root is absent");
        assert_eq!(cause.kind(), std::io::ErrorKind::NotFound);
        assert!(error.contains(&cause.to_string()), "{error}");
    }
}
