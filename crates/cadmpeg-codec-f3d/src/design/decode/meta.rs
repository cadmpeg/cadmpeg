// SPDX-License-Identifier: Apache-2.0
//! Parse Design segment metadata and the ordered feature timeline.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::zeros_in;

use crate::metastream::RegisteredTypes;
use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_ir::identity_hash::IdentityHasher;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

type CachedStreamTypesMap = HashMap<u64, (usize, u32), cadmpeg_ir::identity_hash::FastBuildHasher>;

#[derive(Clone, Debug)]
pub(crate) enum StreamTypes<'a> {
    Owned(HashMap<u64, (&'a str, u32), cadmpeg_ir::identity_hash::FastBuildHasher>),
    Cached {
        types: &'a [SegmentType],
        by_entity: Arc<CachedStreamTypesMap>,
    },
}

impl<'a> StreamTypes<'a> {
    /// The type of each entity that only one of `rows` registers.
    pub(crate) fn of(rows: impl IntoIterator<Item = &'a SegmentTypeData>) -> Self {
        crate::metastream::sole_types(rows)
            .into_iter()
            .map(|(entity, row)| (entity, (row.type_guid.as_str(), row.version)))
            .collect()
    }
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

    /// The version of `key` where the table gives it the type `guid`.
    pub(crate) fn version_of(&self, key: impl Into<u64>, guid: &str) -> Option<u32> {
        self.get(key.into())
            .filter(|(stored, _)| stored.eq_ignore_ascii_case(guid))
            .map(|(_, version)| version)
    }

    /// Whether the table gives `key` the type `guid`.
    pub(crate) fn is(&self, key: impl Into<u64>, guid: &str) -> bool {
        self.version_of(key, guid).is_some()
    }

    /// Whether the table gives `key` a type other than `guid`.
    pub(crate) fn is_other(&self, key: impl Into<u64>, guid: &str) -> bool {
        let key = key.into();
        self.contains_key(key) && !self.is(key, guid)
    }

    /// Whether a reference to `target` can state `inline`. A target without a
    /// sole registered type admits every inline type.
    pub(crate) fn admits_inline(&self, target: u64, inline: Option<&str>) -> bool {
        inline
            .zip(self.get(target))
            .is_none_or(|(inline, (registered, _))| inline.eq_ignore_ascii_case(registered))
    }

    /// The entities that the table gives the type `guid`, with their versions.
    pub(crate) fn of_type<'s>(&'s self, guid: &'s str) -> impl Iterator<Item = (u64, u32)> + 's {
        self.iter()
            .filter(move |(_, (stored, _))| stored.eq_ignore_ascii_case(guid))
            .map(|(entity, (_, version))| (entity, version))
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
}

#[cfg(test)]
impl<'a> StreamTypes<'a> {
    pub(crate) fn insert(&mut self, key: u64, value: (&'a str, u32)) -> Option<(&'a str, u32)> {
        match self {
            Self::Owned(map) => map.insert(key, value),
            Self::Cached { .. } => panic!("cached StreamTypes take no new entity"),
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

use crate::container::ContainerScan;
use crate::design::decode::text::design_record_id;
use crate::design::decode::SliceCache;
use crate::loss::named_records::NamedRecords;
use crate::metastream::IndexedRecordOffsets;
use cadmpeg_f3d_native::bytes::lp_ascii_filtered_view;
use cadmpeg_f3d_native::bytes::{take_reference, Reference};
use cadmpeg_f3d_native::ids::{meta_stream_name, meta_stream_pairs_entry, native_stream};
use cadmpeg_f3d_native::records::{
    entity_header::{DesignFeatureTimeline, SegmentType, SegmentTypeData, DESIGN_MODULE_FUSION},
    recipes::DesignComponentNamingSpace,
};

const COMPONENT_MODULE: &str = "Component";
const COMPONENT_NAMING_SPACE_BASE_TYPE_GUID: &str = "21F379C8-CAFD-4985-B461-767673A4C502";
const COMPONENT_UUID_RESERVED_LENGTHS: [usize; 2] = [2, 3];
const COMPONENT_BINDING_LINK_TYPE_GUID: &str = "8ACBA2E5-5A4C-4438-8351-276DE96E6982";
const COMPONENT_BINDING_LINK_RESERVED_LEN: usize = 2;

pub(crate) const FEATURE_TIMELINE_TYPE_GUID: &str = "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B";
pub(crate) const FEATURE_TIMELINE_BASE_TYPE_GUID: &str = "98542EB9-A4F2-4137-A808-DBB5B3CD6159";
pub(crate) const FEATURE_TIMELINE_TYPE_VERSIONS: [u32; 2] = [2, 3];

pub(crate) fn has_module_and_base(
    design_type: &SegmentTypeData,
    module: &str,
    base_type_guid: &str,
) -> bool {
    design_type.module == module && design_type.has_base(base_type_guid)
}

pub(crate) fn is_supported_feature_timeline_type(design_type: &SegmentTypeData) -> bool {
    FEATURE_TIMELINE_TYPE_VERSIONS.contains(&design_type.version)
        && has_module_and_base(
            design_type,
            DESIGN_MODULE_FUSION,
            FEATURE_TIMELINE_BASE_TYPE_GUID,
        )
}

fn paired_bulk_entry_name<'a>(
    scan: &'a ContainerScan<'_>,
    meta: &str,
) -> Result<&'a str, CodecError> {
    scan.paired_bulk(meta)
        .map(|entry| entry.name.as_str())
        .ok_or_else(|| {
            CodecError::malformed(format_args!("entry {meta} has no BulkStream.dat beside it"))
        })
}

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

fn enclosing_record(headers: &[(usize, u32)], at: usize) -> Option<(usize, u32)> {
    headers
        .get(
            headers
                .partition_point(|(offset, _)| *offset <= at)
                .checked_sub(1)?,
        )
        .copied()
}

type ComponentBindings = HashMap<u64, Vec<(DesignComponentNamingSpace, Option<(usize, u32)>)>>;

#[derive(Clone, Copy)]
struct BindingSite {
    marker: usize,
    record: Option<(usize, u32)>,
}

fn component_name(bulk_name: &str, entity: u64) -> String {
    format!("component {entity} of {bulk_name}")
}

fn insert_component_naming_space(
    state: (&mut ComponentBindings, &mut NamedRecords),
    bulk_name: &str,
    site: BindingSite,
    component_record_index: u64,
    context_uuid: cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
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
        for _ in bindings
            .iter()
            .filter(|(binding, _)| binding.name.is_none())
        {
            reference_contexts.push(&component_name(bulk_name, component_record_index));
        }
        bindings.retain(|(binding, _)| binding.name.is_some());
    } else if bindings.iter().any(|(binding, _)| binding.name.is_some()) {
        reference_contexts.push(&component_name(bulk_name, component_record_index));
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
        .filter(|&at| zeros_in(bytes, after_reference..at))
        .find_map(|at| Some((lp_utf16_bounded(bytes, at, 36..=36)?.0, at)))
}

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
) -> Option<(
    u64,
    cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText,
    usize,
)> {
    let reference_len = 1 + 8 + COMPONENT_BINDING_LINK_RESERVED_LEN;
    let reference = |at: usize, target: &dyn Fn(u64) -> bool| {
        let entity = View::u64_le_at(bytes, at.checked_add(1)?)?;
        let reserved = at.checked_add(9)?..at.checked_add(reference_len)?;
        (bytes.get(at) == Some(&1) && target(entity) && zeros_in(bytes, reserved)).then_some(entity)
    };
    if marker
        .checked_sub(1)
        .is_some_and(|prev| bytes.get(prev) == Some(&1))
    {
        return None;
    }
    let component_record_index = reference(marker, &|entity| component_entities.contains(&entity))?;
    let link = marker.checked_add(reference_len)?;
    reference(link, &|entity| link_entities.admits(entity))?;
    let uuid_offset = link.checked_add(reference_len)?;
    let (context_uuid, _) = lp_utf16_bounded(bytes, uuid_offset, 36..=36)?;
    let context_uuid =
        cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(context_uuid).ok()?;
    Some((component_record_index, context_uuid, uuid_offset))
}

#[derive(Debug)]
pub(crate) struct DecodedComponentNamingSpaces {
    pub(crate) spaces: Vec<DesignComponentNamingSpace>,
    pub(crate) unbound: NamedRecords,
    pub(crate) reference_contexts: NamedRecords,
}

fn is_component_naming_space_type(design_type: &SegmentTypeData) -> bool {
    has_module_and_base(
        design_type,
        COMPONENT_MODULE,
        COMPONENT_NAMING_SPACE_BASE_TYPE_GUID,
    )
}

pub(crate) fn registers_other_component(
    types: &[SegmentType],
    stream: &str,
    component: u64,
) -> bool {
    registered_components(types, stream).any(|entity| entity != component)
}

pub(crate) fn registers_several_components(types: &[SegmentType], stream: &str) -> bool {
    registered_components(types, stream)
        .next()
        .is_some_and(|first| registers_other_component(types, stream, first))
}

/// Whether the type table registers exactly one component in `stream`.
pub(crate) fn registers_one_component(types: &[SegmentType], stream: &str) -> bool {
    let mut components = registered_components(types, stream);
    components
        .next()
        .is_some_and(|first| components.all(|entity| entity == first))
}

fn registered_components<'a>(
    types: &'a [SegmentType],
    stream: &str,
) -> impl Iterator<Item = u64> + 'a {
    cadmpeg_f3d_native::ids::stream_entry_name(stream)
        .into_iter()
        .flat_map(move |entry| {
            types
                .iter()
                .filter(|design_type| is_component_naming_space_type(design_type))
                .filter(move |design_type| {
                    native_stream(design_type.id())
                        .is_some_and(|scope| meta_stream_pairs_entry(scope, &entry))
                })
        })
        .flat_map(|design_type| design_type.entities.values().copied())
}

// Every untyped, linked, and typed inline-GUID component binding carries a u32
// length of 36 (`[36, 0, 0, 0]`): either the 36-char UTF-16 context UUID or the
// 36-byte ASCII inline type GUID.
static LEN36_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&[36, 0, 0, 0]));

