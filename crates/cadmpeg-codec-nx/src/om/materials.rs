// SPDX-License-Identifier: Apache-2.0
//! The materials of a `model` section and the bodies that have them
//! (`siemens_nx.md` §7.1).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::field_forms::{read_string, FieldString};
use super::model_objects::ModelObjectTable;
use super::object_fields::{target, Objects, Section};
use super::TypeDefinition;

const MATERIAL_CLASS: &str = "UGS::PHYS_material";
const MATERIAL_TYPE: i64 = 136;
/// The area of a material with the links to its bodies.
const BODY_AREA: i64 = 0x2801_78a1;

/// One material record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Material {
    pub(crate) source_offset: u64,
    pub(crate) name: Option<String>,
    /// The file of the library that the material came from. `None` for a
    /// material that was made in the part.
    pub(crate) library: Option<String>,
    /// The places of the body objects.
    pub(crate) bodies: Vec<usize>,
}

/// The materials of a `model` section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Materials {
    pub(crate) read: Vec<Material>,
    /// The number of material records that do not read.
    pub(crate) unread: usize,
    /// Whether the chain of material records reads to its end.
    pub(crate) complete: bool,
}

pub(crate) fn declares_materials(classes: &[TypeDefinition<'_>]) -> bool {
    classes.iter().any(|class| class.name == MATERIAL_CLASS)
}

/// Reads the materials of a section, whose object table can be missing.
pub(crate) fn materials(
    table: Option<&ModelObjectTable<'_>>,
    classes: &[TypeDefinition<'_>],
) -> Materials {
    let section = table.map(|table| Section {
        objects: Objects::Model(table),
        classes,
    });
    let Some((section, heads)) = section.and_then(|section| {
        let heads = section.chain_heads()?;
        Some((section, heads))
    }) else {
        return Materials::default();
    };
    let (records, complete) = section.chain(&heads, MATERIAL_TYPE);
    let mut found = Materials {
        complete,
        ..Materials::default()
    };
    let read = records
        .iter()
        .filter(|index| !section.is_absent(**index, MATERIAL_TYPE))
        .map(|index| material(&section, *index))
        .collect::<Vec<_>>();
    found.unread = read.iter().filter(|material| material.is_none()).count();
    found.read = read.into_iter().flatten().collect();
    found
}

fn material(section: &Section<'_>, index: usize) -> Option<Material> {
    let mut fields = section.record(index)?;
    let head = fields.head()?;
    (head.kind == MATERIAL_TYPE).then_some(())?;
    let library = match fields.read(read_string)? {
        FieldString::Empty => "",
        FieldString::Own(text) => std::str::from_utf8(text).ok()?,
        FieldString::Listed => return None,
    };
    let bodies = head.area(BODY_AREA).iter().map(|link| target(*link));
    let stated = |text: &str| (!text.trim().is_empty()).then(|| text.to_owned());
    Some(Material {
        source_offset: fields.source_offset,
        name: head.name.as_deref().and_then(stated),
        library: stated(library),
        bodies: bodies.collect::<Option<_>>()?,
    })
}

#[cfg(test)]
mod tests;
