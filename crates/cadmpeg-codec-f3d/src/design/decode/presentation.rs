// SPDX-License-Identifier: Apache-2.0
//! Parse typed Design body-presentation and browser-node records.

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;

use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
#[cfg(test)]
use crate::design::decode::meta::typed_primary_frames;
use crate::design::decode::meta::{
    scan_design_primary_frames, scan_typed_primary_frames, typed_primary_frames_from,
    TypedPrimaryFrame,
};
use crate::design::decode::sketch::{
    parse_genesis_entity_header, parse_settled_entity_header, NamedEntityHeader,
};
use cadmpeg_f3d_native::bytes::{
    is_guid_prefix, local_reference_target, lp_utf16_bytes, take_reference,
};

use cadmpeg_f3d_native::records::entity_header::{DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION};
use cadmpeg_f3d_native::records::presentation::{
    is_physical_material_token, lp_visual_token, APPEARANCE_LIBRARY_ID,
    BODY_PRESENTATION_BASE_TYPE_GUID, BODY_PRESENTATION_MATERIAL_ENVELOPE_ID,
    BODY_PRESENTATION_TYPE_GUID, BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID,
    BODY_SCENE_NODE_TYPE_VERSION, BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION,
    BROWSER_NODE_BASE_TYPE_GUID, BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, GUID_LEN,
    MODERN_APPEARANCE_LIBRARY_IDS, PHYSICAL_MATERIAL_LIBRARY_ID, PROTEIN_ASSET_MANAGER_TYPE_GUID,
};

