// SPDX-License-Identifier: Apache-2.0
//! `AllFeatur` generated-entity tables and walker-order entity graph.

use std::collections::BTreeSet;

use cadmpeg_core::CodecError;

use crate::psb;

use super::rows::{row_spans, FeatureLoopHistoryEntry};

/// One `AllFeatur` mixed generated-entity table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityTable {
    /// Owning feature of a bounded `AllFeatur` feature row.
    pub(crate) feature_id: u32,
    /// Entity-class identifier following the table's `f7` marker.
    pub(crate) table_class_id: u32,
    /// Structurally bounded records in their declared generated-entity order.
    pub(crate) entries: Vec<FeatureEntityTableEntry>,
    /// Materialized `srf_array` identifiers among this table's entity ids.
    surface_ids: BTreeSet<u32>,
    /// Byte offset of the `f8` table opener in the original stream.
    pub(crate) offset: usize,
}

impl FeatureEntityTable {
    /// A uniquely associated non-surface datum in a supported table class.
    pub(crate) fn single_generated_datum(&self) -> Option<u32> {
        let [entry] = self.entries.as_slice() else {
            return None;
        };
        (matches!(self.table_class_id, 29 | 64)
            && entry.class_id() == 0
            && self.contains_non_surface_entity_id(entry.entity_id))
        .then_some(entry.entity_id)
    }

    /// Ordered source-less cap uses of a bounded linear-sweep table.
    pub(crate) fn ordered_extrusion_caps(
        &self,
    ) -> Option<(&FeatureEntityTableEntry, &FeatureEntityTableEntry)> {
        let [start, end, sides @ ..] = self.entries.as_slice() else {
            return None;
        };
        if start.class_id() != 204
            || end.class_id() != 203
            || start.source_entity_id().is_some()
            || end.source_entity_id().is_some()
            || sides.is_empty()
            || sides.iter().any(|side| side.class_id() != 200)
            || !sides.iter().any(|side| side.source_entity_id().is_some())
        {
            return None;
        }
        match self.table_class_id {
            29 => Some((start, end)),
            79 if matches!(sides, [linked, side] if linked.source_entity_id().is_some() && side.source_entity_id().is_none()) => {
                Some((start, end))
            }
            _ => None,
        }
    }

    /// Admits a table whose materialized identifiers are exactly the entries
    /// the model decoded as `srf_array` identifiers.
    #[cfg(test)]
    pub(crate) fn new(
        feature_id: u32,
        table_class_id: u32,
        entries: Vec<FeatureEntityTableEntry>,
        model_surface_ids: &BTreeSet<u32>,
        offset: usize,
    ) -> Self {
        let surface_ids = entries
            .iter()
            .map(|entry| entry.entity_id)
            .filter(|id| model_surface_ids.contains(id))
            .collect();
        Self {
            feature_id,
            table_class_id,
            entries,
            surface_ids,
            offset,
        }
    }

    #[cfg(test)]
    pub(crate) fn entry_ids(&self) -> Vec<u32> {
        self.entries.iter().map(|entry| entry.entity_id).collect()
    }

    #[cfg(test)]
    pub(crate) fn surface_ids(&self) -> Vec<u32> {
        self.surface_ids_iter().collect()
    }

    /// Iterate materialized surface identities in declared entry order.
    pub(crate) fn surface_ids_iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries
            .iter()
            .map(|entry| entry.entity_id)
            .filter(|id| self.surface_ids.contains(id))
    }

    /// Return whether this table materializes one surface identity.
    pub(crate) fn contains_surface_id(&self, entity_id: u32) -> bool {
        self.surface_ids.contains(&entity_id)
    }

    /// Borrow the distinct materialized surface identities.
    pub(crate) fn unique_surface_ids(&self) -> &BTreeSet<u32> {
        &self.surface_ids
    }

    #[cfg(test)]
    pub(crate) fn non_surface_entity_ids_iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries
            .iter()
            .map(|entry| entry.entity_id)
            .filter(|id| !self.surface_ids.contains(id))
    }

    pub(crate) fn contains_non_surface_entity_id(&self, entity_id: u32) -> bool {
        !self.surface_ids.contains(&entity_id)
            && self
                .entries
                .iter()
                .any(|entry| entry.entity_id == entity_id)
    }

    #[cfg(test)]
    pub(crate) fn non_surface_entity_ids(&self) -> Vec<u32> {
        self.non_surface_entity_ids_iter().collect()
    }
}

