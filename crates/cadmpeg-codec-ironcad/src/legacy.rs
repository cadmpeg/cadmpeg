// SPDX-License-Identifier: Apache-2.0
//! Legacy scene streams (`ver=0x11` and `ver=0x14`): unframed
//! `Public Access` trees, `Shape Contents` object tables (`0x88`, `0x9c`,
//! `0x9d`), `Shape Data` placement and B-rep references, and flat
//! `u32`-length-prefixed ACIS SAT records.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

pub(crate) const ACCESS_TAG_V14: u16 = 0xfffb;
pub(crate) const ACCESS_TAG_V11: u16 = 0xfffd;

pub(crate) const SC_VERSION_V11: u32 = 0x88;
pub(crate) const SC_VERSION_V14_A: u32 = 0x9c;
pub(crate) const SC_VERSION_V14_B: u32 = 0x9d;

const PART_BREP_ITEM: u16 = 0x0c;
const PLACEMENT_ITEM: u16 = 0x04;
const ITEM_LEN: usize = 24;
const ITEM_FLAGS: [u16; 3] = [0x0000, 0x0014, 0x8003];

const PLACEMENT_KIND_A: u32 = 4;
const PLACEMENT_KIND_B: u32 = 6;
const PARAM_UNSET: u16 = 0x1000;
const PARAM_SET: u16 = 0x0000;
const SUBTYPE_INT: u16 = 0x0100;

const M_TO_MM: f64 = 1000.0;
const CM_TO_MM: f64 = 10.0;
const EPS_AXIS: f64 = 1.0e-12;

// resource-cap: MAX_TREE_DEPTH = 1
const MAX_TREE_DEPTH: usize = 64;
// resource-cap: MAX_COPY_PATH = 1
const MAX_COPY_PATH: usize = 64;
// resource-cap: MAX_PROP_BLOCKS = 1
const MAX_PROP_BLOCKS: usize = 64;
// resource-cap: MAX_SC_ITEMS = 1
const MAX_SC_ITEMS: usize = 256;

#[derive(Debug)]
pub(crate) struct LegacyError(CodecError);

impl From<ParseError> for LegacyError {
    fn from(error: ParseError) -> Self {
        Self(error.into())
    }
}

impl From<LegacyError> for CodecError {
    fn from(error: LegacyError) -> Self {
        error.0
    }
}