// resource-cap: MAX_ENVELOPE_GAP = 1
const MAX_ENVELOPE_GAP: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserNodeRecord {
    pub(super) record_index: u32,
    guid: String,
    pub(super) entity_suffix: u64,
    pub(super) hidden_offset: u64,
    pub(super) hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PresentationMaterial {
    node_guid: Option<String>,
    pub(crate) rgba: Option<cadmpeg_ir::topology::Color>,
    pub(crate) physical_guid: Option<String>,
    pub(crate) body_name: Option<String>,
    pub(crate) physical_token: String,
    pub(crate) physical_token_offset: u64,
    pub(crate) visual_guid: cadmpeg_f3d_native::records::references::DesignVisualToken,
    pub(crate) visual_guid_offset: u64,
    pub(crate) visual_preset: Option<cadmpeg_f3d_native::records::identity::Located<String>>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BodyPresentation {
    pub(crate) byte_offset: u64,
    pub(crate) entity_suffix: u64,
    pub(crate) name: Option<String>,
    pub(crate) owner: BodyPresentationOwner,
    pub(crate) browser_node: Option<BrowserNodeRecord>,
    pub(crate) material: Option<PresentationMaterial>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BodyPresentationOwner {
    Named {
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId,
        entity_id_offset: u64,
    },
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BrowserNodePayload {
    pub(crate) guid: String,
    pub(crate) hidden: bool,
    pub(crate) hidden_offset: usize,
    pub(crate) entity_suffix: u64,
    pub(crate) creating_scope: Option<u64>,
    pub(crate) end_offset: usize,
}

/// Parses a Fusion browser-node payload starting at its LP-UTF16 GUID offset
/// `guid_at`: 36-unit hyphenated GUID, `[hidden @ (0 | 1), flag2 @ (0 | 1)]`,
/// local body-entity reference, and optional local creating-scope reference.
/// Files that cadmpeg 0.7.17 and older wrote end the body-entity reference
/// after its target.
pub(crate) fn parse_browser_node_from_guid(
    bytes: &[u8],
    guid_at: usize,
) -> Option<BrowserNodePayload> {
    let (guid, after_guid) = lp_utf16_bounded(bytes, guid_at, GUID_LEN..=GUID_LEN)?;
    if !is_guid_prefix(&guid) {
        return None;
    }
    let mut cursor = after_guid.checked_add(2)?;
    let &[hidden @ (0 | 1), 0 | 1] = bytes.get(after_guid..cursor)? else {
        return None;
    };
    let entity_suffix = if let Some(reference) = take_reference(bytes, &mut cursor) {
        reference.into_local()?.0
    } else {
        let target = View::u64_le_at(bytes, cursor + 1).filter(|_| bytes[cursor] == 1)?;
        cursor += 9;
        target
    };
    let mut end_offset = cursor;
    let creating_scope = take_reference(bytes, &mut cursor)
        .and_then(cadmpeg_f3d_native::bytes::Reference::into_local)
        .map(|(scope, _)| {
            end_offset = cursor;
            scope
        });
    Some(BrowserNodePayload {
        guid,
        hidden: hidden == 1,
        hidden_offset: after_guid,
        entity_suffix,
        creating_scope,
        end_offset,
    })
}

/// Parses a framed Fusion browser-node primary record payload, verifying the
/// ten-zero prefix before offset 21 and decoding the GUID, flags, and local
/// references through [`parse_browser_node_from_guid`].
pub(crate) fn parse_browser_node_payload(record: &[u8]) -> Option<BrowserNodePayload> {
    use crate::layout::combine_body_node_prefix as node_prefix;
    if record.get(node_prefix::ZERO_RUN_10..node_prefix::GUID_CODE_UNIT_COUNT) != Some(&[0; 10]) {
        return None;
    }
    parse_browser_node_from_guid(record, node_prefix::GUID_CODE_UNIT_COUNT)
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
                .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str)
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
        let Some(payload) = parse_browser_node_payload(record) else {
            if let Some((guid, after_guid)) = browser_node_guid(record) {
                if is_guid_prefix(&guid) && record.get(after_guid).is_some_and(|&flag| flag > 1) {
                    return Err(crate::design::text::malformed_design(format_args!(
                        "F3D Design browser-node entity {} has an invalid hidden flag",
                        frame.entity_id
                    )));
                }
            }
            continue;
        };

        out.push(BrowserNodeRecord {
            record_index,
            guid: payload.guid,
            entity_suffix: payload.entity_suffix,
            hidden_offset: u64_from_index(frame.start + payload.hidden_offset),
            hidden: payload.hidden,
        });
    }
    Ok(out)
}

/// The LP-UTF16 GUID that a browser-node record stores after its ten zero
/// bytes, and the offset after it.
fn browser_node_guid(record: &[u8]) -> Option<(String, usize)> {
    lp_utf16_bounded(record, 21, GUID_LEN..=GUID_LEN)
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

const LOCAL_REFERENCE_LEN: usize = 11;

fn asset_manager_reference(bytes: &[u8], at: usize) -> Option<u32> {
    local_reference_target(bytes, at, false).filter(|target| *target != 0)
}

fn may_be_asset_manager(entity_types: &HashMap<u64, (&str, u32)>, target: u32) -> bool {
    entity_types
        .get(&u64::from(target))
        .is_none_or(|(guid, _)| guid.eq_ignore_ascii_case(PROTEIN_ASSET_MANAGER_TYPE_GUID))
}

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
    let mut frames = HashMap::<String, Option<()>>::new();
    for frame in typed_frames {
        let Some((guid, _)) = browser_node_guid(&bytes[frame.start..frame.end]) else {
            return Ok(HashMap::new());
        };
        cadmpeg_core::decode::insert_unique(&mut frames, guid.to_ascii_lowercase(), ());
    }
    Ok(browser_node_records_from_frames(bytes, typed_frames)?
        .into_iter()
        .map(|node| {
            let guid = node.guid.to_ascii_lowercase();
            let suffix = (frames.get(&guid) == Some(&Some(()))).then_some(node.entity_suffix);
            (guid, suffix)
        })
        .collect())
}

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
                .map(cadmpeg_f3d_native::records::mesh::DesignRelaxedGuidText::as_str)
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
        let Some(StoredBodyName {
            scene_node,
            name: body_name,
            end: after_name,
            slot_read: true,
        }) = stored_body_name(bytes, after_token, entity_types)
        else {
            continue;
        };
        if !may_be_asset_manager(entity_types, prefix.asset_manager)
            || (entity_suffix.checked_add(1) != Some(scene_node)
                && matching_browser_node(nodes, entity_suffix, prefix.node_guid.as_deref())
                    .is_none())
        {
            continue;
        }
        let Some(visual_at) = record_tail_visual_offset(bytes, after_name, end, |at| {
            repeated_reference_len(bytes, at, prefix.asset_manager)
        }) else {
            continue;
        };
        let Some((visual_guid, after_visual)) = lp_visual_token(bytes, visual_at) else {
            continue;
        };
        let Ok(visual_guid) =
            cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(visual_guid)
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
            visual_preset: visual_preset.map(|(at, value)| {
                cadmpeg_f3d_native::records::identity::Located {
                    value,
                    offset: u64_from_index(at + 4),
                }
            }),
        });
    }
    Ok(candidate)
}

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
        let Ok(visual_guid) =
            cadmpeg_f3d_native::records::references::DesignVisualToken::try_from(visual_guid)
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