#[cfg(test)]
impl FeatureEntityTable {
    pub(crate) fn mark_surface_ids(&mut self, surface_ids: impl IntoIterator<Item = u32>) {
        let model_surface_ids = surface_ids.into_iter().collect();
        *self = Self::new(
            self.feature_id,
            self.table_class_id,
            std::mem::take(&mut self.entries),
            &model_surface_ids,
            self.offset,
        );
    }

    pub(crate) fn with_surface_ids(mut self, surface_ids: impl IntoIterator<Item = u32>) -> Self {
        self.mark_surface_ids(surface_ids);
        self
    }

    pub(crate) fn mark_surface_id(&mut self, entity_id: u32) {
        let mut model_surface_ids = std::mem::take(&mut self.surface_ids);
        model_surface_ids.insert(entity_id);
        self.mark_surface_ids(model_surface_ids);
    }

    pub(crate) fn unmark_surface_id(&mut self, entity_id: u32) {
        let mut model_surface_ids = std::mem::take(&mut self.surface_ids);
        model_surface_ids.remove(&entity_id);
        self.mark_surface_ids(model_surface_ids);
    }
}

#[cfg(test)]
pub(crate) fn dummy_table_entry(entity_id: u32) -> FeatureEntityTableEntry {
    FeatureEntityTableEntry {
        entity_id,
        payload: EntryPayload::Plain {
            class: PlainClass::new(0).expect("0 is not the source class"),
        },
        prefixed: false,
        offset: 0,
        end_offset: 0,
    }
}

const LOOP_HEAD_CLASS: u32 = 212;
/// Entry class whose body opens with a class-212 entity identifier.
const LOOP_HEAD_USE_CLASS: u32 = 2006;

/// Class-specific generated-entity payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryPayload {
    /// Class `200` source-section identifier, present when the compact id parsed.
    Source { entity: Option<u32> },
    /// Related entity carried by class `210`, related-form `214`, `219`, or `2017`.
    Related(RelatedPayload),
    /// Class `212` loop-history head and its trailing identifier.
    LoopHead { head: u32, tail: u32 },
    /// Any other class, or a related class whose pair did not parse.
    Plain {
        /// The positional entry class.
        class: PlainClass,
    },
}

/// Related entity with the state domain of its owning class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RelatedPayload {
    class: RelatedClass,
    entity: u32,
    state: RelatedState,
}

impl RelatedPayload {
    pub(crate) fn new(class: RelatedClass, entity: u32, state: RelatedState) -> Option<Self> {
        if state == RelatedState::One && class != RelatedClass::Class2017 {
            return None;
        }
        Some(Self {
            class,
            entity,
            state,
        })
    }
}

/// A positional entry class that owns no payload of its own. Class `200`
/// always carries a source identifier, so it is not one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlainClass(u32);

impl PlainClass {
    /// Admits every entry class but `200`.
    pub(crate) const fn new(class: u32) -> Option<Self> {
        match class {
            200 => None,
            class => Some(Self(class)),
        }
    }

    /// The positional entry class.
    const fn get(self) -> u32 {
        self.0
    }
}

/// A generated-entity class that carries a related entity and its state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelatedClass {
    Class210,
    Class214,
    Class219,
    Class2017,
}

impl RelatedClass {
    /// The related class for a positional entry class, when it is one.
    fn from_class_id(class_id: u32) -> Option<Self> {
        match class_id {
            210 => Some(Self::Class210),
            214 => Some(Self::Class214),
            219 => Some(Self::Class219),
            2017 => Some(Self::Class2017),
            _ => None,
        }
    }

    /// The positional entry class.
    fn class_id(self) -> u32 {
        match self {
            Self::Class210 => 210,
            Self::Class214 => 214,
            Self::Class219 => 219,
            Self::Class2017 => 2017,
        }
    }
}

/// One-byte state following a related entity identifier.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelatedState {
    Zero,
    One,
}

impl RelatedState {
    #[cfg(test)]
    fn from_byte(byte: u8) -> Option<Self> {
        match byte {
            0 => Some(Self::Zero),
            1 => Some(Self::One),
            _ => None,
        }
    }

    fn as_u8(self) -> u8 {
        match self {
            Self::Zero => 0,
            Self::One => 1,
        }
    }
}

#[cfg(test)]
fn plain_payload(class_id: u32) -> EntryPayload {
    EntryPayload::Plain {
        class: PlainClass::new(class_id).expect("a plain class is not the source class"),
    }
}

