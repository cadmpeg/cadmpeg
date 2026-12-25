// SPDX-License-Identifier: Apache-2.0
//! Parse Design segment metadata and the ordered feature timeline.

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::container::{ContainerEntry, ContainerRole};

use crate::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::index::IdentityHasher;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

type CachedStreamTypesMap = HashMap<u64, (usize, u32), cadmpeg_ir::index::FastBuildHasher>;

/// Type GUID and record version keyed by Design entity id, backed either by a
/// shared thread-local cache referencing `types` or an owned map for tests.
#[derive(Clone, Debug)]
pub(crate) enum StreamTypes<'a> {
    Owned(HashMap<u64, (&'a str, u32), cadmpeg_ir::index::FastBuildHasher>),
    Cached {
        types: &'a [SegmentType],
        by_entity: Arc<CachedStreamTypesMap>,
    },
}

impl Default for StreamTypes<'_> {
    #[inline]
    fn default() -> Self {
        Self::Owned(HashMap::default())
    }
}

impl<'a> FromIterator<(u64, (&'a str, u32))> for StreamTypes<'a> {
    fn from_iter<T: IntoIterator<Item = (u64, (&'a str, u32))>>(iter: T) -> Self {
        Self::Owned(iter.into_iter().collect())
    }
}

impl<'a> StreamTypes<'a> {
    #[cfg(test)]
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Self::Owned(map) => map.is_empty(),
            Self::Cached { by_entity, .. } => by_entity.is_empty(),
        }
    }

    #[inline]
    pub(crate) fn contains_key(&self, key: impl std::borrow::Borrow<u64>) -> bool {
        let key = key.borrow();
        match self {
            Self::Owned(map) => map.contains_key(key),
            Self::Cached { by_entity, .. } => by_entity.contains_key(key),
        }
    }

    #[inline]
    pub(crate) fn get(&self, key: impl std::borrow::Borrow<u64>) -> Option<(&'a str, u32)> {
        let key = key.borrow();
        match self {
            Self::Owned(map) => map.get(key).copied(),
            Self::Cached { types, by_entity } => {
                let &(ord, version) = by_entity.get(key)?;
                Some((types.get(ord)?.type_guid.as_str(), version))
            }
        }
    }

    pub(crate) fn keys(&self) -> StreamTypesKeys<'_> {
        match self {
            Self::Owned(map) => StreamTypesKeys::Owned(map.keys()),
            Self::Cached { by_entity, .. } => StreamTypesKeys::Cached(by_entity.keys()),
        }
    }

    pub(crate) fn iter(&self) -> StreamTypesIter<'_, 'a> {
        match self {
            Self::Owned(map) => StreamTypesIter::Owned(map.iter()),
            Self::Cached { types, by_entity } => StreamTypesIter::Cached {
                types,
                iter: by_entity.iter(),
            },
        }
    }

    pub(crate) fn insert(&mut self, key: u64, value: (&'a str, u32)) -> Option<(&'a str, u32)> {
        if let Self::Cached { types, by_entity } = self {
            let owned = by_entity
                .iter()
                .filter_map(|(&id, &(ord, version))| {
                    Some((id, (types.get(ord)?.type_guid.as_str(), version)))
                })
                .collect();
            *self = Self::Owned(owned);
        }
        match self {
            Self::Owned(map) => map.insert(key, value),
            Self::Cached { .. } => None,
        }
    }
    #[cfg(test)]
    pub(crate) fn remove(&mut self, key: impl std::borrow::Borrow<u64>) -> Option<(&'a str, u32)> {
        let key = key.borrow();
        if let Self::Cached { types, by_entity } = self {
            let owned = by_entity
                .iter()
                .filter_map(|(&id, &(ord, version))| {
                    Some((id, (types.get(ord)?.type_guid.as_str(), version)))
                })
                .collect();
            *self = Self::Owned(owned);
        }
        match self {
            Self::Owned(map) => map.remove(key),
            Self::Cached { .. } => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn get_mut(
        &mut self,
        key: impl std::borrow::Borrow<u64>,
    ) -> Option<&mut (&'a str, u32)> {
        let key = key.borrow();
        if let Self::Cached { types, by_entity } = self {
            let owned = by_entity
                .iter()
                .filter_map(|(&id, &(ord, version))| {
                    Some((id, (types.get(ord)?.type_guid.as_str(), version)))
                })
                .collect();
            *self = Self::Owned(owned);
        }
        match self {
            Self::Owned(map) => map.get_mut(key),
            Self::Cached { .. } => None,
        }
    }
}

#[cfg(test)]
impl<'a> std::ops::Index<&u64> for StreamTypes<'a> {
    type Output = (&'a str, u32);

    fn index(&self, key: &u64) -> &Self::Output {
        match self {
            Self::Owned(map) => &map[key],
            Self::Cached { .. } => panic!("indexing cached StreamTypes is not supported in tests"),
        }
    }
}

pub(crate) enum StreamTypesKeys<'m> {
    Owned(std::collections::hash_map::Keys<'m, u64, (&'m str, u32)>),
    Cached(std::collections::hash_map::Keys<'m, u64, (usize, u32)>),
}

impl<'m> Iterator for StreamTypesKeys<'m> {
    type Item = &'m u64;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Owned(iter) => iter.next(),
            Self::Cached(iter) => iter.next(),
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        match self {
            Self::Owned(iter) => iter.size_hint(),
            Self::Cached(iter) => iter.size_hint(),
        }
    }
}

pub(crate) enum StreamTypesIter<'m, 'a> {
    Owned(std::collections::hash_map::Iter<'m, u64, (&'a str, u32)>),
    Cached {
        types: &'a [SegmentType],
        iter: std::collections::hash_map::Iter<'m, u64, (usize, u32)>,
    },
}

impl<'m, 'a> IntoIterator for &'m StreamTypes<'a> {
    type Item = (u64, (&'a str, u32));
    type IntoIter = StreamTypesIter<'m, 'a>;

    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a> Iterator for StreamTypesIter<'_, 'a> {
    type Item = (u64, (&'a str, u32));

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Owned(iter) => iter.next().map(|(&k, &v)| (k, v)),
            Self::Cached { types, iter } => iter.find_map(|(&k, &(ord, version))| {
                Some((k, (types.get(ord)?.type_guid.as_str(), version)))
            }),
        }
    }
}

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::bytes::lp_ascii_filtered_view;
use crate::bytes::{take_reference, Reference};
use crate::container::ContainerScan;
use crate::design::decode::sampled_fingerprint;
use crate::design::decode::text::design_record_id;
use crate::ids::native_stream;
use crate::metastream::IndexedRecordOffsets;
use crate::records::{
    entity_header::{DesignFeatureTimeline, SegmentType, SegmentTypeData, DESIGN_MODULE_FUSION},
    recipes::DesignComponentNamingSpace,
};

const COMPONENT_MODULE: &str = "Component";
const COMPONENT_NAMING_SPACE_BASE_TYPE_GUID: &str = "21F379C8-CAFD-4985-B461-767673A4C502";
const COMPONENT_UUID_RESERVED_LENGTHS: [usize; 2] = [2, 3];
/// Type of the entity a linked component binding names between the
/// component reference and its context UUID.
const COMPONENT_BINDING_LINK_TYPE_GUID: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";
/// Zero bytes after each reference of a linked component binding.
const COMPONENT_BINDING_LINK_RESERVED_LEN: usize = 2;

/// Stable Design type identity of the record that owns the ordered feature
/// scope list.
pub(crate) const FEATURE_TIMELINE_TYPE_GUID: &str = "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B";
pub(crate) const FEATURE_TIMELINE_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
pub(crate) const FEATURE_TIMELINE_TYPE_VERSIONS: [u32; 2] = [2, 3];

/// Whether a type-table row has the exact registration metadata of a supported
/// feature-timeline frame.
pub(crate) fn is_supported_feature_timeline_type(design_type: &SegmentTypeData) -> bool {
    FEATURE_TIMELINE_TYPE_VERSIONS.contains(&design_type.version)
        && design_type.module == DESIGN_MODULE_FUSION
        && design_type
            .base_type_guid
            .value()
            .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
            .is_some_and(|base| base.eq_ignore_ascii_case(FEATURE_TIMELINE_BASE_TYPE_GUID))
}

struct MetaStreamEntry<'a> {
    entry: &'a ContainerEntry,
    prefix: &'a str,
}

impl<'a> MetaStreamEntry<'a> {
    fn from_design_entry(scan: &ContainerScan, entry: &'a ContainerEntry) -> Option<Self> {
        if !scan.is_design_stream(entry, ContainerRole::Metastream) {
            return None;
        }
        Some(Self {
            entry,
            prefix: entry.name.strip_suffix("MetaStream.dat")?,
        })
    }
}

fn paired_bulk_entry_name<'a>(
    scan: &'a ContainerScan<'_>,
    prefix: &str,
) -> Result<&'a str, CodecError> {
    if let Some(entry) = scan
        .entries
        .iter()
        .find(|entry| entry.name.strip_prefix(prefix) == Some("BulkStream.dat"))
    {
        return Ok(&entry.name);
    }
    Err(CodecError::malformed(format_args!(
        "entry {prefix}BulkStream.dat not found"
    )))
}

