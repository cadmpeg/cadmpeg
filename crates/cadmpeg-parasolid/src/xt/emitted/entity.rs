// SPDX-License-Identifier: Apache-2.0
//! Emitted stream-scope entity records: ATTRIBUTE nodes, entity headers, and
//! linked colour records.
//!
//! The host keeps the metadata semantics: body membership, face atoms, body
//! modifiers, face keys, colour binding, and the `Facts` fields.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_ir::topology::Color;

use crate::records::node_type::ATTRIBUTE;
use crate::records::PrimaryRecords;

/// The native two-byte word at `at`.
pub(crate) fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    View::u16_be_at(bytes, at).map(u32::from)
}

/// The `entity_common_header` emitted record layout.
pub mod entity_common_header {
    /// Record layout constant.
    pub const LEN: usize = 12;
    /// Record layout constant.
    pub const FLAGS: usize = 0;
    /// Record layout constant.
    pub const ATTR: usize = 4;
    /// Record layout constant.
    pub const SEQ: usize = 6;
    /// Record layout constant.
    pub const DISC: usize = 10;
}

/// The `integer_values_header` emitted record layout.
pub mod integer_values_header {
    /// Record layout constant.
    pub const LEN: usize = 6;
    /// Record layout constant.
    pub const COUNT: usize = 0;
    /// Record layout constant.
    pub const NODE_INDEX: usize = 4;
}

use self::entity_common_header as entity_hdr;
use self::integer_values_header as int_values;

#[derive(Debug, Clone)]
/// One framed stream-scope entity record.
pub struct EntityRecord {
    /// Stream-local transmit index.
    pub attr: u32,
    /// The entity sequence number.
    pub seq: u32,
    /// The definition node id.
    pub disc: u32,
    /// The reference cells.
    pub refs: Vec<u32>,
    /// First byte after the record.
    pub end: usize,
}

/// Number of pointer fields in one bare XT ATTRIBUTE node.
///
/// The low flag byte is the value count. Every attribute has five pointer
/// fields before its values, regardless of the definition node it references.
pub fn attribute_slot_count(flo: u8) -> Option<usize> {
    (1..=0x20).contains(&flo).then_some(5 + usize::from(flo))
}

/// The reference cells at `at`, prefixed or fixed width.
pub(crate) fn refs(
    body: &[u8],
    at: usize,
    count: usize,
    prefixed: bool,
) -> Option<(Vec<u32>, usize)> {
    if prefixed {
        if body.get(at) != Some(&1) {
            return None;
        }
        let mut out = Vec::new();
        let mut p = at;
        while body.get(p) == Some(&1) {
            out.push(word_at(body, p.checked_add(1)?)?);
            p = p.checked_add(3)?;
        }
        if !out.is_empty() && body.get(p) == Some(&0) {
            return p.checked_add(1).map(|end| (out, end));
        }
    }
    let mut refs = Vec::new();
    let mut end = at;
    for _ in 0..count {
        refs.push(crate::pointer::read_at(body, &mut end)?);
    }
    Some((refs, end))
}

/// The common header of one stream-scope record.
pub(crate) struct EntityHeader {
    /// The header flag word.
    pub(crate) flags: u32,
    /// Stream-local transmit index.
    pub(crate) attr: u32,
    /// The entity sequence number.
    pub(crate) seq: u32,
    /// The definition node id.
    pub(crate) disc: u32,
    /// The offset of the field cells.
    pub(crate) fields: usize,
}

/// The common header at `p`, when it frames.
pub(crate) fn attribute_header(bytes: &[u8], p: usize) -> Option<EntityHeader> {
    bytes.get(p..p.checked_add(entity_hdr::LEN)?)?;
    let flags = View::u32_be_at(bytes, p + entity_hdr::FLAGS)?;
    let mut at = p + entity_hdr::ATTR;
    let attr = crate::pointer::read_at(bytes, &mut at)?;
    let shifted = at.checked_sub(entity_hdr::SEQ)?;
    let seq = View::u32_be_at(bytes, shifted + entity_hdr::SEQ)?;
    at = shifted + entity_hdr::DISC;
    let disc = crate::pointer::read_at(bytes, &mut at)?;
    Some(EntityHeader {
        flags,
        attr,
        seq,
        disc,
        fields: at,
    })
}

/// The integer-values header at `p`, when it frames.
pub(crate) fn integer_values_header(bytes: &[u8], p: usize) -> Option<(u32, u32, usize)> {
    bytes.get(p..p.checked_add(int_values::LEN)?)?;
    let count = View::u32_be_at(bytes, p + int_values::COUNT)?;
    let mut at = p + int_values::NODE_INDEX;
    let node = crate::pointer::read_at(bytes, &mut at)?;
    (node > 1).then_some((count, node, at))
}

