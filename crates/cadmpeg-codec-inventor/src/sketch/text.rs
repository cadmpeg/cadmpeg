// SPDX-License-Identifier: Apache-2.0
//! Text annotation members of a planar sketch.
//!
//! A text record stores the anchor, rotation, UTF-16LE text (repeated),
//! unrotated bounding corners, and owning sketch reference. An anchor record
//! binds that text to a sketch point at the anchor position. A group record
//! lists the four box lines and four corner points surrounding the text.
//!
//! When all three records frame cleanly under a verified segment version and
//! agree geometrically with the sketch's points and lines, they project to a
//! neutral `SketchText` entity with its bounding frame and anchor role. Any
//! other record stays native with `sketch.text-member-native`.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;

use super::read::{ReadEntity, ReadSketch, ReadSketchText};
use super::SketchInventory;
use crate::loss::InventorLossCode;
use crate::pmdc::{content_header, header_with_stamps, PmDcReference};
use crate::reader::Cursor;
use crate::rse::{RseInventory, SegmentKind};
use crate::units::MM_PER_CM;

const TEXT_TYPE: [u8; 16] = [
    0x01, 0x3c, 0xbb, 0x1f, 0xd2, 0x11, 0x4d, 0x68, 0xa0, 0x00, 0x9e, 0x9a, 0x3c, 0x3a, 0xa0, 0x76,
];
const ANCHOR_TYPE: [u8; 16] = [
    0x7f, 0x34, 0x10, 0x25, 0xae, 0x4a, 0x79, 0x96, 0x1d, 0x90, 0x47, 0x86, 0x9d, 0x5f, 0x4e, 0x48,
];
const GROUP_TYPE: [u8; 16] = [
    0x0e, 0xad, 0x98, 0x7a, 0xb9, 0x49, 0x5c, 0xee, 0xfc, 0x18, 0x67, 0x87, 0xa2, 0xa2, 0x06, 0x43,
];

const EMPTY_TEXT_LIST_TAG: u32 = 0x3000_0002;
const EMPTY_GROUP_LIST_TAG: u32 = 0x3000_0006;
const TEXT_RESERVED_ZERO_LEN: usize = 17;
const TEXT_TAIL_ZERO_LEN: usize = 19;
const GROUP_ENTITY_COUNT: usize = 8;
/// Kernel linear tolerance in millimetres (`1e-6` internal centimetres).
const TEXT_GEOMETRY_TOL_MM: f64 = 1e-6 * MM_PER_CM;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParsedTextMember {
    Text {
        anchor: [f64; 3],
        rotation: f64,
        text: String,
        bbox_min: [f64; 3],
        bbox_max: [f64; 3],
        sketch_ref: PmDcReference,
    },
    Anchor {
        point: PmDcReference,
        text: PmDcReference,
    },
    Group {
        entities: [PmDcReference; GROUP_ENTITY_COUNT],
    },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextMember {
    pub(crate) segment_token: cadmpeg_ir::ids::IdentityKey,
    pub(crate) record_ordinal: u32,
    pub(crate) box_member: Option<super::box_member::BoxMember>,
    pub(crate) role_failures: Vec<super::box_member::BoxRole>,
    pub(crate) parsed: Option<ParsedTextMember>,
}

pub(crate) fn is_text_member_type(type_id: [u8; 16]) -> bool {
    matches!(type_id, TEXT_TYPE | ANCHOR_TYPE | GROUP_TYPE)
}

pub(crate) fn member_loss(record_type: [u8; 16], count: usize) -> LossNote {
    InventorLossCode::SketchTextMemberNative.note(format!(
        "Retained {count} Inventor sketch text member record(s) of type {}: the record stores no curve, the curves that it names remain ordinary sketch entities, and no text outline enters a sketch profile.",
        crate::pmdc::type_id_string(record_type),
    ))
}

pub(crate) fn style_loss(count: usize) -> Option<LossNote> {
    InventorLossCode::SketchTextStyleNative.counted(count, |count| {
        format!(
            "Transferred {count} Inventor sketch text entity(ies) with stored text, rotation, and bounding frame; inline style codes, font, and cap height remain native."
        )
    })
}

fn read_point3(cursor: &mut Cursor<'_>, field: &'static str) -> Result<[f64; 3], CodecError> {
    Ok([
        cursor.f64(field)?.get(),
        cursor.f64(field)?.get(),
        cursor.f64(field)?.get(),
    ])
}

fn expect_u32(
    cursor: &mut Cursor<'_>,
    expected: u32,
    field: &'static str,
) -> Result<(), CodecError> {
    let value = cursor.u32(field)?;
    if value != expected {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc sketch text {field} is {value:#x}, expected {expected:#x}"
        )));
    }
    Ok(())
}