/// Decode Design type tables and the flat-pattern table needed by settings.
pub(crate) fn decode_types(scan: &ContainerScan) -> Result<Vec<SegmentType>, CodecError> {
    let mut out = Vec::new();
    for entry in scan.entries.iter().filter(|entry| {
        super::sheet_metal_settings::is_settings_stream(scan, entry, ContainerRole::Metastream)
    }) {
        let meta = scan.parsed_metastream(&entry.name)?;
        if !scan.is_design_stream(entry, ContainerRole::Metastream)
            && !super::sheet_metal_settings::has_supported_settings(&meta)
        {
            continue;
        }
        for design_type in &meta.types {
            let id = design_record_id(&entry.name, ":design-type#", design_type.byte_offset);
            out.push(SegmentType::try_new(id, design_type.clone()).map_err(CodecError::Malformed)?);
        }
    }
    Ok(out)
}

/// The header offset and record index of the indexed record holding `at`.
fn enclosing_record(headers: &[(usize, u32)], at: usize) -> Option<(usize, u32)> {
    headers
        .get(
            headers
                .partition_point(|(offset, _)| *offset <= at)
                .checked_sub(1)?,
        )
        .copied()
}

/// One component's context bindings, each with the indexed record holding it.
type ComponentBindings = HashMap<u64, Vec<(DesignComponentNamingSpace, Option<(usize, u32)>)>>;

/// Where a binding starts: its marker offset and the indexed record holding it.
#[derive(Clone, Copy)]
struct BindingSite {
    marker: usize,
    record: Option<(usize, u32)>,
}

fn insert_component_naming_space(
    state: (&mut ComponentBindings, &mut usize),
    bulk_name: &str,
    site: BindingSite,
    component_record_index: u64,
    context_uuid: crate::records::mesh::DesignRelaxedGuidText,
    context_uuid_offset: usize,
    name: Option<(String, usize)>,
) -> Result<(), CodecError> {
    let (by_component, reference_contexts) = state;
    let BindingSite { marker, record } = site;
    let name_offset = name
        .as_ref()
        .map(|(_, at)| u64::try_from(*at))
        .transpose()
        .map_err(|_| CodecError::malformed("f3d component name offset exceeds u64"))?;
    let byte_offset = u64::try_from(marker)
        .map_err(|_| CodecError::malformed("f3d component naming marker offset exceeds u64"))?;
    let context_uuid_offset = u64::try_from(context_uuid_offset)
        .map_err(|_| CodecError::malformed("f3d component naming UUID offset exceeds u64"))?;
    let bindings = by_component.entry(component_record_index).or_default();
    if let Some((existing, existing_record)) = bindings
        .iter_mut()
        .find(|(existing, _)| existing.context_uuid == context_uuid)
    {
        // A named hit is the binding in the definition record, so its site
        // replaces the unnamed hit's.
        if existing.name.is_none() && name.is_some() {
            existing.name = name.map(|(name, _)| name);
            existing.name_offset = name_offset;
            existing.byte_offset = byte_offset;
            existing.context_uuid_offset = context_uuid_offset;
            existing.id =
                design_record_id(bulk_name, ":design-component-naming-space#", byte_offset);
            *existing_record = record;
        }
        return Ok(());
    }
    if name.is_some() {
        *reference_contexts += bindings
            .iter()
            .filter(|(binding, _)| binding.name.is_none())
            .count();
        bindings.retain(|(binding, _)| binding.name.is_some());
    } else if bindings.iter().any(|(binding, _)| binding.name.is_some()) {
        *reference_contexts += 1;
        return Ok(());
    }
    let new_name = name.as_ref().map(|(name, _)| name);
    let revision = |binding: &(DesignComponentNamingSpace, Option<(usize, u32)>)| {
        binding.0.name.as_ref() == new_name
            && match (binding.1, record) {
                (Some((offset, index)), Some((new_offset, new_index))) => {
                    index == new_index && offset != new_offset
                }
                _ => false,
            }
    };
    if !bindings.is_empty() && (name.is_none() || !bindings.iter().all(revision)) {
        return Err(crate::design::text::malformed_design(format_args!(
            "Design component {component_record_index} has conflicting context UUID bindings"
        )));
    }

    let id = design_record_id(bulk_name, ":design-component-naming-space#", byte_offset);
    bindings.push((
        DesignComponentNamingSpace {
            id,
            byte_offset,
            component_record_index,
            context_uuid,
            context_uuid_offset,
            name: name.map(|(name, _)| name),
            name_offset,
            body_context: None,
        },
        record,
    ));
    Ok(())
}

/// The component name after a binding's context UUID: an LP-UTF16 name and
/// two zero bytes that end the indexed record. Other binding sites store no
/// name.
fn component_name_after_context_uuid(bytes: &[u8], uuid_offset: usize) -> Option<(String, usize)> {
    let name_at = uuid_offset.checked_add(4 + 2 * 36)?;
    let (name, end) = lp_utf16_bounded(bytes, name_at, 1..=256)?;
    if name.chars().any(char::is_control) || bytes.get(end..end.checked_add(2)?)? != [0, 0] {
        return None;
    }
    let after = end.checked_add(2)?;
    let record_ends = after == bytes.len()
        || (View::u32_le_at(bytes, after) == Some(3)
            && bytes
                .get(after.checked_add(4)?..after.checked_add(7)?)
                .is_some_and(|tag| tag.iter().all(u8::is_ascii_digit)));
    record_ends.then_some((name, name_at))
}

/// The counted context UUID after a typed component reference and its offset.
///
/// The reference's two-byte local tail is the shorter of the reserved fields an
/// untyped binding carries ([`COMPONENT_UUID_RESERVED_LENGTHS`]); the longer
/// one adds a zero byte before the UUID.
fn typed_component_context_uuid(bytes: &[u8], after_reference: usize) -> Option<(String, usize)> {
    [after_reference, after_reference.checked_add(1)?]
        .into_iter()
        .filter(|&at| {
            bytes
                .get(after_reference..at)
                .is_some_and(|reserved| reserved.iter().all(|byte| *byte == 0))
        })
        .find_map(|at| Some((lp_utf16_bounded(bytes, at, 36..=36)?.0, at)))
}

/// The entities a linked component binding can name between its component
/// reference and its context UUID: an entity registered to the link type, or
/// an entity the Design stream registers to no type and indexes no record for.
struct LinkEntities {
    linked: HashSet<u64>,
    registered: HashSet<u64>,
}

impl LinkEntities {
    fn admits(&self, entity: u64) -> bool {
        self.linked.contains(&entity) || !self.registered.contains(&entity)
    }
}

/// The component, context UUID, and UUID offset of a linked binding at
/// `marker`: a component reference and a reference to a link entity, each
/// followed by its reserved zero bytes, then the context UUID.
fn linked_component_binding(
    bytes: &[u8],
    marker: usize,
    component_entities: &HashSet<u64>,
    link_entities: &LinkEntities,
) -> Option<(u64, crate::records::mesh::DesignRelaxedGuidText, usize)> {
    let reference_len = 1 + 8 + COMPONENT_BINDING_LINK_RESERVED_LEN;
    let reference = |at: usize, target: &dyn Fn(u64) -> bool| {
        let entity = View::u64_le_at(bytes, at.checked_add(1)?)?;
        let reserved = bytes.get(at.checked_add(9)?..at.checked_add(reference_len)?)?;
        (bytes.get(at) == Some(&1) && target(entity) && reserved.iter().all(|byte| *byte == 0))
            .then_some(entity)
    };
    if marker > 0 && bytes.get(marker - 1) == Some(&1) {
        return None;
    }
    let component_record_index = reference(marker, &|entity| component_entities.contains(&entity))?;
    let link = marker.checked_add(reference_len)?;
    reference(link, &|entity| link_entities.admits(entity))?;
    let uuid_offset = link.checked_add(reference_len)?;
    let (context_uuid, _) = lp_utf16_bounded(bytes, uuid_offset, 36..=36)?;
    let context_uuid = crate::records::mesh::DesignRelaxedGuidText::try_from(context_uuid).ok()?;
    Some((component_record_index, context_uuid, uuid_offset))
}

