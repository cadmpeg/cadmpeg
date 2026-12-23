// SPDX-License-Identifier: Apache-2.0
//! Parse typed Design body-presentation and browser-node records.

use crate::bytes::lp_utf16_bounded;
use cadmpeg_core::decode::u64_from_index;

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::bytes::{is_guid_prefix, local_reference_target, lp_utf16_bytes, take_reference};
use crate::container::ContainerScan;
#[cfg(test)]
use crate::design::decode::meta::typed_primary_frames;
use crate::design::decode::meta::{
    scan_design_primary_frames, scan_typed_primary_frames, typed_primary_frames_from,
    TypedPrimaryFrame,
};
use crate::design::decode::sketch::{
    parse_genesis_entity_header, parse_settled_entity_header, NamedEntityHeader,
};

use crate::records::entity_header::{DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION};
use crate::records::presentation::{
    is_physical_material_token, lp_visual_token, APPEARANCE_LIBRARY_ID,
    BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_MATERIAL_ENVELOPE_ID,
    BODY_PRESENTATION_TYPE_GUID, BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID,
    BODY_SCENE_NODE_TYPE_VERSION, BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION,
    BROWSER_NODE_BASE_TYPE_GUID, BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, GUID_LEN,
    MODERN_APPEARANCE_LIBRARY_IDS, PHYSICAL_MATERIAL_LIBRARY_ID, PROTEIN_ASSET_MANAGER_TYPE_GUID,
};

// resource-cap: MAX_ENVELOPE_GAP = 1
const MAX_ENVELOPE_GAP: usize = 8;

/// One typed browser-node record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserNodeRecord {
    pub(super) record_index: u32,
    guid: String,
    pub(super) entity_suffix: u64,
    pub(super) hidden_offset: u64,
    pub(super) hidden: bool,
}

/// Material members of one body-presentation envelope.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PresentationMaterial {
    node_guid: Option<String>,
    pub(crate) rgba: Option<cadmpeg_ir::topology::Color>,
    pub(crate) physical_guid: Option<String>,
    pub(crate) body_name: Option<String>,
    pub(crate) physical_token: String,
    pub(crate) physical_token_offset: u64,
    pub(crate) visual_guid: crate::records::references::DesignVisualToken,
    pub(crate) visual_guid_offset: u64,
    pub(crate) visual_preset: Option<crate::records::identity::Located<String>>,
}

/// One body record, its exact owner header, and its browser-node join.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodyPresentation {
    pub(crate) byte_offset: u64,
    pub(crate) entity_suffix: u64,
    pub(crate) name: Option<String>,
    pub(crate) owner: BodyPresentationOwner,
    pub(crate) browser_node: Option<BrowserNodeRecord>,
    pub(crate) material: Option<PresentationMaterial>,
}

/// Entity identity form stored by one body-presentation owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BodyPresentationOwner {
    /// The owner stores a component-qualified entity ID after its entity
    /// suffix.
    Named {
        entity_id: crate::records::identity::DesignEntityId,
        entity_id_offset: u64,
    },
    /// The owner stores only its u64 entity suffix in the indexed head.
    Bare,
}

/// Decode every browser node whose dynamic class resolves to the registered
/// browser-node type. The record body is ten zero bytes, an LP-UTF16 GUID, the
/// hidden flag, `01 01`, and the owning Design entity suffix.
#[cfg(test)]
pub(super) fn browser_node_records(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BrowserNodeRecord>, CodecError> {
    let frames = typed_primary_frames(bytes, meta, BROWSER_NODE_TYPE_GUID, "browser-node")?;
    browser_node_records_from_frames(bytes, &frames)
}

/// Cached `ContainerScan` counterpart of [`browser_node_records`].
pub(super) fn scan_browser_node_records(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BrowserNodeRecord>, CodecError> {
    let frames = scan_typed_primary_frames(
        scan,
        entry_name,
        meta,
        BROWSER_NODE_TYPE_GUID,
        "browser-node",
    )?;
    browser_node_records_from_frames(bytes, &frames)
}

fn browser_node_records_from_frames(
    bytes: &[u8],
    frames: &[TypedPrimaryFrame<'_>],
) -> Result<Vec<BrowserNodeRecord>, CodecError> {
    let mut out = Vec::new();
    for frame in frames {
        if frame.design_type.version != BROWSER_NODE_TYPE_VERSION {
            continue;
        }
        if frame.design_type.module != DESIGN_MODULE_FUSION
            || !frame
                .design_type
                .base_type_guid
                .value()
                .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
                .is_some_and(|base| base.eq_ignore_ascii_case(BROWSER_NODE_BASE_TYPE_GUID))
        {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design browser-node entity {} has incompatible registration metadata",
                frame.entity_id
            )));
        }
        let record = &bytes[frame.start..frame.end];
        let record_index = View::u32_le_at(record, 7).ok_or_else(|| {
            crate::design::text::malformed_design(format_args!(
                "F3D Design browser-node entity {} has a truncated record index",
                frame.entity_id
            ))
        })?;
        if u64::from(record_index) != frame.entity_id || record.get(11..21) != Some(&[0; 10]) {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design browser-node entity {} has an invalid header",
                frame.entity_id
            )));
        }
        let Some((guid, after_guid)) = browser_node_guid(record).filter(|(guid, after)| {
            is_guid_prefix(guid)
                && after
                    .checked_add(11)
                    .is_some_and(|record_end| record_end <= record.len())
                && record.get(*after + 1..*after + 3) == Some(&[0x01, 0x01])
        }) else {
            continue;
        };
        let hidden @ (0 | 1) = record.get(after_guid).copied().ok_or_else(|| {
            CodecError::Malformed("F3D Design browser-node flag is truncated".into())
        })?
        else {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design browser-node entity {} has an invalid hidden flag",
                frame.entity_id
            )));
        };
        let entity_suffix = View::u64_le_at(record, after_guid + 3).ok_or_else(|| {
            CodecError::Malformed("F3D Design browser-node suffix is truncated".into())
        })?;

        out.push(BrowserNodeRecord {
            record_index,
            guid,
            entity_suffix,
            hidden_offset: u64_from_index(frame.start + after_guid),
            hidden: hidden == 1,
        });
    }
    Ok(out)
}

/// The LP-UTF16 GUID that a browser-node record stores after its ten zero
/// bytes, and the offset after it.
fn browser_node_guid(record: &[u8]) -> Option<(String, usize)> {
    lp_utf16_bounded(record, 21, GUID_LEN..=GUID_LEN)
}