struct StoredBodyName {
    scene_node: u64,
    name: String,
    end: usize,
    slot_read: bool,
}

fn stored_body_name(
    bytes: &[u8],
    mut at: usize,
    entity_types: &HashMap<u64, (&str, u32)>,
) -> Option<StoredBodyName> {
    let has_type = |entity: u64, type_guid: &str, type_version: u32| {
        entity_types.get(&entity).is_some_and(|(guid, version)| {
            guid.eq_ignore_ascii_case(type_guid) && *version == type_version
        })
    };
    let is_scene_node = |entity| {
        has_type(
            entity,
            BODY_SCENE_NODE_TYPE_GUID,
            BODY_SCENE_NODE_TYPE_VERSION,
        )
    };
    let container = local_reference(bytes, &mut at)?;
    if !has_type(
        container,
        BREP_CONTAINER_TYPE_GUID,
        BREP_CONTAINER_TYPE_VERSION,
    ) {
        return None;
    }
    let slot = local_reference_value(bytes, &mut at)?;
    let (scene_node, slot_read) = match slot {
        LocalReference::Target(target) if is_scene_node(target) => (target, true),
        LocalReference::Null | LocalReference::Target(_) => {
            let slot_read = match slot {
                LocalReference::Null => true,
                LocalReference::Target(target) => entity_types
                    .get(&target)
                    .is_some_and(|(guid, _)| guid.eq_ignore_ascii_case(EXTERNAL_DERIVE_TYPE)),
            };
            let scene_node =
                local_reference(bytes, &mut at).filter(|target| is_scene_node(*target))?;
            (scene_node, slot_read)
        }
    };
    let (name, end) = lp_utf16_bounded(bytes, at, 0..=256)?;
    Some(StoredBodyName {
        scene_node,
        name,
        end,
        slot_read,
    })
}

pub(crate) fn scan_names_without_material(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    presentations: &[BodyPresentation],
) -> Result<Vec<(u64, Option<String>)>, CodecError> {
    let frames = scan_typed_primary_frames(
        scan,
        entry_name,
        meta,
        BODY_PRESENTATION_TYPE_GUID,
        "body-presentation",
    )?;
    names_without_material(bytes, meta, &frames, presentations)
}