/// Component naming spaces decoded from one document, with the count of
/// registered component entities that bind no context UUID in this document.
/// A component registered locally whose binding lives in another document
/// stays unbound; its occurrences stay unplaced downstream.
#[derive(Debug)]
pub(crate) struct DecodedComponentNamingSpaces {
    pub(crate) spaces: Vec<DesignComponentNamingSpace>,
    pub(crate) unbound: usize,
    pub(crate) reference_contexts: usize,
}

/// Return whether a type-table row registers component naming-space entities.
fn is_component_naming_space_type(design_type: &SegmentTypeData) -> bool {
    design_type.module == COMPONENT_MODULE
        && design_type
            .base_type_guid
            .value()
            .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
            .is_some_and(|base| base.eq_ignore_ascii_case(COMPONENT_NAMING_SPACE_BASE_TYPE_GUID))
}

/// Whether the Design stream `stream` registers a component naming space other
/// than that of `component`, bound or not.
pub(crate) fn registers_other_component(
    types: &[SegmentType],
    stream: &str,
    component: u64,
) -> bool {
    registered_components(types, stream).any(|entity| entity != component)
}

/// Whether the Design stream `stream` registers more than one component naming
/// space, bound or not.
pub(crate) fn registers_several_components(types: &[SegmentType], stream: &str) -> bool {
    registered_components(types, stream)
        .next()
        .is_some_and(|first| registers_other_component(types, stream, first))
}

/// The root entity of each component naming space that the Design stream
/// `stream` registers.
fn registered_components<'a>(
    types: &'a [SegmentType],
    stream: &str,
) -> impl Iterator<Item = u64> + 'a {
    stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
        .into_iter()
        .flat_map(move |entry| {
            types
                .iter()
                .filter(|design_type| is_component_naming_space_type(design_type))
                .filter(move |design_type| {
                    native_stream(design_type.id())
                        .is_some_and(|scope| meta_scope_matches_bulk(scope, &entry))
                })
        })
        .flat_map(|design_type| design_type.entities.values().copied())
}

