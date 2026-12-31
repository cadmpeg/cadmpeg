//! Feature rules: the named-object header, the feature-object block and body
//! head, folders, reference planes and their data, components, profiles,
//! parameters, dimensions, bodies, fillets, sheet metal, patterns and
//! geometry records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

pub(crate) mod axis;
pub(crate) mod base_body;
pub(crate) mod bend_data;
mod blend;
mod body_move;
mod bounding_box;
pub(crate) mod dome;
pub(crate) mod loft;
pub(crate) mod wrap;
pub(crate) use bounding_box::{bbox, bbox2};
pub(crate) mod component_transform;
mod cut_list_material;
mod detail_folder;
pub(crate) mod dimension;
mod direction_face;
pub(crate) mod draft;
pub(crate) mod extrusion_block;
mod fillet_tail;
mod framed_end;
mod framed_scan;
use framed_scan::{
    bend_frame, blob_around_next, declared_id_rep_body_at, framed_id_map_end, framed_points_end,
    id_rep_body_at, owner_block_tail, BEND_VIEW_REACH, BLOB_ZLIB_HEADER_AT, FRAMED_BLOB_LEAD,
    GORDON_FRAME_REACH, ZLIB_HEADER,
};
pub(crate) const FRAME_REACH: usize = framed_scan::FRAME_REACH;
pub(crate) fn next_object_tag(r: &Reader<'_>, from: usize) -> Res<Option<usize>> {
    framed_scan::next_object_tag(r, from)
}
pub(crate) fn next_object_within(r: &Reader<'_>, from: usize, reach: usize) -> Res<Option<usize>> {
    framed_scan::next_object_within(r, from, reach)
}
pub(crate) fn flag_run_end(r: &Reader<'_>, from: usize) -> Option<usize> {
    framed_scan::flag_run_end(r, from)
}
mod guid_pairs;
pub(crate) mod helix;
pub(crate) mod hole_data;
mod knit;
mod mark_word_guid;
mod mirror_faces;
pub(crate) mod mirror_stock;
mod offset_block;
mod own_bytes;
pub(crate) mod pattern;
pub(crate) mod ref_plane;
mod revolve_head;
mod short_head;
mod sketched_bend;
pub(crate) mod split_line;
pub(crate) mod surface_extension;
pub(crate) mod sweep_options;
pub(crate) mod table_pattern;
mod thread;

/// Version preference for the named-object header (DR-1245).
const NAMED_STRING_VERSION: u32 = 10000;

/// Preferred block tail length from version 10000.
const BLOCK_END: usize = 64;

/// Preferred block tail length below version 10000.
const BLOCK_END_BEFORE_NAMED_STRING: usize = 60;

/// The classes of a cosmetic thread, whose block tail can be followed by [`THREAD_FRAME_LEAD`]
/// zero bytes and the first object of the thread's frame.
pub(super) const COSMETIC_THREADS: &[&str] = &["moCosmeticThread_c", "moDerivedCosmeticThread_c"];

/// The u16 `0` between a cosmetic thread's block tail and the first object of its frame.
pub(super) const THREAD_FRAME_LEAD: usize = 2;

/// Whether the file declares a `swVersion` below [`NAMED_STRING_VERSION`]. A
/// stream of no declared version reads as the later layout.
pub(crate) fn before_named_string(r: &Reader<'_>) -> bool {
    ver_or(r, u32::MAX) < NAMED_STRING_VERSION
}

/// The zero bytes a body folder writes after its block: ten in a file whose
/// `swVersion` is below [`NAMED_STRING_VERSION`], twelve from it.
fn folder_zeros(r: &Reader<'_>) -> usize {
    if before_named_string(r) {
        body_zeros_before_10000::LEN
    } else {
        body_zeros::LEN
    }
}

/// The folder's zero block: zero bytes, or, in a file whose `swVersion` is below
/// [`NAMED_STRING_VERSION`], a u16 flag `1` and zero bytes.
fn folder_zero_block(r: &mut Reader<'_>) -> Res<()> {
    let zeros = folder_zeros(r);
    if !r.zeros(r.p, zeros)
        && before_named_string(r)
        && r.pu16(r.p)? == FOLDER_FLAG
        && r.p
            .checked_add(2)
            .is_some_and(|at| zeros.checked_sub(2).is_some_and(|len| r.zeros(at, len)))
    {
        r.skip(zeros);
        return Ok(());
    }
    r.expect_zeros(zeros, "folder zero bytes")
}

/// The flag a body folder writes in the first u16 of its zero block, in a file whose `swVersion` is
/// below [`NAMED_STRING_VERSION`].
const FOLDER_FLAG: u16 = 1;

/// The twelve bytes after the inputs of a feature that the lane's
/// configuration suppresses: a u32 `0`, the suppression flag `1`, a u16 `0`
/// and a u32 `0` (`sldprt.md` §2.3).
const SUPPRESSED_HEAD: [u8; 12] = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];

fn add_or(base: usize, delta: usize, msg: &'static str) -> Res<usize> {
    base.checked_add(delta).ok_or_else(|| bad(msg))
}

fn sub_or(base: usize, delta: usize, msg: &'static str) -> Res<usize> {
    base.checked_sub(delta).ok_or_else(|| bad(msg))
}

fn at_eq(r: &Reader<'_>, base: usize, delta: usize, bytes: &[u8]) -> bool {
    base.checked_add(delta).is_some_and(|p| r.eq(p, bytes))
}

fn at_zeros(r: &Reader<'_>, base: usize, delta: usize, len: usize) -> bool {
    base.checked_add(delta).is_some_and(|p| r.zeros(p, len))
}

fn at_ffs(r: &Reader<'_>, base: usize, delta: usize, len: usize) -> bool {
    base.checked_add(delta).is_some_and(|p| r.ffs(p, len))
}

fn at_obj(r: &Reader<'_>, base: usize, delta: usize) -> bool {
    base.checked_add(delta).is_some_and(|p| objat(r, p))
}

fn at_class(r: &Reader<'_>, base: usize, delta: usize, classes: &[&str]) -> Res<bool> {
    match base.checked_add(delta) {
        Some(p) => isclass(r, p, classes),
        None => Ok(false),
    }
}

fn at_class_ok(r: &Reader<'_>, base: usize, delta: usize, classes: &[&str]) -> bool {
    base.checked_add(delta)
        .is_some_and(|p| isclass(r, p, classes).unwrap_or(false))
}

fn at_pu32_ok(r: &Reader<'_>, base: usize, delta: usize, pred: impl FnOnce(u32) -> bool) -> bool {
    base.checked_add(delta)
        .is_some_and(|p| r.pu32(p).is_ok_and(pred))
}

fn at_pu16_ok(r: &Reader<'_>, base: usize, delta: usize, pred: impl FnOnce(u16) -> bool) -> bool {
    base.checked_add(delta)
        .is_some_and(|p| r.pu16(p).is_ok_and(pred))
}

fn at_byte_ok(r: &Reader<'_>, base: usize, delta: usize, pred: impl FnOnce(u8) -> bool) -> bool {
    base.checked_add(delta)
        .is_some_and(|p| r.byte(p).is_ok_and(pred))
}

fn find_within(r: &Reader<'_>, pat: &[u8], from: usize, reach: usize) -> Option<usize> {
    from.checked_add(reach)
        .and_then(|limit| r.find(pat, from, limit))
}

fn find_in(from: usize, reach: usize, mut pred: impl FnMut(usize) -> bool) -> Option<usize> {
    let limit = from.checked_add(reach)?;
    (from..limit).find(|&q| pred(q))
}

/// The length of the handle block that stands at `at` between a vertex reference of a plane by references and the
/// object of the next reference: the block, its optional i32 `-1`, its zero bytes and its f64. `None` when no such
/// block stands there or no object follows it.
fn end_point_handle_len(r: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    const FIRST_GAP: usize = end_handle::IDENTIFIER + 4;
    let Some(tail) = at.checked_add(end_handle::LEN) else {
        return Ok(None);
    };
    if tail
        .checked_add(end_handle_tail::LEN)
        .is_none_or(|end| end > r.len())
    {
        return Ok(None);
    }
    let shaped = r.zeros(at, 2)
        && at
            .checked_add(end_handle::FIRST_ONE)
            .map(|p| r.pu32(p))
            .transpose()?
            == Some(1)
        && at
            .checked_add(end_handle::SECOND_ZERO)
            .map(|p| r.pu32(p))
            .transpose()?
            == Some(0)
        && at_zeros(r, at, FIRST_GAP, end_handle::FIRST_SENTINEL - FIRST_GAP)
        && at
            .checked_add(end_handle::VERSION)
            .is_some_and(|p| isver(r, p));
    let Some(zeros_at) = at
        .checked_add(end_handle::FIRST_SENTINEL)
        .and_then(|p| handle_run_end(r, p))
        .filter(|_| shaped)
    else {
        return Ok(None);
    };
    let Some(end) = zeros_at.checked_add(end_handle_tail::LEN) else {
        return Ok(None);
    };
    Ok(
        (end <= r.len() && r.zeros(zeros_at, end_handle_tail::VALUE) && objat(r, end))
            .then(|| end.checked_sub(at))
            .flatten(),
    )
}

fn bbox_bodies(r: &mut Reader<'_>) -> Res<V> {
    let count = r.u16()?;
    if count == 0 || u32::from(count) > BODY_SELECTOR_IDS {
        return Err(bad("bbox body count"));
    }
    let mut bodies = Vec::new();
    let mut selectors = Vec::new();
    for index in 0..count {
        bodies.push(r.ptr(Some(&["moCompSolidBody_c"]))?);
        let last = index.checked_add(1) == Some(count);
        selectors.push(if bounding_box::body_selector_at(r, last) {
            bounding_box::body_selector(r)?
        } else {
            V::None
        });
    }
    let ids = body_id_list(r)?;
    let words = u32s(r, 4)?;
    Ok(V::map([
        ("bodies", V::from(bodies)),
        ("selectors", V::List(selectors)),
        ("ids", list(ids)),
        ("words", list(words)),
    ]))
}

const BASE_FLANGE_TAILS: &[usize] = &[71, 74, 75, 77, 79];

/// The lead of a fillet's end block: u32 `6` and a zero u16.
pub(crate) const FILLET_END_LEAD: [u8; 6] = [6, 0, 0, 0, 0, 0];

/// The offsets of the five u32 words of a fillet's end block.
const FILLET_END_WORDS: [usize; 5] = [6, 10, 14, 18, 22];

const FILLET_END_FIRST_WORD: u32 = 0x5230;

const FILLET_END_WORD_MAX: u32 = 0xffff;

const FILLET_END_ZEROS: usize = 14;

const FILLET_END_ZEROS_LEAST: usize = 13;

/// The newest `swVersion` below which a fillet writes the zero block in place of its end block.
pub(crate) const FILLET_ZERO_BLOCK_UNTIL: u32 = 6000;

const FILLET_END_LEAD_ZEROS: usize = 64;

/// The length of the fillet end block at the reader: the lead, five words below 65536 of which
/// the first is [`FILLET_END_FIRST_WORD`], and 13 or 14 zero bytes, all of them when 14 stand.
fn fillet_end_len(r: &Reader<'_>) -> Option<usize> {
    let word = |at: usize| r.pu32(r.p.checked_add(at)?).ok();
    if !r.eq(r.p, &FILLET_END_LEAD) || word(FILLET_END_WORDS[0]) != Some(FILLET_END_FIRST_WORD) {
        return None;
    }
    if !FILLET_END_WORDS
        .iter()
        .all(|&at| word(at).is_some_and(|value| value <= FILLET_END_WORD_MAX))
    {
        return None;
    }
    let zeros = r.p.checked_add(FILLET_END_HEAD)?;
    if r.zeros(zeros, FILLET_END_ZEROS) {
        Some(FILLET_END_HEAD + FILLET_END_ZEROS)
    } else if r.zeros(zeros, FILLET_END_ZEROS_LEAST) {
        Some(FILLET_END_HEAD + FILLET_END_ZEROS_LEAST)
    } else {
        None
    }
}

/// The length of the zero block that a fillet of a file below [`FILLET_ZERO_BLOCK_UNTIL`] writes
/// in place of its end block, and the u32 that the block states twice: a zero lead, a u32 of at
/// most [`FILLET_END_WORD_MAX`] twice and a zero run, before the next object.
fn zero_block_end(r: &Reader<'_>) -> Option<(usize, u32)> {
    if ver_or(r, u32::MAX) >= FILLET_ZERO_BLOCK_UNTIL || !r.zeros(r.p, zero_block::FIRST_WORD) {
        return None;
    }
    let first = r.p.checked_add(zero_block::FIRST_WORD)?;
    let word = r.pu32(first).ok().filter(|&w| w <= FILLET_END_WORD_MAX)?;
    if r.pu32(first.checked_add(4)?).ok()? != word {
        return None;
    }
    let zeros = r.p.checked_add(zero_block::ZEROS)?;
    let end = r.p.checked_add(zero_block::LEN)?;
    (r.zeros(zeros, end.checked_sub(zeros)?) && objat(r, end))
        .then_some((end.checked_sub(r.p)?, word))
}

fn head_end_len(r: &Reader<'_>) -> Option<usize> {
    let lead = (0..=FILLET_END_LEAD_ZEROS).find(|&z| {
        r.zeros(r.p, z)
            && r.p.checked_add(z).is_some_and(|at| {
                r.eq(at, &FILLET_END_LEAD)
                    && at
                        .checked_add(FILLET_END_WORDS[0])
                        .is_some_and(|w| r.pu32(w).ok() == Some(FILLET_END_FIRST_WORD))
            })
    })?;
    let head = r.p.checked_add(lead)?.checked_add(FILLET_END_HEAD)?;
    if objat(r, head) {
        return lead.checked_add(FILLET_END_HEAD);
    }
    let rest = r.len().checked_sub(head)?;
    r.zeros(head, rest)
        .then(|| lead.checked_add(FILLET_END_HEAD)?.checked_add(rest))
        .flatten()
}

/// The zero bytes that an `edgeRadiusObject_c` writes after its edge, before its byte `1`, in a file whose `swVersion`
/// is below [`NAMED_STRING_VERSION`]. A later file writes 66.
const RADIUS_ZEROS_BEFORE_10000: usize = 62;

/// Reads a mesh body or mesh container feature: its feature header, an optional
/// head skip, its ten-f64 extent, its trailing word, and an optional zero u32,
/// and notes the feature as holding an imported mesh.
pub(crate) fn mesh_feature(
    r: &mut Reader<'_>,
    class: &str,
    head_skip: usize,
    word_key: &'static str,
    trailing_zero: bool,
) -> Res<V> {
    let mut n = feature(r, class)?;
    if head_skip != 0 {
        r.skip(head_skip);
    }
    let extent = f64s(r, MESH_BODY_EXTENT)?;
    let word = r.u32()?;
    if trailing_zero {
        r.expect_zeros(4, "mesh body u32 0")?;
    }
    n.set("extent", list(extent));
    n.set(word_key, V::from(word));
    note_imported_mesh(r, &n);
    Ok(n)
}

/// The zero bytes a `moDimTolerance_c` writes after its last f64 triple, in a file whose `swVersion` is
/// [`NAMED_STRING_VERSION`] or above.
const TOLERANCE_ZEROS: usize = 6;

/// The zero bytes a `moDimTolerance_c` writes after its last f64 triple, in a file whose `swVersion` is
/// below [`NAMED_STRING_VERSION`].
const TOLERANCE_ZEROS_BEFORE_10000: usize = 2;

// resource-cap: MAX_CUT_ITEM_IDS = 1
const MAX_CUT_ITEM_IDS: u32 = 64;

const U16_LEN: usize = 2;

const U32_LEN: usize = 4;

/// The three u32 words after the identifiers of a cut-list item's lead.
const CUT_ITEM_TRIPLE_LEN: usize = 12;

// resource-cap: MAX_CUT_ITEM_PROPERTIES = 2
const MAX_CUT_ITEM_PROPERTIES: u32 = 256;

// resource-cap: MAX_CUT_ITEM_LEAD_ZEROS = 4
const MAX_CUT_ITEM_LEAD_ZEROS: usize = 64;

const CUT_PROPERTY_LEADING_STRINGS: usize = 3;

const CUT_PROPERTY_TRAILING_WORDS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CutItemLead {
    /// The whole lead: a u32 count *n*, *n* u32 identifiers and three u32 words, all before u32 `1`.
    Counted,
    /// The last word of the lead alone: u32 `1`.
    LastWord,
    Absent,
}

/// Reads the lead and the property list of a cut-list item and leaves the reader at the item's
/// component. For each property the list writes three `CString` values (name, type name,
/// expression), an eight-byte word, a `CString` value and three u32 words. It tries both lead forms
/// from one position, which costs no retained bytes. [`CutItemLead::Absent`] where the bytes are not
/// such a lead or no component follows its last property.
fn cut_item_properties(r: &mut Reader<'_>) -> Res<CutItemLead> {
    let start = r.p;
    for (short, form) in [(false, CutItemLead::Counted), (true, CutItemLead::LastWord)] {
        r.p = start;
        let Some((words, properties)) = cut_item_property_count(r, short)? else {
            continue;
        };
        if cut_item_property_values(r, words, properties)? {
            return Ok(form);
        }
    }
    r.p = start;
    Ok(CutItemLead::Absent)
}

/// The offset of the u32 property count of a cut-list item that stands at the reader's position,
/// with the count it states. Without `short`, the whole lead stands before the count; with it, only
/// the lead's u32 `1`.
fn cut_item_property_count(r: &Reader<'_>, short: bool) -> Res<Option<(usize, u32)>> {
    let mut at = r.p;
    if short {
        if at.checked_add(U32_LEN).is_none_or(|end| end > r.len()) || r.pu32(at)? != 1 {
            return Ok(None);
        }
        at = add_or(at, U32_LEN, "cut list item offset")?;
    } else {
        at = at
            .checked_add(r.zero_run(at, r.len()))
            .ok_or_else(|| bad("cut list item offset"))?;
        if at.checked_add(U32_LEN).is_none_or(|end| end > r.len()) {
            return Ok(None);
        }
        let count = r.pu32(at)?;
        if count == 0 || count > MAX_CUT_ITEM_IDS {
            return Ok(None);
        }
        let count = usize::try_from(count).map_err(|_| bad("cut list item count exceeds usize"))?;
        let Some(one) = count
            .checked_mul(U32_LEN)
            .and_then(|n| n.checked_add(U32_LEN + CUT_ITEM_TRIPLE_LEN))
            .and_then(|off| at.checked_add(off))
        else {
            return Ok(None);
        };
        if one.checked_add(U32_LEN).is_none_or(|end| end > r.len()) || r.pu32(one)? != 1 {
            return Ok(None);
        }
        at = one
            .checked_add(U32_LEN)
            .ok_or_else(|| bad("cut list item offset"))?;
    }
    let Some(words) = at.checked_add(r.zero_run(at, MAX_CUT_ITEM_LEAD_ZEROS)) else {
        return Ok(None);
    };
    if words
        .checked_add(const { U32_LEN + STRING_MARKER.len() })
        .is_none_or(|end| end > r.len())
    {
        return Ok(None);
    }
    let properties = r.pu32(words)?;
    let Some(marker_at) = words.checked_add(U32_LEN) else {
        return Ok(None);
    };
    if properties == 0 || properties > MAX_CUT_ITEM_PROPERTIES || !r.eq(marker_at, &STRING_MARKER) {
        return Ok(None);
    }
    Ok(Some((words, properties)))
}

fn cut_item_property_values(r: &mut Reader<'_>, words: usize, properties: u32) -> Res<bool> {
    r.p = add_or(words, U32_LEN, "cut list item property offset")?;
    for _ in 0..properties {
        for _ in 0..CUT_PROPERTY_LEADING_STRINGS {
            r.skip_cstring()?;
        }
        r.u64()?;
        r.skip_cstring()?;
        for _ in 0..CUT_PROPERTY_TRAILING_WORDS {
            r.u32()?;
        }
    }
    isclass(r, r.p, &["moCompFeature_c", "moCompSolidBody_c"])
}

fn group_absent(r: &Reader<'_>, window: usize) -> Res<bool> {
    Ok(display_within(r, window)?.is_none() && objat(r, r.p))
}

const SHEET_METAL_END_GROUPS: usize = 2;

/// The flag word (`0` or `1`) and the u32 `0` after a sheet-metal feature's display objects.
fn sheet_metal_flags(r: &mut Reader<'_>) -> Res<()> {
    let flag_at = add_or(r.p, sheet_flags::FLAG, "sheet metal flag offset")?;
    let zero_at = add_or(r.p, sheet_flags::ZERO, "sheet metal zero offset")?;
    let flag = r.pu32(flag_at)?;
    if flag > 1 || r.pu32(zero_at)? != sheet_flags::ZERO_VALUE {
        return Err(bad("sheet metal flag words"));
    }
    r.skip(sheet_flags::LEN);
    if ver_or(r, 0) >= 20000
        && r.zeros(r.p, std::mem::size_of::<u32>())
        && r.p
            .checked_add(std::mem::size_of::<u32>())
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        r.skip(std::mem::size_of::<u32>());
    }
    Ok(())
}

const BEND_BLOCK_LENGTHS: [usize; 2] = [215, 287];

/// The values of the second word of the head of a bend's block: the head is u32 `0`, u32 `8` or `9` and u32
/// `0x01000000`.
const BEND_BLOCK_WORDS: [u8; 2] = [8, 9];

const BEND_WINDOW: usize = 400;

const BEND_TAIL_WINDOW: usize = 1024;

/// The offset of the two u32 identifiers in the block tail of the flange's feature-object block, from the end of the
/// block's +55 string.
const BEND_TAIL_IDS: usize = 46;

const BEND_TAIL_IDS_LEN: usize = 8;

const BEND_FLANGE_GAPS: [usize; 2] = [142, 130];

const BEND_DISPLAY_GAP: usize = 400;

const BEND_TRAILER_WORD_MAX: u32 = 1;

const BEND_TABLE_AXES: usize = 3;

const F64_WIDTH: usize = 8;

const BEND_TABLE_STRINGS: [u8; 16] = [
    0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00,
];

/// The zero bytes between the empty `CString` values of a bend table and its `moCompFeature_c` object.
const BEND_TABLE_ZEROS: usize = 24;

const BEND_TABLE_COMPONENT: &[&str] = &["moCompFeature_c", "moCompSheetmetalFeat_c"];

/// The first `swVersion` whose edge objects of a flange end in u32 `0`.
const FLANGE_EDGE_WORD_VERSION: u32 = 18000;

const FLANGE_EDGE_CLASS: &str = "moMultiEdgeFlangeDataPerEdge_c";

/// The bytes of a display object's lead after its sixteen zero bytes: two `ff` bytes, u16 `0`, u8 `3` and four `ff`
/// bytes.
const DISPLAY_LEAD_MARKS: [u8; display_lead::LEN - display_lead::MARKS] =
    [0xff, 0xff, 0x00, 0x00, 0x03, 0xff, 0xff, 0xff, 0xff];

const DISPLAY_PROBE: usize = 8;

/// The bytes between the end of a named object's name `CString` and its u32 object identifier.
const NAME_TO_OBJECT_ID: usize = 8;

fn bend_trailer_at(reader: &Reader<'_>, at: usize) -> bool {
    let (
        Some(scale),
        Some(flag),
        Some(minus_ones),
        Some(one_first),
        Some(one_second),
        Some(zeros),
        Some(word),
        Some(end_marks),
    ) = (
        at.checked_add(bend_trailer::SCALE),
        at.checked_add(bend_trailer::FLAG),
        at.checked_add(bend_trailer::MINUS_ONES),
        at.checked_add(bend_trailer::ONE_FIRST),
        at.checked_add(bend_trailer::ONE_SECOND),
        at.checked_add(bend_trailer::ZEROS),
        at.checked_add(bend_trailer::WORD),
        at.checked_add(bend_trailer::END_MARKS),
    )
    else {
        return false;
    };
    reader.eq(scale, &bend_trailer::SCALE_VALUE.to_le_bytes())
        && reader.eq(flag, &[bend_trailer::FLAG_VALUE])
        && reader.ffs(
            minus_ones,
            bend_trailer::ONE_FIRST - bend_trailer::MINUS_ONES,
        )
        && reader.eq(one_first, &bend_trailer::ONE_FIRST_VALUE.to_le_bytes())
        && reader.eq(one_second, &bend_trailer::ONE_SECOND_VALUE.to_le_bytes())
        && reader.zeros(zeros, bend_trailer::WORD - bend_trailer::ZEROS)
        && reader
            .pu32(word)
            .is_ok_and(|word| word <= BEND_TRAILER_WORD_MAX)
        && reader.ffs(end_marks, bend_trailer::LEN - bend_trailer::END_MARKS)
}

fn bend_trailer_end(reader: &Reader<'_>, from: usize) -> Option<usize> {
    (from..from.checked_add(BEND_WINDOW)?)
        .find(|&at| bend_trailer_at(reader, at))
        .and_then(|at| at.checked_add(bend_trailer::LEN))
}

/// The end of the block trailer of a bend that a `moSolidToSheetMetal_c` holds as a block child,
/// within [`BEND_WINDOW`] bytes of the reader's position.
pub(crate) fn conversion_bend_end(reader: &Reader<'_>) -> Option<usize> {
    reader
        .open
        .iter()
        .rev()
        .nth(1)
        .filter(|(class, _)| &**class == "moSolidToSheetMetal_c")?;
    bend_trailer_end(reader, reader.p)
}

fn bend_block_headed(reader: &Reader<'_>, at: usize) -> bool {
    BEND_BLOCK_WORDS
        .iter()
        .any(|&word| reader.eq(at, &[0, 0, 0, 0, word, 0, 0, 0, 0, 0, 0, 1]))
}

/// The end of the flange's feature-object block in the later form of a bend: the block's trailer lies within the
/// window and its head lies 215 or 287 bytes before the trailer's end; the flange's feature-object block follows (zero
/// bytes, a fixed run and the block tail) and ends [`BLOCK_END`] bytes after its +55 string.
fn bend_flange_block_end(reader: &Reader<'_>, from: usize) -> Option<usize> {
    let trailer_end = bend_trailer_end(reader, from)?;
    let headed = BEND_BLOCK_LENGTHS.iter().any(|&len| {
        trailer_end
            .checked_sub(len)
            .is_some_and(|at| bend_block_headed(reader, at))
    });
    let lead_zeros = flange_lead::BODY - flange_lead::ZEROS;
    if !headed || !at_zeros(reader, trailer_end, flange_lead::ZEROS, lead_zeros) {
        return None;
    }
    let string_end = tailat(reader, trailer_end.checked_add(flange_lead::LEN)?)?;
    string_end.checked_add(BLOCK_END)
}

fn bend_displays_start(reader: &Reader<'_>, block_end: usize) -> Res<usize> {
    for gap in BEND_FLANGE_GAPS {
        let at = add_or(block_end, gap, "bend displays offset")?;
        if display_object_within(reader, at)? {
            return Ok(at);
        }
    }
    block_end
        .checked_add(BEND_FLANGE_GAPS[0])
        .ok_or_else(|| bad("bend displays offset"))
}

fn bend_displays_at(reader: &Reader<'_>, from: usize) -> Res<Option<(usize, usize)>> {
    let Some(block_end) = bend_flange_block_end(reader, from) else {
        return Ok(None);
    };
    Ok(Some((block_end, bend_displays_start(reader, block_end)?)))
}

/// The start of the class declaration that ends at `end`.
fn declaration_ending(reader: &Reader<'_>, end: usize) -> Option<usize> {
    (1..=LONGEST_NAME).find_map(|len| {
        let start = len.checked_add(new_class_header::LEN)?;
        let found = declaration_at(reader.b, end.checked_sub(start)?)?;
        (found.schema <= 1 && found.is_distinct() && found.body() == Some(end))
            .then_some(found.offset)
    })
}

/// The start of the class tag that ends at `end`. The end of a long tag can read as a short one.
fn class_tag_ending(reader: &Reader<'_>, end: usize) -> Option<usize> {
    [LONG_TAG_LEN, TAG_LEN].into_iter().find_map(|len| {
        let at = end.checked_sub(len)?;
        (reader.class_tag_at(at).is_some() && reader.tag_end(at) == end).then_some(at)
    })
}

/// The start of the named object whose name `CString` starts at `cursor`: the object's class tag, the tag of
/// `moNodeName_c`, then the `CString`. With `declared`, the class can also be a class declaration.
fn named_object_start(reader: &Reader<'_>, cursor: usize, declared: bool) -> Option<usize> {
    if !reader.eq(cursor, &STRING_MARKER) {
        return None;
    }
    let node = class_tag_ending(reader, cursor)?;
    if reader
        .tagged_class_at(node)
        .is_none_or(|class| &**class != "moNodeName_c")
    {
        return None;
    }
    class_tag_ending(reader, node)
        .or_else(|| declared.then(|| declaration_ending(reader, node)).flatten())
}

/// Whether a named object opens with its class tag at `at`.
fn named_object_at(reader: &Reader<'_>, at: usize) -> bool {
    named_object_start(reader, reader.tag_end(reader.tag_end(at)), false) == Some(at)
}

/// Whether the named object whose name `CString` starts at `cursor` has an object identifier other than
/// `0xffffffff`, the identifier of a dimension's parameter object.
fn named_object_has_id(reader: &Reader<'_>, cursor: usize) -> bool {
    reader
        .cstring_end(cursor)
        .is_some_and(|end| at_pu32_ok(reader, end, NAME_TO_OBJECT_ID, |id| id != u32::MAX))
}

/// The first part of a bend table that starts at `at`: u16 `0`, u8 `1`, three axes, the `CString` of the bend table
/// file's path, u32 `3` and u8 `1`. Returns the start of the path, the end of the part and the number of the values of
/// the table's second part, one for each combination of one value of each axis.
fn bend_table_axes(reader: &Reader<'_>, at: usize) -> Option<(usize, usize, usize)> {
    if !(reader.eq(
        at.checked_add(table_axes_lead::ZERO)?,
        &table_axes_lead::ZERO_VALUE.to_le_bytes(),
    ) && reader.eq(
        at.checked_add(table_axes_lead::ONE)?,
        &[table_axes_lead::ONE_VALUE],
    )) {
        return None;
    }
    let mut cursor = at.checked_add(table_axes_lead::LEN)?;
    let mut cells = 1_usize;
    for _ in 0..BEND_TABLE_AXES {
        if !(reader.eq(
            cursor.checked_add(table_axis::ELEMENT_SIZE)?,
            &table_axis::ELEMENT_SIZE_VALUE.to_le_bytes(),
        ) && reader.eq(
            cursor.checked_add(table_axis::KIND)?,
            &table_axis::KIND_VALUE.to_le_bytes(),
        ) && reader.eq(
            cursor.checked_add(table_axis::ONE)?,
            &table_axis::ONE_VALUE.to_le_bytes(),
        )) {
            return None;
        }
        let count =
            usize::try_from(reader.pu32(cursor.checked_add(table_axis::COUNT)?).ok()?).ok()?;
        cells = cells.checked_mul(count)?;
        cursor = cursor
            .checked_add(table_axis::LEN)?
            .checked_add(count.checked_mul(F64_WIDTH)?)?;
        if cursor >= reader.len() {
            return None;
        }
    }
    let end = reader.cstring_end(cursor)?;
    (reader.eq(
        end.checked_add(table_axes_end::AXIS_COUNT)?,
        &table_axes_end::AXIS_COUNT_VALUE.to_le_bytes(),
    ) && reader.eq(
        end.checked_add(table_axes_end::ONE)?,
        &[table_axes_end::ONE_VALUE],
    ))
    .then(|| Some((cursor, end.checked_add(table_axes_end::LEN)?, cells)))
    .flatten()
}

/// Reads the first part of a bend table at the reader ([`bend_table_axes`]) where a display object follows it, and
/// keeps the path of the table's file. Returns the number of the values of the table's second part.
fn bend_table_head(reader: &mut Reader<'_>) -> Res<Option<usize>> {
    let Some((path_at, end, cells)) = bend_table_axes(reader, reader.p) else {
        return Ok(None);
    };
    if !display_object_within(reader, end)? {
        return Ok(None);
    }
    reader.p = path_at;
    let path = reader.cstring()?;
    reader.bend_tables.push(path);
    reader.p = end;
    Ok(Some(cells))
}

/// Reads the second part of a bend table at the reader, where the table's first part stated `cells` values: u32 `1`,
/// u32 `0`, the values, four empty `CString` values, 24 zero bytes, a `moCompFeature_c` object and an 18-byte tail.
/// Returns `false` and reads nothing where the bytes at the reader are not that part.
fn bend_table_values(reader: &mut Reader<'_>, cells: usize) -> Res<bool> {
    let at = reader.p;
    let (Some(one_at), Some(zero_at)) = (
        at.checked_add(table_values::ONE),
        at.checked_add(table_values::ZERO),
    ) else {
        return Ok(false);
    };
    if !(reader.eq(one_at, &table_values::ONE_VALUE.to_le_bytes())
        && reader.eq(zero_at, &table_values::ZERO_VALUE.to_le_bytes()))
    {
        return Ok(false);
    }
    let Some(strings_at) = cells
        .checked_mul(F64_WIDTH)
        .and_then(|values| at.checked_add(table_values::LEN)?.checked_add(values))
        .filter(|&strings_at| strings_at < reader.len())
    else {
        return Ok(false);
    };
    let Some(component_at) =
        strings_at.checked_add(const { BEND_TABLE_STRINGS.len() + BEND_TABLE_ZEROS })
    else {
        return Ok(false);
    };
    if !reader.eq(strings_at, &BEND_TABLE_STRINGS)
        || !at_zeros(
            reader,
            strings_at,
            BEND_TABLE_STRINGS.len(),
            BEND_TABLE_ZEROS,
        )
        || component_at
            .checked_add(DISPLAY_PROBE)
            .is_none_or(|end| end >= reader.len())
        || !isclass(reader, component_at, BEND_TABLE_COMPONENT)?
    {
        return Ok(false);
    }
    reader.skip(sub_or(component_at, at, "bend table component offset")?);
    reader.ptr(Some(BEND_TABLE_COMPONENT))?;
    let tail = reader.p;
    if !(reader.zeros(tail, table_tail::ONE_FIRST)
        && tail
            .checked_add(table_tail::ONE_FIRST)
            .is_some_and(|p| reader.eq(p, &table_tail::ONE_FIRST_VALUE.to_le_bytes()))
        && tail
            .checked_add(table_tail::ONE_SECOND)
            .is_some_and(|p| reader.eq(p, &table_tail::ONE_SECOND_VALUE.to_le_bytes())))
    {
        return Err(bad("bend table tail"));
    }
    reader.skip(table_tail::LEN);
    Ok(true)
}

/// Reads the edge data of a flange at the reader: 18 zero bytes, a u16 count of edges and that many
/// `moMultiEdgeFlangeDataPerEdge_c` objects. Returns `true` where a display object follows the last edge object at
/// once. Returns `false` and reads nothing where the bytes at the reader are not edge data or no display object
/// follows it.
fn flange_edge_data(reader: &mut Reader<'_>) -> Res<bool> {
    let at = reader.p;
    if !reader.zeros(at, edge_lead::COUNT) {
        return Ok(false);
    }
    let Some(count_at) = at.checked_add(edge_lead::COUNT) else {
        return Ok(false);
    };
    let Ok(count) = reader.pu16(count_at) else {
        return Ok(false);
    };
    let Some(first_edge) = at.checked_add(edge_lead::LEN) else {
        return Ok(false);
    };
    if count == 0
        || first_edge
            .checked_add(DISPLAY_PROBE)
            .is_none_or(|end| end >= reader.len())
        || !isclass(reader, first_edge, &[FLANGE_EDGE_CLASS])?
    {
        return Ok(false);
    }
    let edges = reader.attempt(|reader| {
        reader.skip(edge_lead::LEN);
        for _ in 0..count {
            reader.ptr(Some(&[FLANGE_EDGE_CLASS]))?;
        }
        if !display_object_within(reader, reader.p)? {
            return Err(bad("flange edge list: no display object"));
        }
        Ok(())
    })?;
    Ok(edges.is_ok())
}

/// `moMultiEdgeFlangeDataPerEdge_c`: a u16 back-reference, a `moCompEdge_c` object, 66 zero bytes, a
/// `moLinearEdgeGeom_c` object and, in a file of [`FLANGE_EDGE_WORD_VERSION`] or later, u32 `0`. The pointer to the
/// geometry is null in some objects; the bytes that follow such an object are open (DR-1178).
pub(crate) fn flange_edge(reader: &mut Reader<'_>) -> Res<V> {
    if !reader.ptr(None)?.is_ref() {
        return Err(bad("flange edge: no back-reference"));
    }
    let edge_at = reader.p;
    reader.ptr(Some(&["moCompEdge_c"]))?;
    let edge = edge_at..reader.p;
    reader.expect_zeros(edge_zeros::LEN, "flange edge zeros")?;
    let geometry = reader.ptr(Some(&["moLinearEdgeGeom_c"]))?;
    if ver_or(reader, 0) >= FLANGE_EDGE_WORD_VERSION {
        reader.expect_zeros(U32_LEN, "flange edge end word")?;
    }
    reader.note_flange_edge(edge);
    Ok(V::from(geometry))
}

/// `moLinearEdgeGeom_c`: u32 `0` and fifteen f64 values, whose fields are open (DR-1178).
pub(crate) fn linear_edge_geometry(reader: &mut Reader<'_>) -> Res<V> {
    reader.expect_bytes(
        &edge_geometry::ZERO_VALUE.to_le_bytes(),
        "linear edge geometry zero",
    )?;
    reader.skip(edge_geometry::LEN - U32_LEN);
    if reader.p > reader.len() {
        return Err(Stop::End(reader.p));
    }
    Ok(V::None)
}

/// Reads the display objects of the flange that follow a bend's block. A display object at this depth leaves its
/// favourite handle's view data unread, so the position after one display object is not the next display object's
/// class. A bend table that the flange's radius uses lies among the display objects in two parts
/// ([`bend_table_head`], [`bend_table_values`]), and the flange's edge data can lie before the last display objects
/// ([`flange_edge_data`]); each ends where a display object begins. The class of any other next display object is
/// the first display object within [`BEND_DISPLAY_GAP`] bytes, unless a named object lies first. A hem's edge data
/// lies between the flange's display objects and the last ones: where no named object lies within
/// [`BEND_TAIL_WINDOW`] bytes, the first display object within that distance is the next one.
fn flange_displays(reader: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<()> {
    let mut table_cells = None;
    loop {
        displays(reader, dims)?;
        if let Some(cells) = bend_table_head(reader)? {
            table_cells = Some(cells);
            continue;
        }
        if let Some(cells) = table_cells {
            if bend_table_values(reader, cells)? {
                table_cells = None;
                continue;
            }
        }
        if flange_edge_data(reader)? {
            continue;
        }
        let Some(next) = next_display_object(reader, reader.p, BEND_DISPLAY_GAP)? else {
            // A hem's edge data lies between its flange's display objects and the last ones: no named object lies
            // within the window, and the next display object lies further than [`BEND_DISPLAY_GAP`] bytes away.
            if named_object_within(reader, reader.p, BEND_TAIL_WINDOW, true).is_some() {
                return Ok(());
            }
            let Some(far) = next_display_object(reader, reader.p, BEND_TAIL_WINDOW)? else {
                return Ok(());
            };
            reader.jump(far)?;
            continue;
        };
        if named_object_within(reader, reader.p, BEND_DISPLAY_GAP, true).is_some_and(|at| at < next)
        {
            return Ok(());
        }
        reader.jump(next)?;
    }
}

fn bend_later_tail(reader: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<usize> {
    let Some((block_end, displays_at)) = bend_displays_at(reader, reader.p)? else {
        return Err(bad("bend tail: no next object"));
    };
    // The bytes of the span hold class declarations and objects that take map indices, except the two u32 identifiers at
    // the end of the flange block's tail: their bytes can read as a class tag and a small word.
    let ids_at = block_end
        .checked_sub(BLOCK_END)
        .and_then(|n| n.checked_add(BEND_TAIL_IDS))
        .ok_or_else(|| bad("bend tail ids offset"))?;
    reader.jump(ids_at)?;
    reader.skip(BEND_TAIL_IDS_LEN);
    reader.jump(displays_at)?;
    flange_displays(reader, dims)?;
    named_object_within(reader, reader.p, BEND_TAIL_WINDOW, true)
        .ok_or_else(|| bad("bend tail: no next object"))
}

const RELIEF_OBJECT_WORD_FLOOR: u16 = 0x1000;

const RELIEF_WINDOW: usize = 6144;

const BREAK_CORNER_WINDOW: usize = 12288;

/// `moCornerRelief_c`: the feature, whose block has no children, the 126 bytes of its tail, the radius's display
/// objects and, up to the next named object, the relief's own objects (a `moCompFeature_c` and objects that class
/// declarations open), whose fields are open (DR-1185). The next named object frames them, as it frames a bend's
/// later form, and the bytes between give their class declarations and objects their map indices.
pub(crate) fn corner_relief(reader: &mut Reader<'_>) -> Res<V> {
    corner_feature(reader, "moCornerRelief_c", "corner relief", RELIEF_WINDOW)
}

pub(crate) fn break_corner(reader: &mut Reader<'_>) -> Res<V> {
    let mut head = feature(reader, "moBreakCornerFeat_c")?;
    let word_at = add_or(reader.p, relief_tail::WORD, "break corner word offset")?;
    let word = reader.pu32(word_at)?;
    corner_feature_tail(reader, "break corner")?;
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let end = named_object_within(reader, reader.p, BREAK_CORNER_WINDOW, true)
        .ok_or_else(|| bad("break corner: no next object"))?;
    let mut objects = Vec::new();
    while reader.p < end && isclass(reader, reader.p, BREAK_CORNER_CLASSES)? {
        let object = reader.attempt(|reader| {
            let object = reader.ptr(Some(BREAK_CORNER_CLASSES))?;
            if reader.p > end {
                return Err(bad("break corner: object past the next object"));
            }
            Ok(object)
        })?;
        let Ok(object) = object else {
            break;
        };
        objects.push(object);
    }
    let complete = reader.p == end;
    reader.jump(end)?;
    head.set("break_corner_word", V::from(word));
    head.set("dims", V::from(dims));
    head.set("corner_objects", V::from(objects));
    head.set("corner_objects_complete", V::Bool(complete));
    Ok(head)
}

const BREAK_CORNER_CLASSES: &[&str] = &[
    "moLengthParameter_c",
    "moAngleParameter_c",
    "moScalerParameter_c",
    "moIntegerParameter_c",
    "moCompEdge_c",
    "moEdgeRef_c",
    "moSurfaceIdRep_c",
    "moFilletSurfIdRep_c",
    "suObArray",
];

fn corner_feature(reader: &mut Reader<'_>, class: &str, label: &str, window: usize) -> Res<V> {
    let head = feature(reader, class)?;
    corner_feature_tail(reader, label)?;
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let end = named_object_within(reader, reader.p, window, true)
        .ok_or_else(|| bad(format!("{label}: no next object")))?;
    reader.jump(end)?;
    Ok(head)
}

/// Reads the 126 bytes that follow the feature of a corner relief or a break corner: zero bytes, a word, zero bytes,
/// u32 `1`, zero bytes, u32 `1`, the class tag of an object that takes a map index with its 16 bytes, and zero bytes.
/// A display object follows. The bytes of the object's fields are open (DR-1179).
fn corner_feature_tail(reader: &mut Reader<'_>, label: &str) -> Res<()> {
    let at = reader.p;
    let fixed = at_zeros(
        reader,
        at,
        relief_tail::ZEROS_LEAD,
        relief_tail::WORD - relief_tail::ZEROS_LEAD,
    ) && at_zeros(
        reader,
        at,
        relief_tail::ZEROS_FIRST,
        relief_tail::ONE_FIRST - relief_tail::ZEROS_FIRST,
    ) && at_eq(
        reader,
        at,
        relief_tail::ONE_FIRST,
        &relief_tail::ONE_FIRST_VALUE.to_le_bytes(),
    ) && at_zeros(
        reader,
        at,
        relief_tail::ZEROS_SECOND,
        relief_tail::ONE_SECOND - relief_tail::ZEROS_SECOND,
    ) && at_eq(
        reader,
        at,
        relief_tail::ONE_SECOND,
        &relief_tail::ONE_SECOND_VALUE.to_le_bytes(),
    ) && at_eq(
        reader,
        at,
        relief_tail::OBJECT_ONE,
        &relief_tail::OBJECT_ONE_VALUE.to_le_bytes(),
    ) && at_zeros(
        reader,
        at,
        relief_tail::ZEROS_END,
        relief_tail::LEN - relief_tail::ZEROS_END,
    ) && at
        .checked_add(relief_tail::CLASS_TAG)
        .is_some_and(|tag_at| {
            objat(reader, tag_at)
                && (tag_at.checked_add(U16_LEN).is_some_and(|w| {
                    reader
                        .pu16(w)
                        .is_ok_and(|word| word < RELIEF_OBJECT_WORD_FLOOR)
                }) || isclass(reader, tag_at, PMARK).unwrap_or(false))
        });
    if !fixed {
        return Err(bad(format!("{label} tail")));
    }
    let after = at
        .checked_add(relief_tail::LEN)
        .ok_or_else(|| bad(format!("{label} tail offset")))?;
    if !display_object_at(reader, after)? {
        return Err(bad(format!("{label}: no display object")));
    }
    reader.skip(relief_tail::CLASS_TAG);
    reader.take_tagged_object()?;
    reader.skip(relief_tail::LEN - relief_tail::CLASS_TAG - U16_LEN);
    Ok(())
}

const HEM_WINDOW: usize = 512;

/// `moHem_c`: the feature, whose block holds a child count of `2` and the first child, a profile feature that ends with
/// its in-place plane. The second child and the hem's own fields follow, with fields that are open (DR-1180). The next
/// named object frames them, as it frames a bend's later form, and the bytes between give their class declarations and
/// objects their map indices.
pub(crate) fn hem(reader: &mut Reader<'_>) -> Res<V> {
    let head = feature(reader, "moHem_c")?;
    let end = named_object_within(reader, reader.p, HEM_WINDOW, true)
        .ok_or_else(|| bad("hem: no next object"))?;
    reader.jump(end)?;
    Ok(head)
}

/// The 269 bytes of a `moTemplateFlatPattern_c` after its `moCompFeature_c`: 237 bytes, u32 `4` four times, i32 `-1`,
/// u32 `0`, a count of `1` or more and an identifier. The count is not read further. Returns the position after
/// the block.
pub(crate) fn template_flat_block_end(r: &Reader<'_>) -> Res<usize> {
    let mut want = Vec::new();
    for v in [4_u32, 4, 4, 4] {
        want.extend_from_slice(&v.to_le_bytes());
    }
    want.extend_from_slice(&[0xff; 4]);
    want.extend_from_slice(&[0; 4]);
    let at = add_or(r.p, TEMPLATE_FLAT_FIXED, "flat pattern 269 offset")?;
    if !r.eq(at, &want) || r.pu32(add_or(at, want.len(), "flat pattern 269 offset")?)? == 0 {
        return Err(bad("flat pattern 269 bytes"));
    }
    add_or(r.p, TEMPLATE_FLAT_BLOCK, "flat pattern 269 end")
}

/// The bytes of a `moTemplateFlatPattern_c` block before its u32 `4` run.
const TEMPLATE_FLAT_FIXED: usize = 237;

const TEMPLATE_FLAT_BLOCK: usize = 269;

/// The u32 `4` run of the block that ends a `moFlatPattern_c`.
const FLAT_TAIL_RUN: [u8; 16] = [4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0, 4, 0, 0, 0];

/// The identifier of the block that ends a `moFlatPattern_c` and starts at `at`, or `None` where the bytes at `at` are
/// not that block: values (128 bytes), the u32 `4` run, the identifier, u32 `0`, a flag of `0` or `1`, the identifier of
/// the previous body (i32 `-1` when the flag is `0`), i32 `-1` and u32 `0`.
fn flat_tail_id(r: &Reader<'_>, at: usize) -> Res<Option<u32>> {
    let (
        Some(end),
        Some(run),
        Some(zero),
        Some(end_zero),
        Some(minus_one),
        Some(flag_at),
        Some(prev_at),
        Some(id_at),
    ) = (
        at.checked_add(flat_tail::LEN),
        at.checked_add(flat_tail::RUN),
        at.checked_add(flat_tail::ZERO),
        at.checked_add(flat_tail::END_ZERO),
        at.checked_add(flat_tail::MINUS_ONE),
        at.checked_add(flat_tail::FLAG),
        at.checked_add(flat_tail::PREVIOUS),
        at.checked_add(flat_tail::ID),
    )
    else {
        return Ok(None);
    };
    if end > r.len()
        || !r.eq(run, &FLAT_TAIL_RUN)
        || r.pu32(zero)? != 0
        || r.pu32(end_zero)? != 0
        || r.pu32(minus_one)? != u32::MAX
    {
        return Ok(None);
    }
    let flag = r.pu32(flag_at)?;
    let previous = r.pu32(prev_at)?;
    let id = r.pu32(id_at)?;
    let flag_fits = flag == 1 || (flag == 0 && previous == u32::MAX);
    Ok((id != 0 && flag_fits).then_some(id))
}

/// Reads the block that ends a `moFlatPattern_c` followed by more objects, and the identifier of the next body when a
/// `moPerBodySheetMetalDataNew_c` follows it. Returns `false` and reads nothing where the bytes at the reader are not
/// that block.
pub(crate) fn flat_tail_block(r: &mut Reader<'_>) -> Res<bool> {
    if flat_tail_id(r, r.p)?.is_none() {
        return Ok(false);
    }
    r.skip(flat_tail::LEN);
    if r.p.checked_add(6).is_some_and(|end| end <= r.len())
        && at_class_ok(r, r.p, 4, &["moPerBodySheetMetalDataNew_c"])
    {
        r.skip(4);
    }
    Ok(true)
}

const BEND_LINE_CLASS: &str = "moBendSketchLineData_c";

/// The first `swVersion` whose bend-line records write a u32 `1` after their i32 `-1`.
const BEND_LINE_FLAG_VERSION: u32 = 18000;

/// `moBendSketchLineData_c`: a u32 value, i32 `-1` and, from `swVersion` 18000, u32 `1`. An object that a
/// `moBendSketchLineData_c` holds ends there; any other writes a u16 count and that many nested objects.
pub(crate) fn bendsketchline(r: &mut Reader<'_>) -> Res<V> {
    let nested = r
        .open
        .iter()
        .rev()
        .nth(1)
        .is_some_and(|(class, _)| &**class == BEND_LINE_CLASS);
    let value = r.u32()?;
    if r.u32()? != u32::MAX {
        return Err(bad("bend line data -1"));
    }
    if ver_or(r, 0) >= BEND_LINE_FLAG_VERSION && r.u32()? != 1 {
        return Err(bad("bend line data u32 1"));
    }
    if nested {
        return Ok(V::map([("value", V::from(value))]));
    }
    let count = r.u16()?;
    let mut lines = Vec::new();
    for _ in 0..count {
        lines.push(r.ptr(Some(&[BEND_LINE_CLASS]))?);
    }
    Ok(V::map([
        ("value", V::from(value)),
        ("lines", V::from(lines)),
    ]))
}

/// `moUiBend_c`: the feature, whose block has no children, a 130-byte trailer and then a `moBendSketchLineData_c`
/// object or, where the bend has no line data, four zero bytes. The next child of the flat pattern's block follows.
pub(crate) fn uibend(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moUiBend_c")?;
    let at = r.p;
    let zero_gaps = [
        (0, ui_trailer::FIRST_ONE),
        (ui_trailer::FIRST_ONE + 4, ui_trailer::SECOND_ONE),
        (ui_trailer::SECOND_ONE + 4, ui_trailer::WORD),
        (ui_trailer::WORD + 4, ui_trailer::REFERENCE),
    ];
    let shaped = at
        .checked_add(ui_trailer::LEN)
        .is_some_and(|end| end <= r.len())
        && zero_gaps.iter().all(|&(from, to)| {
            at.checked_add(from)
                .is_some_and(|p| to.checked_sub(from).is_some_and(|len| r.zeros(p, len)))
        })
        && at
            .checked_add(ui_trailer::FIRST_ONE)
            .is_some_and(|p| r.pu32(p).ok() == Some(1))
        && at
            .checked_add(ui_trailer::SECOND_ONE)
            .is_some_and(|p| r.pu32(p).ok() == Some(1))
        && at
            .checked_add(ui_trailer::END_ZERO)
            .is_some_and(|p| r.pu32(p).ok() == Some(0));
    if !shaped {
        return Err(bad("bend trailer"));
    }
    let ref_at = add_or(at, ui_trailer::REFERENCE, "bend reference offset")?;
    let reference = r.pu32(ref_at)?;
    r.skip(ui_trailer::LEN);
    let lines = if r.zeros(r.p, 4) {
        r.skip(4);
        V::None
    } else {
        V::from(r.ptr(Some(&[BEND_LINE_CLASS]))?)
    };
    Ok(V::map([("ref", V::from(reference)), ("lines", lines)]))
}

fn named_object_within(
    reader: &Reader<'_>,
    from: usize,
    window: usize,
    declared: bool,
) -> Option<usize> {
    let mut cursor = from;
    let limit = from.checked_add(window)?;
    while cursor < limit && cursor.checked_add(8).is_some_and(|end| end < reader.len()) {
        if let Some(start) = named_object_start(reader, cursor, declared) {
            if !declared || named_object_has_id(reader, cursor) {
                return Some(start);
            }
        }
        cursor = cursor.checked_add(1)?;
    }
    None
}

const LONG_HEAD_ZEROS: std::ops::RangeInclusive<usize> = 17..=32;

/// The length of the zero run at the reader's position when it is one of [`LONG_HEAD_ZEROS`], the
/// block's fixed bytes follow it and the tail's string and marks follow them, and no other length in
/// the range does.
fn long_head_zeros(reader: &Reader<'_>, class: &str) -> Option<usize> {
    let mut found = None;
    let mut count = 0_usize;
    for zeros_ in LONG_HEAD_ZEROS {
        if reader.zeros(reader.p, zeros_)
            && reader
                .p
                .checked_add(zeros_)
                .and_then(|p| p.checked_add(fixed(class)))
                .is_some_and(|at| tailat(reader, at).is_some())
        {
            found = Some(zeros_);
            count = count.checked_add(1)?;
        }
    }
    if count == 1 {
        found
    } else {
        None
    }
}

fn profile_instance_head_zeros(
    reader: &Reader<'_>,
    class: &str,
    count: u16,
    kids: &[Ptr],
) -> Res<Option<usize>> {
    if class == "moProfileFeature_c"
        && count == 1
        && kids.len() == 1
        && kids[0].obj_class() == Some("moSketchBlockInst_c")
        && reader.zeros(reader.p, profile_instance::LEN)
        && reader
            .p
            .checked_add(profile_instance::LEN)
            .and_then(|p| p.checked_add(fixed(class)))
            .is_some_and(|at| tailat(reader, at).is_some())
    {
        for zeros_ in LONG_HEAD_ZEROS {
            if reader.zeros(reader.p, zeros_)
                && reader
                    .p
                    .checked_add(zeros_)
                    .and_then(|p| p.checked_add(fixed(class)))
                    .is_some_and(|at| tailat(reader, at).is_some())
            {
                return Err(bad("ambiguous profile instance block prefix"));
            }
        }
        Ok(Some(profile_instance::LEN))
    } else {
        Ok(None)
    }
}

/// Whether the bytes from the reader's position to the component of a cut-list item at `end` are whole
/// little-endian u32 words, each at most `0xffff` or i32 `-1`: identifiers and counts, among which no
/// object stands.
pub(crate) fn cut_item_lead_words(r: &Reader<'_>, end: usize) -> bool {
    end > r.p
        && end
            .checked_sub(r.p)
            .is_some_and(|len| len.is_multiple_of(U32_LEN))
        && (r.p..end).step_by(U32_LEN).all(|at| {
            r.pu32(at)
                .is_ok_and(|word| u16::try_from(word).is_ok() || word == u32::MAX)
        })
}

/// Whether the bytes from the reader's position to the component of a cut-list item at `end` are the item's lead:
/// bytes that hold an i32 `-1`, or zero bytes, a u32 count *n*, *n* u32 identifiers, three u32 words, u32 `1` and
/// zero bytes. The three words are i32 `-1` and two u32 `0` in the lead's null form.
fn cut_item_lead(r: &Reader<'_>, end: usize) -> Res<bool> {
    let Some(span) = end.checked_sub(r.p) else {
        return Ok(false);
    };
    if r.slice(r.p, span).windows(4).any(|w| w == [0xff; 4]) {
        return Ok(true);
    }
    let at =
        r.p.checked_add(r.zero_run(r.p, span))
            .ok_or_else(|| bad("cut item lead offset"))?;
    if at >= end {
        return Ok(false);
    }
    let count = r.pu32(at)?;
    if count == 0 || count > MAX_CUT_ITEM_IDS {
        return Ok(false);
    }
    let count = usize::try_from(count).map_err(|_| bad("cut list item count exceeds usize"))?;
    let Some(one) = count
        .checked_mul(U32_LEN)
        .and_then(|n| n.checked_add(U32_LEN + CUT_ITEM_TRIPLE_LEN))
        .and_then(|off| at.checked_add(off))
    else {
        return Ok(false);
    };
    let Some(after) = one.checked_add(U32_LEN) else {
        return Ok(false);
    };
    Ok(after <= end
        && r.pu32(one)? == 1
        && end
            .checked_sub(after)
            .is_some_and(|len| r.zeros(after, len)))
}

/// The u32 `0` (in files of `swVersion` 16000 and above), the seven f64 and the zero byte that end
/// a revolve's axis reference. An axis reference that holds a `moCompRefAxis_c` has read them in its
/// jump to the next object, so the reader already stands at the `moRevEndSpec_c` and nothing is left
/// to read.
fn revolve_axis_tail(reader: &mut Reader<'_>) -> Res<()> {
    if isclass(reader, reader.p, &["moRevEndSpec_c"])? {
        return Ok(());
    }
    if ver_or(reader, 99999) >= 16000 {
        reader.expect_zeros(4, "revolve u32 0")?;
    }
    for _ in 0..7 {
        reader.f64()?;
    }
    reader.expect_bytes(&[0], "revolve u8 0")
}

pub(crate) const SURFACE_BODY_HANDLE_REACH: usize = 120;

const SPLIT_ITEMS: u16 = 4096;

/// `moSplitItem_c`: a split body's file path, u16 `0`, a u32 count and that many compressed bodies.
pub(crate) fn split_item(r: &mut Reader<'_>) -> Res<V> {
    let path = r.cstring()?;
    r.expect_zeros(2, "split item u16 0")?;
    let count = r.u32()?;
    if count > u32::from(SPLIT_ITEMS) {
        return Err(bad("split item body count"));
    }
    for _ in 0..count {
        sketch::blob(r)?;
    }
    Ok(V::map([("path", V::Str(path)), ("bodies", V::from(count))]))
}

#[cfg(test)]
mod tests;

use super::super::reader::{
    bad, MarkOwner, MeshSource, ParameterRecord, PointPlace, Ptr, RadiusForm, Reader, Res, Stop,
    ThreadValues, TurnReference, WalkedFill, WalkedMirror, WalkedSweepSection, WalkedThread,
    WalkedThreadEnd, V,
};
use super::endspec::{
    face_section, up_to_body_handle, uptoface, uptoface_at, UPTOFACE_LEAD, UP_TO_BODY_SHORT_ZEROS,
};
use super::favhandle::view_frames_end;
use super::frame::{frame, frame_end};
use super::refs::{handle_run, handle_run_end, pmark_close_refs_at, refblock};
use super::{contact, ctx, sketch};
use crate::declaration::{declaration_at, schema_one_declarations, Declaration, LONGEST_NAME};
use crate::layout::bend_block_trailer as bend_trailer;
use crate::layout::bend_flange_block_lead as flange_lead;
use crate::layout::bend_table_axes_end as table_axes_end;
use crate::layout::bend_table_axes_lead as table_axes_lead;
use crate::layout::bend_table_axis as table_axis;
use crate::layout::bend_table_values_lead as table_values;
use crate::layout::bend_table_values_tail as table_tail;
use crate::layout::body_folder_own_zeros as body_zeros;
use crate::layout::body_folder_own_zeros_before_10000 as body_zeros_before_10000;
use crate::layout::byref_end_point_handle as end_handle;
use crate::layout::byref_end_point_handle_tail as end_handle_tail;
use crate::layout::corner_relief_tail as relief_tail;
use crate::layout::cut_list_folder_tail as cut_tail;
use crate::layout::cut_list_sort_head as sort_head;
use crate::layout::detail_cabinet_link_tail as cabinet_link;
use crate::layout::detail_folder_item_tail as folder_item_tail;
use crate::layout::display_object_lead as display_lead;
use crate::layout::extrusion_start_block as extrusion_block_layout;
use crate::layout::feature_object_block_head as block_head;
use crate::layout::fillet_zero_block_before_6000 as zero_block;
use crate::layout::flange_edge_data_lead as edge_lead;
use crate::layout::flange_edge_zeros as edge_zeros;
use crate::layout::flat_pattern_tail_block as flat_tail;
use crate::layout::linear_edge_geometry as edge_geometry;
use crate::layout::mfc_new_class_header as new_class_header;
use crate::layout::revolution_end_spec as rev_end;
use crate::sole::sole;
use crate::word::{tagword, LONG_TAG_LEN, LONG_TAG_WORD, TAG_LEN};
use axis::axistail;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
use dimension::{
    display_object_at, display_object_within, display_within, displays, next_display_object,
    DISPLAY,
};
use dimension::{placement, PLACEMENT_HANDLE_ZEROS};
use extrusion_block::{
    block74_at, block_after_zero_word, drafted_block, drafted_block_behind, face_block_start,
    short_block_behind, vertex_block_at,
};

use crate::layout::profile_block_after_instance_prefix as profile_instance;

use crate::layout::revolution_turn_block as turn;
use crate::layout::scale_tail as scale_layout;
use crate::layout::sheet_metal_flag_words as sheet_flags;
use crate::layout::sketch_dimension_parameter_trailer as trailer;
use crate::layout::sketch_dimension_parameter_trailer_before_10000 as trailer_before_10000;

use crate::layout::ui_bend_trailer as ui_trailer;
use crate::layout::weldment_feature_own_bytes as weldment_own;

pub(crate) const UCS: &[&str] = &[
    "moUnitComponent_c",
    "moChainComponent_c",
    "moContextChainComponent_c",
    "moContextUnitComponent_c",
];

pub(crate) const EXTRUDE: &[&str] = &[
    "moSMBaseFlange_c",
    "moExtruThin_c",
    "moExtrusion_c",
    "moICE_c",
    "moRevolution_c",
    "moRevCut_c",
    "moHelix_c",
    "moSweepCut_c",
    "moCut_c",
];

pub(crate) const PROFILE_OWNERS: &[&str] = &[
    "moExtrusion_c",
    "moExtruThin_c",
    "moICE_c",
    "moCut_c",
    "moBossThin_c",
    "moCutThin_c",
    "moExtruRefSurface_c",
    "moRevolution_c",
    "moRevCut_c",
    "moRevolutionThin_c",
    "moRevCutThin_c",
    "moRevolvRefSurf_c",
    "moHelix_c",
];

/// Three i32 -12345.
pub(crate) const M12345: [u8; 12] = [
    0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
];

#[derive(Debug, Clone)]
pub(crate) struct CoreState {
    pub(crate) featdim: Vec<bool>,
    pub(crate) offdim: Vec<u8>,
    pub(crate) skbox: bool,
    pub(crate) framed: bool,
}

impl Default for CoreState {
    fn default() -> Self {
        Self {
            featdim: vec![false],
            offdim: vec![0],
            skbox: false,
            framed: false,
        }
    }
}

/// `new`: swVersion >= 11000, or assumed when unknown.
pub(crate) fn new(r: &Reader<'_>) -> bool {
    r.ver.is_none_or(|v| v >= 11000)
}

pub(crate) fn ver(r: &Reader<'_>) -> Option<u32> {
    r.ver
}

/// The first `swVersion` that saves a part in the block container; lower
/// versions save it as a compound file, with older object layouts (§2.3).
pub(crate) const FIRST_BLOCK_CONTAINER_VERSION: u32 = 8000;

pub(crate) fn ver_or(r: &Reader<'_>, default: u32) -> u32 {
    match r.ver {
        Some(v) if v != 0 => v,
        _ => default,
    }
}

pub(crate) fn nodename(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::Str(r.cstring()?))
}

/// The first `swVersion` whose named-object header writes a u32 at +12; below it the header ends at +12.
const NAMED_WORD_VERSION: u32 = 6000;

pub(crate) fn named(r: &mut Reader<'_>) -> Res<V> {
    let nm = r.ptr(Some(&["moNodeName_c"]))?;
    r.u32()?;
    let fam = r.u16()?;
    let _boolean = r.u8()?;
    let _schema = r.u8()?;
    let oid = r.u32()?;
    if ver_or(r, u32::MAX) >= NAMED_WORD_VERSION {
        r.u32()?;
    }
    let has_string = r.eq(r.p, &STRING_MARKER);
    if has_string == before_named_string(r) {
        r.layout_assumptions.push(format!(
            "named-object header: assume CString present={has_string} from the record bytes"
        ));
    }
    if has_string {
        r.cstring()?;
    }
    let name = match nm {
        Ptr::Obj { value, .. } => value,
        other => V::from(other),
    };
    if let (V::Str(text), Some(&(_, at))) = (&name, r.open.last()) {
        r.names.insert(at, text.clone());
        r.feature_numbers.insert(at, oid);
    }
    Ok(V::map([
        ("name", name),
        ("fam", V::from(fam)),
        ("oid", V::from(oid)),
    ]))
}

/// `tailat`: the end of the block's +55 string when the block tail's
/// marks follow it.
pub(crate) fn tailat(r: &Reader<'_>, s: usize) -> Option<usize> {
    r.cstring_end(s).filter(|&e| {
        r.b.get(e..).is_some_and(opens_with_tail_marker)
            && e.checked_add(54).is_some_and(|at| r.eq(at, &[0x02, 0x00]))
    })
}

/// Whether `bytes` opens with a block tail marker: a byte `0` or `1`, then
/// `ff ff 00 00` (`sldprt.md` §2.3).
pub(crate) fn opens_with_tail_marker(bytes: &[u8]) -> bool {
    matches!(bytes, [0 | 1, 0xff, 0xff, 0x00, 0x00, ..])
}

const FEATURE_MESSAGE_TAIL: usize = 30;
const FEATURE_MESSAGE_REACH: usize = 32;

/// The tail string of a feature block that opens with a group identifier
/// (u32 `100000` + *k*), zero bytes and 35 or 37 fixed bytes.
fn grouped_block_tail(r: &Reader<'_>, class: &str) -> Option<usize> {
    contour_group_at(r, r.p)?;
    let at = r.p.checked_add(4)?;
    for z in 0..FEATURE_MESSAGE_REACH {
        if !r.zeros(at, z) {
            break;
        }
        for len in [fixed(class), BLOCK_FIXED] {
            let tail = at.checked_add(z)?.checked_add(len)?;
            if tailat(r, tail).is_some() {
                return Some(tail);
            }
        }
    }
    None
}

const HOLE_CHILD_WORD_MAX: u32 = 2;
/// The bytes of two flag words and eight zero bytes that can stand before a hole's child.
const HOLE_CHILD_FLAGS_GAP: usize = 16;
const BLOCK_FIXED: usize = 35;
/// The bytes of a block tail's word lead: u32 `0`, a small u32 and u32 `0`.
const WORD_LEAD: usize = 12;

pub(crate) fn word_lead_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 4)
        && at
            .checked_add(4)
            .is_some_and(|p| r.pu32(p).is_ok_and(|w| (1..16).contains(&w)))
        && at_zeros(r, at, 8, 4)
}
const BLOCK_TAIL_RECORD: usize = 64;
const BLOCK_TAIL_ZEROS: [usize; 5] = [12, 14, 10, 16, 8];
const BLOCK_ZERO_RUN: usize = 12;

/// A feature block's rebuild message after its zero run: a non-zero u32
/// code, a byte `1` and a `CString` that the block's tail string follows 30
/// bytes later; returns the string's start and end.
fn feature_message(r: &Reader<'_>) -> Res<Option<(usize, usize)>> {
    for z in 0..FEATURE_MESSAGE_REACH {
        if !r.zeros(r.p, z) {
            break;
        }
        let Some(q) = r.p.checked_add(z) else {
            break;
        };
        if q.checked_add(9).is_none_or(|end| end > r.len()) {
            break;
        }
        let Some(flag_at) = q.checked_add(4) else {
            break;
        };
        if r.pu32(q)? == 0 || r.byte(flag_at)? != 1 {
            continue;
        }
        let Some(at) = q.checked_add(5) else {
            break;
        };
        let Some(end) = r.cstring_end(at) else {
            continue;
        };
        if end
            .checked_add(FEATURE_MESSAGE_TAIL)
            .is_some_and(|p| tailat(r, p).is_some())
        {
            return Ok(Some((at, end)));
        }
    }
    Ok(None)
}

fn fixed(c: &str) -> usize {
    if EXTRUDE.contains(&c) {
        BLOCK_FIXED + 2
    } else {
        BLOCK_FIXED
    }
}

/// `backlink`: an end-tag folder's link starts at `q` at once: a
/// back-reference (to its opening folder) and eight zero bytes, with no
/// block-tail u32 or folder u32 0 before it (a part that declares `swVersion` 17000).
pub(crate) fn backlink(r: &Reader<'_>, q: usize) -> bool {
    q.checked_add(10).is_some_and(|end| end <= r.len())
        && r.pu16(q).is_ok_and(|w| w != 0 && !tagword(w))
        && at_zeros(r, q, 2, 8)
}

const BLOCK_TAIL_REACH: usize = 512;

fn block_owner(class: &str) -> Option<String> {
    (EXTRUDE.contains(&class)
        || REVOLVES.contains(&class)
        || matches!(
            class,
            "moDetailCabinet_c"
                | "moMirrorStock_c"
                | "moHoleWzd_c"
                | "moMirrorPattern_c"
                | "moMirrorSolid_c"
                | "moEdgeFlange_c"
                | "moSMMiteredFlange_c"
                | "moSolidToSheetMetal_c"
                | "moTemplateFlatPattern_c"
        ))
    .then(|| class.to_owned())
}

fn block_kid(reader: &mut Reader<'_>, owner: Option<&String>) -> Res<Ptr> {
    let outer = std::mem::replace(&mut reader.st.block_owner, owner.cloned());
    let kid = reader.ptr(None);
    reader.st.block_owner = outer;
    kid
}

pub(crate) fn block_inputs(reader: &mut Reader<'_>, class: &str) -> Res<(u16, Vec<Ptr>)> {
    reader.expect_zeros(4, &format!("{class} head zeros"))?;
    if reader.u16()? == LONG_TAG_WORD {
        // The long form of a back-reference to an earlier object.
        let at = reader.p;
        let index = reader.u32()?;
        if !(1..reader.counter).contains(&index) {
            return Err(bad(format!("{class} head reference at +{at}")));
        }
    }
    let count = reader.u16()?;
    let mut kids: Vec<Ptr> = Vec::new();
    let owner = block_owner(class);
    for cursor in 0..count {
        if cursor != 0 && reader.p >= reader.len() {
            break;
        }
        if class == "moHem_c" && cursor != 0 {
            break;
        }
        if cursor != 0
            && reader.zeros(reader.p, 12)
            && reader
                .p
                .checked_add(12)
                .and_then(|p| p.checked_add(fixed(class)))
                .is_some_and(|at| tailat(reader, at).is_some())
            && !objat(reader, reader.p)
        {
            break;
        }
        let kid = block_kid(reader, owner.as_ref())?;
        let plane = kid.obj_class() == Some("moRefPlane_c");
        kids.push(kid);
        if plane && ref_plane::plndata_at(reader, reader.p)? {
            reader.ptr(None)?;
        }
        while class == "moFoldUpDownSketchFolder_c"
            && cursor.checked_add(1).is_some_and(|next| next < count)
            && isclass(reader, reader.p, &["moProfileRef_w"])?
        {
            kids.push(reader.ptr(Some(&["moProfileRef_w"]))?);
        }
    }
    let fold_last = kids.last().and_then(Ptr::obj_class).is_some_and(|c| {
        matches!(
            c,
            "moFoldUpDownSketchXformData_c" | "moFoldUpDownFeatXformData_c"
        )
    });
    while fold_last && isclass(reader, reader.p, &["moUiBend_c"])? {
        kids.push(block_kid(reader, owner.as_ref())?);
    }
    if let Some((_, at)) = reader
        .open
        .last()
        .filter(|(class, _)| PROFILE_OWNERS.contains(&class.as_ref()))
    {
        if let Some(kid) = sole(
            kids.iter()
                .filter(|kid| kid.class() == Some("moProfileFeature_c")),
        ) {
            let profile = match kid {
                Ptr::Ref { index, .. } => reader
                    .positions
                    .get(index)
                    .and_then(|at| reader.names.get(at))
                    .cloned(),
                Ptr::Obj { value, .. } => value.get("name").as_str().map(str::to_owned),
                Ptr::Null => None,
            };
            if let (Some(owner), Some(profile)) = (reader.names.get(at), profile) {
                reader.profile_inputs.push((owner.clone(), profile));
            }
        }
    }
    Ok((count, kids))
}

pub(crate) fn block(reader: &mut Reader<'_>, class: &str, endtag: bool) -> Res<V> {
    let (count, mut kids) = block_inputs(reader, class)?;
    let owner = block_owner(class);
    if class == "moHem_c" {
        // A hem's block has no head zeros, fixed bytes or tail of its own after its children.
        return Ok(V::from(kids));
    }
    while count != 0
        && isclass(
            reader,
            reader.p,
            &[
                "moFoldUpDownSketchXformData_c",
                "moFoldUpDownFeatXformData_c",
            ],
        )?
    {
        kids.push(reader.ptr(None)?);
        while isclass(reader, reader.p, &["moUiBend_c"])? {
            kids.push(block_kid(reader, owner.as_ref())?);
        }
    }
    if matches!(class, "moHem_c" | "moStock_c") && objat(reader, reader.p) {
        return Ok(V::from(kids));
    }
    if class == "moEdgeFlange_c" {
        // A sheet-metal flange's display object follows its counted children, then a block whose fields are open
        // (EV-23); the block is framed by the next named object, as the bend's first form is.
        while isclass(reader, reader.p, DISPLAY)? {
            kids.push(reader.ptr(None)?);
        }
        if let Some(z) = BLOCK_TAIL_ZEROS.into_iter().find(|&z| {
            reader.zeros(reader.p, z)
                && reader
                    .p
                    .checked_add(z)
                    .and_then(|p| p.checked_add(fixed(class)))
                    .is_some_and(|at| tailat(reader, at).is_some())
        }) {
            reader.skip(
                z.checked_add(fixed(class))
                    .ok_or_else(|| bad("flange tail skip overflow"))?,
            );
            if let Some(kind) = tailat(reader, reader.p) {
                reader.p = kind
                    .checked_add(BLOCK_TAIL_RECORD)
                    .ok_or_else(|| bad("flange tail record offset"))?;
            }
        }
        framed_tail(reader, &mut kids, "flange tail: no next object")?;
        return Ok(V::from(kids));
    }
    while count != 0
        && class == "moSketchBlockInst_c"
        && isclass(reader, reader.p, &["moDetailFolder_c"])?
    {
        kids.push(reader.ptr(None)?);
    }
    if count != 0 && class == "moHoleWzd_c" {
        // Children, each after zero, four or two zero bytes.
        while let Some(gap) = [0_usize, 4, 2]
            .into_iter()
            .find(|&z| reader.zeros(reader.p, z) && at_obj(reader, reader.p, z))
            .or_else(|| {
                // u32 `1`, u32 `1` and eight zero bytes before a child.
                (reader.eq(reader.p, &[1, 0, 0, 0, 1, 0, 0, 0])
                    && at_zeros(reader, reader.p, 8, 8)
                    && at_obj(reader, reader.p, HOLE_CHILD_FLAGS_GAP))
                .then_some(HOLE_CHILD_FLAGS_GAP)
            })
            .or_else(|| {
                (reader
                    .pu32(reader.p)
                    .is_ok_and(|w| w <= HOLE_CHILD_WORD_MAX)
                    && at_obj(reader, reader.p, 4))
                .then_some(4)
            })
        {
            reader.skip(gap);
            kids.push(reader.ptr(None)?);
            if reader
                .len()
                .checked_sub(reader.p)
                .is_some_and(|rest| reader.zeros(reader.p, rest))
            {
                return Ok(V::from(kids));
            }
        }
    }
    if count != 0 && closing_references(reader) {
        return Ok(V::from(kids));
    }
    if class == "moSM3dBend_c" && sketched_bend::further_children(reader, &mut kids)? {
        return Ok(V::from(kids));
    }
    while class == "moTemplateFlatPattern_c"
        && count != 0
        && isclass(reader, reader.p, short_head::UI_BEND)?
    {
        kids.push(reader.ptr(Some(short_head::UI_BEND))?);
    }
    while class == "moFoldUpDownSketchFolder_c" && isclass(reader, reader.p, &["moProfileRef_w"])? {
        kids.push(reader.ptr(Some(&["moProfileRef_w"]))?);
    }
    if count != 0 && reader.p >= reader.len() {
        return Ok(V::from(kids));
    }
    if let Some(end) = (class == "moInkMarkupFolder_c")
        .then(|| super::bitmap::gif_image_end(reader))
        .flatten()
    {
        // The markup's image (its u16 length and the GIF bytes) ends the block.
        reader.p = end;
        return Ok(V::from(kids));
    }
    let hole_flag = hole_flag_without_input_word(reader, class, count);
    let mut word = reader.pu16(reader.p)?;
    let head_lead = (count != 0 && hole_flag.is_none())
        .then(|| short_head::lead(reader, fixed(class)))
        .flatten();
    let short_head = head_lead == Some(0);
    if short_head
        || (count != 0
            && reader.eq(reader.p, &[1, 0, 0, 0])
            && reader
                .p
                .checked_add(4)
                .is_some_and(|at| reader.zeros(at, 12) || word_lead_at(reader, at))
            && reader
                .p
                .checked_add(16)
                .and_then(|p| p.checked_add(fixed(class)))
                .is_some_and(|at| tailat(reader, at).is_some()))
    {
        // u32 `1` before the block's zero bytes; four zero bytes in the short head.
        reader.skip(4);
        word = 0;
    }
    if count != 0 && word != 0 && !tagword(word) && hole_flag.is_none() {
        ftrlink(reader, &format!("{class} children"))?;
    }
    let inputs_end = reader.p;
    let mut found = hole_flag
        .and_then(|_| HOLE_INPUTS_END_TO_STRING.checked_sub(fixed(class)))
        .or(short_head.then_some(short_head::ZEROS))
        .or(head_lead
            .filter(|&lead| lead != 0)
            .and_then(|lead| lead.checked_add(4)?.checked_add(short_head::ZEROS)));
    for zeros_ in [12_usize, 14, 10, 16, 8, 2] {
        if found.is_none()
            && reader.zeros(reader.p, zeros_)
            && reader
                .p
                .checked_add(zeros_)
                .and_then(|p| p.checked_add(fixed(class)))
                .is_some_and(|at| tailat(reader, at).is_some())
        {
            found = Some(zeros_);
            break;
        }
    }
    if found.is_none()
        && word_lead_at(reader, reader.p)
        && reader
            .p
            .checked_add(WORD_LEAD)
            .and_then(|p| p.checked_add(fixed(class)))
            .is_some_and(|at| tailat(reader, at).is_some())
    {
        found = Some(WORD_LEAD);
    }
    let count_head = found.is_none()
        && reader.zeros(reader.p, 8)
        && reader
            .p
            .checked_add(8)
            .is_some_and(|at| reader.pu32(at).is_ok_and(|w| (1..16).contains(&w)))
        && reader
            .p
            .checked_add(12)
            .and_then(|p| p.checked_add(fixed(class)))
            .is_some_and(|at| tailat(reader, at).is_some());
    let zeros_ = match found {
        Some(zeros_) => zeros_,
        None => {
            if count_head
                || (class == "moSketchBlockInst_c" && count != 0 && {
                    let mut found_ = None;
                    let limit = add_or(reader.p, 2000, "block inst reach overflow")?;
                    for q in reader.p..limit {
                        if reader.zeros(q, 12)
                            && q.checked_add(47)
                                .is_some_and(|at| tailat(reader, at).is_some())
                        {
                            found_ = Some(q);
                            break;
                        }
                    }
                    if let Some(found_) = found_ {
                        reader.p = found_;
                        true
                    } else {
                        false
                    }
                })
            {
                12
            } else if reader.eq(reader.p, &SUPPRESSED_HEAD)
                && reader
                    .p
                    .checked_add(12 + 35)
                    .is_some_and(|at| tailat(reader, at).is_some())
            {
                if EXTRUDE.contains(&class) {
                    10
                } else {
                    12
                }
            } else if let Some(z) = (0..FEATURE_MESSAGE_REACH).find(|&z| {
                reader.zeros(reader.p, z)
                    && reader
                        .p
                        .checked_add(z)
                        .and_then(|p| p.checked_add(fixed(class)))
                        .is_some_and(|at| tailat(reader, at).is_some())
            }) {
                z
            } else if let Some(short) = profile_instance_head_zeros(reader, class, count, &kids)? {
                short
            } else if let Some(long) = long_head_zeros(reader, class) {
                long
            } else if let Some(end) = grouped_block_tail(reader, class) {
                reader.p = end
                    .checked_sub(fixed(class))
                    .ok_or_else(|| bad("grouped block tail offset"))?;
                0
            } else if let Some((at, end)) = feature_message(reader)? {
                reader.st.part.message_at = Some(at);
                reader.p = end
                    .checked_add(FEATURE_MESSAGE_TAIL)
                    .and_then(|p| p.checked_sub(fixed(class)))
                    .ok_or_else(|| bad("feature message tail offset"))?;
                0
            } else if let Some(at) = {
                let min_q = reader
                    .p
                    .checked_add(fixed(class))
                    .ok_or_else(|| bad("block tail min_q overflow"))?;
                let limit = reader
                    .p
                    .checked_add(BLOCK_TAIL_REACH)
                    .map_or(reader.len(), |end| end.min(reader.len()));
                let mut found = None;
                for q in reader.p..limit {
                    if q >= min_q && tailat(reader, q).is_some() {
                        found = Some(q);
                        break;
                    }
                    if objat(reader, q) {
                        break;
                    }
                }
                found
            } {
                reader.layout_assumptions.push(format!(
                    "{class}: assume the block tail is the first one found by a byte scan"
                ));
                reader.p = at
                    .checked_sub(fixed(class))
                    .ok_or_else(|| bad("block tail offset"))?;
                0
            } else {
                return Err(bad(format!("{class} head zeros 2 at +{}", reader.p)));
            }
        }
    };
    reader.skip(zeros_);
    reader.skip(fixed(class));
    let Some(kind) = tailat(reader, reader.p) else {
        return Err(bad(format!("{class}: block +55 string and tail")));
    };
    let flag = hole_flag.or_else(|| {
        (!count_head
            && inputs_end
                .checked_add(INPUTS_END_TO_STRING)
                .is_some_and(|at| reader.p == at))
        .then(|| suppression_flag(reader, inputs_end))
        .flatten()
    });
    let identifier = class == "moSketchBlockMgr_c";
    let end = if before_named_string(reader) {
        BLOCK_END_BEFORE_NAMED_STRING
    } else {
        BLOCK_END
    };
    let preferred = if before_named_string(reader) {
        end
    } else {
        reader.p = kind
            .checked_add(end)
            .ok_or_else(|| bad("block tail preferred offset"))?;
        let link = endtag && backlink(reader, reader.p);
        if new(reader)
            && (identifier || (!objat(reader, reader.p) && !ownnext(reader, class) && !link))
        {
            add_or(end, 4, "block tail preferred offset")?
        } else {
            end
        }
    };
    let framed = thread_frame_lead(reader, class, kind, end)?;
    let preferred = framed.unwrap_or(preferred);
    let mut selected = (identifier || framed.is_some()).then_some(preferred);
    for length in [preferred, 60, 64, 68] {
        if selected.is_some() {
            break;
        }
        reader.p = kind
            .checked_add(length)
            .ok_or_else(|| bad("block tail candidate offset"))?;
        let supports = if class == "moDetailCabinet_c" {
            reader.look_ahead(|reader| cabinettail(reader, V::None).is_ok())
        } else {
            objat(reader, reader.p)
                || ownnext(reader, class)
                || (endtag && backlink(reader, reader.p))
        };
        if supports {
            selected = Some(length);
        }
    }
    if selected.is_none()
        && class == "moDetailFolder_c"
        && kind
            .checked_add(BLOCK_END + folder_item_tail::ONE)
            .is_some_and(|at| {
                reader
                    .pu16(at)
                    .is_ok_and(|word| word == folder_item_tail::ONE_VALUE)
            })
        && kind
            .checked_add(BLOCK_END + folder_item_tail::LEN)
            .is_some_and(|at| objat(reader, at))
    {
        selected = Some(BLOCK_END + folder_item_tail::LEN);
    }
    let length = selected.unwrap_or(preferred);
    let tail_end = kind
        .checked_add(length)
        .ok_or_else(|| bad("block tail end offset"))?;
    let confirmed = (selected.is_none() && own_bytes::own_tail_at(reader, class, tail_end))
        || own_bytes::own_tail_spans_save_end(reader, class, kind, end, tail_end);
    if (length != preferred || selected.is_none()) && !confirmed {
        reader.layout_assumptions.push(format!(
            "{class}: assume feature block tail length {length}"
        ));
    }
    reader.p = tail_end;
    reader.st.part.block_flag = flag;
    Ok(V::from(kids))
}

/// The bytes from the end of a feature block's inputs to its +55 string: the
/// twelve bytes that hold the suppression flag and the fixed bytes.
const INPUTS_END_TO_STRING: usize = block_head::LEN - block_head::INPUT_WORD;

/// The offset of the suppression flag of the feature block whose inputs end
/// at `inputs_end`: a u16 `0` (built) or `1` (suppressed) followed by u16 `0`.
fn suppression_flag(reader: &Reader<'_>, inputs_end: usize) -> Option<usize> {
    let at = inputs_end.checked_add(block_head::SUPPRESSED - block_head::INPUT_WORD)?;
    let zero = inputs_end.checked_add(block_head::ZERO_14 - block_head::INPUT_WORD)?;
    (reader.pu16(at).is_ok_and(|flag| flag <= 1) && reader.pu16(zero).is_ok_and(|word| word == 0))
        .then_some(at)
}

/// The first `swVersion` whose Hole Wizard blocks write the twelve bytes after
/// their inputs written in place.
const HOLE_INPUT_WORD_VERSION: u32 = 12000;

/// The bytes from the end of a Hole Wizard block's inputs written in place to
/// its +55 string in a file before [`HOLE_INPUT_WORD_VERSION`]: the twelve
/// bytes without their u32 at +8, then the fixed bytes.
const HOLE_INPUTS_END_TO_STRING: usize = block_head::LEN - block_head::SUPPRESSED;

/// The offset of the suppression flag of the Hole Wizard block of a file
/// before [`HOLE_INPUT_WORD_VERSION`] whose inputs written in place end at the
/// reader: the flag, `0` (built) or `1` (suppressed), opens the eight bytes,
/// the other six bytes are zero, and the fixed bytes and the +55 string
/// follow.
fn hole_flag_without_input_word(reader: &Reader<'_>, class: &str, count: u16) -> Option<usize> {
    const ZEROS_AT: usize = block_head::ZERO_14 - block_head::SUPPRESSED;
    if class != "moHoleWzd_c" || count == 0 || ver_or(reader, u32::MAX) >= HOLE_INPUT_WORD_VERSION {
        return None;
    }
    let at = reader.p;
    let zeros = HOLE_INPUTS_END_TO_STRING
        .checked_sub(fixed(class))?
        .checked_sub(ZEROS_AT)?;
    if !reader.pu16(at).is_ok_and(|flag| flag <= 1) || !at_zeros(reader, at, ZEROS_AT, zeros) {
        return None;
    }
    tailat(reader, at.checked_add(HOLE_INPUTS_END_TO_STRING)?).map(|_| at)
}

/// The block tail length of a cosmetic thread whose tail, ending at `kind` with `end` bytes, is
/// followed by u16 `0` and the thread's first `moCompEdge_c` edge: the tail and the u16.
fn thread_frame_lead(
    reader: &Reader<'_>,
    class: &str,
    kind: usize,
    end: usize,
) -> Res<Option<usize>> {
    let Some(tail) = kind.checked_add(end) else {
        return Ok(None);
    };
    let Some(edge_at) = tail.checked_add(THREAD_FRAME_LEAD) else {
        return Ok(None);
    };
    Ok((COSMETIC_THREADS.contains(&class)
        && reader.zeros(tail, THREAD_FRAME_LEAD)
        && isclass(reader, edge_at, &["moCompEdge_c"])?)
    .then(|| end.checked_add(THREAD_FRAME_LEAD))
    .flatten())
}

/// Whether the block ends the stream with eight zero bytes, references to
/// its children and u32 `0`; consumes them when it does.
fn closing_references(reader: &mut Reader<'_>) -> bool {
    if !reader.zeros(reader.p, 8) {
        return false;
    }
    let Some(start) = reader.p.checked_add(8) else {
        return false;
    };
    let mut at = start;
    while reader.back_ref_at(at).is_some() {
        at = reader.tag_end(at);
    }
    if at == start || at.checked_add(4) != Some(reader.len()) || !reader.zeros(at, 4) {
        return false;
    }
    reader.p = reader.len();
    true
}

fn ownb(c: &str) -> Option<&'static [u8]> {
    match c {
        "moHistoryFolder_c" => Some(&[0, 0]),
        "moSelectionSetFolder_c" => Some(&[0, 0, 1, 0, 0, 0]),
        "moLiveSectionFolder_c" => Some(&[1, 0, 0, 0]),
        _ => None,
    }
}

pub(crate) fn ownnext(r: &Reader<'_>, c: &str) -> bool {
    ownb(c).is_some_and(|o| r.eq(r.p, o) && at_obj(r, r.p, o.len()))
}

pub(crate) fn feature(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let mut n = named(r)?;
    let et = n.get("name").as_str().is_some_and(end_tag_name);
    r.st.part.message_at = None;
    r.st.part.block_flag = None;
    let kids = block(r, c, et)?;
    r.note_children(&kids);
    n.set("kids", kids);
    if let (Some(at), Some(oid)) = (
        r.st.part.block_flag.take(),
        n.get("oid")
            .as_int()
            .and_then(|oid| u32::try_from(oid).ok()),
    ) {
        r.block_flags.push((oid, at));
    }
    if let Some(at) = r.st.part.message_at.take() {
        let resume = r.p;
        r.p = at;
        let message = r.cstring()?;
        r.p = resume;
        n.set("message", V::Str(message));
    }
    if et && backlink(r, r.p) {
        return Ok(n);
    }
    if new(r) && c.ends_with("Folder_c") && !objat(r, r.p) && !ownnext(r, c) {
        if r.eq(r.p, &[1, 0, 0, 0]) && at_obj(r, r.p, 4) && c == "moFavoriteFolder_c" {
        } else if r.u32()? != 0 {
            return Err(bad(format!("{c}: folder u32 0")));
        }
    }
    Ok(n)
}

fn end_tag_name(name: &str) -> bool {
    name.trim_end_matches(|c: char| c.is_ascii_digit())
        .ends_with("___EndTag___")
}

const ENDTAG: &[u8] = &[
    b'_', 0, b'_', 0, b'_', 0, b'E', 0, b'n', 0, b'd', 0, b'T', 0, b'a', 0, b'g', 0, b'_', 0, b'_',
    0, b'_', 0,
];

/// The bytes of the class name of the object at `at`: the name in its class declaration, or the class that its tag
/// names.
pub(crate) fn class_bytes_at<'r>(r: &'r Reader<'_>, at: usize) -> Res<Option<&'r [u8]>> {
    Ok(if r.pu16(at)? == u16::MAX {
        declaration_at(r.b, at).map(|found| found.name.as_bytes())
    } else {
        r.tagged_class_at(at).map(|class| class.as_bytes())
    })
}

/// Whether the name of the class of the object at `at` ends with one of `endings`.
pub(crate) fn class_ends_with(r: &Reader<'_>, at: usize, endings: &[&str]) -> bool {
    matches!(class_bytes_at(r, at), Ok(Some(class))
        if endings.iter().any(|ending| class.ends_with(ending.as_bytes())))
}

pub(crate) fn class_name_at(r: &Reader<'_>, at: usize) -> Res<Option<String>> {
    let class = class_bytes_at(r, at)?;
    Ok(class.map(|class| class.iter().map(|&byte| char::from(byte)).collect()))
}

pub(crate) fn endtag_next(r: &Reader<'_>) -> Res<bool> {
    let Some(c) = class_name_at(r, r.p)? else {
        return Ok(false);
    };
    let window = r.slice(r.p, 120);
    Ok(c.ends_with("FtrFolder_c") && window.windows(ENDTAG.len()).any(|x| x == ENDTAG))
}

/// The zero bytes after u16 `1` in the short form of a feature body head.
const BODY_HEAD_SHORT_ZEROS: usize = 8;

pub(crate) fn bodyhead(reader: &mut Reader<'_>, class: &str) -> Res<V> {
    // Four further zero bytes, then a head with u16 `1`, one entry and no mask word.
    let shifted = reader.zeros(reader.p, 10) && at_eq(reader, reader.p, 10, &[1, 0, 0, 0, 1, 0]);
    if shifted {
        reader.skip(4);
    }
    reader.expect_zeros(6, &format!("{class} head"))?;
    let head_ = reader.u16()?;
    reader.expect_bytes(&[0, 0], "")?;
    let count_ = reader.u16()?;
    let inputs = if class == "moBaseBody_c" {
        let mut inputs =
            reader.list_storage(u32::from(count_), 2, "read SLDPRT archive object list")?;
        for input in &mut inputs {
            *input = V::from(reader.ptr(None)?);
        }
        Some(inputs)
    } else {
        for _ in 0..count_ {
            reader.ptr(None)?;
        }
        None
    };
    let flag = reader.u32()?;
    if flag != 0 && flag != 1 {
        return Err(bad(format!("{class} head f")));
    }
    if flag != 0 {
        skip_counted_ptrs(reader, u16::MAX, "geometry count")?;
    }
    if head_ != 0 {
        reader.expect_bytes(&[0, 0], "")?;
    }
    let mask = if shifted { 0 } else { reader.u32()? };
    let mut big_m = reader.list_storage(mask, 4, "read SLDPRT archive u32 list")?;
    for value in &mut big_m {
        *value = V::from(reader.u32()?);
    }
    let made = big_m
        .iter()
        .filter_map(|id| u32::try_from(id.as_int()?).ok());
    let made = made.collect::<Vec<_>>();
    if let Some(&(_, at)) = reader.open.last().filter(|_| !made.is_empty()) {
        reader.made_bodies.push((at, made));
    }
    let kind = reader.u32()?;
    let groups = reader.u32()?;
    if !matches!(kind, 0 | 2 | 3) || !matches!(groups, 0 | 1) {
        return Err(bad(format!("{class} head t={kind} g={groups}")));
    }
    if groups != 0 {
        let bodies = bodies_with_selectors(reader)?;
        let mut head = V::map([
            ("h", V::from(head_)),
            ("n", V::from(count_)),
            ("f", V::from(flag)),
            ("m", V::from(mask)),
            ("t", V::from(kind)),
            ("g", V::from(groups)),
            ("bodies", V::from(bodies)),
        ]);
        if let Some(inputs) = inputs {
            head.set("N", V::from(inputs));
            head.set("M", V::from(big_m));
        }
        return Ok(head);
    }
    let entry = reader.u32()?;
    let x_value = reader.u16()?;
    let mut padding = V::None;
    if x_value == 0 {
        reader.expect_bytes(&[1, 0], "")?;
        let (count, short) = if reader.compact_base_body && class == "moBaseBody_c" {
            use crate::layout::feature_body_head_compact_end as end;
            (end::LAST_ONE - end::DATA, false)
        } else if reader
            .p
            .checked_add(18)
            .is_none_or(|at| !reader.eq(at, &[1, 0, 0, 0]))
            && reader.zeros(reader.p, 14)
            && at_eq(reader, reader.p, 14, &[1, 0, 0, 0])
        {
            (14, false)
        } else if loft::body_list_head_at(reader, reader.p) {
            // Ten zero bytes and u32 `1`, then u32 `1` and the bodies.
            (loft::BODY_LIST_HEAD_ZEROS, false)
        } else if reader
            .p
            .checked_add(18)
            .is_none_or(|at| !reader.eq(at, &[1, 0, 0, 0]))
            && reader.zeros(reader.p, BODY_HEAD_SHORT_ZEROS + 18)
        {
            // The short form: zero bytes and no u32 `1`.
            (BODY_HEAD_SHORT_ZEROS, true)
        } else {
            (18, false)
        };
        if class == "moBaseBody_c" {
            padding = V::Bytes(reader.read_bytes(count)?);
        } else {
            reader.skip(count);
        }
        if !short {
            reader.expect_bytes(&[1, 0, 0, 0], "")?;
        }
        if count == loft::BODY_LIST_HEAD_ZEROS && reader.eq(reader.p, &[1, 0, 0, 0]) {
            padding = loft::head_bodies(reader)?;
        }
    }
    let mut head = V::map([
        ("h", V::from(head_)),
        ("n", V::from(count_)),
        ("f", V::from(flag)),
        ("m", V::from(mask)),
        ("t", V::from(kind)),
        ("g", V::from(groups)),
        ("e", V::from(entry)),
        ("x", V::from(x_value)),
        ("M", V::List(big_m)),
    ]);
    if let Some(inputs) = inputs {
        head.set("N", V::from(inputs));
        head.set("XData", padding);
    }
    Ok(head)
}

/// Whether the u32 at `p` is a version of the data that a record holds.
pub(crate) fn isver(r: &Reader<'_>, p: usize) -> bool {
    r.pu32(p).is_ok_and(is_version)
}

/// Whether `word` is a version of the data that a record holds. A record in a
/// file of any `swVersion` can hold data of an earlier version.
pub(crate) fn is_version(word: u32) -> bool {
    VERSIONS.contains(&word) && word.is_multiple_of(100)
}

/// The end of a `moContourChooser_c` list: two zero bytes, or none when an
/// object follows at once (parts of `swVersion` 10000; EV-49).
pub(crate) fn chooser_end(r: &mut Reader<'_>, what: &str) -> Res<()> {
    if r.zeros(r.p, 2) || !objat(r, r.p) {
        r.expect_zeros(2, what)?;
    }
    Ok(())
}

pub(crate) const VERSION_MIN: u32 = 3000;
const VERSIONS: std::ops::RangeInclusive<u32> = VERSION_MIN..=40000;

pub(crate) fn objat(r: &Reader<'_>, q: usize) -> bool {
    if q.checked_add(2).is_none_or(|end| end > r.len()) {
        return false;
    }
    let Ok(w) = r.pu16(q) else {
        return false;
    };
    let declared = |found: Declaration<'_>| found.schema <= 1 && found.is_distinct();
    (w == 0xffff && declaration_at(r.b, q).is_some_and(declared)) || r.tagged_class_at(q).is_some()
}

/// Finds the first offset in `from..from + reach` matching `pred` with no `0xff` byte
/// in the skipped span.
pub(crate) fn next_without_ff(
    r: &Reader<'_>,
    from: usize,
    reach: usize,
    pred: impl Fn(&Reader<'_>, usize) -> bool,
) -> Option<usize> {
    (from..from.checked_add(reach)?)
        .find(|&q| pred(r, q))
        .filter(|&q| {
            q.checked_sub(from)
                .is_some_and(|len| !r.slice(from, len).contains(&0xff))
        })
}

/// Where the next object stands behind at most `most` zero bytes at `at`.
pub(crate) fn object_after_zeros(r: &Reader<'_>, at: usize, most: usize) -> Option<usize> {
    (at..=at.checked_add(r.zero_run(at, most))?).find(|&q| objat(r, q))
}

const CONE_REFERENCE_VALUES: usize = 12;

pub(crate) fn refgeo(r: &mut Reader<'_>, kind: &str) -> Res<()> {
    if objat(r, r.p) {
        // The reference's in-context form already holds its geometry: the next object follows.
        return Ok(());
    }
    refblock(r)?;
    if kind == "moCylinderRef_w" {
        for _ in 0..11 {
            r.f64()?;
        }
        r.expect_bytes(&[0, 0], "cylinder u16 0")?;
    } else if kind == "moConeRef_w" {
        for _ in 0..CONE_REFERENCE_VALUES {
            r.f64()?;
        }
        r.expect_bytes(&[0, 0], "cone u16 0")?;
    } else if kind == "moSurfaceRef_w" {
        for _ in 0..4 {
            r.f64()?;
        }
        r.u32()?;
        for _ in 0..9 {
            r.f64()?;
        }
    } else {
        return Err(bad(format!("thread reference {kind}")));
    }
    Ok(())
}

pub(crate) fn is76(r: &Reader<'_>, q: usize) -> bool {
    let t = r.slice(q, 76);
    t.len() == 76
        && t[0] == 0
        && t[4..8] == [0x00, 0x01, 0x00, 0x00]
        && (t[64..68] == [1, 0, 0, 0] || t[64..68] == [0, 0, 0, 0])
        && t[68..76] == [0; 8]
}

pub(crate) fn isclass(reader: &Reader<'_>, at: usize, names: &[&str]) -> Res<bool> {
    if at.checked_add(2).is_none_or(|end| end > reader.len()) {
        return Ok(false);
    }
    Ok(class_bytes_at(reader, at)?
        .is_some_and(|class| names.iter().any(|name| name.as_bytes() == class)))
}

pub(crate) fn ftrlink(r: &mut Reader<'_>, c: &str) -> Res<V> {
    r.ptr(None)?;
    if contour_group_at(r, r.p) == Some(0) && at_zeros(r, r.p, 4, 8) {
        // A group identifier and eight zero bytes end the link.
        r.skip(12);
        return Ok(V::List(Vec::new()));
    }
    if r.eq(r.p, &[0, 0])
        && r.p
            .checked_add(2)
            .is_some_and(|at| contour_group_at(r, at) == Some(0))
        && at_zeros(r, r.p, 6, 8)
    {
        // u16 `0`, the group identifier and eight zero bytes end the link.
        r.skip(14);
        return Ok(V::List(Vec::new()));
    }
    if objat(r, r.p) {
        return Ok(V::List(Vec::new()));
    }
    if r.zeros(r.p, 8) {
        r.skip(8);
    } else {
        r.expect_zeros(4, &format!("{c} 4 zero"))?;
    }
    let mut run = Vec::new();
    loop {
        let v = r.pu32(r.p)?;
        if v <= 2 && run.len() < 16 {
            run.push(V::from(v));
            r.skip(4);
        } else {
            break;
        }
    }
    r.ptr(None)?;
    Ok(V::List(run))
}

pub(crate) const GROUP_ID_BASE: u32 = 100_000;
const CONTOUR_GROUP_LIMIT: u32 = 4096;

/// The *k* of the contour group identifier at `at`, u32 `100000` + *k*. The
/// same word before a group block counts its groups.
pub(crate) fn contour_group_at(r: &Reader<'_>, at: usize) -> Option<u32> {
    r.pu32(at)
        .ok()?
        .checked_sub(GROUP_ID_BASE)
        .filter(|&k| k <= CONTOUR_GROUP_LIMIT)
}

const PER_BODY_CHOOSERS: &[&str] = &[
    "moPerBodyChooserData_c",
    "moPerBodyChooserDataWithFileName_c",
];

pub(crate) fn units(r: &mut Reader<'_>) -> Res<()> {
    super::with_flag(
        r,
        |st| st.core.skbox,
        |st, v| st.core.skbox = v,
        false,
        units_body,
    )
}

fn units_body(r: &mut Reader<'_>) -> Res<()> {
    r.u16()?;
    loop {
        let chooser = r.ptr(Some(PER_BODY_CHOOSERS))?;
        if chooser.is_ref()
            && r.pu16(r.p)? == 1
            && r.p
                .checked_add(2)
                .is_some_and(|at| r.pu32(at).ok() == Some(1))
        {
            // A unit that refers to an earlier chooser: u16 `1`, u32 `1` and
            // the reference again.
            r.skip(6);
            r.ptr(None)?;
            break;
        }
        if !chooser.is_obj() {
            return Err(bad("per-body chooser: no object"));
        }
        let bb = r.obj(Some(&["moBBoxCenterData_c"]))?;
        if bb.value().is_none_or(|v| !v.get("more").truthy()) {
            break;
        }
    }
    Ok(())
}

const GEO_TAIL_WORD_LOW: u8 = 0xf0;

/// Whether the eleven bytes after a face geometry trailer's kind byte are three zero bytes, an
/// i32 from `-16` to `-1` and u32 `0`.
fn geo_tail_words(words: &[u8]) -> bool {
    words.len() == 11
        && words[..3] == [0, 0, 0]
        && words[3] >= GEO_TAIL_WORD_LOW
        && words[4..7] == [0xff, 0xff, 0xff]
        && words[7..] == [0, 0, 0, 0]
}

fn geo_end(r: &Reader<'_>, start: usize, end: usize) -> Option<(usize, usize)> {
    let end = end.min(r.len());
    let head = [0, 0, 0, 0, 0, 0, 0xf0, 0x3f];
    let tail = |at: usize| {
        let Some(&kind) = r.b.get(at) else {
            return false;
        };
        let Some(tail_start) = at.checked_add(1) else {
            return false;
        };
        let Some(tail_end) = at.checked_add(12) else {
            return false;
        };
        tail_end <= end && matches!(kind, 2..=4) && geo_tail_words(&r.b[tail_start..tail_end])
    };
    for s in start..end {
        let Some(s8) = s.checked_add(8) else {
            break;
        };
        if s8 > end || r.b[s..s8] != head {
            continue;
        }
        // `(?:\x00|\x00\x00\x00)`: one zero byte first, then three.
        if let Some(s9) = s.checked_add(9) {
            if s9 <= end && r.b[s8] == 0 && tail(s9) {
                return Some((s, s9.checked_add(12)?));
            }
        }
        if let Some(s11) = s.checked_add(11) {
            if s11 <= end && r.b[s8..s11] == [0, 0, 0] && tail(s11) {
                return Some((s, s11.checked_add(12)?));
            }
        }
    }
    None
}

const GEO_CHOOSER_OBJECTS: u16 = 64;

pub(crate) fn geo_frame(r: &mut Reader<'_>, limit: usize) -> Res<()> {
    let reach = add_or(r.p, limit, "face geometry limit overflow")?;
    let Some((m_start, m_end)) = geo_end(r, r.p, reach) else {
        return Err(bad("face geometry: no trailer"));
    };
    if r.find(&[0xff, 0xff, 0x01, 0x00], r.p, m_start).is_some() {
        return Err(bad("face geometry: object inside the run"));
    }
    r.p = m_end;
    r.u32()?;
    if at_class_ok(r, r.p, 2, &["moContourChooser_c"]) {
        r.u16()?;
        r.ptr(None)?;
        if objat(r, r.p) && !r.eq(r.p, &[0, 0]) {
            return Ok(());
        }
        if r.pu16(r.p)? > GEO_CHOOSER_OBJECTS && at_zeros(r, r.p, 2, 2) {
            // A u32 identifier in place of the object count and u16 `0`.
            r.u32()?;
            return Ok(());
        }
        skip_counted_ptrs(r, u16::MAX, "geometry chooser count")?;
        chooser_end(r, "geometry chooser zero")?;
        return Ok(());
    }
    let w = r.pu16(add_or(r.p, 2, "geo frame offset")?)?;
    if r.pu16(r.p)? != 0 && tagword(w) {
        for _ in 0..2 {
            skip_counted_ptrs(r, u16::MAX, "geometry trailer count")?;
        }
        r.expect_bytes(&[0, 0], "geometry trailer 2 zero")?;
    } else {
        r.u32()?;
        let w = r.pu16(add_or(r.p, 2, "geo frame offset")?)?;
        if r.pu16(r.p)? != 0 && tagword(w) {
            for _ in 0..2 {
                skip_counted_ptrs(r, u16::MAX, "geometry trailer count")?;
            }
            if !objat(r, r.p) {
                r.expect_bytes(&[0, 0, 0, 0], "geometry trailer 4 zero")?;
            }
        } else {
            let zz = [8_usize, 4].into_iter().find(|&z| {
                r.zeros(r.p, z)
                    && r.p
                        .checked_add(z)
                        .is_some_and(|at| at == r.len() || objat(r, at))
            });
            let rest = r
                .len()
                .checked_sub(r.p)
                .ok_or_else(|| bad("geometry trailer rest"))?;
            if let Some(zz) = zz {
                r.skip(zz);
            } else if rest < 6 && r.zeros(r.p, rest) {
                r.p = r.len();
            } else {
                r.expect_zeros(6, "geometry trailer 6 zero")?;
            }
        }
    }
    Ok(())
}

/// `BOX`: f64 -1, 1, 1, -1.
const BOX: [u8; 32] = {
    let mut out = [0; 32];
    let values = [
        (-1.0_f64).to_le_bytes(),
        1.0_f64.to_le_bytes(),
        1.0_f64.to_le_bytes(),
        (-1.0_f64).to_le_bytes(),
    ];
    let mut i = 0;
    while i < 4 {
        let mut j = 0;
        while j < 8 {
            out[i * 8 + j] = values[i][j];
            j += 1;
        }
        i += 1;
    }
    out
};

/// `oldgeo`: reads the face-plane form whose i32 -12345 pair a box follows within 100
/// bytes, or nothing.
pub(crate) fn oldgeo(reader: &mut Reader<'_>) {
    let Some(at) = reader.p.checked_add(12) else {
        return;
    };
    let Some(reach) = at.checked_add(40) else {
        return;
    };
    let Some(stop) = reader.find(&M12345[..8], at, reach) else {
        return;
    };
    let Some(found_reach) = stop.checked_add(100) else {
        return;
    };
    let Some(found) = reader.find(&BOX, stop, found_reach) else {
        return;
    };
    let Some(start) = stop.checked_add(8) else {
        return;
    };
    let between = if found > start {
        found
            .checked_sub(start)
            .map_or(&[][..], |len| reader.slice(start, len))
    } else {
        &[]
    };
    let mut zeros = 0_usize;
    for &byte in between {
        if byte == 0 {
            if let Some(next) = zeros.checked_add(1_usize) {
                zeros = next;
            } else {
                debug_assert!(false, "zero byte counter overflow");
            }
        }
    }
    if between
        .len()
        .checked_sub(12)
        .is_some_and(|min_zeros| zeros < min_zeros)
    {
        return;
    }
    let Some(frame_at) = found.checked_add(32 + 48) else {
        return;
    };
    let Some(pos) = frame_end(reader, frame_at) else {
        return;
    };
    let zeros_ = reader.zero_run(pos, 64);
    let Some(end) = pos.checked_add(zeros_) else {
        return;
    };
    if !objat(reader, end) && !reader.eq(end, &[0, 0]) {
        return;
    }
    reader.p = end;
}

pub(crate) fn geo_end_found(r: &Reader<'_>, start: usize, end: usize) -> bool {
    geo_end(r, start, end).is_some()
}

fn item1(r: &Reader<'_>, p: &Ptr) -> Res<V> {
    match p {
        Ptr::Obj { class, .. } => Ok(V::from(&**class)),
        Ptr::Ref { index, .. } => Ok(V::from(*index)),
        Ptr::Null => Err(Stop::End(r.p)),
    }
}

/// The end of a grouped-components end-tag folder after its back-reference: eight zero bytes,
/// u32 `1`, the group name, u32 `1`, u32 `0`, u32 `1`, the name again as `CString` values, and an
/// object pointer.
fn grouped_components_tail(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(8, "grouped components zero bytes")?;
    let first = r.u32()?;
    let name = r.cstring()?;
    let words = (0..3)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    let again = r.cstring()?;
    let member = r.ptr(None)?;
    Ok(V::map([
        ("first", V::from(first)),
        ("name", V::from(name)),
        ("words", V::List(words)),
        ("again", V::from(again)),
        ("member", V::from(member)),
    ]))
}

pub(crate) fn nonefolder(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let mut n = feature(r, c)?;
    if n.get("name").as_str().is_some_and(end_tag_name) {
        let open = r.ptr(None)?;
        n.set("open", V::from(open));
        if c == "moGroupedComponentsFolder_c" {
            n.set("group", grouped_components_tail(r)?);
        }
        return Ok(n);
    }
    if c == "moDetailFolder_c" {
        if let Some((author, kids)) = detail_folder::author_record(r, c)? {
            n.set("author", author);
            n.set("author_kids", kids);
        }
    }
    let z0 = r.zero_run(r.p, DETAIL_FOLDER_ZEROS);
    if c == "moDetailFolder_c"
        && z0 >= 24
        && r.p
            .checked_add(z0)
            .is_some_and(|at| r.byte(at).ok() == Some(1))
        && !objat(r, r.p)
    {
        r.skip(z0);
        frame(r, "detail folder view")?;
        let mut z = r.zero_run(r.p, 200);
        if z >= BLOCK_ZERO_RUN
            && r.p
                .checked_add(z)
                .and_then(|p| p.checked_add(BLOCK_FIXED))
                .is_some_and(|at| tailat(r, at).is_some())
        {
            // The holding block's zero run, fixed bytes and tail string follow the zero bytes.
            z = z
                .checked_sub(BLOCK_ZERO_RUN)
                .ok_or_else(|| bad("detail folder view zero run"))?;
        } else if r.p.checked_add(z).is_none_or(|at| !objat(r, at)) {
            return Err(bad(format!(
                "detail folder view end after {z} zero bytes from +{}",
                r.p
            )));
        }
        r.skip(z);
    }
    if endtag_next(r)? {
        ftrlink(r, c)?;
    }
    if c == "moDetailFolder_c"
        && r.pu16(r.p)
            .is_ok_and(|k| (1..=DETAIL_FOLDER_ITEMS).contains(&k))
        && at_class_ok(r, r.p, 2, &["moDisplayWeld_c"])
    {
        // A little-endian u16 count and that many weld displays.
        let k = r.u16()?;
        let items = ptrs(r, usize::from(k))?;
        n.set("items", V::from(items));
    }
    Ok(n)
}

const DETAIL_FOLDER_ITEMS: u16 = 256;

pub(crate) fn zero12(r: &mut Reader<'_>, _c: Option<&str>) -> Res<V> {
    let n = feature(r, "moSurfaceBodyFolder_c")?;
    folder_zero_block(r)?;
    Ok(n)
}

/// `moWeldmentFeature_c`: the feature, then u32 `0` and u32 `1`, and the next object
/// or the stream end.
pub(crate) fn weldment(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moWeldmentFeature_c")?;
    let at = r.p;
    let end = add_or(at, weldment_own::LEN, "weldment feature offset")?;
    if !(at_eq(
        r,
        at,
        weldment_own::ZERO,
        &weldment_own::ZERO_VALUE.to_le_bytes(),
    ) && at_eq(
        r,
        at,
        weldment_own::ONE,
        &weldment_own::ONE_VALUE.to_le_bytes(),
    ) && (end == r.len() || objat(r, end)))
    {
        return Err(bad("weldment feature: u32 0, u32 1 and the next object"));
    }
    r.p = end;
    Ok(n)
}

pub(crate) fn solidfolder(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moSolidBodyFolder_c")?;
    if let Some(word) = cut_list_sort_head(r) {
        r.skip(sort_head::LEN);
        r.ptr(None)?;
        n.set("sort_word", V::from(word));
        return Ok(n);
    }
    folder_zero_block(r)?;
    let w = r.pu16(r.p)?;
    if w != 0 && !tagword(w) {
        r.u16()?;
    }
    Ok(n)
}

/// The word of the cut-list sort head at the reader's position, when the head and its
/// `moCutListSortOptions_c` stand there.
fn cut_list_sort_head(r: &Reader<'_>) -> Option<u32> {
    let word = r
        .pu32(r.p.checked_add(sort_head::WORD)?)
        .ok()
        .filter(|word| *word <= 1)?;
    let sort = r.p.checked_add(sort_head::LEN)?;
    (r.eq(r.p.checked_add(sort_head::ZEROS)?, &sort_head::ZEROS_VALUE)
        && matches!(isclass(r, sort, &["moCutListSortOptions_c"]), Ok(true)))
    .then_some(word)
}

pub(crate) fn inkfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moInkMarkupFolder_c")?;
    let w = r.pu16(r.p)?;
    if w != 0 && !tagword(w) {
        r.u16()?;
    }
    Ok(n)
}

/// `moMaterialFolder_c`: the folder, a Unicode `CString` and a u32, or
/// nothing when the next object starts at once.
pub(crate) fn matfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moMaterialFolder_c")?;
    if objat(r, r.p) {
        return Ok(n);
    }
    r.cstring()?;
    r.u32()?;
    Ok(n)
}

pub(crate) fn detailcabinet(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moDetailCabinet_c")?;
    cabinettail(r, n)
}

const CABINET_ITEMS: u16 = 4096;

/// `cabinettail`: the detail cabinet's own fields after its block: a
/// little-endian u16 count and that many u16 item identifiers, two f64 and
/// zero bytes.
fn cabinettail(r: &mut Reader<'_>, mut n: V) -> Res<V> {
    let k = r.u16()?;
    if k > CABINET_ITEMS {
        return Err(bad("detail cabinet u16"));
    }
    let mut items = Vec::new();
    for _ in 0..k {
        items.push(r.u16()?);
    }
    let option = if k == 1 { items.first().copied() } else { None };
    n.set("items", V::List(items.into_iter().map(V::from).collect()));
    let values = [r.f64()?, r.f64()?];
    let first = if ver_or(r, 99999) < 12000 { 6 } else { 10 };
    for z in [first, 2] {
        if r.zeros(r.p, z) && (z != 2 || at_obj(r, r.p, 2)) {
            r.skip(z);
            return Ok(n);
        }
    }
    if at_eq(r, r.p, cabinet_link::ZEROS, &cabinet_link::ZEROS_VALUE)
        && at_pu16_ok(r, r.p, cabinet_link::WORD, |word| {
            word != 0 && !tagword(word)
        })
        && at_obj(r, r.p, cabinet_link::LEN)
    {
        let word_at = add_or(r.p, cabinet_link::WORD, "detail cabinet word offset")?;
        let word = r.pu16(word_at)?;
        if ver_or(r, 10000) >= NAMED_STRING_VERSION {
            r.cabinet_tails.push(super::super::reader::CabinetTail {
                name: n.get("name").as_str().map(str::to_owned),
                selector: k,
                option,
                values,
                word,
            });
        }
        n.set("word", V::from(word));
        r.skip(cabinet_link::LEN);
        return Ok(n);
    }
    if r.pu16(r.p).is_ok_and(|word| word != 0 && !tagword(word)) && at_obj(r, r.p, 2) {
        let word = r.u16()?;
        r.cabinet_tails.push(super::super::reader::CabinetTail {
            name: n.get("name").as_str().map(str::to_owned),
            selector: k,
            option,
            values,
            word,
        });
        r.layout_assumptions
            .push("detail cabinet: assume link word directly after two f64".into());
        n.set("word", V::from(word));
        return Ok(n);
    }
    Err(bad(format!("detail cabinet zero bytes at +{}", r.p)))
}

const LINE_REFERENCE_VALUES: usize = 7;

/// The bytes after a unit component's flag word before its sixteen `ff` bytes.
const UNIT_COMPONENT_LEAD: usize = 39;

pub(crate) const PART_ROOT: u16 = 2;

pub(crate) fn unitcomponent(r: &mut Reader<'_>) -> Res<V> {
    if r.st.part.header {
        r.st.part.header = false;
        return super::config::part_component(r);
    }
    let root = r.st.part.root;
    let lead = match r.u16()? {
        PART_ROOT => UNIT_COMPONENT_LEAD,
        // In an embedded part, the reference to that part's root object.
        word if root == Some(u32::from(word)) => UNIT_COMPONENT_LEAD,
        // The longer forms write two more bytes before their `ff` run.
        4 | 6 => UNIT_COMPONENT_LEAD + 2,
        _ => return Err(bad("unit component u16 2")),
    };
    let flags = r.u16()?;
    r.skip(lead);
    if ver_or(r, 99999) < 11000 {
        // Before 11000: no 16 ff bytes .
        return Ok(V::from(flags));
    }
    if r.st.mate
        && r.eq(r.p, &[0xff; 8])
        && at_eq(r, r.p, 16, &[0, 0, 0, 0, 1, 0, 0, 0, 0xff, 0xfe, 0xff])
    {
        r.skip(24);
        let instance = r.cstring()?;
        r.expect_bytes(&[0, 0, 0, 0, 1, 0, 0, 0], "unit component placement 0 1")?;
        let placement = super::ctx::placement(r)?;
        let entity = super::ctx::faceted_tail(r)?;
        return Ok(V::map([
            ("flags", V::from(flags)),
            ("instance", V::from(instance)),
            ("placement", placement),
            ("entity", entity),
        ]));
    }
    if !r.eq(r.p, &[0xff; 16])
        && ((r.st.mate
            && (at_eq(r, r.p, 12, &[0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0])
                || (at_eq(r, r.p, 16, &[1, 0, 0, 0]) && at_obj(r, r.p, 20))))
            || (at_eq(r, r.p, 12, &[0xff, 0xff, 0xff, 0xff, 1, 0, 0, 0]) && at_obj(r, r.p, 20)))
    {
        let component = r.u32()?;
        let entity = r.u32()?;
        r.u32()?;
        r.skip(8);
        return Ok(V::map([
            ("flags", V::from(flags)),
            ("component", V::from(component)),
            ("entity", V::from(entity)),
        ]));
    }
    r.expect_bytes(&[0xff; 16], "unit component ff")?;
    let v = ver_or(r, 99999);
    r.skip(if v < 12000 {
        8
    } else if v < 13000 {
        16
    } else {
        20
    });
    if isver(r, r.p) {
        r.skip(4);
    }
    Ok(V::from(flags))
}

pub(crate) fn compfeature(r: &mut Reader<'_>) -> Res<V> {
    let c = r.ptr(Some(UCS))?;
    if c.is_null() {
        return Err(bad("component null"));
    }
    let fid = r.u32()?;
    let ts = r.u32()?;
    Ok(V::map([("fid", V::from(fid)), ("ts", V::from(ts))]))
}

pub(crate) fn compface(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    if let Some(entity) = super::ctx::context_entity(r, &component) {
        return Ok(V::from(entity));
    }
    r.u8()?;
    if r.eq(r.p, &STRING_MARKER) {
        r.cstring()?;
    }
    Ok(V::from(r.ptr(None)?))
}

pub(crate) fn compedge(r: &mut Reader<'_>) -> Res<V> {
    let me = r.last_class();
    let component = r.obj(Some(UCS))?;
    if let Some(entity) = super::ctx::context_entity(r, &component)
        .filter(|_| matches!(me.as_deref(), Some("moCompEdge_c" | "moCompVertex_c")))
    {
        return Ok(V::from(entity));
    }
    r.u8()?;
    if r.eq(r.p, &STRING_MARKER) {
        r.cstring()?;
    }
    let e = r.ptr(None)?;
    if matches!(
        me.as_deref(),
        Some("moCompSilhEdge_c" | "moCompSilhVertex_c")
    ) {
        while isclass(r, r.p, &["moFaceRef_c"])? {
            r.ptr(None)?;
        }
    }
    let w = if r.p.checked_add(64).is_some_and(|end| end <= r.len()) {
        let w_at = add_or(r.p, 62, "comp edge word offset")?;
        r.pu16(w_at)?
    } else {
        0
    };
    if r.zeros(r.p, 62) && tagword(w) {
        r.skip(62);
    }
    if me.as_deref() == Some("moCompLoop_c")
        && r.eq(r.p, &LOOP_TAIL)
        && at_obj(r, r.p, LOOP_TAIL.len())
    {
        r.skip(LOOP_TAIL.len());
    }
    Ok(V::from(e))
}

/// The u32 `1` and u32 `0` a loop component can write after its reference.
const LOOP_TAIL: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];

const MULTI_EDGE_EDGES: u32 = 4096;

/// `moCompMultiEdge_c`: a `moUnitComponent_c`, a little-endian u32 count
/// and that many edge components.
pub(crate) fn compmultiedge(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    let n = r.u32()?;
    if n > MULTI_EDGE_EDGES {
        return Err(bad("multiple-edge count"));
    }
    let edges = (0..n).map(|_| r.ptr(None)).collect::<Res<Vec<_>>>()?;
    Ok(V::from(edges))
}

/// `moHistoryFeatItemData_c` and `moHistoryCompItemData_c`, which write the
/// same fields: the pointer is to a `moCompFeature_c` or to a
/// `moChainComponent_c`. Files below [`NAMED_STRING_VERSION`] can omit the string.
pub(crate) fn histitem(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&[0, 0], "")?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    r.u32()?;
    if !before_named_string(r) || r.eq(r.p, &STRING_MARKER) {
        r.cstring()?;
    }
    Ok(V::from(r.ptr(None)?))
}

pub(crate) fn mate(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class().map_or_else(String::new, |c| c.to_string());
    super::with_flag(
        r,
        |st| st.mate,
        |st, v| st.mate = v,
        true,
        |r| mate_body(r, &c),
    )
}

fn mate_body(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let mut n = feature(r, c)?;
    if c == "moMateInPlace"
        && (0..=super::ctx::IN_PLACE_HEAD).any(|z| r.zeros(r.p, z) && at_obj(r, r.p, z))
    {
        return super::ctx::in_place_mate(r, n);
    }
    if !mate_head_at(r, r.p) {
        if let Some(back) = [4_usize, 2]
            .into_iter()
            .filter_map(|back| r.p.checked_sub(back))
            .find(|&at| mate_head_at(r, at))
        {
            r.p = back;
        }
    }
    let legacy_gap = (!mate_head_at(r, r.p))
        .then(|| legacy_mate_head(r, r.p))
        .flatten();
    let mut head = Vec::new();
    for _ in 0..if legacy_gap.is_some() { 2 } else { 4 } {
        let word_at = r.p;
        let word = r.u32()?;
        if word > 1 {
            return Err(bad(format!(
                "mate head word {word:#x} of {c} at +{word_at}"
            )));
        }
        head.push(V::from(word));
    }
    let flags = r.slice(r.p, 5).to_vec();
    r.skip(
        5_usize
            .checked_add(legacy_gap.unwrap_or(0))
            .ok_or_else(|| bad("mate legacy gap overflow"))?,
    );
    let count = r.u32()?;
    let mut operands = Vec::new();
    let mut entities = Vec::new();
    if legacy_gap.is_some() {
        for _ in 0..count {
            entities.push(r.ptr(None)?);
        }
    }
    let listed =
        |r: &Reader<'_>, q: usize| r.pu32(q).is_ok_and(|stated| stated <= count) && at_obj(r, q, 4);
    let mut index = 0_u32;
    while legacy_gap.is_none() && (index < count || (index <= count && listed(r, r.p))) {
        if index > 0 && !listed(r, r.p) {
            let next = index.to_le_bytes();
            let reach = add_or(r.p, MATE_GAP, "mate gap reach overflow")?;
            let Some(k) = (r.p..reach).find(|&q| r.eq(q, &next) && at_obj(r, q, 4)) else {
                return Err(bad(format!("mate entity index {index} at {}", r.p)));
            };
            r.jump(k)?;
        }
        let stated = r.u32()?;
        if stated > count {
            return Err(bad(format!("mate entity index {index} at {}", r.p)));
        }
        let reference = r.ptr(None)?;
        let geometry = r.ptr(None)?;
        let data = if matches!(
            geometry.class(),
            Some("moRefPlane_c" | "moRefAxis_c" | "moRefLine_c")
        ) {
            r.ptr(None)?
        } else {
            Ptr::Null
        };
        if geometry.class() == Some("moRefPlane_c")
            && r.eq(r.p, &[1, 0, 0, 0])
            && at_class_ok(r, r.p, 4, &["moFacetedData_c"])
        {
            r.skip(4);
            r.ptr(Some(&["moFacetedData_c"]))?;
            r.ptr(Some(&["moRefPlane_c"]))?;
            r.ptr(None)?;
        }
        if geometry.class() == Some("moRefPlane_c") {
            if let Some(start) = sketch::mate_selection_start(r, r.p) {
                r.p = add_or(start, 2, "mate selection start overflow")?;
                ctx::mateselection(r, "moPlaneRef_w", Ptr::Null)?;
            }
        }
        operands.push((stated, mate_operand(&reference, &geometry, &data)));
        index = index
            .checked_add(1)
            .ok_or_else(|| bad("mate entity index overflow"))?;
    }
    if r.tagged_class_at(r.p)
        .is_some_and(|class| &**class == "suObArray")
    {
        r.ptr(Some(&["suObArray"]))?;
    }
    // No list: the mate's eight zero bytes and its analysis data follow.
    let unlisted = r.zeros(r.p, 8) && at_class_ok(r, r.p, 8, &["moMateAnalysisData_c"]);
    let listless = unlisted || (r.zeros(r.p, 16) && at_eq(r, r.p, 16, &STRING_MARKER));
    if !(listless || (r.zeros(r.p, 2) && at_obj(r, r.p, 6))) {
        let reach = add_or(r.p, MATE_GAP, "mate selection reach overflow")?;
        let Some(k) = (r.p..reach).find(|&q| {
            r.zeros(q, 2)
                && q.checked_add(2)
                    .is_some_and(|at| r.pu32(at).is_ok_and(|n| (1..=MATE_SELECTIONS).contains(&n)))
                && at_obj(r, q, 6)
        }) else {
            return Err(bad(format!("mate selection list at {}", r.p)));
        };
        r.jump(k)?;
    }
    let mut selections = Vec::new();
    if !listless {
        r.expect_zeros(2, "mate selection u16 0")?;
        let selected = r.u32()?;
        for _ in 0..selected {
            selections.push(r.ptr(None)?);
        }
    }
    if at_class_ok(r, r.p, 8, &["moMateAnalysisData_c"]) {
        r.skip(8);
        r.ptr(Some(&["moMateAnalysisData_c"]))?;
    } else {
        r.skip(16);
    }
    r.cstring()?;
    r.cstring()?;
    if (r.zeros(r.p, 4) || r.eq(r.p, &[1, 0, 0, 0])) && at_ffs(r, r.p, 4, 4) {
        r.skip(8);
    } else if r.zeros(r.p, MATE_TAIL_PAD) && at_obj(r, r.p, MATE_TAIL_PAD) {
        r.skip(MATE_TAIL_PAD);
    }
    operands.sort_by_key(|&(stated, _)| stated);
    let mut operands: Vec<V> = operands.into_iter().map(|(_, operand)| operand).collect();
    for selection in &selections {
        if let Some(operand) = ctx::assembly_operand(selection, &operands) {
            operands.push(operand);
        }
    }
    if operands.is_empty() {
        let placed = if entities.is_empty() {
            &selections
        } else {
            &entities
        };
        operands = placed.iter().filter_map(ctx::placed_operand).collect();
    }
    let summary = V::map([
        ("class", V::from(c)),
        ("name", n.get("name").clone()),
        ("head", V::List(head)),
        ("flags", V::Bytes(flags)),
        ("operands", V::List(operands)),
    ]);
    r.mates.push(summary);
    n.set("operands", V::from(count));
    Ok(n)
}

/// `moMateAnalysisData_c`: 28 zero bytes.
pub(crate) fn mateanalysis(r: &mut Reader<'_>) -> Res<V> {
    r.expect_zeros(28, "mate analysis zero bytes")?;
    Ok(V::None)
}

/// Whether a mate's head starts at `q`: four u32 (each `0` or `1`), five
/// flag bytes, an entity count, entity index `0` and an object.
fn mate_head_at(r: &Reader<'_>, q: usize) -> bool {
    (0_usize..4).all(|k| {
        k.checked_mul(4)
            .and_then(|off| q.checked_add(off))
            .is_some_and(|at| r.pu32(at).is_ok_and(|word| word <= 1))
    }) && q.checked_add(21).is_some_and(|at| {
        r.pu32(at)
            .is_ok_and(|count| (1..=MATE_SELECTIONS).contains(&count))
    }) && at_pu32_ok(r, q, 25, |index| index == 0)
        && at_obj(r, q, 29)
}

/// The zero bytes after a short mate head's flags, when the head opens at
/// `q`: two u32 (each `0` or `1`), five flag bytes, two or six zero bytes,
/// an entity count and an object.
fn legacy_mate_head(r: &Reader<'_>, q: usize) -> Option<usize> {
    if !(0_usize..2).all(|k| {
        k.checked_mul(4)
            .and_then(|off| q.checked_add(off))
            .is_some_and(|at| r.pu32(at).is_ok_and(|word| word <= 1))
    }) {
        return None;
    }
    LEGACY_MATE_GAPS.into_iter().find(|&gap| {
        at_zeros(r, q, 13, gap)
            && q.checked_add(13)
                .and_then(|at| at.checked_add(gap))
                .is_some_and(|at| {
                    r.pu32(at)
                        .is_ok_and(|count| (1..=MATE_SELECTIONS).contains(&count))
                })
            && q.checked_add(17)
                .and_then(|at| at.checked_add(gap))
                .is_some_and(|at| objat(r, at))
    })
}

const LEGACY_MATE_GAPS: [usize; 2] = [2, 6];
const MATE_TAIL_PAD: usize = 3;
const MATE_GAP: usize = 400;
const MATE_SELECTIONS: u32 = 16;

fn mate_operand(reference: &Ptr, geometry: &Ptr, data: &Ptr) -> V {
    let faceted = find_faceted(&V::from(reference.clone()))
        .cloned()
        .unwrap_or_default();
    let circle = reference
        .value()
        .map(|value| value.get("circle"))
        .filter(|value| value.truthy());
    let (kind, values) = match geometry.class() {
        None if circle.is_some() => ("circle", circle.cloned()),
        Some("moRefCylinder_c") => (
            "cylinder",
            geometry.value().map(|v| v.get("geometry").clone()),
        ),
        Some("moRefCone_c") => ("cone", geometry.value().map(|v| v.get("geometry").clone())),
        Some("moRefSphere_c") => (
            "sphere",
            geometry.value().map(|v| v.get("geometry").clone()),
        ),
        Some("moRefPlane_c") => ("plane", data.value().map(|v| v.get("pt").clone())),
        // The line data's f64, then the point and the direction.
        Some("moRefLine_c" | "moRefAxis_c") => (
            "line",
            data.value()
                .and_then(|v| v.get("line").as_list().map(<[V]>::to_vec))
                .and_then(|line| line.get(1..7).map(|values| V::List(values.to_vec()))),
        ),
        Some("moRefPoint_c") => ("point", geometry.value().map(|v| v.get("pt").clone())),
        _ => ("other", None),
    };
    V::map([
        ("reference", V::from(reference.class().unwrap_or(""))),
        ("instance", faceted.get("instance").clone()),
        ("identity", faceted.get("identity").clone()),
        ("placement", faceted.get("placement").clone()),
        ("kind", V::from(kind)),
        ("geometry", values.unwrap_or_default()),
    ])
}

fn find_faceted(value: &V) -> Option<&V> {
    match value {
        V::Map(map) if map.contains_key("instance") && map.contains_key("placement") => Some(value),
        V::Map(map) => map.values().find_map(find_faceted),
        V::List(list) => list.iter().find_map(find_faceted),
        V::Ptr(ptr) => ptr.value().and_then(find_faceted),
        _ => None,
    }
}

pub(crate) fn histfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moHistoryFolder_c")?;
    let k = r.u16()?;
    for _ in 0..k {
        r.obj(Some(&[
            "moHistoryFeatItemData_c",
            "moHistoryCompItemData_c",
        ]))?;
    }
    Ok(n)
}

/// `moLiveSectionFolder_c`: the folder and little-endian u32 `1`.
pub(crate) fn livesectionfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moLiveSectionFolder_c")?;
    r.expect_bytes(&[1, 0, 0, 0], "")?;
    Ok(n)
}

pub(crate) fn profile(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let cls = r
        .last_class()
        .map_or_else(|| c.to_owned(), |c| c.to_string());
    let mut n = feature(r, c)?;
    r.note_profile(n.get("name"));
    let chooser_at = r.tag_end(add_or(r.p, 10, "profile chooser offset")?);
    if r.zeros(r.p, 6)
        && r.p.checked_add(6).is_some_and(|at| !r.zeros(at, 4))
        && isclass(r, chooser_at, &["moContourChooser_c"])?
    {
        r.skip(6);
        r.u32()?;
        let base = r.ptr(None)?;
        r.note_reused_profile(n.get("name"), &base);
        r.ptr(Some(&["moContourChooser_c"]))?;
        return Ok(n);
    }
    r.expect_zeros(10, "")?;
    let sk = r.ptr(Some(&["sgSketch"]))?;
    r.note_shared_sketch(n.get("name"), &sk);
    if cls == "moSketchBlockDef_c" {
        sketch::planeframe(r, false)?;
        if at_zeros(r, r.p, 20, 8) && at_obj(r, r.p, 28) && !r.zeros(r.p, 16) {
            let guid = cadmpeg_core::text::lower_hex(r.slice(r.p, 16));
            n.set("guid", V::from(guid));
            r.skip(28);
        }
        return Ok(n);
    }
    if sk.is_ref()
        && (r.eq(r.p, &[1, 0, 0, 0, 1, 0, 0, 0])
            || r.zeros(r.p, 8)
            || at_class_ok(r, r.p, 8, &["moSketchChain_c"]))
    {
        r.skip(8);
        while isclass(r, r.p, &["moSketchChain_c"])? {
            r.ptr(None)?;
        }
        sketch::sktail(r)?;
    } else if sk.is_ref() {
        counted_profile_tail(r)?;
    }
    Ok(n)
}

const PROFILE_CHAIN_LIMIT: u32 = 4096;

/// A referenced sketch's tail that states its sketch chains: the u32 count
/// twice, that many chain objects and the sketch tail. `false` when the bytes
/// do not take that form.
fn counted_profile_tail(r: &mut Reader<'_>) -> Res<bool> {
    let Ok(count) = r.pu32(r.p) else {
        return Ok(false);
    };
    if !(2..=PROFILE_CHAIN_LIMIT).contains(&count)
        || r.p
            .checked_add(std::mem::size_of::<u32>())
            .and_then(|at| r.pu32(at).ok())
            != Some(count)
        || !at_class_ok(
            r,
            r.p,
            const { 2 * std::mem::size_of::<u32>() },
            &["moSketchChain_c"],
        )
    {
        return Ok(false);
    }
    let chains = r.attempt(|r| {
        r.u32()?;
        r.u32()?;
        for _ in 0..count {
            if !r.ptr(Some(&["moSketchChain_c"]))?.is_obj() {
                return Err(bad("profile chain object"));
            }
        }
        if isclass(r, r.p, &["moSketchChain_c"])? {
            return Err(bad("profile chain count"));
        }
        sketch::sktail(r)
    })?;
    if chains.is_ok() {
        r.layout_assumptions.push(
            "referenced sketch: assume the equal leading words count the following sketch chains"
                .to_owned(),
        );
    }
    Ok(chains.is_ok())
}

/// The bytes of a feature dimension placement's repeated value block: u32 `1`, u32 `1` and an f64.
const PLACEMENT_VALUE_BLOCK: usize = 16;

pub(crate) fn parameter(r: &mut Reader<'_>, integer: bool) -> Res<V> {
    let entry = r.trace.last().cloned();
    let pc = entry
        .as_ref()
        .map_or_else(String::new, |t| t.class.to_string());
    let n = named(r)?;
    r.expect_bytes(&[0, 0], "")?;
    let value_at = r.p;
    let val = if integer {
        V::from(r.u32()?)
    } else {
        V::from(r.f64()?)
    };
    let name = n.get("name").clone();
    let featdim = r.st.core.featdim.last().copied().unwrap_or(false);
    if featdim {
        let oid = if r.byte(r.p)? == 0 && at_class_ok(r, r.p, 1, &["moDimTolerance_c"]) {
            r.skip(1);
            r.ptr(None)?;
            None
        } else {
            let q = r.p;
            r.skip(23);
            if r.slice(q, 23).len() < 7 {
                return Err(Stop::End(r.p));
            }
            let oid_at = add_or(q, 3, "parameter oid offset")?;
            Some(r.pu32(oid_at)?)
        };
        let reach = add_or(r.p, 2000, "feature dim placement reach")?;
        let Some(j) = r.find(&STRING_MARKER, r.p, reach) else {
            return Err(bad("feature dim placement: no string"));
        };
        if let Some(q) = (r.p..j).find(|&q| {
            at_zeros(r, q, 2, PLACEMENT_HANDLE_ZEROS)
                && r.tagged_class_at(q)
                    .is_some_and(|class| class.starts_with("moSkDimHandle"))
        }) {
            // A sketch dimension handle among the values holds the placement's strings and
            // ends it.
            r.p = q;
            let handle = r.ptr(None)?;
            record(r, entry.as_ref(), &name, &val, value_at, oid);
            return Ok(V::map([
                ("name", name),
                ("value", val),
                ("oid", oid.map_or(V::None, V::from)),
                ("handle", V::from(handle)),
            ]));
        }
        r.p = j;
        let prefer_262 = pc != "moScalerParameter_c" && pc != "moIntegerParameter_c";
        let object = dimension::placement_with(r, prefer_262, true)?;
        record(r, entry.as_ref(), &name, &val, value_at, oid);
        if let Some(object) = object {
            return Ok(V::map([
                ("name", name),
                ("value", val),
                ("oid", oid.map_or(V::None, V::from)),
                ("object", V::from(object)),
            ]));
        }
        return Ok(V::map([
            ("name", name),
            ("value", val),
            ("oid", oid.map_or(V::None, V::from)),
        ]));
    }
    if r.st.part.settings
        && r.p
            .checked_add(1)
            .is_none_or(|at| !isclass(r, at, &["moDimTolerance_c"]).unwrap_or(false))
    {
        r.u8()?;
        record(r, entry.as_ref(), &name, &val, value_at, None);
        return Ok(V::map([("name", name), ("value", val)]));
    }
    r.expect_bytes(&[0], "parameter u8 0")?;
    r.ptr(Some(&["moDimTolerance_c"]))?;
    let ParameterTrailer {
        object_id: oid,
        measure,
        operands: cnt,
        role,
        placement,
    } = parameter_trailer(r)?;
    let off = r.st.core.offdim.last().copied().unwrap_or(0);
    let mut ops = Vec::new();
    if off != 0 {
        // An offset dimension writes at most two operand words, also when
        // its count is larger.
        let written = if off == 2 { cnt.min(2) } else { cnt };
        for _ in 0..written {
            if off == 4 {
                ops.push(V::from(r.u32()?));
                continue;
            }
            let op = r.u16()?;
            ops.push(V::from(op));
            if op & 0x8000 != 0 && r.zeros(r.p, 4) {
                // A class tag: an object written in place whose body is u32 0,
                // which takes the next index and closes the operand list.
                if let Some(class) = r.known.get(&u32::from(op & 0x7fff)).cloned() {
                    r.objs.insert(r.counter, class);
                }
                r.bump_counter()?;
                r.skip(4);
                break;
            }
        }
    } else {
        let mut ptrs: Vec<Ptr> = Vec::new();
        for _ in 0..cnt {
            let snapshot = (ptrs.len() >= 2).then(|| r.snapshot());
            let x = r.ptr(None)?;
            if ptrs.len() >= 2
                && x.is_ref()
                && !x.ref_class().unwrap_or("").ends_with("Handle")
                && ptrs
                    .iter()
                    .all(|o| o.obj_class().is_some_and(|c| c.ends_with("Handle")))
            {
                if let Some(snapshot) = snapshot {
                    r.restore(snapshot);
                }
                break;
            }
            ptrs.push(x);
        }
        ops = ptrs.into_iter().map(V::from).collect();
    }
    record(r, entry.as_ref(), &name, &val, value_at, Some(oid));
    Ok(V::map([
        ("name", name),
        ("value", val),
        ("oid", V::from(oid)),
        ("role", V::from(role)),
        ("measure", V::from(measure)),
        ("placement", placement),
        ("ops", V::List(ops)),
    ]))
}

pub(crate) struct ParameterTrailer {
    object_id: u32,
    measure: u32,
    pub(crate) operands: u16,
    role: u32,
    placement: V,
}

/// Reads the trailer of a parameter up to its operands: 32 bytes, one more from `swVersion` 18000
/// on, and the values of its placement.
pub(crate) fn parameter_trailer(r: &mut Reader<'_>) -> Res<ParameterTrailer> {
    let x = usize::from(ver_or(r, 0) >= 18000);
    let at = r.p;
    r.skip(
        trailer::LEN
            .checked_add(x)
            .ok_or_else(|| bad("parameter trailer length"))?,
    );
    // Before 10000 the trailer holds two fewer zero bytes before its measure word and two more
    // after the role, so the count and role stand two bytes earlier; the placement flag keeps
    // its place.
    let (measure_at, count_at, role_at, placement_at) = if before_named_string(r) {
        (
            trailer_before_10000::MEASURE,
            trailer_before_10000::OPERAND_COUNT,
            trailer_before_10000::WORD,
            trailer_before_10000::PLACEMENT,
        )
    } else {
        (
            trailer::MEASURE
                .checked_add(x)
                .ok_or_else(|| bad("parameter trailer measure offset"))?,
            trailer::OPERAND_COUNT
                .checked_add(x)
                .ok_or_else(|| bad("parameter trailer count offset"))?,
            trailer::WORD
                .checked_add(x)
                .ok_or_else(|| bad("parameter trailer word offset"))?,
            trailer::PLACEMENT
                .checked_add(x)
                .ok_or_else(|| bad("parameter trailer placement offset"))?,
        )
    };
    let operands = r.pu16(add_or(at, count_at, "parameter trailer operands offset")?)?;
    let placed = r.pu16(add_or(
        at,
        placement_at,
        "parameter trailer placement offset",
    )?)? == 1
        && operands != 0;
    Ok(ParameterTrailer {
        object_id: r.pu32(at)?,
        measure: r.pu32(add_or(at, measure_at, "parameter trailer measure offset")?)?,
        operands,
        role: r.pu32(add_or(at, role_at, "parameter trailer role offset")?)?,
        placement: if placed {
            V::List(f64s(r, PARAMETER_PLACEMENT_VALUES)?)
        } else {
            V::None
        },
    })
}

/// The f64 values a parameter whose word at +30 is `1` writes before its
/// operands: a 3x3 rotation and six values.
const PARAMETER_PLACEMENT_VALUES: usize = 15;

fn record(
    r: &mut Reader<'_>,
    entry: Option<&super::super::reader::Trace>,
    name: &V,
    val: &V,
    value_at: usize,
    object_id: Option<u32>,
) {
    if let Some(t) = entry {
        r.parameters.push(ParameterRecord {
            class: t.class.clone(),
            name: name.clone(),
            value: val.as_f64().unwrap_or(f64::NAN),
            at: t.at,
            value_at,
            object_id,
        });
    }
}

pub(crate) fn intparameter(r: &mut Reader<'_>) -> Res<V> {
    parameter(r, true)
}

const SCALE_BODY_GAP: usize = 8;

pub(crate) fn scale(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moScale_c")?;
    let hd = bodyhead(r, "moScale_c")?;
    if hd.get("x").as_int() == Some(1) {
        units(r)?;
    }
    r.ptr(Some(&["moPMarkRecord_c"]))?;
    let start = r.p;
    let factors = scale_tail(r, n.get("name").as_str())?;
    let center_at = add_or(start, scale_layout::CENTER, "scale center offset")?;
    let bodies_at = add_or(start, scale_layout::BODY_COUNT, "scale bodies offset")?;
    let center = r.pu32(center_at)?;
    let bodies = r.pu16(bodies_at)?;
    Ok(V::map([
        ("n", n),
        ("factors", V::List(factors)),
        ("center", V::from(center)),
        ("bodies", V::from(bodies)),
    ]))
}

/// The bytes of a `moScale_c` after its `moPMarkRecord_c`: a u32, the three
/// scale factors, the center word, u16 `0` and the scaled bodies. The factors
/// and the center are recorded under `name`.
fn scale_tail(r: &mut Reader<'_>, name: Option<&str>) -> Res<Vec<V>> {
    r.u32()?;
    let factors = [r.f64()?, r.f64()?, r.f64()?];
    let Some(center) = crate::carchive::reader::ScaleCenter::from_word(r.u32()?) else {
        return Err(bad("scale center word"));
    };
    r.expect_zeros(2, "scale u16 0")?;
    let bodies = scaled_bodies(r)?;
    if crate::carchive::reader::Scale::is_stated(factors) {
        r.scale_tails.push(crate::carchive::reader::ScaleTail {
            name: name.map(str::to_owned),
            scale: crate::carchive::reader::Scale {
                factors,
                center,
                bodies,
            },
        });
    }
    Ok(factors.map(V::from).to_vec())
}

/// The bytes of a `moScale_c` after its flag word and u16 `0`: a u16 body
/// count, then for each body its pointer, its identifier list and i32 `-1`,
/// with zero bytes between bodies. A scale with no body writes the
/// identifier list alone. The last list ends the stream, or i32 `-1` and
/// zero bytes follow it.
fn scaled_bodies(r: &mut Reader<'_>) -> Res<Option<Vec<u32>>> {
    let bodies = r.u16()?;
    if u32::from(bodies) > BODY_SELECTOR_IDS {
        return Err(bad(format!("scale body count {bodies}")));
    }
    let lists = bodies.max(1);
    let mut ids = (bodies != 0).then(Vec::new);
    for list in 1..=lists {
        if bodies != 0 {
            r.ptr(None)?;
        }
        let body_ids = body_id_list(r)?;
        if let Some(out) = &mut ids {
            for value in body_ids {
                let id = value
                    .as_int()
                    .and_then(|v| u32::try_from(v).ok())
                    .ok_or_else(|| bad("scale body identifier"))?;
                out.push(id);
            }
        }
        if list == lists && r.p == r.len() {
            return Ok(ids);
        }
        r.expect_bytes(&[0xff; 4], "scale -1")?;
        if list < lists {
            r.expect_zeros(SCALE_BODY_GAP, "scale body gap")?;
        } else if r.zeros(r.p, SCALE_BODY_GAP) && at_obj(r, r.p, SCALE_BODY_GAP) {
            r.skip(SCALE_BODY_GAP);
        } else {
            r.expect_zeros(12, "scale 12 zero")?;
        }
    }
    Ok(ids)
}

/// A body head's `g == 1` continuation: u32 count and that many body ids,
/// then X, two u32, e and the u16 `x`, which it returns.
fn body_ids(r: &mut Reader<'_>) -> Res<u16> {
    body_selector(r)?;
    r.u32()?;
    r.u16()
}

/// A list of body identifiers: a u32 count and that many u32.
pub(crate) fn body_id_list(r: &mut Reader<'_>) -> Res<Vec<V>> {
    let count = r.u32()?;
    if count > BODY_SELECTOR_IDS {
        return Err(bad("body identifier count"));
    }
    u32s(r, count)
}

/// The bytes of a body selector after its identifiers: three u32 words.
const BODY_SELECTOR_TAIL: usize = 12;

/// A body's selector after its reference: a little-endian u32 count, that
/// many u32 identifiers and three u32 words, the first the i32 `-1`, `0` or an
/// identifier. Gives the identifiers and the words.
pub(crate) fn body_selector(r: &mut Reader<'_>) -> Res<(Vec<V>, [V; 3])> {
    let ids = body_id_list(r)?;
    let mut word = || r.u32().map(V::from);
    Ok((ids, [word()?, word()?, word()?]))
}

/// A body selector whose last two words are `0`; gives its identifiers and
/// its first word.
fn selector_with_zero_words(r: &mut Reader<'_>, what: &str) -> Res<(Vec<V>, V)> {
    let (ids, [word, zeros @ ..]) = body_selector(r)?;
    if zeros != [V::from(0_u32), V::from(0_u32)] {
        return Err(bad(what));
    }
    Ok((ids, word))
}

/// The bytes of the body selector at `at`, where it holds an identifier.
pub(crate) fn body_selector_len(r: &Reader<'_>, at: usize) -> Option<usize> {
    let count = r.pu32(at).ok().filter(|count| *count != 0)?;
    body_id_list_len(count)?.checked_add(BODY_SELECTOR_TAIL)
}

/// The bytes of a body identifier list: its `u32` count and its identifiers.
pub(crate) fn body_id_list_len(count: u32) -> Option<usize> {
    if count > BODY_SELECTOR_IDS {
        return None;
    }
    usize::try_from(count).ok()?.checked_mul(4)?.checked_add(4)
}

/// A u16 count and that many bodies, with a body selector before a body after
/// the first where that body follows it.
pub(crate) fn bodies_with_selectors(r: &mut Reader<'_>) -> Res<Vec<Ptr>> {
    let count = r.u16()?;
    let mut bodies = Vec::new();
    for index in 0..count {
        if index != 0 && !objat(r, r.p) {
            let selector = body_selector_len(r, r.p)
                .filter(|len| r.p.checked_add(*len).is_some_and(|at| objat(r, at)));
            r.skip(selector.unwrap_or(0));
        }
        bodies.push(r.ptr(None)?);
    }
    Ok(bodies)
}

const SELECTOR_ZERO_LEAD: usize = 16;

/// The zero bytes, at most sixteen, before the body selector that the reader reaches.
fn selector_lead(r: &Reader<'_>) -> Option<usize> {
    (0..=r.zero_run(r.p, SELECTOR_ZERO_LEAD))
        .step_by(2)
        .find(|z| {
            r.p.checked_add(*z)
                .is_some_and(|at| sketch::body_selector_at(r, at))
        })
}

/// A body selector after up to sixteen zero bytes.
fn selector_after_zeros(r: &mut Reader<'_>) -> Res<()> {
    r.skip(selector_lead(r).unwrap_or(0));
    body_selector(r)?;
    Ok(())
}

/// The bytes before a feature scope's bodies: eight zero bytes, u32 `1`
/// and a little-endian u16 count.
const SCOPE_BODIES_LEAD: usize = 14;

pub(crate) const BODY_SELECTOR_IDS: u32 = 4096;

const THREAD_EDGE_REACH: usize = 200;

pub(crate) fn sweepthread(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSweepThread_c")?;
    let hd = bodyhead(r, "moSweepThread_c")?;
    units_after_head(r, &hd)?;
    r.ptr(Some(&["moPMarkRecord_c"]))?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.u32()?;
    r.cstring()?;
    r.cstring()?;
    r.expect_zeros(36, "thread 36 zero")?;
    r.u32()?;
    let pitch = r.f64()?;
    let size = r.cstring()?;
    let lib = r.cstring()?;
    let start = r.p;
    r.ptr(None)?;
    let start = r.lists_from(start);
    r.expect_zeros(62, "thread 62 zero")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0")?;
    r.u32()?;
    r.expect_zeros(12, "thread 12 zero")?;
    handle_run(r)?;
    r.f64()?;
    r.f64()?;
    let mut ffb = vec![0];
    ffb.extend_from_slice(&[0xff; 8]);
    ffb.extend_from_slice(&[0; 6]);
    r.expect_bytes(&ffb, "thread ff block")?;
    let mut axis = [0.0; 6];
    for value in &mut axis {
        *value = r.f64()?;
    }
    r.f64()?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0], "thread 1 0 b")?;
    let end = r.p;
    let face = r.ptr(None)?;
    let end = match face.obj_class() {
        Some("moSingleFaceRef_w") => {
            let lists = r.lists_from(end);
            WalkedThreadEnd::Face(lists.and_then(|lists| lists.into_iter().next()))
        }
        Some(_) => WalkedThreadEnd::Edge(r.lists_from(end)),
        None => WalkedThreadEnd::Stated,
    };
    if face.obj_class() == Some("moSingleFaceRef_w") {
        r.expect_zeros(10, "thread face 10 zero")?;
        r.u32()?;
        r.expect_bytes(
            &[0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0],
            "thread face 0 -1 0",
        )?;
        handle_run(r)?;
        for _ in 0..4 {
            r.f64()?;
        }
        r.expect_zeros(4, "thread face u32 0")?;
        r.u32()?;
        r.u32()?;
    } else if face.obj_class() == Some("moCircleRef_w") {
        // An edge target: the edge's handle block, the `ff` block, seven f64,
        // u32 `1` and u16 `0`.
        let Some(reach_end) = r.p.checked_add(THREAD_EDGE_REACH) else {
            return Err(bad(format!("thread edge ff block at +{}", r.p)));
        };
        let Some(at) = r.find(&ffb, r.p, reach_end) else {
            return Err(bad(format!("thread edge ff block at +{}", r.p)));
        };
        r.p = add_or(at, ffb.len(), "thread edge ff block offset overflow")?;
        f64s(r, 7)?;
        r.expect_bytes(&[1, 0, 0, 0, 0, 0], "thread edge 1 0")?;
    } else if !face.is_null() {
        return Err(bad("thread face form"));
    }
    let mut one_one = vec![1, 0, 0, 0, 1, 0, 0, 0];
    one_one.extend_from_slice(&[0; 26]);
    if !at_eq(r, r.p, 40, &one_one) && at_obj(r, r.p, 74) {
        r.skip(74);
    } else {
        r.skip(40);
        r.expect_bytes(&one_one, "thread 1 1 26 zero")?;
    }
    let mut cylinder = None;
    while objat(r, r.p) {
        let at = r.p;
        let x = r.ptr(None)?;
        let Some(class) = x.obj_class().map(str::to_owned) else {
            return Err(bad("thread object is not an object"));
        };
        if class == "moCylinderRef_w" && cylinder.is_none() {
            cylinder = r.lists_from(at).and_then(|lists| lists.into_iter().next());
        }
        if class.ends_with("Ref_w") {
            refgeo(r, &class)?;
        }
    }
    if let V::Str(name) = n.get("name") {
        r.threads.push(WalkedThread {
            name: name.clone(),
            size: size.clone(),
            profile: lib.clone(),
            pitch: (pitch.is_finite() && pitch > 0.0).then_some(pitch),
            axis,
            start,
            end,
            face: cylinder,
        });
    }
    let end_point = thread::end_point(r)?;
    Ok(V::map([
        ("n", n),
        ("size", V::from(size)),
        ("pitch", V::from(pitch)),
        ("lib", V::from(lib)),
        ("end_point", end_point),
    ]))
}

/// The zero bytes before the little-endian u16 that can end a revolve.
const REVOLVE_WORD_AT: usize = 7;

const REVOLVE_TAIL_ZEROS: usize = 6;
const REVOLVE_FACE_REACH: usize = 512;
/// The zero bytes between a revolve end's u32 and its face reference.
const REVOLVE_FACE_GAP: usize = 4;

/// `moRevEndSpec_c` ([`rev_end`]): a u32, eight zero bytes and the end
/// condition, then the end's face or its values.
pub(crate) fn revendspec(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let lead_at = add_or(start, rev_end::LEAD, "rev end lead offset")?;
    let lead = r.pu32(lead_at)?;
    let zero_run = at_zeros(
        r,
        start,
        rev_end::ZERO_RUN,
        rev_end::CONDITION - rev_end::ZERO_RUN,
    );
    let cond_at = add_or(start, rev_end::CONDITION, "rev end condition offset")?;
    let condition = r.pu32(cond_at)?;
    r.turn_ends.push((start, condition));
    let face_at = add_or(
        start,
        const { rev_end::ZERO_GAP + REVOLVE_FACE_GAP },
        "rev end face offset",
    )?;
    if zero_run && at_zeros(r, start, rev_end::ZERO_GAP, REVOLVE_FACE_GAP) && objat(r, face_at) {
        // An end at a face: zero bytes and the face reference after the end condition.
        r.p = face_at;
        let face = r.ptr(None)?;
        let named = r.entity_in(face_at..r.p);
        r.turn_faces.push((start, named));
        // The face's handle block and box, the end's values and zero bytes up to the next object.
        let Some(next) = find_within(r, &M12345, r.p, REVOLVE_FACE_REACH)
            .map(|run| next_object_within(r, run, REVOLVE_FACE_REACH))
            .transpose()?
            .flatten()
        else {
            return Err(bad(format!("revolve face end at +{}", r.p)));
        };
        // The revolve's own six zero bytes stand before the next object.
        let end = match next.checked_sub(REVOLVE_TAIL_ZEROS) {
            Some(trimmed) if r.zeros(trimmed, REVOLVE_TAIL_ZEROS) => trimmed,
            _ => next,
        };
        let values = end
            .checked_sub(r.p)
            .map(|len| r.slice(r.p, len).to_vec())
            .ok_or_else(|| bad("rev end values span"))?;
        r.p = end;
        return Ok(V::map([
            ("lead", V::from(lead)),
            ("condition", V::from(condition)),
            ("face", V::from(face)),
            ("values", V::Bytes(values)),
        ]));
    }
    if !zero_run
        || !at_zeros(
            r,
            start,
            rev_end::ZERO_GAP,
            rev_end::VALUES - rev_end::ZERO_GAP,
        )
    {
        return Err(bad("rev end 24 zero"));
    }
    r.p = add_or(start, rev_end::VALUES, "rev end values offset")?;
    r.f64()?;
    r.f64()?;
    r.expect_zeros(rev_end::LEN - rev_end::ZERO_TAIL, "rev end 8 zero")?;
    Ok(V::map([
        ("lead", V::from(lead)),
        ("condition", V::from(condition)),
    ]))
}

/// A body head's `g == 1` continuation (with the u16 1, 18 bytes and u32 1
/// when `x` is 0), then the units when `x` is 1 (`sweepthread`,
/// `featpattern`).
fn units_after_head(r: &mut Reader<'_>, hd: &V) -> Res<()> {
    let mut hx = hd.get("x").as_int();
    if hd.get("g").as_int() == Some(1) {
        let x = body_ids(r)?;
        hx = Some(i64::from(x));
        if x == 0 {
            r.expect_bytes(&[1, 0], "")?;
            if r.zeros(r.p, 2) && at_class(r, r.p, 2, PMARK)? {
                // u16 `0` and the feature's mark record object.
                r.skip(2);
                return Ok(());
            }
            r.skip(18);
            r.expect_bytes(&[1, 0, 0, 0], "")?;
        }
    }
    if hx == Some(1) {
        units(r)?;
    }
    Ok(())
}

const SWEEP_GUIDE_MARK: [u8; 7] = [1, 1, 1, 1, 1, 0, 1];
const SWEEP_GUIDE_SHORT_MARK: [u8; 5] = [1, 1, 1, 1, 1];
const SWEEP_GUIDE_LEAD: usize = 12;
const SWEEP_GUIDE_REACH: usize = 256;

/// The bytes of an ink markup view after its transform.
const INK_VIEW_FIELDS: usize = 93;

pub(crate) fn inkview(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moInkMarkupView_c")?;
    if r.p.checked_sub(4).is_some_and(|p| r.eq(p, &STRING_MARKER)) {
        let k_at = sub_or(r.p, 1, "ink view k")?;
        let k = r.byte(k_at)?;
        let Some(skip) = 2_usize.checked_mul(usize::from(k)) else {
            return Err(bad("ink view string skip overflow"));
        };
        r.skip(skip);
    }
    frame(r, "ink view")?;
    r.skip(INK_VIEW_FIELDS);
    if isclass(r, r.p, &["moDetailFolder_c"])? {
        r.ptr(None)?;
        r.skip(104);
        r.u32()?;
        let author = r.cstring()?;
        r.u32()?;
        n.set("author", V::from(author));
    }
    Ok(n)
}

pub(crate) fn ftrfolder(r: &mut Reader<'_>, _c: &str) -> Res<V> {
    let mut n = feature(r, "moFtrFolder_c")?;
    if n.get("name").as_str().is_some_and(end_tag_name) {
        let open = r.ptr(None)?;
        n.set("open", V::from(open));
        return Ok(n);
    }
    ftrlink(r, "moFtrFolder_c")?;
    Ok(n)
}

const CHOOSER_EXTRA: usize = 64;

pub(crate) fn perbody(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let mut refs = Vec::new();
    for _ in 0..n {
        let unknown = r.class_tag_at(r.p).filter(|index| {
            !r.known.contains_key(index) && super::refs::identity_reference_at(r, r.tag_end(r.p))
        });
        if let Some(index) = unknown {
            r.known.insert(index, "moFaceRef_c".into());
            r.layout_assumptions.push(
                "per-body chooser: assume moFaceRef_c for an unheld class tag from the face-reference field and identity-reference header"
                    .to_owned(),
            );
        }
        refs.push(r.ptr(None)?);
    }
    let mut extra = 0_usize;
    while extra < CHOOSER_EXTRA {
        if r.zeros(r.p, 2) && at_class(r, r.p, 2, &["moFaceRef_c"])? {
            // u16 `0` before a further face.
            r.skip(2);
        } else if !isclass(r, r.p, &["moFaceRef_c"])? {
            break;
        }
        refs.push(r.ptr(None)?);
        let Some(next) = extra.checked_add(1_usize) else {
            break;
        };
        extra = next;
    }
    if let Some(z) = (CHOOSER_PAD_STEP..=CHOOSER_PAD)
        .step_by(CHOOSER_PAD_STEP)
        .find(|&z| {
            z.checked_add(2).is_some_and(|need| r.zeros(r.p, need))
                && r.p
                    .checked_add(z)
                    .and_then(|p| p.checked_add(2))
                    .is_some_and(|p| r.eq(p, &[1, 0]))
        })
    {
        // Zero bytes after the last face, before an edge count of `0`.
        r.skip(z);
    }
    let edge_count = r.u16()?;
    let edges = ptrs(r, usize::from(edge_count))?;
    r.expect_bytes(&[1, 0], "body chooser u16 1")?;
    if edges.is_empty() {
        return Ok(V::from(refs));
    }
    Ok(V::map([
        ("faces", V::from(refs)),
        ("edges", V::from(edges)),
    ]))
}

const CHOOSER_PAD: usize = 8;
const CHOOSER_PAD_STEP: usize = 2;

pub(crate) fn zrun_to(r: &Reader<'_>, q: usize, cls: &str) -> Res<usize> {
    let z = r.zero_run(q, 4096);
    Ok(if at_class(r, q, z, &[cls])? { z } else { 0 })
}

fn zrun_object(r: &Reader<'_>, q: usize) -> usize {
    let z = r.zero_run(q, 4096);
    if at_obj(r, q, z) {
        z
    } else {
        0
    }
}

fn is76_bytes(t: &[u8]) -> bool {
    t.len() >= 76
        && t[0] == 0
        && t[4..8] == [0x00, 0x01, 0x00, 0x00]
        && (t[64..68] == [1, 0, 0, 0] || t[64..68] == [0, 0, 0, 0])
        && t[68..76] == [0; 8]
}

const REVOLVE_HEAD_REACH: usize = 128;
const REVOLVE_HEAD_OBJECTS: usize = 4;
const EXTRUDE_BLOCK_ZEROS_MIN: usize = 8;
const EXTRUDE_BLOCK_ZEROS_MAX: usize = 16;
const BASE_FLANGE_MARK_REACH: usize = 40;

const REVOLVES: &[&str] = &[
    "moRevolution_c",
    "moRevCut_c",
    "moRevolutionThin_c",
    "moRevCutThin_c",
];

fn is_turn_block(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if at
        .checked_add(const { turn::LEN + 2 })
        .is_none_or(|end| end > reader.len())
    {
        return Ok(false);
    }
    let Some(lead_at) = at.checked_add(turn::LEAD) else {
        return Ok(false);
    };
    let Some(rev_at) = at.checked_add(turn::REVERSE) else {
        return Ok(false);
    };
    let Some(pad_at) = at.checked_add(turn::PAD) else {
        return Ok(false);
    };
    let Some(word_at) = at.checked_add(turn::WORD) else {
        return Ok(false);
    };
    let Some(len_at) = at.checked_add(turn::LEN) else {
        return Ok(false);
    };
    Ok(reader.eq(lead_at, &turn::LEAD_VALUE)
        && matches!(reader.byte(rev_at)?, 0 | 1)
        && reader.eq(pad_at, &turn::PAD_VALUE)
        && matches!(reader.pu32(word_at)?, 0 | 1)
        && isclass(reader, len_at, &["suObList"])?)
}

/// The turn block of a revolve that writes zero bytes in place of its
/// `moPMarkRecord_c`: the first turn block at `at + 31` or later whose bytes
/// before it are zero.
fn turn_block_after_zeros(reader: &Reader<'_>, at: usize) -> Res<Option<usize>> {
    const MIN_ZEROS: usize = 31;
    let zeros = reader.zero_run(at, 4096);
    let Some(start) = at.checked_add(MIN_ZEROS) else {
        return Ok(None);
    };
    let Some(end) = at.checked_add(zeros) else {
        return Ok(None);
    };
    for block in start..=end {
        if is_turn_block(reader, block)? {
            return Ok(Some(block));
        }
    }
    Ok(None)
}

pub(crate) fn extrusion(reader: &mut Reader<'_>, class: &str) -> Res<V> {
    let cls = reader
        .last_class()
        .map_or_else(|| class.to_owned(), |class| class.to_string());
    let cls = cls.as_str();
    let count = feature(reader, "moExtrusion_c")?;
    let hd = bodyhead(reader, "moExtrusion_c")?;
    let mut hx = hd.get("x").as_int();
    if hd.get("g").as_int() == Some(1) {
        hx = Some(i64::from(body_ids(reader)?));
    }
    if hx == Some(1) {
        units(reader)?;
    }
    let zero_mark = if REVOLVES.contains(&cls) {
        turn_block_after_zeros(reader, reader.p)?
    } else {
        None
    };
    if let Some(block) = zero_mark {
        reader.p = block;
    } else if !REVOLVES.contains(&cls) && zrun_to(reader, reader.p, "moEndSpec_c")? >= 40 {
        // Zero bytes in place of the mark record (64; extruded cuts).
        let z = zrun_to(reader, reader.p, "moEndSpec_c")?;
        reader.skip(z);
    } else if inplace_pmark_at(reader, reader.p)? {
        inplace_pmark(reader)?;
    } else {
        let mut bodies = 0_usize;
        while isclass(reader, reader.p, &["moCompSolidBody_c"])? {
            reader.ptr(None)?;
            body_selector(reader)?;
            bodies = add_or(bodies, 1_usize, "extrusion body count overflow")?;
        }
        if bodies != 0
            && reader.eq(reader.p, &[1, 0, 0, 0])
            && at_class(reader, reader.p, 4, PMARK)?
        {
            reader.skip(4);
        }
        reader.ptr(Some(&["moPMarkRecord_c"]))?;
    }
    if cls == "moSMBaseFlange_c" {
        if let Some(q) = reader
            .p
            .checked_add(BASE_FLANGE_MARK_REACH)
            .and_then(|limit| {
                (reader.p..limit).find(|&q| {
                    q.checked_sub(reader.p)
                        .is_some_and(|len| reader.zeros(reader.p, len))
                        && reader.eq(q, &[1, 0, 0, 0])
                        && at_class_ok(reader, q, 4, PMARK)
                })
            })
        {
            // Zero bytes, u32 `1` and a second mark record.
            reader.p = add_or(q, 4, "base flange mark offset")?;
            reader.ptr(Some(PMARK))?;
        }
        let mut dims = 0_u32;
        while isclass(reader, reader.p, DISPLAY)? {
            reader.ptr(None)?;
            dims = dims
                .checked_add(1_u32)
                .ok_or_else(|| bad("base flange dims count overflow"))?;
        }
        let mut found = None;
        if let Some(limit) = reader.p.checked_add(40) {
            for q in reader.p..limit {
                if isclass(reader, q, &["moCompSheetmetalFeat_c"])? {
                    found = Some(q);
                    break;
                }
            }
        }
        let Some(found) = found else {
            return Err(bad(format!(
                "base flange: no sheet metal component at +{}",
                reader.p
            )));
        };
        reader.jump(found)?;
        reader.ptr(None)?;
        let entry = reader
            .p
            .checked_add(200)
            .and_then(|limit| (reader.p..limit).find(|&q| q >= reader.len() || objat(reader, q)));
        let Some(entry) = entry else {
            return Err(bad("base flange tail None"));
        };
        let tail = if entry == 0 {
            0
        } else {
            entry
                .checked_sub(reader.p)
                .map(|len| reader.slice(reader.p, len).len())
                .ok_or_else(|| bad("base flange tail length"))?
        };
        // A long-form back-reference (`ff 7f` and a u32) is four bytes longer than the short form.
        let reference = add_or(
            reader.p,
            BASE_FLANGE_REFERENCE_AT,
            "base flange reference offset",
        )?;
        let short = reader
            .tag_end(reference)
            .checked_sub(reference)
            .and_then(|len| len.checked_sub(TAG_LEN))
            .and_then(|extra| tail.checked_sub(extra));
        if !BASE_FLANGE_TAILS.contains(&tail) && !matches!(short, Some(45 | 71 | 74 | 75)) {
            return Err(bad(format!("base flange tail {tail}")));
        }
        reader.p = entry;
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    if (cls == "moSweepCut_c" || cls == "moSweep_c")
        && reader.eq(reader.p, &[1, 0])
        && at_class(
            reader,
            reader.p,
            2,
            &["moGeneralCurveRef_w", "moSingleFaceRef_w"],
        )?
    {
        reader.skip(2);
        let section_at = reader.p;
        let (section, source) = if isclass(reader, section_at, &["moSingleFaceRef_w"])? {
            let face = face_section(reader)?;
            let named = reader.entity_in(section_at..reader.p);
            (face, WalkedSweepSection::Face(named))
        } else {
            let curve = reader.ptr(None)?;
            let source = sweep_options::source_section(&curve);
            (curve, source)
        };
        reader.expect_bytes(&[1, 0], "sweep u16 1")?;
        reader.ptr(Some(&["moWireContact_c"]))?;
        let path_at = reader.p;
        let path = reader.ptr(Some(&["moGeneralCurveRef_w"]))?;
        let options = sweep_options::at(reader, reader.p).map(|(_, options)| options);
        let sweep = sweep_options::note_sweep(reader, &count, source, (&path, path_at), options);
        let mark = reader
            .p
            .checked_add(SWEEP_GUIDE_REACH)
            .and_then(|limit| reader.find(&SWEEP_GUIDE_MARK, reader.p, limit))
            .filter(|&mark| {
                mark.checked_add(SWEEP_GUIDE_MARK.len()).is_some_and(|end| {
                    reader
                        .p
                        .checked_add(SWEEP_GUIDE_LEAD)
                        .is_some_and(|min_mark| mark >= min_mark)
                        && (end == reader.len() || objat(reader, end))
                })
            });
        let guide = if let Some(mark) = mark {
            reader.p = mark
                .checked_sub(SWEEP_GUIDE_LEAD)
                .ok_or_else(|| bad("sweep guide lead offset"))?;
            let guide = reader.ptr(None)?;
            sweep_options::note_curve(reader, sweep, &guide);
            reader.p = mark
                .checked_add(SWEEP_GUIDE_MARK.len())
                .ok_or_else(|| bad("sweep guide mark end offset"))?;
            guide
        } else {
            reader.skip(105);
            let guide = reader.ptr(None)?;
            sweep_options::note_curve(reader, sweep, &guide);
            reader.skip(17);
            guide
        };
        return Ok(V::map([
            ("n", count),
            ("section", V::from(section)),
            ("guide", V::from(guide)),
        ]));
    }
    let mut end_spec_null = false;
    if REVOLVES.contains(&cls) {
        if is_turn_block(reader, reader.p)? {
            reader.skip(turn::LEN);
        } else if reader.zeros(reader.p, 4)
            && !at_zeros(reader, reader.p, 4, 4)
            && reader
                .p
                .checked_add(8)
                .map(|p| zrun_to(reader, p, "suObList"))
                .transpose()?
                .is_some_and(|run| run > 0)
        {
            let p8 = add_or(reader.p, 8, "revolve suObList offset")?;
            let run = zrun_to(reader, p8, "suObList")?;
            let skip = 8_usize
                .checked_add(run)
                .ok_or_else(|| bad("revolve suObList skip"))?;
            reader.skip(skip);
        } else {
            let mut found = false;
            for _ in 0..REVOLVE_HEAD_OBJECTS {
                let Some(at) = next_object_tag(reader, reader.p)? else {
                    break;
                };
                if reader
                    .p
                    .checked_add(REVOLVE_HEAD_REACH)
                    .is_some_and(|limit| at > limit)
                {
                    break;
                }
                reader.p = at;
                if isclass(reader, at, &["suObList"])? {
                    found = true;
                    break;
                }
                reader.ptr(None)?;
            }
            if !found {
                if let Some(at) = revolve_head::axis_list_after_text(reader)? {
                    reader.p = at;
                    found = true;
                }
            }
            if !found {
                return Err(bad("revolve: no axis list"));
            }
        }
        reader.ptr(Some(&["suObList"]))?;
        reader.u32()?;
        reader.u32()?;
        let axis = reader.ptr(None)?;
        if axis.obj_class() != Some("moRevEndSpec_c") && !isclass(reader, reader.p, DISPLAY)? {
            if !isclass(reader, reader.p, &["moRevEndSpec_c"])?
                && !super::endspec::revolve_axis_tail(reader)?
            {
                revolve_axis_tail(reader)?;
            }
            reader.ptr(Some(&["moRevEndSpec_c"]))?;
        }
    } else {
        end_spec_null = reader.ptr(Some(&["moEndSpec_c"]))?.is_null();
    }
    let mut dims = 0_u32;
    loop {
        let displayed =
            class_bytes_at(reader, reader.p)?.is_some_and(|class| class.starts_with(b"moDisplay"));
        if !displayed {
            break;
        }
        reader.ptr(None)?;
        dims = dims
            .checked_add(1_u32)
            .ok_or_else(|| bad("extrusion dims count overflow"))?;
    }
    if REVOLVES.contains(&cls) {
        let mut z = if ver_or(reader, 99999) >= 18000 { 7 } else { 6 };
        if z == 6
            && reader.zeros(reader.p, 7)
            && at_obj(reader, reader.p, 7)
            && !at_obj(reader, reader.p, 6)
        {
            z = 7;
        } else if z == 6
            && reader.zeros(reader.p, 5)
            && at_obj(reader, reader.p, 5)
            && !at_obj(reader, reader.p, 6)
        {
            z = 5;
        }
        let word_at = reader.p.checked_add(REVOLVE_WORD_AT);
        let word_end = word_at.and_then(|p| p.checked_add(2));
        if z == 6
            && reader.zeros(reader.p, REVOLVE_WORD_AT)
            && word_at.is_some_and(|p| reader.pu16(p).is_ok_and(|w| w != 0))
            && word_end.is_some_and(|end| end == reader.len() || objat(reader, end))
        {
            reader.skip(REVOLVE_WORD_AT);
            let word = reader.u16()?;
            return Ok(V::map([
                ("n", count),
                ("dims", V::from(dims)),
                ("word", V::from(word)),
            ]));
        }
        reader.expect_zeros(z, "revolve zero bytes")?;
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    if reader.eq(reader.p, &[1, 0]) && at_class(reader, reader.p, 2, &["moWireContact_c"])? {
        reader.skip(2);
        reader.ptr(Some(&["moWireContact_c"]))?;
        let path_at = reader.p;
        let profile = reader.ptr(Some(&["moGeneralCurveRef_w"]))?;
        let options = sweep_options::at(reader, reader.p).map(|(_, options)| options);
        let sweep = sweep_options::note_sweep(
            reader,
            &count,
            WalkedSweepSection::Unread,
            (&profile, path_at),
            options,
        );
        let reach_end = reader.p.checked_add(SWEEP_GUIDE_REACH);
        let end = if let Some(mark) =
            reach_end.and_then(|limit| reader.find(&SWEEP_GUIDE_MARK, reader.p, limit))
        {
            mark.checked_add(SWEEP_GUIDE_MARK.len())
                .ok_or_else(|| bad("sweep guide mark end"))?
        } else if let Some(mark) = reach_end
            .and_then(|limit| reader.find(&SWEEP_GUIDE_SHORT_MARK, reader.p, limit))
            .filter(|&mark| {
                mark.checked_add(SWEEP_GUIDE_SHORT_MARK.len())
                    .is_some_and(|end| objat(reader, end))
            })
        {
            mark.checked_add(SWEEP_GUIDE_SHORT_MARK.len())
                .ok_or_else(|| bad("sweep guide short mark end"))?
        } else {
            return Err(bad(format!("sweep guide mark at +{}", reader.p)));
        };
        reader.p = end;
        let guide = reader.ptr(None)?;
        sweep_options::note_curve(reader, sweep, &guide);
        return Ok(V::map([
            ("n", count),
            ("profile", V::from(profile)),
            ("guide", V::from(guide)),
        ]));
    }
    let scoped = reader.zeros(reader.p, 4)
        && at_pu32_ok(reader, reader.p, 4, |w| w <= 1)
        && at_eq(reader, reader.p, 8, &[1, 0, 0, 0])
        && at_class(reader, reader.p, SCOPE_BODIES_LEAD, &["moCompSolidBody_c"])?;
    if scoped {
        let count_at = add_or(reader.p, 12, "feature scope body count offset")?;
        let n = reader.pu16(count_at)?;
        if n == 0 || u32::from(n) > BODY_SELECTOR_IDS {
            return Err(bad("feature scope body count"));
        }
        reader.skip(SCOPE_BODIES_LEAD);
        for _ in 0..n {
            reader.ptr(Some(&["moCompSolidBody_c"]))?;
        }
        body_selector(reader)?;
        if reader.eq(reader.p, &[1, 0, 0, 0]) && at_class(reader, reader.p, 4, PMARK)? {
            reader.skip(4);
        }
        if isclass(reader, reader.p, PMARK)? {
            reader.ptr(Some(PMARK))?;
        }
    }
    if scoped && isclass(reader, reader.p, &["moEndSpec_c"])? {
        // The scope's bodies and mark record stand in place of the 76 bytes.
    } else if uptoface_at(reader) {
        uptoface(reader)?;
    } else if let Some(start) = face_block_start(reader)? {
        reader.p = start;
        uptoface(reader)?;
    } else if reader.eq(reader.p, &[0])
        && at_eq(reader, reader.p, 4, &[0, 1, 0, 0])
        && at_obj(reader, reader.p, extrusion_block_layout::POINTER_SLOT)
    {
        drafted_block(reader)?;
    } else if block_after_zero_word(reader) {
        // Four zero bytes precede the 76-byte block in `swVersion` 20000.
        reader.skip(4);
        reader.skip(76);
    } else if !is76(reader, reader.p) {
        let mut joined = reader.slice(reader.p, 4).to_vec();
        if let Some(p6) = reader.p.checked_add(6) {
            joined.extend_from_slice(reader.slice(p6, 74));
        }
        if at_eq(reader, reader.p, 4, &[0, 0])
            && is76_bytes(&joined)
            && at_obj(reader, reader.p, 78)
        {
            reader.skip(78);
        } else if reader.zeros(reader.p, 4)
            && at_eq(reader, reader.p, 20, &[1, 0, 0, 1])
            && at_eq(reader, reader.p, 82, &[1, 0, 0, 0])
            && at_zeros(reader, reader.p, 86, 8)
            && at_obj(reader, reader.p, 94)
        {
            reader.skip(4);
            reader.f64()?;
            reader.f64()?;
            reader.skip(74);
        } else if reader.zeros(reader.p, 2)
            && !at_zeros(reader, reader.p, 2, 4)
            && reader
                .p
                .checked_add(6)
                .is_some_and(|p| zrun_object(reader, p) >= 40)
        {
            let p6 = add_or(reader.p, 6, "extrusion zrun offset")?;
            let run = zrun_object(reader, p6);
            let skip = 6_usize
                .checked_add(run)
                .ok_or_else(|| bad("extrusion zrun skip"))?;
            reader.skip(skip);
        } else if let Some(lead) = [0_usize, 2_usize].into_iter().find(|&z| {
            reader.zeros(reader.p, z)
                && reader.p.checked_add(z).is_some_and(|pz| {
                    at_zeros(reader, pz, 16, 48)
                        && at_eq(reader, pz, 64, &[1, 0, 0, 0])
                        && at_zeros(reader, pz, 68, 8)
                        && at_obj(reader, pz, 76)
                })
        }) {
            // An up-to-body end's block (after an optional u16 `0`): an identifier, a u32 and an f64
            // in place of the first sixteen bytes.
            reader.skip(lead);
            reader.u32()?;
            reader.u32()?;
            reader.f64()?;
            reader.skip(60);
        } else if at_eq(reader, reader.p, 4, &[1, 0, 0, 0])
            && at_zeros(reader, reader.p, 16, UP_TO_BODY_SHORT_ZEROS)
            && at_obj(reader, reader.p, const { 16 + UP_TO_BODY_SHORT_ZEROS })
        {
            // The up-to-body block with u32 `0` in place of its u32 `1`.
            reader.u32()?;
            reader.u32()?;
            reader.f64()?;
            reader.skip(UP_TO_BODY_SHORT_ZEROS);
        } else if at_eq(reader, reader.p, 4, &[0, 1, 0, 0])
            && at_zeros(reader, reader.p, 8, 56)
            && at_eq(reader, reader.p, 64, &[1, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
            && at_obj(reader, reader.p, 76)
        {
            reader.skip(76);
        } else if reader.zeros(reader.p, 4) && at_class(reader, reader.p, 4, &["moEndSpec_c"])? {
            // Four zero bytes after the mark record and before the end
            // specification, in place of the 76 bytes.
            reader.skip(4);
        } else if let Some(end) = flag_run_end(reader, reader.p) {
            // A block of zero bytes and flag bytes up to the next object.
            reader.p = end;
        } else if let Some(lead_at) = reader
            .p
            .checked_sub(2)
            .filter(|&p| reader.eq(p, &UPTOFACE_LEAD) && at_obj(reader, p, UPTOFACE_LEAD.len()))
        {
            // An up-to-face block whose u16 `0` the end's display objects read.
            reader.p = lead_at;
            uptoface(reader)?;
        } else if let Some(at) = reader
            .p
            .checked_add(END_HANDLE_REACH)
            .and_then(|limit| {
                (reader.p..limit).find(|&q| {
                    objat(reader, q)
                        && (isclass(reader, q, &["moFromEndSpec_c"]).unwrap_or(false)
                            || isclass(reader, q, DISPLAY).unwrap_or(false)
                            || q.checked_sub(UPTOFACE_LEAD.len())
                                .is_some_and(|p| reader.eq(p, &UPTOFACE_LEAD)))
                })
            })
            .filter(|&q| reader.find(&M12345, reader.p, q).is_some())
        {
            // An end block that holds a reference's handle block and values (an end at a
            // vertex), up to the from-end specification, the end's display objects or an
            // up-to-face block.
            if let Some(lead_at) = at
                .checked_sub(UPTOFACE_LEAD.len())
                .filter(|&p| reader.eq(p, &UPTOFACE_LEAD))
            {
                reader.jump(lead_at)?;
                uptoface(reader)?;
            } else {
                reader.jump(at)?;
            }
        } else if let Some(z) = (EXTRUDE_BLOCK_ZEROS_MIN..=EXTRUDE_BLOCK_ZEROS_MAX)
            .find(|&z| reader.zeros(reader.p, z) && at_class_ok(reader, reader.p, z, DISPLAY))
        {
            // A few zero bytes before the end's display objects.
            reader.skip(z);
        } else if end_spec_null {
        } else if let Some(end) = super::endspec::offset_end_block(reader) {
            // `01 00 00 01 00 00`, an offset (f64) and words without `ff` bytes up to the next
            // object.
            reader.p = end;
        } else if isclass(reader, reader.p, &["moFromEndSpec_c"])? {
            // The from-end specification follows the end's handle block at once.
        } else if drafted_block_behind(reader)?
            || short_block_behind(reader)
            || block74_at(reader)
            || vertex_block_at(reader)
        {
            // The reader stands inside the block's first bytes.
        } else if let Some(len) = offset_block::offset_block_len(reader) {
            reader.skip(len);
        } else {
            return Err(bad(format!("extrusion 76-byte block at +{}", reader.p)));
        }
    } else {
        reader.skip(76);
    }
    if isclass(reader, reader.p, &["moCompFace_c"])? {
        // An up-to-face end that names its face by GUID: the face, u16 `0`,
        // the GUID and zero bytes before the end specification.
        reader.ptr(None)?;
        if !after_guid(reader) {
            // A face can read the u16 and the GUID as its own end.
            reader.expect_zeros(2, "up-to-face GUID u16 0")?;
            reader.cstring()?;
        }
        let run = zrun_object(reader, reader.p);
        if reader
            .p
            .checked_add(run)
            .map(|p| isclass(reader, p, &["moEndSpec_c"]))
            .transpose()?
            != Some(true)
        {
            return Err(bad(format!(
                "up-to-face GUID end specification at +{}",
                reader.p
            )));
        }
        reader.skip(run);
    }
    if isclass(reader, reader.p, &["moEndSpec_c"])? {
        reader.ptr(Some(&["moEndSpec_c"]))?;
        while isclass(reader, reader.p, DISPLAY)? {
            reader.ptr(None)?;
        }
        while isclass(reader, reader.p, &["moSolidRef_w"])? {
            reader.ptr(None)?;
            selector_after_zeros(reader)?;
            up_to_body_handle(reader)?;
        }
        if uptoface_at(reader) {
            uptoface(reader)?;
        } else if is76(reader, reader.p) {
            reader.skip(76);
        }
    }
    while isclass(reader, reader.p, DISPLAY)? {
        reader.ptr(None)?;
    }
    while isclass(reader, reader.p, &["moSolidRef_w"])? {
        reader.ptr(None)?;
        selector_after_zeros(reader)?;
        up_to_body_handle(reader)?;
    }
    reader.ptr(Some(&["moFromEndSpec_c"]))?;
    if reader.p >= reader.len() {
        return Ok(V::map([("n", count), ("dims", V::from(dims))]));
    }
    reader.ptr(None)?;
    if reader.p < reader.len() {
        let last = reader.ptr(None)?;
        if last.obj_class() == Some("moSingleFaceRef_w") && contact::selection_tail_follows(reader)
        {
            contact::face_selection_tail(reader)?;
        }
    }
    Ok(V::map([("n", count), ("dims", V::from(dims))]))
}

const END_HANDLE_REACH: usize = 400;

/// `moBlendRefSurfIdKeeper_c`: one group of one u16 identifier, u32 `0`,
/// u16 `0`, one output identifier, eight zero bytes, u32 `1`, u16 `0`,
/// u32 `1`, eight zero bytes, u32 `1`, u32 `0`, u32 `1` and a
/// `moPMarkRecord_c` object. The objects after it belong to the blend
/// surface's block.
pub(crate) fn blendkeeper(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&[1, 0, 0, 0, 1, 0], "blend keeper group")?;
    let face = r.u16()?;
    r.expect_zeros(6, "blend keeper second group")?;
    r.expect_bytes(&[1, 0, 0, 0], "blend keeper output count")?;
    let output = r.u32()?;
    r.expect_zeros(8, "blend keeper gap")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 1, 0, 0, 0], "blend keeper flags")?;
    r.expect_zeros(8, "blend keeper second gap")?;
    r.expect_bytes(&[1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0], "blend keeper words")?;
    let mark = r.ptr(Some(PMARK))?;
    Ok(V::map([
        ("face", V::from(face)),
        ("output", V::from(output)),
        ("mark", V::from(mark)),
    ]))
}

const SEW_KEEPER_MARK_REACH: usize = 64;

const SEW_KEEPER_NAMES_REACH: usize = 128;

/// The start and count of a knit keeper's named outputs after its outputs: at a 4-byte step within
/// [`SEW_KEEPER_NAMES_REACH`], a u32, a u32 count *n* and *n* entries of an output identifier, in
/// order, and a `CString`.
fn sew_keeper_names_at(r: &Reader<'_>, outputs: &[V]) -> Option<(usize, usize)> {
    let ids = outputs
        .iter()
        .map(|v| match v {
            V::Int(id) => u32::try_from(*id).ok(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let first = *ids.first()?;
    (r.p..r.p.checked_add(SEW_KEEPER_NAMES_REACH)?)
        .step_by(4)
        .find_map(|q| {
            let n = usize::try_from(r.pu32(q.checked_add(4)?).ok()?).ok()?;
            (n == ids.len() && r.pu32(q.checked_add(8)?).ok()? == first).then_some(())?;
            let mut at = q.checked_add(8)?;
            for &id in &ids {
                if r.pu32(at).ok()? != id {
                    return None;
                }
                at = r.cstring_end(at.checked_add(4)?)?;
            }
            Some((q, n))
        })
}

/// Reads the two groups of counted u16 identifier lists that open a surface-identity keeper.
fn keeper_groups(r: &mut Reader<'_>, what: &str) -> Res<Vec<V>> {
    let mut groups = [Vec::new(), Vec::new()];
    let end = super::idrep::walk_keeper_groups(
        r,
        r.p,
        0..=KEEPER_ENTRIES,
        0..=u32::from(u16::MAX),
        |group, span| {
            let ids = span
                .step_by(2)
                .filter_map(|at| r.pu16(at).ok().map(V::from))
                .collect();
            groups[group].push(V::List(ids));
        },
    )
    .ok_or_else(|| bad(what))?;
    r.p = end;
    Ok(groups.into_iter().map(V::List).collect())
}

/// `moSewRefSurfIdKeeper_c`: two groups of u16 identifier lists, u16 `0`, a
/// u32 count and that many output identifiers, flag words, u32 `1` and a
/// `moPMarkRecord_c` object.
pub(crate) fn sewkeeper(r: &mut Reader<'_>) -> Res<V> {
    let groups = keeper_groups(r, "knit keeper group count")?;
    r.expect_zeros(2, "knit keeper u16 0")?;
    let m = r.u32()?;
    if m > KEEPER_ENTRIES {
        return Err(bad("knit keeper output count"));
    }
    let outputs = u32s(r, m)?;
    let reach = add_or(r.p, SEW_KEEPER_MARK_REACH, "knit keeper reach overflow")?;
    let Some(at) = (r.p..reach).find(|&q| r.eq(q, &[1, 0, 0, 0]) && at_class_ok(r, q, 4, PMARK))
    else {
        let Some((at, n)) = sew_keeper_names_at(r, &outputs) else {
            return Err(bad(format!("knit keeper: no mark record at +{}", r.p)));
        };
        let word_count = at
            .checked_add(4)
            .and_then(|p| p.checked_sub(r.p))
            .and_then(|len| len.checked_div(4))
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| bad("knit keeper words"))?;
        let words = u32s(r, word_count)?;
        r.skip(4);
        let mut names = Vec::new();
        for _ in 0..n {
            let id = r.u32()?;
            names.push(V::List(vec![V::from(id), V::from(r.cstring()?)]));
        }
        return Ok(V::map([
            ("groups", V::List(groups)),
            ("outputs", V::List(outputs)),
            ("words", V::List(words)),
            ("names", V::List(names)),
        ]));
    };
    r.p = add_or(at, 4, "knit keeper mark offset")?;
    let mark = r.ptr(Some(PMARK))?;
    Ok(V::map([
        ("groups", V::List(groups)),
        ("outputs", V::List(outputs)),
        ("mark", V::from(mark)),
    ]))
}

pub(crate) fn compatom(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.obj(Some(UCS))?))
}

pub(crate) fn compsolid(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    Ok(V::from(r.ptr(None)?))
}

/// The most identifier and GUID entries a `moPMarkRecord_c` writes.
const PMARK_GUIDS: u32 = 4096;

pub(crate) fn pmark(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    let owner = r.holder_name();
    let holder = r.open.iter().rev().nth(1).map(|&(_, open)| open);
    let value = pmark_record(r)?;
    r.marks.push(MarkOwner {
        at,
        end: r.p,
        owner,
        holder,
    });
    Ok(value)
}

fn pmark_record(r: &mut Reader<'_>) -> Res<V> {
    let big_x = r.u32()?;
    let f = r.u32()?;
    if f == 1 {
        let n = r.u32()?;
        if n > PMARK_FACES {
            return Err(bad("pmark list count"));
        }
        for _ in 0..n {
            short_or_long_ref(r)?;
            r.u32()?;
        }
        r.expect_zeros(8, "pmark 8 zero")?;
        r.u32()?;
        r.u32()?;
        r.u32()?;
        r.expect_zeros(16, "pmark 16 zero")?;
        return Ok(V::List(vec![V::from("list"), V::from(big_x), V::from(n)]));
    }
    if f == 0 {
        return pmark_zero(r, big_x);
    }
    let one = r.u32()?;
    let b = r.u32()?;
    if one > 1 || !r.zeros(r.p, 16) {
        return Err(bad(format!("pmark flag {f}")));
    }
    pmark_range(r, big_x, f, b)
}

const RANGE_VERSION_LEAD: usize = 16;
const RANGE_HOPS_LEAD: usize = 8;

/// A mark record's range: 16 zero bytes, a u32, zero bytes, the identity hops
/// and the references.
fn pmark_range(r: &mut Reader<'_>, big_x: u32, f: u32, b: u32) -> Res<V> {
    r.expect_zeros(16, "pmark range 16 zero")?;
    r.u32()?;
    let mut appearance = false;
    if r.eq(r.p, &[1, 0, 0, 0]) && at_obj(r, r.p, 8) {
        // u32 `1`, an identifier and an object (the appearance) in place of
        // the zero bytes and hops, then zero bytes up to the next object.
        r.skip(4);
        let pid = r.u32()?;
        let object = r.ptr(None)?;
        if let Some(next) = object_after_zeros(r, r.p, PMARK_GROUP_REACH) {
            r.p = next;
            return Ok(V::List(vec![
                V::from("range"),
                V::from(big_x),
                V::from(f),
                V::from(b),
                V::from(pid),
                V::from(object),
            ]));
        }
        let Some(z) = (0..=PMARK_GROUP_REACH).find(|&z| {
            r.zeros(r.p, z)
                && r.p
                    .checked_add(z)
                    .is_some_and(|at| r.pu32(at).is_ok_and(|n| (1..=PMARK_FACES).contains(&n)))
                && r.p
                    .checked_add(z)
                    .and_then(|at| at.checked_add(4))
                    .is_some_and(|at| objat(r, at))
        }) else {
            return Err(bad(format!("pmark range object tail at +{}", r.p)));
        };
        // Zero bytes and the hop count after the appearance: the hops and references follow.
        r.skip(z);
        appearance = true;
    }
    if !appearance && r.zeros(r.p, 30) {
        r.skip(30);
    } else if !appearance {
        let mut z = r.zero_run(r.p, 30);
        z &= !1_usize;
        let nh = if z >= RANGE_HOPS_LEAD {
            let nh_at = add_or(r.p, z, "pmark range hop count offset")?;
            r.pu32(nh_at)?
        } else {
            0
        };
        if !(0 < nh
            && nh <= PMARK_FACES
            && r.p
                .checked_add(z)
                .and_then(|at| at.checked_add(4))
                .is_some_and(|at| objat(r, at)))
        {
            r.expect_zeros(30, "pmark range 30 zero")?;
        }
        r.skip(z);
    }
    if r.eq(r.p, &[0, 0]) && at_class_ok(r, r.p, 2, &["moCompFeature_c"]) {
        return Ok(V::List(vec![
            V::from("range"),
            V::from(big_x),
            V::from(f),
            V::from(b),
            V::from(0_u32),
            V::from(0_u32),
        ]));
    }
    if objat(r, r.p) || (r.zeros(r.p, 2) && at_obj(r, r.p, 2)) {
        if !objat(r, r.p) {
            r.skip(2);
        }
        return Ok(V::List(vec![
            V::from("range"),
            V::from(big_x),
            V::from(f),
            V::from(b),
        ]));
    }
    if at_eq(r, r.p, 4, &[1, 0, 0, 0]) && at_class_ok(r, r.p, 8, DISPLAY) {
        // An identifier and u32 `1` before the owner's display objects.
        let id = r.u32()?;
        r.skip(4);
        return Ok(V::List(vec![
            V::from("range"),
            V::from(big_x),
            V::from(f),
            V::from(b),
            V::from(id),
        ]));
    }
    if r.pu32(r.p).is_ok_and(|k| k > PMARK_FACES) {
        // No hop count: the owner's values follow the zero bytes.
        return Ok(V::List(vec![
            V::from("range"),
            V::from(big_x),
            V::from(f),
            V::from(b),
        ]));
    }
    let mut hops = 0_u32;
    let mut refs = 0_u32;
    // A part of `swVersion` 10000 can write the face list at once, with no hop and reference counts (EV-53).
    let counted = !isclass(r, r.p, &["suObList"])?;
    if counted {
        let k = r.u32()?;
        for _ in 0..k {
            r.ptr(None)?;
            hops = hops.checked_add(1).ok_or_else(|| bad("pmark hop count"))?;
            if r.eq(r.p, &[0, 0, 0xff, 0xfe, 0xff]) {
                r.skip(2);
                r.cstring()?;
            }
        }
        let k = skip_counted_ptrs(r, u16::MAX, "pmark ref count")?;
        refs = refs
            .checked_add(u32::from(k))
            .ok_or_else(|| bad("pmark ref count"))?;
    }
    let second = (0..=PMARK_GROUP_REACH).find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|at| r.pu32(at).is_ok_and(|n| (1..=PMARK_FACES).contains(&n)))
            && r.p
                .checked_add(z)
                .and_then(|at| at.checked_add(4))
                .is_some_and(|at| objat(r, at))
    });
    if let Some(z) = second {
        r.skip(z);
        let k = r.u32()?;
        for _ in 0..k {
            r.ptr(None)?;
            hops = hops.checked_add(1).ok_or_else(|| bad("pmark hop count"))?;
        }
        let k = skip_counted_ptrs(r, u16::MAX, "pmark ref count")?;
        refs = refs
            .checked_add(u32::from(k))
            .ok_or_else(|| bad("pmark ref count"))?;
    }
    let mut items = Vec::new();
    if r.zeros(r.p, 2) && r.p.checked_add(2).is_some_and(|at| pmark_items_at(r, at)) {
        r.skip(2);
    }
    if pmark_items_at(r, r.p) {
        // A counted list of items (a face blend's item pairs) after u16 `0`.
        let count = r.u16()?;
        items = ptrs(r, usize::from(count))?;
    }
    if isclass(r, r.p, &["suObList"])? {
        r.ptr(None)?;
    } else if let Some(z) = (0..=RANGE_VERSION_LEAD).step_by(2).find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|at| isver(r, at) && at_zeros(r, at, 4, 4) && at_obj(r, at, 8))
    }) {
        // Zero bytes, the version and u32 `0` before the next object.
        r.skip(z.checked_add(8).ok_or_else(|| bad("pmark range skip"))?);
    } else if !r.zeros(r.p, 2) && objat(r, r.p) {
    } else if r.zeros(r.p, 2) && !r.zeros(r.p, 6) && at_obj(r, r.p, 2) {
        // u16 `0` before the next object.
        r.skip(2);
    } else if ver_or(r, 99999) >= 13000 {
        r.expect_zeros(6, "pmark range 6 zero")?;
    }
    Ok(V::List(vec![
        V::from("range"),
        V::from(big_x),
        V::from(f),
        V::from(b),
        V::from(hops),
        V::from(refs),
        V::from(items),
    ]))
}

const FACE_BLEND_HOPS: u32 = 8;

/// Where a face blend fillet's item list starts when, after `z` zero bytes at `at`, a u32 count
/// and that many back-references (a u16 index, or `ff 7f` and a u32 index) stand, then an optional
/// u16 `0` and the counted items.
fn face_blend_items_at(r: &Reader<'_>, at: usize, lead: usize) -> Option<usize> {
    if !r.zeros(at, lead) {
        return None;
    }
    let hops = r
        .pu32(at.checked_add(lead)?)
        .ok()
        .filter(|count| (1..=FACE_BLEND_HOPS).contains(count))?;
    let mut cursor = at.checked_add(lead)?.checked_add(4)?;
    for _ in 0..hops {
        r.back_ref_at(cursor)?;
        cursor = r.tag_end(cursor);
    }
    if pmark_items_at(r, cursor) {
        Some(cursor)
    } else {
        let next = cursor.checked_add(2)?;
        (r.zeros(cursor, 2) && pmark_items_at(r, next)).then_some(next)
    }
}

fn pmark_items_at(r: &Reader<'_>, at: usize) -> bool {
    r.pu16(at).is_ok_and(|n| (1..=PMARK_ITEMS).contains(&n)) && at_obj(r, at, 2)
}

const FILLET_OPTION_HEAD: [u8; 4] = [1, 0, 0, 1];
/// The offset of the option block's two f64 values.
const FILLET_OPTION_VALUES: usize = 24;
const FILLET_OPTION_REACH: usize = 128;

const PMARK_ITEMS: u16 = 64;
const PMARK_GROUP_REACH: usize = 64;

/// The zero bytes of an in-place mark record before its identifier: u16 `0`,
/// the zero flag word, and the zero form's 32 bytes up to that identifier.
const INPLACE_PMARK_ZEROS: usize = 38;
/// The bytes of that lead before the zero form's own fields: u16 `0` and
/// the flag word.
const INPLACE_PMARK_HEAD: usize = 6;
const INPLACE_PMARK_PAIRS: usize = 64;

/// Whether an in-place mark record stands at `at`: `INPLACE_PMARK_ZEROS`
/// zero bytes, a little-endian u32 identifier, an optional little-endian
/// u32 count and that many pairs of u32, then a little-endian u32 face count
/// and a `moCompFace_c`; or a faceless record ([`inplace_bare_pmark_end`]).
fn inplace_pmark_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    if inplace_bare_pmark_end(r, at).is_some() {
        return Ok(true);
    }
    if !r.zeros(at, INPLACE_PMARK_ZEROS) {
        return Ok(false);
    }
    let faces_at = |count_at: usize| -> Res<bool> {
        Ok(r.pu32(count_at)
            .is_ok_and(|n| (1..=PMARK_FACES).contains(&n))
            && at_class_ok(r, count_at, 4, &["moCompFace_c"]))
    };
    let count_at = at
        .checked_add(INPLACE_PMARK_ZEROS + 4)
        .ok_or_else(|| bad("inplace pmark offset"))?;
    if faces_at(count_at)? {
        return Ok(true);
    }
    match r.pu32(count_at).map(usize::try_from) {
        Ok(Ok(pairs @ 1..=INPLACE_PMARK_PAIRS)) => {
            let next = pairs
                .checked_mul(8)
                .and_then(|n| n.checked_add(4))
                .and_then(|n| count_at.checked_add(n))
                .ok_or_else(|| bad("inplace pmark pairs offset"))?;
            faces_at(next)
        }
        _ => Ok(false),
    }
}

const PMARK_ZERO_LEAD: usize = 12;
const PMARK_ENTRIES: u32 = 4096;
/// The zero bytes that close a faceless mark record after its u32 `0`; the short form writes ten.
const PMARK_CLOSE_ZEROS: usize = 14;
const PMARK_SHORT_CLOSE_ZEROS: usize = 10;
/// The first `swVersion` whose mark record's zero form closes with fourteen zero bytes after its
/// GUID count; below it the form closes with ten, or with fourteen where ten end at no object.
const PMARK_LONG_CLOSE_VERSION: u32 = 7000;

/// Where the two identifier lists of an in-place mark record at `at` end: u16 `0`, the zero flag
/// word, twelve bytes whose last eight are zero, then two lists, each a little-endian u32 count
/// *c*, *c* pairs of u32 and u32 `0`.
fn inplace_pmark_lists_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let mut q = at.checked_add(INPLACE_PMARK_HEAD + PMARK_ZERO_LEAD)?;
    if !(r.zeros(at, INPLACE_PMARK_HEAD) && r.zeros(q.checked_sub(8)?, 8)) {
        return None;
    }
    for _ in 0..2 {
        let c = usize::try_from(r.pu32(q).ok()?)
            .ok()
            .filter(|&c| c <= INPLACE_PMARK_PAIRS)?;
        q = q.checked_add(4)?.checked_add(c.checked_mul(8)?)?;
        if !r.zeros(q, 4) {
            return None;
        }
        q = q.checked_add(4)?;
    }
    Some(q)
}

/// Where a mark record's entry list at `at` ends: a little-endian u32 count *n* and *n* entries,
/// each a u32 identifier and a u32 word; a word of i32 `-1` is followed by u32 `1`, a u32 count and
/// that many u32. A list with entries ends with u32 `0`.
fn pmark_entries_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let n = r.pu32(at).ok().filter(|&n| n <= PMARK_ENTRIES)?;
    let mut q = at.checked_add(4)?;
    for _ in 0..n {
        let word = r.pu32(q.checked_add(4)?).ok()?;
        q = q.checked_add(8)?;
        if word == u32::MAX {
            let words = r
                .pu32(q.checked_add(4)?)
                .ok()
                .filter(|&w| w <= PMARK_ENTRY_WORDS)?;
            q = q
                .checked_add(8)?
                .checked_add(usize::try_from(words).ok()?.checked_mul(4)?)?;
        }
    }
    if n != 0 {
        if !r.zeros(q, 4) {
            return None;
        }
        q = q.checked_add(4)?;
    }
    Some(q)
}

/// Where a faceless in-place mark record at `at` ends at the next object. After its identifier
/// lists, a u32 lists word and a u32 identifier, it writes the entry list, u32 `0` and fourteen
/// or ten zero bytes; or, when the lists word is `1`, a GUID `CString` and fourteen zero bytes.
fn inplace_bare_pmark_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    let lists = inplace_pmark_lists_end(r, at)?;
    if let Some(end) = guid_pairs::pairs_end(r, lists) {
        return Some(end);
    }
    let body = lists.checked_add(8)?;
    r.pu32(lists).ok().filter(|&w| w <= 1)?;
    let close = pmark_entries_end(r, body)?;
    if !r.zeros(close, 4) {
        return None;
    }
    let z_start = close.checked_add(4)?;
    [PMARK_CLOSE_ZEROS, PMARK_SHORT_CLOSE_ZEROS]
        .into_iter()
        .filter_map(|z| z_start.checked_add(z).map(|end| (z, end)))
        .find(|&(z, end)| r.zeros(z_start, z) && objat(r, end))
        .map(|(_, end)| end)
}

/// Reads a mark record's counted entry list; keeps each entry's values when `keep` is true.
fn read_pmark_entries(r: &mut Reader<'_>, keep: bool) -> Res<(u32, Vec<V>)> {
    let count = r.u32()?;
    if count > PMARK_ENTRIES {
        return Err(bad("pmark entry count"));
    }
    let mut entries = Vec::new();
    for _ in 0..count {
        let entry = r.u32()?;
        let word = r.u32()?;
        let mut values = if keep {
            vec![V::from(entry), V::from(word)]
        } else {
            Vec::new()
        };
        if word == u32::MAX {
            // A u32 `1`, a count and that many u32.
            let first = r.u32()?;
            let words = r.u32()?;
            if words > PMARK_ENTRY_WORDS {
                return Err(bad("pmark entry word count"));
            }
            if keep {
                values.push(V::from(first));
            }
            for _ in 0..words {
                let value = r.u32()?;
                if keep {
                    values.push(V::from(value));
                }
            }
        }
        if keep {
            entries.push(V::List(values));
        }
    }
    Ok((count, entries))
}

fn inplace_bare_pmark(r: &mut Reader<'_>, end: usize) -> Res<V> {
    r.skip(INPLACE_PMARK_HEAD + PMARK_ZERO_LEAD);
    let mut lists = Vec::new();
    for _ in 0..2 {
        let c = r.u32()?;
        let mut pairs = Vec::new();
        for _ in 0..c {
            pairs.push(V::List(vec![V::from(r.u32()?), V::from(r.u32()?)]));
        }
        r.skip(4);
        lists.push(V::List(pairs));
    }
    let word = r.u32()?;
    let id = r.u32()?;
    let mut n = V::map([
        ("lists", V::List(lists)),
        ("lists word", V::from(word)),
        ("id", V::from(id)),
    ]);
    if r.eq(r.p, &STRING_MARKER) {
        n.set("guid", V::Str(r.cstring()?));
    } else {
        let (_, entries) = read_pmark_entries(r, true)?;
        n.set("entries", V::List(entries));
    }
    r.p = end;
    Ok(n)
}

/// A mark record written in place: u16 `0` in place of the class tag and the
/// first u32, a zero flag word, and the fields of the zero form
/// (`pmark_zero`).
fn inplace_pmark(r: &mut Reader<'_>) -> Res<V> {
    if let Some(end) = inplace_bare_pmark_end(r, r.p) {
        return inplace_bare_pmark(r, end);
    }
    r.skip(INPLACE_PMARK_HEAD);
    pmark_zero(r, 0)
}

const GUID_CHARS: u8 = 36;

/// Whether the bytes just before the reader's position are a GUID `CString`.
fn after_guid(r: &Reader<'_>) -> bool {
    let Some(len) = STRING_MARKER
        .len()
        .checked_add(1_usize)
        .and_then(|n| n.checked_add(2_usize.checked_mul(usize::from(GUID_CHARS))?))
    else {
        return false;
    };
    r.p.checked_sub(len).is_some_and(|start| {
        r.eq(start, &STRING_MARKER)
            && at_byte_ok(r, start, STRING_MARKER.len(), |n| n == GUID_CHARS)
    })
}

fn pmark_zero(r: &mut Reader<'_>, big_x: u32) -> Res<V> {
    let z12 = r.slice(r.p, 12);
    if z12.len() < 12 || z12[4..] != [0; 8] {
        return Err(bad("pmark 32 zero"));
    }
    r.skip(12);
    let listed = !(r.zeros(r.p, 4) && at_obj(r, r.p, 8));
    for _ in 0..if listed { 2 } else { 0 } {
        let c1 = r.u32()?;
        if c1 > MARK_PAIRS {
            return Err(bad("pmark 32 zero"));
        }
        for _ in 0..c1 {
            r.u32()?;
            r.u32()?;
        }
        r.expect_zeros(4, "pmark list end 0")?;
    }
    let lists_word = r.u32()?;
    if lists_word > 1 {
        return Err(bad(format!("pmark lists word {lists_word} at +{}", r.p)));
    }
    let pid_at = r.p;
    let pid = r.u32()?;
    let mut pairs = Vec::new();
    if surface_pairs_at(r, pid_at, false).is_some() {
        // Optional zero bytes, a count and that many identifier pairs before the object.
        let k = r.u32()?;
        for _ in 0..k {
            pairs.push(V::List(vec![V::from(r.u32()?), V::from(r.u32()?)]));
        }
        if let Some(n) = pairs_tail_words(r, r.p, false) {
            for _ in 0..n {
                pairs.push(V::from(r.u32()?));
            }
        } else {
            while !objat(r, r.p) && r.zeros(r.p, 2) {
                r.skip(2);
            }
        }
    }
    let w2 = r.pu16(add_or(r.p, 4, "pmark w2 offset")?)?;
    if !tagword(r.pu16(r.p)?)
        && r.pu32(r.p)? < 1_000_000
        && tagword(w2)
        && r.p.checked_add(8).is_some_and(|at| !r.ffs(at, 4))
        && at_obj(r, r.p, 4)
    {
        r.u32()?;
    }
    let obj_kind: &str = if tagword(r.pu16(r.p)?) {
        let mut obj = r.ptr(None)?;
        // A face can read the u16 and the GUID after it as its own end.
        while after_guid(r) && objat(r, r.p) {
            obj = r.ptr(None)?;
        }
        if !after_guid(r) {
            r.u16()?;
        }
        while r
            .cstring_end(r.p)
            .is_some_and(|end| r.pu16(end).is_ok_and(tagword))
        {
            r.cstring()?;
            obj = r.ptr(None)?;
            while after_guid(r) && objat(r, r.p) {
                obj = r.ptr(None)?;
            }
            if !after_guid(r) {
                r.u16()?;
            }
        }
        if r.eq(r.p, &STRING_MARKER) {
            r.cstring()?;
        }
        if r.zeros(r.p, 2)
            && r.p
                .checked_add(2)
                .is_some_and(|at| r.pu32(at).is_ok_and(|n| (1..=PMARK_FACES).contains(&n)))
            && at_obj(r, r.p, 6)
        {
            // u16 `0`, a face count and that many faces, as in the entry form.
            r.skip(2);
            pmark_faces(r)?;
        }
        obj.kind()
    } else {
        let (n, _) = read_pmark_entries(r, false)?;
        if n != 0 && !r.zeros(r.p, 4) && at_obj(r, r.p, 4) {
            pmark_faces(r)?;
        } else if n != 0 {
            r.expect_zeros(4, "pmark list u32 0")?;
        }
        "n"
    };
    let mut g_at = r.p;
    let mut g = r.u32()?;
    if g == 0
        && r.zeros(r.p, 2)
        && r.p
            .checked_add(2)
            .is_some_and(|at| r.pu32(at).is_ok_and(|n| (1..=PMARK_GUIDS).contains(&n)))
        && at_eq(r, r.p, 10, &STRING_MARKER)
    {
        // u16 `0` before the GUID count.
        r.skip(2);
        g_at = r.p;
        g = r.u32()?;
    }
    if g == 0 {
        let tail_word = if r.eq(r.p, &[1, 0, 0, 0]) && at_zeros(r, r.p, 4, 10) && at_obj(r, r.p, 14)
        {
            // u32 `1` and ten zero bytes in place of the fourteen.
            r.u32()?
        } else if let Some((refs, end)) = pmark_close_refs_at(r, r.p) {
            r.p = end;
            let refs = refs.into_iter().map(V::from).collect();
            return Ok(V::map([("close_refs", V::List(refs))]));
        } else if ver_or(r, u32::MAX) < PMARK_LONG_CLOSE_VERSION {
            let short_end = add_or(r.p, PMARK_SHORT_CLOSE_ZEROS, "pmark short close offset")?;
            if !(short_end == r.len() || objat(r, short_end))
                && r.zeros(r.p, PMARK_CLOSE_ZEROS)
                && at_obj(r, r.p, PMARK_CLOSE_ZEROS)
            {
                // A file of this band that closes with the later form: fourteen zero bytes,
                // where ten leave neither the end of the stream nor an object.
                r.skip(PMARK_CLOSE_ZEROS - PMARK_SHORT_CLOSE_ZEROS);
            }
            0
        } else {
            r.expect_zeros(4, "pmark 14 zero")?;
            0
        };
        r.expect_zeros(10, "pmark 14 zero")?;
        return Ok(V::List(vec![
            V::from("zero"),
            V::from(big_x),
            V::from(pid),
            V::List(pairs),
            V::from(obj_kind),
            V::from(lists_word),
            V::from(tail_word),
        ]));
    }
    if (1..=PMARK_GUIDS).contains(&g) {
        let mut guid = String::new();
        let mut entries = Vec::new();
        for _ in 0..g {
            let id = r.u32()?;
            guid = r.cstring()?;
            entries.push(V::List(vec![V::from(id), V::from(guid.clone())]));
        }
        if let Some((refs, end)) = pmark_close_refs_at(r, r.p) {
            r.p = end;
            let refs = refs.into_iter().map(V::from).collect();
            return Ok(V::List(vec![
                V::from("guid"),
                V::from(big_x),
                V::from(guid),
                V::List(entries),
                V::from(0_u32),
                V::List(refs),
            ]));
        }
        let tail_word = if r.eq(r.p, &[1, 0, 0, 0]) && at_zeros(r, r.p, 4, 10) && at_obj(r, r.p, 14)
        {
            // u32 `1` and ten zero bytes in place of the zero bytes.
            let word = r.u32()?;
            r.skip(10);
            word
        } else {
            let z = r.zero_run(r.p, 16);
            if z < 12 {
                return Err(bad(format!("pmark guid zeros at +{}", r.p)));
            }
            r.skip(14);
            0_u32
        };
        return Ok(V::List(vec![
            V::from("guid"),
            V::from(big_x),
            V::from(guid),
            V::List(entries),
            V::from(tail_word),
        ]));
    }
    if let Some(word) = mark_word_guid::word_guid_at(r, g_at) {
        // u16 `0`, a word, ten zero bytes and the GUID, then the next object.
        r.p = add_or(
            g_at,
            mark_word_guid::WORD_GUID_LEAD,
            "pmark word guid offset",
        )?;
        let guid = r.cstring()?;
        if objat(r, r.p) {
            return Ok(V::List(vec![
                V::from("guid"),
                V::from(big_x),
                V::from(guid),
                V::List(Vec::new()),
                V::from(word),
            ]));
        }
    }
    Err(bad(format!("pmark g {g} at +{}", r.p)))
}

/// A mark record's face list: a little-endian u32 count and that many faces,
/// each a face object, a u16 and an optional `CString`.
fn pmark_faces(r: &mut Reader<'_>) -> Res<()> {
    let faces = r.u32()?;
    if faces > PMARK_FACES {
        return Err(bad("pmark face count"));
    }
    for _ in 0..faces {
        r.ptr(None)?;
        if after_guid(r) {
            // The face read the u16 and the `CString` as its own end.
            continue;
        }
        r.u16()?;
        if r.eq(r.p, &STRING_MARKER) {
            r.cstring()?;
        }
    }
    Ok(())
}

const FILLET_BEFORE_FF_GAP: usize = 1024;
const FILLET_BEFORE_FF_REACH: usize = 1 << 20;

/// Reads a fillet's values and objects up to its eight `ff` bytes: each object through its rule, the
/// bytes between them as they stand.
fn fillet_values_before_ff(r: &mut Reader<'_>) -> Res<V> {
    let limit =
        r.p.checked_add(FILLET_BEFORE_FF_REACH)
            .map_or(r.len(), |end| end.min(r.len()));
    let mut parts = Vec::new();
    while !r.ffs(r.p, 8) {
        if r.p >= limit {
            return Err(bad(format!("fillet ff block reach at +{}", r.p)));
        }
        if objat(r, r.p) {
            parts.push(V::from(r.ptr(None)?));
            continue;
        }
        let gap_end =
            r.p.checked_add(FILLET_BEFORE_FF_GAP)
                .map_or(limit, |end| end.min(limit));
        let start = add_or(r.p, 1, "fillet ff offset")?;
        let Some(next) = (start..gap_end).find(|&q| objat(r, q) || r.ffs(q, 8)) else {
            return Err(bad(format!("fillet ff block at +{}", r.p)));
        };
        let len = next
            .checked_sub(r.p)
            .ok_or_else(|| bad("fillet ff length"))?;
        parts.push(V::Bytes(r.slice(r.p, len).to_vec()));
        r.jump(next)?;
    }
    Ok(V::List(parts))
}

pub(crate) const FILLET_END: [u8; 40] = [
    0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x52, 0x00, 0x00, 0x19, 0x00, //
    0x00, 0x00, 0x2d, 0x5b, 0x00, 0x00, 0xb7, 0x58, 0x00, 0x00, 0xd1, 0x59, //
    0x00, 0x00, //
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

pub(crate) const PMARK: &[&str] = &["moPMarkRecord_c"];
/// The most u32 an entry of a mark record's list counts after its i32 `-1`.
const PMARK_ENTRY_WORDS: u32 = 64;
const PMARK_FACES: u32 = 4096;
pub(crate) const SUOBLIST: &[&str] = &["suObList"];
pub(crate) const EF: &[&str] = &["moCompEdge_c", "moCompFace_c"];
pub(crate) const BLOB_MARK: [u8; 4] = [0x23, 0x1d, 0xd5, 0x71];

pub(crate) fn list(values: Vec<V>) -> V {
    V::List(values)
}

/// The bytes of a two-handle run before its version: two i32 `-12345` and
/// u32 `0`.
pub(crate) const TWO_HANDLE_RUN: usize = 12;

/// Whether a two-handle run (two i32 `-12345`, u32 `0` and a version) starts
/// at `at`.
pub(crate) fn two_handle_at(r: &Reader<'_>, at: usize) -> bool {
    r.eq(at, &M12345[..8])
        && at_zeros(r, at, 8, 4)
        && at.checked_add(TWO_HANDLE_RUN).is_some_and(|p| isver(r, p))
}

fn zff_twelve(f: usize, t: usize) -> Vec<u8> {
    let mut out = vec![0; 12];
    out.extend(std::iter::repeat_n(0xff, f));
    out.extend(std::iter::repeat_n(0, t));
    out
}

pub(crate) fn ptrs(r: &mut Reader<'_>, n: usize) -> Res<Vec<Ptr>> {
    let mut out = Vec::new();
    for _ in 0..n {
        out.push(r.ptr(None)?);
    }
    Ok(out)
}

pub(crate) fn counted_ptrs(r: &mut Reader<'_>, max: u16, what: &str) -> Res<Vec<Ptr>> {
    let count = r.u16()?;
    if count > max {
        return Err(bad(what));
    }
    ptrs(r, usize::from(count))
}

pub(crate) fn skip_counted_ptrs(r: &mut Reader<'_>, max: u16, what: &str) -> Res<u16> {
    let count = r.u16()?;
    if count > max {
        return Err(bad(what));
    }
    for _ in 0..count {
        r.ptr(None)?;
    }
    Ok(count)
}

const READ_VALUES_PREALLOC_CAP: usize = 1024;

pub(crate) fn read_values<'a, T: Into<V>>(
    r: &mut Reader<'a>,
    n: usize,
    mut read: impl FnMut(&mut Reader<'a>) -> Res<T>,
) -> Res<Vec<V>> {
    let mut out = Vec::with_capacity(n.min(READ_VALUES_PREALLOC_CAP));
    for _ in 0..n {
        out.push(read(r)?.into());
    }
    Ok(out)
}

pub(crate) fn f64s(r: &mut Reader<'_>, n: usize) -> Res<Vec<V>> {
    read_values(r, n, Reader::f64)
}

pub(crate) fn u32s(r: &mut Reader<'_>, n: u32) -> Res<Vec<V>> {
    read_values(
        r,
        usize::try_from(n).map_err(|_| bad("u32 count"))?,
        Reader::u32,
    )
}

fn hd_x_is_1(hd: &V) -> bool {
    hd.get("x").as_int() == Some(1)
}

fn len_v(n: usize) -> Res<V> {
    let n = i64::try_from(n).map_err(|_| bad("count exceeds i64"))?;
    Ok(V::Int(n))
}

/// The most zero bytes before the view of a detail folder.
const DETAIL_FOLDER_ZEROS: usize = 64;
const BASE_FLANGE_REFERENCE_AT: usize = 14;

const PLACEMENT_GAPS: [usize; 3] = [40, 44, 48];

pub(crate) fn ppdd(r: &mut Reader<'_>) -> Res<V> {
    r.u32()?;
    r.st.core.featdim.push(true);
    let p = r.ptr(None);
    r.st.core.featdim.pop();
    let p = p?;
    if p.is_ref() {
        let reach = add_or(r.p, 1200, "feature dim reach overflow")?;
        let Some(j) = r.find(&STRING_MARKER, r.p, reach) else {
            return Err(bad("feature dim (back-reference): no placement"));
        };
        r.skip(j.checked_sub(r.p).ok_or_else(|| bad("feature dim skip"))?);
        placement(r)?;
    }
    Ok(V::from(p))
}

const PATTERN_INSTANCE_LIMIT: u32 = 4096;

/// The bytes between a fillet's null mark record and the sixteen zero bytes
/// of the range that stands in for it.
const FILLET_RANGE_LEAD: usize = 12;

/// Whether a fillet's null mark record is followed at `at` by the range's
/// identifier, u32 `1`, a second identifier (the first one or another) and
/// sixteen zero bytes.
fn fillet_identifiers_at(r: &Reader<'_>, at: usize) -> bool {
    let Ok(id) = r.pu32(at) else {
        return false;
    };
    id != 0
        && at_pu32_ok(r, at, 4, |one| one == 1)
        && at_pu32_ok(r, at, 8, |second| second != 0)
        && at_zeros(r, at, 12, 16)
}

pub(crate) fn lists_lead(r: &mut Reader<'_>) -> Res<()> {
    let z = r.zero_run(r.p, 16);
    if 0 < z && z < 16 {
        if let Some(at) = r.p.checked_add(z) {
            if isclass(r, at, SUOBLIST)? {
                r.skip(z);
            }
        }
    }
    Ok(())
}

const FILLET_LIST_GAP: usize = 32;

const FILLET_TABLE_LEAD: usize = 10;
const FILLET_TABLE_LIMIT: u32 = 65_536;

const FILLET_HEAD_BYTES: usize = 56;
const FILLET_ITEMS_LEAD: usize = 8;
const FILLET_HEAD_REACH: usize = 256;
const FILLET_REP_LIMIT: u16 = 64;

pub(crate) fn rep_declared_at(r: &Reader<'_>, at: usize) -> bool {
    super::refs::hop_at(r, at)
}

pub(crate) fn fillet(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "Fillet_c")?;
    let reps = r.pu16(r.p)?;
    r.skip(2);
    let mut blend = false;
    if (1..=FILLET_REP_LIMIT).contains(&reps) && rep_declared_at(r, r.p) {
        // A u16 count of surface identity objects, then the objects.
        for _ in 0..reps {
            let rep = r.ptr(None)?;
            blend |= rep.obj_class() == Some("moFaceBlendSurfIdRep_c");
        }
    }
    let edges = r.pu16(r.p)?;
    let mark = blend
        && (edges == 0
            || ((1..=FILLET_REP_LIMIT).contains(&edges)
                && r.p.checked_add(2).is_some_and(|p| rep_declared_at(r, p))))
        && find_in(r.p, FILLET_HEAD_REACH, |q| {
            isclass(r, q, PMARK).unwrap_or(false)
        })
        .is_some();
    if mark {
        // A face blend's edge identity objects (zero or more) after its face identity objects,
        // then values and counted back-reference lists up to the mark record.
        r.skip(2);
        for _ in 0..edges {
            r.ptr(None)?;
        }
        let Some(at) = find_in(r.p, FILLET_HEAD_REACH, |q| {
            isclass(r, q, PMARK).unwrap_or(false)
        }) else {
            return Err(bad(format!("face blend fillet mark record at +{}", r.p)));
        };
        let head_len = at
            .checked_sub(r.p)
            .ok_or_else(|| bad("face blend head span"))?;
        n.set("head", V::Bytes(r.slice(r.p, head_len).to_vec()));
        r.jump(at)?;
    } else if (1..=FILLET_REP_LIMIT).contains(&edges)
        && r.p.checked_add(2).is_some_and(|p| rep_declared_at(r, p))
    {
        // The u16 that opens the 56 bytes counts edge identity objects, which follow it.
        r.skip(2);
        for _ in 0..edges {
            r.ptr(None)?;
        }
        r.skip(const { FILLET_HEAD_BYTES - 2 });
    } else {
        r.skip(FILLET_HEAD_BYTES);
    }
    if r.ptr(Some(PMARK))?.is_null()
        && (r.zeros(r.p, const { FILLET_RANGE_LEAD + 16 }) || fillet_identifiers_at(r, r.p))
    {
        r.skip(FILLET_RANGE_LEAD);
        pmark_range(r, 0, 0, 0)?;
    }
    if mark {
        if let Some((z, items)) = (0..=FILLET_ITEMS_LEAD)
            .find_map(|z| face_blend_items_at(r, r.p, z).map(|items| (z, items)))
        {
            // A u32 count and that many hops written as back-references (an optional u16 `0`
            // after them), then the face blend's item pairs.
            let skip = z
                .checked_add(4)
                .ok_or_else(|| bad("face blend items skip"))?;
            r.skip(skip);
            r.p = items;
            let count = r.u16()?;
            n.set("items", V::from(ptrs(r, usize::from(count))?));
        }
    }
    lists_lead(r)?;
    let mut lists: Vec<Ptr> = Vec::new();
    loop {
        if !isclass(r, r.p, SUOBLIST)? {
            if !lists.is_empty() && isclass(r, r.p, &["moCompFace_c"])? {
                lists.push(r.ptr(None)?);
                if r.eq(r.p, &[0, 0]) && at_class(r, r.p, 2, SUOBLIST)? {
                    r.skip(2);
                }
                continue;
            }
            break;
        }
        lists.push(r.ptr(None)?);
    }
    if r.eq(r.p, &VAR_FILLET_LISTS_LEAD) && at_class(r, r.p, VAR_FILLET_LISTS_LEAD.len(), SUOBLIST)?
    {
        // A variable fillet: after its dimension lists, these bytes, its
        // edge lists and the head of the end block, with no `ff` block.
        r.skip(VAR_FILLET_LISTS_LEAD.len());
        var_fillet_end(r)?;
        return Ok(n);
    }
    let mut z = r.zero_run(r.p, FILLET_LIST_GAP);
    if 1 < z
        && r.p
            .checked_add(z)
            .map(|p| isclass(r, p, SUOBLIST))
            .transpose()?
            == Some(false)
        && z.checked_sub(1)
            .and_then(|zm1| r.p.checked_add(zm1))
            .map(|p| isclass(r, p, SUOBLIST))
            .transpose()?
            == Some(true)
    {
        // The list's class tag opens with a zero byte.
        if let Some(prev) = z.checked_sub(1) {
            z = prev;
        }
    }
    if 0 < z && z < FILLET_LIST_GAP && at_class(r, r.p, z, SUOBLIST)? {
        // A face fillet's empty lists after zero bytes, in place of u32 `1`,
        // u32 `0` and the lists.
        r.skip(z);
        while isclass(r, r.p, SUOBLIST)? {
            r.ptr(None)?;
        }
    } else if r.zeros(r.p, FILLET_TABLE_LEAD)
        && r.p.checked_add(FILLET_TABLE_LEAD).is_some_and(|p| {
            r.pu32(p)
                .is_ok_and(|n| (2..=FILLET_TABLE_LIMIT).contains(&n))
        })
        && at_obj(r, r.p, const { FILLET_TABLE_LEAD + 4 })
    {
        r.skip(FILLET_TABLE_LEAD);
        let n = r.u32()?;
        for _ in 0..n {
            r.ptr(None)?;
        }
        skip_counted_ptrs(r, u16::MAX, "fillet list count")?;
        let z = r.zero_run(r.p, FILLET_LIST_GAP);
        if z < FILLET_LIST_GAP && at_class(r, r.p, z, SUOBLIST)? {
            r.skip(z);
        }
        while isclass(r, r.p, SUOBLIST)? {
            r.ptr(None)?;
        }
        r.u32()?;
        r.u32()?;
        r.ptr(Some(SUOBLIST))?;
        r.expect_bytes(&[0, 0], "fillet u16 0 after the surface table")?;
        r.ptr(Some(SUOBLIST))?;
    } else if let Some(z) = (0..=FILLET_LIST_GAP)
        .step_by(2)
        .find(|&z| r.zeros(r.p, z) && at_class_ok(r, r.p, z, EF))
    {
        // No lists: zero bytes and the edges and faces follow.
        if let Some(skip) = z.checked_sub(2) {
            r.skip(skip);
        }
    } else {
        r.u32()?;
        r.u32()?;
        r.ptr(Some(SUOBLIST))?;
        if !isclass(r, r.p, SUOBLIST)? {
            // An optional u16 `0` between the two lists.
            r.expect_bytes(&[0, 0], "fillet u16 0")?;
        }
        r.ptr(Some(SUOBLIST))?;
    }
    loop {
        let w = r.pu16(r.p)?;
        if w < 256 && at_class(r, r.p, 2, EF)? {
            r.skip(2);
            continue;
        }
        if r.zeros(r.p, 62)
            && r.p
                .checked_add(62)
                .map(|p| r.pu16(p))
                .transpose()?
                .is_some_and(|w| w < 256)
            && at_class(r, r.p, 64, EF)?
        {
            r.skip(62);
            continue;
        }
        if isclass(r, r.p, EF)? || isclass(r, r.p, DISPLAY)? {
            r.ptr(None)?;
            continue;
        }
        let z = r.zero_run(r.p, FILLET_LIST_GAP);
        if z < FILLET_LIST_GAP && at_class(r, r.p, z, SUOBLIST)? {
            r.skip(z);
            r.ptr(None)?;
            continue;
        }
        if z < FILLET_LIST_GAP
            && r.p.checked_add(z).map(|p| r.byte(p)).transpose()? == Some(1)
            && r.p
                .checked_add(z)
                .and_then(|p| p.checked_add(1))
                .map(|p| isclass(r, p, SUOBLIST))
                .transpose()?
                == Some(true)
        {
            // Zero bytes and a flag byte `1` before a list.
            let skip = z
                .checked_add(1)
                .ok_or_else(|| bad("fillet list flag skip"))?;
            r.skip(skip);
            r.ptr(None)?;
            continue;
        }
        if r.pu32(r.p)? <= 1 && at_zeros(r, r.p, 4, 4) && at_class(r, r.p, 8, SUOBLIST)? {
            // A u32 flag and u32 `0` between two lists.
            r.skip(8);
            continue;
        }
        break;
    }
    let mut z = r.zero_run(r.p, usize::MAX);
    let mut options = Vec::new();
    if at_eq(r, r.p, z, &FILLET_OPTION_HEAD) {
        // An option block with two f64 values before the `ff` block.
        let at = add_or(r.p, z, "fillet option block offset")?;
        let first_at = add_or(at, FILLET_OPTION_VALUES, "fillet option value 1")?;
        let second_at = add_or(
            at,
            const { FILLET_OPTION_VALUES + 8 },
            "fillet option value 2",
        )?;
        options = vec![V::from(r.pf64(first_at)?), V::from(r.pf64(second_at)?)];
        let search_start = add_or(
            at,
            const { FILLET_OPTION_VALUES + 16 },
            "fillet option search start",
        )?;
        let search_end = add_or(at, FILLET_OPTION_REACH, "fillet option search end")?;
        let Some(ff) = (search_start..search_end).find(|&q| r.ffs(q, 8)) else {
            return Err(bad(format!("fillet option block at +{at}")));
        };
        r.p = ff;
        z = 0;
    }
    if !options.is_empty() {
        n.set("options", V::List(options));
    }
    if !at_ffs(r, r.p, z, 8) {
        // Values and objects between the lists and the `ff` block.
        n.set("before ff", fillet_values_before_ff(r)?);
        z = 0;
    }
    let skip_ff = z.checked_add(8).ok_or_else(|| bad("fillet ff skip"))?;
    r.skip(skip_ff);
    if r.ffs(r.p, 8) {
        // A sixteen-byte `ff` block.
        r.skip(8);
    }
    if r.zeros(r.p, 4) && !at_zeros(r, r.p, 4, 4) {
        r.skip(8);
    } else {
        r.expect_zeros(8, "fillet 8 zero")?;
    }
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("fillet entry count"));
    }
    fillet_tail::read_entries(r, k)?;
    let finished = |r: &mut Reader<'_>, n: V, short_end: bool| {
        fillet_tail::note_finished(r, k, short_end);
        Ok(n)
    };
    if let Some(end) = fillet_tail::short_end_len(r) {
        r.skip(end);
        return finished(r, n, true);
    }
    if fillet_end_at(r, r.p, FILLET_END.len()) {
        r.skip(FILLET_END.len());
        return finished(r, n, false);
    }
    let short = const { FILLET_END.len() - 1 };
    if fillet_end_at(r, r.p, short) && at_obj(r, r.p, short) {
        r.skip(short);
        return finished(r, n, false);
    }
    if let Some(z) = (1..=FILLET_BARE_END).find(|&z| r.zeros(r.p, z) && at_obj(r, r.p, z)) {
        // Up to eighteen zero bytes in place of the end block.
        r.skip(z);
        return finished(r, n, false);
    }
    if let Some(z) = (const { FILLET_END.len() - FILLET_END_HEAD - 1 }..=const {
        FILLET_END.len() - FILLET_END_HEAD + 4
    })
        .find(|&z| {
            r.eq(r.p, &FILLET_END_LEAD)
                && r.p
                    .checked_add(FILLET_END_HEAD)
                    .is_some_and(|p| r.zeros(p, z) && at_obj(r, p, z))
        })
    {
        // An end block with other words in its head (the chamfer's values), then zero bytes up
        // to the next object.
        let mut n = n;
        n.set("end", V::Bytes(r.slice(r.p, FILLET_END_HEAD).to_vec()));
        let skip = FILLET_END_HEAD
            .checked_add(z)
            .ok_or_else(|| bad("fillet end head skip"))?;
        r.skip(skip);
        return finished(r, n, false);
    }
    if let Some(end) = fillet_end_len(r) {
        r.skip(end);
        return finished(r, n, false);
    }
    if let Some((end, word)) = zero_block_end(r) {
        let at = r.p;
        r.fillet_zero_blocks.push((at, word));
        r.skip(end);
        return finished(r, n, false);
    }
    if let Some(end) = head_end_len(r) {
        let at = r.p;
        r.skip(end);
        r.layout_assumptions.push(format!(
            "fillet end block at {at}: assume zero bytes before the head of the end block, and \
             after it the next object or the zero bytes that end the stream"
        ));
        return finished(r, n, false);
    }
    if fillet_tail::stream_end_at(r) {
        r.p = r.len();
        return finished(r, n, false);
    }
    Err(bad(format!("fillet end block at +{}", r.p)))
}

const FILLET_END_HEAD: usize = 26;

/// A variable fillet's end: `suObList` objects, zero bytes, the head of the
/// end block, then zero bytes and `suObList` objects up to the next object.
fn var_fillet_end(r: &mut Reader<'_>) -> Res<()> {
    let mut head = false;
    loop {
        let gap = r.zero_run(r.p, FILLET_LIST_GAP);
        if let Some(gap) = (0..=gap).find(|&z| at_class_ok(r, r.p, z, SUOBLIST)) {
            // Zero bytes and a list; a list's class tag can open with a zero byte.
            r.skip(gap);
            r.ptr(None)?;
            continue;
        }
        if !head
            && r.p
                .checked_add(gap)
                .is_some_and(|p| fillet_end_at(r, p, FILLET_END_HEAD))
        {
            let skip = add_or(gap, FILLET_END_HEAD, "variable fillet end skip")?;
            r.skip(skip);
            head = true;
            continue;
        }
        if head && at_obj(r, r.p, gap) {
            r.skip(gap);
            return Ok(());
        }
        return Err(bad(format!("variable fillet end at +{}", r.p)));
    }
}

const FILLET_BARE_END: usize = 18;

/// The bytes of a fillet's end block that hold a little-endian u32 of its
/// own.
const FILLET_END_WORD: std::ops::Range<usize> = 10..14;

const FILLET_END_FLAG: usize = 30;

fn fillet_end_at(r: &Reader<'_>, at: usize, len: usize) -> bool {
    let flag_end = (const { FILLET_END_FLAG + 1 }).min(len);
    r.eq(at, &FILLET_END[..FILLET_END_WORD.start])
        && at.checked_add(FILLET_END_WORD.end).is_some_and(|p| {
            r.eq(
                p,
                &FILLET_END[FILLET_END_WORD.end..FILLET_END_FLAG.min(len)],
            )
        })
        && (len <= FILLET_END_FLAG || at_byte_ok(r, at, FILLET_END_FLAG, |b| b <= 1))
        && at_eq(r, at, flag_end, &FILLET_END[flag_end..len])
}

/// The bytes `00 00 01 00 00 00 00` after a variable fillet's dimension lists.
const VAR_FILLET_LISTS_LEAD: [u8; 7] = [0, 0, 1, 0, 0, 0, 0];

const FILLET_DIM_ZEROS: usize = 96;

const FILLET_DIM_COMPONENTS: &[&str] = &["moCompEdge_c", "moCompVertex_c"];
const FILLET_DIM_FLAG_MAX: u32 = 3;
const FILLET_DIM_OBJECTS: usize = 4;

/// `moEdgeDim_c`, `moVertDim_c`: a variable fillet's dimension at an edge or
/// a vertex: objects up to its component (a display dimension before a
/// vertex's), then zero bytes, u32 `1` and, before another dimension, a zero
/// byte. After an edge, the zero bytes and the positions of its two vertices
/// (`fillet_tail::edge_ends`, and `fillet_tail::lost_edge_ends` where the edge is lost).
pub(crate) fn fillet_dim(r: &mut Reader<'_>) -> Res<V> {
    let mut parts = Vec::new();
    loop {
        let at = r.p;
        let part = r.ptr(None)?;
        let done = part
            .obj_class()
            .is_some_and(|c| FILLET_DIM_COMPONENTS.contains(&c));
        if part.obj_class() == Some("moCompVertex_c") {
            r.note_edge_radius(RadiusForm::Vertex, at, &part);
        }
        parts.push(part);
        if done || !objat(r, r.p) {
            // A dimension with no component ends at its zero bytes.
            break;
        }
        if parts.len() >= FILLET_DIM_OBJECTS {
            return Err(bad(format!("fillet dimension: no component at +{}", r.p)));
        }
    }
    let on_edge = parts.last().and_then(Ptr::obj_class) == Some("moCompEdge_c");
    if let Some((len, ends)) = on_edge.then(|| fillet_tail::edge_ends(r)).flatten() {
        r.skip(len);
        return Ok(V::map([
            ("parts", V::from(parts)),
            ("ends", V::List(ends.into_iter().map(V::from).collect())),
        ]));
    }
    if let Some(len) = on_edge.then(|| fillet_tail::lost_edge_ends(r)).flatten() {
        r.skip(len);
        return Ok(V::map([("parts", V::from(parts))]));
    }
    let Some(z) = (0..=FILLET_DIM_ZEROS).find(|&z| {
        r.zeros(r.p, z)
            && r.p.checked_add(z).is_some_and(|p| {
                r.pu32(p)
                    .is_ok_and(|flag| (1..=FILLET_DIM_FLAG_MAX).contains(&flag))
            })
    }) else {
        return Err(bad(format!("fillet dimension tail at +{}", r.p)));
    };
    r.skip(z);
    let flag = r.u32()?;
    if flag > 1 {
        // A second u32 after a flag above `1`.
        r.u32()?;
    } else if r.eq(r.p, &[0]) && at_obj(r, r.p, 1) && !objat(r, r.p) {
        // A zero byte before the next dimension.
        r.skip(1);
    }
    Ok(V::map([("parts", V::from(parts)), ("flag", V::from(flag))]))
}

const EDGE_PARAMS_ZEROS: usize = 66;

pub(crate) fn edgeparams(r: &mut Reader<'_>) -> Res<V> {
    let dim = r.ptr(None)?;
    let edge_at = r.p;
    let edge = r.ptr(None)?;
    r.note_edge_radius(RadiusForm::Distance, edge_at, &edge);
    r.expect_zeros(EDGE_PARAMS_ZEROS, "edge parameters zero bytes")?;
    Ok(V::map([("dim", V::from(dim)), ("edge", V::from(edge))]))
}

pub(crate) fn edgeradius(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    let edge_at = r.p;
    let edge = r.ptr(None)?;
    r.note_edge_radius(RadiusForm::Edge, edge_at, &edge);
    if r.zeros(r.p, 66) {
        r.skip(66);
    } else if before_named_string(r)
        && r.zeros(r.p, RADIUS_ZEROS_BEFORE_10000)
        && at_byte_ok(r, r.p, RADIUS_ZEROS_BEFORE_10000, |byte| byte == 1)
    {
        r.skip(RADIUS_ZEROS_BEFORE_10000);
    } else {
        if !(r.byte(r.p)? == 0 && at_zeros(r, r.p, 5, 64)) {
            return Err(bad("radius 66 zero"));
        }
        r.skip(69);
    }
    if objat(r, r.p) && isclass(r, r.p, &["edgeRadiusObject_c"])? {
        return Ok(V::map([("dim", V::from(d)), ("n", V::Int(0))]));
    }
    if r.u8()? > 1 {
        return Err(bad("radius byte 1"));
    }
    r.ptr(Some(SUOBLIST))?;
    r.skip(58);
    let n = r.u32()?;
    for _ in 0..n {
        r.ptr(None)?;
    }
    Ok(V::map([("dim", V::from(d)), ("n", V::from(n))]))
}

pub(crate) fn savedext(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moSavedExtBody_c")?;
    bodyhead(r, "moSavedExtBody_c")?;
    r.ptr(Some(PMARK))?;
    r.expect_zeros(16, "saved body 16 zero")?;
    r.ptr(Some(&["moSolidRef_w"]))?;
    let (_, [end, zero, _]) = body_selector(r)?;
    if (end, zero) != (V::from(u32::MAX), V::from(0_u32)) {
        return Err(bad("saved body -1 0"));
    }
    r.u32()?;
    r.u32()?;
    r.u32()?;
    ctx::xform(r)?;
    r.expect_zeros(10, "saved body 10 zero")?;
    u32s(r, 4)?;
    if isver(r, r.p) {
        r.skip(4);
    }
    r.expect_bytes(&zff_twelve(4, 4), "saved body -1")?;
    let count = r.u32()?;
    let mut bodies = 0_i64;
    for _ in 0..count {
        sketch::blob(r)?;
        bodies = bodies
            .checked_add(1_i64)
            .ok_or_else(|| bad("saved body count overflow"))?;
    }
    if r.eq(r.p, &[1, 0]) {
        r.skip(2);
        r.ptr(None)?;
        f64s(r, 9)?;
        r.u32()?;
        f64s(r, 3)?;
        r.u32()?;
        if r.f64()? != 1.0 {
            return Err(bad("saved body scale"));
        }
        r.expect_zeros(55, "saved body 55 zero")?;
        let cfg = r.cstring()?;
        r.expect_zeros(4, "saved body 4 zero")?;
        if r.len().checked_sub(r.p) == Some(4) && r.zeros(r.p, 4) {
            r.skip(4);
        }
        return Ok(V::map([
            ("n", n),
            ("bodies", V::Int(bodies)),
            ("cfg", V::from(cfg)),
        ]));
    }
    Ok(V::map([("n", n), ("bodies", V::Int(bodies))]))
}

pub(crate) fn solidref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(None)?))
}

pub(crate) fn ctxunit(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("context unit u16 2"));
    }
    r.u16()?;
    r.u32()?;
    let cfg = r.cstring()?;
    r.skip(44);
    r.expect_bytes(&[0xff; 16], "context unit ff")?;
    r.skip(20);
    if isver(r, r.p) {
        r.skip(4);
    }
    Ok(V::from(cfg))
}

pub(crate) fn thinspec(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    r.ptr(None)?;
    r.ptr(None)?;
    r.u32()?;
    let th = r.f64()?;
    r.f64()?;
    let wall = r.u32()?;
    r.u32()?;
    r.thin_walls.push((at, wall));
    r.ptr(None)?;
    for z in [12_usize, 8, 10] {
        if r.zeros(r.p, z) && (z == 12 || at_obj(r, r.p, z)) {
            r.skip(z);
            return Ok(V::from(th));
        }
    }
    Err(bad("thin 12 zero"))
}

/// The first `swVersion` whose `moMBimport_c` writes no compressed bodies
/// after its path.
const MBIMPORT_BLOBS_UNTIL: u32 = 12_000;

pub(crate) fn mbimport(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moBaseBody_c")?;
    bodyhead(r, "moBaseBody_c")?;
    r.ptr(Some(PMARK))?;
    let name = r.cstring()?;
    let path = r.cstring()?;
    let bodies = r.u32()?;
    if ver_or(r, 99999) < MBIMPORT_BLOBS_UNTIL {
        for _ in 0..bodies {
            sketch::blob(r)?;
        }
    }
    let k = r.u32()?;
    let mut maps = 0_usize;
    for _ in 0..k {
        r.u32()?;
        r.ptr(Some(&["mbBodyImportIDMaps_c"]))?;
        maps = maps
            .checked_add(1_usize)
            .ok_or_else(|| bad("mbimport map count overflow"))?;
    }
    r.u32()?;
    r.u16()?;
    r.u16()?;
    r.expect_bytes(&[0, 0], "mbimport u16 0")?;
    let ft = r.u64()?;
    let fmt = r.cstring()?;
    let schema = r.cstring()?;
    r.expect_zeros(4, "mbimport u32 0")?;
    let id = r.u32()?;
    let last = r.u32()?;
    Ok(V::map([
        ("id", V::from(id)),
        ("last", V::from(last)),
        ("name", V::from(name)),
        ("path", V::from(path)),
        ("maps", len_v(maps)?),
        ("format", V::from(fmt)),
        ("schema", V::from(schema)),
        (
            "filetime",
            V::Int(i64::try_from(ft).map_err(|_| bad("FILETIME exceeds i64"))?),
        ),
    ]))
}

const ID_MAP_PAIRS: u32 = 4096;

pub(crate) fn idmaps(reader: &mut Reader<'_>) -> Res<V> {
    let count = reader.u32()?;
    let mut out = Vec::new();
    for _ in 0..count {
        let span = reader.cstring()?;
        let first = reader.u32()?;
        let second = reader.u32()?;
        if second > ID_MAP_PAIRS {
            return Err(bad("id map pair count"));
        }
        let mut pairs = Vec::new();
        for _ in 0..second {
            let name = reader.cstring()?;
            pairs.push(list(vec![V::from(name), V::from(reader.u32()?)]));
        }
        out.push(list(vec![
            V::from(span),
            V::from(first),
            V::from(second),
            list(pairs),
        ]));
    }
    Ok(list(out))
}

pub(crate) fn faceradius(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    r.ptr(None)?;
    r.expect_bytes(&[0, 0, 1], "face radius 0 1")?;
    r.ptr(Some(SUOBLIST))?;
    r.skip(58);
    let n = r.u32()?;
    if n > 4096 {
        return Err(bad("face radius count"));
    }
    for _ in 0..n {
        // A face, an optional null pointer and an edge.
        r.ptr(None)?;
        if r.zeros(r.p, 2) {
            r.skip(2);
        }
        r.ptr(None)?;
    }
    Ok(V::map([("dim", V::from(d)), ("n", V::from(n))]))
}

pub(crate) fn isblob(r: &Reader<'_>, q: usize) -> Res<bool> {
    let q5 = add_or(q, 5, "isblob q+5")?;
    let q6 = add_or(q, 6, "isblob q+6")?;
    let q1 = add_or(q, 1, "isblob q+1")?;
    Ok(r.byte(q)? == 0
        && r.byte(q5)? == 0
        && Some(i64::from(r.pu32(q6)?)) == i64::from(r.pu32(q1)?).checked_sub(5))
}

const HELD_FEATURES: usize = 4096;

/// `moInContextFeatHolder_c`: a feature object. A holder that lists the
/// in-context features it updates writes a u32 and those objects.
pub(crate) fn incontextholder(reader: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(reader, "moInContextFeatHolder_c")?;
    if reader.p < reader.len() && !objat(reader, reader.p) {
        let word = reader.u32()?;
        let mut held = Vec::new();
        let mut names = Vec::new();
        while held
            .len()
            .checked_add(names.len())
            .is_some_and(|total| total < HELD_FEATURES)
        {
            if objat(reader, reader.p) {
                held.push(reader.ptr(None)?);
            } else if reader.eq(reader.p, &STRING_MARKER) {
                names.push(V::from(reader.cstring()?));
                if !objat(reader, reader.p) {
                    names.push(V::from(reader.u16()?));
                }
            } else {
                break;
            }
        }
        if held.is_empty() {
            return Err(bad("in-context holder feature list"));
        }
        n.set("word", V::from(word));
        n.set("held", V::from(held));
        n.set("names", V::List(names));
    }
    Ok(n)
}

/// `moMirrorCompFeat_c`: the feature (its block lists the mirrored
/// components), a `suObArray` of component indices, zero bytes, the mirror
/// plane, two or four zero bytes, a `suObList` of `moMirrorCompFeatData_c`,
/// an optional u32 `0`, i32 `-1` unless the array follows at once, a
/// `su_CDWordArray`, u16 `0`, a u32 flag word, u32 `1` and u16 `0`.
pub(crate) fn mirrorcomp(reader: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(reader, "moMirrorCompFeat_c")?;
    reader.ptr(Some(&["suObArray"]))?;
    let gap = (0..MIRROR_GAP)
        .find(|&k| {
            k.checked_add(1)
                .is_some_and(|len| !reader.zeros(reader.p, len))
        })
        .filter(|&k| at_obj(reader, reader.p, k))
        .ok_or_else(|| bad("mirror component zero bytes"))?;
    reader.skip(gap);
    let plane = reader.ptr(None)?;
    for gap in [2_usize, 4_usize] {
        if reader.zeros(reader.p, gap) && at_class(reader, reader.p, gap, SUOBLIST)? {
            reader.skip(gap);
            break;
        }
    }
    let data = reader.ptr(Some(SUOBLIST))?;
    if reader.zeros(reader.p, 4) && at_eq(reader, reader.p, 4, &[0xff; 4]) {
        reader.skip(4);
    }
    if !objat(reader, reader.p) {
        reader.expect_bytes(&[0xff; 4], "mirror component -1")?;
    }
    let words = reader.ptr(Some(&["su_CDWordArray"]))?;
    reader.u16()?;
    let flags = reader.u32()?;
    let tail = reader.u32()?;
    reader.u16()?;
    n.set("plane", V::from(plane));
    n.set("data", V::from(data));
    n.set("words", V::from(words));
    n.set("flags", V::from(flags));
    n.set("tail", V::from(tail));
    Ok(n)
}

const LOCAL_PATTERN_TAIL_REACH: usize = 256;

/// `moLocalCirPattern_c`, `moLocalLPattern_c`: the feature (its block lists
/// the patterned components), a `suObArray` of seed components, zero bytes,
/// the pattern data, a `su_CDWordArray`, u32 `1`, a u32 flag, the name of the
/// direction entity and the pattern's parameters.
pub(crate) fn localpattern(reader: &mut Reader<'_>) -> Res<V> {
    let class = reader.last_class().ok_or(Stop::End(reader.p))?;
    let mut n = feature(reader, &class)?;
    reader.ptr(Some(&["suObArray"]))?;
    let gap = (0..MIRROR_GAP)
        .find(|&k| {
            k.checked_add(1)
                .is_some_and(|len| !reader.zeros(reader.p, len))
        })
        .filter(|&k| at_obj(reader, reader.p, k))
        .ok_or_else(|| bad("local pattern zero bytes"))?;
    reader.skip(gap);
    let data = reader.ptr(None)?;
    let words = reader.ptr(Some(&["su_CDWordArray"]))?;
    reader.expect_bytes(&[1, 0, 0, 0], "local pattern u32 1")?;
    let flag = reader.u32()?;
    if flag > 1 {
        return Err(bad("local pattern flag"));
    }
    let direction = reader.cstring()?;
    let parameters = reader.ptr(Some(&["moPatternParam_c"]))?;
    let mut axes = Vec::new();
    while isclass(reader, reader.p, &["moRefLine_c", "moRefLineData_c"])? {
        axes.push(V::from(reader.ptr(None)?));
    }
    let has_axis = !axes.is_empty();
    n.set("axes", V::List(axes));
    if reader.eq(reader.p, &[1, 0, 0, 0, 1, 0, 0, 1])
        && at_eq(reader, reader.p, 8, &STRING_MARKER)
        && schema_one_declarations(&reader.b[reader.p..])
            .find(Declaration::is_distinct)
            .is_none()
    {
        // The pattern is the stream's last object: its trailing fields (u32 `1`, bytes `1 0 0 1`,
        // the spacing parameter's name and values) end with the stream.
        let tail_len = reader
            .len()
            .checked_sub(reader.p)
            .ok_or_else(|| bad("local pattern tail length"))?;
        n.set("tail", V::Bytes(reader.slice(reader.p, tail_len).to_vec()));
        reader.p = reader.len();
    } else if has_axis && !objat(reader, reader.p) {
        let next = match next_object_within(reader, reader.p, LOCAL_PATTERN_TAIL_REACH)? {
            Some(next) => next,
            None if reader
                .len()
                .checked_sub(reader.p)
                .is_some_and(|rem| rem <= LOCAL_PATTERN_TAIL_REACH) =>
            {
                reader.len()
            }
            None => return Err(bad(format!("local pattern tail at +{}", reader.p))),
        };
        let tail_len = next
            .checked_sub(reader.p)
            .ok_or_else(|| bad("local pattern tail span"))?;
        n.set("tail", V::Bytes(reader.slice(reader.p, tail_len).to_vec()));
        reader.jump(next)?;
    }
    n.set("flag", V::from(flag));
    n.set("parameters", V::from(parameters));
    n.set("data", V::from(data));
    n.set("words", V::from(words));
    n.set("direction", V::from(direction));
    Ok(n)
}

const PATTERN_MORE_REFERENCES: usize = 8;
const PATTERN_DIRECTION_GAP: usize = 64;

/// `moPatternParam_c`: the pattern's count and spacing dimensions, two zero
/// bytes and the reference to its direction entity, a selection in the
/// form a mate operand writes; zero bytes and a second direction reference
/// can follow.
pub(crate) fn patternparam(reader: &mut Reader<'_>) -> Res<V> {
    let count = reader.ptr(None)?;
    let spacing = reader.ptr(None)?;
    if reader.zeros(reader.p, 2) && at_obj(reader, reader.p, 2) {
        reader.skip(2);
    }
    let ((direction, second), more) = super::with_flag(
        reader,
        |st| st.mate,
        |st, v| st.mate = v,
        true,
        |reader| {
            let direction = reader.ptr(None).and_then(|first| {
                let gap = (0..PATTERN_DIRECTION_GAP).find(|&k| {
                    k.checked_add(1)
                        .is_some_and(|len| !reader.zeros(reader.p, len))
                });
                match gap.filter(|&k| at_obj(reader, reader.p, k)) {
                    Some(k) => {
                        reader.skip(k);
                        Ok((first, reader.ptr(None)?))
                    }
                    None => Ok((first, Ptr::Null)),
                }
            })?;
            let mut more = Vec::new();
            if !direction.1.is_null() {
                while more.len() < PATTERN_MORE_REFERENCES {
                    let Some(k) = (0..PATTERN_DIRECTION_GAP).find(|&k| {
                        k.checked_add(1)
                            .is_some_and(|len| !reader.zeros(reader.p, len))
                    }) else {
                        break;
                    };
                    let reference = reader
                        .p
                        .checked_add(k)
                        .and_then(|p| reader.tagged_class_at(p))
                        .is_some_and(|class| class.ends_with("Ref_w"));
                    if !reference {
                        break;
                    }
                    reader.skip(k);
                    more.push(V::from(reader.ptr(None)?));
                }
            }
            Ok((direction, more))
        },
    )?;
    Ok(V::map([
        ("count", V::from(count)),
        ("spacing", V::from(spacing)),
        ("direction", V::from(direction)),
        ("second", V::from(second)),
        ("more", V::List(more)),
    ]))
}

pub(crate) fn patterndata(reader: &mut Reader<'_>) -> Res<V> {
    reader.ptr(None)?;
    let seeds = reader.ptr(Some(&["suObArray"]))?;
    let instances = reader.ptr(Some(&["suObArray"]))?;
    let last = reader.ptr(None)?;
    Ok(V::map([
        ("seeds", V::from(seeds)),
        ("instances", V::from(instances)),
        ("last", V::from(last)),
    ]))
}

/// `moCirPatternItemId_c`, `moLPatternItemId_c`: a pattern instance's u32
/// index, a u32, a u64 and a byte.
pub(crate) fn patternitem(reader: &mut Reader<'_>) -> Res<V> {
    let index = reader.u32()?;
    let word = reader.u32()?;
    let low = reader.u32()?;
    let high = reader.u32()?;
    let flag = reader.u8()?;
    Ok(V::map([
        ("index", V::from(index)),
        ("word", V::from(word)),
        ("value", V::List(vec![V::from(low), V::from(high)])),
        ("flag", V::from(flag)),
    ]))
}

const MIRROR_GAP: usize = 32;

const DWORD_ARRAY: u16 = 4096;

/// `su_CDWordArray`: a u16 count and that many u32.
pub(crate) fn dwordarray(reader: &mut Reader<'_>) -> Res<V> {
    let count = reader.u16()?;
    if count > DWORD_ARRAY {
        return Err(bad("word array count"));
    }
    read_values(reader, usize::from(count), Reader::u32).map(V::List)
}

/// The zero bytes after u32 `1` that end a mirror component's data.
const MIRROR_DATA_FLAGGED_ZEROS: usize = 18;

/// `moMirrorCompFeatData_c`: a reference to its feature, a u32 kind, two
/// `CString`s, the source and mirrored components and fourteen zero bytes.
pub(crate) fn mirrorcompdata(reader: &mut Reader<'_>) -> Res<V> {
    reader.ptr(None)?;
    let kind = reader.u32()?;
    reader.cstring()?;
    reader.cstring()?;
    let source = reader.ptr(None)?;
    let mirrored = reader.ptr(None)?;
    if reader.eq(reader.p, &[1, 0, 0, 0])
        && at_zeros(reader, reader.p, 4, MIRROR_DATA_FLAGGED_ZEROS)
        && at_obj(reader, reader.p, const { 4 + MIRROR_DATA_FLAGGED_ZEROS })
    {
        // u32 `1` and eighteen zero bytes in place of the fourteen zero bytes.
        reader.skip(const { 4 + MIRROR_DATA_FLAGGED_ZEROS });
    } else if reader.zeros(reader.p, 4)
        && (at_obj(reader, reader.p, 4)
            || (at_zeros(reader, reader.p, 4, 4)
                && at_ffs(reader, reader.p, 8, 4)
                && at_obj(reader, reader.p, 12)))
    {
        // u32 `0` and the next object, or the feature's u32 `0`, i32 `-1` and word array.
        reader.skip(4);
    } else {
        reader.expect_zeros(14, "mirror component data zero bytes")?;
    }
    Ok(V::map([
        ("kind", V::from(kind)),
        ("source", V::from(source)),
        ("mirrored", V::from(mirrored)),
    ]))
}

const WRAPPER_SPAN: usize = 4096;

const WRAPPER_TAIL_REACH: usize = 128;

/// `moFeatureRefWrapper_c`: a `moCompFeature_c`, a placement block, and a
/// handle tail (three i32 `-12345`, u32 `0`, the version, twelve zero bytes,
/// i32 `-1`) and a u32.
pub(crate) fn featrefwrapper(reader: &mut Reader<'_>) -> Res<V> {
    let feature = reader.ptr(Some(&["moCompFeature_c"]))?;
    let start = reader.p;
    let Some(at) = start.checked_add(WRAPPER_SPAN).and_then(|limit| {
        (start..limit).find_map(|q| {
            let handles = sketch::three_sentinel_head_at(reader, q);
            let q32 = q.checked_add(32)?;
            let q36 = q.checked_add(36)?;
            let three = handles && reader.eq(q32, &[0xff; 4]);
            // At the stream's end the closing u32 stands in place of the i32 `-1`.
            let last = handles && q36 == reader.len();
            // Two i32 `-12345`, u32 `0`, the version and eight zero bytes.
            let two = two_handle_at(reader, q)
                && at_zeros(reader, q, 16, 8)
                && q.checked_add(28)
                    .is_some_and(|p| objat(reader, p) || p == reader.len());
            if three {
                Some((q36, None))
            } else if last {
                Some((q32, None))
            } else if handles && reader.eq(q32, &[0, 0, 0, 0]) {
                q32.checked_add(WRAPPER_TAIL_REACH)
                    .and_then(|tail_limit| (q32..tail_limit).find(|&t| objat(reader, t)))
                    .map(|t| (q32, Some(t)))
            } else if handles && objat(reader, q36) {
                // The closing u32 in place of the i32 `-1`, then the next object.
                Some((q32, None))
            } else if two {
                q.checked_add(24).map(|q24| (q24, None))
            } else {
                None
            }
        })
    }) else {
        return Err(bad(format!("feature reference wrapper tail at +{start}")));
    };
    reader.p = at.0;
    let (word, fields) = match at.1 {
        Some(next) => {
            let fields_len = next
                .checked_sub(reader.p)
                .ok_or_else(|| bad("feature reference wrapper fields span"))?;
            let fields = reader.slice(reader.p, fields_len).to_vec();
            reader.p = next;
            (V::None, V::Bytes(fields))
        }
        None => (V::from(reader.u32()?), V::None),
    };
    Ok(V::map([
        ("feature", V::from(feature)),
        ("word", word),
        ("fields", fields),
    ]))
}

/// `moCompositeCurve_c`: a feature whose curve is a compressed body,
/// followed by u32 `5`, u16 `0`, u32 `1` and twelve zero bytes.
pub(crate) fn compositecurve(reader: &mut Reader<'_>) -> Res<V> {
    let n = feature(reader, "moCompositeCurve_c")?;
    compositebody(reader)?;
    Ok(n)
}

/// The part of a `moCompositeCurve_c` after its feature block: bytes up to
/// its compressed body, the body and the fixed trailer.
pub(crate) fn compositebody(reader: &mut Reader<'_>) -> Res<()> {
    let gap_limit = reader.p.checked_add(COMPOSITE_CURVE_GAP);
    let hops_at = gap_limit.and_then(|limit| {
        (reader.p..limit).find(|&q| {
            reader
                .pu16(q)
                .is_ok_and(|n| (1..=COMPOSITE_CURVE_HOPS).contains(&n))
                && q.checked_add(2).is_some_and(|q2| {
                    reader
                        .tagged_class_at(q2)
                        .is_some_and(|c| crate::word::is_id_rep_class(c))
                        && id_rep_body_at(reader, reader.tag_end(q2))
                        || declared_id_rep_body_at(reader, q2)
                })
        })
    });
    let blob_at = gap_limit.and_then(|limit| {
        (reader.p..limit)
            .find(|&q| isblob(reader, q).unwrap_or(false) && at_eq(reader, q, 10, &BLOB_MARK))
    });
    if let (Some(at), Some(blob_at)) = (hops_at, blob_at) {
        if at < blob_at {
            // The curve's edge hops before its compressed body.
            pass_curve_bytes(reader, at)?;
            skip_counted_ptrs(reader, u16::MAX, "composite curve edge hop count")?;
        }
    }
    let Some(body_at) = reader.p.checked_add(COMPOSITE_CURVE_GAP).and_then(|limit| {
        (reader.p..limit)
            .find(|&q| isblob(reader, q).unwrap_or(false) && at_eq(reader, q, 10, &BLOB_MARK))
    }) else {
        return Err(bad("composite curve body"));
    };
    pass_curve_bytes(reader, body_at)?;
    sketch::blob(reader)?;
    if reader.eq(reader.p, &[6, 0, 0, 0, 0, 0])
        && at_pu32_ok(reader, reader.p, 6, |w| w <= COMPOSITE_CURVE_WORD_MAX)
        && at_class(reader, reader.p, 10, &["suObArray"])?
    {
        // u32 `6`, u16 `0`, a u32 and the array of the curve's references.
        reader.skip(10);
        reader.ptr(Some(&["suObArray"]))?;
        return Ok(());
    }
    if reader.eq(reader.p, &[6, 0, 0, 0, 0, 0])
        && at_pu32_ok(reader, reader.p, 6, |w| w <= COMPOSITE_CURVE_WORD_MAX)
        && at_zeros(reader, reader.p, 10, COMPOSITE_CURVE_EMPTY_ZEROS)
        && at_obj(reader, reader.p, const { 10 + COMPOSITE_CURVE_EMPTY_ZEROS })
    {
        // u32 `6`, u16 `0`, a u32 and twelve zero bytes in place of the array.
        reader.skip(const { 10 + COMPOSITE_CURVE_EMPTY_ZEROS });
        return Ok(());
    }
    reader.expect_bytes(&[5, 0, 0, 0, 0, 0, 1, 0, 0, 0], "composite curve 5 0 1")?;
    reader.expect_zeros(12, "composite curve 12 zero")?;
    Ok(())
}

/// Moves to `to` past the bytes of a composite curve that have no layout.
fn pass_curve_bytes(reader: &mut Reader<'_>, to: usize) -> Res<()> {
    if to
        .checked_sub(reader.p)
        .is_none_or(|len| !reader.zeros(reader.p, len))
    {
        reader.layout_assumptions.push(format!(
            "composite curve: assume the bytes at {} up to {to} state nothing that the curve needs",
            reader.p
        ));
    }
    reader.jump(to)
}

const COMPOSITE_CURVE_HOPS: u16 = 64;
const COMPOSITE_CURVE_WORD_MAX: u32 = 16;
const COMPOSITE_CURVE_EMPTY_ZEROS: usize = 12;
const COMPOSITE_CURVE_GAP: usize = 400;

const CUT_LIST_ITEM_REACH: usize = 256;

const CUT_LIST_IDS: u32 = 64;

pub(crate) fn cutlist(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moFtrFolder_c")?;
    let mut zeros = folder_zeros(r);
    if cut_list_material::material_before_bodies(r, zeros)?.is_some() {
        zeros = 0;
    }
    r.expect_zeros(zeros, "cut list zero bytes")?;
    let bodies = super::with_flag(
        r,
        |st| st.sk.body_list(),
        |st, v| st.sk.set_body_list(v),
        true,
        |r| r.ptr(Some(SUOBLIST)),
    )?;
    let mut items = Vec::new();
    while !at_cut_list_tail(r) {
        let at = r.p;
        let mut k = None;
        if let Some(limit) = r.p.checked_add(CUT_LIST_ITEM_REACH) {
            for q in r.p..limit {
                if isclass(r, q, &["moCompFeature_c", "moCompSolidBody_c"])? {
                    k = Some(q);
                    break;
                }
            }
        }
        let Some(k) = k else {
            match cut_item_properties(r)? {
                CutItemLead::Counted => {}
                CutItemLead::LastWord => r.layout_assumptions.push(format!(
                    "cut list item at {at}: assume the item's lead writes u32 1 and its zero \
                     bytes alone before its property count"
                )),
                CutItemLead::Absent => {
                    if !cut_list_tail_of_count(r) {
                        return Err(bad("cut list item"));
                    }
                    r.layout_assumptions.push(format!(
                        "cut list folder tail at {at}: assume the u32 at offset 8 counts the \
                         folder's entries"
                    ));
                    break;
                }
            }
            items.push(r.ptr(None)?);
            if r.p <= at {
                return Err(bad("cut list item"));
            }
            continue;
        };
        if !cut_item_lead(r, k)? {
            r.layout_assumptions.push(format!(
                "cut list item at {}: assume the bytes before its component are its lead",
                r.p
            ));
        }
        if cut_item_lead_words(r, k) {
            // A lead of whole u32 words holds no object, so its bytes take no map index.
            r.p = k;
        } else {
            r.jump(k)?;
        }
        items.push(r.ptr(None)?);
        if r.p <= at {
            return Err(bad("cut list item"));
        }
    }
    let tail_word_at = add_or(r.p, cut_tail::WORD, "cut list tail word offset")?;
    let tail_word = r.pu32(tail_word_at)?;
    r.skip(cut_tail::LEN);
    Ok(V::map([
        ("n", n),
        ("bodies", V::from(bodies)),
        ("items", V::from(items)),
        ("tail_word", V::from(tail_word)),
    ]))
}

/// Whether the bytes at the reader's position are the fixed part of a cut-list folder's tail:
/// u32 `1`, i32 `-1`, a u32 word, 23 zero bytes, u32 `0` or `1` and u32 `1`.
fn cut_list_tail_fixed(r: &Reader<'_>) -> bool {
    let at = |offset| r.p.checked_add(offset);
    at(cut_tail::ONE).is_some_and(|p| r.eq(p, &cut_tail::ONE_VALUE.to_le_bytes()))
        && at(cut_tail::MINUS_ONE)
            .is_some_and(|p| r.eq(p, &cut_tail::MINUS_ONE_VALUE.to_le_bytes()))
        && at(cut_tail::ZEROS).is_some_and(|p| r.eq(p, &cut_tail::ZEROS_VALUE))
        && at(cut_tail::FLAG_AFTER_ZEROS).is_some_and(|p| matches!(r.pu32(p), Ok(0 | 1)))
        && at(cut_tail::ONE_LAST).is_some_and(|p| r.eq(p, &cut_tail::ONE_LAST_VALUE.to_le_bytes()))
}

fn at_cut_list_tail(r: &Reader<'_>) -> bool {
    let Some(word_at) = r.p.checked_add(cut_tail::WORD) else {
        return false;
    };
    cut_list_tail_fixed(r)
        && match r.pu32(word_at) {
            Ok(2 | 3) => true,
            Ok(count) => count <= CUT_LIST_IDS && at_obj(r, r.p, cut_tail::LEN),
            Err(_) => false,
        }
}

fn cut_list_tail_of_count(r: &Reader<'_>) -> bool {
    cut_list_tail_fixed(r) && at_pu32_ok(r, r.p, cut_tail::WORD, |word| word <= CUT_LIST_IDS)
}

pub(crate) fn cutlistsort(reader: &mut Reader<'_>) -> Res<V> {
    let first = reader.u32()?;
    let second = reader.u16()?;
    let folder = reader.ptr(None)?;
    // The last u16 is absent when the next object follows the folder word at once.
    let distance = if (folder.is_ref() || folder.is_null()) && !objat(reader, reader.p) {
        Some(reader.u16()?)
    } else {
        None
    };
    Ok(list(vec![
        V::from(first),
        V::from(second),
        V::from(folder),
        V::from(distance),
    ]))
}

fn upto(r: &mut Reader<'_>, lim: usize) -> Res<()> {
    let mut k = None;
    if let Some(limit) = r.p.checked_add(lim) {
        for q in r.p..limit {
            if isclass(r, q, DISPLAY)? {
                k = Some(q);
                break;
            }
        }
    }
    let Some(k) = k else {
        return Err(bad(format!(
            "sheet metal: no display object at +{} within {lim}",
            r.p
        )));
    };
    r.jump(k)?;
    let mut d = Vec::new();
    displays(r, &mut d)?;
    Ok(())
}

pub(crate) fn sheetmetal(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moTemplateSheetMetal_c")?;
    upto(r, 400)?;
    let Some(j) = find_within(r, &STRING_MARKER, r.p, 64) else {
        return Err(bad("sheet metal: no bend table"));
    };
    r.p = j;
    let table = r.cstring()?;
    let allowance = [r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?];
    let mut d2 = Vec::new();
    displays(r, &mut d2)?;
    sheet_metal_flags(r)?;
    for _ in 0..4 {
        r.cstring()?;
    }
    for group in 0..SHEET_METAL_END_GROUPS {
        if objat(r, r.p) && !isclass(r, r.p, DISPLAY)? {
            break;
        }
        // A feature of three dimensions after the thickness writes one group, and the next object follows its
        // display object at once.
        if group > 0 && group_absent(r, 120)? {
            break;
        }
        upto(r, 120)?;
    }
    if let Some(name) = n.get("name").as_str() {
        r.sheet_allowances.push((name.to_owned(), allowance));
    }
    Ok(V::map([
        ("n", n),
        ("table", V::from(table)),
        ("allowance", V::Bytes(allowance.to_vec())),
    ]))
}

const FEATURE_STATE_REACH: usize = 256;

/// `featureStateData_c`: two little-endian u32, an optional nested
/// `featureStateData_c`, and its bytes up to the next object.
pub(crate) fn featurestate(r: &mut Reader<'_>) -> Res<V> {
    let words = u32s(r, 2)?;
    let child = if isclass(r, r.p, &["featureStateData_c"])? {
        r.ptr(Some(&["featureStateData_c"]))?
    } else {
        Ptr::Null
    };
    let bytes = bytes_to_next_object(r, FEATURE_STATE_REACH, "feature state")?;
    Ok(V::map([
        ("words", list(words)),
        ("child", V::from(child)),
        ("tail", V::Bytes(bytes)),
    ]))
}

const FIXED_FACE_REACH: usize = 256;

/// `moFixedFaceInFlat_c`: two i32 (`-1`), the face component and its bytes
/// up to the next object.
pub(crate) fn fixedface(r: &mut Reader<'_>) -> Res<V> {
    let words = u32s(r, 2)?;
    let face = r.ptr(None)?;
    let bytes = bytes_to_next_object(r, FIXED_FACE_REACH, "fixed face")?;
    Ok(V::map([
        ("words", list(words)),
        ("face", V::from(face)),
        ("tail", V::Bytes(bytes)),
    ]))
}

pub(crate) fn revolvsurfdata(r: &mut Reader<'_>) -> Res<V> {
    if !r.slice(r.p, REVOLVE_SURFACE_DATA).iter().all(|&b| b <= 1) {
        return Err(bad(format!("revolved surface data at +{}", r.p)));
    }
    // Its first bytes are laid out as the turn block of a solid revolution.
    let reverse_at = add_or(r.p, turn::REVERSE, "revolved surface data reverse offset")?;
    let reverse = r.byte(reverse_at)?;
    r.surface_turns.push((r.p, u32::from(reverse)));
    r.skip(REVOLVE_SURFACE_DATA);
    Ok(V::None)
}

const REVOLVE_SURFACE_DATA: usize = 12;

const THREAD_STRINGS_REACH: usize = 1024;

pub(crate) fn threaddata(r: &mut Reader<'_>) -> Res<V> {
    // Its values can hold a class tag's bytes: the next object stands after the first string.
    let from = find_within(r, &STRING_MARKER, r.p, THREAD_STRINGS_REACH).unwrap_or(r.p);
    let Some(next) = next_object_tag(r, from)? else {
        return Err(bad("thread data: no next object"));
    };
    if let Some(per_mm) = thread::per_mm(r, from) {
        r.thread_values.push(ThreadValues { at: r.p, per_mm });
    }
    r.jump(next)?;
    Ok(V::None)
}

const SHELL_TAIL_MAX: usize = 1200;

const SHELL_LIST_MAX: usize = 400;

const SHELL_LIST_NONZERO_MAX: usize = 8;

/// The reading of the bytes that `shell` frames but does not read (EV-53).
const SHELL_SELECTION_ASSUMED: &str =
    "moShell_c: assume the selection data around the thickness states no further thickness (EV-53)";

/// `moShell_c`: the feature, the 58 bytes and the mark record of a fillet (its `suObList` of faces included),
/// then a block whose fields are open (EV-53) and the thickness, a `moLengthParameter_c` shown as a feature
/// dimension. The block is framed by the thickness, the next named object.
pub(crate) fn shell(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moShell_c")?;
    r.skip(58);
    r.ptr(Some(PMARK))?;
    if isclass(r, r.p, SUOBLIST)? {
        if !empty_list_at(r, r.p) {
            // The face list stands after the mark record: the block's objects are read in turn.
            return Err(bad("shell: face list after the mark record"));
        }
        // It is the first list of the shell all the same.
        r.note_empty_list(r.p);
    }
    let Some(thickness) = named_object_within(r, r.p, SHELL_TAIL_MAX, false) else {
        return Err(bad("shell tail: no thickness"));
    };
    r.jump(thickness)?;
    if !isclass(r, r.p, &["moLengthParameter_c"])? {
        return Err(bad("shell tail: thickness class"));
    }
    r.st.core.featdim.push(true);
    let parameter = r.ptr(None);
    r.st.core.featdim.pop();
    parameter?;
    let Some(second) = find_within(r, &STRING_MARKER, r.p, SHELL_LIST_MAX) else {
        return Err(bad("shell tail: no second placement block"));
    };
    r.jump(second)?;
    placement(r)?;
    let Some(list) = r.p.checked_add(SHELL_LIST_MAX).and_then(|limit| {
        (r.p..limit).find(|&at| {
            at.checked_sub(r.p).is_some_and(|len| {
                r.slice(r.p, len).iter().filter(|&&b| b != 0).count() <= SHELL_LIST_NONZERO_MAX
            }) && matches!(isclass(r, at, SUOBLIST), Ok(true))
        })
    }) else {
        return Err(bad("shell tail: no second face list"));
    };
    r.jump(list)?;
    r.ptr(Some(SUOBLIST))?;
    r.expect_bytes(&[0, 0], "shell list zero")?;
    r.layout_assumptions
        .push(SHELL_SELECTION_ASSUMED.to_owned());
    Ok(n)
}

fn empty_list_at(r: &Reader<'_>, at: usize) -> bool {
    r.body_at(at).is_ok_and(|body| r.zeros(body, 2))
}

/// `moSolidToSheetMetal_c`, `moCosmeticThread_c`: the feature, then a block
/// that ends at the next named object.
pub(crate) fn framedfeature(r: &mut Reader<'_>) -> Res<V> {
    if r.last_class()
        .is_some_and(|class| &*class == "moSketchPattern_c")
    {
        if let Ok(value) = r.attempt(|r| framedfeature_body(r, true))? {
            return Ok(value);
        }
    }
    framedfeature_body(r, false)
}

/// The u16 after the empty second list of a pattern at the cursor, which u32 `1` and u16 `0`
/// precede and three zero bytes follow.
fn pattern_copy_word(r: &Reader<'_>) -> Option<u16> {
    if !isclass(r, r.p, SUOBLIST).unwrap_or(false) || !empty_list_at(r, r.p) {
        return None;
    }
    let body = r.body_at(r.p).ok()?;
    let body2 = body.checked_add(2)?;
    let word = body.checked_add(8)?;
    let word2 = word.checked_add(2)?;
    (r.eq(body2, &[1, 0, 0, 0, 0, 0]) && r.zeros(word2, 3))
        .then(|| r.pu16(word).ok())
        .flatten()
}

fn framedfeature_body(r: &mut Reader<'_>, seed_header: bool) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = if seed_header {
        let (count, _) = pattern::seed_head(r, &class)?;
        let word = pattern_copy_word(r);
        r.note_pattern_copy_word(word);
        r.layout_assumptions.push(
            "sketch-driven pattern: assume the common feature-pattern seed-list header".to_owned(),
        );
        count
    } else {
        feature(r, &class)?
    };
    if class == "moSewRefSurface_c" {
        if let Some(at) = r.open.last().map(|(_, at)| *at) {
            knit::note(r, at);
        }
    }
    let mut parts = Vec::new();
    if let Some(q) = FRAMED_IDENTITY_OWNERS
        .contains(&class.as_str())
        .then(|| framed_identity_list(r))
        .flatten()
    {
        // Counted lists (a u16 count and that many identity objects) before the block's first
        // object.
        r.p = q;
        loop {
            let list = r.attempt(|r| {
                let count = r.u16()?;
                (0..count).map(|_| r.ptr(None)).collect::<Res<Vec<_>>>()
            })?;
            let Ok(list) = list else {
                break;
            };
            parts.extend(list);
            if !(r
                .pu16(r.p)
                .is_ok_and(|n| (1..=FRAMED_IDENTITY_MAX).contains(&n))
                && r.p.checked_add(2).is_some_and(|p| rep_declared_at(r, p)))
            {
                break;
            }
        }
    }
    framed_tail_from(
        r,
        &mut parts,
        "framed feature: no next object",
        FRAMED_FEATURE_DATA,
        FRAME_REACH,
    )?;
    n.set("parts", V::from(parts));
    Ok(n)
}

/// `moSweepRefSurface_c`: a framed feature. Its block holds the section, a `moWireContact_c`, the
/// path and the options of a sweep.
pub(crate) fn surfacesweep(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let n = framedfeature(r)?;
    let parts = n.get("parts").as_list().unwrap_or_default();
    let parts = parts.iter().filter_map(|part| match part {
        V::Ptr(part) => Some(&**part),
        _ => None,
    });
    let parts = parts.collect::<Vec<_>>();
    let is = |part: &&Ptr, class: &str| part.obj_class() == Some(class);
    let Some(contact) = parts.iter().rposition(|part| is(part, "moWireContact_c")) else {
        return Ok(n);
    };
    let (before, after) = parts.split_at(contact);
    let curve = |part: &&&Ptr| is(part, "moGeneralCurveRef_w");
    let section = sole(before.iter().filter(curve));
    let Some(path) = after.iter().find(curve) else {
        return Ok(n);
    };
    let read = r.trace.iter().rev().take_while(|object| object.at > start);
    let contact_at = read
        .filter(|object| &*object.class == "moWireContact_c")
        .map(|object| object.at)
        .next();
    let end = r.p;
    let options = contact_at.and_then(|at| sweep_options::after(r, at..end));
    let no_curve = matches!(options, Some((start, _)) if sweep_options::null_curve(r, start, end));
    let options = options.map(|(_, options)| options);
    let sweep = sweep_options::note_sweep(
        r,
        &n,
        section
            .copied()
            .map_or(WalkedSweepSection::Unread, sweep_options::source_section),
        (path, contact_at.unwrap_or(end)),
        options,
    );
    if no_curve {
        sweep_options::note_curve(r, sweep, &Ptr::Null);
    }
    Ok(n)
}

const HOLE_WIZARD_INFO_REACH: usize = 4096;

/// `moHoleWizardInfo_c`: the hole's values (f64 values, its standard, type and size names), which
/// hold no object, up to the next object.
pub(crate) fn hole_wizard_info(r: &mut Reader<'_>) -> Res<V> {
    bytes_to_next_object(r, HOLE_WIZARD_INFO_REACH, "hole wizard info").map(V::Bytes)
}

pub(crate) fn loopradius(r: &mut Reader<'_>) -> Res<V> {
    let dim = r.ptr(None)?;
    Ok(V::from(dim))
}

pub(crate) fn framed_data(r: &mut Reader<'_>) -> Res<V> {
    if !r.st.core.framed {
        return Err(bad(format!(
            "framed data outside a framed block at +{}",
            r.p
        )));
    }
    Ok(V::None)
}

const FRAMED_FEATURE_DATA: &[&str] = &["moPMarkRecord_c", "moDeleteBodyData_c", "moBendingData_c"];

const TOOLBOX_DATA: &[&str] = &["moToolboxPartSpecArray_c", "moSmartPartData_c"];
pub(crate) const COUNTED_PTR_LIMIT: u16 = 4096;
/// The zero bytes in a smart part's data between its name and its i32 `-1`.
const SMART_PART_ZEROS: usize = 20;

/// Whether Toolbox part data starts at `q`: a declaration of a [`TOOLBOX_DATA`] class, or its
/// tag followed by its body's opening (a `CString` for smart part data; a non-zero u16 count and
/// a specification for an array).
fn toolbox_data_at(r: &Reader<'_>, q: usize) -> bool {
    if !isclass(r, q, TOOLBOX_DATA).unwrap_or(false) {
        return false;
    }
    if r.eq(q, &[0xff, 0xff]) {
        return true;
    }
    let body = r.tag_end(q);
    if isclass(r, q, &["moSmartPartData_c"]).unwrap_or(false) {
        return r.eq(body, &STRING_MARKER);
    }
    r.pu16(body)
        .is_ok_and(|n| (1..=COUNTED_PTR_LIMIT).contains(&n))
        && at_class_ok(r, body, 2, &["moToolboxPartSpec_c"])
}

const MOTION_FEATURE_REACH: usize = 8192;

pub(crate) fn motion_feature(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = feature(r, &class)?;
    let mut parts = Vec::new();
    let end = r.p.checked_add(MOTION_FEATURE_REACH).unwrap_or(r.len());
    while r.p < end.min(r.len()) {
        if objat(r, r.p) {
            parts.push(V::from(r.ptr(None)?));
            continue;
        }
        let Some(q) = (r.p..end.min(r.len()))
            .find(|&q| objat(r, q) || (q >= BLOCK_FIXED && tailat(r, q).is_some()))
        else {
            return Err(bad(format!("{class}: no end at +{}", r.p)));
        };
        if objat(r, q) {
            let len = q
                .checked_sub(r.p)
                .ok_or_else(|| bad("motion feature span"))?;
            parts.push(V::Bytes(r.slice(r.p, len).to_vec()));
            r.jump(q)?;
            continue;
        }
        // The parent block's zero run, fixed bytes and tail string follow the feature's values.
        let fixed_at = sub_or(q, BLOCK_FIXED, "motion feature fixed_at")?;
        let stop = match fixed_at.checked_sub(BLOCK_ZERO_RUN) {
            Some(zero_start) if zero_start >= r.p && r.zeros(zero_start, BLOCK_ZERO_RUN) => {
                zero_start
            }
            _ => fixed_at,
        };
        let Some(len) = stop.checked_sub(r.p) else {
            return Err(bad(format!("{class}: tail before +{}", r.p)));
        };
        parts.push(V::Bytes(r.slice(r.p, len).to_vec()));
        r.p = stop;
        break;
    }
    n.set("parts", V::List(parts));
    Ok(n)
}

const DIM_CONTROLLER_OBJECTS: u16 = 4096;

/// `moDimController` (a mate controller): a feature, a little-endian u16 count and that many
/// objects (its `moFeatureRefWrapper_c` references).
pub(crate) fn dim_controller(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moDimController")?;
    let count = r.u16()?;
    if count > DIM_CONTROLLER_OBJECTS {
        return Err(bad(format!("mate controller count at +{}", r.p)));
    }
    n.set("objects", V::from(ptrs(r, usize::from(count))?));
    Ok(n)
}

/// `moToolboxPartSpec_c`: a little-endian u32, the dimension name and a second Unicode `CString`,
/// the value as f64 and eight bytes.
pub(crate) fn toolbox_spec(r: &mut Reader<'_>) -> Res<V> {
    let word = r.u32()?;
    let name = r.cstring()?;
    let text = r.cstring()?;
    let value = r.f64()?;
    let tail = r.slice(r.p, 8).to_vec();
    r.skip(8);
    Ok(V::map([
        ("word", V::from(word)),
        ("name", V::from(name)),
        ("text", V::from(text)),
        ("value", V::from(value)),
        ("tail", V::Bytes(tail)),
    ]))
}

/// `moSmartPartData_c`: a Unicode `CString`, twenty zero bytes, i32 `-1` and a
/// `moToolboxPartSpecArray_c`.
pub(crate) fn smart_part_data(r: &mut Reader<'_>) -> Res<V> {
    let name = r.cstring()?;
    r.expect_zeros(SMART_PART_ZEROS, "smart part zero bytes")?;
    r.expect_bytes(&[0xff; 4], "smart part -1")?;
    let specs = r.ptr(Some(&["moToolboxPartSpecArray_c"]))?;
    Ok(V::map([("name", V::from(name)), ("specs", V::from(specs))]))
}

/// The zero bytes after the u32 that follows a component reference's pattern item.
const COMPONENT_ITEM_ZEROS: usize = 6;
const COMPONENT_REFERENCE_REACH: usize = 4096;

/// `moReference_c`, `moReferencePattern_c`: a feature, the component block up to its external feature,
/// the `moExtFeature_c` objects that follow it and a pattern instance's item object
/// objects, each followed by a little-endian u32 and six zero bytes before the next object.
pub(crate) fn component_reference(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = feature(r, &class)?;
    let mut block = Vec::new();
    let mut toolbox = Vec::new();
    loop {
        let Some(next) =
            r.p.checked_add(COMPONENT_REFERENCE_REACH)
                .and_then(|limit| {
                    (r.p..limit).find(|&q| {
                        isclass(r, q, &["moExtFeature_c"]).unwrap_or(false) || toolbox_data_at(r, q)
                    })
                })
        else {
            return Err(bad(format!(
                "component reference: no external feature at +{}",
                r.p
            )));
        };
        let block_len = next
            .checked_sub(r.p)
            .ok_or_else(|| bad("component reference block span"))?;
        block.push(V::Bytes(r.slice(r.p, block_len).to_vec()));
        r.jump(next)?;
        if !isclass(r, r.p, TOOLBOX_DATA)? {
            break;
        }
        toolbox.push(V::from(r.ptr(None)?));
    }
    n.set("block", V::List(block));
    let mut externals = Vec::new();
    while isclass(r, r.p, &["moExtFeature_c"])? {
        externals.push(V::from(r.ptr(None)?));
    }
    n.set("externals", V::List(externals));
    n.set("toolbox", V::List(toolbox));
    let mut items = Vec::new();
    while isclass(r, r.p, &["moLPatternItemId_c", "moCirPatternItemId_c"])? {
        items.push(V::from(r.ptr(None)?));
        if at_zeros(r, r.p, 4, COMPONENT_ITEM_ZEROS)
            && at_obj(r, r.p, const { 4 + COMPONENT_ITEM_ZEROS })
        {
            items.push(V::from(r.u32()?));
            r.skip(COMPONENT_ITEM_ZEROS);
        }
    }
    n.set("items", V::List(items));
    Ok(n)
}

/// `moDisplayWeld_c`: a weld symbol's display: u16 `0`, a little-endian
/// u32 identifier, its `moCompDetailItem_c` and its `moWeldSymbol_c`.
pub(crate) fn displayweld(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&[0, 0], "weld display u16 0")?;
    let id = r.u32()?;
    let item = r.ptr(Some(&["moCompDetailItem_c"]))?;
    let symbol = r.ptr(Some(&["moWeldSymbol_c"]))?;
    Ok(V::map([
        ("id", V::from(id)),
        ("item", V::from(item)),
        ("symbol", V::from(symbol)),
    ]))
}

const WELD_MEMBERS: &[&str] = &[
    "moGeneralSurfRef_w",
    "moCStringHandle_c",
    "moAttachPointData_c",
    "moFavoriteHandle_c",
];

fn framed_end_at(r: &Reader<'_>, owner: Option<&str>, reach: usize) -> Option<usize> {
    let mut frame = bend_frame(r, reach);
    if let Some(owner) = owner {
        if let Some(tail) = owner_block_tail(r, owner, reach) {
            frame = Some(frame.map_or(tail, |frame| frame.min(tail)));
        }
    }
    frame
}

fn framed_members(
    r: &mut Reader<'_>,
    parts: &mut Vec<Ptr>,
    members: &[&str],
    reach: usize,
    closes: bool,
) -> Res<()> {
    let owner = r.st.block_owner.clone();
    loop {
        let frame = framed_end_at(r, owner.as_deref(), reach);
        let Some(frame) = frame else {
            if r.len().checked_sub(r.p).is_some_and(|rem| rem <= reach) {
                r.p = r.len();
                return Ok(());
            }
            return Err(bad(format!("framed block: no next object at +{}", r.p)));
        };
        if let Some(at) = (r.p..frame).find(|&q| isclass(r, q, members).unwrap_or(false)) {
            r.jump(at)?;
            let part = r.ptr(None)?;
            let last = closes && part.obj_class() == members.last().copied();
            parts.push(part);
            if last {
                // The last member class closes the block; zero bytes before
                // the owner's block tail belong to it.
                if let Some(owner) = owner.as_deref() {
                    if let Some(tail) = owner_block_tail(r, owner, reach) {
                        if tail.checked_sub(r.p).is_some_and(|len| r.zeros(r.p, len)) {
                            r.p = tail;
                        }
                    }
                }
                return Ok(());
            }
            continue;
        }
        r.jump(frame)?;
        return Ok(());
    }
}

const WELD_FRAME_REACH: usize = 2048;

/// `moWeldSymbol_c`: the named head, u16 `0`, the u16 identifier of its
/// display, a little-endian u16 count and that many objects, then a block
/// that ends at the next named object.
pub(crate) fn weldsymbol(r: &mut Reader<'_>) -> Res<V> {
    let mut n = named(r)?;
    r.expect_bytes(&[0, 0], "weld symbol u16 0")?;
    let id = r.u16()?;
    let count = r.u16()?;
    let kids = ptrs(r, usize::from(count))?;
    let mut parts = Vec::new();
    framed_members(r, &mut parts, WELD_MEMBERS, WELD_FRAME_REACH, true)?;
    n.set("id", V::from(id));
    n.set("kids", V::from(kids));
    n.set("parts", V::from(parts));
    Ok(n)
}

const DETAIL_ITEM_ZEROS: usize = 16;

pub(crate) fn single_object(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(None)?))
}

const OWNER_OBJECTS: u16 = 4096;

/// `moMoldCoreCavitySolidsData_c`: an object pointer to the owning feature, a little-endian u16
/// count and that many objects (the core and cavity bodies).
pub(crate) fn owner_objects(r: &mut Reader<'_>) -> Res<V> {
    let owner = r.ptr(None)?;
    let n = r.u16()?;
    if n > OWNER_OBJECTS {
        return Err(bad("owner object count"));
    }
    let objects = ptrs(r, usize::from(n))?;
    Ok(V::map([
        ("owner", V::from(owner)),
        ("objects", V::from(objects)),
    ]))
}

const LOOP_LINK_EDGES: u16 = 4096;
const LOOP_LINK_GAP: usize = 128;

/// The place after the zero bytes that follow an edge of a shut-off loop at `at`.
pub(crate) fn after_loop_edge(r: &Reader<'_>, at: usize) -> Option<usize> {
    let next = at.checked_add(r.zero_run(at, LOOP_LINK_GAP))?;
    (!r.zeros(next, 1)).then_some(next)
}

/// `moldLoopLink_c`: a little-endian u16 count and that many `moCompEdge_c` objects (the loop's
/// edges), each followed by zero bytes, then a little-endian u32.
pub(crate) fn loop_link(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    if n > LOOP_LINK_EDGES {
        return Err(bad("loop link edge count"));
    }
    let mut edges = Vec::new();
    for _ in 0..n {
        edges.push(V::from(r.ptr(Some(&["moCompEdge_c"]))?));
        r.p = after_loop_edge(r, r.p)
            .ok_or_else(|| bad(format!("loop link edge tail at +{}", r.p)))?;
    }
    let word = r.u32()?;
    Ok(V::map([("edges", V::List(edges)), ("word", V::from(word))]))
}

/// `moMoldPartingLineData_c`: a little-endian u32 and one object (the parting line's edge).
pub(crate) fn word_object(r: &mut Reader<'_>) -> Res<V> {
    let word = r.u32()?;
    let object = r.ptr(None)?;
    Ok(V::map([
        ("word", V::from(word)),
        ("object", V::from(object)),
    ]))
}

/// `moCompDetailItem_c`: a `moUnitComponent_c` and zero bytes up to the next
/// object.
pub(crate) fn compdetailitem(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    let Some(z) = (0..=DETAIL_ITEM_ZEROS).find(|&z| r.zeros(r.p, z) && at_obj(r, r.p, z)) else {
        return Err(bad(format!("detail item tail at +{}", r.p)));
    };
    r.skip(z);
    Ok(V::from(component))
}

/// `moParametricPoint_c`, `moAttachPointData_c`: two points as six f64.
pub(crate) fn parametricpoint(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::List(f64s(r, 6)?))
}

pub(crate) fn edgeflange(r: &mut Reader<'_>) -> Res<V> {
    feature(r, "moEdgeFlange_c")
}

const PROJECTION_FACES: u16 = 4096;

/// `moPLineProject_c` (a split line's projection): the split line, a u32,
/// a little-endian u16 count and that many face components.
pub(crate) fn plineproject(r: &mut Reader<'_>) -> Res<V> {
    let line = r.ptr(None)?;
    let flag = r.u32()?;
    let n = r.u16()?;
    if n > PROJECTION_FACES {
        return Err(bad("split line projection face count"));
    }
    let faces = ptrs(r, usize::from(n))?;
    Ok(V::map([
        ("line", V::from(line)),
        ("flag", V::from(flag)),
        ("faces", V::from(faces)),
    ]))
}

pub(crate) fn surfaxis(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 14)?;
    let rf = r.ptr(None)?;
    if let Some(kind @ ("moCylinderRef_w" | "moConeRef_w")) = rf.obj_class() {
        refgeo(r, kind)?;
    } else {
        return Err(bad(format!(
            "surface axis: reference {} {}",
            rf.kind(),
            rf.class().unwrap_or("")
        )));
    }
    Ok(list(v))
}

const MIRROR_SCOPE_LEAD: usize = 24;
const MIRROR_SCOPE_TAIL: usize = 34;
/// The bytes of a mirror body's scope block: the lead, three u32 and the
/// tail.
const MIRROR_SCOPE_BLOCK: usize = MIRROR_SCOPE_LEAD + 12 + MIRROR_SCOPE_TAIL;

const MIRROR_FACE_TAIL_REACH: usize = 32;
const MIRROR_BODY_BLOCK: usize = 60;

pub(crate) fn mirrorsolid(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moMirrorSolid_c")?;
    bodyhead(r, "moMirrorSolid_c")?;
    r.ptr(Some(PMARK))?;
    let lead = MIRROR_SCOPE_LEAD;
    if r.zeros(r.p, lead)
        && at_zeros(r, r.p, const { MIRROR_SCOPE_LEAD + 12 }, MIRROR_SCOPE_TAIL)
        && at_eq(r, r.p, MIRROR_SCOPE_BLOCK, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
    {
        r.skip(lead);
        n.set("scope", list(u32s(r, 3)?));
        r.skip(MIRROR_SCOPE_TAIL);
    }
    if let Some(faces) = mirror_faces::face_list(r, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])? {
        n.set("faces", V::List(faces.into_iter().map(V::from).collect()));
    }
    let counted = r.p.checked_add(MIRROR_BODY_BLOCK).is_some_and(|p| {
        r.pu16(p)
            .is_ok_and(|n| (1..=BODY_SELECTOR_IDS).contains(&u32::from(n)))
    }) && at_obj(r, r.p, const { MIRROR_BODY_BLOCK + 2 });
    if !r.eq(r.p, &[0, 0, 1, 0, 0, 0, 1, 0, 0, 0])
        || !(at_eq(r, r.p, 34, &1.0_f64.to_le_bytes()) || counted)
    {
        return Err(bad("mirror body block"));
    }
    r.skip(MIRROR_BODY_BLOCK);
    let nb = r.u16()?;
    if u32::from(nb) > BODY_SELECTOR_IDS {
        return Err(bad("mirror body count"));
    }
    for _ in 0..nb {
        r.ptr(None)?;
        mirror_body_ids(r)?;
    }
    if r.u32()? > 1 {
        return Err(bad("mirror body flag"));
    }
    let plane_at = r.p;
    let plane = super::with_flag(
        r,
        |st| st.sk.mirror(),
        |st, v| st.sk.set_mirror(v),
        true,
        |r| r.ptr(None),
    )?;
    let mirror_index = if let (V::Str(name), Some(plane)) = (n.get("name"), r.entity_from(plane_at))
    {
        let idx = r.mirrors.len();
        r.mirrors.push(WalkedMirror {
            name: name.clone(),
            plane,
            stored_plane: None,
        });
        Some(idx)
    } else {
        None
    };
    if plane.obj_class() == Some("moSingleFaceRef_w")
        && !isclass(r, r.p, &["moMatrixIndexHelper_c"])?
    {
        if let Some(at) = r.p.checked_add(MIRROR_FACE_TAIL_REACH).and_then(|limit| {
            (r.p..limit).find(|&t| {
                r.zeros(t, 10)
                    && t.checked_add(10)
                        .is_some_and(|p| r.pu32(p).is_ok_and(|id| id != 0))
                    && t.checked_add(14).is_some_and(|p| r.zeros(p, 4))
                    && t.checked_add(26).is_some_and(|p| r.eq(p, &M12345[..8]))
            })
        }) {
            r.p = at;
            n.set("plane tail", contact::face_selection_tail(r)?);
        }
    }
    if !isclass(r, r.p, &["moMatrixIndexHelper_c"])? {
        r.expect_zeros(4, "mirror body plane u32 0")?;
    }
    r.ptr(Some(&["moMatrixIndexHelper_c"]))?;
    // The first word is i32 `-1` or u32 `0`.
    selector_with_zero_words(r, "mirror body tail")?;
    let slots = r.u32()?;
    let mut tail = vec![0; 6];
    tail.extend_from_slice(&[1, 1]);
    tail.extend_from_slice(&[0; 9]);
    let bare =
        (MIRROR_TAIL_BARE..=MIRROR_TAIL_BARE_REACH).find(|&z| r.zeros(r.p, z) && at_obj(r, r.p, z));
    let short = if bare.is_some() {
        bare
    } else {
        // A tail that ends six zero bytes after its bytes `01 01`, or right after them, with no
        // plane flag.
        [MIRROR_TAIL_SHORT, MIRROR_TAIL_FLAGS]
            .into_iter()
            .find(|&len| {
                // The first byte can be a flag byte `1`.
                (r.eq(r.p, &tail[..len]) || (r.eq(r.p, &[1]) && at_eq(r, r.p, 1, &tail[1..len])))
                    && at_obj(r, r.p, len)
            })
            .or_else(|| {
                // The stream ends with zero bytes after the bytes `01 01`.
                let after_flags = r.p.checked_add(MIRROR_TAIL_FLAGS)?;
                let rest = r.len().checked_sub(after_flags)?;
                (r.eq(r.p, &tail[..MIRROR_TAIL_FLAGS]) && r.zeros(after_flags, rest))
                    .then(|| MIRROR_TAIL_FLAGS.checked_add(rest))
                    .flatten()
            })
    };
    if let Some(len) = short {
        r.skip(len);
        return Ok(V::map([
            ("n", n),
            ("bodies", V::from(nb)),
            ("slots", V::from(slots)),
        ]));
    }
    if r.byte(r.p)? == 1 && at_eq(r, r.p, 1, &tail[1..]) {
        // A flag byte `1` in place of the first zero byte.
        r.skip(tail.len());
    } else {
        r.expect_bytes(&tail, "mirror body tail end")?;
    }
    if r.len()
        .checked_sub(r.p)
        .is_some_and(|rest| rest < 4 && r.zeros(r.p, rest))
    {
        r.p = r.len();
        return Ok(V::map([
            ("n", n),
            ("bodies", V::from(nb)),
            ("slots", V::from(slots)),
        ]));
    }
    let mut stored_plane = None;
    match r.u32()? {
        0 => {}
        1 => {
            let point = [r.f64()?, r.f64()?, r.f64()?];
            let normal = [r.f64()?, r.f64()?, r.f64()?];
            stored_plane = Some((point, normal));
        }
        _ => return Err(bad("mirror body plane flag")),
    }
    if let Some((point, normal)) = stored_plane {
        if let Some(index) = mirror_index {
            r.mirrors[index].stored_plane = Some((point, normal));
        }
        n.set(
            "plane_point",
            list(point.into_iter().map(V::from).collect()),
        );
        n.set(
            "plane_normal",
            list(normal.into_iter().map(V::from).collect()),
        );
    }
    Ok(V::map([
        ("n", n),
        ("bodies", V::from(nb)),
        ("slots", V::from(slots)),
    ]))
}

/// The bytes of a mirror body tail that ends at the next object: six zero
/// bytes, two bytes `1` and six zero bytes.
const MIRROR_TAIL_SHORT: usize = 14;
/// The length of a mirror body tail that ends after its bytes `01 01`.
const MIRROR_TAIL_FLAGS: usize = 8;
const MIRROR_TAIL_BARE: usize = 8;
const MIRROR_TAIL_BARE_REACH: usize = 32;

const MOVE_COPY_POINT_GAP: usize = 24;
const MOVE_COPY_AXIS_LEAD: usize = 128;
const MOVE_COPY_NULL_GAP: usize = 12;
const MOVE_COPY_BODIES: u16 = 4096;
const MOVE_COPY_TAIL_REACH: usize = 512;

/// `moMoveCopyBodyData_c`: a point reference, zero bytes, a little-endian
/// u16 count and that many bodies, each followed by a little-endian u32
/// count, that many body identifiers, i32 `-1` and eight zero bytes, then a
/// 3x3 rotation of nine f64 and the transform block up to the
/// `moMatrixIndexHelper_c` object.
pub(crate) fn movecopydata(r: &mut Reader<'_>) -> Res<V> {
    let data = r.p;
    let point = r.ptr(None)?;
    let reference = (!point.is_null()).then(|| TurnReference {
        line: point.obj_class() == Some("moLineRef_w"),
        entity: r.entity_in(data..r.p),
    });
    let mut axis = V::None;
    if point.obj_class() == Some("moLineRef_w") {
        // A line reference: zero bytes and the line's axis tail.
        if let Some(z) = (0..MOVE_COPY_AXIS_LEAD)
            .find(|&z| r.zeros(r.p, z) && at_eq(r, r.p, z, &[1, 0, 0, 0, 0, 0, 0, 0]))
        {
            r.skip(z);
            axis = axistail(r)?;
        }
    }
    let gap =
        if r.zeros(r.p, MOVE_COPY_POINT_GAP) && at_obj(r, r.p, const { MOVE_COPY_POINT_GAP + 2 }) {
            MOVE_COPY_POINT_GAP
        } else {
            MOVE_COPY_NULL_GAP
        };
    r.expect_zeros(gap, "move/copy data zero bytes")?;
    let n = r.u16()?;
    if n > MOVE_COPY_BODIES {
        return Err(bad("move/copy data body count"));
    }
    let mut bodies = Vec::new();
    for _ in 0..n {
        let body = r.ptr(None)?;
        // The last two words are `0`, or an identifier and a value.
        let (ids, [end, words @ ..]) = body_selector(r)?;
        if end != V::from(u32::MAX) {
            return Err(bad("move/copy data -1"));
        }
        let words = words.to_vec();
        bodies.push(V::List(vec![V::from(body), V::List(ids), V::List(words)]));
    }
    body_move::note(r, data, r.p, reference, n);
    let rotation = f64s(r, 9)?;
    let Some(tail) = r.p.checked_add(MOVE_COPY_TAIL_REACH).and_then(|limit| {
        (r.p..limit)
            .find(|&q| isclass(r, q, &["moMatrixIndexHelper_c"]).unwrap_or(false))
            .or_else(|| {
                (r.p..limit).find(|&q| objat(r, q) && isclass(r, q, DISPLAY).unwrap_or(false))
            })
    }) else {
        return Err(bad("move/copy data tail"));
    };
    r.jump(tail)?;
    Ok(V::map([
        ("point", V::from(point)),
        ("axis", axis),
        ("bodies", V::List(bodies)),
        ("rotation", V::from(rotation)),
    ]))
}

const EXTEND_KEEPER_REACH: usize = 1024;

fn bytes_to_next_object(r: &mut Reader<'_>, reach: usize, what: &str) -> Res<Vec<u8>> {
    let Some(next) = next_object_within(r, r.p, reach)? else {
        return Err(bad(format!("{what} end at +{}", r.p)));
    };
    let len = next
        .checked_sub(r.p)
        .ok_or_else(|| bad(format!("{what} span")))?;
    let bytes = r.slice(r.p, len).to_vec();
    r.jump(next)?;
    Ok(bytes)
}

pub(crate) fn extendkeeper(r: &mut Reader<'_>) -> Res<V> {
    let bytes = bytes_to_next_object(r, EXTEND_KEEPER_REACH, "extend keeper")?;
    Ok(V::Bytes(bytes))
}

const PLANAR_FACE_VALUES: usize = 6;

/// `moPlanarFaceGeom_c`: a point and its normal, as six f64.
pub(crate) fn planarfacegeom(r: &mut Reader<'_>) -> Res<V> {
    Ok(list(f64s(r, PLANAR_FACE_VALUES)?))
}

pub(crate) fn faceblendpair(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(ptrs(r, 2)?))
}

const FACE_BLEND_ITEM_REACH: usize = 64;

/// `moFaceBlendItem_c`: a face reference, then zero bytes and the version
/// up to the next object.
pub(crate) fn faceblenditem(r: &mut Reader<'_>) -> Res<V> {
    let face = r.ptr(None)?;
    let Some(next) = find_in(r.p, FACE_BLEND_ITEM_REACH, |q| objat(r, q)) else {
        return Err(bad(format!("face blend item end at +{}", r.p)));
    };
    let version = (r.p..next)
        .find(|&q| q.checked_add(4).is_some_and(|end| end <= next) && isver(r, q))
        .map(|q| r.pu32(q))
        .transpose()?;
    r.jump(next)?;
    Ok(V::map([
        ("face", V::from(face)),
        ("version", V::from(version)),
    ]))
}

const ORDERED_FACE_ARRAY_ZEROS: usize = 18;

/// `moOrderedFaceArray_c`: a little-endian u32 count, zero in an empty
/// array, and 18 zero bytes.
pub(crate) fn orderedfacearray(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    if n != 0 {
        return Err(bad("ordered face array count"));
    }
    r.expect_zeros(ORDERED_FACE_ARRAY_ZEROS, "ordered face array zeros")?;
    Ok(V::from(n))
}

pub(crate) fn uintarray(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    if n > 65536 {
        return Err(bad("uint array count"));
    }
    Ok(list(u32s(r, n)?))
}

/// `su_CWordArray`: a little-endian u16 count and that many u16.
pub(crate) fn wordarray(r: &mut Reader<'_>) -> Res<V> {
    let count = r.u16()?;
    read_values(r, usize::from(count), Reader::u16).map(list)
}

fn mirror_body_ids(r: &mut Reader<'_>) -> Res<V> {
    let (ids, words) = body_selector(r)?;
    Ok(list(vec![list(ids), list(words.into())]))
}

const MATRIX_HELPER_ARRAYS: u16 = 64;

/// `moMatrixIndexHelper_c`: a little-endian u16 count *a*, *a* pairs of a
/// `suUIntArray` and a little-endian u32, a little-endian u16 count and that
/// many objects, each but the last followed by a mirrored body's
/// identifiers.
pub(crate) fn matrixhelper(r: &mut Reader<'_>) -> Res<V> {
    let a = r.u16()?;
    if a > MATRIX_HELPER_ARRAYS {
        return Err(bad("matrix helper array count"));
    }
    let mut arrays = Vec::new();
    for _ in 0..a {
        let arr = r.ptr(Some(&["suUIntArray"]))?;
        let b = r.u32()?;
        arrays.push(V::List(vec![V::from(arr), V::from(b)]));
    }
    let k = r.u16()?;
    if u32::from(k) > BODY_SELECTOR_IDS {
        return Err(bad("matrix helper count"));
    }
    let mut objs = Vec::new();
    for i in 0..k {
        objs.push(V::from(r.ptr(None)?));
        if i.checked_add(1).is_some_and(|next| next < k) {
            objs.push(mirror_body_ids(r)?);
        }
    }
    Ok(list(vec![V::from(a), V::List(arrays), V::List(objs)]))
}

const HOLE_BODY_FLAGS_REACH: usize = 64;

/// The count of a hole's body identifiers at the reader: a u32 count, that many u32, four u32 and
/// bytes of `0` and `1` up to the mark record.
fn hole_body_ids_at(r: &Reader<'_>) -> Option<u32> {
    let k = r.pu32(r.p).ok()?;
    let after =
        r.p.checked_add(body_selector_len(r, r.p)?)?
            .checked_add(4)?;
    let limit = after.checked_add(HOLE_BODY_FLAGS_REACH)?;
    (after..limit)
        .find(|&q| isclass(r, q, PMARK).unwrap_or(false))
        .filter(|&at| {
            at.checked_sub(after)
                .is_some_and(|len| r.slice(after, len).iter().all(|&b| b <= 1))
        })
        .map(|_| k)
}

pub(crate) fn holewzd(reader: &mut Reader<'_>) -> Res<V> {
    let count_ = feature(reader, "moHoleWzd_c")?;
    if reader
        .len()
        .checked_sub(reader.p)
        .is_some_and(|rem| reader.zeros(reader.p, rem))
    {
        return Ok(count_);
    }
    let hd = bodyhead(reader, "moHoleWzd_c")?;
    if hd_x_is_1(&hd) {
        units(reader)?;
    }
    let scope_at = reader.p;
    let scope = hole_data::read_body_scope(reader)?;
    let oid = count_
        .get("oid")
        .as_int()
        .and_then(|oid| u32::try_from(oid).ok());
    let ids = scope.get("ids").as_list().and_then(|ids| {
        ids.iter()
            .map(|id| u32::try_from(id.as_int()?).ok())
            .collect::<Option<Vec<_>>>()
    });
    if let (Some(oid), Some(ids)) = (oid, ids) {
        reader.hole_scopes.push((oid, ids));
    }
    if let (Some(oid), Some(bodies)) = (oid, scope.get("bodies").as_list()) {
        reader.hole_targets.push((oid, scope_at, bodies.len()));
    }
    if let Some(at) = reader
        .p
        .checked_add(HOLE_BODY_FLAGS_REACH)
        .and_then(|limit| (reader.p..limit).find(|&q| isclass(reader, q, PMARK).unwrap_or(false)))
        .filter(|&at| at > reader.p)
        .filter(|&at| {
            at.checked_sub(reader.p)
                .is_some_and(|len| reader.slice(reader.p, len).iter().all(|&b| b <= 1))
        })
    {
        // Bytes of `0` and `1` before the mark record.
        reader.jump(at)?;
    }
    reader.ptr(Some(PMARK))?;
    let data_header = if hole_data::read_face_form(reader)? {
        None
    } else {
        Some(hole_data::read_header(reader)?)
    };
    // The names, the words and the designation that
    // [`crate::resolved_features::holes::catalog`] reads.
    hole_data::read_designation(reader)?;
    f64s(reader, 5)?;
    reader.cstring()?;
    reader.u32()?;
    reader.u32()?;
    let desc = reader.cstring()?;
    reader.cstring()?;
    reader.u32()?;
    reader.u32()?;
    reader.cstring()?;
    let inst = hole_data::read_instances(reader)?;
    reader.cstring()?;
    hole_data::read_catalog_words(reader)?;
    let catalog_data = if hole_data::take_short_catalog_prefix(reader) {
        Vec::new()
    } else {
        let native = hole_data::read_catalog_tail(reader)?;
        reader.cstring()?;
        reader.cstring()?;
        if !hole_data::ends_after_catalogue_names(reader) {
            hole_data::read_close(reader)?;
        }
        native.to_vec()
    };
    Ok(V::map([
        ("n", count_),
        ("description", V::from(desc)),
        (
            "depth",
            data_header
                .as_ref()
                .map_or(V::None, |header| V::from(header.depth)),
        ),
        ("head", hd),
        ("body_scope", scope),
        (
            "header_native",
            V::Bytes(
                data_header
                    .as_ref()
                    .map_or_else(Vec::new, |header| header.native.to_vec()),
            ),
        ),
        ("catalog_native", V::Bytes(catalog_data)),
        ("instances", list(inst)),
    ]))
}

pub(crate) fn moldfolder(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moMoldSrfBodyFolder_c")?;
    r.expect_zeros(12, "mold folder 12 zero")?;
    r.u32()?;
    Ok(n)
}

const REF_SURFACE_SHORT_TAIL: usize = 36;

pub(crate) fn refsurface(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moRefSurface_c")?;
    let k = r.u16()?;
    if k > 4096 {
        return Err(bad("ref surface count"));
    }
    ptrs(r, usize::from(k))?;
    let k2 = r.u16()?;
    if k2 > 4096 {
        return Err(bad("ref surface edge count"));
    }
    ptrs(r, usize::from(k2))?;
    r.skip(62);
    r.ptr(Some(PMARK))?;
    if r.zeros(r.p, 2) && at_class(r, r.p, 2, PMARK)? {
        // u16 `0` and a second mark record.
        r.skip(2);
        r.ptr(Some(PMARK))?;
    }
    let short = r.zeros(r.p, 14)
        && at_eq(r, r.p, 14, &[4, 0, 0, 0])
        && at_zeros(r, r.p, 18, 6)
        && at_eq(r, r.p, 24, &[1, 0, 0, 0, 1, 0, 0, 0])
        && at_zeros(r, r.p, 32, 4)
        && (r.p.checked_add(REF_SURFACE_SHORT_TAIL) == Some(r.len())
            || at_obj(r, r.p, REF_SURFACE_SHORT_TAIL)
            || at_eq(r, r.p, const { REF_SURFACE_SHORT_TAIL + 4 }, &STRING_MARKER));
    if short {
        r.skip(REF_SURFACE_SHORT_TAIL);
    } else if !r.zeros(r.p, 14) || !at_zeros(r, r.p, 18, 10) || !at_zeros(r, r.p, 36, 8) {
        return Err(bad(format!("ref surface tail at +{}", r.p)));
    } else {
        r.skip(44);
    }
    Ok(V::map([
        ("n", n),
        ("faces", V::from(k)),
        ("edges", V::from(k2)),
    ]))
}

pub(crate) fn onebend(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moOneBend_c")?;
    reader.skip(122);
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let cf = reader.ptr(Some(&["moCompFeature_c"]))?;
    if let Some(lead) = bend_data::null_feature_lead(reader, &cf)? {
        reader.skip(lead);
    } else {
        reader.skip(33);
        reader.ptr(Some(&["moCompEdge_c"]))?;
    }
    displays(reader, &mut dims)?;
    if reader
        .p
        .checked_add(8)
        .is_some_and(|end| end <= reader.len())
        && reader.eq(reader.p, &[0x00, 0x00, 0x80, 0x00, 0x08, 0x00, 0x00, 0x00])
    {
        reader.skip(608);
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    if let Some(end) = conversion_bend_end(reader) {
        // A bend of a solid converted to sheet metal ends with its block trailer; the
        // conversion's own block tail and fields follow.
        reader.jump(end)?;
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    let framed = dims.len();
    let tail =
        reader.attempt(|reader| framed_tail(reader, &mut dims, "bend tail: no next object"))?;
    if tail.is_ok() {
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    dims.truncate(framed);
    if let Some(end) = named_object_within(reader, reader.p, BEND_WINDOW, false) {
        reader.jump(end)?;
        return Ok(V::map([("n", count), ("cf", V::from(cf))]));
    }
    let end = bend_later_tail(reader, &mut dims)?;
    reader.jump(end)?;
    Ok(V::map([
        ("n", count),
        ("cf", V::from(cf)),
        ("framed", V::from(true)),
    ]))
}

fn framed_tail(reader: &mut Reader<'_>, dims: &mut Vec<Ptr>, missing: &str) -> Res<()> {
    framed_tail_from(reader, dims, missing, &[], FRAME_REACH)
}

pub(crate) fn framed_tail_from(
    reader: &mut Reader<'_>,
    dims: &mut Vec<Ptr>,
    missing: &str,
    before_frame: &[&str],
    frame_reach: usize,
) -> Res<()> {
    let mut objects = false;
    let owner = reader
        .st
        .block_owner
        .take()
        .filter(|owner| bend_data::bounds_tail(reader, owner));
    let end = loop {
        if let Some(z) = (0..=FRAMED_BLOB_LEAD).find(|&z| {
            reader.zeros(reader.p, z)
                && reader.p.checked_add(z).is_some_and(|pz| {
                    isblob(reader, pz).unwrap_or(false)
                        && at_byte_ok(reader, pz, BLOB_ZLIB_HEADER_AT, |b| b == ZLIB_HEADER)
                })
        }) {
            // A compressed body at the start of the block.
            reader.skip(z);
            super::sketch::blob(reader)?;
            continue;
        }
        let frame = framed_end_at(reader, owner.as_deref(), frame_reach);
        let reach = frame
            .and_then(|frame| frame.checked_sub(reader.p))
            .map_or(BEND_VIEW_REACH, |span| BEND_VIEW_REACH.max(span));
        if let Some(end) = framed_points_end(reader) {
            // Zero bytes, a u32 count and that many points (three f64), then zero bytes.
            reader.p = end;
            continue;
        }
        if let Some(end) = framed_id_lists_end(reader) {
            // Identifier lists: no objects among them.
            reader.p = end;
            continue;
        }
        if let Some(end) = super::refs::selector_words_end(reader) {
            reader.p = end;
            continue;
        }
        if let Some(end) = super::refs::counted_words_end(reader) {
            reader.p = end;
            continue;
        }
        if let Some(end) = named_frame_end(reader, reach) {
            // A name, a u32, byte `1`, a frame of twelve f64 and f64 `1`: no objects among them.
            reader.p = end;
            continue;
        }
        if let Some(end) = framed_id_map_end(reader) {
            if let Some(mark) = (reader.p..end).find(|&q| {
                reader.eq(q, &[1, 0, 0, 0]) && at_class_ok(reader, q, 4, &["moPMarkRecord_c"])
            }) {
                reader.p = mark
                    .checked_add(4)
                    .ok_or_else(|| bad("framed id map mark offset"))?;
                dims.push(read_framed_member(reader)?);
                objects = true;
                continue;
            }
            reader.jump(end)?;
            continue;
        }
        if let Some(end) = view_frames_end(reader, reader.p) {
            reader.jump(end)?;
            continue;
        }
        if let Some(end) = (0..=super::idrep::KEEPER_GROUPS_LEAD)
            .step_by(2)
            .filter(|&z| reader.zeros(reader.p, z))
            .find_map(|z| {
                reader
                    .p
                    .checked_add(z)
                    .and_then(|p| super::idrep::keeper_groups_end(reader, p))
            })
        {
            // An identifier keeper's groups written in place: no objects among them.
            reader.p = end;
            continue;
        }
        let first_next = next_object_within(reader, reader.p, reach)?;
        if let Some(at) = blob_around_next(reader, reach, first_next) {
            reader.p = at;
            super::sketch::blob(reader)?;
            continue;
        }
        if let Some(next) = objects
            .then(|| framed_end::named_end(reader, first_next, frame))
            .transpose()?
            .flatten()
        {
            break next;
        }
        if objects || !before_frame.is_empty() {
            if let Some(next) = first_next
                .filter(|&next| frame.is_none_or(|frame| next < frame))
                .filter(|&next| objects || isclass(reader, next, before_frame).unwrap_or(false))
                .filter(|&next| !(objects && false_mark_at(reader, next)))
            {
                reader.jump(next)?;
                dims.push(read_framed_member(reader)?);
                objects = true;
                continue;
            }
        }
        if let Some(end) = frame {
            break end;
        }
        let Some(next) = first_next else {
            if let Some(at) = reader.p.checked_add(reach).and_then(|limit| {
                (reader.p..limit).find_map(|q| {
                    if reader.eq(q, &[1, 0, 0, 0])
                        && q.checked_add(4)
                            .is_some_and(|p| isblob(reader, p).unwrap_or(false))
                    {
                        q.checked_add(4)
                    } else {
                        (reader.eq(q, &[1])
                            && q.checked_add(1)
                                .is_some_and(|p| isblob(reader, p).unwrap_or(false)))
                        .then(|| q.checked_add(1))
                        .flatten()
                    }
                })
            }) {
                // A count of one (a u32 or a byte) and a compressed body in
                // the block: read it and look on.
                reader.p = at;
                super::sketch::blob(reader)?;
                continue;
            }
            if reader
                .len()
                .checked_sub(reader.p)
                .is_some_and(|rem| rem <= BEND_VIEW_REACH)
            {
                break reader.len();
            }
            if let Some(next) = next_named_object(reader, reader.p, FRAME_VALUES_REACH)? {
                break next;
            }
            if let Some(next) = next_object_within(reader, reader.p, FRAME_VALUES_REACH)?
                .filter(|&next| reader.eq(next, &[0xff, 0xff]))
            {
                // A class declaration after values that run past the scan's reach.
                reader.jump(next)?;
                dims.push(read_framed_member(reader)?);
                objects = true;
                continue;
            }
            return Err(bad(format!("{missing} at +{}", reader.p)));
        };
        if objects && false_mark_at(reader, next) {
            if let Some(named) = next
                .checked_add(1)
                .map(|p| next_named_object(reader, p, FRAME_VALUES_REACH))
                .transpose()?
                .flatten()
            {
                break named;
            }
        }
        reader.jump(next)?;
        if isclass(reader, next, DISPLAY)? {
            displays(reader, dims)?;
        } else {
            dims.push(read_framed_member(reader)?);
            objects = true;
        }
    };
    reader.jump(end)?;
    Ok(())
}

const LATE_MARK_WORD_MAX: u32 = 0x00ff_ffff;

/// The end of a block's identifier lists: u32 `1`, a little-endian u16 count
/// *n* and *n* u16 identifiers, six zero bytes, u32 *n* and *n* u32
/// identifiers.
fn framed_id_lists_end(r: &Reader<'_>) -> Option<usize> {
    let limit = r.p.checked_add(ID_LISTS_LEAD)?;
    let start = (r.p..limit)
        .find(|&q| {
            q.checked_sub(r.p).is_some_and(|len| r.zeros(r.p, len)) && r.eq(q, &[1, 0, 0, 0])
        })?
        .checked_add(4)?;
    let n = r.pu16(start).ok().filter(|&n| n != 0)?;
    let n = usize::from(n);
    let wide = start.checked_add(2)?.checked_add(2_usize.checked_mul(n)?)?;
    let gap_end = wide.checked_add(ID_LISTS_GAP)?;
    if !r.zeros(wide, ID_LISTS_GAP) || r.pu32(gap_end).ok()? != u32::try_from(n).ok()? {
        return None;
    }
    gap_end.checked_add(4)?.checked_add(4_usize.checked_mul(n)?)
}

/// The most zero bytes before an identifier list block's u32 `1`.
const ID_LISTS_LEAD: usize = 16;
/// The zero bytes between its u16 and u32 identifier lists.
const ID_LISTS_GAP: usize = 6;

/// The end of a named frame within `reach` bytes with no object before it: a
/// `CString`, a u32, byte `1`, twelve f64 and f64 `1`.
fn named_frame_end(r: &Reader<'_>, reach: usize) -> Option<usize> {
    let mut from = r.p;
    let limit = r.p.checked_add(reach)?;
    while let Some(at) = r.find(&STRING_MARKER, from, limit) {
        from = at.checked_add(1)?;
        let Some(values) = r.cstring_end(at) else {
            continue;
        };
        let end = values.checked_add(NAMED_FRAME_VALUES)?;
        let flag_at = values.checked_add(4)?;
        if r.byte(flag_at).is_ok_and(|b| b == 1) && frame_end(r, flag_at) == Some(end) {
            return (!(r.p..at).any(|q| objat(r, q))).then_some(end);
        }
    }
    None
}

/// The bytes of a named frame after its name: a u32, byte `1`, twelve f64 and f64 `1`.
const NAMED_FRAME_VALUES: usize = 4 + 1 + 13 * 8;

/// Whether a mark record tag at `at` after a framed block's other objects is part of a value: its
/// third u32 exceeds [`LATE_MARK_WORD_MAX`].
fn false_mark_at(r: &Reader<'_>, at: usize) -> bool {
    isclass(r, at, PMARK).unwrap_or(false)
        && !r.eq(at, &[0xff, 0xff])
        && at_pu32_ok(r, at, 10, |w| w > LATE_MARK_WORD_MAX)
}

const FRAMED_IDENTITY_OWNERS: &[&str] = &[
    "moEmboss_c",
    "moSculpt_c",
    "moExtendRefSurface_c",
    "moTrimRefSurface_c",
    "moUnTrimRefSurf_c",
    "moSplit_c",
    "moDelFace_c",
    "moSewRefSurface_c",
];
const FRAMED_IDENTITY_REACH: usize = 256;
const FRAMED_IDENTITY_MAX: u16 = 4096;

fn framed_identity_list(r: &Reader<'_>) -> Option<usize> {
    let limit = r.p.checked_add(FRAMED_IDENTITY_REACH)?;
    (r.p..limit).find(|&q| {
        r.pu16(q)
            .is_ok_and(|n| (1..=FRAMED_IDENTITY_MAX).contains(&n))
            && q.checked_add(2).is_some_and(|p| rep_declared_at(r, p))
    })
}

fn read_framed_member(reader: &mut Reader<'_>) -> Res<Ptr> {
    let outer = std::mem::replace(&mut reader.st.core.framed, true);
    let member = reader.ptr(None);
    reader.st.core.framed = outer;
    let member = member?;
    if member.obj_class() == Some("moLineRef_w") && !objat(reader, reader.p) {
        bend_data::line_tail(reader)?;
    }
    Ok(member)
}

const FRAME_VALUES_REACH: usize = 16384;

/// The position of the next named feature (an object followed at once by its `moNodeName_c`)
/// within `reach` of `from`, when no other object stands before it.
pub(crate) fn next_named_object(r: &Reader<'_>, from: usize, reach: usize) -> Res<Option<usize>> {
    let Some(next) = next_object_within(r, from, reach)? else {
        return Ok(None);
    };
    Ok(isclass(r, r.body_at(next)?, &["moNodeName_c"])?.then_some(next))
}

/// A u16 back-reference, or the long form (u16 `0x7fff` and a u32) that a
/// stream past index `0x7ffe` writes; returns the index.
pub(crate) fn short_or_long_ref(r: &mut Reader<'_>) -> Res<u32> {
    if r.pu16(r.p)? == LONG_TAG_WORD {
        r.skip(2);
        return r.u32();
    }
    Ok(u32::from(r.u16()?))
}

pub(crate) fn bodyref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(Some(&["moCompBody_c"]))?))
}

const COMP_BODY_REACH: usize = 600;
const COMP_BODY_CONTEXT_REACH: usize = 65_536;

pub(crate) fn compbody(r: &mut Reader<'_>) -> Res<V> {
    let component = r.obj(Some(UCS))?;
    if component.obj_class() == Some("moContextUnitComponent_c") {
        if let Some(ext) = r.p.checked_add(COMP_BODY_REACH).and_then(|limit| {
            (r.p..limit).find(|&q| isclass(r, q, &["moExtObject_c"]).unwrap_or(false))
        }) {
            // An in-context body: the component transforms, the external object of the
            // source document, then its identifier maps up to the next object.
            let transforms_len = ext
                .checked_sub(r.p)
                .ok_or_else(|| bad("in-context component transforms span"))?;
            let transforms = r.slice(r.p, transforms_len).to_vec();
            r.p = ext;
            let source = r.ptr(Some(&["moExtObject_c"]))?;
            let Some(next) = next_object_within(r, r.p, COMP_BODY_CONTEXT_REACH)? else {
                return Err(bad(format!(
                    "in-context component body: no next object after +{}",
                    r.p
                )));
            };
            let maps_len = next
                .checked_sub(r.p)
                .ok_or_else(|| bad("in-context component maps span"))?;
            let maps = r.slice(r.p, maps_len).to_vec();
            r.jump(next)?;
            return Ok(V::map([
                ("transforms", V::Bytes(transforms)),
                ("source", V::from(source)),
                ("maps", V::Bytes(maps)),
            ]));
        }
    }
    let q = r.p;
    let mut k = None;
    if let Some(limit) = r.p.checked_add(COMP_BODY_REACH) {
        for p in r.p..limit {
            if isblob(r, p)? && at_eq(r, p, 10, &BLOB_MARK) {
                k = Some(p);
                break;
            }
        }
    }
    let Some(k) = k else {
        return Err(bad("component body: no compressed body"));
    };
    if component.obj_class() == Some("moContextUnitComponent_c") {
        // The component transforms are values: a word of an f64 opens no object.
        r.p = k;
    } else {
        r.jump(k)?;
    }
    sketch::blob(r)?;
    let gap = k.checked_sub(q).ok_or_else(|| bad("component body gap"))?;
    Ok(V::map([("gap", len_v(gap)?)]))
}

pub(crate) fn cfgtable(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moNativeConfigurationTableFeature_c")?;
    r.cstring()?;
    r.expect_bytes(&zff_twelve(4, 0), "configuration table -1")?;
    Ok(n)
}

pub(crate) fn abspoint(r: &mut Reader<'_>) -> Res<V> {
    Ok(list(f64s(r, 3)?))
}

/// The zero bytes a combine feature writes after its version word when it
/// writes no i32 `-1`.
const COMBINE_BARE_ZEROS: usize = 20;

pub(crate) fn combine(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moCombineBodies_c")?;
    let hd = bodyhead(r, "moCombineBodies_c")?;
    if hd_x_is_1(&hd) {
        units(r)?;
    }
    r.ptr(Some(PMARK))?;
    r.ptr(None)?;
    let (_, word) = selector_with_zero_words(r, "combine 8 zero")?;
    let nt = r.u16()?;
    let mut handled = false;
    for i in 0..nt {
        let tool = r.ptr(None)?;
        if tool.obj_class() == Some("moSolidRef_w") && selector_lead(r).is_some() {
            // The tool body's selector and handle block.
            selector_after_zeros(r)?;
            up_to_body_handle(r)?;
            handled = true;
        } else if i.checked_add(1).is_some_and(|next| next < nt)
            && !objat(r, r.p)
            && r.pu32(r.p).is_ok_and(|k| k <= BODY_SELECTOR_IDS)
        {
            // A tool's own identifiers and handle block before the next tool.
            combine_tool_head(r)?;
            let Some(next) = find_in(r.p, COMBINE_TOOL_TAIL_REACH, |q| objat(r, q)) else {
                return Err(bad(format!("combine tool tail at +{}", r.p)));
            };
            r.jump(next)?;
        }
    }
    if handled && combine_end(r) {
        // The tools hold the handle blocks; the closing word follows them.
        return Ok(V::map([("n", n), ("word", word), ("tools", V::from(nt))]));
    }
    combine_tool_head(r)?;
    if r.zeros(r.p, COMBINE_BARE_ZEROS) {
        // No i32 `-1`: zero bytes up to the closing word.
        r.skip(COMBINE_BARE_ZEROS);
    } else if let Some(z) = [12_usize, 8].into_iter().find(|&z| {
        r.zeros(r.p, z)
            && r.p
                .checked_add(z)
                .is_some_and(|pz| !r.zeros(pz, 4) && !r.ffs(pz, 4))
            && r.p
                .checked_add(z)
                .and_then(|pz| pz.checked_add(4))
                .is_some_and(|p| r.zeros(p, 4))
    }) {
        // An identifier in place of the i32 `-1` (after eight zero bytes when the run has two
        // i32 `-12345`), and u32 `0`.
        r.skip(z);
        r.u32()?;
        r.skip(4);
    } else if !r.eq(r.p, &zff_twelve(4, 0)) {
        return Err(bad(format!("combine -1 at +{}", r.p)));
    } else if !at_zeros(r, r.p, 16, 4) && at_zeros(r, r.p, 20, 8) {
        r.skip(16);
        // An identifier in place of the first u32 `0` after the i32 `-1`.
        r.u32()?;
        r.expect_zeros(4, "combine u32 0 after the identifier")?;
    } else {
        r.skip(16);
        r.expect_zeros(8, "combine 8 zero after -1")?;
    }
    if !combine_end(r) {
        return Err(bad("combine end"));
    }
    Ok(V::map([("n", n), ("word", word), ("tools", V::from(nt))]))
}

const COMBINE_HANDLE_REACH: usize = 80;
const COMBINE_TOOL_TAIL_REACH: usize = 32;

/// A combine tool's identifiers (a u32 count and the u32 identifiers), a u32 and its handle block
/// up to the version after the -12345 run.
fn combine_tool_head(r: &mut Reader<'_>) -> Res<()> {
    body_id_list(r)?;
    r.u32()?;
    let limit = add_or(r.p, COMBINE_HANDLE_REACH, "combine handle reach")?;
    let run = r
        .find(&M12345, r.p, limit)
        .and_then(|j| j.checked_add(M12345.len()))
        .or_else(|| {
            // Two i32 `-12345` in place of three.
            r.find(&M12345[..8], r.p, limit)
                .filter(|&j| j.checked_add(8).is_some_and(|j8| !r.eq(j8, &M12345[..4])))
                .and_then(|j| j.checked_add(8))
        });
    let Some(end) = run else {
        return Err(bad("combine handle block"));
    };
    r.p = end;
    r.expect_zeros(4, "combine u32 0")?;
    r.u32()?;
    Ok(())
}

/// Reads a combine feature's closing word (u32 `0` or `1`, its operation, and an optional zero
/// byte) when the next object follows it.
fn combine_end(r: &mut Reader<'_>) -> bool {
    for l in [4_usize, 5] {
        let word = u32::from(r.eq(r.p, &[1, 0, 0, 0]));
        let head = word == 1 || r.zeros(r.p, 4);
        // The bytes from 4 to `l` are zero; none where `l` is 4.
        let pad = l == 4
            || (r
                .p
                .checked_add(4)
                .is_some_and(|p4| l.checked_sub(4).is_some_and(|len| r.zeros(p4, len))));
        if head
            && pad
            && r.p
                .checked_add(l)
                .is_some_and(|end| end == r.len() || objat(r, end))
        {
            r.combine_words.push((r.p, word));
            r.skip(l);
            return true;
        }
    }
    false
}

/// `moCenterEdgeRefPointData_c`: the edge's circle reference (a
/// `moCircleRef_w`) and u32 `0`, or the edge's handle block and values up to the next named
/// object.
pub(crate) fn edgecentrepoint(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let circle = r.ptr(None)?;
    r.note_point_reference(start..r.p, PointPlace::EdgeCenter);
    if let Some(next) = find_within(r, &M12345, r.p, EDGE_CENTRE_HANDLE_REACH)
        .and_then(|run| next_named_object(r, run, EDGE_CENTRE_VALUES_REACH).transpose())
        .transpose()?
    {
        // The edge's handle block, the circle's values and flag words up to the next named
        // object.
        let len = next
            .checked_sub(r.p)
            .ok_or_else(|| bad("edge centre point values span"))?;
        let values = r.slice(r.p, len).to_vec();
        r.jump(next)?;
        return Ok(V::map([
            ("circle", V::from(circle)),
            ("values", V::Bytes(values)),
        ]));
    }
    r.expect_zeros(4, "edge centre point u32 0")?;
    Ok(V::from(circle))
}

const EDGE_CENTRE_HANDLE_REACH: usize = 128;
const EDGE_CENTRE_VALUES_REACH: usize = 512;

const ALONG_CURVE_BLOB_REACH: usize = 512;
/// The zero bytes after an along-curve point's eight `ff` bytes.
const ALONG_CURVE_ZEROS: usize = 6;

/// `moAlongCurveRefPointData_c`: the curve reference (`moGeneralCurveRef_w`), its handle block
/// ending with the curve's parameter range (two f64), a byte `1` and a compressed body, eight `ff`
/// bytes, six zero bytes, the f64 percentage of the curve, the f64 distance along it, a u32 mode
/// (`0`: the distance) and a u32 number of points.
pub(crate) fn alongcurvepoint(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let curve = r.ptr(None)?;
    let curve_end = r.p;
    let Some(at) = r.p.checked_add(ALONG_CURVE_BLOB_REACH).and_then(|limit| {
        (r.p..limit).find(|&q| {
            r.eq(q, &[1])
                && q.checked_add(1)
                    .is_some_and(|p| isblob(r, p).unwrap_or(false))
                && at_eq(r, q, 11, &BLOB_MARK)
        })
    }) else {
        return Err(bad(format!("along-curve point body at +{}", r.p)));
    };
    let r0_at = sub_or(at, 16, "along-curve range 0")?;
    let r1_at = sub_or(at, 8, "along-curve range 1")?;
    let range = vec![V::from(r.pf64(r0_at)?), V::from(r.pf64(r1_at)?)];
    r.p = add_or(at, 1, "along-curve blob offset")?;
    super::sketch::blob(r)?;
    r.expect_bytes(&[0xff; 8], "along-curve point -1")?;
    r.expect_zeros(ALONG_CURVE_ZEROS, "along-curve point zero bytes")?;
    let percentage = r.f64()?;
    let distance = r.f64()?;
    let mode = r.u32()?;
    let count = r.u32()?;
    if (mode, count) == (0, 1) {
        r.note_point_reference(start..curve_end, PointPlace::AlongCurve(distance));
    }
    Ok(V::map([
        ("curve", V::from(curve)),
        ("range", V::List(range)),
        ("percentage", V::from(percentage)),
        ("distance", V::from(distance)),
        ("mode", V::from(mode)),
        ("count", V::from(count)),
    ]))
}

const REF_POINT_GAP: usize = 10;
const REF_POINT_SHORT_GAP: usize = 6;

pub(crate) fn refpoint(r: &mut Reader<'_>) -> Res<V> {
    let n = feature(r, "moRefPoint_c")?;
    r.skip(112);
    let pt = f64s(r, 3)?;
    let typ = r.u32()?;
    let gap = if r.zeros(r.p, REF_POINT_SHORT_GAP) && at_obj(r, r.p, REF_POINT_SHORT_GAP) {
        REF_POINT_SHORT_GAP
    } else {
        REF_POINT_GAP
    };
    r.expect_zeros(gap, "reference point zero bytes")?;
    r.ptr(None)?;
    Ok(V::map([("n", n), ("pt", list(pt)), ("type", V::from(typ))]))
}

/// `moRefCylinder_c`, `moRefCone_c`, `moRefSphere_c`: an unnamed reference
/// feature whose surface geometry (`count` f64) is written before its handle
/// block and again after its box.
pub(crate) fn refsurfacefeature(r: &mut Reader<'_>, count: usize) -> Res<V> {
    let c = r.last_class().map_or_else(String::new, |c| c.to_string());
    let n = feature(r, &c)?;
    r.skip(136);
    let typ = r.u32()?;
    r.expect_zeros(10, "reference surface 10 zero")?;
    let geometry = f64s(r, count)?;
    refblock(r)?;
    let bx = f64s(r, 4)?;
    let again = f64s(r, count)?;
    if !(r
        .pu32(r.p)
        .is_ok_and(|index| index > 0 && index <= MATE_SELECTIONS)
        && at_obj(r, r.p, 4))
    {
        r.expect_zeros(2, "reference surface u16 0")?;
    }
    Ok(V::map([
        ("n", n),
        ("type", V::from(typ)),
        ("geometry", list(geometry)),
        ("box", list(bx)),
        ("second", list(again)),
    ]))
}

/// `moRefLineData_c`: eight f64, a handle block, eight zero bytes, the line
/// (a point, a direction and an f64) and a zero byte.
pub(crate) fn reflinedata(r: &mut Reader<'_>) -> Res<V> {
    let ends = f64s(r, 8)?;
    refblock(r)?;
    r.expect_zeros(8, "reference line zero bytes")?;
    let line = f64s(r, 7)?;
    r.expect_bytes(&[0], "reference line u8 0")?;
    Ok(V::map([("ends", list(ends)), ("line", list(line))]))
}

const DERIVED_AXIS_POINTS: usize = 4;

/// The end of a derived part's `moRefAxisData_c` tail at the reader's position: u32 `0`, a u32,
/// i32 `-1`, a u32 count of at most [`DERIVED_AXIS_POINTS`] and that many points, before an
/// object or a back-reference.
fn derived_axis_tail_end(r: &Reader<'_>) -> Option<usize> {
    if !r.zeros(r.p, 4) || !at_ffs(r, r.p, 8, 4) {
        return None;
    }
    let count_at = r.p.checked_add(12)?;
    let count = usize::try_from(r.pu32(count_at).ok()?)
        .ok()
        .filter(|&n| n <= DERIVED_AXIS_POINTS)?;
    let end =
        r.p.checked_add(16)?
            .checked_add(24_usize.checked_mul(count)?)?;
    (objat(r, end) || r.pu16(end).is_ok_and(|w| w != 0 && !tagword(w))).then_some(end)
}

const REF_AXIS_DATA_VALUES: usize = 14;

/// `moRefAxisData_c`: the layout of `moRefLineData_c` with fourteen f64
/// before the handle block.
pub(crate) fn refaxisdata(r: &mut Reader<'_>) -> Res<V> {
    let ends = f64s(r, REF_AXIS_DATA_VALUES)?;
    if objat(r, r.p) {
        // No handle block and no line: the next object follows the values.
        return Ok(V::map([("ends", list(ends))]));
    }
    if let Some(end) = derived_axis_tail_end(r) {
        // A derived part's axis: u32 `0`, a u32 kind, i32 `-1`, a u32 count and that many
        // points (three f64).
        r.skip(4);
        let kind = r.u32()?;
        r.skip(4);
        let count = usize::try_from(r.u32()?).map_err(|_| bad("axis point count"))?;
        let values = 3_usize
            .checked_mul(count)
            .ok_or_else(|| bad("axis point value count"))?;
        let points = f64s(r, values)?;
        debug_assert_eq!(r.p, end);
        return Ok(V::map([
            ("ends", list(ends)),
            ("kind", V::from(kind)),
            ("points", list(points)),
        ]));
    }
    refblock(r)?;
    r.expect_zeros(8, "reference axis zero bytes")?;
    let line = f64s(r, 7)?;
    r.expect_bytes(&[0], "reference axis u8 0")?;
    Ok(V::map([("ends", list(ends)), ("line", list(line))]))
}

/// `moRefPointData_c`: a handle block and the point (three f64).
pub(crate) fn refpointdata(r: &mut Reader<'_>) -> Res<V> {
    refblock(r)?;
    Ok(list(f64s(r, 3)?))
}

pub(crate) fn onepointref(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(r.ptr(Some(&["moPointRef_w"]))?))
}

pub(crate) fn facecenterpt(r: &mut Reader<'_>) -> Res<V> {
    r.ptr(None)?;
    refblock(r)?;
    let bx = f64s(r, 4)?;
    let k = find_in(r.p, 40, |p| objat(r, p));
    let Some(k) = k else {
        return Err(bad("face centre point end"));
    };
    r.jump(k)?;
    Ok(list(bx))
}

pub(crate) fn moveface(reader: &mut Reader<'_>) -> Res<V> {
    let count = feature(reader, "moMoveFace_c")?;
    let hd = bodyhead(reader, "moMoveFace_c")?;
    if hd_x_is_1(&hd) {
        units(reader)?;
    }
    reader.ptr(Some(PMARK))?;
    let first = reader.f64()?;
    let second = reader.f64()?;
    reader.skip(14);
    let found = reader.u16()?;
    for _ in 0..found {
        reader.ptr(Some(&["moCompFace_c"]))?;
        if reader.eq(reader.p, &[0, 0]) && at_class(reader, reader.p, 2, &["moCompFace_c"])? {
            reader.skip(2);
        }
    }
    reader.expect_zeros(4, "move face u32 0")?;
    reader.ptr(Some(SUOBLIST))?;
    let mut dims = Vec::new();
    displays(reader, &mut dims)?;
    let mut found = reader
        .p
        .checked_add(600)
        .and_then(|limit| (reader.p..limit).find(|&q| objat(reader, q)));
    if found.is_none()
        && reader
            .len()
            .checked_sub(reader.p)
            .is_none_or(|rest| rest <= 600)
    {
        found = Some(reader.len());
    }
    let Some(found) = found else {
        return Err(bad("move face end"));
    };
    reader.p = found;
    Ok(V::map([
        ("n", count),
        ("v", list(vec![V::from(first), V::from(second)])),
    ]))
}

pub(crate) fn lineaxis(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 14)?;
    let reference = r.ptr(None)?;
    if !holds_axis(&reference) {
        axistail(r)?;
    }
    Ok(list(v))
}

fn holds_axis(reference: &Ptr) -> bool {
    reference.obj_class() == Some("moTempAxisRef_w")
        && matches!(
            reference.value(),
            Some(V::List(items)) if matches!(items.as_slice(), [_, V::List(_)])
        )
}

/// `moStringParameter_c`: a named head, u16 `0` and the value as a Unicode
/// `CString`.
pub(crate) fn stringparameter(r: &mut Reader<'_>) -> Res<V> {
    let mut n = named(r)?;
    r.expect_bytes(&[0, 0], "string parameter u16 0")?;
    n.set("value", V::from(r.cstring()?));
    Ok(n)
}

const ATTRIBUTE_PARAMETERS: u16 = 64;
const ATTRIBUTE_BLOCK_REACH: usize = 256;

/// `moAttribute_c` (a named attribute) and `moAttributeDef_c` (its
/// definition): a name, a feature block, a little-endian u16 count, that many
/// parameter objects and zero bytes.
pub(crate) fn attribute(r: &mut Reader<'_>) -> Res<V> {
    let n = named(r)?;
    let Some(at) = r.p.checked_add(ATTRIBUTE_BLOCK_REACH).and_then(|limit| {
        (r.p..limit).find(|&at| {
            r.pu16(at)
                .is_ok_and(|k| (1..=ATTRIBUTE_PARAMETERS).contains(&k))
                && at
                    .checked_add(2)
                    .is_some_and(|p| attribute_parameter_at(r, p))
        })
    }) else {
        return Err(bad("attribute: no parameter list"));
    };
    r.p = at;
    let k = r.u16()?;
    for _ in 0..k {
        r.ptr(None)?;
    }
    let z = r.zero_run(r.p, ATTRIBUTE_BLOCK_REACH);
    if at_obj(r, r.p, z) {
        r.skip(z);
    }
    Ok(n)
}

fn attribute_parameter_at(r: &Reader<'_>, at: usize) -> bool {
    match declaration_at(r.b, at) {
        Some(found) => found.schema == 1 && found.name.contains("Parameter"),
        None => r
            .tagged_class_at(at)
            .is_some_and(|class| class.ends_with("Parameter_c")),
    }
}

/// `moAPattern_c`: a fill pattern: a feature, its body head and its mark
/// record, then a block that ends at the next named object.
pub(crate) fn fillpattern(r: &mut Reader<'_>) -> Res<V> {
    let mut n = feature(r, "moAPattern_c")?;
    let mut fill = WalkedFill::new(r.p);
    n.set("head", bodyhead(r, "moAPattern_c")?);
    n.set("mark", V::from(r.ptr(Some(PMARK))?));
    let mut parts = Vec::new();
    let rings_at = loop {
        let z = r.zero_run(r.p, FILL_RINGS_LEAD);
        let at_z = add_or(r.p, z, "fill pattern ring offset")?;
        if fill_rings_at(r, at_z) {
            break at_z;
        }
        if let Some(end) = fill_direction_end(r, at_z) {
            // A direction in place of the ring block: u32 `1`, a point and a
            // unit direction, then flag bytes up to the next object.
            r.p = at_z
                .checked_add(4)
                .ok_or_else(|| bad("fill pattern direction offset"))?;
            let values = f64s(r, 6)?;
            r.p = end;
            n.set("direction", V::List(values));
            continue;
        }
        let Some(next) = next_object_tag(r, r.p)? else {
            return Err(bad(format!("fill pattern: no rings at +{}", r.p)));
        };
        r.jump(next)?;
        let part = r.ptr(None)?;
        note_fill_part(r, &mut fill, &parts, &part, next..r.p);
        parts.push(part);
    };
    if let Some(seeds) = seed_list(&parts) {
        if !is_empty_list(seeds) {
            fill.shape = None;
        }
        r.note_pattern_seeds(seeds);
    }
    r.p = rings_at;
    let count = r.u32()?;
    let mut rings = Vec::new();
    for _ in 0..count {
        let ring = r.u32()?;
        let points = r.u32()?;
        if points > FILL_RING_POINTS {
            return Err(bad("fill pattern ring point count"));
        }
        let mut entries = Vec::new();
        for _ in 0..points {
            let index = r.u32()?;
            r.expect_bytes(&[0], "fill pattern point u8 0")?;
            let place = r.p;
            let point = f64s(r, 3)?;
            let p1 = place
                .checked_add(8)
                .ok_or_else(|| bad("fill pattern point y"))?;
            let p2 = place
                .checked_add(16)
                .ok_or_else(|| bad("fill pattern point z"))?;
            let place = [r.pf64(place)?, r.pf64(p1)?, r.pf64(p2)?];
            fill.points.push(place);
            if r.f64()? != 1.0 {
                return Err(bad("fill pattern point weight"));
            }
            r.expect_bytes(&[0], "fill pattern point closing u8 0")?;
            entries.push(V::List(vec![V::from(index), V::List(point)]));
        }
        rings.push(V::List(vec![V::from(ring), V::List(entries)]));
    }
    if r.zeros(r.p, 1) && at_obj(r, r.p, 1) {
        r.skip(1);
    } else {
        r.expect_bytes(&[1, 0, 0, 0, 0], "fill pattern u32 1 and u8 0")?;
    }
    r.fills.push(fill);
    n.set("parts", V::from(parts));
    n.set("rings", V::List(rings));
    Ok(n)
}

/// The list of the seed features among the objects of a fill pattern. A second mark record can stand
/// before it.
fn seed_list(parts: &[Ptr]) -> Option<&Ptr> {
    parts
        .iter()
        .find(|part| part.obj_class() == Some("suObList"))
}

fn is_empty_list(list: &Ptr) -> bool {
    let entries = list.value().and_then(V::as_list);
    entries.is_some_and(<[V]>::is_empty)
}

/// Whether the display dimension of the seed can follow the objects `parts` of a fill pattern: no
/// reference stands among them.
fn before_references(parts: &[Ptr]) -> bool {
    let mut classes = parts.iter().filter_map(Ptr::class);
    classes.all(|class| !FILL_REFERENCES.contains(&class))
}

const FILL_REFERENCES: [&str; 3] = ["moLineRef_w", "moGeneralCurveRef_w", "moSingleFaceRef_w"];

/// Keep what the object `part` of a fill pattern, which stands in `span` after `parts`, names or
/// follows.
fn note_fill_part(
    r: &Reader<'_>,
    fill: &mut WalkedFill,
    parts: &[Ptr],
    part: &Ptr,
    span: std::ops::Range<usize>,
) {
    let Ptr::Obj { class, .. } = part else {
        return;
    };
    match &**class {
        // The seed that the pattern makes: its shape stands before its size.
        "moDisplayRadialDim_c" | "moDisplayDistanceDim_c"
            if fill.shape.is_none() && before_references(parts) =>
        {
            let shape = span.start.checked_sub(4).and_then(|at| r.pu32(at).ok());
            fill.shape = shape.filter(|shape| *shape != 0);
        }
        "moLineRef_w" if fill.direction.is_none() && fill.line.is_none() => {
            fill.direction = r.referred(span.start);
            let mut lines = r.lines.iter().rev();
            fill.line = lines.find(|line| span.contains(&line.at)).copied();
        }
        "moGeneralCurveRef_w" | "moSingleFaceRef_w" => fill.boundary.push(r.referred(span.start)),
        _ => {}
    }
}

const FILL_DIRECTION_UNIT_TOLERANCE: f64 = 1.0e-9;
const FILL_DIRECTION_TAIL: usize = 512;

/// The end of a fill pattern's direction block at `at`: u32 `1`, three f64
/// (a point), three f64 of unit length (the direction), then bytes `0`, `1`
/// and `ff` up to the next object.
fn fill_direction_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    if !r.eq(at, &[1, 0, 0, 0]) {
        return None;
    }
    let values_start = at.checked_add(4)?;
    let values: Vec<f64> = (0..6_usize)
        .map(|i| {
            i.checked_mul(8)
                .and_then(|off| values_start.checked_add(off))
                .and_then(|p| r.pf64(p).ok())
        })
        .collect::<Option<_>>()?;
    if !values.iter().all(|v| v.is_finite()) {
        return None;
    }
    // `|sqrt(s) - 1| <= tol` corresponds to `|s - 1| <= 2 * tol` to first order.
    crate::axis_tail::unit_direction_within(
        [values[3], values[4], values[5]],
        2.0 * FILL_DIRECTION_UNIT_TOLERANCE,
    )?;
    let from = at.checked_add(52)?;
    let limit = from.checked_add(FILL_DIRECTION_TAIL)?;
    (from..limit).find(|&q| objat(r, q)).filter(|&q| {
        q.checked_sub(from)
            .is_some_and(|len| r.slice(from, len).iter().all(|&b| b <= 1 || b == 0xff))
    })
}

const FILL_RINGS_LEAD: usize = 512;
const FILL_RINGS: u32 = 64;
const FILL_RING_POINTS: u32 = 4096;
/// The bytes of a fill pattern point: a u32 index, a byte, three f64, f64
/// `1` and a byte.
const FILL_POINT_BYTES: usize = 38;

/// Whether a fill pattern's ring block starts at `at`: a u32 ring count, then
/// a first ring with a u32 number, a u32 point count and points whose byte
/// after the index is `0` and whose fourth f64 is `1`.
pub(crate) fn fill_rings_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(at8) = at.checked_add(8) else {
        return false;
    };
    let Some(first) = at.checked_add(12) else {
        return false;
    };
    let (Ok(count), Ok(points)) = (r.pu32(at), r.pu32(at8)) else {
        return false;
    };
    (1..=FILL_RINGS).contains(&count)
        && (1..=FILL_RING_POINTS).contains(&points)
        && at_zeros(r, first, 4, 1)
        && first
            .checked_add(29)
            .is_some_and(|p| r.pf64(p).is_ok_and(|weight| weight == 1.0))
        && at_zeros(r, first, const { FILL_POINT_BYTES - 1 }, 1)
}

const DELETE_BODY_SELECTOR_REACH: usize = 64;

/// `moDeleteBodyData_c`: a u16 count and that many body objects, each
/// optionally followed by values and its body selector.
pub(crate) fn deletebodydata(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    let mut bodies = Vec::new();
    for _ in 0..n {
        let body = r.ptr(None)?;
        let selector =
            r.p.checked_add(DELETE_BODY_SELECTOR_REACH)
                .and_then(|limit| {
                    (r.p..limit)
                        .find(|&q| sketch::body_selector_at(r, q) && !(r.p..q).any(|o| objat(r, o)))
                });
        if body.obj_class() == Some("moCompSolidBody_c") {
            if let Some(at) = selector {
                let len = at
                    .checked_sub(r.p)
                    .ok_or_else(|| bad("delete body values span"))?;
                let values = r.slice(r.p, len).to_vec();
                r.p = at;
                body_selector(r)?;
                bodies.push(V::map([
                    ("body", V::from(body)),
                    ("values", V::Bytes(values)),
                ]));
                continue;
            }
        }
        bodies.push(V::from(body));
    }
    Ok(V::List(bodies))
}

/// `moDirectionSpec_c`: a direction given by references: a u32, a u16 count
/// and that many reference objects.
pub(crate) fn directionspec(r: &mut Reader<'_>) -> Res<V> {
    let kind = r.u32()?;
    let n = r.u16()?;
    let mut refs = Vec::new();
    for _ in 0..n {
        refs.push(r.ptr(None)?);
        if let Some(next) = direction_face::face_plane_end(r)? {
            r.jump(next)?;
        }
    }
    Ok(V::map([("kind", V::from(kind)), ("refs", V::from(refs))]))
}

/// `moCompEntGroup_c`: a `moUnitComponent_c`, a u32, a u16 count and that
/// many objects. A multiple-edge member has a tail before the next member.
pub(crate) fn compentgroup(r: &mut Reader<'_>) -> Res<V> {
    r.obj(Some(UCS))?;
    r.u32()?;
    let mut members = Vec::new();
    for _ in 0..r.u16()? {
        if let Some(next) = loft::next_group_member(r) {
            r.jump(next)?;
        }
        members.push(r.ptr(None)?);
    }
    Ok(V::from(members))
}

/// `moPosGroupFolder_c`: a named head and feature block, the configuration
/// name, a u32, zero bytes, a u16 count and that many objects.
pub(crate) fn posgroupfolder(r: &mut Reader<'_>) -> Res<V> {
    let mut n = named(r)?;
    block(r, "moPosGroupFolder_c", false)?;
    let configuration = r.cstring()?;
    r.u32()?;
    r.skip(r.zero_run(r.p, r.len()));
    let count = r.u16()?;
    let mut items = Vec::new();
    super::with_flag(
        r,
        |st| st.reference.mate_reference,
        |st, v| st.reference.mate_reference = v,
        true,
        |r| {
            for _ in 0..count {
                if !objat(r, r.p) {
                    break;
                }
                items.push(r.ptr(None)?);
            }
            Ok(())
        },
    )?;
    n.set("configuration", V::Str(configuration));
    n.set("items", V::from(items));
    Ok(n)
}

const KEEPER_COMPONENT_GAP: usize = 64;
const KEEPER_ENTRIES: u32 = 4096;
const KEEPER_GAPS: [usize; 2] = [10, 8];

/// The zero bytes (u32 `0`, u32 `0` and u16 `0`) before a planar surface's
/// id keeper groups.
const PLANAR_KEEPER_LEAD: usize = 10;

/// `moExtruRefSurfIdKeeper_c`, `moRevolvRefSurfIdKeeper_c`,
/// `moSweepRefSurfIdKeeper_c`: two groups of counted u16 id lists, a u16 0,
/// a counted u32 id list, ten zero bytes, a u32 flag, a u16 1 and the
/// counted body choosers.
pub(crate) fn surfidkeeper(r: &mut Reader<'_>) -> Res<V> {
    if r.last_class()
        .is_some_and(|c| &*c == "moPlanarSurfIdKeeper_c")
        && r.zeros(r.p, PLANAR_KEEPER_LEAD)
        && at_pu32_ok(r, r.p, PLANAR_KEEPER_LEAD, |g| g != 0)
    {
        r.skip(PLANAR_KEEPER_LEAD);
    }
    let groups = keeper_groups(r, "id keeper group count")?;
    if objat(r, r.p) {
        // An object (a face component) in place of the outputs, or several edge or face
        // components with zero bytes between them.
        let face = r.ptr(None)?;
        let mut more = Vec::new();
        loop {
            let z = r.zero_run(r.p, KEEPER_COMPONENT_GAP);
            if r.p
                .checked_add(z)
                .map(|p| isclass(r, p, &["moCompEdge_c", "moCompFace_c"]))
                .transpose()?
                != Some(true)
            {
                break;
            }
            r.skip(z);
            more.push(V::from(r.ptr(None)?));
        }
        if !more.is_empty() {
            let z = r.zero_run(r.p, KEEPER_COMPONENT_GAP);
            if at_eq(r, r.p, z, &[1, 0])
                && r.p
                    .checked_add(z)
                    .and_then(|p| p.checked_add(2))
                    .map(|p| isclass(r, p, &["moBBoxCenterData_c"]))
                    .transpose()?
                    == Some(true)
            {
                // Zero bytes and u16 `1` before the owner's box.
                let skip = z.checked_add(2).ok_or_else(|| bad("id keeper box skip"))?;
                r.skip(skip);
            }
        }
        return Ok(V::map([
            ("groups", V::List(groups)),
            ("face", V::from(face)),
            ("components", V::List(more)),
        ]));
    }
    r.expect_zeros(2, "id keeper u16 0")?;
    let m = r.u32()?;
    if m > KEEPER_ENTRIES {
        return Err(bad("id keeper output count"));
    }
    let outputs = u32s(r, m)?;
    let gap = KEEPER_GAPS
        .into_iter()
        .find(|&gap| {
            r.zeros(r.p, gap)
                && r.p
                    .checked_add(gap)
                    .and_then(|p| p.checked_add(4))
                    .is_some_and(|p| r.eq(p, &[1, 0]))
                && r.p
                    .checked_add(gap)
                    .and_then(|p| p.checked_add(6))
                    .is_some_and(|p| r.pu16(p).is_ok_and(|k| k == 0 || u32::from(k) == m))
        })
        .ok_or_else(|| bad(format!("id keeper zero bytes at +{}", r.p)))?;
    r.skip(gap);
    let flag = r.u32()?;
    r.expect_bytes(&[1, 0], "id keeper u16 1")?;
    let k = r.u16()?;
    let choosers = ptrs(r, usize::from(k))?;
    Ok(V::map([
        ("groups", V::List(groups)),
        ("outputs", V::List(outputs)),
        ("flag", V::from(flag)),
        ("choosers", V::from(choosers)),
    ]))
}

/// `moExtruRefSurface_c`, `moRevolvRefSurf_c`: the feature, its counted
/// face id reps, edge id reps and id keepers, its box, then a block that
/// ends at the next named object.
pub(crate) fn surfacefeature(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class().map_or_else(String::new, |c| c.to_string());
    let mut n = feature(r, &c)?;
    let k = r.u16()?;
    let faces = ptrs(r, usize::from(k))?;
    let k = r.u16()?;
    let edges = ptrs(r, usize::from(k))?;
    let k = r.u16()?;
    let keeper = ptrs(r, usize::from(k))?;
    while isclass(r, r.p, PER_BODY_CHOOSERS)? {
        r.ptr(None)?;
    }
    let bbox = r.ptr(Some(&["moBBoxCenterData_c"]))?;
    let mut more = bbox.value().is_some_and(|v| v.get("more").truthy());
    while more && isclass(r, r.p, PER_BODY_CHOOSERS)? {
        r.ptr(None)?;
        let next = r.obj(Some(&["moBBoxCenterData_c"]))?;
        more = next.value().is_some_and(|v| v.get("more").truthy());
    }
    if isclass(r, r.p, PMARK)? {
        let mark = r.ptr(Some(PMARK))?;
        n.set("mark", V::from(mark));
    }
    if let Some(z) = (0..=SURFACE_PAIRS_LEAD).step_by(2).find(|&z| {
        r.slice(r.p, z).iter().all(|&b| b <= 1)
            && r.p
                .checked_add(z)
                .is_some_and(|p| surface_pairs_at(r, p, true).is_some())
    }) {
        // Zero bytes, a flag, a count and that many identifier pairs.
        r.skip(z);
        let flag = r.u32()?;
        let k = r.u32()?;
        let mut pairs = Vec::new();
        for _ in 0..k {
            pairs.push(V::List(vec![V::from(r.u32()?), V::from(r.u32()?)]));
        }
        if let Some(n) = pairs_tail_words(r, r.p, true) {
            for _ in 0..n {
                pairs.push(V::from(r.u32()?));
            }
        } else {
            while !objat(r, r.p) && r.zeros(r.p, 2) {
                r.skip(2);
            }
        }
        n.set("pairs", V::List(vec![V::from(flag), V::List(pairs)]));
    }
    let mut parts = Vec::new();
    framed_tail_from(
        r,
        &mut parts,
        "surface feature: no next object",
        SURFACE_END_SPECS,
        FRAME_REACH,
    )?;
    n.set("faces", V::from(faces));
    n.set("edges", V::from(edges));
    n.set("keeper", V::from(keeper));
    n.set("bbox", V::from(bbox));
    n.set("parts", V::from(parts));
    Ok(n)
}

const SURFACE_END_SPECS: &[&str] = &["moEndSpec_c", "moFromEndSpec_c"];

/// The bytes after a reference plane's body selector before the next object: u16 `0`, a u32 flag, a byte and a u16.
pub(crate) const PLANE_SELECTOR_TAIL: usize = 9;

const SURFACE_PAIRS_LEAD: usize = 64;
const MARK_PAIRS: u32 = 4096;
const MARK_PAIRS_GAP: usize = 4;
const MARK_PAIR_WORD_MAX: u32 = 16;
const MARK_PAIRS_TAIL_WORDS: usize = 3;

/// The count of an identifier pair list at `at`: u32 `0` or `1`, a u32 count and that many pairs
/// of a non-zero identifier and a small u32, before the next object (after up to four zero bytes
/// or one u32).
fn surface_pairs_at(r: &Reader<'_>, at: usize, strings: bool) -> Option<usize> {
    if !r.pu32(at).is_ok_and(|w| w <= 1) {
        return None;
    }
    let k = r
        .pu32(at.checked_add(4)?)
        .ok()
        .filter(|k| (1..=MARK_PAIRS).contains(k))?;
    let k = usize::try_from(k).ok()?;
    let list = at.checked_add(8)?;
    let pairs = (0..k).all(|i| {
        i.checked_mul(8)
            .and_then(|off| list.checked_add(off))
            .is_some_and(|entry| {
                r.pu32(entry).is_ok_and(|w| w != 0)
                    && entry
                        .checked_add(4)
                        .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= MARK_PAIR_WORD_MAX))
            })
    });
    let end = list.checked_add(8_usize.checked_mul(k)?)?;
    let gap = (0..=MARK_PAIRS_GAP)
        .step_by(2)
        .any(|z| r.zeros(end, z) && at_obj(r, end, z))
        || pairs_tail_words(r, end, strings).is_some();
    (pairs && gap).then_some(k)
}

/// The number of little-endian u32 words (each at most `MARK_PAIRS`) between an identifier pair
/// list's end at `at` and the next object: up to three, also before a `CString`, when `strings`;
/// otherwise one.
fn pairs_tail_words(r: &Reader<'_>, at: usize, strings: bool) -> Option<usize> {
    let most = if strings { MARK_PAIRS_TAIL_WORDS } else { 1 };
    (1..=most).find(|&n| {
        (0..n).all(|i| {
            i.checked_mul(4)
                .and_then(|off| at.checked_add(off))
                .is_some_and(|p| r.pu32(p).is_ok_and(|w| w <= MARK_PAIRS))
        }) && n
            .checked_mul(4)
            .and_then(|off| at.checked_add(off))
            .is_some_and(|end| objat(r, end) || (strings && r.eq(end, &STRING_MARKER)))
    })
}

pub(crate) const MESH_BODY_HEAD: usize = 122;
const MESH_BODY_EXTENT: usize = 10;

/// Keep that the mesh of the feature `head` comes from the import itself: its object names no
/// other mesh.
fn note_imported_mesh(r: &mut Reader<'_>, head: &V) {
    let number = head.get("oid").as_int();
    if let Some(number) = number.and_then(|number| u32::try_from(number).ok()) {
        r.mesh_sources.push((number, MeshSource::Held));
    }
}