fn expect_empty_list(
    cursor: &mut Cursor<'_>,
    tag: u32,
    field: &'static str,
) -> Result<(), CodecError> {
    expect_u32(cursor, tag, field)?;
    expect_u32(cursor, 0, field)
}

pub(crate) fn parse_member(
    ctx: &DecodeContext<'_>,
    type_id: [u8; 16],
    payload: View<'_>,
    version: u8,
) -> Result<ParsedTextMember, CodecError> {
    if !matches!(version, 25 | 28) {
        return Err(CodecError::NotImplemented(format!(
            "Inventor PmDc sketch text member has unsupported segment version {version}"
        )));
    }
    let mut cursor = Cursor::new(payload);
    let parsed = match type_id {
        TEXT_TYPE => parse_text(ctx, &mut cursor, version)?,
        ANCHOR_TYPE => parse_anchor(&mut cursor, version)?,
        GROUP_TYPE => parse_group(&mut cursor, version)?,
        _ => {
            return Err(CodecError::malformed(
                "Inventor PmDc sketch text member type",
            ));
        }
    };
    cursor.finish("sketch text member")?;
    Ok(parsed)
}

fn parse_text(
    ctx: &DecodeContext<'_>,
    cursor: &mut Cursor<'_>,
    version: u8,
) -> Result<ParsedTextMember, CodecError> {
    content_header(cursor, version)?;
    let anchor = read_point3(cursor, "text anchor")?;
    let rotation = cursor.f64("text rotation")?.get();
    expect_u32(cursor, 0, "text reserved 0")?;
    let code_unit_count = cursor.u32("text code-unit count")?;
    expect_u32(cursor, 1, "text style count")?;
    let font_scale_bytes = cursor.take(4, "text font scale")?;
    let font_scale = View::f32_le_at(font_scale_bytes, 0)
        .ok_or_else(|| CodecError::malformed("Inventor sketch text font scale is truncated"))?;
    if !font_scale.is_finite() {
        return Err(CodecError::malformed(
            "Inventor sketch text font scale is not finite",
        ));
    }
    if cursor
        .take(TEXT_RESERVED_ZERO_LEN, "text reserved zeros")?
        .iter()
        .any(|b| *b != 0)
    {
        return Err(CodecError::malformed(
            "Inventor sketch text reserved bytes are nonzero",
        ));
    }
    let _style_height = cursor.f64("text style height")?.get();
    let text_1 = cursor.utf16(ctx, "text content")?;
    if usize::try_from(code_unit_count).ok() != Some(text_1.encode_utf16().count()) {
        return Err(CodecError::malformed(
            "Inventor sketch text code-unit count disagrees with payload",
        ));
    }
    expect_u32(cursor, 1, "text mid 0")?;
    expect_u32(cursor, 3, "text mid 1")?;
    expect_u32(cursor, 0, "text mid 2")?;
    expect_u32(cursor, 0, "text mid 3")?;
    expect_empty_list(cursor, EMPTY_TEXT_LIST_TAG, "text mid list 1")?;
    expect_empty_list(cursor, EMPTY_TEXT_LIST_TAG, "text mid list 2")?;
    let bbox_min = read_point3(cursor, "text bbox min")?;
    let bbox_max = read_point3(cursor, "text bbox max")?;
    cursor.u32("text style flags")?;
    cursor.u16("text sketch prefix")?;
    if cursor.u8("text sketch zero")? != 0 {
        return Err(CodecError::malformed(
            "Inventor sketch text sketch-reference prefix byte is nonzero",
        ));
    }
    let sketch_ref = cursor.reference("text sketch reference")?;
    if sketch_ref.index() == 0 {
        return Err(CodecError::malformed(
            "Inventor sketch text has a null sketch reference",
        ));
    }
    expect_empty_list(cursor, EMPTY_TEXT_LIST_TAG, "text tail list")?;
    let text_2 = cursor.utf16(ctx, "text content repeat")?;
    if text_1 != text_2 {
        return Err(CodecError::malformed(
            "Inventor sketch text copies do not match",
        ));
    }
    expect_u32(cursor, 0, "text tail zero")?;
    cursor.u16("text tail style")?;
    if cursor
        .take(TEXT_TAIL_ZERO_LEN, "text tail zeros")?
        .iter()
        .any(|b| *b != 0)
    {
        return Err(CodecError::malformed(
            "Inventor sketch text tail bytes are nonzero",
        ));
    }
    Ok(ParsedTextMember::Text {
        anchor,
        rotation,
        text: text_1,
        bbox_min,
        bbox_max,
        sketch_ref,
    })
}