/// Decode each component entity's UUID-bound local naming space.
pub(crate) fn decode_component_naming_spaces(
    scan: &ContainerScan,
) -> Result<DecodedComponentNamingSpaces, CodecError> {
    let mut out = Vec::new();
    let mut unbound = 0;
    let mut reference_contexts = 0;
    for meta_entry in scan
        .entries
        .iter()
        .filter_map(|entry| MetaStreamEntry::from_design_entry(scan, entry))
    {
        let meta = scan.parsed_metastream(&meta_entry.entry.name)?;
        let mut component_entities = HashSet::new();
        for design_type in meta
            .types
            .iter()
            .filter(|design_type| is_component_naming_space_type(design_type))
        {
            for &entity_id in design_type.entities.values() {
                component_entities.insert(entity_id);
            }
        }
        if component_entities.is_empty() {
            continue;
        }
        let bulk_name = paired_bulk_entry_name(scan, meta_entry.prefix)?;
        let bytes = scan.entry_bytes(bulk_name)?;
        let headers = crate::metastream::indexed_record_offsets(bytes)
            .map(|header| (header.offset, header.record_index))
            .collect::<Vec<_>>();
        let mut by_component = ComponentBindings::new();
        // Every untyped, linked, and typed inline-GUID component binding
        // carries a u32 length of 36 (`[36, 0, 0, 0]`): either the 36-char
        // UTF-16 context UUID or the 36-byte ASCII inline type GUID.
        let len36_offsets: Vec<usize> = memchr::memmem::find_iter(bytes, &[36, 0, 0, 0]).collect();
        for reserved_len in COMPONENT_UUID_RESERVED_LENGTHS {
            let prefix_len = 1 + 8 + reserved_len;
            for &uuid_offset in &len36_offsets {
                let Some(marker) = uuid_offset.checked_sub(prefix_len) else {
                    continue;
                };
                if bytes[marker] != 1
                    || (marker > 0 && bytes[marker - 1] == 1)
                    || !bytes[marker + 9..uuid_offset].iter().all(|byte| *byte == 0)
                {
                    continue;
                }
                let Some(component_record_index) = View::u64_le_at(bytes, marker + 1) else {
                    continue;
                };
                if !component_entities.contains(&component_record_index) {
                    continue;
                }
                let Some((context_uuid, _)) = lp_utf16_bounded(bytes, uuid_offset, 36..=36) else {
                    continue;
                };
                let Ok(context_uuid) =
                    crate::records::mesh::DesignRelaxedGuidText::try_from(context_uuid)
                else {
                    continue;
                };
                insert_component_naming_space(
                    (&mut by_component, &mut reference_contexts),
                    bulk_name,
                    BindingSite {
                        marker,
                        record: enclosing_record(&headers, marker),
                    },
                    component_record_index,
                    context_uuid,
                    uuid_offset,
                    component_name_after_context_uuid(bytes, uuid_offset),
                )?;
            }
        }
        let link_entities = LinkEntities {
            linked: meta
                .types
                .iter()
                .filter(|design_type| {
                    design_type.module == DESIGN_MODULE_FUSION
                        && design_type
                            .type_guid
                            .as_str()
                            .eq_ignore_ascii_case(COMPONENT_BINDING_LINK_TYPE_GUID)
                })
                .flat_map(|design_type| design_type.entities.values().copied())
                .collect(),
            registered: meta
                .types
                .iter()
                .flat_map(|design_type| design_type.entities.values().copied())
                .chain(
                    meta.records
                        .iter()
                        .chain(&meta.secondary_records)
                        .map(|record| record.entity_id),
                )
                .collect(),
        };
        let linked_prefix_len = 2 * (1 + 8 + COMPONENT_BINDING_LINK_RESERVED_LEN);
        for &uuid_offset in &len36_offsets {
            let Some(marker) = uuid_offset.checked_sub(linked_prefix_len) else {
                continue;
            };
            let Some((component_record_index, context_uuid, uuid_offset)) =
                linked_component_binding(bytes, marker, &component_entities, &link_entities)
            else {
                continue;
            };
            insert_component_naming_space(
                (&mut by_component, &mut reference_contexts),
                bulk_name,
                BindingSite {
                    marker,
                    record: enclosing_record(&headers, marker),
                },
                component_record_index,
                context_uuid,
                uuid_offset,
                component_name_after_context_uuid(bytes, uuid_offset),
            )?;
        }
        for &guid_len_offset in &len36_offsets {
            let Some(marker) = guid_len_offset.checked_sub(9) else {
                continue;
            };
            if bytes[marker] != 1 {
                continue;
            }
            let mut uuid_offset = marker;
            let Some(reference) = take_reference(bytes, &mut uuid_offset) else {
                continue;
            };
            let Some((component_record_index, Some(inline_type_guid))) = reference.local() else {
                continue;
            };
            if !meta.types.iter().any(|design_type| {
                design_type.module == COMPONENT_MODULE
                    && design_type
                        .base_type_guid
                        .value()
                        .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
                        .is_some_and(|base| {
                            base.eq_ignore_ascii_case(COMPONENT_NAMING_SPACE_BASE_TYPE_GUID)
                        })
                    && design_type
                        .type_guid
                        .as_str()
                        .eq_ignore_ascii_case(inline_type_guid)
                    && design_type
                        .entities
                        .values()
                        .any(|registered| *registered == component_record_index)
            }) {
                continue;
            }
            let Some((context_uuid, uuid_offset)) =
                typed_component_context_uuid(bytes, uuid_offset)
            else {
                continue;
            };
            let Ok(context_uuid) =
                crate::records::mesh::DesignRelaxedGuidText::try_from(context_uuid)
            else {
                continue;
            };
            insert_component_naming_space(
                (&mut by_component, &mut reference_contexts),
                bulk_name,
                BindingSite {
                    marker,
                    record: enclosing_record(&headers, marker),
                },
                component_record_index,
                context_uuid,
                uuid_offset,
                component_name_after_context_uuid(bytes, uuid_offset),
            )?;
        }
        unbound += component_entities
            .iter()
            .filter(|entity| !by_component.contains_key(entity))
            .count();
        out.extend(by_component.into_values().flatten().map(|(space, _)| space));
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(DecodedComponentNamingSpaces {
        spaces: out,
        unbound,
        reference_contexts,
    })
}

/// Parse the `MetaStream` paired with one Design `BulkStream`.
pub(crate) fn metadata_for_bulk_stream(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> Result<Option<std::sync::Arc<crate::metastream::MetaStream>>, CodecError> {
    let prefix = bulk_entry_name
        .strip_suffix("BulkStream.dat")
        .ok_or_else(|| CodecError::Malformed("Design stream has no BulkStream suffix".into()))?;
    let meta_name = format!("{prefix}MetaStream.dat");
    if scan.has_entry(&meta_name) {
        return scan.parsed_metastream(&meta_name).map(Some);
    }
    let Some(meta_entry) = scan.entries.iter().find(|entry| entry.name == meta_name) else {
        return Ok(None);
    };
    scan.parsed_metastream(&meta_entry.name).map(Some)
}

/// The type GUID of `AssetSettings`.
pub(crate) const ASSET_SETTINGS_TYPE_GUID: &str = "23FD63FB-4EBE-4c85-A42B-5D9809AA3499";

/// Where the type table of a stream registers `AssetSettings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetSettingsRegistration {
    /// The one type-table row of `AssetSettings` registers one record.
    Record(u32),
    /// The stream has no type table, or no row of `AssetSettings` that
    /// registers one record.
    Unregistered,
}

/// The registration of `AssetSettings` in the `MetaStream` paired with the
/// design `BulkStream` `bulk_entry_name`.
pub(crate) fn asset_settings_registration(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> AssetSettingsRegistration {
    match metadata_for_bulk_stream(scan, bulk_entry_name) {
        Ok(Some(meta)) => registered_asset_settings(&meta),
        _ => AssetSettingsRegistration::Unregistered,
    }
}

/// The registration of `AssetSettings` in the type table of `meta`.
pub(crate) fn registered_asset_settings(
    meta: &crate::metastream::MetaStream,
) -> AssetSettingsRegistration {
    let mut rows = meta.types.iter().filter(|row| {
        row.type_guid
            .as_str()
            .eq_ignore_ascii_case(ASSET_SETTINGS_TYPE_GUID)
    });
    match (rows.next(), rows.next()) {
        (Some(row), None) => row
            .entities
            .values_array::<1>()
            .and_then(|[record]| u32::try_from(*record).ok())
            .map_or(
                AssetSettingsRegistration::Unregistered,
                AssetSettingsRegistration::Record,
            ),
        _ => AssetSettingsRegistration::Unregistered,
    }
}

/// One live Design record selected by the primary index and resolved through
/// its segment-local class tag.
#[derive(Clone)]
pub(crate) struct DesignPrimaryFrame<'a> {
    pub(crate) entity_id: u64,
    pub(super) class_tag: crate::records::references::DesignClassTag,
    pub(super) start: usize,
    /// End of the primary class-member sequence: the secondary nested header,
    /// or `end` when the record has none.
    pub(super) member_end: usize,
    pub(super) end: usize,
    pub(crate) design_type: &'a SegmentTypeData,
}

pub(super) fn record_header_class_tag(
    bytes: &[u8],
    at: usize,
    end: usize,
    expected_entity_id: u64,
) -> Option<crate::records::references::DesignClassTag> {
    let class_tag = crate::metastream::indexed_header_tag(bytes, at, end, expected_entity_id)?;
    crate::design::decode::text::class_tag_from_view(class_tag).ok()
}

#[derive(Clone)]
pub(crate) struct CachedDesignPrimaryFrame {
    pub(crate) entity_id: u64,
    pub(crate) class_tag: crate::records::references::DesignClassTag,
    pub(crate) start: usize,
    pub(crate) member_end: usize,
    pub(crate) end: usize,
    pub(crate) type_ordinal: usize,
}

pub(crate) fn collect_cached_design_primary_frames(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<CachedDesignPrimaryFrame>, CodecError> {
    collect_design_primary_frames_with_cache(bytes, meta, "", &mut Vec::new())
        .map(|(_, cached)| cached)
}

/// Resolve every live sibling record from the primary index. The primary
/// header must repeat the indexed entity ID and select a type-table row that
/// registers that entity. A secondary entry supplies the exact end of the
/// primary class-member sequence and must point to a nested header for the same
/// entity.
/// The prerequisite pass reports unread bounded headers once.
pub(super) fn design_primary_frames<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    collect_design_primary_frames_with_cache(bytes, meta, "", &mut Vec::new())
        .map(|(frames, _)| frames)
}

pub(super) fn scan_cached_primary_frames(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> Result<Option<std::sync::Arc<Vec<CachedDesignPrimaryFrame>>>, CodecError> {
    scan.cached_optional(bulk_entry_name, || {
        let Some(meta) = metadata_for_bulk_stream(scan, bulk_entry_name)? else {
            return Ok(None);
        };
        let bytes = scan.entry_bytes(bulk_entry_name)?;
        collect_cached_design_primary_frames(bytes, &meta).map(Some)
    })
}

pub(super) fn scan_design_primary_frames<'a>(
    scan: &ContainerScan,
    bulk_entry_name: &str,
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    let Some(cached) = scan_cached_primary_frames(scan, bulk_entry_name)? else {
        return Ok(Vec::new());
    };
    cached
        .iter()
        .map(|entry| {
            let design_type = meta.types.get(entry.type_ordinal).ok_or_else(|| {
                CodecError::Malformed(
                    "F3D cached primary frame type ordinal is outside MetaStream".into(),
                )
            })?;
            Ok(DesignPrimaryFrame {
                entity_id: entry.entity_id,
                class_tag: entry.class_tag.clone(),
                start: entry.start,
                member_end: entry.member_end,
                end: entry.end,
                design_type,
            })
        })
        .collect()
}

/// Resolve the frames as `design_primary_frames` does, and give up each frame
/// whose header is unread. A caller that discards `given_up` leaves the
/// give-up to the prerequisite pass, which gives up each frame once.
fn collect_design_primary_frames_with_cache<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
    stream: &str,
    given_up: &mut Vec<super::record::GivenUpFrame>,
) -> Result<(Vec<DesignPrimaryFrame<'a>>, Vec<CachedDesignPrimaryFrame>), CodecError> {
    let indexed = crate::metastream::primary_record_frames(meta, bytes.len())?;
    let mut registered_entities = HashSet::new();
    for (ordinal, design_type) in meta.types.iter().enumerate() {
        for &entity_id in design_type.entities.values() {
            registered_entities.insert((ordinal, entity_id));
        }
    }
    let mut cached = Vec::with_capacity(indexed.len());
    let mut frames = Vec::with_capacity(indexed.len());
    for frame in indexed {
        if let Some((type_ordinal, primary_frame)) = super::record::recover_frame(
            design_primary_frame(bytes, meta, &registered_entities, &frame),
            given_up,
            cadmpeg_ir::unknown::part::Cause::Unreadable,
            super::record::RecordFrame::new(stream, frame.start, frame.end),
            format_args!(
                "Design primary record {} at byte {} in {stream}",
                frame.entity_id, frame.start
            ),
        )? {
            cached.push(CachedDesignPrimaryFrame {
                entity_id: primary_frame.entity_id,
                class_tag: primary_frame.class_tag.clone(),
                start: primary_frame.start,
                member_end: primary_frame.member_end,
                end: primary_frame.end,
                type_ordinal,
            });
            frames.push(primary_frame);
        }
    }
    Ok((frames, cached))
}

/// The frame of one indexed primary record, or the reason its header is
/// unread.
fn design_primary_frame<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
    registered_entities: &HashSet<(usize, u64)>,
    frame: &crate::metastream::PrimaryRecordFrame,
) -> Result<(usize, DesignPrimaryFrame<'a>), CodecError> {
    use crate::layout::indexed_design_record_header as header;
    let entity_id = frame.entity_id;
    if frame
        .start
        .checked_add(header::LEN)
        .is_none_or(|end| end > frame.member_end)
        || (frame.member_end < frame.end
            && frame
                .member_end
                .checked_add(header::LEN)
                .is_none_or(|end| end > frame.end))
    {
        return Err(CodecError::malformed(
            "F3D indexed header exceeds its registered member extent",
        ));
    }
    let Some(class_tag) = record_header_class_tag(bytes, frame.start, frame.member_end, entity_id)
    else {
        return Err(CodecError::Malformed(
            "F3D primary record index points to an invalid record header".into(),
        ));
    };
    let Some((type_ordinal, design_type)) = meta.tagged_type(class_tag.as_str()) else {
        return Err(CodecError::Malformed(
            "F3D primary record class tag is outside its type table".into(),
        ));
    };
    if !registered_entities.contains(&(type_ordinal, entity_id)) {
        return Err(CodecError::Malformed(
            "F3D primary record type does not register its indexed entity ID".into(),
        ));
    }
    if frame.member_end < frame.end {
        let Some(nested_class_tag) =
            record_header_class_tag(bytes, frame.member_end, frame.end, entity_id)
        else {
            return Err(CodecError::Malformed(
                "F3D secondary record index points to an invalid nested header".into(),
            ));
        };
        if meta.tagged_type(nested_class_tag.as_str()).is_none() {
            return Err(CodecError::Malformed(
                "F3D secondary record header is incompatible with its primary record".into(),
            ));
        }
    }
    Ok((
        type_ordinal,
        DesignPrimaryFrame {
            entity_id,
            class_tag,
            start: frame.start,
            member_end: frame.member_end,
            end: frame.end,
            design_type,
        },
    ))
}