#[cfg(test)]
pub(crate) fn entry_payload(
    class_id: u32,
    source_entity_id: Option<u32>,
    related_entity_id: Option<u32>,
    related_entity_state: Option<u8>,
) -> EntryPayload {
    match (class_id, RelatedClass::from_class_id(class_id)) {
        (200, _) => EntryPayload::Source {
            entity: source_entity_id,
        },
        (_, Some(class)) => match (
            related_entity_id,
            related_entity_state.and_then(RelatedState::from_byte),
        ) {
            (Some(entity), Some(state)) => RelatedPayload::new(class, entity, state)
                .map_or_else(|| plain_payload(class_id), EntryPayload::Related),
            _ => plain_payload(class_id),
        },
        _ => plain_payload(class_id),
    }
}

/// One record in an `AllFeatur` mixed generated-entity table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityTableEntry {
    /// Entity identifier at the start of the record body.
    pub(crate) entity_id: u32,
    /// Payload of the positional entry class following the entity identifier.
    pub(crate) payload: EntryPayload,
    /// Whether the record starts with the `f7 1e` entry prefix.
    pub(crate) prefixed: bool,
    /// Byte offset of the entity identifier in the original stream.
    pub(crate) offset: usize,
    /// Byte offset immediately after the entry body. This follows the
    /// structural `e3`, or points at the enclosing `f2 f7` table separator
    /// when the final entry uses that separator as its terminator.
    pub(crate) end_offset: usize,
}

impl FeatureEntityTableEntry {
    /// The positional entry class following the entity identifier.
    pub(crate) fn class_id(&self) -> u32 {
        match self.payload {
            EntryPayload::Source { .. } => 200,
            EntryPayload::Related(related) => related.class.class_id(),
            EntryPayload::LoopHead { .. } => LOOP_HEAD_CLASS,
            EntryPayload::Plain { class } => class.get(),
        }
    }

    /// Class-212 loop-history head identifier.
    pub(crate) fn loop_head_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::LoopHead { head, .. } => Some(head),
            _ => None,
        }
    }

    /// Class-212 identifier following the loop-history head.
    pub(crate) fn loop_tail_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::LoopHead { tail, .. } => Some(tail),
            _ => None,
        }
    }

    pub(crate) fn source_entity_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::Source { entity } => entity,
            _ => None,
        }
    }

    pub(crate) fn related_entity_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::Related(related) => Some(related.entity),
            _ => None,
        }
    }

    pub(crate) fn related_entity_state(&self) -> Option<u8> {
        match self.payload {
            EntryPayload::Related(related) => Some(related.state.as_u8()),
            _ => None,
        }
    }
}

/// One named record in the implicit `AllFeatur` walker-order entity table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntity {
    /// Zero-based walker-order identifier used by `f7` references.
    pub(crate) entity_id: u32,
    /// Named-record type byte.
    pub(crate) type_byte: u8,
    /// NUL-terminated named-record name.
    pub(crate) name: String,
    /// Byte offset of the `e0` header in the original stream.
    pub(crate) offset: usize,
}

/// One `f7 <id>` reference in `AllFeatur`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityReference {
    /// Walker-order entity containing this token, when one precedes it.
    pub(crate) source_entity_id: Option<u32>,
    /// Referenced walker-order entity identifier.
    pub(crate) target_entity_id: u32,
    /// Byte offset of the `f7` token in the original stream.
    pub(crate) offset: usize,
}

/// Source section identifiers carried by class-200 generated entries.
pub(super) fn generated_class_200_source_entity_ids(table: &FeatureEntityTable) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    for id in table
        .entries
        .iter()
        .filter_map(FeatureEntityTableEntry::source_entity_id)
    {
        ids.insert(id);
    }
    ids
}