fn parse_anchor(cursor: &mut Cursor<'_>, version: u8) -> Result<ParsedTextMember, CodecError> {
    header_with_stamps(cursor, version, 1)?;
    let point = cursor.reference("text anchor point")?;
    let text = cursor.reference("text anchor text")?;
    if point.index() == 0 || text.index() == 0 {
        return Err(CodecError::malformed(
            "Inventor sketch text anchor has a null reference",
        ));
    }
    expect_u32(cursor, 0, "text anchor reserved 0")?;
    expect_u32(cursor, 0, "text anchor reserved 1")?;
    Ok(ParsedTextMember::Anchor { point, text })
}

fn parse_group(cursor: &mut Cursor<'_>, version: u8) -> Result<ParsedTextMember, CodecError> {
    header_with_stamps(cursor, version, 1)?;
    let owner = cursor.reference("text group owner")?;
    if owner.index() == 0 {
        return Err(CodecError::malformed(
            "Inventor sketch text group has a null owner reference",
        ));
    }
    expect_empty_list(cursor, EMPTY_GROUP_LIST_TAG, "text group list 1")?;
    expect_empty_list(cursor, EMPTY_GROUP_LIST_TAG, "text group list 2")?;
    let expected_flags = if version == 25 { 0 } else { 0x10 };
    expect_u32(cursor, expected_flags, "text group flags")?;
    let mut entities = [PmDcReference::from_packed(0); GROUP_ENTITY_COUNT];
    for slot in &mut entities {
        let reference = cursor.reference("text group entity")?;
        if reference.index() == 0 {
            return Err(CodecError::malformed(
                "Inventor sketch text group has a null entity reference",
            ));
        }
        *slot = reference;
    }
    if cursor.u8("text group trailer byte")? != 0 {
        return Err(CodecError::malformed(
            "Inventor sketch text group trailer byte is nonzero",
        ));
    }
    let scale = cursor.f64("text group scale")?.get();
    if scale != 1.0 {
        return Err(CodecError::malformed(
            "Inventor sketch text group scale is not 1.0",
        ));
    }
    Ok(ParsedTextMember::Group { entities })
}

/// Admits only text member records that are actually listed by a sketch, so
/// annotation leader text records sharing `TEXT_TYPE` are left untouched.
pub(super) fn admit_members(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    inventory: &mut SketchInventory,
) {
    let listed: HashSet<(&str, u32)> = inventory
        .sketches
        .iter()
        .flat_map(|sketch| {
            let token = sketch.identity.segment_token.as_str();
            sketch
                .entities
                .references()
                .iter()
                .filter_map(move |reference| Some((token, reference.record_ordinal()?)))
        })
        .collect();
    let mut parsed_by_key = HashMap::new();
    for (segment, version, table) in
        document.readable_tables(&[SegmentKind::PmDc, SegmentKind::AmDc])
    {
        let token = segment.pair.token.key().as_str();
        for record in &table.records {
            if !is_text_member_type(record.type_id) || !listed.contains(&(token, record.ordinal)) {
                continue;
            }
            if let Ok(parsed) = parse_member(ctx, record.type_id, record.payload, version) {
                parsed_by_key.insert((token.to_owned(), record.ordinal), parsed);
            }
        }
    }
    for member in &mut inventory.text_members {
        if member.parsed.is_none() {
            member.parsed = parsed_by_key.remove(&(
                member.segment_token.as_str().to_owned(),
                member.record_ordinal,
            ));
        }
    }
}