/// The primary frames whose header is unread, which the decode gives up.
pub(crate) fn primary_frames_given_up(
    scan: &ContainerScan,
) -> Result<Vec<super::record::GivenUpFrame>, CodecError> {
    let mut given_up = Vec::new();
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let bytes = scan.entry_bytes(&entry.name)?;
        // Keep structural index errors with the reader that needs this stream.
        if let Err(error) =
            collect_design_primary_frames_with_cache(bytes, &meta, &entry.name, &mut given_up)
        {
            if super::record::is_fatal(&error) {
                return Err(error);
            }
        }
    }
    Ok(given_up)
}

#[cfg(test)]
pub(super) fn unambiguous_design_primary_frames<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    let frames = design_primary_frames(bytes, meta)?;
    Ok(filter_unambiguous_design_primary_frames(frames, meta))
}

pub(crate) fn scan_unambiguous_design_primary_frames<'a>(
    scan: &ContainerScan,
    bulk_entry_name: &str,
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    let frames = scan_design_primary_frames(scan, bulk_entry_name, meta)?;
    Ok(filter_unambiguous_design_primary_frames(frames, meta))
}

fn filter_unambiguous_design_primary_frames<'a>(
    mut frames: Vec<DesignPrimaryFrame<'a>>,
    meta: &crate::metastream::MetaStream,
) -> Vec<DesignPrimaryFrame<'a>> {
    let mut registered = FastMap::<u64, usize>::default();
    for entity_id in meta.types.iter().flat_map(|row| row.entities.values()) {
        *registered.entry(*entity_id).or_default() += 1;
    }
    frames.retain(|frame| registered.get(&frame.entity_id) == Some(&1));
    frames
}

/// One primary `BulkStream` frame selected through a registered Design type.
#[derive(Clone, Copy)]
pub(super) struct TypedPrimaryFrame<'a> {
    pub(super) entity_id: u64,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) design_type: &'a SegmentTypeData,
}

/// Resolve every entity registered to `type_guid` through the sibling
/// `MetaStream` primary index and verify its dynamic class tag.
pub(super) fn typed_primary_frames<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
    type_guid: &str,
    record_kind: &str,
) -> Result<Vec<TypedPrimaryFrame<'a>>, CodecError> {
    let primary_frames = design_primary_frames(bytes, meta)?;
    typed_primary_frames_from(&primary_frames, meta, type_guid, record_kind)
}

pub(super) fn scan_typed_primary_frames<'a>(
    scan: &ContainerScan,
    bulk_entry_name: &str,
    meta: &'a crate::metastream::MetaStream,
    type_guid: &str,
    record_kind: &str,
) -> Result<Vec<TypedPrimaryFrame<'a>>, CodecError> {
    let primary_frames = scan_design_primary_frames(scan, bulk_entry_name, meta)?;
    typed_primary_frames_from(&primary_frames, meta, type_guid, record_kind)
}

pub(super) fn typed_primary_frames_from<'a>(
    primary_frames: &[DesignPrimaryFrame<'a>],
    meta: &'a crate::metastream::MetaStream,
    type_guid: &str,
    record_kind: &str,
) -> Result<Vec<TypedPrimaryFrame<'a>>, CodecError> {
    let mut typed_entities = FastSet::default();
    for design_type in &meta.types {
        if !design_type
            .type_guid
            .as_str()
            .eq_ignore_ascii_case(type_guid)
        {
            continue;
        }
        for &entity_id in design_type.entities.values() {
            if typed_entities.contains(&entity_id) {
                return Err(crate::design::text::malformed_design(format_args!(
                    "F3D Design {record_kind} entity {entity_id} is registered more than once"
                )));
            }

            typed_entities.insert(entity_id);
        }
    }

    let mut resolved_entities = FastSet::default();
    let mut frames = Vec::new();
    let valid_entities = primary_frames
        .iter()
        .map(|frame| frame.entity_id)
        .collect::<FastSet<_>>();
    let unread_entities = meta
        .records
        .iter()
        .map(|record| record.entity_id)
        .filter(|entity| !valid_entities.contains(entity))
        .collect::<FastSet<_>>();
    for primary_frame in primary_frames {
        if !primary_frame
            .design_type
            .type_guid
            .as_str()
            .eq_ignore_ascii_case(type_guid)
        {
            continue;
        }
        if !resolved_entities.contains(&primary_frame.entity_id) {
            resolved_entities.insert(primary_frame.entity_id);
        }

        frames.push(TypedPrimaryFrame {
            entity_id: primary_frame.entity_id,
            start: primary_frame.start,
            end: primary_frame.end,
            design_type: primary_frame.design_type,
        });
    }
    if let Some(entity_id) = typed_entities
        .difference(&resolved_entities)
        .filter(|entity| !unread_entities.contains(entity))
        .min()
    {
        return Err(crate::design::text::malformed_design(format_args!(
            "F3D Design {record_kind} entity {entity_id} has no primary record of its registered class"
        )));
    }
    Ok(frames)
}

/// Locate the unique indexed header frame for `record_index` whose class tag
/// resolves in `meta_types` to `expected_guid` at a version that `accepts`
/// takes; also returns that version.
pub(crate) fn unique_typed_frame_where(
    offsets: &IndexedRecordOffsets,
    meta_types: &[(String, u32)],
    bytes_len: usize,
    record_index: u32,
    expected_guid: &str,
    accepts: impl Fn(u32) -> bool,
) -> Option<(usize, usize, u32)> {
    let mut found = None;
    for &start in offsets.offsets(record_index) {
        let ordinal = offsets
            .header_at(start)?
            .design_class_tag()?
            .dynamic_ordinal()?;
        let (guid, version) = meta_types.get(ordinal)?;
        if accepts(*version) && guid.eq_ignore_ascii_case(expected_guid) {
            if found.is_some() {
                return None;
            }
            let end = offsets
                .next_offset(start.checked_add(11)?)
                .unwrap_or(bytes_len);
            found = Some((start, end, *version));
        }
    }
    found
}

/// The types that the `MetaStream` sibling of `bulk_entry_name` declares.
pub(crate) fn bulk_stream_types<'a, 'b>(
    types: &'a [SegmentType],
    bulk_entry_name: &'b str,
) -> impl Iterator<Item = &'a SegmentType> + 'b
where
    'a: 'b,
{
    types.iter().filter(move |design_type| {
        native_stream(design_type.id())
            .is_some_and(|scope| meta_scope_matches_bulk(scope, bulk_entry_name))
    })
}

struct CachedStreamTypes {
    ptr: usize,
    len: usize,
    fingerprint: u64,
    by_bulk: FastMap<String, Arc<CachedStreamTypesMap>>,
}

std::thread_local! {
    static STREAM_TYPES_CACHE: RefCell<Option<CachedStreamTypes>> = const { RefCell::new(None) };
}

fn build_stream_types_map(types: &[SegmentType], bulk_entry_name: &str) -> CachedStreamTypesMap {
    let cap: usize = types
        .iter()
        .filter(|design_type| {
            native_stream(design_type.id())
                .is_some_and(|scope| meta_scope_matches_bulk(scope, bulk_entry_name))
        })
        .map(|design_type| design_type.entities.len())
        .sum();
    let mut by_entity = CachedStreamTypesMap::with_capacity_and_hasher(
        cap,
        std::hash::BuildHasherDefault::default(),
    );
    for (ordinal, design_type) in types.iter().enumerate() {
        if !native_stream(design_type.id())
            .is_some_and(|scope| meta_scope_matches_bulk(scope, bulk_entry_name))
        {
            continue;
        }
        let value = (ordinal, design_type.version);
        for &entity_id in design_type.entities.values() {
            by_entity.insert(entity_id, value);
        }
    }
    by_entity
}