pub(crate) fn decode_component_naming_spaces(
    scan: &ContainerScan,
) -> Result<DecodedComponentNamingSpaces, CodecError> {
    let mut out = Vec::new();
    let mut unbound = NamedRecords::default();
    let mut reference_contexts = NamedRecords::default();
    for meta_entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Metastream))
    {
        let meta = scan.parsed_metastream(&meta_entry.name)?;
        let mut component_entities = HashSet::new();
        let mut component_type_guids = FastMap::<u64, Vec<&str>>::default();
        for design_type in meta
            .types
            .iter()
            .filter(|design_type| is_component_naming_space_type(design_type))
        {
            for &entity_id in design_type.entities.values() {
                component_entities.insert(entity_id);
                component_type_guids
                    .entry(entity_id)
                    .or_default()
                    .push(design_type.type_guid.as_str());
            }
        }
        if component_entities.is_empty() {
            continue;
        }
        let bulk_name = paired_bulk_entry_name(scan, &meta_entry.name)?;
        let bytes = scan.entry_bytes(bulk_name)?;
        let headers = crate::metastream::indexed_record_offsets(bytes)
            .map(|header| (header.offset, header.record_index))
            .collect::<Vec<_>>();
        let mut by_component = ComponentBindings::new();
        let len36_offsets: Vec<usize> = LEN36_FINDER.find_iter(bytes).collect();
        for reserved_len in COMPONENT_UUID_RESERVED_LENGTHS {
            let Some(prefix_len) = reserved_len.checked_add(9) else {
                continue;
            };
            for &uuid_offset in &len36_offsets {
                let Some(marker) = uuid_offset.checked_sub(prefix_len) else {
                    continue;
                };
                if bytes.get(marker) != Some(&1)
                    || marker
                        .checked_sub(1)
                        .is_some_and(|prev| bytes.get(prev) == Some(&1))
                    || marker
                        .checked_add(9)
                        .is_none_or(|start| !zeros_in(bytes, start..uuid_offset))
                {
                    continue;
                }
                let Some(component_record_index) = marker
                    .checked_add(1)
                    .and_then(|at| View::u64_le_at(bytes, at))
                else {
                    continue;
                };
                if !component_entities.contains(&component_record_index) {
                    continue;
                }
                let Some((context_uuid, _)) = lp_utf16_bounded(bytes, uuid_offset, 36..=36) else {
                    continue;
                };
                let Ok(context_uuid) =
                    cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(
                        context_uuid,
                    )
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
                        && design_type.is_type(COMPONENT_BINDING_LINK_TYPE_GUID)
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
            let Some(guids) = component_type_guids.get(&component_record_index) else {
                continue;
            };
            if !guids
                .iter()
                .any(|guid| guid.eq_ignore_ascii_case(inline_type_guid))
            {
                continue;
            }
            let Some((context_uuid, uuid_offset)) =
                typed_component_context_uuid(bytes, uuid_offset)
            else {
                continue;
            };
            let Ok(context_uuid) =
                cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::try_from(context_uuid)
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
        let missing = component_entities
            .iter()
            .filter(|entity| !by_component.contains_key(entity))
            .collect::<std::collections::BTreeSet<_>>();
        for entity in missing {
            unbound.push(&component_name(bulk_name, *entity));
        }
        out.extend(by_component.into_values().flatten().map(|(space, _)| space));
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(DecodedComponentNamingSpaces {
        spaces: out,
        unbound,
        reference_contexts,
    })
}

pub(crate) fn metadata_for_bulk_stream(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> Result<Option<std::sync::Arc<crate::metastream::MetaStream>>, CodecError> {
    let meta_name = meta_stream_name(bulk_entry_name)
        .ok_or_else(|| CodecError::Malformed("Design stream has no BulkStream suffix".into()))?;
    if !scan.has_entry(&meta_name) && scan.paired_meta(bulk_entry_name).is_none() {
        return Ok(None);
    }
    scan.parsed_metastream(&meta_name).map(Some)
}

pub(crate) const ASSET_SETTINGS_TYPE_GUID: &str = "23FD63FB-4EBE-4c85-A42B-5D9809AA3499";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AssetSettingsRegistration {
    Record(u32),
    Unregistered,
}

pub(crate) fn asset_settings_registration(
    scan: &ContainerScan,
    bulk_entry_name: &str,
) -> AssetSettingsRegistration {
    match metadata_for_bulk_stream(scan, bulk_entry_name) {
        Ok(Some(meta)) => registered_asset_settings(&meta),
        _ => AssetSettingsRegistration::Unregistered,
    }
}

pub(crate) fn registered_asset_settings(
    meta: &crate::metastream::MetaStream,
) -> AssetSettingsRegistration {
    let mut rows = meta
        .types
        .iter()
        .filter(|row| row.is_type(ASSET_SETTINGS_TYPE_GUID));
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

#[derive(Clone)]
pub(crate) struct DesignPrimaryFrame<'a> {
    pub(crate) entity_id: u64,
    pub(super) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(super) start: usize,
    pub(super) member_end: usize,
    pub(super) end: usize,
    pub(crate) design_type: &'a SegmentTypeData,
}

pub(super) fn record_header_class_tag(
    bytes: &[u8],
    at: usize,
    end: usize,
    expected_entity_id: u64,
) -> Option<cadmpeg_f3d_native::records::references::DesignClassTag> {
    let class_tag = crate::metastream::indexed_header_tag(bytes, at, end, expected_entity_id)?;
    crate::design::decode::text::class_tag_from_view(class_tag).ok()
}

#[derive(Clone)]
pub(crate) struct CachedDesignPrimaryFrame {
    pub(crate) entity_id: u64,
    pub(crate) class_tag: cadmpeg_f3d_native::records::references::DesignClassTag,
    pub(crate) start: usize,
    pub(crate) member_end: usize,
    pub(crate) end: usize,
    pub(crate) type_ordinal: usize,
}

pub(crate) fn for_each_registered_stream(
    scan: &ContainerScan<'_>,
    type_guid: &str,
    mut visit: impl FnMut(
        &Arc<crate::metastream::MetaStream>,
        &str,
        View<'_>,
        std::collections::HashMap<u64, crate::metastream::PrimaryRecordFrame>,
    ) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    for entry in &scan.entries {
        if !cadmpeg_f3d_native::ids::is_meta_stream(&entry.name) {
            continue;
        }
        let Some(meta_view) = scan.entry_view(&entry.name) else {
            continue;
        };
        if !meta_view
            .window()
            .windows(type_guid.len())
            .any(|bytes| bytes.eq_ignore_ascii_case(type_guid.as_bytes()))
        {
            continue;
        }
        let meta = scan.parsed_metastream(&entry.name)?;
        let Some((bulk_name, root)) = scan
            .paired_bulk(&entry.name)
            .and_then(|bulk| Some((bulk.name.as_str(), scan.entry_view(&bulk.name)?)))
        else {
            continue;
        };
        let frames = crate::metastream::primary_record_frames(&meta, root.remaining())?;
        let by_entity = frames
            .into_iter()
            .map(|frame| (frame.entity_id, frame))
            .collect();
        visit(&meta, bulk_name, root, by_entity)?;
    }
    Ok(())
}

pub(crate) fn collect_cached_design_primary_frames(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<CachedDesignPrimaryFrame>, CodecError> {
    collect_design_primary_frames_with_cache(bytes, meta, "", &mut Vec::new())
}

fn materialize_primary_frames<'a>(
    cached: &[CachedDesignPrimaryFrame],
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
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

#[cfg(test)]
pub(super) fn design_primary_frames<'a>(
    bytes: &[u8],
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    let cached = collect_cached_design_primary_frames(bytes, meta)?;
    materialize_primary_frames(&cached, meta)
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
    materialize_primary_frames(&cached, meta)
}

fn collect_design_primary_frames_with_cache(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    stream: &str,
    given_up: &mut Vec<super::record::GivenUpFrame>,
) -> Result<Vec<CachedDesignPrimaryFrame>, CodecError> {
    let indexed = crate::metastream::primary_record_frames(meta, bytes.len())?;
    let registered_entities = meta.registered_entities();
    let mut cached = Vec::with_capacity(indexed.len());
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
                class_tag: primary_frame.class_tag,
                start: primary_frame.start,
                member_end: primary_frame.member_end,
                end: primary_frame.end,
                type_ordinal,
            });
        }
    }
    Ok(cached)
}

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
    let (class_tag, type_ordinal) = meta.registered_tag(registered_entities, bytes, frame)?;
    let class_tag = crate::design::decode::text::class_tag_from_view(class_tag)
        .map_err(CodecError::malformed)?;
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
            design_type: &meta.types[type_ordinal],
        },
    ))
}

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
        let unread = meta_stream_name(&entry.name).map(|name| scan.unread_record_index(&name));
        let frames = match unread.transpose()?.flatten() {
            Some(error) => Err(error),
            None => {
                collect_design_primary_frames_with_cache(bytes, &meta, &entry.name, &mut given_up)
                    .map(|_| ())
            }
        };
        super::record::recover_frame(
            frames,
            &mut given_up,
            cadmpeg_ir::unknown::part::Cause::Undecoded,
            super::record::RecordFrame::new(&entry.name, 0, bytes.len()),
            format_args!("The record index of {}", entry.name),
        )?;
    }
    Ok(given_up)
}