/// Cross-validates each `(text, anchor, group)` trio listed by a projected
/// sketch and returns neutral `ReadSketchText` entries along with the member
/// keys consumed by them.
pub(super) fn resolve_texts(
    inventory: &SketchInventory,
    read_sketches: &[ReadSketch],
    read_entities: &[ReadEntity],
) -> (Vec<ReadSketchText>, Vec<(String, u32)>) {
    let sketch_by_native: HashMap<&str, &ReadSketch> = read_sketches
        .iter()
        .filter_map(|sketch| Some((sketch.native_ref.as_deref()?, sketch)))
        .collect();
    let members_by_key: HashMap<(&str, u32), &TextMember> = inventory
        .text_members
        .iter()
        .map(|member| {
            (
                (member.segment_token.as_str(), member.record_ordinal),
                member,
            )
        })
        .collect();
    let entity_by_ref: HashMap<(&str, u32), &ReadEntity> = read_entities
        .iter()
        .filter_map(|entity| {
            let native = entity.native_ref.as_deref()?;
            let (_, tail) = native.rsplit_once('#')?;
            let (token, ordinal) = tail.rsplit_once('-')?;
            Some(((token, ordinal.parse::<u32>().ok()?), entity))
        })
        .collect();

    let mut texts = Vec::new();
    let mut consumed = Vec::new();
    for sketch in &inventory.sketches {
        let token = sketch.identity.segment_token.as_str();
        let sketch_id_text = sketch.id();
        let Some(read_sketch) = sketch_by_native.get(sketch_id_text.as_str()) else {
            continue;
        };
        let mut sketch_texts = Vec::new();
        let mut sketch_anchors = Vec::new();
        let mut sketch_groups = Vec::new();
        for reference in sketch.entities.references() {
            let Some(ordinal) = reference.record_ordinal() else {
                continue;
            };
            let Some(member) = members_by_key.get(&(token, ordinal)) else {
                continue;
            };
            match &member.parsed {
                Some(ParsedTextMember::Text {
                    anchor,
                    rotation,
                    text,
                    bbox_min,
                    bbox_max,
                    sketch_ref,
                }) => sketch_texts.push((
                    ordinal,
                    *anchor,
                    *rotation,
                    text,
                    *bbox_min,
                    *bbox_max,
                    *sketch_ref,
                )),
                Some(ParsedTextMember::Anchor { point, text }) => {
                    sketch_anchors.push((ordinal, *point, *text));
                }
                Some(ParsedTextMember::Group { entities }) => {
                    sketch_groups.push((ordinal, *entities));
                }
                None => {}
            }
        }
        for (text_ord, anchor, rotation, raw_text, bbox_min, bbox_max, sketch_ref) in sketch_texts {
            if sketch_ref.record_ordinal() != Some(sketch.identity.record_ordinal) {
                continue;
            }
            let Some(content) = NonBlankString::new(raw_text.clone()) else {
                continue;
            };
            let Some(angle) = Angle::new(rotation) else {
                continue;
            };
            let matching_anchors: Vec<_> = sketch_anchors
                .iter()
                .filter(|(_, _, target)| target.record_ordinal() == Some(text_ord))
                .collect();
            let [(anchor_ord, anchor_point_ref, _)] = matching_anchors.as_slice() else {
                continue;
            };
            let Some(anchor_point_ord) = anchor_point_ref.record_ordinal() else {
                continue;
            };
            let Some(anchor_entity) = entity_by_ref.get(&(token, anchor_point_ord)) else {
                continue;
            };
            if anchor_entity.sketch != read_sketch.id {
                continue;
            }
            let Some(PlanarCurve::Point(anchor_pos)) = &anchor_entity.curve.planar else {
                continue;
            };
            let expected_anchor = [anchor[0] * MM_PER_CM, anchor[1] * MM_PER_CM];
            if distance2([anchor_pos.get().u, anchor_pos.get().v], expected_anchor)
                > TEXT_GEOMETRY_TOL_MM
            {
                continue;
            }
            let Some(expected_corners) =
                rotated_bbox_corners_mm(anchor, rotation, bbox_min, bbox_max)
            else {
                continue;
            };
            let matching_groups: Vec<_> = sketch_groups
                .iter()
                .filter_map(|(group_ord, entities)| {
                    let frame = validate_group(
                        token,
                        &read_sketch.id,
                        entities,
                        anchor_point_ord,
                        &expected_corners,
                        &entity_by_ref,
                    )?;
                    Some((*group_ord, frame))
                })
                .collect();
            let [(group_ord, frame)] = matching_groups.as_slice() else {
                continue;
            };
            let native_ref = format!("inventor:rse:record#{token}-{text_ord}");
            let Ok(id) =
                SketchEntityId::mint(format!("inventor:design:sketch-entity#{token}-{text_ord}"))
            else {
                continue;
            };
            if native_record_id(native_ref.clone()).is_none() {
                continue;
            }
            texts.push(ReadSketchText {
                id,
                sketch: read_sketch.id.clone(),
                native_ref,
                content,
                angle,
                anchor_point: anchor_entity.id.clone(),
                frame: frame.clone(),
            });
            for ordinal in [text_ord, *anchor_ord, *group_ord] {
                consumed.push((token.to_owned(), ordinal));
            }
        }
    }
    (texts, consumed)
}

