// SPDX-License-Identifier: Apache-2.0
//! The materials that a part names, and the density and the rendering that its
//! material container states for them (`catia.md` §7.4).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::physics::KG_PER_M3_TO_KG_PER_MM3;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::Color;

use super::display::{display_name, stated_text};
use super::entity_record::CatiaEntityRecord;
use super::feature_tree::compact_entries;
use super::named_records::{NamedRecord, NamedRecords};
use super::named_value::{named_value, StoredValue};
use super::{CatiaCatalog, CatiaNative};

pub(crate) const MATERIAL_FIELD: &str = "MaterialLiteral";

const CONTAINER_CLASS: &str = "CATMaterialCont";
const NO_MATERIAL: &str = "None";
const RENDERING: &str = "RenderingMaterial";
const RENDERING_SCALARS: [&str; 7] = [
    "Contrast",
    "Luminosity",
    "Reflectivity",
    "Refraction",
    "Shininess",
    "SpecularExponent",
    "Transparency",
];
const RENDERING_COLORS: [&str; 3] = ["AmbientColor", "SpecularColor", "TransparencyColor"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredName<'c> {
    Text(&'c str),
    Unread,
}

pub(crate) fn stored_name<'c>(
    entity: &CatiaEntityRecord,
    catalog: &'c CatiaCatalog,
) -> Option<StoredName<'c>> {
    let (class, name) = compact_entries(entity.definition_prefix(), catalog)?;
    if class.value != "String" || name.value != "Material" {
        return None;
    }
    match named_value(entity, catalog).map(|named| named.value) {
        Some(StoredValue::Text(NO_MATERIAL)) => None,
        Some(StoredValue::Text(text)) if !text.trim().is_empty() => Some(StoredName::Text(text)),
        _ => Some(StoredName::Unread),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StoredDensity {
    Absent,
    Stated(PositiveReal),
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rendering {
    pub(crate) diffuse: Option<Color>,
    pub(crate) properties: BTreeMap<NonBlankString, FiniteReal>,
    pub(crate) textured: bool,
    pub(crate) unread: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StoredRendering {
    Absent,
    Stated(Box<Rendering>),
    Unread,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Described {
    pub(crate) density: StoredDensity,
    pub(crate) rendering: StoredRendering,
}

pub(crate) fn described<'n>(
    native: &'n CatiaNative,
    named: &NamedRecords<'n>,
) -> BTreeMap<&'n str, Described> {
    let containers = native
        .object_graphs
        .iter()
        .filter(|graph| {
            graph
                .outer_container
                .as_ref()
                .is_some_and(|container| container.class_name == CONTAINER_CLASS)
        })
        .map(|graph| graph.id.as_str())
        .collect::<BTreeSet<_>>();
    let mut described = BTreeMap::<_, Described>::new();
    for graph in named.graphs() {
        if !containers.contains(graph.id) {
            continue;
        }
        for material in named.records(graph) {
            if !names(material, |class, _| class == "MaterialFeature") {
                continue;
            }
            let label = stated_text(material.properties(), "Label")
                .or_else(|| display_name(material.entity, material.catalog));
            if let Some(label) = label {
                let stored = Described {
                    density: density(named, material),
                    rendering: rendering(named, material),
                };
                match described.entry(label) {
                    Entry::Vacant(entry) => {
                        entry.insert(stored);
                    }
                    Entry::Occupied(mut entry) => {
                        let first = entry.get_mut();
                        if first.density != stored.density {
                            first.density = StoredDensity::Unread;
                        }
                        if first.rendering != stored.rendering {
                            first.rendering = StoredRendering::Unread;
                        }
                    }
                }
            }
        }
    }
    described
}

fn rendering<'n>(named: &NamedRecords<'n>, material: &NamedRecord<'n>) -> StoredRendering {
    let record = match listed(named, material, "ApplicativeSpecList", |_, name| {
        name == RENDERING
    }) {
        Listed::None => return StoredRendering::Absent,
        Listed::One(record) => record,
        Listed::Unread => return StoredRendering::Unread,
    };
    let stored = record.properties();
    let mut unread = false;
    let mut color = |name| {
        let color = stored.reals(name).and_then(|reals| {
            let [r, g, b] = <[f64; 3]>::try_from(reals).ok()?;
            Color::new(r, g, b, 1.0)
        });
        unread |= color.is_none() && !stored.is_unset(name);
        color
    };
    let diffuse = color("DiffuseColor");
    let mut properties = BTreeMap::new();
    let colors: Vec<_> = RENDERING_COLORS
        .into_iter()
        .filter_map(|name| Some((name, color(name)?)))
        .collect();
    drop(color);
    for (name, Color { r, g, b, .. }) in colors {
        unread |= !cadmpeg_ir::appearance::Appearance::set_channel(
            &mut properties,
            name,
            &[Some(r.get()), Some(g.get()), Some(b.get())],
        );
    }
    for name in RENDERING_SCALARS {
        match stored.reals(name).as_deref() {
            Some([value]) => {
                if let (Some(key), Some(real)) =
                    (NonBlankString::new(name), FiniteReal::new(*value))
                {
                    properties.insert(key, real);
                }
            }
            _ => unread |= !stored.is_unset(name),
        }
    }
    let rendering = Rendering {
        diffuse,
        properties,
        textured: stated_text(stored, "Texture").is_some(),
        unread,
    };
    if rendering.diffuse.is_some() || !rendering.properties.is_empty() || rendering.textured {
        StoredRendering::Stated(Box::new(rendering))
    } else if unread {
        StoredRendering::Unread
    } else {
        StoredRendering::Absent
    }
}

fn density<'n>(named: &NamedRecords<'n>, material: &NamedRecord<'n>) -> StoredDensity {
    let isotropic = listed(named, material, "ApplicativeSpecList", |class, _| {
        class == "SAMIsotropicMaterial"
    });
    let isotropic = match isotropic {
        Listed::None => return StoredDensity::Absent,
        Listed::One(isotropic) => isotropic,
        Listed::Unread => return StoredDensity::Unread,
    };
    let density = match listed(named, isotropic, "SonsList", |_, name| name == "SAMDensity") {
        Listed::None => return StoredDensity::Absent,
        Listed::One(density) => density,
        Listed::Unread => return StoredDensity::Unread,
    };
    let stored = match named_value(density.entity, density.catalog).map(|named| named.value) {
        Some(StoredValue::Real(value)) => PositiveReal::new(value * KG_PER_M3_TO_KG_PER_MM3),
        _ => None,
    };
    stored.map_or(StoredDensity::Unread, StoredDensity::Stated)
}

enum Listed<T> {
    None,
    One(T),
    Unread,
}

fn listed<'r, 'n>(
    named: &'r NamedRecords<'n>,
    owner: &NamedRecord<'n>,
    field: &str,
    selects: impl Fn(&str, &str) -> bool,
) -> Listed<&'r NamedRecord<'n>> {
    let fields = owner.fields();
    let Some(members) = fields.list(field) else {
        return if fields.is_complete() && !fields.contains(field) {
            Listed::None
        } else {
            Listed::Unread
        };
    };
    let mut members = members
        .iter()
        .filter_map(|member| named.record(&owner.entity.object_graph, *member))
        .filter(|record| names(record, &selects));
    match (members.next(), members.next()) {
        (None, _) => Listed::None,
        (Some(member), None) => Listed::One(member),
        _ => Listed::Unread,
    }
}

fn names(record: &NamedRecord<'_>, selects: impl Fn(&str, &str) -> bool) -> bool {
    compact_entries(record.entity.definition_prefix(), record.catalog)
        .is_some_and(|(class, name)| selects(&class.value, &name.value))
}

#[cfg(test)]
mod tests;
