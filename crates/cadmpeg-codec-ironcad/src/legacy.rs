// SPDX-License-Identifier: Apache-2.0
//! Legacy scene streams (`ver=0x11` and `ver=0x14`): unframed
//! `Public Access` trees, `Shape Contents` object tables (`0x88`, `0x9c`,
//! `0x9d`), `Shape Data` placement and B-rep references, and flat
//! `u32`-length-prefixed ACIS SAT records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at;
use std::collections::HashMap;
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{ParseError, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::loss::IronCadLossCode;
use crate::parameter_table::{frame, ParameterTable, FRAME_PREFIX, PLACEMENT_TABLE};
use crate::placement::M_TO_MM;
use crate::units::ascii_string;

pub(crate) const ACCESS_TAG_V14: u16 = 0xfffb;
pub(crate) const ACCESS_TAG_V11: u16 = 0xfffd;

pub(crate) const SC_VERSION_V11: u32 = 0x88;
pub(crate) const SC_VERSION_V14_A: u32 = 0x9c;
pub(crate) const SC_VERSION_V14_B: u32 = 0x9d;

const PART_BREP_ITEM: u16 = 0x0c;
const PLACEMENT_ITEM: u16 = 0x04;
const SMARTPAINT_ITEM: u16 = 0x07;
const FACET_MESH_ITEM: u16 = 0x0a;
const ITEM_LEN: usize = 24;
const ITEM_FLAGS: [u16; 3] = [0x0000, 0x0014, 0x8003];

const CM_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;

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
    /// The active parts of the scene.
    pub(crate) parts: Vec<AccessNode>,
}

/// An object of the scene tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccessNode {
    pub(crate) id: u32,
    /// The identifiers from the part of the object that this one repeats down
    /// to that object. Empty where the object repeats none.
    pub(crate) copy_path: Vec<u32>,
    pub(crate) children: Vec<AccessNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyPartObject {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) brep_span: Range<usize>,
    pub(crate) placement_span: Option<Range<usize>>,
    pub(crate) smartpaint_span: Option<Range<usize>>,
    pub(crate) facet_span: Option<Range<usize>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyShapeContents {
    pub(crate) version: LegacyVersion,
    pub(crate) parts: Vec<LegacyPartObject>,
}

#[derive(Debug, Clone)]
pub(crate) struct LegacyPartRecord<'a> {
    pub(crate) node: AccessNode,
    pub(crate) name: String,
    pub(crate) transform: Option<Transform>,
    pub(crate) smartpaint: Option<crate::appearance::SmartPaint>,
    pub(crate) facet_mesh: Option<crate::appearance::FacetMesh>,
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
        parts: root.children,
    })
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
    let mut copy_path = Vec::new();
    loop {
        let word = cursor.req_u32_le()?;
        if word == 0 {
            break;
        }
        if copy_path.len() == MAX_COPY_PATH {
            return Err(malformed(
                "legacy `Public Access` copy path exceeds depth limit",
            ));
        }
        copy_path.push(word);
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
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| malformed("legacy `Public Access` nesting depth overflows"))?;
        for _ in 0..count.get() {
            children.push(parse_access_node(cursor, tag, next_depth)?);
        }
        skip_prop_blocks(cursor)?;
        cursor.req_take(trailer_len)?;
    } else {
        if has_props != 0 {
            skip_prop_blocks(cursor)?;
        }
        cursor.req_take(trailer_len)?;
    }
    Ok(AccessNode {
        id,
        copy_path,
        children,
    })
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
    let mut at = 0usize;
    while let Some(found) = find_from(bytes, &marker, at) {
        if let Some((part, next)) = parse_part_object_at(bytes, found) {
            parts.push(part);
            at = next;
        } else {
            let Some(next) = found.checked_add(1) else {
                break;
            };
            at = next;
        }
    }
    Ok(LegacyShapeContents { version, parts })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Item {
    pub(crate) kind: u16,
    pub(crate) span: Range<usize>,
}

/// The identity and name of the legacy object whose head is at `at`, and the
/// start of its second item list.
pub(crate) fn object_head(contents: &[u8], at: usize) -> Option<(u32, String, usize)> {
    let id = View::u32_le_at(contents, at)?;
    let mut after = at.checked_add(4)?;
    let name = ascii_string(contents, &mut after)?;
    (View::u32_le_at(contents, after)? == 0).then_some((id, name, after.checked_add(4)?))
}