pub(crate) fn scan_unambiguous_design_primary_frames<'a>(
    scan: &ContainerScan,
    bulk_entry_name: &str,
    meta: &'a crate::metastream::MetaStream,
) -> Result<Vec<DesignPrimaryFrame<'a>>, CodecError> {
    let frames = scan_design_primary_frames(scan, bulk_entry_name, meta)?;
    Ok(filter_unambiguous_design_primary_frames(frames, meta))
}

pub(super) fn filter_unambiguous_design_primary_frames<'a>(
    mut frames: Vec<DesignPrimaryFrame<'a>>,
    meta: &crate::metastream::MetaStream,
) -> Vec<DesignPrimaryFrame<'a>> {
    let registered = meta.registrations();
    frames.retain(|frame| {
        registered
            .get(&frame.entity_id)
            .is_some_and(Option::is_some)
    });
    frames
}

#[derive(Clone, Copy)]
pub(super) struct TypedPrimaryFrame<'a> {
    pub(super) entity_id: u64,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) design_type: &'a SegmentTypeData,
}

impl TypedPrimaryFrame<'_> {
    /// Refuse a record whose type row names another module or base type.
    pub(super) fn require_registration(
        &self,
        record_kind: &str,
        module: &str,
        base_type_guid: &str,
    ) -> Result<(), CodecError> {
        if has_module_and_base(self.design_type, module, base_type_guid) {
            return Ok(());
        }
        Err(crate::design::text::malformed_design(format_args!(
            "F3D Design {record_kind} entity {} has incompatible registration metadata",
            self.entity_id
        )))
    }
}

