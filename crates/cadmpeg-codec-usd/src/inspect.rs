// SPDX-License-Identifier: Apache-2.0
//! Layer inspection: the header, the layer metadata, the prim census, and
//! the layers and assets the layer names.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerRole, EntryStorage, VerbatimLabel, VerbatimSize};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_core::ContainerEntry;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::detect::Header;
use crate::text::syntax::{MetaItem, MetaValue, PrimSpec, Value};

const LAYER_ENTRY: &str = "layer";
const ATTRIBUTE_HEADER: &str = "header";
const ATTRIBUTE_PRIMS: &str = "prim_specs";
const ATTRIBUTE_PROPERTIES: &str = "property_specs";
const ATTRIBUTE_ARC: &str = "arc";

pub(crate) fn inspect<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
) -> Result<ContainerSummary, CodecError> {
    let mut source = crate::usdz::source::source(ctx, root, None)?;
    let layer = crate::usdz::source::parse(ctx, &mut source, None)?;
    let given_up = source.given_up.take().map(|part| part.loss());
    source.losses.extend(given_up);
    let bytes = source.layer.window();
    let mut attributes = BTreeMap::new();
    let header = match &source.header {
        Header::Text { .. } => bytes
            .split(|byte| matches!(byte, b'\n' | b'\r'))
            .next()
            .map(|line| String::from_utf8_lossy(line).into_owned()),
        Header::Binary {
            version: [major, minor, patch],
        } => Some(format!("PXR-USDC {major}.{minor}.{patch}")),
    };
    if let Some(header) = header {
        attributes.insert(ATTRIBUTE_HEADER.to_owned(), header);
    }
    for item in &layer.metadata {
        if let Some(text) = scalar_text(item) {
            attributes.insert(item.key.clone(), text);
        }
    }
    let mut census = Census::default();
    for prim in &layer.prims {
        census.prim(prim);
    }
    attributes.insert(ATTRIBUTE_PRIMS.to_owned(), census.prims.to_string());
    attributes.insert(
        ATTRIBUTE_PROPERTIES.to_owned(),
        census.properties.to_string(),
    );
    let mut entries = vec![ContainerEntry {
        name: LAYER_ENTRY.to_owned(),
        role: ContainerRole::Document,
        storage: EntryStorage::verbatim(VerbatimLabel::Stored, u64_from_index(bytes.len())),
        attributes,
    }];
    let mut assets = BTreeMap::<String, BTreeSet<&'static str>>::new();
    crate::layers::visit_asset_paths(&layer, |arc, asset| {
        assets.entry(asset.to_owned()).or_default().insert(arc);
    });
    let kind = match &source.package {
        Some(package) => {
            let mut members = package.snapshot.container_entries(|name| {
                if name == package.root_name {
                    ContainerRole::Document
                } else if crate::usdz::is_layer_name(name) {
                    ContainerRole::ExternalReference
                } else {
                    ContainerRole::Auxiliary
                }
            });
            let positions: std::collections::HashMap<_, _> = members
                .iter()
                .enumerate()
                .rev()
                .map(|(i, m)| (m.name.clone(), i))
                .collect();
            assets.retain(|asset, arcs| {
                let Some(member) = crate::usdz::member_name(&package.root_name, asset) else {
                    return true;
                };
                let Some(entry) = positions.get(&member).and_then(|i| members.get_mut(*i)) else {
                    return true;
                };
                entry.attributes.insert(
                    ATTRIBUTE_ARC.to_owned(),
                    arcs.iter().copied().collect::<Vec<_>>().join(","),
                );
                false
            });
            entries.extend(members);
            ContainerKind::Zip
        }
        None => ContainerKind::Flat,
    };
    for (asset, arcs) in assets {
        entries.push(ContainerEntry {
            name: asset,
            role: ContainerRole::ExternalReference,
            storage: EntryStorage::Verbatim {
                label: VerbatimLabel::None,
                size: VerbatimSize::Unreported,
            },
            attributes: BTreeMap::from([(
                ATTRIBUTE_ARC.to_owned(),
                arcs.into_iter().collect::<Vec<_>>().join(","),
            )]),
        });
    }
    let types = census
        .types
        .iter()
        .map(|(name, count)| format!("{name} {count}"))
        .collect::<Vec<_>>()
        .join(", ");
    let notes = vec![format!("prim types: {types}")];
    Ok(ContainerSummary::new(
        source.layers,
        kind,
        entries,
        source.losses,
        notes,
    ))
}

fn scalar_text(item: &MetaItem) -> Option<String> {
    if item.list_op.is_some() {
        return None;
    }
    match &item.value {
        MetaValue::Value(Value::String(text) | Value::Asset(text) | Value::Identifier(text)) => {
            Some(text.clone())
        }
        MetaValue::Value(Value::Number(number)) => Some(match number.integer {
            Some(integer) => integer.to_string(),
            None => number.float.to_string(),
        }),
        _ => None,
    }
}

#[derive(Default)]
struct Census {
    prims: usize,
    properties: usize,
    types: BTreeMap<String, usize>,
}

impl Census {
    fn prim(&mut self, prim: &PrimSpec) {
        if let Some(next) = self.prims.checked_add(1) {
            self.prims = next;
        }
        let name = prim
            .type_name
            .clone()
            .unwrap_or_else(|| "untyped".to_owned());
        let entry = self.types.entry(name).or_default();
        if let Some(next) = entry.checked_add(1) {
            *entry = next;
        }
        self.body(&prim.body);
    }

    fn body(&mut self, body: &crate::text::syntax::PrimBody) {
        if let Some(next) = self.properties.checked_add(body.properties.len()) {
            self.properties = next;
        }
        for child in &body.children {
            self.prim(child);
        }
        for set in &body.variant_sets {
            for variant in &set.variants {
                self.body(&variant.body);
            }
        }
    }
}

#[cfg(test)]
mod tests;