/// Every framed stream-scope entity record of a body.
pub fn scan_entities(body: &[u8], prefixed: bool) -> Vec<EntityRecord> {
    // A body shorter than one entity header holds no entity record.
    let Some(scan_end) = body.len().checked_sub(25) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for off in 0..scan_end {
        if body.get(off..off + 2) != Some(&[0x00, 0x51]) {
            continue;
        }
        let mut p = off + 2;
        if body.get(p) == Some(&0xff) {
            p += 1;
        }
        let Some(EntityHeader {
            flags,
            attr,
            seq,
            disc,
            fields,
        }) = attribute_header(body, p)
        else {
            continue;
        };
        let [_, _, _, flo] = flags.to_be_bytes();
        if attr <= 1 || seq == 0 || !(1..=0x20).contains(&flo) {
            continue;
        }
        let count = if prefixed {
            0
        } else {
            let Some(count) = attribute_slot_count(flo) else {
                continue;
            };
            count
        };
        let Some((refs, end)) = refs(body, fields, count, prefixed) else {
            continue;
        };
        out.push(EntityRecord {
            attr,
            seq,
            disc,
            refs,
            end,
        });
    }
    out
}

/// The linked colour record at `off`, when it frames.
pub fn color_record(body: &[u8], off: usize) -> Option<(u32, Color, usize)> {
    if body.get(off..off + 2) != Some(&[0x00, 0x53]) {
        return None;
    }
    let mut p = off + 2;
    if body.get(p) == Some(&0xff) {
        p += 1;
    }
    let (count, attr, data) = integer_values_header(body, p)?;
    if count & 0xff != 3 {
        return None;
    }
    let [r, g, b] = [
        View::f64_be_at(body, data)?,
        View::f64_be_at(body, data + 8)?,
        View::f64_be_at(body, data + 16)?,
    ];
    if attr <= 1
        || ![r, g, b]
            .iter()
            .all(|value| value.is_finite() && (0.0..=1.0).contains(value))
    {
        return None;
    }
    let color = Color::new(r, g, b, 1.0)?;
    Some((attr, color, data + 24))
}

#[derive(Debug, Clone, Copy)]
/// One colour record linked to an entity.
pub struct FramedColor {
    /// The stored colour.
    pub color: Color,
    /// Byte offset of the colour record.
    pub offset: usize,
    /// The sequence of the parent entity.
    pub parent_seq: u32,
}

/// The linked colour records by face and colour attr.
pub fn linked_colors(
    body: &[u8],
    entities: &[EntityRecord],
) -> HashMap<(u32, u32), Vec<FramedColor>> {
    let mut colors = HashMap::<(u32, u32), Vec<FramedColor>>::new();
    for parent in entities {
        let mut linked_faces: HashSet<u32> = parent.refs.iter().copied().collect();
        linked_faces.insert(parent.attr);
        let mut at = parent.end;
        while let Some((color_attr, color, end)) = color_record(body, at) {
            let framed = FramedColor {
                color,
                offset: at,
                parent_seq: parent.seq,
            };
            for face_attr in linked_faces.iter().copied().filter(|attr| *attr > 1) {
                colors
                    .entry((face_attr, color_attr))
                    .or_default()
                    .push(framed);
            }
            at = end;
        }
    }
    colors
}

/// The latest agreeing colour among `candidates`.
pub fn current_linked_color(candidates: &[FramedColor]) -> Option<FramedColor> {
    let current_seq = candidates
        .iter()
        .map(|candidate| candidate.parent_seq)
        .max()?;
    let mut current = candidates
        .iter()
        .copied()
        .filter(|candidate| candidate.parent_seq == current_seq);
    let first = current.next()?;
    current
        .all(|candidate| candidate.color == first.color)
        .then_some(first)
}

/// The attribute entity records of a node sequence whose body starts at
/// `body_offset`, read from its `ATTRIBUTE` nodes.
pub struct NodeEntities(Vec<EntityRecord>);

impl NodeEntities {
    /// Consume the holder into its framed entity records.
    pub fn into_entities(self) -> Vec<EntityRecord> {
        self.0
    }

    /// `None` when a base field of an `ATTRIBUTE` node does not read. Offsets
    /// are body-relative.
    pub fn from_nodes(records: &PrimaryRecords<'_>, body_offset: usize) -> Option<Self> {
        let mut out = Vec::new();
        for node in records.nodes().filter(|node| node.kind() == ATTRIBUTE) {
            let seq = node.integer("node_id")?;
            let disc = node.pointer("definition")?;
            let mut refs = node
                .pointers([
                    "owner",
                    "next",
                    "previous",
                    "next_of_type",
                    "previous_of_type",
                ])?
                .to_vec();
            let fields = node.pointer_list("fields")?;
            let end = node.range().end.checked_sub(body_offset)?;
            if node.index() <= 1 || seq == 0 || !(1..=0x20).contains(&fields.len()) {
                continue;
            }
            refs.extend(fields);
            out.push(EntityRecord {
                attr: node.index(),
                seq,
                disc,
                refs,
                end,
            });
        }
        Some(Self(out))
    }
}

#[cfg(test)]
mod tests;