/// Boundary surface of a subtype-767 `lo_hist` loop.
///
/// The loop's first operand names the head of exactly one class-212 entry in
/// the owning feature's tables; exactly one related-form class-214 entry of
/// that feature names the class-212 entity, and its own identifier must be a
/// materialized surface.
pub(crate) fn loop_boundary_surface(
    entry: &FeatureLoopHistoryEntry,
    tables: &[FeatureEntityTable],
) -> Option<u32> {
    const BOUNDARY_LOOP_SUBTYPE: u32 = 767;
    if entry.logical_fields[0] != Some(BOUNDARY_LOOP_SUBTYPE) {
        return None;
    }
    let head = entry.logical_fields[1]?;
    let owned = || {
        tables
            .iter()
            .filter(|table| table.feature_id == entry.feature_id)
            .flat_map(|table| table.entries.iter().map(move |row| (table, row)))
    };
    let mut heads = owned().filter(|(_, row)| row.loop_head_id() == Some(head));
    let (_, head_row) = heads.next()?;
    if heads.next().is_some() {
        return None;
    }
    let mut uses = owned().filter(|(_, row)| {
        matches!(
            row.payload,
            EntryPayload::Related(RelatedPayload {
                class: RelatedClass::Class214,
                entity,
                ..
            }) if entity == head_row.entity_id
        )
    });
    let (table, surface_row) = uses.next()?;
    if uses.next().is_some() {
        return None;
    }
    table
        .contains_surface_id(surface_row.entity_id)
        .then_some(surface_row.entity_id)
}

/// Decode the implicit named-record entity table and every canonical `f7`
/// reference, preserving both source context and unresolved target IDs.
pub(crate) fn entity_graph(
    payload: &[u8],
) -> Result<(Vec<FeatureEntity>, Vec<FeatureEntityReference>), CodecError> {
    let Some(root) = psb::token_at(payload, 0) else {
        return Ok((Vec::new(), Vec::new()));
    };
    // The root name ends one byte before the record ends, at its NUL.
    let root_name = root
        .length
        .checked_sub(1)
        .and_then(|name_end| payload.get(2..name_end));
    if root.offset != 0
        || root.kind != psb::TokenKind::NamedRecord
        || payload.get(1) != Some(&0)
        || root_name != Some(b"Sld_Features".as_slice())
    {
        return Ok((Vec::new(), Vec::new()));
    }
    let mut entities = Vec::new();
    let mut offset = 0;
    while let Some(token) = psb::token_at(payload, offset) {
        offset += token.length;
        if token.kind != psb::TokenKind::NamedRecord || token.length < 3 {
            continue;
        }
        let name_start = token.offset + 2;
        let name_end = token.offset + token.length - 1;
        let entity_id = u32::try_from(entities.len())
            .map_err(|_| CodecError::malformed("creo feature entity id exceeds u32"))?;
        let name_bytes = &payload[name_start..name_end];
        entities.push(FeatureEntity {
            entity_id,
            type_byte: payload[token.offset + 1],
            name: String::from_utf8_lossy(name_bytes).into_owned(),
            offset: token.offset,
        });
    }
    let mut source = None;
    let mut references = Vec::new();
    let mut next_entity = 0;
    let mut offset = 0;
    while let Some(token) = psb::token_at(payload, offset) {
        offset += token.length;
        if token.kind == psb::TokenKind::NamedRecord {
            source = entities.get(next_entity).map(|entity| entity.entity_id);
            next_entity += 1;
        } else if token.kind == psb::TokenKind::EntityReference {
            let Ok((target_entity_id, _)) = psb::reference_id(payload, token.offset + 1) else {
                continue;
            };
            references.push(FeatureEntityReference {
                source_entity_id: source,
                target_entity_id,
                offset: token.offset,
            });
        }
    }
    Ok((entities, references))
}

