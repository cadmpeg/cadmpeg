// SPDX-License-Identifier: Apache-2.0
//! `AllFeatur` generated-entity tables and walker-order entity graph.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;

use crate::psb;

use super::rows::{row_spans, FeatureLoopHistoryEntry};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityTable {
    pub(crate) feature_id: u32,
    pub(crate) table_class_id: u32,
    pub(crate) entries: Vec<FeatureEntityTableEntry>,
    surface_ids: BTreeSet<u32>,
    pub(crate) offset: usize,
}

impl FeatureEntityTable {
    pub(crate) fn single_generated_datum(&self) -> Option<u32> {
        let [entry] = self.entries.as_slice() else {
            return None;
        };
        (matches!(self.table_class_id, 29 | 64)
            && entry.class_id() == 0
            && self.contains_non_surface_entity_id(entry.entity_id))
        .then_some(entry.entity_id)
    }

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

    pub(crate) fn surface_ids_iter(&self) -> impl Iterator<Item = u32> + '_ {
        self.entries
            .iter()
            .map(|entry| entry.entity_id)
            .filter(|id| self.surface_ids.contains(id))
    }

    pub(crate) fn contains_surface_id(&self, entity_id: u32) -> bool {
        self.surface_ids.contains(&entity_id)
    }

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
const LOOP_HEAD_USE_CLASS: u32 = 2006;
const SKETCH_CURVE_CLASS: u32 = 533;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EntryPayload {
    Source {
        entity: Option<u32>,
    },
    Related(RelatedPayload),
    LoopHead {
        head: u32,
        tail: u32,
    },
    /// A sketch curve and the section entity that draws it.
    SketchCurve {
        source: u32,
    },
    Plain {
        class: PlainClass,
    },
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PlainClass(u32);

impl PlainClass {
    pub(crate) const fn new(class: u32) -> Option<Self> {
        match class {
            200 => None,
            class => Some(Self(class)),
        }
    }

    const fn get(self) -> u32 {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RelatedClass {
    Class210,
    Class214,
    Class219,
    Class2017,
}

impl RelatedClass {
    fn from_class_id(class_id: u32) -> Option<Self> {
        match class_id {
            210 => Some(Self::Class210),
            214 => Some(Self::Class214),
            219 => Some(Self::Class219),
            2017 => Some(Self::Class2017),
            _ => None,
        }
    }

    fn class_id(self) -> u32 {
        match self {
            Self::Class210 => 210,
            Self::Class214 => 214,
            Self::Class219 => 219,
            Self::Class2017 => 2017,
        }
    }
}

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityTableEntry {
    pub(crate) entity_id: u32,
    pub(crate) payload: EntryPayload,
    pub(crate) prefixed: bool,
    pub(crate) offset: usize,
    pub(crate) end_offset: usize,
}

impl FeatureEntityTableEntry {
    pub(crate) fn class_id(&self) -> u32 {
        match self.payload {
            EntryPayload::Source { .. } => 200,
            EntryPayload::Related(related) => related.class.class_id(),
            EntryPayload::LoopHead { .. } => LOOP_HEAD_CLASS,
            EntryPayload::SketchCurve { .. } => SKETCH_CURVE_CLASS,
            EntryPayload::Plain { class } => class.get(),
        }
    }

    pub(crate) fn loop_head_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::LoopHead { head, .. } => Some(head),
            _ => None,
        }
    }

    pub(crate) fn loop_tail_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::LoopHead { tail, .. } => Some(tail),
            _ => None,
        }
    }

    pub(crate) fn curve_source_entity_id(&self) -> Option<u32> {
        match self.payload {
            EntryPayload::SketchCurve { source } => Some(source),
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntity {
    pub(crate) entity_id: u32,
    pub(crate) type_byte: u8,
    /// NUL-terminated named-record name.
    pub(crate) name: String,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEntityReference {
    pub(crate) source_entity_id: Option<u32>,
    pub(crate) target_entity_id: u32,
    pub(crate) offset: usize,
}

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
    let heads = owned().filter(|(_, row)| row.loop_head_id() == Some(head));
    let (_, head_row) = cadmpeg_core::decode::exactly_one(heads)?;
    let uses = owned().filter(|(_, row)| {
        matches!(
            row.payload,
            EntryPayload::Related(RelatedPayload {
                class: RelatedClass::Class214,
                entity,
                ..
            }) if entity == head_row.entity_id
        )
    });
    let (table, surface_row) = cadmpeg_core::decode::exactly_one(uses)?;
    table
        .contains_surface_id(surface_row.entity_id)
        .then_some(surface_row.entity_id)
}

pub(crate) fn entity_graph(
    payload: &[u8],
) -> Result<(Vec<FeatureEntity>, Vec<FeatureEntityReference>), CodecError> {
    let Some(root) = psb::token_at(payload, 0) else {
        return Ok((Vec::new(), Vec::new()));
    };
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
    let mut offset = 0_usize;
    while let Some(token) = psb::token_at(payload, offset) {
        offset = offset
            .checked_add(token.length)
            .ok_or_else(|| CodecError::malformed("creo feature entity offset overflow"))?;
        if token.kind != psb::TokenKind::NamedRecord || token.length < 3 {
            continue;
        }
        let type_offset = token
            .offset
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("creo feature entity type offset overflow"))?;
        let name_start = token
            .offset
            .checked_add(2)
            .ok_or_else(|| CodecError::malformed("creo feature entity name offset overflow"))?;
        let name_end = token
            .offset
            .checked_add(token.length)
            .and_then(|end| end.checked_sub(1))
            .ok_or_else(|| CodecError::malformed("creo feature entity name end overflow"))?;
        let entity_id = u32::try_from(entities.len())
            .map_err(|_| CodecError::malformed("creo feature entity id exceeds u32"))?;
        let name_bytes = payload
            .get(name_start..name_end)
            .ok_or_else(|| CodecError::malformed("creo feature entity name out of bounds"))?;
        let type_byte = payload
            .get(type_offset)
            .copied()
            .ok_or_else(|| CodecError::malformed("creo feature entity type out of bounds"))?;
        entities.push(FeatureEntity {
            entity_id,
            type_byte,
            name: String::from_utf8_lossy(name_bytes).into_owned(),
            offset: token.offset,
        });
    }
    let mut source = None;
    let mut references = Vec::new();
    let mut next_entity = 0_usize;
    let mut offset = 0_usize;
    while let Some(token) = psb::token_at(payload, offset) {
        offset = offset
            .checked_add(token.length)
            .ok_or_else(|| CodecError::malformed("creo feature entity offset overflow"))?;
        if token.kind == psb::TokenKind::NamedRecord {
            source = entities.get(next_entity).map(|entity| entity.entity_id);
            next_entity = next_entity
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("creo feature entity index overflow"))?;
        } else if token.kind == psb::TokenKind::EntityReference {
            let ref_start = token.offset.checked_add(1).ok_or_else(|| {
                CodecError::malformed("creo feature entity reference offset overflow")
            })?;
            let Ok((target_entity_id, _)) = psb::reference_id(payload, ref_start) else {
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
    if count > remaining.checked_div(2)? {
        return None;
    }
    let mut entries = Vec::new();
    (move || {
        let mut cursor = body_start;
        for index in 0..count {
            let prefixed_class = psb::entity_ref(payload, cursor);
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
            } else if let Some((source, after_source)) = (class_id == SKETCH_CURVE_CLASS)
                .then(|| psb::reference_id(payload, after_class).ok())
                .flatten()
                .filter(|(_, after_source)| payload.get(*after_source) == Some(&0xf6))
            {
                (EntryPayload::SketchCurve { source }, after_source)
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
                EntryPayload::LoopHead { .. }
                | EntryPayload::SketchCurve { .. }
                | EntryPayload::Plain { .. } => None,
            };
            let after_state = body_start.checked_add(1)?;
            let trailer_end = body_start.checked_add(3)?;
            let terminal_table_separator = (index.checked_add(1)? == count
                && terminal_state.is_some()
                && payload.get(after_state..trailer_end) == Some(&[0xf2, psb::token::ENTITY_REF]))
            .then_some(after_state);
            let end_offset = if let Some(end_offset) = terminal_table_separator {
                end_offset
            } else {
                let relative = payload
                    .get(body_start..)?
                    .iter()
                    .position(|&byte| byte == 0xe3)?;
                body_start.checked_add(relative)?.checked_add(1)?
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

pub(crate) fn entity_tables(
    payload: &[u8],
    feature_ids: &BTreeSet<u32>,
    surface_ids: &BTreeSet<u32>,
) -> Vec<FeatureEntityTable> {
    let spans = row_spans(payload, feature_ids);
    let mut tables = Vec::new();
    for offset in 0..payload.len() {
        let Some((count, Some((table_class_id, _)), after_table_class)) =
            psb::array_count_and_entity_ref(payload, offset)
        else {
            continue;
        };
        if count == 0 {
            continue;
        }
        let Some(entries_start) = after_table_class.checked_add(2) else {
            continue;
        };
        if payload.get(after_table_class..entries_start) != Some(&[0xfb, 0xe3]) {
            continue;
        }
        let Some(&(_, row_end, feature_id)) = spans
            .iter()
            .find(|&&(start, end, _)| start <= offset && offset < end)
        else {
            continue;
        };
        let Some(row_slice) = payload.get(..row_end) else {
            continue;
        };
        let Some(entries) = read_entries(row_slice, entries_start, count) else {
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

/// The section entities that draw the curves `curves` of a sketch feature, in
/// the given order.
pub(crate) fn sketch_curve_sources(
    tables: &[FeatureEntityTable],
    feature: u32,
    curves: &[u32],
) -> Option<Vec<u32>> {
    let mut by_curve = BTreeMap::<u32, Option<u32>>::new();
    for entry in tables
        .iter()
        .filter(|table| table.feature_id == feature)
        .flat_map(|table| &table.entries)
    {
        by_curve
            .entry(entry.entity_id)
            .and_modify(|source| *source = None)
            .or_insert(entry.curve_source_entity_id());
    }
    let sources = curves
        .iter()
        .map(|curve| *by_curve.get(curve)?)
        .collect::<Option<Vec<_>>>()?;
    let distinct = sources.iter().collect::<BTreeSet<_>>().len() == sources.len();
    distinct.then_some(sources)
}

#[cfg(test)]
mod tests {
    use super::FeatureEntityTable;
    use super::{loop_boundary_surface, read_entries, sketch_curve_sources};
    use crate::feature::rows::dummy_loop_history_entry;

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
    fn a_sketch_curve_entry_names_the_section_entity_that_draws_it() {
        let sources = |payload: &[u8], curves: &[u32]| {
            let entries = read_entries(payload, 0, 2).expect("entries admitted");
            assert!(entries.iter().all(|entry| entry.class_id() == 533));
            let table = crate::test_support::feature_entity_table(4, 81, entries);
            sketch_curve_sources(std::slice::from_ref(&table), 4, curves)
        };
        let curves = b"\x47\x82\x15\x05\xf6\xe3\x48\x82\x15\x09\xf6\xe3";
        assert_eq!(sources(curves, &[72, 71]), Some(vec![9, 5]));
        assert_eq!(sources(curves, &[71, 73]), None);
        assert_eq!(sources(curves, &[71, 71]), None);
        let unended = b"\x47\x82\x15\x05\x01\xe3\x48\x82\x15\x09\xf6\xe3";
        assert_eq!(sources(unended, &[71]), None);
        let repeated = b"\x47\x82\x15\x05\xf6\xe3\x47\x82\x15\x09\xf6\xe3";
        assert_eq!(sources(repeated, &[71]), None);
    }
}