/// Map each body presentation that stores exactly one scene-node GUID to that
/// GUID, in lower case. The GUID is the LP-UTF16 GUID before the non-null
/// eleven-byte same-segment reference to the Protein asset manager, which
/// precedes the LP-UTF16 physical-material GUID and the physical material
/// library identifier.
#[cfg(test)]
pub(super) fn presentation_scene_node_guids(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<u64, String>, CodecError> {
    let frames = typed_primary_frames(
        bytes,
        meta,
        BODY_PRESENTATION_TYPE_GUID,
        "body-presentation",
    )?;
    presentation_scene_node_guids_from_frames(bytes, &frames)
}

pub(super) fn scan_presentation_scene_node_guids(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<u64, String>, CodecError> {
    let frames = scan_typed_primary_frames(
        scan,
        entry_name,
        meta,
        BODY_PRESENTATION_TYPE_GUID,
        "body-presentation",
    )?;
    presentation_scene_node_guids_from_frames(bytes, &frames)
}

fn presentation_scene_node_guids_from_frames(
    bytes: &[u8],
    frames: &[TypedPrimaryFrame<'_>],
) -> Result<HashMap<u64, String>, CodecError> {
    let mut out = HashMap::new();
    for frame in frames {
        if frame.design_type.version != BODY_PRESENTATION_TYPE_VERSION {
            continue;
        }
        if let Some(guid) = scene_node_guid(bytes, frame.start, frame.end)? {
            out.insert(frame.entity_id, guid.to_ascii_lowercase());
        }
    }
    Ok(out)
}

/// Width of a plain same-segment reference: `01`, the u32 target, and six zero
/// bytes.
const LOCAL_REFERENCE_LEN: usize = 11;

/// The non-null target of the plain same-segment reference at `at`. A body
/// presentation refers to the Protein asset manager with it.
fn asset_manager_reference(bytes: &[u8], at: usize) -> Option<u32> {
    local_reference_target(bytes, at, false).filter(|target| *target != 0)
}

/// Whether the type table lets `target` be the Protein asset manager: it
/// registers that type to the entity, or no type.
fn may_be_asset_manager(entity_types: &HashMap<u64, (&str, u32)>, target: u32) -> bool {
    entity_types
        .get(&u64::from(target))
        .is_none_or(|(guid, _)| guid.eq_ignore_ascii_case(PROTEIN_ASSET_MANAGER_TYPE_GUID))
}

/// Parsed envelope prefix immediately preceding the physical-material library
/// marker.
struct MaterialEnvelopePrefix {
    node_guid: Option<String>,
    rgba: Option<cadmpeg_ir::topology::Color>,
    physical_guid: String,
    asset_manager: u32,
}

/// The scene-node GUID (or leading RGBA colour), the asset-manager reference,
/// and the LP-UTF16 physical-material GUID that end at `physical_at`.
fn material_envelope_prefix(
    bytes: &[u8],
    start: usize,
    physical_at: usize,
) -> Option<MaterialEnvelopePrefix> {
    let (physical_guid_at, physical_guid) = preceding_lp_utf16(bytes, start, physical_at)?;
    if physical_guid.len() != GUID_LEN || !is_guid_prefix(&physical_guid) {
        return None;
    }
    let reference_at = physical_guid_at.checked_sub(LOCAL_REFERENCE_LEN)?;
    let asset_manager = asset_manager_reference(bytes, reference_at)?;
    if let Some((_, node_guid)) = preceding_lp_utf16(bytes, start, reference_at) {
        if node_guid.len() == GUID_LEN && is_guid_prefix(&node_guid) {
            return Some(MaterialEnvelopePrefix {
                node_guid: Some(node_guid),
                rgba: None,
                physical_guid,
                asset_manager,
            });
        }
    }
    let rgba = rgba_before(bytes, start, reference_at)?;
    Some(MaterialEnvelopePrefix {
        node_guid: None,
        rgba: Some(rgba),
        physical_guid,
        asset_manager,
    })
}

/// Four little-endian `f32` RGBA components in `[0, 1]` directly before
/// `reference_at`.
fn rgba_before(
    bytes: &[u8],
    start: usize,
    reference_at: usize,
) -> Option<cadmpeg_ir::topology::Color> {
    let rgba_at = reference_at.checked_sub(4 * std::mem::size_of::<f32>())?;
    if rgba_at < start {
        return None;
    }
    let component = |index: usize| View::f32_le_at(bytes, rgba_at + index * 4).map(f64::from);
    cadmpeg_ir::topology::Color::new(component(0)?, component(1)?, component(2)?, component(3)?)
}

/// The one scene-node GUID that a presentation frame stores before its
/// physical material, or `None` when it stores none or several.
fn scene_node_guid(bytes: &[u8], start: usize, end: usize) -> Result<Option<String>, CodecError> {
    let Some(bytes) = bytes.get(..end) else {
        return Ok(None);
    };
    let physical_marker = lp_utf16_bytes(PHYSICAL_MATERIAL_LIBRARY_ID)?;
    let mut found = None;
    for physical_at in find_all(bytes, start, end, &physical_marker) {
        let Some(MaterialEnvelopePrefix {
            node_guid: Some(node_guid),
            ..
        }) = material_envelope_prefix(bytes, start, physical_at)
        else {
            continue;
        };
        if found.replace(node_guid).is_some() {
            return Ok(None);
        }
    }
    Ok(found)
}

/// The browser-node GUIDs of one Design stream, in lower case.
pub(crate) struct BrowserNodeGuids {
    /// The entity suffix of each GUID that names one entity, from the nodes
    /// that store one in the byte after the hidden flag.
    pub(crate) named: HashMap<String, u64>,
    /// The entity suffix of each GUID, from the nodes of both forms, and none
    /// for a GUID that several entities have or whose reference is not read.
    pub(crate) every: HashMap<String, Option<u64>>,
}

/// Read the first GUID and the marked entity reference after it of each record
/// that the type table registers as a browser node.
pub(crate) fn browser_node_guids(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<BrowserNodeGuids, CodecError> {
    fn insert(nodes: &mut HashMap<String, Option<u64>>, guid: String, suffix: u64) {
        nodes
            .entry(guid)
            .and_modify(|entity| {
                if *entity != Some(suffix) {
                    *entity = None;
                }
            })
            .or_insert(Some(suffix));
    }
    let entities = meta
        .types
        .iter()
        .filter(|row| {
            row.type_guid
                .as_str()
                .eq_ignore_ascii_case(BROWSER_NODE_TYPE_GUID)
        })
        .flat_map(|row| row.entities.values())
        .collect::<HashSet<_>>();
    let mut named = HashMap::new();
    let mut every = HashMap::new();
    for frame in crate::metastream::primary_record_frames(meta, bytes.len())? {
        if !entities.contains(&frame.entity_id) {
            continue;
        }
        let record = &bytes[frame.start..frame.end];
        let Some((guid, after)) = (0..record.len()).find_map(|at| {
            lp_utf16_bounded(record, at, GUID_LEN..=GUID_LEN)
                .filter(|(guid, _)| is_guid_prefix(guid))
        }) else {
            continue;
        };
        let guid = guid.to_ascii_lowercase();
        let tail = record.get(after..after + 3);
        let (flag, suffix) = match (tail, View::u64_le_at(record, after + 3)) {
            (Some([0 | 1, 0 | 1, 0]), _) | (Some([0 | 1, 0 | 1, 1]), Some(0)) => continue,
            (Some([0 | 1, flag @ (0 | 1), 1]), Some(suffix)) => (*flag, suffix),
            _ => {
                every.insert(guid, None);
                continue;
            }
        };
        if flag == 1 {
            insert(&mut named, guid.clone(), suffix);
        }
        insert(&mut every, guid, suffix);
    }
    Ok(BrowserNodeGuids {
        named: named
            .into_iter()
            .filter_map(|(guid, entity)| Some((guid, entity?)))
            .collect(),
        every,
    })
}

/// Map each decoded browser node's GUID, compared case-insensitively, to its
/// Design entity suffix. A GUID that two typed browser-node frames of any
/// version store maps to no suffix, and a typed frame without a readable GUID
/// leaves the map empty.
#[cfg(test)]
pub(super) fn browser_node_suffixes(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<String, Option<u64>>, CodecError> {
    let typed_frames = typed_primary_frames(bytes, meta, BROWSER_NODE_TYPE_GUID, "browser-node")?;
    browser_node_suffixes_from_frames(bytes, &typed_frames)
}

pub(super) fn scan_browser_node_suffixes(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<String, Option<u64>>, CodecError> {
    let typed_frames = scan_typed_primary_frames(
        scan,
        entry_name,
        meta,
        BROWSER_NODE_TYPE_GUID,
        "browser-node",
    )?;
    browser_node_suffixes_from_frames(bytes, &typed_frames)
}

fn browser_node_suffixes_from_frames(
    bytes: &[u8],
    typed_frames: &[TypedPrimaryFrame<'_>],
) -> Result<HashMap<String, Option<u64>>, CodecError> {
    let mut frames = HashMap::<String, usize>::new();
    for frame in typed_frames {
        let Some((guid, _)) = browser_node_guid(&bytes[frame.start..frame.end]) else {
            return Ok(HashMap::new());
        };
        *frames.entry(guid.to_ascii_lowercase()).or_default() += 1;
    }
    Ok(browser_node_records_from_frames(bytes, typed_frames)?
        .into_iter()
        .map(|node| {
            let guid = node.guid.to_ascii_lowercase();
            let suffix = (frames.get(&guid) == Some(&1)).then_some(node.entity_suffix);
            (guid, suffix)
        })
        .collect())
}

/// Decode every typed body presentation in one Design stream.
#[cfg(test)]
pub(crate) fn body_presentations(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BodyPresentation>, CodecError> {
    let nodes = browser_node_records(bytes, meta)?;
    let frames = typed_primary_frames(
        bytes,
        meta,
        BODY_PRESENTATION_TYPE_GUID,
        "body-presentation",
    )?;
    body_presentations_from_frames(bytes, meta, &nodes, &frames)
}

/// Cached `ContainerScan` counterpart of [`body_presentations`].
pub(crate) fn scan_body_presentations(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BodyPresentation>, CodecError> {
    let primary_frames = scan_design_primary_frames(scan, entry_name, meta)?;
    let node_frames = typed_primary_frames_from(
        &primary_frames,
        meta,
        BROWSER_NODE_TYPE_GUID,
        "browser-node",
    )?;
    let nodes = browser_node_records_from_frames(bytes, &node_frames)?;
    let frames = typed_primary_frames_from(
        &primary_frames,
        meta,
        BODY_PRESENTATION_TYPE_GUID,
        "body-presentation",
    )?;
    body_presentations_from_frames(bytes, meta, &nodes, &frames)
}

fn body_presentations_from_frames(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    nodes: &[BrowserNodeRecord],
    frames: &[TypedPrimaryFrame<'_>],
) -> Result<Vec<BodyPresentation>, CodecError> {
    let entity_types = entity_types(meta)?;

    let mut out = Vec::new();
    for frame in frames {
        if frame.design_type.version != BODY_PRESENTATION_TYPE_VERSION {
            continue;
        }
        if frame.design_type.module != DESIGN_MODULE_BODY
            || !frame
                .design_type
                .base_type_guid
                .value()
                .map(crate::records::mesh::DesignRelaxedGuidText::as_str)
                .is_some_and(|base| base.eq_ignore_ascii_case(BODY_PRESENTATION_BASE_TYPE_GUID))
        {
            return Err(crate::design::text::malformed_design(format_args!(
                "F3D Design body-presentation entity {} has incompatible registration metadata",
                frame.entity_id
            )));
        }
        let framed_bytes = &bytes[..frame.end];
        let named_header = match parse_settled_entity_header(framed_bytes, frame.start) {
            Some(header) => Some(header),
            None => parse_genesis_entity_header(framed_bytes, frame.start),
        };
        let (entity_suffix, name, owner, material) = if let Some(NamedEntityHeader {
            entity_id,
            entity_id_offset,
            end: header_end,
            ..
        }) = named_header
        {
            let entity_suffix = entity_id.suffix();
            if entity_suffix != frame.entity_id {
                return Err(crate::design::text::malformed_design(format_args!(
                    "F3D Design body-presentation entity {} disagrees with its named header entity {entity_suffix}",
                    frame.entity_id
                )));
            }
            let material = presentation_material(
                framed_bytes,
                header_end,
                frame.end,
                entity_suffix,
                &entity_types,
                nodes,
            )?;
            let name = material.as_ref().and_then(|m| m.body_name.clone());
            (
                entity_suffix,
                name,
                BodyPresentationOwner::Named {
                    entity_id,
                    entity_id_offset: u64_from_index(entity_id_offset),
                },
                material,
            )
        } else {
            let entity_suffix =
                View::u64_le_at(framed_bytes, frame.start + 7).ok_or_else(|| {
                    crate::design::text::malformed_design(format_args!(
                        "F3D Design bare body-presentation entity {} has a truncated head",
                        frame.entity_id
                    ))
                })?;
            if entity_suffix == 0 || entity_suffix != frame.entity_id {
                return Err(crate::design::text::malformed_design(format_args!(
                    "F3D Design bare body-presentation entity {} has head entity {entity_suffix}",
                    frame.entity_id
                )));
            }
            let material = match bare_presentation_material(
                framed_bytes,
                frame.start + 15,
                frame.end,
                entity_suffix,
                &entity_types,
                nodes,
            )? {
                Some(material) => material,
                None => {
                    let Some(material) = presentation_material(
                        framed_bytes,
                        frame.start + 15,
                        frame.end,
                        entity_suffix,
                        &entity_types,
                        nodes,
                    )?
                    else {
                        continue;
                    };
                    material
                }
            };
            let name = material.body_name.clone();
            (
                entity_suffix,
                name,
                BodyPresentationOwner::Bare,
                Some(material),
            )
        };
        let browser_node = material
            .as_ref()
            .and_then(|material| {
                matching_browser_node(nodes, entity_suffix, material.node_guid.as_deref())
            })
            .cloned();
        out.push(BodyPresentation {
            byte_offset: u64_from_index(frame.start),
            entity_suffix,
            name,
            owner,
            browser_node,
            material,
        });
    }
    Ok(out)
}

fn matching_browser_node<'a>(
    nodes: &'a [BrowserNodeRecord],
    entity_suffix: u64,
    node_guid: Option<&str>,
) -> Option<&'a BrowserNodeRecord> {
    let mut matching = nodes.iter().filter(|node| {
        node.entity_suffix == entity_suffix
            && node_guid.is_none_or(|guid| node.guid.eq_ignore_ascii_case(guid))
    });
    match (matching.next(), matching.next()) {
        (Some(node), None) => Some(node),
        _ => None,
    }
}

fn valid_body_scene_node(
    entity_suffix: u64,
    node_guid: Option<&str>,
    scene_node_entity: u64,
    nodes: &[BrowserNodeRecord],
) -> bool {
    entity_suffix.checked_add(1) == Some(scene_node_entity)
        || matching_browser_node(nodes, entity_suffix, node_guid)
            .and_then(|node| u64::from(node.record_index).checked_add(1))
            == Some(scene_node_entity)
}

fn entity_types(
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<u64, (&str, u32)>, CodecError> {
    let mut out = HashMap::new();
    for design_type in &meta.types {
        for &entity_id in design_type.entities.values() {
            if out.contains_key(&entity_id) {
                return Err(crate::design::text::malformed_design(format_args!(
                    "F3D Design entity {entity_id} has multiple registered types"
                )));
            }

            out.insert(
                entity_id,
                (design_type.type_guid.as_str(), design_type.version),
            );
        }
    }
    Ok(out)
}

fn presentation_material(
    bytes: &[u8],
    start: usize,
    end: usize,
    entity_suffix: u64,
    entity_types: &HashMap<u64, (&str, u32)>,
    nodes: &[BrowserNodeRecord],
) -> Result<Option<PresentationMaterial>, CodecError> {
    let Some(bytes) = bytes.get(..end) else {
        return Ok(None);
    };
    let physical_marker = lp_utf16_bytes(PHYSICAL_MATERIAL_LIBRARY_ID)?;
    let legacy_marker = lp_utf16_bytes(APPEARANCE_LIBRARY_ID)?;
    let modern_marker = lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[0])?;
    let modern_trailer = lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[1])?;
    let mut candidate = None;
    for physical_at in find_all(bytes, start, end, &physical_marker) {
        let Some(prefix) = material_envelope_prefix(bytes, start, physical_at) else {
            continue;
        };
        let Some(token_at) = skip_zeros(bytes, physical_at + physical_marker.len(), end) else {
            continue;
        };
        let Some((physical_token, after_token)) = lp_utf16_bounded(bytes, token_at, 1..=256) else {
            continue;
        };
        if !is_physical_material_token(&physical_token) || after_token > end {
            continue;
        }
        let mut reference_at = after_token;
        let Some(brep_container_entity) = local_reference(bytes, &mut reference_at) else {
            continue;
        };
        let scene_node_entity = match local_reference_value(bytes, &mut reference_at) {
            Some(LocalReference::Null) => local_reference(bytes, &mut reference_at),
            Some(LocalReference::Target(target)) if target != 0 => Some(target),
            _ => None,
        };
        let Some(scene_node_entity) = scene_node_entity else {
            continue;
        };
        if !may_be_asset_manager(entity_types, prefix.asset_manager)
            || entity_types
                .get(&brep_container_entity)
                .is_none_or(|(guid, version)| {
                    !guid.eq_ignore_ascii_case(BREP_CONTAINER_TYPE_GUID)
                        || *version != BREP_CONTAINER_TYPE_VERSION
                })
            || !valid_body_scene_node(
                entity_suffix,
                prefix.node_guid.as_deref(),
                scene_node_entity,
                nodes,
            )
            || entity_types
                .get(&scene_node_entity)
                .is_none_or(|(guid, version)| {
                    !guid.eq_ignore_ascii_case(BODY_SCENE_NODE_TYPE_GUID)
                        || *version != BODY_SCENE_NODE_TYPE_VERSION
                })
        {
            continue;
        }
        let Some((body_name, after_name)) = lp_utf16_bounded(bytes, reference_at, 0..=256) else {
            continue;
        };
        let Some(visual_at) = record_tail_visual_offset(bytes, after_name, end, |at| {
            repeated_reference_len(bytes, at, prefix.asset_manager)
        }) else {
            continue;
        };
        let Some((visual_guid, after_visual)) = lp_visual_token(bytes, visual_at) else {
            continue;
        };
        let Ok(visual_guid) = crate::records::references::DesignVisualToken::try_from(visual_guid)
        else {
            continue;
        };
        let Some(visual_marker_at) = skip_zeros(bytes, after_visual, end) else {
            continue;
        };
        let (after_visual_marker, legacy) = if bytes
            .get(visual_marker_at..visual_marker_at + legacy_marker.len())
            == Some(legacy_marker.as_slice())
        {
            (visual_marker_at + legacy_marker.len(), true)
        } else if bytes.get(visual_marker_at..visual_marker_at + physical_marker.len())
            == Some(physical_marker.as_slice())
        {
            (visual_marker_at + physical_marker.len(), true)
        } else if bytes.get(visual_marker_at..visual_marker_at + modern_marker.len())
            == Some(modern_marker.as_slice())
        {
            let Some(trailer_at) = skip_zeros(bytes, visual_marker_at + modern_marker.len(), end)
            else {
                continue;
            };
            if bytes.get(trailer_at..trailer_at + modern_trailer.len())
                != Some(modern_trailer.as_slice())
            {
                continue;
            }
            (trailer_at + modern_trailer.len(), false)
        } else {
            continue;
        };
        let visual_preset = if legacy {
            if let Some(at) = skip_zeros(bytes, after_visual_marker, end) {
                lp_utf16_bounded(bytes, at, 1..=256)
                    .and_then(|(value, _)| value.starts_with("Prism").then_some((at, value)))
            } else {
                None
            }
        } else {
            None
        };
        if candidate.is_some() {
            return Ok(None);
        }
        candidate = Some(PresentationMaterial {
            node_guid: prefix.node_guid,
            rgba: prefix.rgba,
            physical_guid: Some(prefix.physical_guid),
            body_name: (!body_name.is_empty()).then_some(body_name),
            physical_token,
            physical_token_offset: u64_from_index(token_at + 4),
            visual_guid,
            visual_guid_offset: u64_from_index(visual_at + 4),
            visual_preset: visual_preset.map(|(at, value)| crate::records::identity::Located {
                value,
                offset: u64_from_index(at + 4),
            }),
        });
    }
    Ok(candidate)
}

/// Parse the material envelope of a body-presentation owner whose indexed
/// head stores no component-qualified entity ID.
fn bare_presentation_material(
    bytes: &[u8],
    start: usize,
    end: usize,
    entity_suffix: u64,
    entity_types: &HashMap<u64, (&str, u32)>,
    nodes: &[BrowserNodeRecord],
) -> Result<Option<PresentationMaterial>, CodecError> {
    let Some(bytes) = bytes.get(..end) else {
        return Ok(None);
    };
    let marker = lp_utf16_bytes(BODY_PRESENTATION_MATERIAL_ENVELOPE_ID)?
        .into_iter()
        .chain(lp_utf16_bytes(PHYSICAL_MATERIAL_LIBRARY_ID)?)
        .collect::<Vec<_>>();
    let modern_marker = lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[0])?;
    let modern_trailer = lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[1])?;
    let mut candidate = None;
    for marker_at in find_all(bytes, start, end, &marker) {
        let Some(token_at) = skip_zeros(bytes, marker_at + marker.len(), end) else {
            continue;
        };
        let Some((physical_token, after_token)) = lp_utf16_bounded(bytes, token_at, 1..=256) else {
            continue;
        };
        if !is_physical_material_token(&physical_token) {
            continue;
        }

        let mut physical_reference_at = after_token;
        if local_reference(bytes, &mut physical_reference_at).is_none() {
            continue;
        }
        let Some(node_guid_at) = skip_zeros(bytes, physical_reference_at, end) else {
            continue;
        };
        let Some((node_guid, after_node_guid)) =
            lp_utf16_bounded(bytes, node_guid_at, GUID_LEN..=GUID_LEN)
        else {
            continue;
        };
        if !is_guid_prefix(&node_guid) {
            continue;
        }
        let mut node_reference_at = after_node_guid;
        let Some(node_entity) = local_reference(bytes, &mut node_reference_at) else {
            continue;
        };
        if !valid_body_scene_node(entity_suffix, Some(&node_guid), node_entity, nodes) {
            continue;
        }

        let mut body_name = None;
        let mut after_name = None;
        if let Some(name_at) = skip_zeros(bytes, node_reference_at, end) {
            if let Some((name, end)) = lp_utf16_bounded(bytes, name_at, 1..=256) {
                body_name = Some(name);
                after_name = Some(end);
            }
        }
        let mut visual_offsets = [Some(node_reference_at), after_name]
            .into_iter()
            .flatten()
            .filter_map(|name_end| {
                record_tail_visual_offset(bytes, name_end, end, |at| {
                    asset_manager_reference(bytes, at)
                        .filter(|target| may_be_asset_manager(entity_types, *target))
                        .map(|_| LOCAL_REFERENCE_LEN)
                })
            });
        let Some(visual_at) = visual_offsets.next() else {
            continue;
        };
        if visual_offsets.any(|offset| offset != visual_at) {
            continue;
        }
        let Some((visual_guid, after_visual)) = lp_visual_token(bytes, visual_at) else {
            continue;
        };
        let Ok(visual_guid) = crate::records::references::DesignVisualToken::try_from(visual_guid)
        else {
            continue;
        };
        let Some(marker_at) = skip_zeros(bytes, after_visual, end) else {
            continue;
        };
        if bytes.get(marker_at..marker_at + modern_marker.len()) != Some(modern_marker.as_slice()) {
            continue;
        }
        let Some(trailer_at) = skip_zeros(bytes, marker_at + modern_marker.len(), end) else {
            continue;
        };
        if bytes.get(trailer_at..trailer_at + modern_trailer.len())
            != Some(modern_trailer.as_slice())
        {
            continue;
        }
        if candidate.is_some() {
            return Ok(None);
        }
        candidate = Some(PresentationMaterial {
            node_guid: Some(node_guid),
            rgba: None,
            physical_guid: None,
            body_name,
            physical_token,
            physical_token_offset: u64_from_index(token_at + 4),
            visual_guid,
            visual_guid_offset: u64_from_index(visual_at + 4),
            visual_preset: None,
        });
    }
    Ok(candidate)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalReference {
    Null,
    Target(u64),
}

fn local_reference_value(bytes: &[u8], at: &mut usize) -> Option<LocalReference> {
    let reference = take_reference(bytes, at)?;
    match reference {
        crate::bytes::Reference::Null => Some(LocalReference::Null),
        crate::bytes::Reference::Local { target, .. } => Some(LocalReference::Target(target)),
        _ => None,
    }
}

fn local_reference(bytes: &[u8], at: &mut usize) -> Option<u64> {
    match local_reference_value(bytes, at)? {
        LocalReference::Target(target) if target != 0 => Some(target),
        LocalReference::Null | LocalReference::Target(_) => None,
    }
}

/// The length of the `01` marker and the significant bytes of `target` that
/// open a reference to it at `at`. The zero bytes of the reference belong to
/// the padding after it.
fn repeated_reference_len(bytes: &[u8], at: usize, target: u32) -> Option<usize> {
    let target_bytes = target.to_le_bytes();
    let significant = target_bytes.iter().rposition(|byte| *byte != 0)? + 1;
    let (marker, stored) = bytes.get(at..)?.get(..=significant)?.split_first()?;
    (*marker == 1 && stored == &target_bytes[..significant]).then_some(1 + significant)
}

/// The offset of the visual token after a record tail: padding that can end in
/// f32 opacity `1`, the asset-manager reference that `reference_len` accepts,
/// and zero bytes.
fn record_tail_visual_offset(
    bytes: &[u8],
    name_end: usize,
    end: usize,
    reference_len: impl Fn(usize) -> Option<usize>,
) -> Option<usize> {
    const OPACITY_ONE: [u8; 4] = 1.0f32.to_le_bytes();
    for marker_at in (name_end..end).take(40) {
        let Some(len) = reference_len(marker_at) else {
            continue;
        };
        let gap = bytes.get(name_end..marker_at)?;
        let zeros_only = gap.iter().all(|byte| *byte == 0);
        let opacity_tail = gap.len() >= OPACITY_ONE.len()
            && gap[gap.len() - OPACITY_ONE.len()..] == OPACITY_ONE
            && gap[..gap.len() - OPACITY_ONE.len()]
                .iter()
                .all(|byte| *byte == 0);
        if zeros_only || opacity_tail {
            return skip_zeros_capped(bytes, marker_at + len, end, 12);
        }
    }
    None
}

fn find_all<'a>(
    bytes: &'a [u8],
    start: usize,
    end: usize,
    needle: &'a [u8],
) -> impl Iterator<Item = usize> + 'a {
    let range = bytes.get(start..end).unwrap_or_default();
    memchr::memmem::find_iter(range, needle).map(move |offset| start + offset)
}

fn skip_zeros(bytes: &[u8], start: usize, end: usize) -> Option<usize> {
    skip_zeros_capped(bytes, start, end, MAX_ENVELOPE_GAP)
}

fn skip_zeros_capped(bytes: &[u8], start: usize, end: usize, cap: usize) -> Option<usize> {
    let mut at = start;
    while at < end && at - start < cap && bytes.get(at) == Some(&0) {
        at += 1;
    }
    (at <= end && (at == end || bytes.get(at) != Some(&0))).then_some(at)
}

fn preceding_lp_utf16(bytes: &[u8], start: usize, marker_at: usize) -> Option<(usize, String)> {
    let mut candidate = None;
    for gap in 0..=MAX_ENVELOPE_GAP {
        let Some(end) = marker_at.checked_sub(gap) else {
            continue;
        };
        if end < start
            || bytes
                .get(end..marker_at)
                .is_none_or(|padding| padding.iter().any(|byte| *byte != 0))
        {
            continue;
        }
        for at in (start..end).rev().take(4 + 256 * 2).rev() {
            let Some(count) =
                View::u32_le_at(bytes, at).and_then(|count| usize::try_from(count).ok())
            else {
                continue;
            };
            if !(1..=256).contains(&count)
                || at.checked_add(4).and_then(|start| {
                    count
                        .checked_mul(2)
                        .and_then(|bytes| start.checked_add(bytes))
                }) != Some(end)
            {
                continue;
            }
            let Some((value, _)) = lp_utf16_bounded(bytes, at, 1..=256) else {
                continue;
            };
            if candidate.is_some() {
                return None;
            }
            candidate = Some((at, value));
        }
    }
    candidate
}

pub(crate) fn is_default_body_name(name: &str) -> bool {
    name == "Body"
        || name
            .strip_prefix("Body")
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
}

pub(crate) fn collect_body_presentation_names(
    stream: &str,
    presentations: &[BodyPresentation],
    stream_entity_names: &mut std::collections::BTreeMap<(String, u64), Option<String>>,
) {
    for presentation in presentations {
        let Some(name) = presentation.name.as_deref() else {
            continue;
        };
        if name.trim().is_empty()
            || name.chars().any(char::is_control)
            || is_default_body_name(name)
        {
            continue;
        }
        match stream_entity_names.entry((stream.to_owned(), presentation.entity_suffix)) {
            std::collections::btree_map::Entry::Vacant(v) => {
                v.insert(Some(name.to_string()));
            }
            std::collections::btree_map::Entry::Occupied(mut o) => {
                if o.get().as_deref() != Some(name) {
                    o.insert(None);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{
        body_presentations, browser_node_records, presentation_scene_node_guids,
        BodyPresentationOwner,
    };
    use crate::bytes::lp_utf16_bytes;
    use crate::design::test_support::{design_type, primary_record};
    use crate::records::entity_header::{DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION};
    use crate::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID,
        BODY_PRESENTATION_MATERIAL_ENVELOPE_ID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, BROWSER_NODE_BASE_TYPE_GUID,
        BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, MODERN_APPEARANCE_LIBRARY_IDS,
        PHYSICAL_MATERIAL_LIBRARY_ID, PROTEIN_ASSET_MANAGER_TYPE_GUID,
    };
    use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};

    /// A plain same-segment reference to asset-manager record 1.
    const SCENE_NODE_TAIL: [u8; 11] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    fn bare_presentation_material(
        bytes: &[u8],
        start: usize,
        end: usize,
        entity_suffix: u64,
    ) -> Option<super::PresentationMaterial> {
        super::bare_presentation_material(bytes, start, end, entity_suffix, &HashMap::new(), &[])
            .unwrap()
    }

    #[test]
    fn presentation_utf16_text_decodes_exact_text() {
        let text = "A雪𐍈";
        let mut bytes = Vec::new();
        lp_utf16(&mut bytes, text);
        let decoded = crate::bytes::lp_utf16_bounded(&bytes, 0, 1..=256).unwrap();
        assert_eq!(decoded.0, text);
        assert_eq!(decoded.1, bytes.len());

        let invalid = [1, 0, 0, 0, 0, 0xd8];
        assert!(crate::bytes::lp_utf16_bounded(&invalid, 0, 1..=256).is_none());
    }

    #[test]
    fn browser_node_records_decode_one_node() {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&43_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, "11111111-2222-8333-A444-555555555555");
        bytes.extend_from_slice(&[0, 1, 1]);
        bytes.extend_from_slice(&42_u64.to_le_bytes());
        let meta = crate::metastream::MetaStream {
            types: vec![design_type(
                BROWSER_NODE_TYPE_GUID,
                Some(BROWSER_NODE_BASE_TYPE_GUID),
                BROWSER_NODE_TYPE_VERSION,
                DESIGN_MODULE_FUSION,
                vec![43],
            )],
            records: vec![primary_record(43, 0)],
            secondary_records: Vec::new(),
        };
        let nodes = browser_node_records(&bytes, &meta).unwrap();
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].entity_suffix, 42);
    }

    /// Append a browser-node record of class `class_tag` whose GUID is
    /// followed by `tail` and the owning entity suffix.
    fn push_browser_node(
        bytes: &mut Vec<u8>,
        class_tag: &str,
        record_index: u32,
        guid: &str,
        tail: [u8; 3],
    ) {
        lp_ascii(bytes, class_tag);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(bytes, guid);
        bytes.extend_from_slice(&tail);
        bytes.extend_from_slice(&u64::from(record_index - 1).to_le_bytes());
    }

    #[test]
    fn a_browser_node_guid_that_two_frames_store_joins_no_suffix() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let suffixes = |second: Option<(&str, [u8; 3], u32)>| {
            let mut bytes = Vec::new();
            push_browser_node(&mut bytes, "256", 43, GUID, [0, 1, 1]);
            let mut types = vec![design_type(
                BROWSER_NODE_TYPE_GUID,
                Some(BROWSER_NODE_BASE_TYPE_GUID),
                BROWSER_NODE_TYPE_VERSION,
                DESIGN_MODULE_FUSION,
                vec![43],
            )];
            let mut records = vec![primary_record(43, 0)];
            if let Some((guid, tail, version)) = second {
                records.push(primary_record(44, bytes.len()));
                if version == BROWSER_NODE_TYPE_VERSION {
                    types[0] = design_type(
                        BROWSER_NODE_TYPE_GUID,
                        Some(BROWSER_NODE_BASE_TYPE_GUID),
                        version,
                        DESIGN_MODULE_FUSION,
                        vec![43, 44],
                    );
                    push_browser_node(&mut bytes, "256", 44, guid, tail);
                } else {
                    types.push(design_type(
                        BROWSER_NODE_TYPE_GUID,
                        Some(BROWSER_NODE_BASE_TYPE_GUID),
                        version,
                        DESIGN_MODULE_FUSION,
                        vec![44],
                    ));
                    push_browser_node(&mut bytes, "257", 44, guid, tail);
                }
            }
            let meta = crate::metastream::MetaStream {
                types,
                records,
                secondary_records: Vec::new(),
            };
            super::browser_node_suffixes(&bytes, &meta)
                .unwrap()
                .get(&GUID.to_ascii_lowercase())
                .copied()
        };
        let lower = GUID.to_ascii_lowercase();
        let other = "66666666-2222-8333-A444-555555555555";
        assert_eq!(suffixes(None), Some(Some(42)));
        assert_eq!(
            suffixes(Some((other, [0, 1, 1], BROWSER_NODE_TYPE_VERSION))),
            Some(Some(42))
        );
        assert_eq!(
            suffixes(Some(("short", [0, 1, 1], BROWSER_NODE_TYPE_VERSION + 1))),
            None
        );
        for second in [
            (lower.as_str(), [0, 1, 1], BROWSER_NODE_TYPE_VERSION),
            (lower.as_str(), [1, 0, 1], BROWSER_NODE_TYPE_VERSION),
            (lower.as_str(), [0, 1, 1], BROWSER_NODE_TYPE_VERSION + 1),
        ] {
            assert_eq!(suffixes(Some(second)), Some(None), "{second:?}");
        }
    }

    #[test]
    fn a_browser_node_guid_names_the_entity_of_its_typed_records() {
        const GUID: &str = "AAAAAAAA-BBBB-8CCC-9DDD-EEEEEEEEEEEE";
        const OTHER_TYPE: &str = "B1E5B971-C007-48C9-8FF5-F4CCD91F87A4";
        let current = BROWSER_NODE_TYPE_VERSION;
        let guids = |type_guid: &'static str, version, lead: &[u8], tail: &[u8]| {
            let mut bytes = Vec::new();
            push_browser_node(&mut bytes, "256", 43, GUID, [0, 1, 1]);
            let second = primary_record(50, bytes.len());
            lp_ascii(&mut bytes, "257");
            bytes.extend_from_slice(&50u32.to_le_bytes());
            bytes.extend_from_slice(lead);
            lp_utf16(&mut bytes, GUID);
            bytes.extend_from_slice(tail);
            let next = primary_record(60, bytes.len());
            bytes.extend_from_slice(&[1; 16]);
            let node_type = |guid, version, entity| {
                let base = Some(BROWSER_NODE_BASE_TYPE_GUID);
                design_type(guid, base, version, DESIGN_MODULE_FUSION, vec![entity])
            };
            let meta = crate::metastream::MetaStream {
                types: vec![
                    node_type(BROWSER_NODE_TYPE_GUID, current, 43),
                    node_type(type_guid, version, 50),
                ],
                records: vec![primary_record(43, 0), second, next],
                secondary_records: Vec::new(),
            };
            let nodes = super::browser_node_guids(&bytes, &meta).unwrap();
            let guid = GUID.to_ascii_lowercase();
            (nodes.named.get(&guid).copied(), nodes.every[&guid])
        };
        let node = BROWSER_NODE_TYPE_GUID;
        let tail = |form: [u8; 3], suffix: u64| [&form[..], &suffix.to_le_bytes()].concat();
        let zeros = [0; 31];
        let mut text = zeros[..10].to_vec();
        lp_utf16(&mut text, "A text that has thirty-six code unit");
        let plain = &zeros[..10];
        let (same, other) = (tail([0, 1, 1], 42), tail([0, 1, 1], 49));
        let mut before_unindexed_record = same.clone();
        lp_ascii(&mut before_unindexed_record, "258");
        lp_utf16(&mut before_unindexed_record, GUID);
        before_unindexed_record.extend_from_slice(&other);
        assert_eq!(
            guids(node, current, plain, &tail([1, 1, 1], 49)),
            (None, None)
        );
        for (version, lead) in [
            (current + 1, plain),
            (current, &zeros[..14]),
            (current, &zeros[..]),
            (current, &text[..]),
        ] {
            let read = guids(node, version, lead, &other);
            assert_eq!(read, (None, None), "{version} {lead:?}");
        }
        let unmarked = guids(node, current, plain, &tail([0, 0, 1], 49));
        assert_eq!(unmarked, (Some(42), None));
        for unread in [
            tail([2, 1, 1], 42),
            tail([2, 1, 0], 42),
            tail([0, 2, 1], 42),
            tail([0, 2, 0], 42),
            tail([0, 1, 2], 42),
            vec![],
            vec![0, 1],
            vec![0, 1, 1],
            same[..10].to_vec(),
        ] {
            let read = guids(node, current + 1, plain, &unread);
            assert_eq!(read, (Some(42), None), "{unread:?}");
        }
        for (type_guid, lead, tail) in [
            (OTHER_TYPE, plain, other),
            (node, plain, tail([0, 1, 0], 49)),
            (node, plain, tail([0, 1, 1], 0)),
            (node, plain, same.clone()),
            (node, plain, before_unindexed_record),
            (node, &zeros[..14], same),
        ] {
            assert_eq!(
                guids(type_guid, current, lead, &tail),
                (Some(42), Some(42)),
                "{type_guid} {lead:?} {tail:?}"
            );
        }
    }

    #[test]
    fn typed_presentation_joins_its_exact_browser_node() {
        let guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        for suffixes in [1, 30] {
            typed_presentation_reads(&format!("{guid}{}", "_Post2015".repeat(suffixes)));
        }
    }

    fn typed_presentation_reads(visual_guid: &str) {
        let body_tag = 256u32;
        let node_tag = 257u32;
        let entity = (1u64 << 40) + 42;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Body");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }
        let node_start = bytes.len();
        lp_ascii(&mut bytes, &node_tag.to_string());
        bytes.extend_from_slice(&43u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[0, 1, 1]);
        bytes.extend_from_slice(&entity.to_le_bytes());

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BROWSER_NODE_TYPE_GUID,
                    Some(BROWSER_NODE_BASE_TYPE_GUID),
                    BROWSER_NODE_TYPE_VERSION,
                    DESIGN_MODULE_FUSION,
                    vec![43],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0), primary_record(43, node_start)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("typed primary frames");
        assert_eq!(presentations.len(), 1);
        let presentation = &presentations[0];
        assert_eq!(presentation.entity_suffix, entity);
        assert_eq!(
            presentation.owner,
            BodyPresentationOwner::Named {
                entity_id: crate::records::identity::DesignEntityId::from_parts("0", entity),
                entity_id_offset: 25,
            }
        );
        assert_eq!(presentation.browser_node.as_ref().unwrap().guid, node_guid);
        let material = presentation.material.as_ref().unwrap();
        assert_eq!(material.node_guid.as_deref(), Some(node_guid));
        assert_eq!(material.physical_token, "PrismMaterial-001");
        assert_eq!(&*material.visual_guid, visual_guid);
        assert_eq!(material.visual_preset, None);
    }

    #[test]
    fn a_presentation_maps_to_its_one_scene_node_guid() {
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let frame = |entity: u64, tails: &[&[u8]]| {
            let mut bytes = Vec::new();
            lp_ascii(&mut bytes, "256");
            bytes.extend_from_slice(&entity.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
            lp_utf16(&mut bytes, &format!("0_{entity}"));
            for tail in tails {
                lp_utf16(&mut bytes, node_guid);
                bytes.extend_from_slice(tail);
                lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
                lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
            }
            bytes
        };
        let guids = |bytes: &[u8], entity: u64| {
            let meta = crate::metastream::MetaStream {
                types: vec![design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                )],
                records: vec![primary_record(entity, 0)],
                secondary_records: Vec::new(),
            };
            presentation_scene_node_guids(bytes, &meta).expect("typed primary frames")
        };
        let entity = (1u64 << 40) + 42;
        assert_eq!(
            guids(&frame(entity, &[&SCENE_NODE_TAIL]), entity),
            HashMap::from([(entity, node_guid.to_ascii_lowercase())])
        );
        let mut other_target = SCENE_NODE_TAIL;
        other_target[1] = 5;
        assert_eq!(
            guids(&frame(entity, &[&other_target]), entity),
            HashMap::from([(entity, node_guid.to_ascii_lowercase())])
        );
        let mut null_reference = SCENE_NODE_TAIL;
        null_reference[1] = 0;
        let mut malformed = SCENE_NODE_TAIL;
        malformed[5] = 1;
        for tails in [
            &[&SCENE_NODE_TAIL[..], &SCENE_NODE_TAIL[..]][..],
            &[&null_reference[..]],
            &[&malformed[..]],
            &[],
        ] {
            assert!(guids(&frame(entity, tails), entity).is_empty());
        }
    }

    #[test]
    fn presentation_refuses_an_unregistered_node_shaped_byte_run() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, "0_42");
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Body");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE");
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);
        lp_utf16(&mut bytes, "Prism-001");
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[0, 1, 1]);
        bytes.extend_from_slice(&entity.to_le_bytes());

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("typed body owner");
        assert_eq!(presentations.len(), 1);
        assert!(presentations[0].browser_node.is_none());
        assert_eq!(
            presentations[0]
                .material
                .as_ref()
                .and_then(|material| material
                    .visual_preset
                    .as_ref()
                    .map(|field| field.value.as_str())),
            Some("Prism-001")
        );
    }

    #[test]
    fn presentation_does_not_consume_the_next_primary_frame() {
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, "0_42");

        let next_start = bytes.len();
        lp_ascii(&mut bytes, "257");
        bytes.extend_from_slice(&99u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Body");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE");
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    "00000000-0000-0000-0000-000000000000",
                    None,
                    0,
                    "",
                    vec![99],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0), primary_record(99, next_start)],
            secondary_records: Vec::new(),
        };

        let presentations = body_presentations(&bytes, &meta).expect("exact body frame");
        let [presentation] = presentations.as_slice() else {
            panic!("one body presentation expected")
        };
        assert!(presentation.material.is_none());
    }

    #[test]
    fn browser_node_records_skip_other_typed_member_variants() {
        let record_index = 43u32;
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, "11111111-2222-8333-A444-555555555555");
        bytes.extend_from_slice(&[1, 0, 1]);
        bytes.extend_from_slice(&42u64.to_le_bytes());
        let meta = crate::metastream::MetaStream {
            types: vec![design_type(
                BROWSER_NODE_TYPE_GUID,
                Some(BROWSER_NODE_BASE_TYPE_GUID),
                BROWSER_NODE_TYPE_VERSION,
                DESIGN_MODULE_FUSION,
                vec![u64::from(record_index)],
            )],
            records: vec![primary_record(u64::from(record_index), 0)],
            secondary_records: Vec::new(),
        };

        assert!(browser_node_records(&bytes, &meta)
            .expect("typed alternate member")
            .is_empty());
    }

    #[test]
    fn bare_presentation_uses_its_typed_primary_owner_not_class_299() {
        let entity = 2_000u64;
        let node_record = 2_100u32;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut types = (0..44)
            .map(|_| {
                design_type(
                    "00000000-0000-0000-0000-000000000000",
                    None,
                    0,
                    "",
                    Vec::new(),
                )
            })
            .collect::<Vec<_>>();
        let body_tag = 300u32;
        let node_tag = 301u32;
        types.extend([
            design_type(
                BODY_PRESENTATION_TYPE_GUID,
                Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                BODY_PRESENTATION_TYPE_VERSION,
                DESIGN_MODULE_BODY,
                vec![entity],
            ),
            design_type(
                BROWSER_NODE_TYPE_GUID,
                Some(BROWSER_NODE_BASE_TYPE_GUID),
                BROWSER_NODE_TYPE_VERSION,
                DESIGN_MODULE_FUSION,
                vec![u64::from(node_record)],
            ),
        ]);

        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        lp_ascii(&mut bytes, "299");
        bytes.extend_from_slice(&999_999u64.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        lp_utf16(&mut bytes, BODY_PRESENTATION_MATERIAL_ENVELOPE_ID);
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        bytes.extend_from_slice(&[0; 4]);
        lp_utf16(&mut bytes, "PrismMaterial-018");
        push_reference_u64(&mut bytes, 1_900);
        bytes.push(0);
        lp_utf16(&mut bytes, node_guid);
        push_reference_u64(&mut bytes, entity + 1);
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let node_start = bytes.len();
        assert!(bare_presentation_material(&bytes, 15, node_start, entity).is_some());
        let trailer_len = lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[1])
            .expect("fixture UTF-16 code-unit count fits u32")
            .len();
        assert!(
            bare_presentation_material(&bytes, 15, node_start - trailer_len, entity,).is_none()
        );
        lp_ascii(&mut bytes, &node_tag.to_string());
        bytes.extend_from_slice(&node_record.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[0, 1, 1]);
        bytes.extend_from_slice(&entity.to_le_bytes());

        let meta = crate::metastream::MetaStream {
            types,
            records: vec![
                primary_record(entity, 0),
                primary_record(u64::from(node_record), node_start),
            ],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("exact primary owner frame");
        let [presentation] = presentations.as_slice() else {
            panic!("one bare body presentation expected")
        };
        assert_eq!(presentation.entity_suffix, entity);
        assert_eq!(presentation.owner, BodyPresentationOwner::Bare);
        assert_eq!(
            presentation
                .browser_node
                .as_ref()
                .map(|node| node.guid.as_str()),
            Some(node_guid)
        );
        let material = presentation.material.as_ref().expect("material envelope");
        assert_eq!(material.physical_token, "PrismMaterial-018");
        assert_eq!(&*material.visual_guid, visual_guid);
    }

    #[test]
    fn typed_presentation_extracts_custom_body_name() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Bottom");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].name.as_deref(), Some("Bottom"));
        assert_eq!(
            presentations[0]
                .material
                .as_ref()
                .unwrap()
                .body_name
                .as_deref(),
            Some("Bottom")
        );
    }

    #[test]
    fn bare_presentation_extracts_custom_body_name() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        lp_utf16(&mut bytes, BODY_PRESENTATION_MATERIAL_ENVELOPE_ID);
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        bytes.extend_from_slice(&[0; 4]);
        lp_utf16(&mut bytes, "PrismMaterial-018");
        push_reference_u64(&mut bytes, 1_900);
        bytes.push(0);
        lp_utf16(&mut bytes, node_guid);
        push_reference_u64(&mut bytes, entity + 1);
        bytes.extend_from_slice(&[0; 4]);
        lp_utf16(&mut bytes, "Plate");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let meta = crate::metastream::MetaStream {
            types: vec![design_type(
                BODY_PRESENTATION_TYPE_GUID,
                Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                BODY_PRESENTATION_TYPE_VERSION,
                DESIGN_MODULE_BODY,
                vec![entity],
            )],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("bare presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].name.as_deref(), Some("Plate"));
        assert_eq!(
            presentations[0]
                .material
                .as_ref()
                .unwrap()
                .body_name
                .as_deref(),
            Some("Plate")
        );
    }

    #[test]
    fn bare_presentation_accepts_any_non_null_asset_manager_reference() {
        let entity = 42u64;
        let material = |target: u64| {
            let mut bytes = Vec::new();
            lp_utf16(&mut bytes, BODY_PRESENTATION_MATERIAL_ENVELOPE_ID);
            lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
            lp_utf16(&mut bytes, "PrismMaterial-018");
            push_reference_u64(&mut bytes, 1_900);
            bytes.push(0);
            lp_utf16(&mut bytes, "11111111-2222-8333-A444-555555555555");
            push_reference_u64(&mut bytes, entity + 1);
            lp_utf16(&mut bytes, "Plate");
            bytes.extend_from_slice(&1.0f32.to_le_bytes());
            push_reference_u64(&mut bytes, target);
            bytes.push(0);
            lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE");
            for marker in MODERN_APPEARANCE_LIBRARY_IDS {
                lp_utf16(&mut bytes, marker);
            }
            bare_presentation_material(&bytes, 0, bytes.len(), entity)
        };
        assert_eq!(
            material(5).and_then(|material| material.body_name),
            Some("Plate".to_string())
        );
        assert_eq!(material(0), None);
    }

    #[test]
    fn typed_presentation_with_empty_name_yields_none() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].name, None);
        assert_eq!(presentations[0].material.as_ref().unwrap().body_name, None);
    }

    #[test]
    fn typed_presentation_rejects_mismatched_scene_node() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 2);
        lp_utf16(&mut bytes, "Plate");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 2],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }

    #[test]
    fn typed_presentation_accepts_resaved_scene_node() {
        let body_tag = 256u32;
        let browser_tag = 257u32;
        let entity = 42u64;
        let browser_record = u32::try_from(entity + 4).unwrap();
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-001");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 5);
        lp_utf16(&mut bytes, "Top");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(&mut bytes, marker);
        }

        let browser_offset = bytes.len();
        lp_ascii(&mut bytes, &browser_tag.to_string());
        bytes.extend_from_slice(&browser_record.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[0, 1, 1]);
        bytes.extend_from_slice(&entity.to_le_bytes());

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BROWSER_NODE_TYPE_GUID,
                    Some(BROWSER_NODE_BASE_TYPE_GUID),
                    BROWSER_NODE_TYPE_VERSION,
                    DESIGN_MODULE_FUSION,
                    vec![u64::from(browser_record)],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 5],
                ),
            ],
            records: vec![
                primary_record(entity, 0),
                primary_record(u64::from(browser_record), browser_offset),
            ],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].name.as_deref(), Some("Top"));
        assert!(presentations[0].material.is_some());
        assert!(presentations[0].browser_node.is_some());
    }

    #[test]
    fn typed_presentation_rejects_ambiguity() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));

        for name in ["CandidateA", "CandidateB"] {
            lp_utf16(&mut bytes, node_guid);
            bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555555");
            lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
            lp_utf16(&mut bytes, "PrismMaterial-001");
            push_reference_u64(&mut bytes, 7);
            bytes.push(0);
            push_reference_u64(&mut bytes, entity + 1);
            lp_utf16(&mut bytes, name);
            bytes.extend_from_slice(&1.0f32.to_le_bytes());
            bytes.extend_from_slice(&[1, 1]);
            lp_utf16(&mut bytes, visual_guid);
            for marker in MODERN_APPEARANCE_LIBRARY_IDS {
                lp_utf16(&mut bytes, marker);
            }
        }

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }

    #[test]
    fn presentation_reads_the_asset_manager_reference_at_both_positions() {
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let physical_guid = "99999999-8888-8777-A666-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        let reference = |target: u64| {
            let mut bytes = Vec::new();
            push_reference_u64(&mut bytes, target);
            bytes
        };
        let decode = |head: &[u8], tail: &[u8], asset_manager_type: &str| {
            let mut bytes = Vec::new();
            lp_ascii(&mut bytes, "256");
            bytes.extend_from_slice(&entity.to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
            lp_utf16(&mut bytes, &format!("0_{entity}"));
            lp_utf16(&mut bytes, node_guid);
            bytes.extend_from_slice(head);
            lp_utf16(&mut bytes, physical_guid);
            lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
            lp_utf16(&mut bytes, "PrismMaterial-018");
            push_reference_u64(&mut bytes, 7);
            bytes.push(0);
            push_reference_u64(&mut bytes, entity + 1);
            lp_utf16(&mut bytes, "Plate");
            bytes.extend_from_slice(&1.0f32.to_le_bytes());
            bytes.extend_from_slice(tail);
            bytes.push(0);
            lp_utf16(&mut bytes, visual_guid);
            lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);
            let meta = crate::metastream::MetaStream {
                types: vec![
                    design_type(
                        BODY_PRESENTATION_TYPE_GUID,
                        Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                        BODY_PRESENTATION_TYPE_VERSION,
                        DESIGN_MODULE_BODY,
                        vec![entity],
                    ),
                    design_type(
                        BREP_CONTAINER_TYPE_GUID,
                        None,
                        BREP_CONTAINER_TYPE_VERSION,
                        "",
                        vec![7],
                    ),
                    design_type(
                        BODY_SCENE_NODE_TYPE_GUID,
                        None,
                        BODY_SCENE_NODE_TYPE_VERSION,
                        "",
                        vec![entity + 1],
                    ),
                    design_type(asset_manager_type, None, 0, "", vec![5]),
                ],
                records: vec![primary_record(entity, 0)],
                secondary_records: Vec::new(),
            };
            let mut presentations = body_presentations(&bytes, &meta).expect("body frame");
            presentations.pop().expect("one body presentation").material
        };
        for target in [1, 5, 0x105] {
            let material = decode(
                &reference(target),
                &reference(target),
                PROTEIN_ASSET_MANAGER_TYPE_GUID,
            )
            .expect("material");
            assert_eq!(material.body_name.as_deref(), Some("Plate"));
            assert_eq!(material.physical_guid.as_deref(), Some(physical_guid));
            assert_eq!(material.physical_token, "PrismMaterial-018");
            assert_eq!(&*material.visual_guid, visual_guid);
        }
        let mut malformed = reference(5);
        malformed[5] = 1;
        for (head, tail) in [
            (reference(0), reference(0)),
            (malformed.clone(), reference(5)),
            (reference(5), reference(0)),
            (reference(5), reference(1)),
            (reference(5), malformed),
        ] {
            assert_eq!(decode(&head, &tail, PROTEIN_ASSET_MANAGER_TYPE_GUID), None);
        }
        assert_eq!(
            decode(&reference(5), &reference(5), BODY_SCENE_NODE_TYPE_GUID),
            None
        );
    }

    #[test]
    fn rgba_prefixed_named_presentation_extracts_material_and_display_name() {
        let entity = 24u64;
        let physical_guid = "99999999-8888-8777-A666-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        for channel in [0.25_f32, 0.5_f32, 0.75_f32, 1.0_f32] {
            bytes.extend_from_slice(&channel.to_le_bytes());
        }
        bytes.extend_from_slice(&SCENE_NODE_TAIL);
        lp_utf16(&mut bytes, physical_guid);
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-018");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Chassis");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);
        lp_utf16(&mut bytes, "Prism-256");

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("RGBA named presentation");
        assert_eq!(presentations.len(), 1);
        let presentation = &presentations[0];
        assert_eq!(presentation.name.as_deref(), Some("Chassis"));
        assert!(matches!(
            presentation.owner,
            BodyPresentationOwner::Named { .. }
        ));
        let material = presentation.material.as_ref().expect("material");
        assert_eq!(material.node_guid, None);
        assert_eq!(
            material.rgba,
            cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0)
        );
        assert_eq!(material.physical_guid.as_deref(), Some(physical_guid));
        assert_eq!(material.physical_token, "PrismMaterial-018");
        assert_eq!(&*material.visual_guid, visual_guid);
        assert_eq!(
            material.visual_preset.as_ref().map(|p| p.value.as_str()),
            Some("Prism-256")
        );
    }

    #[test]
    fn rgba_prefixed_bare_presentation_extracts_material() {
        let entity = 26u64;
        let physical_guid = "99999999-8888-8777-A666-555555555556";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEF";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&entity.to_le_bytes());
        for channel in [0.125_f32, 0.25_f32, 0.375_f32, 1.0_f32] {
            bytes.extend_from_slice(&channel.to_le_bytes());
        }
        bytes.extend_from_slice(&SCENE_NODE_TAIL);
        lp_utf16(&mut bytes, physical_guid);
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-033");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "Cover");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, visual_guid);
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("RGBA bare presentation");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].owner, BodyPresentationOwner::Bare);
        assert_eq!(presentations[0].name.as_deref(), Some("Cover"));
        let material = presentations[0].material.as_ref().expect("material");
        assert_eq!(
            material.rgba,
            cadmpeg_ir::topology::Color::new(0.125, 0.25, 0.375, 1.0)
        );
        assert_eq!(material.physical_guid.as_deref(), Some(physical_guid));
    }

    #[test]
    fn rgba_prefixed_presentation_rejects_out_of_range_channels() {
        let entity = 28u64;
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        for channel in [1.5_f32, 0.5_f32, 0.5_f32, 1.0_f32] {
            bytes.extend_from_slice(&channel.to_le_bytes());
        }
        bytes.extend_from_slice(&SCENE_NODE_TAIL);
        lp_utf16(&mut bytes, "99999999-8888-8777-A666-555555555557");
        lp_utf16(&mut bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(&mut bytes, "PrismMaterial-018");
        push_reference_u64(&mut bytes, 7);
        bytes.push(0);
        push_reference_u64(&mut bytes, entity + 1);
        lp_utf16(&mut bytes, "InvalidRgba");
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
        lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEE1");
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);

        let meta = crate::metastream::MetaStream {
            types: vec![
                design_type(
                    BODY_PRESENTATION_TYPE_GUID,
                    Some(BODY_PRESENTATION_BASE_TYPE_GUID),
                    BODY_PRESENTATION_TYPE_VERSION,
                    DESIGN_MODULE_BODY,
                    vec![entity],
                ),
                design_type(
                    BREP_CONTAINER_TYPE_GUID,
                    None,
                    BREP_CONTAINER_TYPE_VERSION,
                    "",
                    vec![7],
                ),
                design_type(
                    BODY_SCENE_NODE_TYPE_GUID,
                    None,
                    BODY_SCENE_NODE_TYPE_VERSION,
                    "",
                    vec![entity + 1],
                ),
            ],
            records: vec![primary_record(entity, 0)],
            secondary_records: Vec::new(),
        };
        let presentations = body_presentations(&bytes, &meta).expect("invalid RGBA presentation");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }
}