fn full_stream_types_fingerprint(types: &[SegmentType]) -> u64 {
    use std::hash::Hasher;
    let mut hasher = IdentityHasher::default();
    hasher.write_usize(types.len());
    for design_type in types {
        hasher.write_u64(design_type.byte_offset);
        hasher.write_u32(design_type.version);
        hasher.write(design_type.id().as_bytes());
        hasher.write_u8(0);
        hasher.write(design_type.type_guid.as_str().as_bytes());
        hasher.write_u8(0);
        hasher.write_usize(design_type.entities.len());
        let mut ent_xor = 0_u64;
        for &entity_id in design_type.entities.values() {
            let mut item = IdentityHasher::default();
            item.write_u64(entity_id);
            ent_xor ^= item.finish();
        }
        hasher.write_u64(ent_xor);
    }
    hasher.finish()
}

/// Type GUID and record version keyed by the Design entity ids that carry the
/// type in the sibling `BulkStream`.
pub(crate) fn stream_types_by_entity<'a>(
    types: &'a [SegmentType],
    bulk_entry_name: &str,
) -> StreamTypes<'a> {
    if types.len() < 16 {
        let mut by_entity = HashMap::with_capacity_and_hasher(
            bulk_stream_types(types, bulk_entry_name)
                .map(|design_type| design_type.entities.len())
                .sum(),
            std::hash::BuildHasherDefault::default(),
        );
        for design_type in bulk_stream_types(types, bulk_entry_name) {
            let value = (design_type.type_guid.as_str(), design_type.version);
            for &entity_id in design_type.entities.values() {
                by_entity.insert(entity_id, value);
            }
        }
        return StreamTypes::Owned(by_entity);
    }
    let ptr = types.as_ptr().addr();
    let len = types.len();
    let fingerprint = full_stream_types_fingerprint(types);
    let by_entity = STREAM_TYPES_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let matches = cache
            .as_ref()
            .is_some_and(|c| c.ptr == ptr && c.len == len && c.fingerprint == fingerprint);
        if !matches {
            *cache = None;
        }
        let cached = cache.get_or_insert_with(|| CachedStreamTypes {
            ptr,
            len,
            fingerprint,
            by_bulk: FastMap::default(),
        });
        if let Some(existing) = cached.by_bulk.get(bulk_entry_name) {
            return Arc::clone(existing);
        }
        let built = Arc::new(build_stream_types_map(types, bulk_entry_name));
        cached
            .by_bulk
            .insert(bulk_entry_name.to_owned(), Arc::clone(&built));
        built
    });
    StreamTypes::Cached { types, by_entity }
}

const ORIGIN_AXIS_TYPE_GUID: &str = "19031004-3AB6-4D13-ABBF-C51EE214688D";
const ORIGIN_PLANE_TYPE_GUID: &str = "8D424E29-DE23-4B1F-A3AD-84C52A497D1A";

/// The Design Geometry origin axis or plane that a stored identity names.
///
/// One origin stores six consecutive entities: three of the axis type, then
/// three of the plane type. The returned ordinal selects X, Y, Z or XY, XZ, YZ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OriginEntity {
    Axis(usize),
    Plane(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OriginRole {
    Axis,
    Plane,
    Other,
    Conflict,
}

/// What the Design type table states about a stored identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OriginClassification {
    /// The identity is a member of one complete origin run.
    Origin(OriginEntity),
    /// The table rules out every origin run that could hold the identity.
    NotOrigin,
    /// The table has no complete origin run, or an incomplete run can still
    /// hold the identity. A selection with this class stays unresolved.
    Unknown,
}

struct OriginSummary {
    roles: FastMap<u64, OriginRole>,
    components: usize,
    complete_runs: usize,
}

struct CachedOriginSummary {
    ptr: usize,
    len: usize,
    fingerprint: u64,
    by_bulk: FastMap<String, OriginSummary>,
}

std::thread_local! {
    static ORIGIN_ROLE_CACHE: RefCell<Option<CachedOriginSummary>> = const { RefCell::new(None) };
}

fn types_fingerprint(types: &[SegmentType]) -> u64 {
    sampled_fingerprint(types, |mut hash, t| {
        hash = hash.rotate_left(13) ^ t.byte_offset;
        hash = hash.rotate_left(7) ^ cadmpeg_core::decode::u64_from_index(t.entities.len());
        hash = hash.rotate_left(5) ^ cadmpeg_core::decode::u64_from_index(t.id().len());
        hash = hash.rotate_left(3) ^ u64::from(t.version);
        if let Some(&first) = t.type_guid.as_str().as_bytes().first() {
            hash ^= u64::from(first);
        }
        hash
    })
}

fn build_origin_summary(types: &[SegmentType], bulk_entry_name: &str) -> OriginSummary {
    let mut roles = FastMap::default();
    let mut components = HashSet::new();
    for design_type in bulk_stream_types(types, bulk_entry_name) {
        if is_component_naming_space_type(design_type) {
            components.extend(design_type.entities.values().copied());
        }
        let guid = design_type.type_guid.as_str();
        let role = if guid.eq_ignore_ascii_case(ORIGIN_AXIS_TYPE_GUID) {
            OriginRole::Axis
        } else if guid.eq_ignore_ascii_case(ORIGIN_PLANE_TYPE_GUID) {
            OriginRole::Plane
        } else {
            OriginRole::Other
        };
        for &entity in design_type.entities.values() {
            roles
                .entry(entity)
                .and_modify(|listed| {
                    if *listed != role {
                        *listed = OriginRole::Conflict;
                    }
                })
                .or_insert(role);
        }
    }
    let complete_runs = roles
        .keys()
        .filter(|&&first| is_complete_origin(&roles, first))
        .count();
    OriginSummary {
        roles,
        components: components.len(),
        complete_runs,
    }
}

fn with_origin_summary<T>(
    types: &[SegmentType],
    bulk_entry_name: &str,
    read: impl FnOnce(&OriginSummary) -> T,
) -> T {
    if types.len() < 16 {
        let summary = build_origin_summary(types, bulk_entry_name);
        return read(&summary);
    }
    let ptr = types.as_ptr().addr();
    let len = types.len();
    let fingerprint = types_fingerprint(types);
    ORIGIN_ROLE_CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        let matches = cache
            .as_ref()
            .is_some_and(|c| c.ptr == ptr && c.len == len && c.fingerprint == fingerprint);
        if !matches {
            *cache = None;
        }
        let cached = cache.get_or_insert_with(|| CachedOriginSummary {
            ptr,
            len,
            fingerprint,
            by_bulk: FastMap::default(),
        });
        let summary = cached
            .by_bulk
            .entry(bulk_entry_name.to_owned())
            .or_insert_with(|| build_origin_summary(types, bulk_entry_name));
        read(summary)
    })
}

pub(crate) fn classify_origin_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> OriginClassification {
    let Some(entry) = stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return OriginClassification::Unknown;
    };
    with_origin_summary(types, &entry, |summary| {
        let roles = &summary.roles;
        let components = summary.components;
        let member = |first, ordinal| origin_member(roles, first, ordinal);
        let is_complete = |first: u64| is_complete_origin(roles, first);
        // A partial run needs one listed member, and no listed member can contradict it.
        let is_partial = |first: u64| {
            let compatible = (0..6).all(|ordinal| {
                member(first, ordinal).is_some_and(|(role, expected)| {
                    role.is_none_or(|role| role == expected || role == OriginRole::Conflict)
                })
            });
            compatible && (0..6).any(|ordinal| matches!(member(first, ordinal), Some((Some(_), _))))
        };
        let candidate_runs = || {
            (0..6_u64).filter_map(|position| {
                identity
                    .checked_sub(position)
                    .map(|first| (position, first))
            })
        };
        if let Some((position, _)) = candidate_runs().find(|&(_, first)| is_complete(first)) {
            let Ok(ordinal) = usize::try_from(position) else {
                return OriginClassification::Unknown;
            };
            return OriginClassification::Origin(if ordinal < 3 {
                OriginEntity::Axis(ordinal)
            } else {
                OriginEntity::Plane(ordinal - 3)
            });
        }
        // A stream stores one origin per component, so as many complete runs as
        // components leave no origin for a partial run to hold.
        let every_origin_listed = components > 0 && summary.complete_runs == components;
        if roles.get(&identity) == Some(&OriginRole::Conflict)
            || (!every_origin_listed && candidate_runs().any(|(_, first)| is_partial(first)))
        {
            return OriginClassification::Unknown;
        }
        if roles.get(&identity) == Some(&OriginRole::Other) || summary.complete_runs > 0 {
            return OriginClassification::NotOrigin;
        }
        OriginClassification::Unknown
    })
}

