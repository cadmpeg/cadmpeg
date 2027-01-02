//! Dimensions: the display objects, the feature, reference and sketch dimension handles with
//! their prefix and placement, the reference dimension and the dimension tolerance.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::{
    before_named_string, f64s, isclass, isver, list, objat, u32s, ver_or, PLACEMENT_GAPS,
    TOLERANCE_ZEROS, TOLERANCE_ZEROS_BEFORE_10000,
};
use super::{DISPLAY_LEAD_MARKS, DISPLAY_PROBE};
use crate::carchive::reader::{bad, Ptr, Reader, Res, V};
use crate::carchive::rules::favhandle::view_block_end;
use crate::carchive::rules::refdim;
use crate::layout::dimension_handle_end_before_5000 as end_before_5000;
use crate::layout::display_object_lead as display_lead;
use crate::layout::spatial_dim_handle_head as spatial_head;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;
const DISPLAY_HEAD: usize = 151;

/// The first `swVersion` whose display dimension writes [`DISPLAY_GAP`] bytes between its identifiers and its
/// string.
const DISPLAY_GAP_VERSION: u32 = 11000;

/// The first `swVersion` whose display dimension writes [`DISPLAY_GAP_LATE`] bytes between its identifiers and
/// its string.
const DISPLAY_GAP_LATE_VERSION: u32 = 14000;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// below [`DISPLAY_GAP_VERSION`].
const DISPLAY_GAP_BEFORE_11000: usize = 105;

/// The `swVersion` whose display dimension writes [`DISPLAY_GAP_7000`] bytes between its identifiers and its
/// `CString`.
const DISPLAY_GAP_7000_VERSION: u32 = 7000;

const DISPLAY_GAP_7000: usize = 101;

const DISPLAY_GAP_BEFORE_7000: usize =
    crate::layout::display_object_string_before_7000::STRING_MARK;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// [`DISPLAY_GAP_VERSION`] or above and below [`DISPLAY_GAP_LATE_VERSION`].
const DISPLAY_GAP: usize = 109;

/// The bytes a display dimension writes between its identifiers and its string, in a file whose `swVersion` is
/// [`DISPLAY_GAP_LATE_VERSION`] or above.
const DISPLAY_GAP_LATE: usize = 261;

/// The first `swVersion` whose dimension handle writes sixteen `ff` bytes after its first 42 bytes.
const DIM_HANDLE_FF_VERSION: u32 = 11000;

/// The zero bytes that a dimension handle writes after its first 42 bytes in a file whose `swVersion` is below
/// [`DIM_HANDLE_FF_VERSION`], in place of the sixteen `ff` bytes and the bytes that follow them.
const DIM_HANDLE_ZEROS_BEFORE_11000: usize = 14;

pub(crate) const SPATIAL_DIM_HANDLE: &str = "moSkDimHandleValG2_c";

const SPATIAL_OPERAND_MARK: u16 = 13;

const SPATIAL_OPERANDS: usize = 2;

/// The lengths of the block between the last operand of a spatial dimension handle and its first `CString`.
const SPATIAL_BLOCK_LENS: [usize; 2] = [16, 18];

fn spatial_form(r: &Reader<'_>) -> bool {
    const SPATIAL_ZEROS_LEN: usize = spatial_head::LEN - spatial_head::ZEROS;
    let (Some(marker_at), Some(flag_at), Some(zeros_at), Some(at)) = (
        r.p.checked_add(12),
        r.p.checked_add(spatial_head::FLAG),
        r.p.checked_add(spatial_head::ZEROS),
        r.p.checked_add(spatial_head::LEN),
    ) else {
        return false;
    };
    if r.eq(marker_at, &STRING_MARKER)
        || !matches!(r.pu32(flag_at), Ok(0 | 1))
        || !r.zeros(zeros_at, SPATIAL_ZEROS_LEN)
    {
        return false;
    }
    matches!(r.pu16(at), Ok(SPATIAL_OPERAND_MARK))
        || (matches!(r.pu32(at), Ok(1))
            && at
                .checked_add(4)
                .is_some_and(|op_at| matches!(r.pu16(op_at), Ok(SPATIAL_OPERAND_MARK))))
}

/// The part of a spatial dimension handle between its prefix and its first `CString`: the identifier, flag, zero bytes, an
/// optional u32 `1`, and the two operands, each a u16 `13` and an object pointer to a `moCompSketchEntHandle_c`, then a
/// block of 16 or 18 bytes.
fn spatial_operands(r: &mut Reader<'_>) -> Res<()> {
    const SPATIAL_ZEROS_LEN: usize = spatial_head::LEN - spatial_head::ZEROS;
    r.u16()?;
    if !matches!(r.u32()?, 0 | 1) {
        return Err(bad("spatial dim handle flag"));
    }
    r.expect_zeros(SPATIAL_ZEROS_LEN, "spatial dim handle zero")?;
    if r.pu16(r.p)? != SPATIAL_OPERAND_MARK {
        r.expect_bytes(&1_u32.to_le_bytes(), "spatial dim handle 1")?;
    }
    for _ in 0..SPATIAL_OPERANDS {
        r.expect_bytes(
            &SPATIAL_OPERAND_MARK.to_le_bytes(),
            "spatial dim handle mark",
        )?;
        r.ptr(Some(&["moCompSketchEntHandle_c"]))?;
    }
    let lens: Vec<usize> = SPATIAL_BLOCK_LENS
        .into_iter()
        .filter(|len| {
            r.p.checked_add(*len)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
        })
        .collect();
    if let [len] = lens.as_slice() {
        r.skip(*len);
        Ok(())
    } else {
        Err(bad("spatial dim handle block"))
    }
}

