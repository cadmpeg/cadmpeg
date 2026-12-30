// SPDX-License-Identifier: Apache-2.0
//! Join the context GUID of the body-selection records of a component to the
//! BREP streams of its bodies.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::CodecError;

use super::component_bodies::supported_container;
use super::meta::{metadata_for_bulk_stream, scan_design_primary_frames};
use crate::container::ContainerScan;
use crate::metastream::MetaStream;
use cadmpeg_f3d_native::bytes::{lp_utf16_bounded, take_reference, TYPED_LOCAL_REFERENCE_LEN};
use cadmpeg_f3d_native::records::body_ownership::COMPONENT_GUID;
use cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText;
use cadmpeg_f3d_native::records::recipes::{
    DesignComponentBodyContext, DesignComponentNamingSpace,
};

const BODY_CONTEXT_TYPE_GUID: &str = "F9CB8717-EB86-47F2-AAA7-39E142C57A09";
const LOCAL_REFERENCE_LENS: [usize; 2] = [11, TYPED_LOCAL_REFERENCE_LEN];
const GUID_CODE_UNITS: usize = 36;

pub(crate) fn attach_body_contexts(
    scan: &ContainerScan<'_>,
    spaces: &mut [DesignComponentNamingSpace],
) -> Result<(), CodecError> {
    for entry in scan
        .entries
        .iter()
        .filter(|entry| scan.is_design_stream(entry, ContainerRole::Bulkstream))
    {
        let Some(meta) = metadata_for_bulk_stream(scan, &entry.name)? else {
            continue;
        };
        let entities = |guid: &str| -> HashSet<u64> {
            meta.types
                .iter()
                .filter(|data| data.is_type(guid))
                .flat_map(|data| data.entities.values().copied())
                .collect()
        };
        let anchors = entities(BODY_CONTEXT_TYPE_GUID);
        if anchors.is_empty() {
            continue;
        }
        let components = entities(COMPONENT_GUID);
        let bytes = scan.entry_bytes(&entry.name)?;
        let stream = cadmpeg_f3d_native::ids::native_scope(&entry.name);
        let mut containers = BTreeMap::new();
        let mut definitions = Vec::new();
        for frame in scan_design_primary_frames(scan, &entry.name, &meta)? {
            let record = &bytes[frame.start..frame.end];
            if supported_container(frame.design_type) {
                if let Some(component) = terminal_component(record, &components) {
                    containers.insert(frame.entity_id, component);
                }
            } else if components.contains(&frame.entity_id) {
                if let Some((uuid, at)) = body_context(record, &anchors) {
                    definitions.push((frame.entity_id, frame.start, frame.end, uuid, at));
                }
            }
        }
        if definitions.is_empty() {
            continue;
        }
        let blobs = component_blobs(bytes, &meta, &containers)?;
        for (component, start, end, uuid, at) in definitions {
            let extent = u64_from_index(start)..u64_from_index(end);
            let uuid_offset = u64_from_index(start.checked_add(at).ok_or_else(|| {
                CodecError::malformed("F3D component body-context UUID offset overflow")
            })?);
            for space in spaces.iter_mut().filter(|space| {
                extent.contains(&space.byte_offset)
                    && cadmpeg_f3d_native::ids::native_stream(&space.id) == Some(stream.as_str())
            }) {
                space.body_context = Some(DesignComponentBodyContext {
                    definition_record_index: component,
                    uuid: uuid.clone(),
                    uuid_offset,
                    blob_names: blobs
                        .get(&component)
                        .into_iter()
                        .flatten()
                        .cloned()
                        .collect(),
                });
            }
        }
    }
    Ok(())
}

fn component_blobs(
    bytes: &[u8],
    meta: &MetaStream,
    containers: &BTreeMap<u64, u64>,
) -> Result<BTreeMap<u64, BTreeSet<String>>, CodecError> {
    let mut blobs = BTreeMap::<u64, BTreeSet<String>>::new();
    for (container, blob) in super::body::container_blobs(bytes, meta)? {
        if let Some(component) = containers.get(&container) {
            blobs.entry(*component).or_default().insert(blob);
        }
    }
    Ok(blobs)
}

fn terminal_component(record: &[u8], components: &HashSet<u64>) -> Option<u64> {
    LOCAL_REFERENCE_LENS
        .into_iter()
        .find_map(|len| reference_before(record, record.len(), len, COMPONENT_GUID, components))
}

static LEN36_FINDER: std::sync::LazyLock<memchr::memmem::Finder<'static>> =
    std::sync::LazyLock::new(|| memchr::memmem::Finder::new(&[36, 0, 0, 0]));

fn body_context(record: &[u8], anchors: &HashSet<u64>) -> Option<(DesignRelaxedGuidText, usize)> {
    let mut found = LEN36_FINDER.find_iter(record).filter_map(|at| {
        LOCAL_REFERENCE_LENS
            .into_iter()
            .find_map(|len| reference_before(record, at, len, BODY_CONTEXT_TYPE_GUID, anchors))?;
        let (uuid, _) = lp_utf16_bounded(record, at, GUID_CODE_UNITS..=GUID_CODE_UNITS)?;
        Some((DesignRelaxedGuidText::try_from(uuid).ok()?, at))
    });
    let context = found.next()?;
    found.next().is_none().then_some(context)
}

fn reference_before(
    record: &[u8],
    end: usize,
    len: usize,
    type_guid: &str,
    targets: &HashSet<u64>,
) -> Option<u64> {
    let mut at = end.checked_sub(len)?;
    let reference = take_reference(record, &mut at)?;
    let (target, inline) = reference.local()?;
    (at == end
        && targets.contains(&target)
        && inline.is_none_or(|inline| inline.eq_ignore_ascii_case(type_guid)))
    .then_some(target)
}

#[cfg(test)]
mod tests;