fn names_without_material(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    frames: &[TypedPrimaryFrame<'_>],
    presentations: &[BodyPresentation],
) -> Result<Vec<(u64, Option<String>)>, CodecError> {
    let entity_types = entity_types(meta)?;
    let read = presentations
        .iter()
        .filter(|presentation| presentation.material.is_some())
        .map(|presentation| presentation.entity_suffix)
        .collect::<std::collections::HashSet<_>>();
    let mut out = Vec::new();
    for frame in frames {
        if frame.design_type.version != BODY_PRESENTATION_TYPE_VERSION
            || read.contains(&frame.entity_id)
        {
            continue;
        }
        let framed_bytes = &bytes[..frame.end];
        let names = memchr::memchr_iter(1, &framed_bytes[frame.start..])
            .filter_map(|offset| {
                stored_body_name(framed_bytes, frame.start + offset, &entity_types)
            })
            .map(|stored| stored.name)
            .filter(|name| !name.is_empty())
            .collect::<std::collections::BTreeSet<_>>();
        if names.iter().any(|name| is_custom_body_name(name)) {
            let name = (names.len() == 1).then(|| names.into_iter().next());
            out.push((frame.entity_id, name.flatten()));
        }
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LocalReference {
    Null,
    Target(u64),
}

fn local_reference_value(bytes: &[u8], at: &mut usize) -> Option<LocalReference> {
    let reference = take_reference(bytes, at)?;
    match reference {
        cadmpeg_f3d_native::bytes::Reference::Null => Some(LocalReference::Null),
        cadmpeg_f3d_native::bytes::Reference::Local { target, .. } => {
            Some(LocalReference::Target(target))
        }
        _ => None,
    }
}

fn local_reference(bytes: &[u8], at: &mut usize) -> Option<u64> {
    match local_reference_value(bytes, at)? {
        LocalReference::Target(target) if target != 0 => Some(target),
        LocalReference::Null | LocalReference::Target(_) => None,
    }
}

fn repeated_reference_len(bytes: &[u8], at: usize, target: u32) -> Option<usize> {
    let target_bytes = target.to_le_bytes();
    let significant = target_bytes.iter().rposition(|byte| *byte != 0)? + 1;
    let (marker, stored) = bytes.get(at..)?.get(..=significant)?.split_first()?;
    (*marker == 1 && stored == &target_bytes[..significant]).then_some(1 + significant)
}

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
    let (pivot, anchor, tail) = if needle.is_empty() {
        (0, 0, 0)
    } else {
        let pivot = needle.iter().position(|&b| b != 0).unwrap_or(0);
        (pivot, needle[pivot], needle.len() - 1 - pivot)
    };
    let mut pos = 0_usize;
    std::iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }
        while pos + needle.len() <= range.len() {
            let rel = memchr::memchr(anchor, &range[pos + pivot..range.len() - tail])?;
            let at = pos + rel;
            if &range[at..at + needle.len()] == needle {
                pos = at + needle.len();
                return Some(start + at);
            }
            pos = at + 1;
        }
        None
    })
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
    name == "Body" || name.strip_prefix("Body").is_some_and(is_decimal_digits)
}

