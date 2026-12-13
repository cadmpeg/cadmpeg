// SPDX-License-Identifier: Apache-2.0
//! Emitted attribute dictionary records: definitions, integer lists, and
//! attribute instances.
//!
//! The host keeps the attribute family names and the feature identity bound to
//! face, body, and key attributes; this module owns the byte parsing only.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use crate::records::node_type::{ATTRIBUTE, ATTRIB_DEF, ATT_DEF_ID, INT_VALUES};
use crate::records::PrimaryRecords;
use cadmpeg_core::decode::View;

/// The native two-byte word at `at`.
pub(crate) fn word_at(bytes: &[u8], at: usize) -> Option<u32> {
    View::u16_be_at(bytes, at).map(u32::from)
}

/// The `attribute_definition_short_refs` emitted record layout.
pub mod attribute_definition_short_refs {
    /// Record layout constant.
    pub const LEN: usize = 38;
    /// Record layout constant.
    pub const FIELD_COUNT: usize = 0;
    /// Record layout constant.
    pub const NODE_INDEX: usize = 4;
    /// Record layout constant.
    pub const NEXT_DEFINITION: usize = 6;
    /// Record layout constant.
    pub const IDENTIFIER: usize = 8;
    /// Record layout constant.
    pub const ACTIONS: usize = 14;
    /// Record layout constant.
    pub const FIELD_NAMES: usize = 22;
    /// Record layout constant.
    pub const LEGAL_OWNERS: usize = 24;
}

/// The `attribute_instance_00_51` emitted record layout.
pub mod attribute_instance_00_51 {
    /// Record layout constant.
    pub const ZERO_SELECTOR: usize = 6;
    /// Record layout constant.
    pub const DEFINITION_NODE_ID: usize = 10;
    /// Record layout constant.
    pub const OWNER_ATTRIBUTE_ID: usize = 12;
}

/// The `attribute_short_references` emitted record layout.
pub mod attribute_short_references {
    /// Record layout constant.
    pub const LEN: usize = 22;
    /// Record layout constant.
    pub const VALUE_COUNT: usize = 0;
    /// Record layout constant.
    pub const NODE_INDEX: usize = 4;
    /// Record layout constant.
    pub const SEQUENCE: usize = 6;
    /// Record layout constant.
    pub const OWNER: usize = 12;
}

use self::attribute_definition_short_refs as attr_def;
use self::attribute_instance_00_51 as attr_inst;
use self::attribute_short_references as attr_refs;

/// The accepted native face-identity payload widths.
pub const NATIVE_FACE_ID_WIDTHS: std::ops::RangeInclusive<usize> = 4..=7;

/// Start of a record body: the tag, then an optional `0xff` marker.
pub(crate) fn record_body(buf: &[u8], off: usize, tag: u8) -> Option<usize> {
    if buf.get(off) != Some(&0) || buf.get(off + 1) != Some(&tag) {
        return None;
    }
    let p = off + 2;
    Some(if buf.get(p) == Some(&0xff) { p + 1 } else { p })
}

/// Keep a value only when every insert for the node agrees.
pub(crate) fn consistent_insert<T: PartialEq, S: BuildHasher>(
    found: &mut HashMap<u32, Option<T>, S>,
    node: u32,
    value: T,
) {
    match found.entry(node) {
        std::collections::hash_map::Entry::Vacant(entry) => {
            entry.insert(Some(value));
        }
        std::collections::hash_map::Entry::Occupied(mut entry) => {
            if entry
                .get()
                .as_ref()
                .is_some_and(|previous| previous != &value)
            {
                *entry.get_mut() = None;
            }
        }
    }
}

/// Read a short reference cell.
pub(crate) fn short_index(buf: &[u8], at: usize) -> Option<u32> {
    word_at(buf, at).filter(|node| *node > 1 && *node <= u32::from(i16::MAX.unsigned_abs()))
}

/// The pointer at layout offset `offset` of the body at `p`, after earlier
/// wide pointers moved it by `shift` bytes; `shift` grows by two when this one
/// is wide (`parasolid.md` §1).
fn shifted_pointer(buf: &[u8], p: usize, offset: usize, shift: &mut usize) -> Option<u32> {
    let start = p.checked_add(offset)?.checked_add(*shift)?;
    let mut at = start;
    let value = crate::pointer::read_at(buf, &mut at)?;
    *shift += at - start - std::mem::size_of::<u16>();
    Some(value)
}