/// The records of one type in a stream, and the entities that the type rows
/// list with no usable record.
#[derive(Default)]
pub(super) struct TypedFrames<'a> {
    pub(super) frames: Vec<TypedPrimaryFrame<'a>>,
    pub(super) refused: Vec<(u64, CodecError)>,
}

pub(super) fn scan_typed_primary_frames<'a>(
    scan: &ContainerScan,
    bulk_entry_name: &str,
    meta: &'a crate::metastream::MetaStream,
    type_guid: &str,
    record_kind: &str,
) -> Result<TypedFrames<'a>, CodecError> {
    let frames = scan_design_primary_frames(scan, bulk_entry_name, meta)?;
    Ok(PrimaryRecords::new(&frames, meta).typed(type_guid, record_kind))
}

/// The indexed records of one stream, for a reader that takes them by type.
pub(super) struct PrimaryRecords<'a, 'm> {
    frames: &'m [DesignPrimaryFrame<'a>],
    meta: &'a crate::metastream::MetaStream,
    /// Built for the first type that the stream has, for all of its types.
    registrations: std::cell::OnceCell<FastMap<u64, Option<usize>>>,
}

impl<'a, 'm> PrimaryRecords<'a, 'm> {
    pub(super) fn new(
        frames: &'m [DesignPrimaryFrame<'a>],
        meta: &'a crate::metastream::MetaStream,
    ) -> Self {
        Self {
            frames,
            meta,
            registrations: std::cell::OnceCell::new(),
        }
    }

    /// A listed entity whose indexed record is given up already is in neither list.
    pub(super) fn typed(&self, type_guid: &str, record_kind: &str) -> TypedFrames<'a> {
        let Self {
            frames: primary_frames,
            meta,
            ..
        } = *self;
        let mut unresolved = meta
            .types
            .iter()
            .filter(|row| row.is_type(type_guid))
            .flat_map(|row| row.entities.values().copied())
            .collect::<BTreeSet<_>>();
        if unresolved.is_empty() || meta.records.is_empty() {
            return TypedFrames::default();
        }
        let registered = self.registrations.get_or_init(|| meta.registrations());
        let sole = |entity| registered.get(&entity).is_some_and(Option::is_some);
        let frames = primary_frames
            .iter()
            .filter(|frame| frame.design_type.is_type(type_guid) && sole(frame.entity_id))
            .inspect(|frame| {
                unresolved.remove(&frame.entity_id);
            })
            .map(|frame| TypedPrimaryFrame {
                entity_id: frame.entity_id,
                start: frame.start,
                end: frame.end,
                design_type: frame.design_type,
            })
            .collect();
        if !unresolved.is_empty() {
            let mut given_up = meta
                .records
                .iter()
                .map(|record| record.entity_id)
                .collect::<FastSet<_>>();
            for frame in primary_frames {
                given_up.remove(&frame.entity_id);
            }
            unresolved.retain(|entity| !given_up.contains(entity));
        }
        let refused = unresolved
            .into_iter()
            .map(|entity| {
                let why = if sole(entity) {
                    "has no primary record of its registered class"
                } else {
                    "is registered by more than one type row"
                };
                let error = crate::design::text::malformed_design(format_args!(
                    "F3D Design {record_kind} entity {entity} {why}"
                ));
                (entity, error)
            })
            .collect();
        TypedFrames { frames, refused }
    }
}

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