/// The items of the list at `at` of a legacy object, and the end of the list.
/// An item ends where the next one starts.
pub(crate) fn object_items(contents: &[u8], mut at: usize) -> Option<(Vec<Item>, usize)> {
    let mut starts = Vec::new();
    loop {
        let prev = at;
        let item = take_at(contents, &mut at, ITEM_LEN)?;
        let kind = View::u16_le_at(item, 0)?;
        let start = usize::try_from(View::u64_le_at(item, 16)?).ok()?;
        if kind == 0 {
            let ends = starts
                .iter()
                .skip(1)
                .map(|(_, start)| *start)
                .chain([start]);
            let items = starts
                .iter()
                .zip(ends)
                .map(|(&(kind, start), end)| Item {
                    kind,
                    span: start..end,
                })
                .collect();
            return Some((items, at));
        }
        if View::u32_le_at(contents, prev.checked_add(4)?)? != 1
            || View::u32_le_at(contents, prev.checked_add(12)?)? != 0
            || starts.len() == MAX_SC_ITEMS
        {
            return None;
        }
        starts.push((kind, start));
    }
}

fn parse_part_object_at(bytes: &[u8], start: usize) -> Option<(LegacyPartObject, usize)> {
    let kind = View::u16_le_at(bytes, start)?;
    if kind != PART_BREP_ITEM {
        return None;
    }
    let flags = View::u16_le_at(bytes, start.checked_add(2)?)?;
    if !ITEM_FLAGS.contains(&flags) {
        return None;
    }
    let (items, head) = object_items(bytes, start)?;
    let brep_span = items.first()?.span.clone();
    if brep_span.end < brep_span.start {
        return None;
    }
    let smartpaint_span = items
        .iter()
        .find(|item| item.kind == SMARTPAINT_ITEM)
        .map(|item| item.span.clone());
    let facet_span = start.checked_sub(ITEM_LEN).and_then(|prev| {
        let prev_kind = View::u16_le_at(bytes, prev)?;
        let prev_flags = View::u16_le_at(bytes, prev.checked_add(2)?)?;
        let prev_one = View::u32_le_at(bytes, prev.checked_add(4)?)?;
        let prev_zero = View::u32_le_at(bytes, prev.checked_add(12)?)?;
        let prev_start = usize::try_from(View::u64_le_at(bytes, prev.checked_add(16)?)?).ok()?;
        (prev_kind == FACET_MESH_ITEM
            && ITEM_FLAGS.contains(&prev_flags)
            && prev_one == 1
            && prev_zero == 0
            && prev_start < brep_span.start)
            .then_some(prev_start..brep_span.start)
    });
    let (id, name, mut s2) = object_head(bytes, head)?;
    let mut placement_span = None;
    let mut s2_items = 0usize;
    while let Some(next_s2) = s2.checked_add(ITEM_LEN) {
        if next_s2 > bytes.len() || s2_items >= MAX_SC_ITEMS {
            break;
        }
        let item_kind = View::u16_le_at(bytes, s2)?;
        if item_kind == 0 {
            s2 = next_s2;
            break;
        }
        if item_kind == PLACEMENT_ITEM {
            let p_start = s2
                .checked_add(16)
                .and_then(|off| View::u64_le_at(bytes, off))
                .and_then(|val| usize::try_from(val).ok());
            let p_end = next_s2
                .checked_add(16)
                .and_then(|off| View::u64_le_at(bytes, off))
                .and_then(|end| usize::try_from(end).ok());
            if let (Some(p_start), Some(p_end)) = (p_start, p_end) {
                // A span that ends before it starts is kept, so that its read fails.
                if p_end != p_start {
                    placement_span = Some(p_start..p_end);
                }
            }
        }
        s2 = next_s2;
        let Some(next_items) = s2_items.checked_add(1) else {
            break;
        };
        s2_items = next_items;
    }
    Some((
        LegacyPartObject {
            id,
            name,
            brep_span,
            placement_span,
            smartpaint_span,
            facet_span,
        },
        s2,
    ))
}