fn is_custom_body_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control) && !is_default_body_name(name)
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
        if !is_custom_body_name(name) {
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

    use super::{body_presentations, BodyPresentationOwner};
    use crate::design::test_support::{design_type, primary_record};
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};
    use cadmpeg_f3d_native::bytes::lp_utf16_bytes;
    use cadmpeg_f3d_native::records::entity_header::{
        SegmentTypeData, DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION,
    };
    use cadmpeg_f3d_native::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID,
        BODY_PRESENTATION_MATERIAL_ENVELOPE_ID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, BROWSER_NODE_BASE_TYPE_GUID,
        BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, MODERN_APPEARANCE_LIBRARY_IDS,
        PHYSICAL_MATERIAL_LIBRARY_ID,
    };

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

    fn named_frame(body_tag: u32, entity: u64) -> Vec<u8> {
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, &body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{entity}"));
        bytes
    }

    fn push_material_tail(
        bytes: &mut Vec<u8>,
        physical_guid: &str,
        physical_token: &str,
        node_reference: u64,
        body_name: &str,
    ) {
        lp_utf16(bytes, physical_guid);
        lp_utf16(bytes, PHYSICAL_MATERIAL_LIBRARY_ID);
        lp_utf16(bytes, physical_token);
        push_reference_u64(bytes, 7);
        bytes.push(0);
        push_reference_u64(bytes, node_reference);
        lp_utf16(bytes, body_name);
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&[1, 1]);
    }

    fn push_node_material(
        bytes: &mut Vec<u8>,
        node_guid: &str,
        visual_guid: &str,
        node_reference: u64,
        body_name: &str,
    ) {
        lp_utf16(bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_material_tail(
            bytes,
            "99999999-8888-8777-A666-555555555555",
            "PrismMaterial-001",
            node_reference,
            body_name,
        );
        lp_utf16(bytes, visual_guid);
        for marker in MODERN_APPEARANCE_LIBRARY_IDS {
            lp_utf16(bytes, marker);
        }
    }

    fn push_rgba(bytes: &mut Vec<u8>, channels: [f32; 4]) {
        for channel in channels {
            bytes.extend_from_slice(&channel.to_le_bytes());
        }
        bytes.extend_from_slice(&SCENE_NODE_TAIL);
    }

    fn meta_of(types: Vec<SegmentTypeData>, records: Vec<RecordIndexEntry>) -> MetaStream {
        MetaStream {
            types,
            records,
            secondary_records: Vec::new(),
        }
    }

    fn presentation_type(entity: u64) -> SegmentTypeData {
        design_type(
            BODY_PRESENTATION_TYPE_GUID,
            Some(BODY_PRESENTATION_BASE_TYPE_GUID),
            BODY_PRESENTATION_TYPE_VERSION,
            DESIGN_MODULE_BODY,
            vec![entity],
        )
    }

    fn browser_node_type(version: u32, records: Vec<u64>) -> SegmentTypeData {
        design_type(
            BROWSER_NODE_TYPE_GUID,
            Some(BROWSER_NODE_BASE_TYPE_GUID),
            version,
            DESIGN_MODULE_FUSION,
            records,
        )
    }

    fn presentation_meta(entity: u64, scene_node: u64) -> MetaStream {
        meta_of(
            vec![
                presentation_type(entity),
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
                    vec![scene_node],
                ),
            ],
            vec![primary_record(entity, 0)],
        )
    }

    fn push_browser_node(
        bytes: &mut Vec<u8>,
        class_tag: &str,
        record_index: u32,
        guid: &str,
        tail: [u8; 3],
        entity_suffix: u64,
    ) {
        lp_ascii(bytes, class_tag);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(bytes, guid);
        bytes.extend_from_slice(&tail);
        bytes.extend_from_slice(&entity_suffix.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
    }

    #[test]
    fn a_browser_node_guid_that_two_frames_store_joins_no_suffix() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let suffixes = |second: Option<(&str, [u8; 3], u32)>| {
            let mut bytes = Vec::new();
            push_browser_node(&mut bytes, "256", 43, GUID, [0, 1, 1], 42);
            let mut types = vec![browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43])];
            let mut records = vec![primary_record(43, 0)];
            if let Some((guid, tail, version)) = second {
                records.push(primary_record(44, bytes.len()));
                if version == BROWSER_NODE_TYPE_VERSION {
                    types[0] = browser_node_type(version, vec![43, 44]);
                    push_browser_node(&mut bytes, "256", 44, guid, tail, 43);
                } else {
                    types.push(browser_node_type(version, vec![44]));
                    push_browser_node(&mut bytes, "257", 44, guid, tail, 43);
                }
            }
            let meta = meta_of(types, records);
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
    fn presentation_does_not_consume_the_next_primary_frame() {
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let mut bytes = named_frame(256, entity);

        let next_start = bytes.len();
        lp_ascii(&mut bytes, "257");
        bytes.extend_from_slice(&99u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, node_guid);
        bytes.extend_from_slice(&[1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        push_material_tail(
            &mut bytes,
            "99999999-8888-8777-A666-555555555555",
            "PrismMaterial-001",
            entity + 1,
            "Body",
        );
        lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE");
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);

        let mut meta = presentation_meta(entity, entity + 1);
        meta.types.insert(
            1,
            design_type(
                "00000000-0000-0000-0000-000000000000",
                None,
                0,
                "",
                vec![99],
            ),
        );
        meta.records.push(primary_record(99, next_start));

        let presentations = body_presentations(&bytes, &meta).expect("exact body frame");
        let [presentation] = presentations.as_slice() else {
            panic!("one body presentation expected")
        };
        assert!(presentation.material.is_none());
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
            presentation_type(entity),
            browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![u64::from(node_record)]),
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
        push_browser_node(
            &mut bytes,
            &node_tag.to_string(),
            node_record,
            node_guid,
            [0, 1, 1],
            entity,
        );

        let meta = meta_of(
            types,
            vec![
                primary_record(entity, 0),
                primary_record(u64::from(node_record), node_start),
            ],
        );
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
        let mut bytes = named_frame(body_tag, entity);
        push_node_material(&mut bytes, node_guid, visual_guid, entity + 1, "Bottom");

        let meta = presentation_meta(entity, entity + 1);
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
    fn typed_presentation_rejects_ambiguity() {
        let body_tag = 256u32;
        let entity = 42u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = named_frame(body_tag, entity);

        for name in ["CandidateA", "CandidateB"] {
            push_node_material(&mut bytes, node_guid, visual_guid, entity + 1, name);
        }

        let meta = presentation_meta(entity, entity + 1);
        let presentations = body_presentations(&bytes, &meta).expect("named presentation frame");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }

    #[test]
    fn rgba_prefixed_named_presentation_extracts_material_and_display_name() {
        let entity = 24u64;
        let physical_guid = "99999999-8888-8777-A666-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE";
        let mut bytes = named_frame(256, entity);
        push_rgba(&mut bytes, [0.25, 0.5, 0.75, 1.0]);
        push_material_tail(
            &mut bytes,
            physical_guid,
            "PrismMaterial-018",
            entity + 1,
            "Chassis",
        );
        lp_utf16(&mut bytes, visual_guid);
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);
        lp_utf16(&mut bytes, "Prism-256");

        let meta = presentation_meta(entity, entity + 1);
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
    fn rgba_prefixed_presentation_rejects_out_of_range_channels() {
        let entity = 28u64;
        let mut bytes = named_frame(256, entity);
        push_rgba(&mut bytes, [1.5, 0.5, 0.5, 1.0]);
        push_material_tail(
            &mut bytes,
            "99999999-8888-8777-A666-555555555557",
            "PrismMaterial-018",
            entity + 1,
            "InvalidRgba",
        );
        lp_utf16(&mut bytes, "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEE1");
        lp_utf16(&mut bytes, APPEARANCE_LIBRARY_ID);

        let meta = presentation_meta(entity, entity + 1);
        let presentations = body_presentations(&bytes, &meta).expect("invalid RGBA presentation");
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }

    #[test]
    fn a_browser_node_whose_body_reference_ends_after_its_target_is_read() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&43u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, GUID);
        bytes.extend_from_slice(&[1, 1, 1]);
        bytes.extend_from_slice(&42u64.to_le_bytes());
        let meta = meta_of(
            vec![browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43])],
            vec![primary_record(43, 0)],
        );
        let nodes = super::browser_node_records(&bytes, &meta).expect("valid browser node");
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].hidden);
        assert_eq!(nodes[0].entity_suffix, 42);
    }

    #[test]
    fn browser_node_accepts_zero_second_flag_byte() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        lp_ascii(&mut bytes, "256");
        bytes.extend_from_slice(&43u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, GUID);
        bytes.extend_from_slice(&[1, 0]);
        push_reference_u64(&mut bytes, 42);
        let meta = meta_of(
            vec![browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43])],
            vec![primary_record(43, 0)],
        );
        let nodes = super::browser_node_records(&bytes, &meta).expect("valid browser node");
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].hidden);
        assert_eq!(nodes[0].entity_suffix, 42);
    }
}