/// `moRefDimHandle_c`: the dimension handle's prefix and a `moRefDim2E_c` (two entities) or
/// `moRefDim1E_c` (one entity) object that the handle opens in place. Behind a dimension that
/// writes its own parameter, the handle holds u16 `0`, a u32 `0` or `1`, u16 `0` and the entity
/// handles, the strings and the end block of a sketch dimension handle.
pub(crate) fn refdimhandle(r: &mut Reader<'_>) -> Res<V> {
    let class = r.last_class();
    dimhandle_prefix(r)?;
    let dimension = r.ptr(Some(&["moRefDim2E_c", "moRefDim1E_c"]))?;
    if !dimension.value().is_some_and(refdim::has_own_parameter) {
        return Ok(V::from(dimension));
    }
    r.expect_zeros(2, "reference dimension handle u16 0")?;
    let at = r.p;
    if r.u32()? > 1 {
        return Err(bad(format!("reference dimension handle flag at +{at}")));
    }
    r.expect_zeros(2, "reference dimension handle second u16 0")?;
    if !entity_handles_at(r) {
        return Err(bad(format!(
            "reference dimension handle entities at +{}",
            r.p
        )));
    }
    let entities = entity_handles(r)?;
    let strings = handle_end(r, class.as_deref())?;
    Ok(list(vec![V::from(dimension), list(entities), strings]))
}

const DISPLAY_VIEW_REACH: usize = 600;

pub(crate) fn displaydim(r: &mut Reader<'_>) -> Res<V> {
    let at = r.p;
    let distance = r.last_class().as_deref() == Some(DISPLAY[0]);
    r.favflag = None;
    r.handle_value = None;
    r.skip(DISPLAY_HEAD);
    let k = r.u32()?;
    if k > 4096 {
        return Err(bad("display id count"));
    }
    let ids = u32s(r, k)?;
    let version = ver_or(r, 99999);
    let gap = if version == DISPLAY_GAP_7000_VERSION {
        DISPLAY_GAP_7000
    } else if version < DISPLAY_GAP_7000_VERSION {
        DISPLAY_GAP_BEFORE_7000
    } else if version < super::FIRST_BLOCK_CONTAINER_VERSION {
        // No layout is stated between 7000 and 8000: the gap of 7000 or of 8000 after which a `CString` stands.
        let found = [DISPLAY_GAP_7000, DISPLAY_GAP_BEFORE_11000]
            .into_iter()
            .find(|&gap| {
                r.p.checked_add(gap)
                    .is_some_and(|at| r.eq(at, &STRING_MARKER))
            });
        if let Some(gap) = found {
            r.layout_assumptions.push(format!(
                "display dimension of swVersion {version}: assume a {gap}-byte gap before its string"
            ));
        }
        found.unwrap_or(DISPLAY_GAP_7000)
    } else if version < DISPLAY_GAP_VERSION {
        DISPLAY_GAP_BEFORE_11000
    } else if version < DISPLAY_GAP_LATE_VERSION {
        DISPLAY_GAP
    } else {
        DISPLAY_GAP_LATE
    };
    r.skip(gap);
    if r.eq(r.p, &STRING_MARKER) {
        r.cstring()?;
    } else {
        return Err(bad("display dim: no string (pre-14000 form)"));
    }
    r.skip(132);
    let first = r.ptr(None)?;
    let reference = first.class() == Some("moRefDimHandle_c");
    // A reference dimension drives no feature, so its value is no displayed length of one.
    let shown = r.handle_value.take().filter(|_| distance && !reference);
    r.displayed.push((at, shown));
    // The handle of a reference dimension with its own parameter holds the entity handles itself.
    let whole = matches!(first.value(), Some(V::List(_)));
    if reference && !whole {
        r.ptr(None)?;
    }
    r.ptr(None)?;
    if let Some(fp) = r.favflag.take() {
        let fp_end = fp
            .checked_add(DISPLAY_VIEW_REACH)
            .ok_or_else(|| bad("display dim view reach"))?;
        let found = (fp..fp_end)
            .step_by(2)
            .take_while(|&j| j.checked_add(4).is_some_and(|e| e < r.len()))
            .find(|&j| {
                r.tagged_class_at(j)
                    .is_some_and(|c| DISPLAY.contains(&&**c))
            });
        if r.depth == 1 {
            let fp4 = fp
                .checked_add(4)
                .ok_or(crate::carchive::reader::Stop::End(fp))?;
            if !(r.pu32(fp)? == 0 && r.pu32(fp4)? == 8) {
                return Err(bad("display dim view prefix"));
            }
            let Some(j) = found else {
                return Err(bad("display dim view: no next display"));
            };
            r.jump(j)?;
        } else if let Some(end) = view_block_end(r, fp).filter(|&end| end > r.p) {
            r.p = end;
        }
    } else if r.depth == 1 {
        // A top-level display dimension's placement data before the next object: an empty CString, u32 values and
        // zero bytes; the next object is the first class tag with a rule in the 64 bytes that follow. Numeric
        // placement data (f64 and u32 values, no CString) ends at the next display object within 128 bytes.
        let limit64 =
            r.p.checked_add(64)
                .ok_or(crate::carchive::reader::Stop::End(r.p))?;
        let end = limit64.min(r.len());
        let has_marker = r.b[r.p.min(end)..end]
            .windows(3)
            .any(|w| w == STRING_MARKER);
        if has_marker {
            for j in r.p..limit64 {
                if j.checked_add(4).is_none_or(|e| e >= r.len()) {
                    break;
                }
                if r.pu16(j)? == 0xffff && objat(r, j) {
                    r.jump(j)?;
                    break;
                }
                if let Some(c) = r.tagged_class_at(j) {
                    if &**c != "moNodeName_c" && crate::carchive::rules::rule(c).is_some() {
                        r.jump(j)?;
                        break;
                    }
                }
            }
        } else {
            let limit128 =
                r.p.checked_add(128)
                    .ok_or(crate::carchive::reader::Stop::End(r.p))?;
            for j in r.p..limit128 {
                if j.checked_add(4).is_none_or(|e| e >= r.len()) {
                    break;
                }
                if r.tagged_class_at(j)
                    .is_some_and(|c| DISPLAY.contains(&&**c))
                {
                    r.jump(j)?;
                    break;
                }
            }
        }
    }
    let arc_length = r
        .open
        .last()
        .is_some_and(|(class, _)| &**class == "moDisplayArcLengthDim_c");
    if arc_length
        && r.eq(r.p, &ARC_LENGTH_DIM_TAIL)
        && r.p
            .checked_add(ARC_LENGTH_DIM_TAIL.len())
            .is_some_and(|at| objat(r, at))
    {
        // An arc length dimension's u16 `1` and u32 `1` after its handle.
        r.skip(ARC_LENGTH_DIM_TAIL.len());
    }
    Ok(list(ids))
}

