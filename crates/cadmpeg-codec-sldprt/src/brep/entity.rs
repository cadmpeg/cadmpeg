// SPDX-License-Identifier: Apache-2.0
//! The `SolidWorks` facts that the attribute records of one stream state:
//! face colours, face and body identities, body modifiers, and face keys.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::topology::Color;
use cadmpeg_parasolid::xt::attribute::{real_values_at, AttributeFacts, Entity51Record};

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

/// The `00 53` record of three unit-interval components at `offset`: its
/// identity, its colour, and the first byte after it.
fn color_record(bytes: &[u8], offset: usize) -> Option<(u32, Color, usize)> {
    let (xmt, rgb, end) = real_values_at::<3>(bytes, offset)?;
    rgb.iter()
        .all(|value| (0.0..=1.0).contains(value))
        .then_some(())?;
    let [red, green, blue] = rgb;
    Some((u32::from(xmt), Color::new(red, green, blue, 1.0)?, end))
}

/// The first byte after an attribute record.
fn record_end(record: &Entity51Record) -> usize {
    record.offset + record.byte_len
}

/// One colour record linked to an attribute record.
#[derive(Debug, Clone, Copy)]
struct LinkedColor {
    color: Color,
    offset: usize,
    /// The sequence of the attribute record that the colour record follows.
    parent_seq: u32,
}

/// The colour records that follow each attribute record, by the identity of
/// that record or of one that it references, and by colour identity.
fn linked_colors(
    bytes: &[u8],
    records: &[Entity51Record],
) -> HashMap<(u32, u32), Vec<LinkedColor>> {
    let mut colors = HashMap::<(u32, u32), Vec<LinkedColor>>::new();
    for parent in records {
        let mut at = record_end(parent);
        let Some(mut next) = color_record(bytes, at) else {
            continue;
        };
        let linked = parent
            .references()
            .filter(|xmt| *xmt > 1)
            .chain([u32::from(parent.xmt)])
            .collect::<HashSet<_>>();
        loop {
            let (color_attr, color, end) = next;
            for face_attr in &linked {
                colors
                    .entry((*face_attr, color_attr))
                    .or_default()
                    .push(LinkedColor {
                        color,
                        offset: at,
                        parent_seq: parent.sequence.get(),
                    });
            }
            at = end;
            let Some(following) = color_record(bytes, at) else {
                break;
            };
            next = following;
        }
    }
    colors
}

/// The colour that the candidates of the latest parent agree on.
fn current_linked_color(candidates: &[LinkedColor]) -> Option<LinkedColor> {
    let latest = candidates
        .iter()
        .map(|candidate| candidate.parent_seq)
        .max()?;
    let mut current = candidates
        .iter()
        .copied()
        .filter(|candidate| candidate.parent_seq == latest);
    let first = current.next()?;
    current
        .all(|candidate| candidate.color == first.color)
        .then_some(first)
}

/// The facts of a stream whose type-81 records are `records` and whose
/// attribute facts are `attributes`. Attribute chains state no body
/// membership: the typed BODY, SHELL and REGION nodes own that relation.
pub(crate) fn metadata(
    bytes: &[u8],
    records: &[Entity51Record],
    attributes: &AttributeFacts,
) -> Facts {
    let definitions = super::attrib::definition_table(attributes);
    let linked_colors = linked_colors(bytes, records);
    let mut face_colors = Vec::new();
    let mut face_color_versions = Vec::new();
    let mut unresolved_face_colors = 0;
    for face in records {
        let face_attr = u32::from(face.xmt);
        let linked_attr = face
            .trailing_references
            .values()
            .first()
            .copied()
            .filter(|attr| *attr > 1);
        let colors_face = match definitions.get(&face.definition_xmt) {
            Some(name) => *name == Some(FACE_COLOR_FAMILY),
            None => {
                linked_attr
                    .is_some_and(|color_attr| linked_colors.contains_key(&(face_attr, color_attr)))
                    || color_record(bytes, record_end(face)).is_some()
            }
        };
        if !colors_face {
            continue;
        }
        let face_seq = face.sequence.get();
        face_color_versions.push(FaceColorVersion {
            face_attr,
            seq: face_seq,
            stream_order: 0,
        });
        let stated = if let Some(color_attr) = linked_attr {
            let Some(candidates) = linked_colors.get(&(face_attr, color_attr)) else {
                continue;
            };
            let Some(linked) = current_linked_color(candidates) else {
                unresolved_face_colors += 1;
                continue;
            };
            Some((color_attr, linked.color, linked.offset))
        } else {
            let offset = record_end(face);
            color_record(bytes, offset).map(|(color_attr, color, _)| (color_attr, color, offset))
        };
        let Some((color_attr, color, offset)) = stated else {
            continue;
        };
        face_colors.push(FaceColor {
            face_attr,
            color_attr,
            face_seq,
            stream_order: 0,
            color,
            offset,
            target: None,
        });
    }
    Facts {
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

#[cfg(test)]
mod tests;