/// The head of the `00 50` body at `p`: its node index, identifier and field
/// count, after a complete next-definition pointer, and the bytes its wide
/// pointers add.
pub(crate) struct DefinitionHead {
    /// The definition's node index.
    pub(crate) node: u32,
    /// The node index of the definition's name record.
    pub(crate) identifier: u32,
    /// The field count.
    pub(crate) count: u32,
    /// The bytes the head's wide pointers add.
    pub(crate) shift: usize,
}

/// The head of the definition body at `p`.
pub(crate) fn definition_head(buf: &[u8], p: usize) -> Option<DefinitionHead> {
    let count = View::u32_be_at(buf, p + attr_def::FIELD_COUNT)?;
    let mut shift = 0;
    let node = shifted_pointer(buf, p, attr_def::NODE_INDEX, &mut shift)?;
    shifted_pointer(buf, p, attr_def::NEXT_DEFINITION, &mut shift)?;
    let identifier = shifted_pointer(buf, p, attr_def::IDENTIFIER, &mut shift)?;
    Some(DefinitionHead {
        node,
        identifier,
        count,
        shift,
    })
}

/// The identifier, the record bytes and the offset of the field types in
/// them, for a complete definition whose head is `head`.
pub(crate) fn definition_frame(
    buf: &[u8],
    p: usize,
    head: &DefinitionHead,
) -> Option<(u32, Vec<u8>, usize)> {
    (head.identifier > 1).then_some(())?;
    let mut shift = head.shift;
    shifted_pointer(buf, p, attr_def::FIELD_NAMES, &mut shift)?;
    let owners = p + attr_def::LEGAL_OWNERS + shift;
    let fields_start = p + attr_def::LEN + shift;
    let available = buf.len().checked_sub(fields_start)?;
    let count = cadmpeg_core::decode::bounded_len(u64::from(head.count), 1, available)?;
    let owners = buf.get(owners..fields_start)?;
    let fields = &buf[fields_start..fields_start + count];
    if owners.iter().any(|value| *value > 1) || fields.iter().any(|value| *value > 10) {
        return None;
    }
    Some((
        head.identifier,
        buf[p..fields_start + count].to_vec(),
        fields_start - p,
    ))
}

/// One named attribute definition.
pub struct NamedDefinition {
    /// The family name.
    pub name: String,
    /// The field reference cells.
    pub fields: Vec<u8>,
}

/// The definition records of a stream body, by node id.
pub(crate) fn definition_candidates(buf: &[u8]) -> HashMap<u32, Option<NamedDefinition>> {
    let mut names = HashMap::new();
    for off in 0..buf.len() {
        let Some(p) = record_body(buf, off, 0x4f) else {
            continue;
        };
        let Some(len) = View::u32_be_at(buf, p) else {
            continue;
        };
        let mut data = p + 4;
        let Some(node) = crate::pointer::read_at(buf, &mut data).filter(|node| *node > 1) else {
            continue;
        };
        let Some(available) = buf.len().checked_sub(data) else {
            continue;
        };
        let Some(len) = cadmpeg_core::decode::bounded_len(u64::from(len), 1, available) else {
            continue;
        };
        let Some(text) = buf.get(data..data + len) else {
            continue;
        };
        if text.is_empty() || text.iter().any(|byte| !byte.is_ascii_graphic()) {
            continue;
        }
        consistent_insert(&mut names, node, text.to_vec());
    }
    let mut definitions = HashMap::new();
    for off in 0..buf.len() {
        let Some(p) = record_body(buf, off, 0x50) else {
            continue;
        };
        let Some(head) = definition_head(buf, p).filter(|head| head.node > 1) else {
            continue;
        };
        if let Some(frame) = definition_frame(buf, p, &head) {
            consistent_insert(&mut definitions, head.node, frame);
        } else if head.identifier > 1
            && names.contains_key(&head.identifier)
            && u64::from(head.count) <= cadmpeg_core::decode::u64_from_index(buf.len() - p)
            && buf
                .get(p + attr_def::ACTIONS + head.shift..p + attr_def::FIELD_NAMES + head.shift)
                .is_some_and(|actions| actions.iter().all(|action| *action <= 6))
        {
            definitions.insert(head.node, None);
        }
    }
    definitions
        .into_iter()
        .map(|(node, schema)| {
            let definition = schema.and_then(|(identifier, body, fields)| {
                Some(NamedDefinition {
                    name: String::from_utf8(names.get(&identifier)?.clone()?).ok()?,
                    fields: body[fields..].to_vec(),
                })
            });
            (node, definition)
        })
        .collect()
}