pub(super) fn read_entries(
    payload: &[u8],
    body_start: usize,
    count: u32,
) -> Option<Vec<FeatureEntityTableEntry>> {
    let count = usize::try_from(count).ok()?;
    let remaining = payload.len().checked_sub(body_start)?;
    if count > remaining / 2 {
        return None;
    }
    let mut entries = Vec::new();
    (move || {
        let mut cursor = body_start;
        for index in 0..count {
            let prefixed_class = (payload.get(cursor) == Some(&psb::token::ENTITY_REF))
                .then(|| psb::reference_id(payload, cursor + 1).ok())
                .flatten();
            let prefixed = prefixed_class.is_some();
            if let Some((_, after_class)) = prefixed_class {
                cursor = after_class;
            }
            let offset = cursor;
            let (id, after) = psb::reference_id(payload, cursor).ok()?;
            let (class_id, after_class) = psb::reference_id(payload, after).ok().or_else(|| {
                (index == 0)
                    .then_some(prefixed_class)
                    .flatten()
                    .map(|(class_id, _)| (class_id, after))
            })?;
            let related_class = RelatedClass::from_class_id(class_id);
            let (entry_payload, body_start) = if class_id == 200 {
                match psb::reference_id(payload, after_class) {
                    Ok((order, after_order)) => (
                        EntryPayload::Source {
                            entity: Some(order),
                        },
                        after_order,
                    ),
                    Err(_) => (EntryPayload::Source { entity: None }, after_class),
                }
            } else if class_id == LOOP_HEAD_CLASS {
                psb::reference_id(payload, after_class)
                    .and_then(|(head, after_head)| {
                        psb::reference_id(payload, after_head)
                            .map(|(tail, after_tail)| (head, tail, after_tail))
                    })
                    .map_or(
                        (
                            EntryPayload::Plain {
                                class: PlainClass::new(class_id)?,
                            },
                            after_class,
                        ),
                        |(head, tail, after_tail)| {
                            (EntryPayload::LoopHead { head, tail }, after_tail)
                        },
                    )
            } else if let Some(class) = related_class {
                psb::reference_id(payload, after_class)
                    .ok()
                    .and_then(|(entity, after_related)| {
                        let state = match (class, payload.get(after_related)) {
                            (_, Some(&0)) => RelatedState::Zero,
                            (RelatedClass::Class2017, Some(&1)) => RelatedState::One,
                            _ => return None,
                        };
                        Some((
                            EntryPayload::Related(RelatedPayload::new(class, entity, state)?),
                            after_related,
                        ))
                    })
                    .unwrap_or((
                        EntryPayload::Plain {
                            class: PlainClass::new(class_id)?,
                        },
                        after_class,
                    ))
            } else {
                let body_start = if class_id == LOOP_HEAD_USE_CLASS {
                    psb::reference_id(payload, after_class)
                        .map_or(after_class, |(_, after_use)| after_use)
                } else {
                    after_class
                };
                (
                    EntryPayload::Plain {
                        class: PlainClass::new(class_id)?,
                    },
                    body_start,
                )
            };
            let terminal_state = match entry_payload {
                EntryPayload::Source { .. } => payload
                    .get(body_start)
                    .copied()
                    .filter(|state| matches!(state, 0 | 1)),
                EntryPayload::Related(related) => Some(related.state.as_u8()),
                EntryPayload::LoopHead { .. } | EntryPayload::Plain { .. } => None,
            };
            let terminal_table_separator = (index + 1 == count
                && terminal_state.is_some()
                && payload.get(body_start + 1..body_start + 3)
                    == Some(&[0xf2, psb::token::ENTITY_REF]))
            .then_some(body_start + 1);
            let end_offset = if let Some(end_offset) = terminal_table_separator {
                end_offset
            } else {
                body_start
                    + payload
                        .get(body_start..)?
                        .iter()
                        .position(|&byte| byte == 0xe3)?
                    + 1
            };
            entries.push(FeatureEntityTableEntry {
                entity_id: id,
                payload: entry_payload,
                prefixed,
                offset,
                end_offset,
            });
            cursor = end_offset;
        }
        Some(entries)
    })()
}

/// Decode valid `AllFeatur` mixed generated-entity tables.
///
/// `feature_ids` must come from byte-decoded geometry ownership; no owner is
/// inferred from a table's neighbouring bytes or entity contents.
pub(crate) fn entity_tables(
    payload: &[u8],
    feature_ids: &BTreeSet<u32>,
    surface_ids: &BTreeSet<u32>,
) -> Vec<FeatureEntityTable> {
    let spans = row_spans(payload, feature_ids);
    let mut tables = Vec::new();
    for offset in 0..payload.len() {
        if payload[offset] != psb::token::ARRAY_OPEN {
            continue;
        }
        let (count, after_count) = psb::compact_int(payload, offset + 1);
        if count == 0 || payload.get(after_count) != Some(&psb::token::ENTITY_REF) {
            continue;
        }
        let Ok((table_class_id, after_table_class)) = psb::reference_id(payload, after_count + 1)
        else {
            continue;
        };
        if payload.get(after_table_class..after_table_class + 2) != Some(&[0xfb, 0xe3]) {
            continue;
        }
        let Some(&(_, row_end, feature_id)) = spans
            .iter()
            .find(|&&(start, end, _)| start <= offset && offset < end)
        else {
            continue;
        };
        let Some(entries) = read_entries(&payload[..row_end], after_table_class + 2, count) else {
            continue;
        };
        let mut table_surface_ids = BTreeSet::new();
        for entry in &entries {
            if surface_ids.contains(&entry.entity_id) {
                table_surface_ids.insert(entry.entity_id);
            }
        }
        tables.push(FeatureEntityTable {
            feature_id,
            table_class_id,
            entries,
            surface_ids: table_surface_ids,
            offset,
        });
    }
    tables
}

