// SPDX-License-Identifier: Apache-2.0
//! Parse typed Design body-presentation and browser-node records.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::text::is_decimal_digits;
use cadmpeg_f3d_native::bytes::lp_utf16_bounded;
use cadmpeg_f3d_native::bytes::zeros_in;

use std::collections::HashMap;

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use crate::container::ContainerScan;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::design::decode::meta::{
    scan_design_primary_frames, DesignPrimaryFrame, TypedPrimaryFrame,
};
use crate::design::decode::sketch::{
    parse_genesis_entity_header_unchecked, parse_settled_entity_header_unchecked, NamedEntityHeader,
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
    BROWSER_NODE_TYPE_GUID, BROWSER_NODE_TYPE_VERSION, GUID_LEN, MODERN_APPEARANCE_LIBRARY_IDS,
    PHYSICAL_MATERIAL_LIBRARY_ID, PROTEIN_ASSET_MANAGER_TYPE_GUID,
};
use cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID;
use cadmpeg_ir::report::loss::LossNote;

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
    pub(crate) node_guid: Option<String>,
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

/// The primary frame of each entity that `type_guid` registers. An entity
/// that has a record but no Design frame is given up with the primary records.
fn registered_frames<'a>(
    meta: &'a crate::metastream::MetaStream,
    primary_frames: &[DesignPrimaryFrame<'a>],
    type_guid: &'a str,
) -> impl Iterator<Item = (u64, Option<TypedPrimaryFrame<'a>>)> {
    let mut frames = HashMap::new();
    for frame in primary_frames {
        frames.insert(
            frame.entity_id,
            TypedPrimaryFrame {
                entity_id: frame.entity_id,
                start: frame.start,
                end: frame.end,
                design_type: frame.design_type,
            },
        );
    }
    let recorded = meta
        .records
        .iter()
        .map(|record| record.entity_id)
        .collect::<std::collections::HashSet<_>>();
    meta.entities_for_guid(type_guid)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(move |entity| match frames.get(&entity) {
            Some(frame) => Some((entity, Some(*frame))),
            None => (!recorded.contains(&entity)).then_some((entity, None)),
        })
}

