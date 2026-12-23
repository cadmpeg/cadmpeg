// SPDX-License-Identifier: Apache-2.0
//! The materials that a part names, and the density and the rendering that its
//! material container states for them (`catia.md` §7.4).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::topology::Color;

use super::display::{display_name, stated_text};
use super::entity_record::CatiaEntityRecord;
use super::feature_tree::compact_entries;
use super::named_records::{NamedRecord, NamedRecords};
use super::named_value::{named_value, StoredValue};
use super::{CatiaCatalog, CatiaNative};

/// Container field that selects the record of a material name.
pub(crate) const MATERIAL_FIELD: &str = "MaterialLiteral";

const CONTAINER_CLASS: &str = "CATMaterialCont";
/// The text of a material name where no material is applied.
const NO_MATERIAL: &str = "None";
/// The second name of the record that states how a material looks.
const RENDERING: &str = "RenderingMaterial";
/// The properties of a rendering with one real.
const RENDERING_SCALARS: [&str; 7] = [
    "Contrast",
    "Luminosity",
    "Reflectivity",
    "Refraction",
    "Shininess",
    "SpecularExponent",
    "Transparency",
];
/// The colors of a rendering beside its diffuse color.
const RENDERING_COLORS: [&str; 3] = ["AmbientColor", "SpecularColor", "TransparencyColor"];
/// One kg/m³ in kg/mm³.
const DENSITY_UNIT: f64 = 1.0e-9;

/// The material name that a record stores.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StoredName<'c> {
    Text(&'c str),
    Unread,
}

/// The material name of a record. `None` where the record stores none, or
/// states that no material is applied.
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

/// The density in kg/mm³ that a material container states for a label.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StoredDensity {
    Absent,
    Stated(PositiveReal),
    /// The density has no reading, or two materials of the label differ in it.
    Unread,
}

/// The look of a material.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Rendering {
    /// `None` where the rendering stores no diffuse color.
    pub(crate) diffuse: Option<Color>,
    /// The other stored values, by property. A component of a color has the
    /// suffix `.r`, `.g` or `.b`.
    pub(crate) properties: BTreeMap<NonBlankString, FiniteReal>,
    /// The rendering names a texture image.
    pub(crate) textured: bool,
    /// The rendering stores a value without a reading, which the other fields
    /// leave out.
    pub(crate) unread: bool,
}

/// The rendering that a material container states for a label.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum StoredRendering {
    /// The material has no rendering, or its rendering states no look.
    Absent,
    Stated(Box<Rendering>),
    /// The rendering has no reading, or two materials of the label differ in
    /// it.
    Unread,
}

/// What a material container states for a label.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Described {
    pub(crate) density: StoredDensity,
    pub(crate) rendering: StoredRendering,
}

/// The description of each material of the material containers, by label.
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
    let mut values = Vec::new();
    for name in RENDERING_COLORS {
        if let Some(Color { r, g, b, .. }) = color(name) {
            let components = [("r", r), ("g", g), ("b", b)];
            values.extend(
                components.map(|(component, value)| (format!("{name}.{component}"), value.get())),
            );
        }
    }
    for name in RENDERING_SCALARS {
        match stored.reals(name).as_deref() {
            Some([value]) => values.push((name.to_owned(), *value)),
            _ => unread |= !stored.is_unset(name),
        }
    }
    let rendering = Rendering {
        diffuse,
        properties: values
            .into_iter()
            .filter_map(|(name, value)| Some((NonBlankString::new(name)?, FiniteReal::new(value)?)))
            .collect(),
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
        Some(StoredValue::Real(value)) => PositiveReal::new(value * DENSITY_UNIT),
        _ => None,
    };
    stored.map_or(StoredDensity::Unread, StoredDensity::Stated)
}

/// The member that a list holds of one kind.
enum Listed<T> {
    None,
    One(T),
    /// The list has no reading, or holds several such members.
    Unread,
}

/// The one member of the list field `field` whose class and name `selects`
/// takes.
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

/// Whether `selects` takes the class and the name of the definition.
fn names(record: &NamedRecord<'_>, selects: impl Fn(&str, &str) -> bool) -> bool {
    compact_entries(record.entity.definition_prefix(), record.catalog)
        .is_some_and(|(class, name)| selects(&class.value, &name.value))
}

#[cfg(test)]
mod tests;