/// The listed and the expected role of one entity of the origin at `first`.
fn origin_member(
    roles: &FastMap<u64, OriginRole>,
    first: u64,
    ordinal: u64,
) -> Option<(Option<OriginRole>, OriginRole)> {
    let expected = if ordinal < 3 {
        OriginRole::Axis
    } else {
        OriginRole::Plane
    };
    let entity = first.checked_add(ordinal)?;
    Some((roles.get(&entity).copied(), expected))
}

fn is_complete_origin(roles: &FastMap<u64, OriginRole>, first: u64) -> bool {
    (0..6).all(|ordinal| {
        origin_member(roles, first, ordinal).is_some_and(|(role, expected)| role == Some(expected))
    })
}

/// The six ordered origin entities starting at `first`.
fn origin_run_entries(first: u64) -> Option<HashMap<u64, OriginEntity>> {
    let mut entries = HashMap::with_capacity(6);
    for (offset, entity) in [
        OriginEntity::Axis(0),
        OriginEntity::Axis(1),
        OriginEntity::Axis(2),
        OriginEntity::Plane(0),
        OriginEntity::Plane(1),
        OriginEntity::Plane(2),
    ]
    .into_iter()
    .enumerate()
    {
        let offset = u64::try_from(offset).ok()?;
        entries.insert(first.checked_add(offset)?, entity);
    }
    Some(entries)
}

/// The entities of the origin of a stream that stores one component.
pub(crate) fn sole_origin(types: &[SegmentType], stream: &str) -> HashMap<u64, OriginEntity> {
    let Some(entry) = stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return HashMap::new();
    };
    with_origin_summary(types, &entry, |summary| {
        if summary.components != 1 {
            return HashMap::new();
        }
        let roles = &summary.roles;
        roles
            .keys()
            .filter(|first| is_complete_origin(roles, **first))
            .filter_map(|first| origin_run_entries(*first))
            .flatten()
            .collect()
    })
}

/// The origin entities of each component in a multi-component stream, keyed by
/// the lowercased component context UUID. Requires every component naming space
/// in `spaces` and every complete origin run in `types` to match in count and
/// strictly interleave (`component_i < origin_i` and `origin_i + 5 < component_{i+1}`),
/// with distinct component indices and context UUIDs.
pub(crate) fn component_origins(
    types: &[SegmentType],
    stream: &str,
    spaces: &[DesignComponentNamingSpace],
) -> HashMap<String, HashMap<u64, OriginEntity>> {
    let Some(entry) = stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return HashMap::new();
    };
    with_origin_summary(types, &entry, |summary| {
        if summary.components <= 1 || summary.complete_runs != summary.components {
            return HashMap::new();
        }
        let mut stream_spaces = spaces
            .iter()
            .filter(|space| native_stream(&space.id) == Some(stream))
            .collect::<Vec<_>>();
        if stream_spaces.len() != summary.components {
            return HashMap::new();
        }
        stream_spaces.sort_by_key(|space| space.component_record_index);
        if stream_spaces
            .windows(2)
            .any(|pair| pair[0].component_record_index >= pair[1].component_record_index)
        {
            return HashMap::new();
        }
        let mut runs = summary
            .roles
            .keys()
            .copied()
            .filter(|first| is_complete_origin(&summary.roles, *first))
            .collect::<Vec<_>>();
        runs.sort_unstable();
        if runs.len() != stream_spaces.len() {
            return HashMap::new();
        }
        let mut by_component = HashMap::with_capacity(stream_spaces.len());
        for (index, (space, first)) in stream_spaces.iter().zip(runs).enumerate() {
            if space.component_record_index >= first {
                return HashMap::new();
            }
            let Some(last) = first.checked_add(5) else {
                return HashMap::new();
            };
            if stream_spaces
                .get(index + 1)
                .is_some_and(|next| last >= next.component_record_index)
            {
                return HashMap::new();
            }
            let Some(entries) = origin_run_entries(first) else {
                return HashMap::new();
            };
            let uuid = space.context_uuid.as_str().to_ascii_lowercase();
            if uuid.is_empty() || by_component.insert(uuid, entries).is_some() {
                return HashMap::new();
            }
        }
        by_component
    })
}

/// Return whether the Design type table lists `identity` under the
/// construction-plane type and under no other type.
pub(crate) fn is_construction_plane_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> bool {
    let Some(entry) = stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return false;
    };
    with_origin_summary(types, &entry, |summary| {
        summary.roles.get(&identity) == Some(&OriginRole::Plane)
    })
}

/// Return whether the Design type table lists `identity` under the axis type
/// and under no other type.
pub(crate) fn is_construction_axis_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> bool {
    let Some(entry) = stream
        .strip_prefix("f3d:")
        .and_then(crate::ids::decode_identity_key_component)
    else {
        return false;
    };
    with_origin_summary(types, &entry, |summary| {
        summary.roles.get(&identity) == Some(&OriginRole::Axis)
    })
}

/// Complete type-table row keyed by the segment-local dynamic class tag.
pub(super) fn stream_types_by_class_tag<'a>(
    types: &'a [SegmentType],
    bulk_entry_name: &str,
) -> HashMap<u32, &'a SegmentType> {
    let mut by_class_tag = HashMap::new();
    for (ordinal, design_type) in bulk_stream_types(types, bulk_entry_name).enumerate() {
        let Some(class_tag) = u32::try_from(ordinal)
            .ok()
            .and_then(|ordinal| ordinal.checked_add(256))
        else {
            continue;
        };

        by_class_tag.insert(class_tag, design_type);
    }
    by_class_tag
}

/// Compare an encoded native `MetaStream` scope with the `BulkStream`'s sibling
/// name without materializing either name. The `@` that qualifies the scope of
/// an archive member's record matches itself.
pub(crate) fn meta_scope_matches_bulk(scope: &str, bulk_entry_name: &str) -> bool {
    let Some(prefix) = bulk_entry_name.strip_suffix("BulkStream.dat") else {
        return false;
    };
    let Some(encoded) = scope
        .strip_prefix("f3d:")
        .and_then(|scope| scope.strip_suffix("MetaStream.dat"))
    else {
        return false;
    };
    let mut observed = encoded.bytes().peekable();
    for character in prefix.chars() {
        if character == '@' && observed.next_if_eq(&b'@').is_some() {
            continue;
        }
        let mut buffer = [0; 4];
        let bytes = character.encode_utf8(&mut buffer).as_bytes();
        if cadmpeg_ir::ids::IdentityKeyTail::escapes(character) {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            for byte in bytes {
                if observed.next() != Some(b'%')
                    || observed.next() != Some(HEX[usize::from(byte >> 4)])
                    || observed.next() != Some(HEX[usize::from(byte & 0x0f)])
                {
                    return false;
                }
            }
        } else if !bytes.iter().all(|byte| observed.next() == Some(*byte)) {
            return false;
        }
    }
    observed.next().is_none()
}

pub(crate) fn local_reference(
    reference: &Reference<&str, crate::bytes::utf16::Utf16View<'_>>,
    type_guids_by_entity: &HashMap<u64, Vec<&str>>,
) -> Option<u64> {
    let (target, inline_type_guid) = reference.local()?;
    if let Some(inline_type_guid) = inline_type_guid {
        let registered_type_guids = type_guids_by_entity.get(&target)?;
        if !registered_type_guids
            .iter()
            .any(|registered| registered.eq_ignore_ascii_case(inline_type_guid))
        {
            return None;
        }
    }
    Some(target)
}