pub(crate) fn bulk_stream_types<'a, 'b>(
    types: &'a [SegmentType],
    bulk_entry_name: &'b str,
) -> impl Iterator<Item = &'a SegmentType> + 'b
where
    'a: 'b,
{
    types.iter().filter(move |design_type| {
        native_stream(design_type.id())
            .is_some_and(|scope| meta_stream_pairs_entry(scope, bulk_entry_name))
    })
}

/// The version of the only row that registers `record` in the stream of
/// `scope`, where that row has the type `guid`.
pub(crate) fn scope_record_version(
    types: &[SegmentType],
    scope: &cadmpeg_f3d_native::records::feature::scope::DesignParameterScope,
    record: u32,
    guid: &str,
) -> Option<u32> {
    let entry = cadmpeg_f3d_native::ids::stream_entry_name(native_stream(&scope.id)?)?;
    let rows = bulk_stream_types(types, &entry)
        .map(|row| &**row)
        .enumerate();
    let (_, row) = crate::metastream::sole_row(rows, u64::from(record))?;
    row.is_type(guid).then_some(row.version)
}

std::thread_local! {
    static STREAM_TYPES_CACHE: RefCell<SliceCache<FastMap<String, Arc<CachedStreamTypesMap>>>> =
        const { RefCell::new(SliceCache::new()) };
}