const ARC_LENGTH_DIM_TAIL: [u8; 6] = [1, 0, 1, 0, 0, 0];

fn dimhandle_prefix(r: &mut Reader<'_>) -> Res<()> {
    if isclass(r, r.p, &["moUnitComponent_c"])? {
        r.bump_counter()?;
    }
    if r.zeros(r.p, DIM_HANDLE_BARE_ZEROS)
        && r.p
            .checked_add(DIM_HANDLE_BARE_ZEROS)
            .is_some_and(|at| r.eq(at, &[0x00, 0xff, 0xff, 0xff, 0xff]))
    {
        r.skip(DIM_HANDLE_BARE_ZEROS);
        return dimhandle_sentinel(r);
    }
    if ver_or(r, 99999) < DIM_HANDLE_FF_VERSION {
        r.skip(DIM_HANDLE_LEAD);
        r.expect_zeros(DIM_HANDLE_ZEROS_BEFORE_11000, "dim handle zero")?;
    } else {
        let lead = if r.st.part.config
            || r.p
                .checked_add(DIM_HANDLE_LEAD)
                .is_none_or(|at| !r.ffs(at, 16))
        {
            (DIM_HANDLE_LEAD..=DIM_HANDLE_RELATION_LEAD)
                .find(|&lead| r.p.checked_add(lead).is_some_and(|at| r.ffs(at, 16)))
                .unwrap_or(DIM_HANDLE_LEAD)
        } else {
            DIM_HANDLE_LEAD
        };
        r.skip(lead);
        r.expect_bytes(&[0xff; 16], "dim handle ff")?;
        r.skip(20);
        if isver(r, r.p) {
            r.skip(4);
        }
        return dimhandle_tail(r);
    }
    dimhandle_sentinel(r)
}

fn dimhandle_tail(r: &mut Reader<'_>) -> Res<()> {
    r.skip(if ver_or(r, 99999) < 12000 {
        2
    } else if ver_or(r, 99999) < 13000 {
        10
    } else {
        14
    });
    if let Some((value, after, tail_end)) = r.p.checked_add(DIM_HANDLE_VALUE_ZEROS).and_then(|v| {
        let a = v.checked_add(size_of::<f64>())?;
        let end = a.checked_add(DIM_HANDLE_VALUE_ZEROS)?;
        Some((v, a, end))
    }) {
        if r.zeros(r.p, DIM_HANDLE_VALUE_ZEROS)
            && r.eq(value, &1.0_f64.to_le_bytes())
            && r.zeros(after, DIM_HANDLE_VALUE_ZEROS)
        {
            r.p = tail_end;
        }
    }
    dimhandle_sentinel(r)
}