pub(crate) fn parse_placement_transform(
    shape_data: View<'_>,
    span: Range<usize>,
    version: LegacyVersion,
) -> Option<Transform> {
    let item = shape_data.window().get(span)?;
    let (table, _) = ParameterTable::read(item.get(FRAME_PREFIX..)?)?;
    (table.kind == PLACEMENT_TABLE)
        .then(|| frame(&table, version.translation_to_mm()))
        .flatten()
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
    let record_end = offset
        .checked_add(4)
        .and_then(|base| base.checked_add(record_len.get()))
        .ok_or_else(|| malformed("legacy B-rep record end overflow"))?;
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
    let mut sats = Vec::new();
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
        if let Some(sat_len) = found
            .checked_add(8)
            .and_then(|off| View::u32_le_at(bytes, off))
        {
            if let Some(sat_start) = found.checked_add(12) {
                if let Some(sat_end) = usize::try_from(sat_len)
                    .ok()
                    .filter(|len| *len > 0)
                    .and_then(|len| sat_start.checked_add(len))
                    .filter(|end| *end <= bytes.len())
                {
                    let Some(candidate) = bytes.get(sat_start..sat_end) else {
                        break;
                    };
                    if cadmpeg_asm::sat::has_text_magic(candidate)
                        && candidate.trim_ascii_end().ends_with(b"End-of-ACIS-data")
                    {
                        let view_start = chunk
                            .start()
                            .checked_add(sat_start)
                            .ok_or_else(|| malformed("embedded SAT view start overflow"))?;
                        let view_end = chunk
                            .start()
                            .checked_add(sat_end)
                            .ok_or_else(|| malformed("embedded SAT view end overflow"))?;
                        let view = chunk
                            .child(view_start, view_end)
                            .ok_or_else(|| malformed("embedded SAT view escapes span"))?;
                        return Ok(vec![view]);
                    }
                }
            }
        }
        let Some(next_at) = found.checked_add(1) else {
            break;
        };
        at = next_at;
    }
    Err(malformed(
        "legacy `Shape Data` part item holds no ACIS SAT stream",
    ))
}

/// The length-framed records of `brep` within `0..limit`, each with the offset
/// of its length and its SAT streams. A record whose body does not read has no
/// streams, and the walk steps over it. Empty 4-byte placeholder records are
/// left out.
fn brep_records<'a>(
    brep: View<'a>,
    limit: usize,
    losses: &mut Vec<LossNote>,
) -> Vec<(usize, Option<Vec<View<'a>>>)> {
    let bytes = brep.window();
    let limit = limit.min(bytes.len());
    let mut records = Vec::new();
    let mut unread = Vec::new();
    // The zero tail of the stream holds no record.
    let last_nonzero = bytes
        .get(..limit)
        .and_then(|head| head.iter().rposition(|byte| *byte != 0));
    let mut pos = 0usize;
    while last_nonzero.is_some_and(|last| pos <= last) {
        let Some(rest) = bytes.get(pos..limit) else {
            break;
        };
        let record = View::u32_le_at(rest, 0)
            .and_then(|len| usize::try_from(len).ok())
            .and_then(|len| {
                let body = pos.checked_add(4)?;
                let end = body.checked_add(len).filter(|end| *end <= limit)?;
                let view = brep.child(
                    brep.start().checked_add(body)?,
                    brep.start().checked_add(end)?,
                )?;
                Some((len, end, view))
            });
        let Some((len, end, view)) = record else {
            losses.push(IronCadLossCode::FrameUnreadable.note(format!(
                "legacy `Brep Data` record at offset {pos} states a length beyond its stream; \
                 the records from there are not read"
            )));
            records.push((pos, None));
            break;
        };
        if len != 4 {
            let sats = parse_sat_record_body(view).ok();
            if sats.is_none() {
                unread.push(pos);
            }
            records.push((pos, sats));
        }
        pos = end;
    }
    if let Some(first) = unread.first() {
        losses.push(IronCadLossCode::FrameUnreadable.note(format!(
            "{} legacy `Brep Data` record(s), the first at offset {first}, do not read as SAT \
             records",
            unread.len()
        )));
    }
    records
}

/// Collects active feature-shape SAT records in `brep` within `0..limit`,
/// each with the offset of its record, skipping any offset belonging to an
/// active part result.
pub(crate) fn feature_records_in_range<'a>(
    brep: View<'a>,
    limit: usize,
    part_offsets: &[usize],
    losses: &mut Vec<LossNote>,
) -> Vec<(usize, View<'a>)> {
    brep_records(brep, limit, losses)
        .into_iter()
        .filter(|(pos, _)| !part_offsets.contains(pos))
        .flat_map(|(pos, sats)| sats.into_iter().flatten().map(move |sat| (pos, sat)))
        .collect()
}

/// Walks a legacy `Brep Data` stream when `Shape Contents` or `Shape Data` is
/// unavailable, returning `(is_result, sat_views)` for each record that reads.
/// The last record that reads is the result. A later record that does not read
/// makes that an assumption.
pub(crate) fn fallback_brep_records<'a>(
    brep: View<'a>,
    losses: &mut Vec<LossNote>,
) -> Vec<(bool, Vec<View<'a>>)> {
    let records = brep_records(brep, brep.window().len(), losses);
    let last = records.iter().rposition(|(_, sats)| sats.is_some());
    if last.is_some() && records.last().is_some_and(|(_, sats)| sats.is_none()) {
        losses.push(IronCadLossCode::LegacyResultAssumed.note(
            "the last legacy `Brep Data` record does not read; the last record that reads is \
             assumed to be the result",
        ));
    }
    records
        .into_iter()
        .enumerate()
        .filter_map(|(index, (_, sats))| Some((Some(index) == last, sats?)))
        .collect()
}