#[cfg(test)]
mod tests {
    use super::{dummy_table_entry, entity_graph, loop_boundary_surface, read_entries};
    use super::{FeatureEntityTable, RelatedClass, RelatedPayload, RelatedState};
    use crate::feature::rows::dummy_loop_history_entry;

    const GRAPH: &[u8] = b"\xe0\0Sld_Features\0\xe0\0N\xff\0\xf7\0";

    #[test]
    fn related_payload_enforces_class_state_domain() {
        for class in [
            RelatedClass::Class210,
            RelatedClass::Class214,
            RelatedClass::Class219,
            RelatedClass::Class2017,
        ] {
            assert!(RelatedPayload::new(class, 1, RelatedState::Zero).is_some());
            assert_eq!(
                RelatedPayload::new(class, 1, RelatedState::One).is_some(),
                class == RelatedClass::Class2017
            );
        }
    }

    #[test]
    fn entity_table_borrowed_readers_preserve_duplicate_source_order() {
        let table = FeatureEntityTable::new(
            4,
            29,
            vec![
                dummy_table_entry(7),
                dummy_table_entry(9),
                dummy_table_entry(9),
            ],
            &std::collections::BTreeSet::from([7]),
            12,
        );
        assert_eq!(table.entry_ids(), [7, 9, 9]);
        assert_eq!(
            table.surface_ids_iter().collect::<Vec<_>>(),
            table.surface_ids()
        );
        assert_eq!(
            table.non_surface_entity_ids_iter().collect::<Vec<_>>(),
            [9, 9]
        );
        assert!(table.contains_surface_id(7));
        assert!(table.contains_non_surface_entity_id(9));
        assert!(!table.contains_non_surface_entity_id(7));
        assert!(!table.contains_non_surface_entity_id(11));
    }

    #[test]
    fn entity_graph_reads_nodes_and_lossy_name() {
        let (entities, references) = entity_graph(GRAPH).expect("graph admitted");
        assert_eq!(
            (entities.len(), references.len(), entities[1].name.clone()),
            (2, 1, "N\u{fffd}".into())
        );
    }

    #[test]
    fn subtype_767_loop_resolves_boundary_surface_through_classes_212_and_214() {
        const HEAD_AND_USE: &[u8] = &[
            0x89, 0x04, 0x80, 0xd4, 0x97, 0x31, 0x97, 0x2a, 0xe3, 0x8e, 0x6b, 0x80, 0xd6, 0x89,
            0x04, 0, 0xe3,
        ];
        let table = |surfaces: &[u32], payload: &[u8]| {
            let count = if payload.len() == HEAD_AND_USE.len() {
                2
            } else {
                3
            };
            FeatureEntityTable::new(
                7,
                29,
                read_entries(payload, 0, count).expect("entries admitted"),
                &surfaces.iter().copied().collect(),
                0,
            )
        };
        let mut loop_row = dummy_loop_history_entry();
        loop_row.logical_fields = [Some(767), Some(5937), None, Some(1), Some(700)];

        assert_eq!(
            loop_boundary_surface(&loop_row, &[table(&[3691], HEAD_AND_USE)]),
            Some(3691)
        );
        assert_eq!(
            loop_boundary_surface(&loop_row, &[table(&[], HEAD_AND_USE)]),
            None
        );
        let repeated_head = [HEAD_AND_USE, &HEAD_AND_USE[..9]].concat();
        assert_eq!(
            loop_boundary_surface(&loop_row, &[table(&[3691], &repeated_head)]),
            None
        );
        let mut other_owner = loop_row.clone();
        other_owner.feature_id = 8;
        assert_eq!(
            loop_boundary_surface(&other_owner, &[table(&[3691], HEAD_AND_USE)]),
            None
        );
        let mut other_subtype = loop_row;
        other_subtype.logical_fields[0] = Some(759);
        assert_eq!(
            loop_boundary_surface(&other_subtype, &[table(&[3691], HEAD_AND_USE)]),
            None
        );
    }

    #[test]
    fn feature_table_entries_read_counted_entries() {
        let payload = [10, 0x80, 200, 4, 0, 0xe3, 11, 0x80, 200, 7, 1, 0xf2, 0xf7];
        assert_eq!(
            read_entries(&payload, 0, 2)
                .expect("two entry slots admitted")
                .len(),
            2
        );
    }
}