/// The zero bytes on each side of the f64 `1` that a dimension handle can write before its i32
/// `-1`.
const DIM_HANDLE_VALUE_ZEROS: usize = 13;

/// The zero byte, i32 `-1` and zero bytes that end a dimension handle.
fn dimhandle_sentinel(r: &mut Reader<'_>) -> Res<()> {
    const SENTINEL_SHORT_ZEROS: usize = DIM_HANDLE_END_ZEROS - end_before_5000::ZEROS_VALUE.len();
    r.expect_bytes(&[0x00, 0xff, 0xff, 0xff, 0xff], "dim handle -1")?;
    if ver_or(r, u32::MAX) >= DIM_HANDLE_ZEROS_VERSION {
        r.expect_zeros(DIM_HANDLE_END_ZEROS, "dim handle 6 zero")?;
        return Ok(());
    }
    r.expect_bytes(&end_before_5000::ZEROS_VALUE, "dim handle 2 zero")?;
    if r.zeros(r.p, SENTINEL_SHORT_ZEROS) {
        // The rest of the six zero bytes of a later file stands where the handle's next field does.
        return Err(bad(format!(
            "dim handle zero bytes of a later file at +{}",
            r.p
        )));
    }
    Ok(())
}

/// The zero bytes after a dimension handle's i32 `-1`.
const DIM_HANDLE_END_ZEROS: usize = 6;

/// The first `swVersion` whose dimension handle writes [`DIM_HANDLE_END_ZEROS`] zero bytes after its i32 `-1`.
const DIM_HANDLE_ZEROS_VERSION: u32 = 5000;

/// The zero bytes a dimension handle with no component writes before its
/// i32 `-1`.
const DIM_HANDLE_BARE_ZEROS: usize = 56;

/// The bytes before a dimension handle's sixteen `ff` bytes.
const DIM_HANDLE_LEAD: usize = 42;

const DIM_HANDLE_RELATION_LEAD: usize = 56;

/// The bytes of a sketch dimension handle after its first reference.
const SK_DIM_HANDLE_HEAD: usize = 10;

/// The u32 `8` and u32 `16` before a sketch dimension handle's last values.
const SK_DIM_HANDLE_END_MARK: [u8; 8] = [8, 0, 0, 0, 16, 0, 0, 0];

const SK_DIM_HANDLE_SPLINE_REACH: usize = 512;

const SK_DIM_HANDLE_LONG_TAIL: usize = 4;

const SK_DIM_UNIT_END_MAX: u16 = 2;

const SK_DIM_UNIT_LEAD: usize = 6;

/// The bytes of the words between that list's three u16 and the strings: a
/// u32, two small u16 and u16 `0`.
const SK_DIM_UNIT_WORDS: usize = 10;

/// The largest value admitted for the two u16 in those words, which hold `0`, `1` or `12`.
const SK_DIM_UNIT_WORD_MAX: u16 = 16;

const SK_DIM_UNIT_TAIL_REACH: usize = 32;

const SK_DIM_UNIT_LATE_REACH: usize = 64;

/// Where the strings start after the late form of an entity handle list's end: zero bytes, three
/// non-zero u16 flags and ten zero bytes.
pub(crate) fn late_unit_words_end(r: &Reader<'_>) -> Option<usize> {
    (0_usize..=SK_DIM_UNIT_LATE_REACH).step_by(2).find_map(|z| {
        let base = r.p.checked_add(z)?;
        let words_at = base.checked_add(6)?;
        let str_at = words_at.checked_add(SK_DIM_UNIT_WORDS)?;
        (r.zeros(r.p, z)
            && (0_usize..3).all(|i| {
                let Some(w_at) = i.checked_mul(2).and_then(|off| base.checked_add(off)) else {
                    return false;
                };
                r.pu16(w_at)
                    .is_ok_and(|w| w != 0 && w <= SK_DIM_UNIT_WORD_MAX)
            })
            && r.zeros(words_at, SK_DIM_UNIT_WORDS)
            && r.eq(str_at, &STRING_MARKER))
        .then_some(str_at)
    })
}