/// Read each registered `kind` record. One loss names the records that do not
/// read.
fn read_registered<'a, T>(
    meta: &'a crate::metastream::MetaStream,
    primary_frames: &[DesignPrimaryFrame<'a>],
    (type_guid, kind): (&'a str, &str),
    losses: &mut Vec<LossNote>,
    mut read: impl FnMut(&TypedPrimaryFrame<'a>) -> Result<Option<T>, CodecError>,
) -> Result<Vec<T>, CodecError> {
    super::record::recover_each(
        registered_frames(meta, primary_frames, type_guid),
        losses,
        crate::loss::F3dLossCode::BodyPresentationUnread,
        kind,
        |frame| {
            let frame =
                frame.ok_or_else(|| CodecError::malformed("the entity has no primary record"))?;
            read(&frame)
        },
    )
}

/// Decode every browser node whose dynamic class resolves to the registered
/// browser-node type. [`parse_browser_node_payload`] states the record body.
pub(super) fn browser_nodes(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    primary_frames: &[DesignPrimaryFrame<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<BrowserNodeRecord>, CodecError> {
    read_registered(
        meta,
        primary_frames,
        (BROWSER_NODE_TYPE_GUID, "browser-node"),
        losses,
        |frame| browser_node(bytes, frame).map(Some),
    )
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
    let (guid, after_guid) = guid_prefix_field(bytes, guid_at)?;
    let mut cursor = after_guid.checked_add(2)?;
    let &[hidden @ (0 | 1), 0 | 1] = bytes.get(after_guid..cursor)? else {
        return None;
    };
    let entity_suffix = if let Some(reference) = take_reference(bytes, &mut cursor) {
        reference.into_local()?.0
    } else {
        let target = View::u64_le_at(bytes, cursor.checked_add(1)?)
            .filter(|_| bytes.get(cursor) == Some(&1))?;
        cursor = cursor.checked_add(9)?;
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

/// The LP-UTF16 GUID at `at` and the offset after it.
fn guid_prefix_field(bytes: &[u8], at: usize) -> Option<(String, usize)> {
    lp_utf16_bounded(bytes, at, GUID_LEN..=GUID_LEN).filter(|(guid, _)| is_guid_prefix(guid))
}

/// The LP-UTF16 GUID that a browser-node record stores after its ten zero
/// bytes, and the offset after it.
fn browser_node_guid(record: &[u8]) -> Option<(String, usize)> {
    use crate::layout::combine_body_node_prefix as node_prefix;
    if record.get(node_prefix::ZERO_RUN_10..node_prefix::GUID_CODE_UNIT_COUNT) != Some(&[0; 10]) {
        return None;
    }
    guid_prefix_field(record, node_prefix::GUID_CODE_UNIT_COUNT)
}

/// Parses a framed Fusion browser-node primary record payload: the GUID of
/// [`browser_node_guid`], then the flags and local references of
/// [`parse_browser_node_from_guid`].
pub(crate) fn parse_browser_node_payload(record: &[u8]) -> Option<BrowserNodePayload> {
    browser_node_guid(record)?;
    parse_browser_node_from_guid(
        record,
        crate::layout::combine_body_node_prefix::GUID_CODE_UNIT_COUNT,
    )
}

fn browser_node(
    bytes: &[u8],
    frame: &TypedPrimaryFrame<'_>,
) -> Result<BrowserNodeRecord, CodecError> {
    let version = frame.design_type.version;
    if version != BROWSER_NODE_TYPE_VERSION {
        return Err(CodecError::NotImplemented(format!(
            "browser-node version {version} is not read"
        )));
    }
    frame.require_registration(
        "browser-node",
        DESIGN_MODULE_FUSION,
        DATA_MODEL_BASE_TYPE_GUID,
    )?;
    let record = &bytes[frame.start..frame.end];
    let record_index = View::u32_le_at(record, 7).ok_or_else(|| {
        crate::design::text::malformed_design(format_args!(
            "F3D Design browser-node entity {} has a truncated record index",
            frame.entity_id
        ))
    })?;
    if u64::from(record_index) != frame.entity_id {
        return Err(crate::design::text::malformed_design(format_args!(
            "F3D Design browser-node entity {} has an invalid header",
            frame.entity_id
        )));
    }
    let payload = parse_browser_node_payload(record).ok_or_else(|| {
        crate::design::text::malformed_design(format_args!(
            "F3D Design browser-node entity {} has an invalid payload",
            frame.entity_id
        ))
    })?;

    Ok(BrowserNodeRecord {
        record_index,
        guid: payload.guid,
        entity_suffix: payload.entity_suffix,
        hidden_offset: u64_from_index(frame.start.checked_add(payload.hidden_offset).ok_or_else(
            || {
                crate::design::text::malformed_design(format_args!(
                    "F3D Design browser-node entity {} hidden offset overflow",
                    frame.entity_id
                ))
            },
        )?),
        hidden: payload.hidden,
    })
}

pub(super) fn scan_presentation_scene_node_guids(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<HashMap<u64, String>, CodecError> {
    let primary_frames = scan_design_primary_frames(scan, entry_name, meta)?;
    let mut out = HashMap::new();
    for (_, frame) in registered_frames(meta, &primary_frames, BODY_PRESENTATION_TYPE_GUID) {
        let Some(frame) = frame else { continue };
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
    let rgba_at = reference_at.checked_sub(4_usize.checked_mul(std::mem::size_of::<f32>())?)?;
    if rgba_at < start {
        return None;
    }
    let component = |index: usize| {
        View::f32_le_at(bytes, rgba_at.checked_add(index.checked_mul(4)?)?).map(f64::from)
    };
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

/// Index browser-node GUIDs (lowercased) to body entity suffixes from
/// [`browser_nodes`]. Unreadable-record notes are discarded here so the
/// stream's visibility reader reports them once; GUIDs mapping to conflicting
/// entity suffixes are dropped with
/// [`crate::loss::F3dLossCode::BodyVisibilityAmbiguous`].
pub(crate) fn browser_node_entities(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    primary_frames: &[DesignPrimaryFrame<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<cadmpeg_f3d_native::history_records::fast_map::FastMap<String, u64>, CodecError> {
    let nodes = browser_nodes(bytes, meta, primary_frames, &mut Vec::new())?;
    let mut entities = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    let mut ambiguous = cadmpeg_core::text::NamedCount::default();
    let mut dropped = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
    for node in nodes {
        let key = node.guid.to_ascii_lowercase();
        if let Some(previous) = entities.get(&key) {
            if *previous != node.entity_suffix {
                ambiguous.push(&key);
                dropped.insert(key);
            }
        } else {
            entities.insert(key, node.entity_suffix);
        }
    }
    entities.retain(|guid, _| !dropped.contains(guid));
    losses.extend(
        crate::loss::F3dLossCode::BodyVisibilityAmbiguous.note_records_if_any(
            &ambiguous,
            "browser-node GUID(s) name more than one body entity; omitted from the browser-node index.",
        ),
    );
    Ok(entities)
}

pub(super) fn browser_node_suffixes(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    primary_frames: &[DesignPrimaryFrame<'_>],
) -> Result<HashMap<String, Option<u64>>, CodecError> {
    let mut frames = HashMap::<String, Option<()>>::new();
    for (_, frame) in registered_frames(meta, primary_frames, BROWSER_NODE_TYPE_GUID) {
        let guid = frame.and_then(|frame| browser_node_guid(&bytes[frame.start..frame.end]));
        let Some((guid, _)) = guid else {
            return Ok(HashMap::new());
        };
        cadmpeg_core::decode::insert_unique(&mut frames, guid.to_ascii_lowercase(), ());
    }
    Ok(browser_nodes(bytes, meta, primary_frames, &mut Vec::new())?
        .into_iter()
        .map(|node| {
            let guid = node.guid.to_ascii_lowercase();
            let suffix = (frames.get(&guid) == Some(&Some(()))).then_some(node.entity_suffix);
            (guid, suffix)
        })
        .collect())
}

/// The body presentations of a stream whose unread records the model body
/// selection reports.
pub(crate) fn scan_body_presentations(
    scan: &ContainerScan,
    entry_name: &str,
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
) -> Result<Vec<BodyPresentation>, CodecError> {
    let frames = scan_design_primary_frames(scan, entry_name, meta)?;
    let nodes = browser_nodes(bytes, meta, &frames, &mut Vec::new())?;
    body_presentations(bytes, meta, &nodes, &frames, &mut Vec::new())
}

/// The body presentations of the current type version. The material reader
/// takes the appearance of a record of another version.
pub(super) fn body_presentations(
    bytes: &[u8],
    meta: &crate::metastream::MetaStream,
    nodes: &[BrowserNodeRecord],
    primary_frames: &[DesignPrimaryFrame<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<Vec<BodyPresentation>, CodecError> {
    let entity_types = entity_types(meta);
    let mut materials = Vec::new();
    let read = read_registered(
        meta,
        primary_frames,
        (BODY_PRESENTATION_TYPE_GUID, "body-presentation"),
        losses,
        |frame| body_presentation(bytes, frame, nodes, &entity_types, &mut materials),
    );
    losses.append(&mut materials);
    read
}

fn body_presentation(
    bytes: &[u8],
    frame: &TypedPrimaryFrame<'_>,
    nodes: &[BrowserNodeRecord],
    entity_types: &HashMap<u64, (&str, u32)>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BodyPresentation>, CodecError> {
    if frame.design_type.version != BODY_PRESENTATION_TYPE_VERSION {
        return Ok(None);
    }
    frame.require_registration(
        "body-presentation",
        DESIGN_MODULE_BODY,
        BODY_PRESENTATION_BASE_TYPE_GUID,
    )?;
    let framed_bytes = &bytes[..frame.end];
    let mut one_material = |read| {
        super::record::recover_partial(
            read,
            losses,
            crate::loss::F3dLossCode::BodyPresentationUnread,
            format_args!("the material of body entity {}", frame.entity_id),
        )
        .map(Option::flatten)
    };
    let named_header = match parse_settled_entity_header_unchecked(framed_bytes, frame.start) {
        Some(header) => Some(header),
        None => parse_genesis_entity_header_unchecked(framed_bytes, frame.start),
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
        let material = one_material(presentation_material(
            framed_bytes,
            header_end,
            frame.end,
            entity_suffix,
            entity_types,
            nodes,
        ))?;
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
        let entity_suffix = frame
            .start
            .checked_add(7)
            .and_then(|offset| View::u64_le_at(framed_bytes, offset))
            .ok_or_else(|| {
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
        let start = frame.start.checked_add(15).ok_or_else(|| {
            crate::design::text::malformed_design(format_args!(
                "F3D Design bare body-presentation entity {} start overflow",
                frame.entity_id
            ))
        })?;
        let bare = bare_presentation_material(
            framed_bytes,
            start,
            frame.end,
            entity_suffix,
            entity_types,
            nodes,
        );
        let material = one_material(bare.and_then(|bare| match bare {
            Some(material) => Ok(Some(material)),
            None => presentation_material(
                framed_bytes,
                start,
                frame.end,
                entity_suffix,
                entity_types,
                nodes,
            ),
        }))?;
        let Some(material) = material else {
            return Ok(None);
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
    Ok(Some(BodyPresentation {
        byte_offset: u64_from_index(frame.start),
        entity_suffix,
        name,
        owner,
        browser_node,
        material,
    }))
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

fn entity_types(meta: &crate::metastream::MetaStream) -> HashMap<u64, (&str, u32)> {
    crate::metastream::sole_types(&meta.types)
        .into_iter()
        .map(|(entity, row)| (entity, (row.type_guid.as_str(), row.version)))
        .collect()
}

/// The marker strings of the material libraries that an envelope names.
struct LibraryMarkers {
    physical: Vec<u8>,
    legacy: Vec<u8>,
    modern: Vec<u8>,
    modern_trailer: Vec<u8>,
}

enum AppearanceLibrary {
    Legacy,
    Modern,
}

impl LibraryMarkers {
    fn new() -> Result<Self, CodecError> {
        Ok(Self {
            physical: lp_utf16_bytes(PHYSICAL_MATERIAL_LIBRARY_ID)?,
            legacy: lp_utf16_bytes(APPEARANCE_LIBRARY_ID)?,
            modern: lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[0])?,
            modern_trailer: lp_utf16_bytes(MODERN_APPEARANCE_LIBRARY_IDS[1])?,
        })
    }

    /// The appearance library that the first nonzero byte from `at` names, and
    /// the end of its markers.
    fn appearance(&self, bytes: &[u8], at: usize) -> Option<(AppearanceLibrary, usize)> {
        let marker_at = skip_zeros(bytes, at, bytes.len())?;
        let end_of = |marker: &[u8], at: usize| {
            if bytes.get(at..)?.starts_with(marker) {
                at.checked_add(marker.len())
            } else {
                None
            }
        };
        if let Some(end) =
            end_of(&self.legacy, marker_at).or_else(|| end_of(&self.physical, marker_at))
        {
            return Some((AppearanceLibrary::Legacy, end));
        }
        let trailer_at = skip_zeros(bytes, end_of(&self.modern, marker_at)?, bytes.len())?;
        Some((
            AppearanceLibrary::Modern,
            end_of(&self.modern_trailer, trailer_at)?,
        ))
    }
}

/// The physical-material token after the library marker that ends at
/// `marker_end`: its text, its string offset, and its end.
fn physical_token(bytes: &[u8], marker_end: usize) -> Option<(String, usize, usize)> {
    let at = skip_zeros(bytes, marker_end, bytes.len())?;
    let (token, end) = lp_utf16_bounded(bytes, at, 1..=256)?;
    is_physical_material_token(&token).then_some((token, at, end))
}

fn visual_token(
    bytes: &[u8],
    at: usize,
) -> Option<(
    cadmpeg_f3d_native::records::references::DesignVisualToken,
    usize,
)> {
    let (token, end) = lp_visual_token(bytes, at)?;
    Some((token.try_into().ok()?, end))
}

fn sole_material(
    entity_suffix: u64,
    mut materials: impl Iterator<Item = PresentationMaterial>,
) -> Result<Option<PresentationMaterial>, CodecError> {
    let material = materials.next();
    if materials.next().is_some() {
        return Err(crate::design::text::malformed_design(format_args!(
            "F3D Design body-presentation entity {entity_suffix} has two materials"
        )));
    }
    Ok(material)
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
    let markers = LibraryMarkers::new()?;
    let material = |physical_at: usize| {
        let prefix = material_envelope_prefix(bytes, start, physical_at)?;
        let (physical_token, token_at, after_token) =
            physical_token(bytes, physical_at.checked_add(markers.physical.len())?)?;
        let StoredBodyName {
            scene_node,
            name: body_name,
            end: after_name,
            slot_read: true,
        } = stored_body_name(bytes, after_token, entity_types)?
        else {
            return None;
        };
        if !may_be_asset_manager(entity_types, prefix.asset_manager)
            || (entity_suffix.checked_add(1) != Some(scene_node)
                && matching_browser_node(nodes, entity_suffix, prefix.node_guid.as_deref())
                    .is_none())
        {
            return None;
        }
        let visual_at = record_tail_visual_offset(bytes, after_name, end, |at| {
            repeated_reference_len(bytes, at, prefix.asset_manager)
        })?;
        let (visual_guid, after_visual) = visual_token(bytes, visual_at)?;
        let visual_preset = match markers.appearance(bytes, after_visual)? {
            (AppearanceLibrary::Legacy, after_markers) => skip_zeros(bytes, after_markers, end)
                .and_then(|at| {
                    let (value, _) = lp_utf16_bounded(bytes, at, 1..=256)?;
                    value.starts_with("Prism").then_some(at).and_then(|at| {
                        Some(cadmpeg_f3d_native::records::identity::Located {
                            value,
                            offset: u64_from_index(at.checked_add(4)?),
                        })
                    })
                }),
            (AppearanceLibrary::Modern, _) => None,
        };
        Some(PresentationMaterial {
            node_guid: prefix.node_guid,
            rgba: prefix.rgba,
            physical_guid: Some(prefix.physical_guid),
            body_name: (!body_name.is_empty()).then_some(body_name),
            physical_token,
            physical_token_offset: u64_from_index(token_at.checked_add(4)?),
            visual_guid,
            visual_guid_offset: u64_from_index(visual_at.checked_add(4)?),
            visual_preset,
        })
    };
    sole_material(
        entity_suffix,
        find_all(bytes, start, end, &markers.physical).filter_map(material),
    )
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
    let markers = LibraryMarkers::new()?;
    let mut envelope = lp_utf16_bytes(BODY_PRESENTATION_MATERIAL_ENVELOPE_ID)?;
    envelope.extend_from_slice(&markers.physical);
    let material = |envelope_at: usize| {
        let (physical_token, token_at, mut cursor) =
            physical_token(bytes, envelope_at.checked_add(envelope.len())?)?;
        local_reference(bytes, &mut cursor)?;
        let node_guid_at = skip_zeros(bytes, cursor, end)?;
        let (node_guid, mut node_reference_at) =
            lp_utf16_bounded(bytes, node_guid_at, GUID_LEN..=GUID_LEN)?;
        if !is_guid_prefix(&node_guid) {
            return None;
        }
        let node_entity = local_reference(bytes, &mut node_reference_at)?;
        if !valid_body_scene_node(entity_suffix, Some(&node_guid), node_entity, nodes) {
            return None;
        }
        let (body_name, after_name) = skip_zeros(bytes, node_reference_at, end)
            .and_then(|at| lp_utf16_bounded(bytes, at, 1..=256))
            .unzip();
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
        let visual_at = visual_offsets.next()?;
        if visual_offsets.any(|offset| offset != visual_at) {
            return None;
        }
        let (visual_guid, after_visual) = visual_token(bytes, visual_at)?;
        let (AppearanceLibrary::Modern, _) = markers.appearance(bytes, after_visual)? else {
            return None;
        };
        Some(PresentationMaterial {
            node_guid: Some(node_guid),
            rgba: None,
            physical_guid: None,
            body_name,
            physical_token,
            physical_token_offset: u64_from_index(token_at.checked_add(4)?),
            visual_guid,
            visual_guid_offset: u64_from_index(visual_at.checked_add(4)?),
            visual_preset: None,
        })
    };
    sole_material(
        entity_suffix,
        find_all(bytes, start, end, &envelope).filter_map(material),
    )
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
    let primary_frames = scan_design_primary_frames(scan, entry_name, meta)?;
    let entity_types = entity_types(meta);
    let read = presentations
        .iter()
        .filter(|presentation| presentation.material.is_some())
        .map(|presentation| presentation.entity_suffix)
        .collect::<std::collections::HashSet<_>>();
    let mut out = Vec::new();
    for (_, frame) in registered_frames(meta, &primary_frames, BODY_PRESENTATION_TYPE_GUID) {
        let Some(frame) = frame else { continue };
        if frame.design_type.version != BODY_PRESENTATION_TYPE_VERSION
            || read.contains(&frame.entity_id)
        {
            continue;
        }
        let framed_bytes = &bytes[..frame.end];
        let names = memchr::memchr_iter(1, &framed_bytes[frame.start..])
            .filter_map(|offset| {
                stored_body_name(
                    framed_bytes,
                    frame.start.checked_add(offset)?,
                    &entity_types,
                )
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
    let significant = target_bytes
        .iter()
        .rposition(|byte| *byte != 0)?
        .checked_add(1)?;
    let (marker, stored) = bytes.get(at..)?.get(..=significant)?.split_first()?;
    if *marker == 1 && stored == &target_bytes[..significant] {
        significant.checked_add(1)
    } else {
        None
    }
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
        let gap = gap.strip_suffix(&OPACITY_ONE).unwrap_or(gap);
        if zeros_in(gap, 0..gap.len()) {
            return skip_zeros_capped(bytes, marker_at.checked_add(len)?, end, 12);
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
        (0_usize, 0_u8, 0_usize)
    } else {
        let pivot = needle.iter().position(|&b| b != 0).unwrap_or(0);
        match needle.get(pivot..) {
            Some([anchor, rest @ ..]) => (pivot, *anchor, rest.len()),
            _ => (0_usize, 0_u8, 0_usize),
        }
    };
    let mut pos = 0_usize;
    std::iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }
        while pos.checked_add(needle.len())? <= range.len() {
            let search_start = pos.checked_add(pivot)?;
            let search_end = range.len().checked_sub(tail)?;
            let rel = memchr::memchr(anchor, range.get(search_start..search_end)?)?;
            let at = pos.checked_add(rel)?;
            let match_end = at.checked_add(needle.len())?;
            if range.get(at..match_end)? == needle {
                pos = match_end;
                return start.checked_add(at);
            }
            pos = at.checked_add(1)?;
        }
        None
    })
}

fn skip_zeros(bytes: &[u8], start: usize, end: usize) -> Option<usize> {
    skip_zeros_capped(bytes, start, end, MAX_ENVELOPE_GAP)
}

fn skip_zeros_capped(bytes: &[u8], start: usize, end: usize, cap: usize) -> Option<usize> {
    let mut at = start;
    while at < end && at.checked_sub(start)? < cap && bytes.get(at) == Some(&0) {
        at = at.checked_add(1)?;
    }
    (at <= end && (at == end || bytes.get(at) != Some(&0))).then_some(at)
}

fn preceding_lp_utf16(bytes: &[u8], start: usize, marker_at: usize) -> Option<(usize, String)> {
    let mut candidate = None;
    for gap in 0..=MAX_ENVELOPE_GAP {
        let Some(end) = marker_at.checked_sub(gap) else {
            continue;
        };
        if end < start || !zeros_in(bytes, end..marker_at) {
            continue;
        }
        for at in (start..end).rev().take(516).rev() {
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

/// The word that the application gives an unnamed body in each language of its
/// interface: English, German, French, Spanish, Italian, Chinese, Japanese,
/// and Korean.
const DEFAULT_BODY_WORDS: [&str; 8] = [
    "Body",
    "Körper",
    "Corps",
    "Cuerpo",
    "Corpo",
    "实体",
    "ボディ",
    "본체",
];

pub(crate) fn is_default_body_name(name: &str) -> bool {
    DEFAULT_BODY_WORDS.iter().any(|word| {
        name.strip_prefix(word)
            .is_some_and(|number| number.is_empty() || is_decimal_digits(number))
    })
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

    use super::{BodyPresentation, BodyPresentationOwner};
    use crate::design::decode::meta::design_primary_frames;
    use crate::design::test_support::{design_type, primary_record};
    use crate::loss::F3dLossCode;
    use crate::metastream::{MetaStream, RecordIndexEntry};
    use crate::test_support::{lp_utf16, push_reference_u64};
    use cadmpeg_f3d_native::bytes::lp_utf16_bytes;
    use cadmpeg_f3d_native::records::entity_header::{
        SegmentTypeData, DESIGN_MODULE_BODY, DESIGN_MODULE_FUSION,
    };
    use cadmpeg_f3d_native::records::presentation::{
        APPEARANCE_LIBRARY_ID, BODY_PRESENTATION_BASE_TYPE_GUID,
        BODY_PRESENTATION_MATERIAL_ENVELOPE_ID, BODY_PRESENTATION_TYPE_GUID,
        BODY_PRESENTATION_TYPE_VERSION, BODY_SCENE_NODE_TYPE_GUID, BODY_SCENE_NODE_TYPE_VERSION,
        BREP_CONTAINER_TYPE_GUID, BREP_CONTAINER_TYPE_VERSION, BROWSER_NODE_TYPE_GUID,
        BROWSER_NODE_TYPE_VERSION, MODERN_APPEARANCE_LIBRARY_IDS, PHYSICAL_MATERIAL_LIBRARY_ID,
    };
    use cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID;
    use cadmpeg_test_support::bytes::push_lp;

    const SCENE_NODE_TAIL: [u8; 11] = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

    /// The presentations of a stream and the codes of its losses.
    fn read_presentations(
        bytes: &[u8],
        meta: &MetaStream,
    ) -> (
        Vec<BodyPresentation>,
        Vec<cadmpeg_ir::report::loss::LossKind>,
    ) {
        let mut losses = Vec::new();
        let frames = design_primary_frames(bytes, meta).unwrap();
        let nodes = super::browser_nodes(bytes, meta, &frames, &mut losses).unwrap();
        let read = super::body_presentations(bytes, meta, &nodes, &frames, &mut losses).unwrap();
        (read, losses.into_iter().map(|loss| loss.code).collect())
    }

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
        push_lp(&mut bytes, body_tag.to_string());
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
            Some(DATA_MODEL_BASE_TYPE_GUID),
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
        push_lp(bytes, class_tag);
        bytes.extend_from_slice(&record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(bytes, guid);
        bytes.extend_from_slice(&tail);
        bytes.extend_from_slice(&entity_suffix.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
    }

    #[test]
    fn an_unread_browser_node_is_one_loss_and_keeps_the_other_node() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        for (flags, version) in [
            ([2, 1], BROWSER_NODE_TYPE_VERSION),
            ([0, 2], BROWSER_NODE_TYPE_VERSION),
            ([0, 1], BROWSER_NODE_TYPE_VERSION + 1),
        ] {
            let mut bytes = Vec::new();
            push_browser_node(&mut bytes, "256", 43, GUID, [0, 1, 1], 42);
            let second = bytes.len();
            push_browser_node(&mut bytes, "257", 44, GUID, [flags[0], flags[1], 1], 45);
            let meta = meta_of(
                vec![
                    browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43]),
                    browser_node_type(version, vec![44]),
                ],
                vec![primary_record(43, 0), primary_record(44, second)],
            );
            let mut losses = Vec::new();
            let frames = design_primary_frames(&bytes, &meta).unwrap();
            let nodes = super::browser_nodes(&bytes, &meta, &frames, &mut losses).unwrap();
            assert_eq!(nodes.len(), 1);
            assert_eq!(nodes[0].entity_suffix, 42);
            assert_eq!(losses.len(), 1);
            assert_eq!(losses[0].code, F3dLossCode::BodyPresentationUnread.kind());
        }
    }

    #[test]
    fn a_body_presentation_of_an_earlier_version_is_left_to_the_material_reader() {
        let mut bytes = Vec::new();
        push_browser_node(&mut bytes, "256", 42, "short", [0, 1, 1], 0);
        let mut row = presentation_type(42);
        row.version = BODY_PRESENTATION_TYPE_VERSION - 1;
        let meta = meta_of(vec![row], vec![primary_record(42, 0)]);
        assert_eq!(read_presentations(&bytes, &meta), (Vec::new(), Vec::new()));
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
            super::browser_node_suffixes(
                &bytes,
                &meta,
                &design_primary_frames(&bytes, &meta).unwrap(),
            )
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
        push_lp(&mut bytes, "257");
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

        let presentations = read_presentations(&bytes, &meta).0;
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
        push_lp(&mut bytes, body_tag.to_string());
        bytes.extend_from_slice(&entity.to_le_bytes());
        bytes.extend_from_slice(&[0; 16]);
        push_lp(&mut bytes, "299");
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
        let twice = [&bytes[..], &bytes[15..]].concat();
        assert!(
            super::bare_presentation_material(
                &twice,
                15,
                twice.len(),
                entity,
                &HashMap::new(),
                &[]
            )
            .is_err(),
            "two materials are not read as none"
        );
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
        let presentations = read_presentations(&bytes, &meta).0;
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
        let presentations = read_presentations(&bytes, &meta).0;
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
        let (presentations, losses) = read_presentations(&bytes, &meta);
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
        assert_eq!(losses, [F3dLossCode::BodyPresentationUnread.kind()]);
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
        let presentations = read_presentations(&bytes, &meta).0;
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
        let presentations = read_presentations(&bytes, &meta).0;
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].material, None);
        assert_eq!(presentations[0].name, None);
    }

    #[test]
    fn a_browser_node_whose_body_reference_ends_after_its_target_is_read() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        push_lp(&mut bytes, "256");
        bytes.extend_from_slice(&43u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, GUID);
        bytes.extend_from_slice(&[1, 1, 1]);
        bytes.extend_from_slice(&42u64.to_le_bytes());
        let meta = meta_of(
            vec![browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43])],
            vec![primary_record(43, 0)],
        );
        let mut losses = Vec::new();
        let frames = design_primary_frames(&bytes, &meta).unwrap();
        let nodes =
            super::browser_nodes(&bytes, &meta, &frames, &mut losses).expect("valid browser node");
        assert_eq!(losses, Vec::new());
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].hidden);
        assert_eq!(nodes[0].entity_suffix, 42);
    }

    #[test]
    fn browser_node_accepts_zero_second_flag_byte() {
        const GUID: &str = "11111111-2222-8333-A444-555555555555";
        let mut bytes = Vec::new();
        push_lp(&mut bytes, "256");
        bytes.extend_from_slice(&43u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 10]);
        lp_utf16(&mut bytes, GUID);
        bytes.extend_from_slice(&[1, 0]);
        push_reference_u64(&mut bytes, 42);
        let meta = meta_of(
            vec![browser_node_type(BROWSER_NODE_TYPE_VERSION, vec![43])],
            vec![primary_record(43, 0)],
        );
        let mut losses = Vec::new();
        let frames = design_primary_frames(&bytes, &meta).unwrap();
        let nodes =
            super::browser_nodes(&bytes, &meta, &frames, &mut losses).expect("valid browser node");
        assert_eq!(losses, Vec::new());
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].hidden);
        assert_eq!(nodes[0].entity_suffix, 42);
    }

    #[test]
    fn typed_browser_node_entities_ignores_unregistered_records() {
        const GUID: &str = "11111111-2222-8333-a444-555555555555";
        let mut bytes = Vec::new();
        push_browser_node(&mut bytes, "256", 43, GUID, [0, 1, 1], 42);
        let meta = meta_of(
            vec![design_type(
                "00000000-0000-4000-8000-000000000099",
                None,
                1,
                "",
                vec![43],
            )],
            vec![primary_record(43, 0)],
        );
        let frames = design_primary_frames(&bytes, &meta).unwrap();
        let mut losses = Vec::new();
        let entities = super::browser_node_entities(&bytes, &meta, &frames, &mut losses).unwrap();
        assert!(entities.is_empty());
        assert!(losses.is_empty());
    }

    #[test]
    fn a_default_body_name_is_no_user_name_in_any_interface_language() {
        let named = |name: &str| BodyPresentation {
            byte_offset: 0,
            entity_suffix: 42,
            name: Some(name.to_owned()),
            owner: BodyPresentationOwner::Bare,
            browser_node: None,
            material: None,
        };
        let names = |name: &str| {
            let mut names = std::collections::BTreeMap::new();
            super::collect_body_presentation_names("stream", &[named(name)], &mut names);
            names.into_values().flatten().collect::<Vec<_>>()
        };
        for name in ["Body1", "K\u{f6}rper1", "Corps1", "\u{5b9e}\u{4f53}1"] {
            assert_eq!(names(name), Vec::<String>::new(), "{name}");
        }
        assert_eq!(names("Bracket"), ["Bracket"]);
    }

    #[test]
    fn a_body_presentation_with_a_wrong_entity_number_keeps_the_other_and_reports_a_loss() {
        let good = 42u64;
        let bad = 50u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = named_frame(256, good);
        push_node_material(&mut bytes, node_guid, visual_guid, good + 1, "Good");
        let bad_start = bytes.len();
        push_lp(&mut bytes, "259");
        bytes.extend_from_slice(&bad.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        lp_utf16(&mut bytes, &format!("0_{}", bad + 1));
        push_node_material(&mut bytes, node_guid, visual_guid, bad + 1, "Bad");
        let mut meta = presentation_meta(good, good + 1);
        meta.types.push(presentation_type(bad));
        meta.records.push(primary_record(bad, bad_start));
        let (presentations, losses) = read_presentations(&bytes, &meta);
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].entity_suffix, good);
        assert_eq!(presentations[0].name.as_deref(), Some("Good"));
        assert_eq!(losses, [F3dLossCode::BodyPresentationUnread.kind()]);
    }

    #[test]
    fn a_genesis_body_presentation_with_a_wrong_entity_number_reports_a_loss() {
        let good = 42u64;
        let bad = 50u32;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = named_frame(256, good);
        push_node_material(&mut bytes, node_guid, visual_guid, good + 1, "Good");
        let bad_start = bytes.len();
        push_lp(&mut bytes, "259");
        bytes.extend_from_slice(&bad.to_le_bytes());
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_lp(&mut bytes, "EntityGenesis");
        push_lp(&mut bytes, "IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&0u64.to_le_bytes());
        lp_utf16(&mut bytes, &format!("0_{}", bad + 1));
        push_node_material(
            &mut bytes,
            node_guid,
            visual_guid,
            u64::from(bad + 1),
            "Bad",
        );
        let mut meta = presentation_meta(good, good + 1);
        meta.types.push(presentation_type(u64::from(bad)));
        meta.records.push(primary_record(u64::from(bad), bad_start));
        let (presentations, losses) = read_presentations(&bytes, &meta);
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].entity_suffix, good);
        assert_eq!(presentations[0].name.as_deref(), Some("Good"));
        assert_eq!(losses, [F3dLossCode::BodyPresentationUnread.kind()]);
    }

    #[test]
    fn a_duplicate_type_registration_of_an_unrelated_entity_keeps_the_body_name() {
        let entity = 42u64;
        let unrelated = 999u64;
        let node_guid = "11111111-2222-8333-A444-555555555555";
        let visual_guid = "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE_Post2015";
        let mut bytes = named_frame(256, entity);
        push_node_material(&mut bytes, node_guid, visual_guid, entity + 1, "Bottom");
        let mut meta = presentation_meta(entity, entity + 1);
        meta.types.push(design_type(
            "11111111-1111-1111-1111-111111111111",
            None,
            0,
            "Fusion",
            vec![unrelated],
        ));
        meta.types.push(design_type(
            "22222222-2222-2222-2222-222222222222",
            None,
            0,
            "Fusion",
            vec![unrelated],
        ));
        let (presentations, losses) = read_presentations(&bytes, &meta);
        assert_eq!(presentations.len(), 1);
        assert_eq!(presentations[0].name.as_deref(), Some("Bottom"));
        assert_eq!(losses, Vec::new());
    }
}