fn malformed(message: impl Into<String>) -> LegacyError {
    LegacyError(CodecError::Malformed(message.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacyVersion {
    /// Legacy centimetre scene (`Document Data` version `0x11`, `Shape Contents`
    /// version `0x88`, `Public Access` tag `0xfffd`, SAT streams in `Shape Data`).
    V11,
    /// Legacy metre scene (`Document Data` version `0x14`, `Shape Contents`
    /// version `0x9c` or `0x9d`, `Public Access` tag `0xfffb`, SAT streams in
    /// `0x10000`-framed `Brep Data`).
    V14,
}

impl LegacyVersion {
    pub(crate) const fn translation_to_mm(self) -> f64 {
        match self {
            Self::V11 => CM_TO_MM,
            Self::V14 => M_TO_MM,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyAccessTree {
    pub(crate) version: LegacyVersion,
    pub(crate) top_level_ids: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyPartObject {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) brep_span: Range<usize>,
    pub(crate) placement_span: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyShapeContents {
    pub(crate) version: LegacyVersion,
    pub(crate) parts: Vec<LegacyPartObject>,
}

#[derive(Debug, Clone)]
pub(crate) struct LegacyPartRecord<'a> {
    pub(crate) name: String,
    pub(crate) transform: Option<Transform>,
    pub(crate) sats: Vec<View<'a>>,
    pub(crate) brep_offset: Option<usize>,
    pub(crate) brep_end: Option<usize>,
}

pub(crate) fn is_legacy_public_access(bytes: &[u8]) -> bool {
    matches!(
        View::u16_le_at(bytes, 0),
        Some(ACCESS_TAG_V14 | ACCESS_TAG_V11)
    )
}

pub(crate) fn is_legacy_shape_contents(bytes: &[u8]) -> bool {
    matches!(
        View::u32_le_at(bytes, 0),
        Some(SC_VERSION_V11 | SC_VERSION_V14_A | SC_VERSION_V14_B)
    )
}

pub(crate) fn parse_public_access(view: View<'_>) -> Result<LegacyAccessTree, LegacyError> {
    let mut cursor = view;
    let tag = cursor.req_u16_le()?;
    let version = match tag {
        ACCESS_TAG_V14 => LegacyVersion::V14,
        ACCESS_TAG_V11 => LegacyVersion::V11,
        _ => return Err(malformed("legacy `Public Access` tag is unrecognized")),
    };
    let mut cursor = view;
    let root = parse_access_node(&mut cursor, tag, 0)?;
    Ok(LegacyAccessTree {
        version,
        top_level_ids: root.children.into_iter().map(|child| child.id).collect(),
    })
}

struct AccessNode {
    id: u32,
    children: Vec<AccessNode>,
}

fn parse_access_node(
    cursor: &mut View<'_>,
    tag: u16,
    depth: usize,
) -> Result<AccessNode, LegacyError> {
    if depth >= MAX_TREE_DEPTH {
        return Err(malformed("legacy `Public Access` tree exceeds depth limit"));
    }
    if cursor.req_u16_le()? != tag {
        return Err(malformed("legacy `Public Access` node tag mismatch"));
    }
    let id = cursor.req_u32_le()?;
    let mut path_len = 0usize;
    loop {
        let word = cursor.req_u32_le()?;
        if word == 0 {
            break;
        }
        path_len += 1;
        if path_len > MAX_COPY_PATH {
            return Err(malformed(
                "legacy `Public Access` copy path exceeds depth limit",
            ));
        }
    }
    let has_children = cursor.req_u32_le()?;
    let has_props = cursor.req_u32_le()?;
    let trailer_len = if tag == ACCESS_TAG_V14 { 17 } else { 16 };
    let mut children = Vec::new();
    if has_children != 0 {
        let count = cursor.req_u32_le()?;
        let count = cursor
            .counted(u64::from(count), 18)
            .ok_or_else(|| malformed("legacy `Public Access` child count exceeds stream"))?;
        children.reserve(count.get());
        for _ in 0..count.get() {
            children.push(parse_access_node(cursor, tag, depth + 1)?);
        }
        skip_prop_blocks(cursor)?;
        cursor.req_take(trailer_len)?;
    } else {
        if has_props != 0 {
            skip_prop_blocks(cursor)?;
        }
        cursor.req_take(trailer_len)?;
    }
    Ok(AccessNode { id, children })
}

fn skip_prop_blocks(cursor: &mut View<'_>) -> Result<(), LegacyError> {
    let count = cursor.req_u32_le()?;
    let Ok(count) = usize::try_from(count) else {
        return Err(malformed(
            "legacy `Public Access` property block count exceeds limit",
        ));
    };
    if count > MAX_PROP_BLOCKS {
        return Err(malformed(
            "legacy `Public Access` property block count exceeds limit",
        ));
    }
    for _ in 0..count {
        // 16-byte class GUID + 1-byte flag.
        cursor.req_take(17)?;
        let data_len = cursor.req_u32_le()?;
        let data_len = cursor
            .counted(u64::from(data_len), 1)
            .ok_or_else(|| malformed("legacy `Public Access` property block exceeds stream"))?;
        cursor.req_take(data_len.get())?;
    }
    Ok(())
}

pub(crate) fn parse_shape_contents(view: View<'_>) -> Result<LegacyShapeContents, LegacyError> {
    let bytes = view.window();
    let version = match View::u32_le_at(bytes, 0) {
        Some(SC_VERSION_V11) => LegacyVersion::V11,
        Some(SC_VERSION_V14_A | SC_VERSION_V14_B) => LegacyVersion::V14,
        _ => return Err(malformed("legacy `Shape Contents` version is unrecognized")),
    };
    let marker = PART_BREP_ITEM.to_le_bytes();
    let mut parts = Vec::new();
    let mut seen_ids = HashSet::<u32>::new();
    let mut at = 0usize;
    while let Some(found) = find_from(bytes, &marker, at) {
        if let Some((part, next)) = parse_part_object_at(bytes, found) {
            if seen_ids.insert(part.id) {
                parts.push(part);
            }
            at = next;
        } else {
            at = found + 1;
        }
    }
    Ok(LegacyShapeContents { version, parts })
}

fn parse_part_object_at(bytes: &[u8], start: usize) -> Option<(LegacyPartObject, usize)> {
    let kind = View::u16_le_at(bytes, start)?;
    if kind != PART_BREP_ITEM {
        return None;
    }
    let flags = View::u16_le_at(bytes, start + 2)?;
    if !ITEM_FLAGS.contains(&flags) {
        return None;
    }
    if View::u32_le_at(bytes, start + 4)? != 1 || View::u32_le_at(bytes, start + 12)? != 0 {
        return None;
    }
    let brep_start = usize::try_from(View::u64_le_at(bytes, start + 16)?).ok()?;
    let brep_end = usize::try_from(View::u64_le_at(bytes, start + ITEM_LEN + 16)?).ok()?;
    if brep_end < brep_start {
        return None;
    }
    let mut cur = start;
    let mut items = 0usize;
    loop {
        if items >= MAX_SC_ITEMS {
            return None;
        }
        let item_kind = View::u16_le_at(bytes, cur)?;
        if item_kind == 0 {
            cur = cur.checked_add(ITEM_LEN)?;
            break;
        }
        if View::u32_le_at(bytes, cur + 4)? != 1 || View::u32_le_at(bytes, cur + 12)? != 0 {
            return None;
        }
        cur = cur.checked_add(ITEM_LEN)?;
        items += 1;
    }
    let id = View::u32_le_at(bytes, cur)?;
    let name_len = usize::from(*bytes.get(cur + 4)?);
    let name_start = cur + 5;
    let name_end = name_start.checked_add(name_len)?;
    let name_raw = bytes.get(name_start..name_end)?;
    if !name_raw
        .iter()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_control())
    {
        return None;
    }
    if View::u32_le_at(bytes, name_end)? != 0 {
        return None;
    }
    let name = std::str::from_utf8(name_raw).ok()?.to_owned();
    let mut s2 = name_end + 4;
    let mut placement_span = None;
    let mut s2_items = 0usize;
    while s2 + ITEM_LEN <= bytes.len() && s2_items < MAX_SC_ITEMS {
        let item_kind = View::u16_le_at(bytes, s2)?;
        if item_kind == 0 {
            s2 += ITEM_LEN;
            break;
        }
        if item_kind == PLACEMENT_ITEM {
            let p_start = usize::try_from(View::u64_le_at(bytes, s2 + 16)?).ok();
            let p_end = View::u64_le_at(bytes, s2 + ITEM_LEN + 16)
                .and_then(|end| usize::try_from(end).ok());
            if let (Some(p_start), Some(p_end)) = (p_start, p_end) {
                if p_end > p_start {
                    placement_span = Some(p_start..p_end);
                }
            }
        }
        s2 += ITEM_LEN;
        s2_items += 1;
    }
    Some((
        LegacyPartObject {
            id,
            name,
            brep_span: brep_start..brep_end,
            placement_span,
        },
        s2,
    ))
}

pub(crate) fn parse_placement_transform(
    shape_data: View<'_>,
    span: Range<usize>,
    version: LegacyVersion,
) -> Option<Transform> {
    let start = shape_data.start().checked_add(span.start)?;
    let end = shape_data.start().checked_add(span.end)?;
    let mut cursor = shape_data.child(start, end)?;
    let _flags = cursor.req_u32_le().ok()?;
    let _marker = cursor.req_i32_le().ok()?;
    if cursor.req_u32_le().ok()? != PLACEMENT_KIND_A
        || cursor.req_u32_le().ok()? != PLACEMENT_KIND_B
        || cursor.req_u32_le().ok()? != 0
    {
        return None;
    }
    let count = cursor.req_u32_le().ok()?;
    let count = cursor.counted(u64::from(count), 22)?;
    let mut translation = [0.0_f64; 3];
    let mut axis = [0.0_f64; 3];
    let mut angle = 0.0_f64;
    for _ in 0..count.get() {
        if cursor.req_u32_le().ok()? != 0 {
            return None;
        }
        let slot = cursor.req_u32_le().ok()?;
        if cursor.req_u32_le().ok()? != 1 {
            return None;
        }
        let has_formula = cursor.req_u32_le().ok()?;
        if has_formula != 0 {
            cursor.req_take(8).ok()?;
            let flen = usize::from(cursor.req_u8().ok()?);
            cursor.req_take(flen).ok()?;
        }
        let subtype = cursor.req_u16_le().ok()?;
        if cursor.req_u16_le().ok()? != 1 {
            return None;
        }
        let flag = cursor.req_u16_le().ok()?;
        match flag {
            PARAM_UNSET => {}
            PARAM_SET => match subtype {
                1 | 2 | 4 => {
                    let value = cursor.req_f64_le().ok()?;
                    if !value.is_finite() {
                        return None;
                    }
                    match slot {
                        1 => translation[0] = value,
                        2 => translation[1] = value,
                        3 => translation[2] = value,
                        4 => axis[0] = value,
                        5 => axis[1] = value,
                        6 => axis[2] = value,
                        7 => angle = value,
                        _ => {}
                    }
                }
                SUBTYPE_INT => {
                    cursor.req_take(4).ok()?;
                }
                _ => return None,
            },
            _ => return None,
        }
    }
    let scale = version.translation_to_mm();
    let t = [
        translation[0] * scale,
        translation[1] * scale,
        translation[2] * scale,
    ];
    let r = rodrigues(axis, angle);
    Transform::from_matrix([
        [r[0][0], r[0][1], r[0][2], t[0]],
        [r[1][0], r[1][1], r[1][2], t[1]],
        [r[2][0], r[2][1], r[2][2], t[2]],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

fn rodrigues(axis: [f64; 3], angle: f64) -> [[f64; 3]; 3] {
    let norm = (axis[0] * axis[0] + axis[1] * axis[1] + axis[2] * axis[2]).sqrt();
    if norm < EPS_AXIS || angle.abs() < EPS_AXIS {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let [ax, ay, az] = [axis[0] / norm, axis[1] / norm, axis[2] / norm];
    let (sin_a, cos_a) = angle.sin_cos();
    let one_minus_cos = 1.0 - cos_a;
    [
        [
            one_minus_cos * ax * ax + cos_a,
            one_minus_cos * ax * ay - sin_a * az,
            one_minus_cos * ax * az + sin_a * ay,
        ],
        [
            one_minus_cos * ax * ay + sin_a * az,
            one_minus_cos * ay * ay + cos_a,
            one_minus_cos * ay * az - sin_a * ax,
        ],
        [
            one_minus_cos * ax * az - sin_a * ay,
            one_minus_cos * ay * az + sin_a * ax,
            one_minus_cos * az * az + cos_a,
        ],
    ]
}

/// Reads the `Brep Data` byte offset stored at the start of a `ver=0x14`
/// `Shape Data` `kind=0x0c` part B-rep item (`(1, 1, offset)`).
pub(crate) fn part_brep_offset(shape_data: View<'_>, span: &Range<usize>) -> Option<usize> {
    let start = shape_data.start().checked_add(span.start)?;
    let end = start.checked_add(12)?;
    let mut cursor = shape_data.child(start, end)?;
    let w0 = cursor.req_u32_le().ok()?;
    let w1 = cursor.req_u32_le().ok()?;
    let offset = cursor.req_u32_le().ok()?;
    if w0 == 1 && w1 == 1 {
        usize::try_from(offset).ok()
    } else {
        None
    }
}

/// Reads a single legacy `(1, 1, count)` SAT record at `offset` in `brep`,
/// returning `(record_end_offset, sat_views)`.
pub(crate) fn brep_record_sats(
    brep: View<'_>,
    offset: usize,
) -> Result<(usize, Vec<View<'_>>), LegacyError> {
    let start = brep
        .start()
        .checked_add(offset)
        .ok_or_else(|| malformed("legacy B-rep offset overflow"))?;
    let mut cursor = brep
        .child(start, brep.end())
        .ok_or_else(|| malformed("legacy B-rep offset exceeds payload"))?;
    let record_len = cursor.req_u32_le()?;
    let record_len = cursor
        .counted(u64::from(record_len), 1)
        .ok_or_else(|| malformed("legacy B-rep record exceeds payload"))?;
    let record_view = cursor.req_take_child(record_len.get())?;
    let record_end = offset + 4 + record_len.get();
    let sats = parse_sat_record_body(record_view)?;
    Ok((record_end, sats))
}

fn parse_sat_record_body(record: View<'_>) -> Result<Vec<View<'_>>, LegacyError> {
    let mut cursor = record;
    let w1 = cursor.req_u32_le()?;
    let w2 = cursor.req_u32_le()?;
    let count = cursor.req_u32_le()?;
    if w1 != 1 || w2 != 1 || count == 0 {
        return Err(malformed(format!(
            "legacy B-rep record header ({w1}, {w2}, {count}) is unrecognized"
        )));
    }
    let count = cursor
        .counted(u64::from(count), 4)
        .ok_or_else(|| malformed("legacy B-rep SAT count exceeds record"))?;
    let mut sats = Vec::with_capacity(count.get());
    for _ in 0..count.get() {
        let sat_len = cursor.req_u32_le()?;
        let sat_len = cursor
            .counted(u64::from(sat_len), 1)
            .ok_or_else(|| malformed("legacy B-rep SAT length exceeds record"))?;
        let sat = cursor.req_take_child(sat_len.get())?;
        if !cadmpeg_asm::sat::has_text_magic(sat.window()) {
            return Err(malformed("legacy B-rep record holds no ACIS text header"));
        }
        sats.push(sat);
    }
    if !cursor.unread().is_empty() {
        return Err(malformed(
            "legacy B-rep record holds trailing bytes after its SAT streams",
        ));
    }
    Ok(sats)
}

/// Extracts the embedded `[1, 1, sat_len][SAT text]` stream inside a `ver=0x11`
/// `Shape Data` `kind=0x0c` part B-rep span.
pub(crate) fn embedded_shape_data_sats<'a>(
    shape_data: View<'a>,
    span: &Range<usize>,
) -> Result<Vec<View<'a>>, LegacyError> {
    let start = shape_data
        .start()
        .checked_add(span.start)
        .ok_or_else(|| malformed("legacy `Shape Data` span overflow"))?;
    let end = shape_data
        .start()
        .checked_add(span.end)
        .ok_or_else(|| malformed("legacy `Shape Data` span overflow"))?;
    let chunk = shape_data
        .child(start, end)
        .ok_or_else(|| malformed("legacy `Shape Data` span exceeds stream"))?;
    let bytes = chunk.window();
    let prefix = [1_u32.to_le_bytes(), 1_u32.to_le_bytes()].concat();
    let mut at = 0usize;
    while let Some(found) = find_from(bytes, &prefix, at) {
        if let Some(sat_len) = View::u32_le_at(bytes, found + 8) {
            let sat_start = found + 12;
            if let Some(sat_end) = usize::try_from(sat_len)
                .ok()
                .filter(|len| *len > 0)
                .and_then(|len| sat_start.checked_add(len))
                .filter(|end| *end <= bytes.len())
            {
                let candidate = &bytes[sat_start..sat_end];
                if cadmpeg_asm::sat::has_text_magic(candidate)
                    && candidate.trim_ascii_end().ends_with(b"End-of-ACIS-data")
                {
                    let view = chunk
                        .child(chunk.start() + sat_start, chunk.start() + sat_end)
                        .ok_or_else(|| malformed("embedded SAT view escapes span"))?;
                    return Ok(vec![view]);
                }
            }
        }
        at = found + 1;
    }
    Err(malformed(
        "legacy `Shape Data` part item holds no ACIS SAT stream",
    ))
}

/// Collects active feature-shape SAT records in `brep` within `0..limit`,
/// skipping empty 4-byte placeholder records and any offset belonging to an
/// active part result.
pub(crate) fn feature_records_in_range<'a>(
    brep: View<'a>,
    limit: usize,
    part_offsets: &[usize],
) -> Vec<View<'a>> {
    let mut out = Vec::new();
    let bytes = brep.window();
    let limit = limit.min(bytes.len());
    let mut pos = 0usize;
    while pos + 4 <= limit {
        let Some(rlen) = View::u32_le_at(bytes, pos).and_then(|len| usize::try_from(len).ok())
        else {
            break;
        };
        let Some(end) = pos.checked_add(4).and_then(|base| base.checked_add(rlen)) else {
            break;
        };
        if end > limit {
            break;
        }
        if rlen != 4 && !part_offsets.contains(&pos) {
            if let Some(rec_view) = brep.child(brep.start() + pos + 4, brep.start() + end) {
                if let Ok(sats) = parse_sat_record_body(rec_view) {
                    out.extend(sats);
                } else {
                    break;
                }
            }
        }
        pos = end;
    }
    out
}

/// Walks a legacy `Brep Data` stream when `Shape Contents` or `Shape Data` is
/// unavailable, returning `(is_result, sat_views)` for each complete record.
pub(crate) fn fallback_brep_records(brep: View<'_>) -> Vec<(bool, Vec<View<'_>>)> {
    let bytes = brep.window();
    let mut records = Vec::new();
    let mut pos = 0usize;
    while pos + 4 <= bytes.len() {
        let Some(rlen) = View::u32_le_at(bytes, pos).and_then(|len| usize::try_from(len).ok())
        else {
            break;
        };
        let Some(end) = pos.checked_add(4).and_then(|base| base.checked_add(rlen)) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        if rlen == 4 {
            pos = end;
            continue;
        }
        let Some(rec_view) = brep.child(brep.start() + pos + 4, brep.start() + end) else {
            break;
        };
        match parse_sat_record_body(rec_view) {
            Ok(sats) => records.push((false, sats)),
            Err(_) => break,
        }
        pos = end;
    }
    if let Some((is_result, _)) = records.last_mut() {
        *is_result = true;
    }
    records
}

/// Resolves active legacy parts by combining `Public Access`, `Shape Contents`,
/// `Shape Data`, and optional `Brep Data`.
pub(crate) fn resolve_parts<'a>(
    access: &LegacyAccessTree,
    contents: &LegacyShapeContents,
    shape_data: View<'a>,
    brep: Option<View<'a>>,
) -> Result<Vec<LegacyPartRecord<'a>>, LegacyError> {
    if access.version != contents.version {
        return Err(malformed(
            "legacy `Public Access` and `Shape Contents` versions disagree",
        ));
    }
    let by_id: HashMap<u32, &LegacyPartObject> =
        contents.parts.iter().map(|part| (part.id, part)).collect();
    let mut out = Vec::new();
    for &id in &access.top_level_ids {
        let Some(part) = by_id.get(&id) else {
            continue;
        };
        let transform = part
            .placement_span
            .clone()
            .and_then(|span| parse_placement_transform(shape_data, span, contents.version));
        match (contents.version, brep) {
            (LegacyVersion::V14, Some(brep)) => {
                let offset = part_brep_offset(shape_data, &part.brep_span).ok_or_else(|| {
                    malformed(format!(
                        "legacy part `{}` has no valid `Brep Data` offset in `Shape Data`",
                        part.name
                    ))
                })?;
                let (end, sats) = brep_record_sats(brep, offset)?;
                out.push(LegacyPartRecord {
                    name: part.name.clone(),
                    transform,
                    sats,
                    brep_offset: Some(offset),
                    brep_end: Some(end),
                });
            }
            (LegacyVersion::V11, _) => {
                let sats = embedded_shape_data_sats(shape_data, &part.brep_span)?;
                out.push(LegacyPartRecord {
                    name: part.name.clone(),
                    transform,
                    sats,
                    brep_offset: None,
                    brep_end: None,
                });
            }
            (LegacyVersion::V14, None) => {
                return Err(malformed(
                    "legacy `ver=0x14` scene requires `Brep Data` to resolve part bodies",
                ));
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
