// SPDX-License-Identifier: Apache-2.0
//! Host adapters for emitted stream-scope entity records.
//!
//! The byte parsing lives in [`cadmpeg_parasolid::xt::emitted::entity`]; this
//! module keeps the `SolidWorks` metadata semantics: face-colour binding, body
//! membership, body modifiers, face keys, and the `Facts` fields.

use cadmpeg_ir::topology::Color;
use cadmpeg_parasolid::records::PrimaryRecords;
use cadmpeg_parasolid::xt::emitted::entity as shared;

use shared::{color_record, current_linked_color, linked_colors, FramedColor};

/// Named ATTRIBUTE family whose inline `REAL_VALUES` child carries face color.
const FACE_COLOR_FAMILY: &str = "SDL/TYSA_COLOUR";

#[derive(Debug, Clone)]
pub(crate) struct FaceColor {
    pub(crate) face_attr: u32,
    pub(crate) color_attr: u32,
    pub(super) face_seq: u32,
    pub(super) stream_order: usize,
    pub(crate) color: Color,
    pub(crate) offset: usize,
    pub(crate) target: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FaceColorVersion {
    pub(super) face_attr: u32,
    pub(super) seq: u32,
    pub(super) stream_order: usize,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Facts {
    /// Number of framed top-level model entity records in the stream.
    pub(super) entity_count: usize,
    /// Face-color links whose current framed records conflict.
    pub(super) unresolved_face_colors: usize,
    /// Version of every face record that can carry a color.
    pub(super) face_color_versions: Vec<FaceColorVersion>,
    pub(super) face_colors: Vec<FaceColor>,
    /// Per-face producing-feature identities carried by Parasolid attributes.
    pub(super) face_atoms: Vec<super::attrib::RawFaceAtom>,
    pub(super) face_payloads: Vec<(u32, Vec<u32>)>,
    pub(super) body_payloads: Vec<(u32, Vec<u32>)>,
    /// Per-face `DisplayLists` table keys carried by Parasolid attributes.
    pub(super) face_keys: Vec<(u32, Vec<u32>)>,
    /// Body-to-history ordinals carried by Parasolid attributes.
    pub(super) body_modifiers: Vec<super::attrib::BodyModifier>,
}

/// The attribute entity records of a node sequence whose body starts at
/// `body_offset`, read from its `ATTRIBUTE` nodes.
pub(crate) struct NodeEntities(shared::NodeEntities);

impl NodeEntities {
    /// `None` when a base field of an `ATTRIBUTE` node does not read. Offsets
    /// are body-relative.
    pub(crate) fn from_nodes(records: &PrimaryRecords<'_>, body_offset: usize) -> Option<Self> {
        shared::NodeEntities::from_nodes(records, body_offset).map(Self)
    }
}

/// Scan non-topology entity metadata without interpreting attribute chains as
/// body membership. Typed Parasolid BODY/SHELL/REGION nodes own that relation.
pub(crate) fn scan_metadata(body: &[u8], prefixed: bool) -> Facts {
    metadata(body, prefixed, &super::attrib::Records::scan(body), None)
}

/// The entity metadata of a stream body whose attribute records are
/// `attributes`. Face colours start from `entities` when present, else from
/// the entity records scanned from `body`.
pub(crate) fn metadata(
    body: &[u8],
    prefixed: bool,
    attributes: &super::attrib::Records,
    entities: Option<NodeEntities>,
) -> Facts {
    let entities = entities.map_or_else(
        || shared::scan_entities(body, prefixed),
        |entities| entities.0.into_entities(),
    );
    let definitions = super::attrib::definition_table(attributes);
    let linked_colors = linked_colors(body, &entities);
    let mut face_colors = Vec::new();
    let mut face_color_versions = Vec::new();
    let mut unresolved_face_colors = 0;
    for face in &entities {
        let named_face_color =
            definitions.get(&face.disc).and_then(Option::as_deref) == Some(FACE_COLOR_FAMILY);
        let unnamed_definition = !definitions.contains_key(&face.disc);
        let linked_attr = face.refs.get(5).copied().filter(|attr| *attr > 1);
        let unnamed_face_color = unnamed_definition
            && (linked_attr
                .is_some_and(|color_attr| linked_colors.contains_key(&(face.attr, color_attr)))
                || color_record(body, face.end).is_some());
        if !named_face_color && !unnamed_face_color {
            continue;
        }
        face_color_versions.push(FaceColorVersion {
            face_attr: face.attr,
            seq: face.seq,
            stream_order: 0,
        });
        let framed = if let Some(color_attr) = linked_attr {
            match linked_colors.get(&(face.attr, color_attr)) {
                Some(candidates) => match current_linked_color(candidates) {
                    Some(color) => Some((color_attr, color)),
                    None => {
                        unresolved_face_colors += 1;
                        None
                    }
                },
                None => None,
            }
        } else {
            color_record(body, face.end).map(|(color_attr, color, _end)| {
                (
                    color_attr,
                    FramedColor {
                        color,
                        offset: face.end,
                        parent_seq: face.seq,
                    },
                )
            })
        };
        let Some((color_attr, framed)) = framed else {
            continue;
        };
        face_colors.push(FaceColor {
            face_attr: face.attr,
            color_attr,
            face_seq: face.seq,
            stream_order: 0,
            color: framed.color,
            offset: framed.offset,
            target: None,
        });
    }
    Facts {
        entity_count: entities.len(),
        unresolved_face_colors,
        face_color_versions,
        face_colors,
        face_atoms: super::attrib::face_atoms(attributes),
        face_payloads: super::attrib::face_payloads(attributes),
        body_payloads: super::attrib::body_payloads(attributes),
        face_keys: super::attrib::face_keys(attributes),
        body_modifiers: super::attrib::body_modifiers(attributes),
    }
}

/// The generated entity layouts must match the shared parser constants.
const _: () = {
    assert!(crate::layout::entity_common_header::LEN == shared::entity_common_header::LEN);
    assert!(crate::layout::entity_common_header::FLAGS == shared::entity_common_header::FLAGS);
    assert!(crate::layout::entity_common_header::ATTR == shared::entity_common_header::ATTR);
    assert!(crate::layout::entity_common_header::SEQ == shared::entity_common_header::SEQ);
    assert!(crate::layout::entity_common_header::DISC == shared::entity_common_header::DISC);
    assert!(crate::layout::integer_values_header::LEN == shared::integer_values_header::LEN);
    assert!(crate::layout::integer_values_header::COUNT == shared::integer_values_header::COUNT);
    assert!(
        crate::layout::integer_values_header::NODE_INDEX
            == shared::integer_values_header::NODE_INDEX
    );
};

#[cfg(test)]
mod tests;