/// The attribute definitions, integer lists, and attribute instances of one
/// stream.
pub struct Records {
    /// Stream-local definition records by node id.
    pub definitions: HashMap<u32, Option<NamedDefinition>>,
    /// Integer payload lists by node id.
    pub(crate) lists: HashMap<u32, Vec<u32>>,
    /// Attribute instances in stream order.
    pub instances: Vec<Instance>,
}

/// One attribute instance.
pub struct Instance {
    /// The definition node id.
    pub(crate) definition: u32,
    /// The owning entity node id.
    pub owner: u32,
    /// The field references; `None` when the field list does not frame.
    pub fields: Option<Vec<u32>>,
}

impl Records {
    /// Scan a stream body for its attribute records.
    pub fn scan(buf: &[u8]) -> Self {
        Self {
            definitions: definition_candidates(buf),
            lists: integer_lists(buf),
            instances: scanned_instances(buf),
        }
    }

    /// The attribute records of a node sequence: `ATT_DEF_ID`, `ATTRIB_DEF`,
    /// `INT_VALUES`, and `ATTRIBUTE` nodes. `None` when a base field of one of
    /// these nodes does not read or two of them share an index.
    pub fn from_nodes(records: &PrimaryRecords<'_>) -> Option<Self> {
        let mut indices = HashSet::new();
        let mut names = HashMap::new();
        let mut frames = Vec::new();
        let mut lists = HashMap::new();
        let mut instances = Vec::new();
        for node in records.nodes().filter(|node| {
            matches!(
                node.kind(),
                ATT_DEF_ID | ATTRIB_DEF | INT_VALUES | ATTRIBUTE
            )
        }) {
            indices.insert(node.index()).then_some(())?;
            match node.kind() {
                ATT_DEF_ID => {
                    let text = node.chars("string")?;
                    if !text.is_empty() && text.iter().all(u8::is_ascii_graphic) {
                        names.insert(node.index(), text);
                    }
                }
                INT_VALUES => {
                    let values = node.integers("values")?;
                    if values.len() == 1 || NATIVE_FACE_ID_WIDTHS.contains(&values.len()) {
                        lists.insert(node.index(), values);
                    }
                }
                ATTRIB_DEF => {
                    let identifier = node.pointer("identifier")?;
                    let fields = node.bytes("fields")?;
                    let actions = node.byte_array::<8>("actions")?;
                    let owners = node.logicals("legal_owners");
                    frames.push((node.index(), identifier, fields, actions, owners.is_some()));
                }
                _ => {
                    let node_id = node.integer("node_id")?;
                    let definition = node.pointer("definition")?;
                    let owner = node.pointer("owner")?;
                    let fields = node.pointer_list("fields")?;
                    if node_id >> 16 == 0 {
                        instances.push(Instance {
                            definition,
                            owner,
                            fields: (node_id != 0).then_some(fields),
                        });
                    }
                }
            }
        }
        let mut definitions = HashMap::new();
        for (node, identifier, fields, actions, owners) in frames {
            if identifier > 1 && owners && fields.iter().all(|kind| *kind <= 10) {
                let name = names
                    .get(&identifier)
                    .and_then(|text| String::from_utf8(text.clone()).ok());
                definitions.insert(node, name.map(|name| NamedDefinition { name, fields }));
            } else if names.contains_key(&identifier) && actions.iter().all(|action| *action <= 6) {
                definitions.insert(node, None);
            }
        }
        Some(Self {
            definitions,
            lists,
            instances,
        })
    }