/// The bytes between a sketch dimension handle's entity handle list words
/// and its strings: a u32, two u16 flags and u16 `0`, as after the reference
/// of a handle without the list; or zero bytes.
pub(crate) fn unit_list_tail(r: &mut Reader<'_>) -> Res<()> {
    const SK_DIM_UNIT_TAIL_LIMIT: usize = SK_DIM_UNIT_TAIL_REACH - 1;
    let flag = |offset: usize| {
        r.p.checked_add(offset)
            .is_some_and(|at| r.pu16(at).is_ok_and(|w| w <= SK_DIM_UNIT_WORD_MAX))
    };
    if flag(4)
        && flag(6)
        && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 2))
        && r.p
            .checked_add(SK_DIM_UNIT_WORDS)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        r.skip(SK_DIM_UNIT_WORDS);
        return Ok(());
    }
    if let Some(end) = late_unit_words_end(r) {
        r.p = end;
        return Ok(());
    }
    r.p = r
        .string_after_zeros(r.p, SK_DIM_UNIT_TAIL_LIMIT)
        .ok_or_else(|| bad(format!("dimension handle unit tail at +{}", r.p)))?;
    Ok(())
}

pub(crate) fn skdimhandle(r: &mut Reader<'_>) -> Res<V> {
    let c = r.last_class();
    dimhandle_prefix(r)?;
    if r.st.part.config && objat(r, r.p) {
        return Ok(V::None);
    }
    if c.as_deref() == Some(SPATIAL_DIM_HANDLE) && spatial_form(r) {
        spatial_operands(r)?;
    } else {
        r.p = r.tag_end(r.p);
        r.skip(SK_DIM_HANDLE_HEAD);
        if entity_handles_at(r) {
            entity_handles(r)?;
        }
    }
    handle_end(r, c.as_deref())
}

/// Whether a dimension handle's list of entity handles stands at the reader's position: six zero
/// bytes, a u16 and an object.
fn entity_handles_at(r: &Reader<'_>) -> bool {
    const SK_DIM_UNIT_LEAD_OBJ: usize = SK_DIM_UNIT_LEAD + 2;
    r.zeros(r.p, SK_DIM_UNIT_LEAD)
        && r.p
            .checked_add(SK_DIM_UNIT_LEAD_OBJ)
            .is_some_and(|at| objat(r, at))
}

/// A list of entity handles, each after a u16, then u16 `0`, `1` or `2`, three u16 and zero bytes
/// before the strings.
fn entity_handles(r: &mut Reader<'_>) -> Res<Vec<V>> {
    r.skip(SK_DIM_UNIT_LEAD);
    let units: Res<Vec<V>> = super::super::with_flag(
        r,
        |st| st.sk.handle_units(),
        |st, v| st.sk.set_handle_units(v),
        true,
        |r| {
            let mut units = Vec::new();
            while r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
                let word = r.u16()?;
                units.push(V::List(vec![V::from(word), V::from(r.ptr(None)?)]));
            }
            Ok(units)
        },
    );
    let units = units?;
    let flag_at = r.p;
    if r.u16()? > SK_DIM_UNIT_END_MAX {
        return Err(bad(format!("dimension handle unit end at +{flag_at}")));
    }
    for _ in 0..3 {
        r.u16()?;
    }
    unit_list_tail(r)?;
    Ok(units)
}

/// The zero bytes of an edge's empty handle block in a list of entity handles.
const EDGE_ENTITY_BLOCK: usize = 62;

/// The first four bytes of that block, which an edge reference below `swVersion` 10000 takes in
/// with its own trailer.
const EDGE_ENTITY_BLOCK_READ: usize = 4;

/// The rest of an edge's empty handle block after its reference in a list of entity handles, when
/// the next entry (a u16 and an object) or the words `1`, `0`, `0`, `0` and a string follow it.
pub(super) fn edge_entity_tail(r: &Reader<'_>) -> Option<usize> {
    const END_WORDS: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];
    let tail = if before_named_string(r) {
        EDGE_ENTITY_BLOCK - EDGE_ENTITY_BLOCK_READ
    } else {
        EDGE_ENTITY_BLOCK
    };
    let end = r.p.checked_add(tail).filter(|_| r.zeros(r.p, tail))?;
    let entry = objat(r, end.checked_add(2)?);
    let last = r.eq(end, &END_WORDS) && r.eq(end.checked_add(END_WORDS.len())?, &STRING_MARKER);
    (entry || last).then_some(tail)
}