/// Resolves active legacy parts by combining `Public Access`, `Shape Contents`,
/// `Shape Data`, and optional `Brep Data`. A part that does not resolve costs
/// only itself.
pub(crate) fn resolve_parts<'a>(
    access: &LegacyAccessTree,
    contents: &LegacyShapeContents,
    shape_data: View<'a>,
    brep: Option<View<'a>>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<LegacyPartRecord<'a>>, LegacyError> {
    if access.version != contents.version {
        return Err(malformed(
            "legacy `Public Access` and `Shape Contents` versions disagree",
        ));
    }
    let mut by_id: HashMap<u32, &LegacyPartObject> = HashMap::new();
    for part in &contents.parts {
        let first = *by_id.entry(part.id).or_insert(part);
        // An object that the stream states again in every field is one object.
        if *first != *part {
            losses.push(IronCadLossCode::PlacementBoundByOrder.note(format!(
                "legacy part objects `{}` and `{}` both have identifier {}; the first is read",
                first.name, part.name, part.id
            )));
        }
    }
    let mut out = Vec::new();
    for node in &access.parts {
        let Some(part) = by_id.get(&node.id) else {
            losses.push(IronCadLossCode::FrameUnreadable.note(format!(
                "legacy `Public Access` child {} has no part object in `Shape Contents`",
                node.id
            )));
            continue;
        };
        let (sats, brep_offset, brep_end) = match (contents.version, brep) {
            (LegacyVersion::V14, Some(brep)) => {
                let Some(offset) = part_brep_offset(shape_data, &part.brep_span) else {
                    losses.push(IronCadLossCode::FrameUnreadable.note(format!(
                        "legacy part `{}` has no valid `Brep Data` offset in `Shape Data`",
                        part.name
                    )));
                    continue;
                };
                match brep_record_sats(brep, offset) {
                    Ok((end, sats)) => (sats, Some(offset), Some(end)),
                    Err(error) => {
                        losses.push(part_unread(&part.name, error));
                        continue;
                    }
                }
            }
            (LegacyVersion::V11, _) => {
                match embedded_shape_data_sats(shape_data, &part.brep_span) {
                    Ok(sats) => (sats, None, None),
                    Err(error) => {
                        losses.push(part_unread(&part.name, error));
                        continue;
                    }
                }
            }
            (LegacyVersion::V14, None) => {
                return Err(malformed(
                    "legacy `ver=0x14` scene requires `Brep Data` to resolve part bodies",
                ));
            }
        };
        let transform = part.placement_span.clone().and_then(|span| {
            let transform = parse_placement_transform(shape_data, span, contents.version);
            if transform.is_none() {
                losses.push(IronCadLossCode::PlacementUnbound.note(format!(
                    "the placement table of legacy part `{}` does not read",
                    part.name
                )));
            }
            transform
        });
        let smartpaint = part.smartpaint_span.clone().and_then(|span| {
            let paint = crate::appearance::parse_legacy_smartpaint(shape_data.window(), span);
            if paint.is_none() {
                losses.push(IronCadLossCode::PaintValueRefused.note(format!(
                    "the SmartPaint record of legacy part `{}` does not read",
                    part.name
                )));
            }
            paint
        });
        let facet_mesh = part.facet_span.clone().and_then(|span| {
            if crate::appearance::is_legacy_facet_table_without_mesh(shape_data.window(), &span) {
                return None;
            }
            let mesh = crate::appearance::parse_legacy_facet_mesh(shape_data.window(), span);
            if mesh.is_none() {
                losses.push(IronCadLossCode::FrameUnreadable.note(format!(
                    "the facet mesh record of legacy part `{}` does not read",
                    part.name
                )));
            }
            mesh
        });
        out.push(LegacyPartRecord {
            node: node.clone(),
            name: part.name.clone(),
            transform,
            smartpaint,
            facet_mesh,
            sats,
            brep_offset,
            brep_end,
        });
    }
    Ok(out)
}

fn part_unread(name: &str, error: LegacyError) -> LossNote {
    IronCadLossCode::FrameUnreadable.note(format!(
        "legacy part `{name}` is not read: {}",
        CodecError::from(error)
    ))
}

#[cfg(test)]
mod tests;