fn validate_group(
    token: &str,
    sketch_id: &cadmpeg_ir::design::ids::SketchId,
    entities: &[PmDcReference; GROUP_ENTITY_COUNT],
    anchor_point_ord: u32,
    expected_corners: &[[f64; 2]; 4],
    entity_by_ref: &HashMap<(&str, u32), &ReadEntity>,
) -> Option<Vec<SketchEntityId>> {
    let mut lines = Vec::new();
    let mut points = Vec::new();
    let mut seen_ordinals = HashSet::new();
    for reference in entities {
        let ordinal = reference.record_ordinal()?;
        if !seen_ordinals.insert(ordinal) {
            return None;
        }
        let entity = entity_by_ref.get(&(token, ordinal))?;
        if entity.sketch != *sketch_id {
            return None;
        }
        match &entity.curve.planar {
            Some(PlanarCurve::Line { .. }) => lines.push(entity.id.clone()),
            Some(PlanarCurve::Point(pos)) => {
                points.push((ordinal, [pos.get().u, pos.get().v]));
            }
            _ => return None,
        }
    }
    if lines.len() != 4 || points.len() != 4 {
        return None;
    }
    if !points
        .iter()
        .any(|(ordinal, _)| *ordinal == anchor_point_ord)
    {
        return None;
    }
    let mut matched = [false; 4];
    for (_, pos) in &points {
        let slot = expected_corners
            .iter()
            .enumerate()
            .find(|(index, corner)| {
                !matched[*index] && distance2(*pos, **corner) <= TEXT_GEOMETRY_TOL_MM
            })?;
        matched[slot.0] = true;
    }
    Some(lines)
}

fn rotated_bbox_corners_mm(
    anchor: [f64; 3],
    rotation: f64,
    bbox_min: [f64; 3],
    bbox_max: [f64; 3],
) -> Option<[[f64; 2]; 4]> {
    if !anchor.iter().all(|v| v.is_finite())
        || !bbox_min.iter().all(|v| v.is_finite())
        || !bbox_max.iter().all(|v| v.is_finite())
        || !rotation.is_finite()
    {
        return None;
    }
    let (sin, cos) = rotation.sin_cos();
    let corners = [
        [bbox_min[0], bbox_min[1]],
        [bbox_min[0], bbox_max[1]],
        [bbox_max[0], bbox_max[1]],
        [bbox_max[0], bbox_min[1]],
    ];
    Some(corners.map(|corner| {
        let dx = corner[0] - anchor[0];
        let dy = corner[1] - anchor[1];
        [
            (anchor[0] + dx * cos - dy * sin) * MM_PER_CM,
            (anchor[1] + dx * sin + dy * cos) * MM_PER_CM,
        ]
    }))
}

fn distance2(a: [f64; 2], b: [f64; 2]) -> f64 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}