/// The four strings and the end block of a sketch dimension handle of `class`.
fn handle_end(r: &mut Reader<'_>, class: Option<&str>) -> Res<V> {
    if r.eq(r.p, &[1, 0, 0, 0])
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        // u32 `1` before the strings.
        r.skip(4);
    }
    let mut strs = Vec::new();
    for _ in 0..4 {
        strs.push(V::from(r.cstring()?));
    }
    if class == Some("moSkDimHandleSpline_c") {
        // A spline's handle: a block of its point indices, then the end
        // marker, u32 `1`, u32 `1`, an f64 and a `CString`.
        let limit =
            r.p.checked_add(SK_DIM_HANDLE_SPLINE_REACH)
                .ok_or_else(|| bad("spline dimension handle: no end marker"))?;
        let Some(at) = r.find(&SK_DIM_HANDLE_END_MARK, r.p, limit) else {
            return Err(bad("spline dimension handle: no end marker"));
        };
        r.p = at
            .checked_add(SK_DIM_HANDLE_END_MARK.len())
            .ok_or_else(|| bad("spline dimension handle: no end marker"))?;
        r.u32()?;
        r.u32()?;
        r.f64()?;
        strs.push(V::from(r.cstring()?));
        return Ok(list(strs));
    }
    let count = class.is_some_and(|c| {
        c == "moSkDimHandleLinearPattCnt_c" || c == "moSkDimHandleCircularPattCnt_c"
    });
    let tail: usize = if count { 282 } else { 310 };
    let long = tail
        .checked_add(SK_DIM_HANDLE_LONG_TAIL)
        .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    let tail_at =
        r.p.checked_add(tail)
            .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    let long_at =
        r.p.checked_add(long)
            .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    if !objat(r, tail_at)
        && r.eq(long_at, &STRING_MARKER)
        && long_at.checked_add(4).is_some_and(|at| objat(r, at))
    {
        r.skip(long);
        note_handle_value(r, r.p)?;
        strs.push(V::from(r.cstring()?));
        return Ok(list(strs));
    }
    // The empty string of the end block takes four bytes.
    let empty_at = tail_at
        .checked_sub(const { STRING_MARKER.len() + 1 })
        .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    note_handle_value(r, empty_at)?;
    r.skip(tail);
    Ok(list(strs))
}

/// Notes the value that a sketch dimension handle holds in the end block whose string starts at `end`:
/// the end marker, u32 `1`, u32 `1` and the value as an f64.
fn note_handle_value(r: &mut Reader<'_>, end: usize) -> Res<()> {
    const BLOCK: usize = 24;
    const VALUE_OFF: usize = BLOCK - 8;
    let block = end
        .checked_sub(BLOCK)
        .filter(|&block| r.eq(end, &STRING_MARKER) && r.eq(block, &SK_DIM_HANDLE_END_MARK));
    if let Some(block) = block {
        let value_at = block
            .checked_add(VALUE_OFF)
            .ok_or(crate::carchive::reader::Stop::End(block))?;
        r.handle_value = Some(r.pf64(value_at)?);
    }
    Ok(())
}

const PLACEMENT_SHORT_MAX: usize = 200;

/// The placement block a back-referenced dimension carries: four
/// `CString`s, 234 or 262 bytes, an optional value block, a `CString`, 40, 44
/// or 48 bytes, a `CString` (or, with `parameter`, a trailing object).
pub(crate) fn placement_with(
    r: &mut Reader<'_>,
    prefer_262: bool,
    parameter: bool,
) -> Res<Option<Ptr>> {
    fn marker_at(r: &Reader<'_>, offset: usize) -> bool {
        r.p.checked_add(offset)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    }
    for _ in 0..4 {
        r.cstring()?;
    }
    if parameter {
        let mut len: usize = if prefer_262 { 262 } else { 234 };
        if !marker_at(r, len) && marker_at(r, 262) {
            len = 262;
        }
        r.skip(len);
        if !r.eq(r.p, &STRING_MARKER)
            && r.eq(r.p, &[1, 0, 0, 0, 1, 0, 0, 0])
            && marker_at(r, super::PLACEMENT_VALUE_BLOCK)
        {
            // u32 `1`, u32 `1` and the value again before the string.
            r.skip(super::PLACEMENT_VALUE_BLOCK);
        }
    } else if !marker_at(r, 234) && !marker_at(r, 262) {
        // Parts of `swVersion` 10000 can write a shorter block: zero bytes, two strings, 12 bytes and a string
        // (EV-53).
        let limit =
            r.p.checked_add(PLACEMENT_SHORT_MAX)
                .ok_or_else(|| bad("feature dim placement: no short block"))?;
        let Some(at) = r.find(&STRING_MARKER, r.p, limit) else {
            return Err(bad("feature dim placement: no short block"));
        };
        let end = r
            .cstring_end(at)
            .and_then(|first| r.cstring_end(first))
            .and_then(|second| second.checked_add(12))
            .and_then(|tail| r.cstring_end(tail));
        if end.is_none_or(|end| end > r.len()) {
            return Err(bad("feature dim placement: short block strings"));
        }
        r.jump(at)?;
        r.cstring()?;
        r.cstring()?;
        r.skip(12);
        r.cstring()?;
        return Ok(None);
    } else {
        let short = marker_at(r, 234) && !marker_at(r, 262);
        r.skip(if short { 234 } else { 262 });
    }
    r.cstring()?;
    if parameter
        && objat(r, r.p)
        && !(PLACEMENT_GAPS.into_iter().any(|gap| {
            r.p.checked_add(gap)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
        }))
    {
        return r.ptr(None).map(Some);
    }
    let gap = PLACEMENT_GAPS
        .into_iter()
        .find(|&gap| {
            r.p.checked_add(gap)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
        })
        .unwrap_or(PLACEMENT_GAPS[0]);
    r.skip(gap);
    r.cstring()?;
    Ok(None)
}

pub(crate) fn placement(r: &mut Reader<'_>) -> Res<()> {
    placement_with(r, false, false).map(|_| ())
}