pub(crate) fn parse_feature_timeline_record(
    bytes: &[u8],
    stream: &str,
    frame: std::ops::Range<usize>,
    expected: (&str, u64),
    source_ordinal: u32,
    type_guids_by_entity: &HashMap<u64, Vec<&str>>,
) -> Option<(DesignFeatureTimeline, bool)> {
    let (expected_class_tag, expected_entity_id) = expected;
    let (
        class_tag,
        mut at,
        context_reference_offset,
        context_record_index,
        item_count_offset,
        count,
    ) = (|| {
        let (start, end) = (frame.start, frame.end);
        let (class_tag, after_tag) =
            lp_ascii_filtered_view(bytes, start, 3..=3, u8::is_ascii_digit)?;
        if class_tag != expected_class_tag
            || View::u64_le_at(bytes, after_tag)? != expected_entity_id
        {
            return None;
        }
        let (_, payload) = lp_ascii_filtered_view(
            bytes,
            after_tag.checked_add(8)?,
            0..=2000,
            u8::is_ascii_graphic,
        )?;
        if bytes.get(payload..payload.checked_add(2)?)? != [0, 0] {
            return None;
        }
        let mut at = payload.checked_add(2)?;
        let context_reference_offset = at.checked_add(1)?;
        let context_record_index = std::num::NonZeroU64::new(local_reference(
            &take_reference(bytes, &mut at)?,
            type_guids_by_entity,
        )?)?;
        let item_count_offset = at;
        let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
        at = at.checked_add(4)?;
        if count > end.checked_sub(at)? {
            return None;
        }
        Some((
            class_tag,
            at,
            context_reference_offset,
            context_record_index,
            item_count_offset,
            count,
        ))
    })()?;

    let mut items = Vec::new();
    let mut null_items = 0_usize;
    let mut interior_null = false;
    for _ in 0..count {
        let target_offset = at.checked_add(1)?;
        let reference = take_reference(bytes, &mut at)?;
        if matches!(reference, Reference::Null) {
            null_items += 1;
            continue;
        }
        if null_items > 0 {
            interior_null = true;
        }
        let target = local_reference(&reference, type_guids_by_entity)?;
        let target_offset = u64::try_from(target_offset).ok()?;
        items.push(crate::records::identity::Located {
            value: target,
            offset: target_offset,
        });
    }
    if at != frame.end {
        return None;
    }

    let source_start = frame.start;
    let frame_start = u64::try_from(source_start).ok()?;
    let frame_length = frame
        .end
        .checked_sub(frame.start)
        .and_then(|value| u64::try_from(value).ok())?;
    let context_reference_offset = u64::try_from(context_reference_offset).ok()?;
    let item_count_offset = u64::try_from(item_count_offset).ok()?;
    let Ok(frame) = crate::records::entity_header::DesignTimelineFrame::new(
        frame_start,
        frame_length,
        context_reference_offset,
        item_count_offset,
        items,
    ) else {
        return None;
    };
    let class_tag = crate::design::decode::text::class_tag_from_view(class_tag).ok()?;
    let record_index = std::num::NonZeroU64::new(expected_entity_id)?;
    let id = design_record_id(stream, ":design-feature-timeline#", frame_start);
    DesignFeatureTimeline::try_new(
        id,
        frame,
        class_tag,
        record_index,
        source_ordinal,
        context_record_index,
    )
    .ok()
    .map(|timeline| (timeline, interior_null))
}

/// One timeline stream and the type table that registers its records.
struct TimelineStream<'a> {
    meta: &'a crate::metastream::MetaStream,
    name: &'a str,
    bytes: &'a [u8],
    type_guids_by_entity: &'a HashMap<u64, Vec<&'a str>>,
}

impl TimelineStream<'_> {
    /// The timeline record of `entity_id`, with whether it holds an interior
    /// null slot.
    fn timeline(
        &self,
        type_ordinal: usize,
        design_type: &crate::records::entity_header::SegmentTypeData,
        entity_id: u64,
        source_ordinal: u32,
    ) -> Result<(DesignFeatureTimeline, bool), CodecError> {
        if !FEATURE_TIMELINE_TYPE_VERSIONS.contains(&design_type.version) {
            return Err(CodecError::NotImplemented(
                "unsupported Design feature-timeline record version".into(),
            ));
        }
        if !is_supported_feature_timeline_type(design_type) {
            return Err(CodecError::NotImplemented(
                "Design feature-timeline type has incompatible registration metadata".into(),
            ));
        }
        let expected_class_tag = u32::try_from(type_ordinal)
            .ok()
            .and_then(|ordinal| ordinal.checked_add(256))
            .filter(|class_tag| *class_tag <= 999)
            .ok_or_else(|| {
                CodecError::Malformed(
                    "Design feature-timeline class tag is not three digits".into(),
                )
            })?
            .to_string();
        let mut matches = self
            .meta
            .records
            .iter()
            .enumerate()
            .filter(|(_, record)| record.entity_id == entity_id);
        let Some((record_ordinal, record)) = matches.next() else {
            return Err(CodecError::Malformed(
                "Design feature timeline has no unique primary record-index entry".into(),
            ));
        };
        if matches.next().is_some() {
            return Err(CodecError::Malformed(
                "Design feature timeline has no unique primary record-index entry".into(),
            ));
        }
        let start = usize::try_from(record.bulk_offset).map_err(|_| {
            CodecError::Malformed("Design feature-timeline offset exceeds usize".into())
        })?;
        let end = self.meta.records.get(record_ordinal + 1).map_or_else(
            || Ok(self.bytes.len()),
            |next| {
                usize::try_from(next.bulk_offset).map_err(|_| {
                    CodecError::Malformed("Design feature-timeline end exceeds usize".into())
                })
            },
        )?;
        if start >= end || end > self.bytes.len() {
            return Err(CodecError::Malformed(
                "Design feature-timeline record extent is outside its BulkStream".into(),
            ));
        }
        parse_feature_timeline_record(
            self.bytes,
            self.name,
            start..end,
            (&expected_class_tag, entity_id),
            source_ordinal,
            self.type_guids_by_entity,
        )
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "Design feature-timeline record does not match its exact frame".into(),
            )
        })
    }
}

/// Decode the exact counted scope list that carries authored feature order.
pub(crate) fn decode_feature_timelines(
    scan: &ContainerScan,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DesignFeatureTimeline>, CodecError> {
    let mut out = Vec::new();
    let mut pending_losses = Vec::new();
    for entry in scan.entries.iter().filter(|entry| {
        super::sheet_metal_settings::is_settings_stream(scan, entry, ContainerRole::Metastream)
    }) {
        let meta = scan.parsed_metastream(&entry.name)?;
        if !scan.is_design_stream(entry, ContainerRole::Metastream)
            && !super::sheet_metal_settings::has_supported_settings(&meta)
        {
            continue;
        }
        let Some(prefix) = entry.name.strip_suffix("MetaStream.dat") else {
            continue;
        };
        let is_timeline_type = |design_type: &SegmentTypeData| {
            design_type
                .type_guid
                .as_str()
                .eq_ignore_ascii_case(FEATURE_TIMELINE_TYPE_GUID)
        };
        if !meta.types.iter().any(is_timeline_type) {
            continue;
        }
        if meta
            .records
            .windows(2)
            .any(|pair| pair[0].bulk_offset >= pair[1].bulk_offset)
        {
            return Err(CodecError::Malformed(
                "Design MetaStream record offsets are not strictly increasing".into(),
            ));
        }
        let bulk_name = paired_bulk_entry_name(scan, prefix)?;
        let bytes = scan.entry_bytes(bulk_name)?;
        let mut type_guids_by_entity = HashMap::<u64, Vec<&str>>::new();
        for design_type in &meta.types {
            for entity_id in design_type.entities.values() {
                type_guids_by_entity
                    .entry(*entity_id)
                    .or_default()
                    .push(design_type.type_guid.as_str());
            }
        }
        let stream = TimelineStream {
            meta: &meta,
            name: bulk_name,
            bytes,
            type_guids_by_entity: &type_guids_by_entity,
        };
        let tails = super::item_tail::ItemTails::new(&meta, bytes, &type_guids_by_entity);
        let mut source_ordinal = 0_u32;
        for (type_ordinal, design_type) in meta
            .types
            .iter()
            .enumerate()
            .filter(|(_, design_type)| is_timeline_type(design_type))
        {
            for entity_id in design_type.entities.values() {
                let entity_source_ordinal = source_ordinal;
                source_ordinal = source_ordinal.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("Design feature-timeline ordinal exceeds u32".into())
                })?;
                let Some((timeline, interior_null)) = super::record::recover(
                    stream.timeline(type_ordinal, design_type, *entity_id, entity_source_ordinal),
                    &mut pending_losses,
                    cadmpeg_ir::unknown::part::Cause::Unreadable,
                    super::record::DesignRecord::entity(bulk_name, *entity_id),
                    format_args!("Feature timeline record {entity_id} in {bulk_name}"),
                )?
                else {
                    continue;
                };

                if interior_null {
                    pending_losses.push(crate::loss::F3dLossCode::FeatureTimelineNullSlotAssumed.note(
                        format!("Timeline {} contains a null slot before a readable item; the slot is assumed to name no item and the readable references retain their order.", timeline.id()),
                    ));
                }

                let stated = tails.of(&timeline);
                let pins = tails.pins(&meta, &timeline);
                let pastes = tails.pastes(&timeline);
                out.push(
                    timeline
                        .with_item_tails(stated)
                        .and_then(|timeline| timeline.with_pins(pins))
                        .and_then(|timeline| timeline.with_pastes(pastes))
                        .map_err(CodecError::Malformed)?,
                );
            }
        }
    }
    losses.extend(pending_losses);
    Ok(out)
}

#[cfg(test)]
mod tests;