fn build_stream_types_map(types: &[SegmentType], bulk_entry_name: &str) -> CachedStreamTypesMap {
    let rows = types.iter().enumerate().filter(|(_, design_type)| {
        native_stream(design_type.id())
            .is_some_and(|scope| meta_stream_pairs_entry(scope, bulk_entry_name))
    });
    crate::metastream::sole_rows(rows.map(|(ordinal, row)| (ordinal, &**row)))
        .into_iter()
        .filter_map(|(entity, ordinal)| Some((entity, (ordinal?, types[ordinal?].version))))
        .collect()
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
        hasher.write(design_type.module.as_bytes());
        hasher.write_u8(0);
        match &design_type.base_type_guid {
            cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Absent => hasher.write_u8(0),
            cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::EmptyRoot { offset } => {
                hasher.write_u8(1);
                hasher.write_u64(*offset);
            }
            cadmpeg_f3d_native::records::entity_header::BaseTypeGuid::Guid { value, offset } => {
                hasher.write_u8(2);
                hasher.write_u64(*offset);
                hasher.write(value.as_str().as_bytes());
                hasher.write_u8(0);
            }
        }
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

fn meta_stream_prefix(design_type: &SegmentType) -> Option<std::borrow::Cow<'_, str>> {
    let scope = native_stream(design_type.id())?;
    let scope_tail = scope.strip_prefix("f3d:")?;
    if !scope_tail.ends_with("MetaStream.dat") {
        return None;
    }
    if !scope_tail.as_bytes().contains(&b'%') {
        return scope_tail
            .strip_suffix("MetaStream.dat")
            .map(std::borrow::Cow::Borrowed);
    }
    let decoded = cadmpeg_f3d_native::ids::stream_entry_name(scope)?;
    decoded
        .strip_suffix("MetaStream.dat")
        .map(|prefix| std::borrow::Cow::Owned(prefix.to_owned()))
}

pub(crate) struct StreamTypesIndex<'a> {
    types: &'a [SegmentType],
    by_prefix: FastMap<std::borrow::Cow<'a, str>, Arc<CachedStreamTypesMap>>,
}

impl<'a> StreamTypesIndex<'a> {
    pub(crate) fn new(types: &'a [SegmentType]) -> Self {
        let mut grouped: FastMap<std::borrow::Cow<'a, str>, Vec<(usize, &'a SegmentTypeData)>> =
            FastMap::default();
        for (ordinal, design_type) in types.iter().enumerate() {
            let Some(prefix) = meta_stream_prefix(design_type) else {
                continue;
            };
            grouped
                .entry(prefix)
                .or_default()
                .push((ordinal, &**design_type));
        }
        let by_prefix = grouped
            .into_iter()
            .map(|(prefix, rows)| {
                let map = crate::metastream::sole_rows(rows)
                    .into_iter()
                    .filter_map(|(entity, ordinal)| {
                        let ord = ordinal?;
                        Some((entity, (ord, types[ord].version)))
                    })
                    .collect();
                (prefix, Arc::new(map))
            })
            .collect();
        Self { types, by_prefix }
    }

    pub(crate) fn by_entity(&self, bulk_entry_name: &str) -> StreamTypes<'a> {
        let Some(prefix) = bulk_entry_name.strip_suffix("BulkStream.dat") else {
            return StreamTypes::default();
        };
        match self.by_prefix.get(prefix) {
            Some(by_entity) => StreamTypes::Cached {
                types: self.types,
                by_entity: Arc::clone(by_entity),
            },
            None => StreamTypes::default(),
        }
    }
}

pub(crate) fn stream_types_by_entity<'a>(
    types: &'a [SegmentType],
    bulk_entry_name: &str,
) -> StreamTypes<'a> {
    if types.len() < 16 {
        return StreamTypes::of(bulk_stream_types(types, bulk_entry_name).map(|row| &**row));
    }
    let by_entity = STREAM_TYPES_CACHE.with(|cell| {
        cell.borrow_mut().with(
            types,
            full_stream_types_fingerprint,
            FastMap::default,
            |by_bulk| {
                if let Some(existing) = by_bulk.get(bulk_entry_name) {
                    return Arc::clone(existing);
                }
                let built = Arc::new(build_stream_types_map(types, bulk_entry_name));
                by_bulk.insert(bulk_entry_name.to_owned(), Arc::clone(&built));
                built
            },
        )
    });
    StreamTypes::Cached { types, by_entity }
}

/// The origin point of a component, at the record before its X axis.
pub(crate) const ORIGIN_POINT_TYPE_GUID: &str = "0E18EEF2-0D6F-480C-997E-5EBC7369AE5F";
pub(crate) const ORIGIN_AXIS_TYPE_GUID: &str = "19031004-3AB6-4D13-ABBF-C51EE214688D";
const ORIGIN_PLANE_TYPE_GUID: &str = "8D424E29-DE23-4B1F-A3AD-84C52A497D1A";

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OriginClassification {
    Origin(OriginEntity),
    NotOrigin,
    Unknown,
}

struct OriginSummary {
    roles: FastMap<u64, OriginRole>,
    components: usize,
    complete_runs: usize,
}

pub(crate) struct OriginSummaryIndex {
    by_prefix: FastMap<String, OriginSummary>,
}