pub(crate) fn featdimhandle(r: &mut Reader<'_>) -> Res<V> {
    if ver_or(r, 0) >= DIM_HANDLE_FF_VERSION && isclass(r, r.p, &["moUnitComponent_c"])? {
        if let Some(value) = component_dimension_handle(r)? {
            return Ok(value);
        }
    }
    dimhandle_prefix(r)?;
    feature_dimension_value(r)
}

fn feature_dimension_value(r: &mut Reader<'_>) -> Res<V> {
    let d = r.ptr(None)?;
    if d.is_ref()
        && r.p
            .checked_add(6)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        r.skip(6);
        placement(r)?;
    }
    Ok(V::from(d))
}

/// A feature dimension handle that opens with a unit component: the component
/// object, the rest of the handle, a back-reference and its placement block.
/// `None` when the bytes do not take that form.
pub(super) fn component_dimension_handle(r: &mut Reader<'_>) -> Res<Option<V>> {
    let handle = r.attempt(|r| {
        r.ptr(Some(&["moUnitComponent_c"]))?;
        dimhandle_tail(r)?;
        let pointer = r.ptr(None)?;
        if !pointer.is_ref() {
            return Err(bad("component dimension back-reference"));
        }
        r.skip(6);
        let mut end = r.p;
        for _ in 0..4 {
            end = r
                .cstring_end(end)
                .ok_or_else(|| bad("component dimension strings"))?;
        }
        let has_marker = |offset: usize| {
            end.checked_add(offset)
                .is_some_and(|at| r.eq(at, &STRING_MARKER))
        };
        if !has_marker(234) && !has_marker(262) {
            return Err(bad("component dimension placement frame"));
        }
        placement(r)?;
        if !isclass(r, r.p, &["moFavoriteHandle_c"])? {
            return Err(bad("component dimension favourite boundary"));
        }
        Ok(V::from(pointer))
    })?;
    if handle.is_ok() {
        r.layout_assumptions.push(
            "feature dimension handle: assume the opening unit-component tag names an object"
                .to_owned(),
        );
    }
    Ok(handle.ok())
}

pub(crate) const PLACEMENT_HANDLE_ZEROS: usize = 16;

pub(crate) fn dimtol(r: &mut Reader<'_>) -> Res<V> {
    let kind = r.u32()?;
    r.u32()?;
    let lo = r.f64()?;
    let hi = r.f64()?;
    r.u8()?;
    f64s(r, 3)?;
    r.cstring()?;
    r.cstring()?;
    r.u8()?;
    r.u32()?;
    r.u8()?;
    f64s(r, 3)?;
    let zeros = if before_named_string(r) {
        TOLERANCE_ZEROS_BEFORE_10000
    } else {
        TOLERANCE_ZEROS
    };
    r.expect_zeros(zeros, "tolerance zero bytes")?;
    if r.eq(r.p, &STRING_MARKER) {
        for _ in 0..3 {
            r.cstring()?;
        }
        r.expect_zeros(4, "tolerance u32 0")?;
    }
    Ok(V::map([
        ("kind", V::from(kind)),
        ("limits", list(vec![V::from(lo), V::from(hi)])),
    ]))
}

pub(crate) fn tail_displays(r: &mut Reader<'_>) -> Res<usize> {
    let mut count = 0_usize;
    while isclass(r, r.p, DISPLAY)? {
        r.ptr(None)?;
        if isclass(r, r.p, &["moFavoriteHandle_c"])? {
            r.ptr(None)?;
        }
        count = count
            .checked_add(1)
            .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    }
    Ok(count)
}

pub(crate) fn display_within(r: &Reader<'_>, window: usize) -> Res<Option<usize>> {
    let end =
        r.p.checked_add(window)
            .ok_or(crate::carchive::reader::Stop::End(r.p))?;
    for q in r.p..end {
        if isclass(r, q, DISPLAY)? {
            return Ok(Some(q));
        }
    }
    Ok(None)
}

/// Whether a display object's class (a class tag or a class declaration) starts at `at` and its lead follows the class:
/// sixteen zero bytes and the marks of [`DISPLAY_LEAD_MARKS`].
pub(crate) fn display_object_at(reader: &Reader<'_>, at: usize) -> Res<bool> {
    const DISPLAY_LEAD_ZEROS_LEN: usize = display_lead::MARKS - display_lead::ZEROS;
    if !isclass(reader, at, DISPLAY)? {
        return Ok(false);
    }
    let lead = reader.body_at(at)?;
    let (Some(zeros_at), Some(marks_at)) = (
        lead.checked_add(display_lead::ZEROS),
        lead.checked_add(display_lead::MARKS),
    ) else {
        return Ok(false);
    };
    Ok(reader.zeros(zeros_at, DISPLAY_LEAD_ZEROS_LEN) && reader.eq(marks_at, &DISPLAY_LEAD_MARKS))
}