    /// The instances of `family` among the supported definitions.
    pub fn instances_of<'r>(
        &'r self,
        supported: &'r HashMap<u32, &'static str>,
        family: &'static str,
    ) -> impl Iterator<Item = &'r Instance> + 'r {
        self.instances
            .iter()
            .filter(move |instance| supported.get(&instance.definition).copied() == Some(family))
    }

    /// The integer list named by the first integer field of `instance`, when
    /// its field list matches the family's `fields`.
    pub fn payload(&self, instance: &Instance, fields: &[u8]) -> Option<&[u32]> {
        let references = instance.fields.as_ref()?;
        (references.len() == fields.len()).then_some(())?;
        let field = fields.iter().position(|kind| *kind == 1)?;
        self.lists.get(references.get(field)?).map(Vec::as_slice)
    }
}

/// Every `00 51` attribute instance whose selector, definition, and owner read.
pub(crate) fn scanned_instances(buf: &[u8]) -> Vec<Instance> {
    let mut out = Vec::new();
    for off in 0..buf.len() {
        let Some(p) = record_body(buf, off, 0x51) else {
            continue;
        };
        if word_at(buf, p + attr_inst::ZERO_SELECTOR) != Some(0) {
            continue;
        }
        let (Some(definition), Some(owner)) = (
            word_at(buf, p + attr_inst::DEFINITION_NODE_ID),
            word_at(buf, p + attr_inst::OWNER_ATTRIBUTE_ID),
        ) else {
            continue;
        };
        out.push(Instance {
            definition,
            owner,
            fields: instance_fields(buf, p),
        });
    }
    out
}

/// The field references of the `00 51` instance whose body starts at `p`.
pub(crate) fn instance_fields(buf: &[u8], p: usize) -> Option<Vec<u32>> {
    let count = View::u32_be_at(buf, p + attr_refs::VALUE_COUNT)?;
    short_index(buf, p + attr_refs::NODE_INDEX)?;
    View::u32_be_at(buf, p + attr_refs::SEQUENCE).filter(|sequence| *sequence != 0)?;
    let start = p.checked_add(attr_refs::LEN)?;
    let count =
        cadmpeg_core::decode::bounded_len(u64::from(count), 2, buf.len().checked_sub(start)?)?;
    let end = start.checked_add(count.checked_mul(2)?)?;
    buf.get(p..end)?;
    for at in (p + attr_refs::OWNER..end).step_by(2) {
        if word_at(buf, at).is_none_or(|node| node > u32::from(i16::MAX.unsigned_abs())) {
            return None;
        }
    }
    (0..count)
        .map(|index| word_at(buf, start + index * 2))
        .collect()
}

/// Read integer payload lists keyed by their node id.
pub(crate) fn integer_lists(buf: &[u8]) -> HashMap<u32, Vec<u32>> {
    let mut found = HashMap::<u32, Option<Vec<u32>>>::new();
    for off in 0..buf.len() {
        let Some(p) = record_body(buf, off, 0x52) else {
            continue;
        };
        let Some((count, node, data)) = super::entity::integer_values_header(buf, p) else {
            continue;
        };
        let Some(available) = buf.len().checked_sub(data) else {
            continue;
        };
        let Some(count) = cadmpeg_core::decode::bounded_len(u64::from(count), 4, available) else {
            continue;
        };
        if count != 1 && !NATIVE_FACE_ID_WIDTHS.contains(&count) {
            continue;
        }
        let mut values = Vec::new();
        for index in 0..count {
            let Some(value) = index
                .checked_mul(4)
                .and_then(|delta| data.checked_add(delta))
                .and_then(|at| View::u32_be_at(buf, at))
            else {
                values.clear();
                break;
            };
            values.push(value);
        }
        if values.len() == count {
            match found.entry(node) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(Some(values));
                }
                std::collections::hash_map::Entry::Occupied(mut entry) => {
                    if entry
                        .get()
                        .as_ref()
                        .is_some_and(|previous| *previous != values)
                    {
                        *entry.get_mut() = None;
                    }
                }
            }
        }
    }
    found
        .into_iter()
        .filter_map(|(node, values)| values.map(|values| (node, values)))
        .collect()
}

#[cfg(test)]
mod tests;