impl OriginSummaryIndex {
    pub(crate) fn new(types: &[SegmentType]) -> Self {
        let mut roles_by_prefix: FastMap<std::borrow::Cow<'_, str>, FastMap<u64, OriginRole>> =
            FastMap::default();
        let mut components_by_prefix: FastMap<std::borrow::Cow<'_, str>, HashSet<u64>> =
            FastMap::default();
        for design_type in types {
            let Some(prefix) = meta_stream_prefix(design_type) else {
                continue;
            };
            if is_component_naming_space_type(design_type) {
                if let Some(components) = components_by_prefix.get_mut(prefix.as_ref()) {
                    components.extend(design_type.entities.values().copied());
                } else {
                    components_by_prefix
                        .entry(prefix.clone())
                        .or_default()
                        .extend(design_type.entities.values().copied());
                }
            }
            let guid = design_type.type_guid.as_str();
            let role = if guid.eq_ignore_ascii_case(ORIGIN_AXIS_TYPE_GUID) {
                OriginRole::Axis
            } else if guid.eq_ignore_ascii_case(ORIGIN_PLANE_TYPE_GUID) {
                OriginRole::Plane
            } else {
                OriginRole::Other
            };
            let roles = if let Some(roles) = roles_by_prefix.get_mut(prefix.as_ref()) {
                roles
            } else {
                roles_by_prefix.entry(prefix).or_default()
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
        let by_prefix = roles_by_prefix
            .into_iter()
            .map(|(prefix, roles)| {
                let complete_runs = roles
                    .keys()
                    .filter(|&&first| is_complete_origin(&roles, first))
                    .count();
                let components = components_by_prefix
                    .get(prefix.as_ref())
                    .map_or(0, HashSet::len);
                (
                    prefix.into_owned(),
                    OriginSummary {
                        roles,
                        components,
                        complete_runs,
                    },
                )
            })
            .collect();
        Self { by_prefix }
    }

    fn summary_for_stream(&self, stream: &str) -> Option<&OriginSummary> {
        let tail = stream.strip_prefix("f3d:")?;
        if !tail.as_bytes().contains(&b'%') {
            return self.by_prefix.get(tail.strip_suffix("BulkStream.dat")?);
        }
        let entry = cadmpeg_f3d_native::ids::stream_entry_name(stream)?;
        let prefix = entry.strip_suffix("BulkStream.dat")?;
        self.by_prefix.get(prefix)
    }

    pub(crate) fn classify(&self, stream: &str, identity: u64) -> OriginClassification {
        let Some(summary) = self.summary_for_stream(stream) else {
            return OriginClassification::Unknown;
        };
        classify_in_summary(summary, identity)
    }

    pub(crate) fn is_construction_plane(&self, stream: &str, identity: u64) -> bool {
        self.summary_for_stream(stream)
            .is_some_and(|summary| summary.roles.get(&identity) == Some(&OriginRole::Plane))
    }

    pub(crate) fn is_construction_axis(&self, stream: &str, identity: u64) -> bool {
        self.summary_for_stream(stream)
            .is_some_and(|summary| summary.roles.get(&identity) == Some(&OriginRole::Axis))
    }

    pub(crate) fn sole_origin(&self, stream: &str) -> HashMap<u64, OriginEntity> {
        let Some(summary) = self.summary_for_stream(stream) else {
            return HashMap::new();
        };
        sole_origin_in_summary(summary)
    }

    pub(crate) fn component_origins(
        &self,
        stream: &str,
        spaces: &[DesignComponentNamingSpace],
    ) -> HashMap<String, HashMap<u64, OriginEntity>> {
        let Some(summary) = self.summary_for_stream(stream) else {
            return HashMap::new();
        };
        component_origins_in_summary(summary, stream, spaces)
    }
}

fn classify_in_summary(summary: &OriginSummary, identity: u64) -> OriginClassification {
    let roles = &summary.roles;
    let components = summary.components;
    let member = |first, ordinal| origin_member(roles, first, ordinal);
    let is_complete = |first: u64| is_complete_origin(roles, first);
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
            let Some(plane) = ordinal.checked_sub(3_usize) else {
                return OriginClassification::Unknown;
            };
            OriginEntity::Plane(plane)
        });
    }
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
}

fn sole_origin_in_summary(summary: &OriginSummary) -> HashMap<u64, OriginEntity> {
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
}

fn component_origins_in_summary(
    summary: &OriginSummary,
    stream: &str,
    spaces: &[DesignComponentNamingSpace],
) -> HashMap<String, HashMap<u64, OriginEntity>> {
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
        if index
            .checked_add(1_usize)
            .and_then(|next| stream_spaces.get(next))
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
}

std::thread_local! {
    static ORIGIN_ROLE_CACHE: RefCell<SliceCache<FastMap<String, OriginSummary>>> =
        const { RefCell::new(SliceCache::new()) };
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
    ORIGIN_ROLE_CACHE.with(|cell| {
        cell.borrow_mut().with(
            types,
            full_stream_types_fingerprint,
            FastMap::default,
            |by_bulk| {
                if let Some(summary) = by_bulk.get(bulk_entry_name) {
                    return read(summary);
                }
                let built = build_origin_summary(types, bulk_entry_name);
                let result = read(&built);
                by_bulk.insert(bulk_entry_name.to_owned(), built);
                result
            },
        )
    })
}

pub(crate) fn classify_origin_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> OriginClassification {
    let Some(entry) = cadmpeg_f3d_native::ids::stream_entry_name(stream) else {
        return OriginClassification::Unknown;
    };
    with_origin_summary(types, &entry, |summary| {
        classify_in_summary(summary, identity)
    })
}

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

pub(crate) fn sole_origin(types: &[SegmentType], stream: &str) -> HashMap<u64, OriginEntity> {
    let Some(entry) = cadmpeg_f3d_native::ids::stream_entry_name(stream) else {
        return HashMap::new();
    };
    with_origin_summary(types, &entry, sole_origin_in_summary)
}