pub(crate) fn next_display_object(
    reader: &Reader<'_>,
    from: usize,
    window: usize,
) -> Res<Option<usize>> {
    let end = from
        .checked_add(window)
        .ok_or(crate::carchive::reader::Stop::End(from))?;
    for cursor in from..end {
        if cursor.checked_add(8).is_none_or(|e| e >= reader.len()) {
            break;
        }
        if display_object_at(reader, cursor)? {
            return Ok(Some(cursor));
        }
    }
    Ok(None)
}

pub(crate) fn display_object_within(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if at
        .checked_add(DISPLAY_PROBE)
        .is_none_or(|end| end >= reader.len())
    {
        return Ok(false);
    }
    display_object_at(reader, at)
}

pub(crate) const DISPLAY: &[&str] = &[
    "moDisplayDistanceDim_c",
    "moDisplayRadialDim_c",
    "moDisplayArcLengthDim_c",
    "moDisplayGearDim_c",
    "moDisplayAngularDim_c",
    "moDisplayDiameterDim_c",
    "moDisplayRevolveDim_c",
    "moDisplayCircularPattCntDim_c",
    "moDisplayLinearPattCntDim_c",
    "moDisplayScalarDim_c",
    "moDisplayDim_c",
];

pub(crate) fn each_display(
    r: &mut Reader<'_>,
    mut f: impl FnMut(&mut Reader<'_>, Ptr) -> Res<()>,
) -> Res<()> {
    while isclass(r, r.p, DISPLAY)? {
        let p = r.ptr(None)?;
        f(r, p)?;
    }
    Ok(())
}

pub(crate) fn displays(r: &mut Reader<'_>, dims: &mut Vec<Ptr>) -> Res<()> {
    each_display(r, |_, p| {
        dims.push(p);
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::{dimhandle_tail, placement_with, skdimhandle, DIM_HANDLE_BARE_ZEROS};
    use crate::test_support::carchive::read_with;
    use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

    #[test]
    fn placement_with_preserves_234_vs_262_when_both_markers_match() {
        let mut bytes = Vec::new();
        for _ in 0..4 {
            bytes.extend_from_slice(&STRING_MARKER);
            bytes.push(0);
        }
        let body_start = bytes.len();
        bytes.resize(body_start + 320, 0);
        bytes[body_start + 234..body_start + 237].copy_from_slice(&STRING_MARKER);
        bytes[body_start + 262..body_start + 265].copy_from_slice(&STRING_MARKER);
        // After the 5th empty string (at +234+4=238 or +262+4=266), place a 40-byte gap and 6th empty string.
        bytes[body_start + 238 + 40..body_start + 238 + 43].copy_from_slice(&STRING_MARKER);
        bytes[body_start + 266 + 40..body_start + 266 + 43].copy_from_slice(&STRING_MARKER);

        let end_parameter = read_with(&bytes, None, |r| {
            assert!(placement_with(r, false, true).unwrap().is_none());
            r.p
        });
        assert_eq!(end_parameter, body_start + 238 + 44);

        let end_dimension = read_with(&bytes, None, |r| {
            assert!(placement_with(r, false, false).unwrap().is_none());
            r.p
        });
        assert_eq!(end_dimension, body_start + 266 + 44);
    }

    #[test]
    fn a_sketch_dimension_handle_holds_ten_bytes_between_its_reference_and_its_strings() {
        let handle = |head: usize| {
            let mut bytes = vec![0; DIM_HANDLE_BARE_ZEROS];
            bytes.extend([0, 0xff, 0xff, 0xff, 0xff]);
            bytes.extend([0; 6]);
            bytes.extend([0x34, 0x12]);
            bytes.extend(vec![7; head]);
            for _ in 0..4 {
                bytes.extend(STRING_MARKER);
                bytes.push(0);
            }
            bytes.extend([0; 310]);
            crate::test_support::carchive::read_with_classes(
                &bytes,
                std::collections::HashMap::new(),
                1,
                Some(17_000),
                |reader| skdimhandle(reader).map(|_| reader.p == bytes.len()),
            )
        };
        assert_eq!(handle(10), Ok(true));
        assert!(handle(6).is_err());
    }

    #[test]
    fn a_dimension_handle_can_write_the_f64_1_before_its_end() {
        let tail = |value: &[u8]| {
            let bytes = [&[0; 14][..], value, &[0, 0xff, 0xff, 0xff, 0xff], &[0; 6]].concat();
            crate::test_support::carchive::read_with_classes(
                &bytes,
                std::collections::HashMap::new(),
                1,
                Some(17_000),
                |reader| dimhandle_tail(reader).map(|()| reader.p == bytes.len()),
            )
        };
        assert_eq!(tail(&[]), Ok(true));
        let value = [&[0; 13][..], &1.0_f64.to_le_bytes(), &[0; 13]].concat();
        assert_eq!(tail(&value), Ok(true));
        let other = [&[0; 13][..], &2.0_f64.to_le_bytes(), &[0; 13]].concat();
        assert!(tail(&other).is_err());
    }
}