#[cfg(test)]
pub(crate) fn component_origins(
    types: &[SegmentType],
    stream: &str,
    spaces: &[DesignComponentNamingSpace],
) -> HashMap<String, HashMap<u64, OriginEntity>> {
    let Some(entry) = cadmpeg_f3d_native::ids::stream_entry_name(stream) else {
        return HashMap::new();
    };
    with_origin_summary(types, &entry, |summary| {
        component_origins_in_summary(summary, stream, spaces)
    })
}

pub(crate) fn is_construction_plane_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> bool {
    has_origin_role(types, stream, identity, OriginRole::Plane)
}

pub(crate) fn is_construction_axis_entity(
    types: &[SegmentType],
    stream: &str,
    identity: u64,
) -> bool {
    has_origin_role(types, stream, identity, OriginRole::Axis)
}

fn has_origin_role(types: &[SegmentType], stream: &str, identity: u64, role: OriginRole) -> bool {
    cadmpeg_f3d_native::ids::stream_entry_name(stream).is_some_and(|entry| {
        with_origin_summary(types, &entry, |summary| {
            summary.roles.get(&identity) == Some(&role)
        })
    })
}

pub(super) fn stream_types_by_class_tag<'a>(
    types: &'a [SegmentType],
    bulk_entry_name: &str,
) -> HashMap<u32, &'a SegmentType> {
    let mut by_class_tag = HashMap::new();
    for (ordinal, design_type) in bulk_stream_types(types, bulk_entry_name).enumerate() {
        let Some(class_tag) = cadmpeg_f3d_native::records::references::row_tag(ordinal) else {
            break;
        };
        by_class_tag.insert(class_tag.code(), design_type);
    }
    by_class_tag
}

pub(crate) fn local_reference(
    reference: &Reference<&str, cadmpeg_f3d_native::bytes::utf16::Utf16View<'_>>,
    types: &RegisteredTypes<'_>,
) -> Option<u64> {
    let (target, inline_type_guid) = reference.local()?;
    inline_type_guid
        .is_none_or(|guid| types.has(target, guid))
        .then_some(target)
}

pub(crate) fn parse_feature_timeline_record(
    bytes: &[u8],
    stream: &str,
    frame: std::ops::Range<usize>,
    expected: (&str, u64),
    source_ordinal: u32,
    types: &RegisteredTypes<'_>,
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
        let context_record_index =
            std::num::NonZeroU64::new(local_reference(&take_reference(bytes, &mut at)?, types)?)?;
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
    let mut seen_null = false;
    let mut interior_null = false;
    for _ in 0..count {
        let target_offset = at.checked_add(1)?;
        let reference = take_reference(bytes, &mut at)?;
        if matches!(reference, Reference::Null) {
            seen_null = true;
            continue;
        }
        if seen_null {
            interior_null = true;
        }
        let target = local_reference(&reference, types)?;
        let target_offset = u64::try_from(target_offset).ok()?;
        items.push(cadmpeg_f3d_native::records::identity::Located {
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
    let Ok(frame) = cadmpeg_f3d_native::records::entity_header::DesignTimelineFrame::new(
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

struct TimelineStream<'a> {
    name: &'a str,
    bytes: &'a [u8],
    types: &'a RegisteredTypes<'a>,
    primary: std::collections::HashMap<u64, crate::metastream::PrimaryRecordFrame>,
}

impl TimelineStream<'_> {
    fn timeline(
        &self,
        type_ordinal: usize,
        design_type: &cadmpeg_f3d_native::records::entity_header::SegmentTypeData,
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
        let expected_class_tag = cadmpeg_f3d_native::records::references::row_tag(type_ordinal)
            .ok_or_else(|| {
                CodecError::Malformed(
                    "Design feature-timeline class tag is not three digits".into(),
                )
            })?;
        let Some(frame) = self.primary.get(&entity_id).copied() else {
            return Err(CodecError::Malformed(
                "Design feature timeline has no unique primary record-index entry".into(),
            ));
        };
        if frame.start >= frame.end || frame.end > self.bytes.len() {
            return Err(CodecError::Malformed(
                "Design feature-timeline record extent is outside its BulkStream".into(),
            ));
        }
        parse_feature_timeline_record(
            self.bytes,
            self.name,
            frame.start..frame.end,
            (expected_class_tag.as_str(), entity_id),
            source_ordinal,
            self.types,
        )
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "Design feature-timeline record does not match its exact frame".into(),
            )
        })
    }
}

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
        let is_timeline_type =
            |design_type: &SegmentTypeData| design_type.is_type(FEATURE_TIMELINE_TYPE_GUID);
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
        let bulk_name = paired_bulk_entry_name(scan, &entry.name)?;
        let bytes = scan.entry_bytes(bulk_name)?;
        let types = meta.registered_types();
        let primary = crate::metastream::primary_record_frames(&meta, bytes.len())?
            .into_iter()
            .map(|frame| (frame.entity_id, frame))
            .collect();
        let stream = TimelineStream {
            name: bulk_name,
            bytes,
            types: &types,
            primary,
        };
        let tails = super::item_tail::ItemTails::new(&meta, bytes, &types);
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
