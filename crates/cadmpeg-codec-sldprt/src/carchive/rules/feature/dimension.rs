//! Dimensions: the display objects, the feature, reference and sketch dimension handles with
//! their prefix and placement, the reference dimension and the dimension tolerance.

use super::{
    before_named_string, f64s, isclass, isver, list, objat, u32s, ver_or, PLACEMENT_GAPS,
    TOLERANCE_ZEROS, TOLERANCE_ZEROS_BEFORE_10000,
};
use super::{DISPLAY_LEAD_MARKS, DISPLAY_PROBE};
use crate::carchive::reader::{bad, Ptr, Reader, Res, V};
use crate::carchive::rules::favhandle::view_block_end;
use crate::carchive::rules::frame::frame;
use crate::framed_string::MARKER as STRING_MARKER;
use crate::layout::dimension_handle_end_before_5000 as end_before_5000;
use crate::layout::display_object_lead as display_lead;
use crate::layout::reference_dimension_prefix as ref_dim_prefix;
use crate::layout::spatial_dim_handle_head as spatial_head;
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
    if r.eq(r.p + 12, &STRING_MARKER)
        || !matches!(r.pu32(r.p + spatial_head::FLAG), Ok(0 | 1))
        || !r.zeros(
            r.p + spatial_head::ZEROS,
            spatial_head::LEN - spatial_head::ZEROS,
        )
    {
        return false;
    }
    let at = r.p + spatial_head::LEN;
    matches!(r.pu16(at), Ok(SPATIAL_OPERAND_MARK))
        || (matches!(r.pu32(at), Ok(1)) && matches!(r.pu16(at + 4), Ok(SPATIAL_OPERAND_MARK)))
}

/// The part of a spatial dimension handle between its prefix and its first `CString`: the identifier, flag, zero bytes, an
/// optional u32 `1`, and the two operands, each a u16 `13` and an object pointer to a `moCompSketchEntHandle_c`, then a
/// block of 16 or 18 bytes.
fn spatial_operands(r: &mut Reader<'_>) -> Res<()> {
    r.u16()?;
    if !matches!(r.u32()?, 0 | 1) {
        return Err(bad("spatial dim handle flag"));
    }
    r.expect_zeros(
        spatial_head::LEN - spatial_head::ZEROS,
        "spatial dim handle zero",
    )?;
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
        .filter(|len| r.eq(r.p + *len, &STRING_MARKER))
        .collect();
    if let [len] = lens.as_slice() {
        r.skip(*len);
        Ok(())
    } else {
        Err(bad("spatial dim handle block"))
    }
}

const REF_DIM_ZEROS: usize = ref_dim_prefix::FRAME_FLAG - ref_dim_prefix::ZEROS;

/// The first `swVersion` with an extra zero byte before the reference dimension frame flag.
const REF_DIM_EXTRA_ZERO_VERSION: u32 = 19000;

const REF_DIM_END_ZEROS: usize = 9;

/// `moRefDimHandle_c`: the dimension handle's prefix and a `moRefDim2E_c` (two entities) or
/// `moRefDim1E_c` (one entity) object that the handle opens in place.
pub(crate) fn refdimhandle(r: &mut Reader<'_>) -> Res<V> {
    dimhandle_prefix(r)?;
    let dimension = r.ptr(Some(&["moRefDim2E_c", "moRefDim1E_c"]))?;
    Ok(V::from(dimension))
}

pub(crate) fn refdim2e(r: &mut Reader<'_>) -> Res<V> {
    r.expect_bytes(&2_u32.to_le_bytes(), "reference dimension 2")?;
    let first = r.u32()?;
    let second = r.u32()?;
    let zeros = if ver_or(r, 0) >= REF_DIM_EXTRA_ZERO_VERSION {
        REF_DIM_ZEROS + 1
    } else {
        REF_DIM_ZEROS
    };
    r.expect_zeros(zeros, "reference dimension zero")?;
    let flag = r.byte(r.p)?;
    let frame = frame(r, "reference dimension frame")?;
    r.expect_bytes(&[0, 1], "reference dimension flag")?;
    let direction = f64s(r, 3)?;
    r.expect_bytes(&[0], "reference dimension direction zero")?;
    r.expect_bytes(&[1], "reference dimension last flag")?;
    r.expect_zeros(REF_DIM_END_ZEROS, "reference dimension end zero")?;
    Ok(V::map([
        ("a", V::from(first)),
        ("b", V::from(second)),
        ("frame_flag", V::from(flag)),
        ("frame", list(frame)),
        ("direction", list(direction)),
    ]))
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
            .find(|&gap| r.eq(r.p + gap, &STRING_MARKER));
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
    let shown = r.handle_value.take().filter(|_| distance);
    r.displayed.push((at, shown));
    if first.class() == Some("moRefDimHandle_c") {
        r.ptr(None)?;
    }
    r.ptr(None)?;
    if let Some(fp) = r.favflag.take() {
        let found = (fp..fp + DISPLAY_VIEW_REACH)
            .step_by(2)
            .take_while(|&j| j + 4 < r.len())
            .find(|&j| {
                r.tagged_class_at(j)
                    .is_some_and(|c| DISPLAY.contains(&&**c))
            });
        if r.depth == 1 {
            if !(r.pu32(fp)? == 0 && r.pu32(fp + 4)? == 8) {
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
        let end = (r.p + 64).min(r.len());
        let has_marker = r.b[r.p.min(end)..end]
            .windows(3)
            .any(|w| w == STRING_MARKER);
        if has_marker {
            let mut j = r.p;
            while j < r.p + 64 && j + 4 < r.len() {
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
                j += 1;
            }
        } else {
            let mut j = r.p;
            while j < r.p + 128 && j + 4 < r.len() {
                if r.tagged_class_at(j)
                    .is_some_and(|c| DISPLAY.contains(&&**c))
                {
                    r.jump(j)?;
                    break;
                }
                j += 1;
            }
        }
    }
    let arc_length = r
        .open
        .last()
        .is_some_and(|(class, _)| &**class == "moDisplayArcLengthDim_c");
    if arc_length && r.eq(r.p, &ARC_LENGTH_DIM_TAIL) && objat(r, r.p + ARC_LENGTH_DIM_TAIL.len()) {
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
        && r.eq(r.p + DIM_HANDLE_BARE_ZEROS, &[0x00, 0xff, 0xff, 0xff, 0xff])
    {
        r.skip(DIM_HANDLE_BARE_ZEROS);
        return dimhandle_sentinel(r);
    }
    if ver_or(r, 99999) < DIM_HANDLE_FF_VERSION {
        r.skip(DIM_HANDLE_LEAD);
        r.expect_zeros(DIM_HANDLE_ZEROS_BEFORE_11000, "dim handle zero")?;
    } else {
        let lead = if r.st.part.config || !r.ffs(r.p + DIM_HANDLE_LEAD, 16) {
            (DIM_HANDLE_LEAD..=DIM_HANDLE_RELATION_LEAD)
                .find(|&lead| r.ffs(r.p + lead, 16))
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
    let value = r.p + DIM_HANDLE_VALUE_ZEROS;
    let after = value + size_of::<f64>();
    if r.zeros(r.p, DIM_HANDLE_VALUE_ZEROS)
        && r.eq(value, &1.0_f64.to_le_bytes())
        && r.zeros(after, DIM_HANDLE_VALUE_ZEROS)
    {
        r.p = after + DIM_HANDLE_VALUE_ZEROS;
    }
    dimhandle_sentinel(r)
}

/// The zero bytes on each side of the f64 `1` that a dimension handle can write before its i32
/// `-1`.
const DIM_HANDLE_VALUE_ZEROS: usize = 13;

/// The zero byte, i32 `-1` and zero bytes that end a dimension handle.
fn dimhandle_sentinel(r: &mut Reader<'_>) -> Res<()> {
    r.expect_bytes(&[0x00, 0xff, 0xff, 0xff, 0xff], "dim handle -1")?;
    if ver_or(r, u32::MAX) >= DIM_HANDLE_ZEROS_VERSION {
        r.expect_zeros(DIM_HANDLE_END_ZEROS, "dim handle 6 zero")?;
        return Ok(());
    }
    r.expect_bytes(&end_before_5000::ZEROS_VALUE, "dim handle 2 zero")?;
    if r.zeros(
        r.p,
        DIM_HANDLE_END_ZEROS - end_before_5000::ZEROS_VALUE.len(),
    ) {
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
    (0..=SK_DIM_UNIT_LATE_REACH)
        .step_by(2)
        .find(|&z| {
            r.zeros(r.p, z)
                && (0..3).all(|i| {
                    r.pu16(r.p + z + 2 * i)
                        .is_ok_and(|w| w != 0 && w <= SK_DIM_UNIT_WORD_MAX)
                })
                && r.zeros(r.p + z + 6, SK_DIM_UNIT_WORDS)
                && r.eq(r.p + z + 6 + SK_DIM_UNIT_WORDS, &STRING_MARKER)
        })
        .map(|z| r.p + z + 6 + SK_DIM_UNIT_WORDS)
}

/// The bytes between a sketch dimension handle's entity handle list words
/// and its strings: a u32, two u16 flags and u16 `0`, as after the reference
/// of a handle without the list; or zero bytes.
pub(crate) fn unit_list_tail(r: &mut Reader<'_>) -> Res<()> {
    let flag = |at: usize| r.pu16(at).is_ok_and(|w| w <= SK_DIM_UNIT_WORD_MAX);
    if flag(r.p + 4)
        && flag(r.p + 6)
        && r.zeros(r.p + 8, 2)
        && r.eq(r.p + SK_DIM_UNIT_WORDS, &STRING_MARKER)
    {
        r.skip(SK_DIM_UNIT_WORDS);
        return Ok(());
    }
    if let Some(end) = late_unit_words_end(r) {
        r.p = end;
        return Ok(());
    }
    r.p = r
        .string_after_zeros(r.p, SK_DIM_UNIT_TAIL_REACH - 1)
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
        let mut units = Vec::new();
        if r.zeros(r.p, SK_DIM_UNIT_LEAD) && objat(r, r.p + SK_DIM_UNIT_LEAD + 2) {
            // A list of entity handles, each after a u16, then u16 `0`, `1` or `2`, three
            // u16 and zero bytes before the strings.
            r.skip(SK_DIM_UNIT_LEAD);
            r.st.sk.set_handle_units(true);
            let mut read = || -> Res<()> {
                while objat(r, r.p + 2) {
                    let word = r.u16()?;
                    units.push(V::List(vec![V::from(word), V::from(r.ptr(None)?)]));
                }
                Ok(())
            };
            let read = read();
            r.st.sk.set_handle_units(false);
            read?;
            if r.u16()? > SK_DIM_UNIT_END_MAX {
                return Err(bad(format!("dimension handle unit end at +{}", r.p - 2)));
            }
            for _ in 0..3 {
                r.u16()?;
            }
            unit_list_tail(r)?;
        }
    }
    if r.eq(r.p, &[1, 0, 0, 0]) && r.eq(r.p + 4, &STRING_MARKER) {
        // u32 `1` before the strings.
        r.skip(4);
    }
    let mut strs = Vec::new();
    for _ in 0..4 {
        strs.push(V::from(r.cstring()?));
    }
    if c.as_deref() == Some("moSkDimHandleSpline_c") {
        // A spline's handle: a block of its point indices, then the end
        // marker, u32 `1`, u32 `1`, an f64 and a `CString`.
        let Some(at) = r.find(
            &SK_DIM_HANDLE_END_MARK,
            r.p,
            r.p + SK_DIM_HANDLE_SPLINE_REACH,
        ) else {
            return Err(bad("spline dimension handle: no end marker"));
        };
        r.p = at + SK_DIM_HANDLE_END_MARK.len();
        r.u32()?;
        r.u32()?;
        r.f64()?;
        strs.push(V::from(r.cstring()?));
        return Ok(list(strs));
    }
    let count = c.as_deref().is_some_and(|c| {
        c == "moSkDimHandleLinearPattCnt_c" || c == "moSkDimHandleCircularPattCnt_c"
    });
    let tail = if count { 282 } else { 310 };
    let long = tail + SK_DIM_HANDLE_LONG_TAIL;
    if !objat(r, r.p + tail) && r.eq(r.p + long, &STRING_MARKER) && objat(r, r.p + long + 4) {
        r.skip(long);
        note_handle_value(r, r.p)?;
        strs.push(V::from(r.cstring()?));
        return Ok(list(strs));
    }
    // The empty string of the end block takes four bytes.
    note_handle_value(r, r.p + tail - STRING_MARKER.len() - 1)?;
    r.skip(tail);
    Ok(list(strs))
}

/// Notes the value that a sketch dimension handle holds in the end block whose string starts at `end`:
/// the end marker, u32 `1`, u32 `1` and the value as an f64.
fn note_handle_value(r: &mut Reader<'_>, end: usize) -> Res<()> {
    const BLOCK: usize = 24;
    let block = end
        .checked_sub(BLOCK)
        .filter(|&block| r.eq(end, &STRING_MARKER) && r.eq(block, &SK_DIM_HANDLE_END_MARK));
    if let Some(block) = block {
        r.handle_value = Some(r.pf64(block + BLOCK - 8)?);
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
    for _ in 0..4 {
        r.cstring()?;
    }
    if parameter {
        let mut len = if prefer_262 { 262 } else { 234 };
        if !r.eq(r.p + len, &STRING_MARKER) && r.eq(r.p + 262, &STRING_MARKER) {
            len = 262;
        }
        r.skip(len);
        if !r.eq(r.p, &STRING_MARKER)
            && r.eq(r.p, &[1, 0, 0, 0, 1, 0, 0, 0])
            && r.eq(r.p + super::PLACEMENT_VALUE_BLOCK, &STRING_MARKER)
        {
            // u32 `1`, u32 `1` and the value again before the string.
            r.skip(super::PLACEMENT_VALUE_BLOCK);
        }
    } else if !r.eq(r.p + 234, &STRING_MARKER) && !r.eq(r.p + 262, &STRING_MARKER) {
        // Parts of `swVersion` 10000 can write a shorter block: zero bytes, two strings, 12 bytes and a string
        // (EV-53).
        let Some(at) = r.find(&STRING_MARKER, r.p, r.p + PLACEMENT_SHORT_MAX) else {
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
        r.p = at;
        r.cstring()?;
        r.cstring()?;
        r.skip(12);
        r.cstring()?;
        return Ok(None);
    } else {
        let short = r.eq(r.p + 234, &STRING_MARKER) && !r.eq(r.p + 262, &STRING_MARKER);
        r.skip(if short { 234 } else { 262 });
    }
    r.cstring()?;
    if parameter
        && objat(r, r.p)
        && !(PLACEMENT_GAPS
            .into_iter()
            .any(|gap| r.eq(r.p + gap, &STRING_MARKER)))
    {
        return r.ptr(None).map(Some);
    }
    let gap = PLACEMENT_GAPS
        .into_iter()
        .find(|&gap| r.eq(r.p + gap, &STRING_MARKER))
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
    if d.is_ref() && r.eq(r.p + 6, &STRING_MARKER) {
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
        if !r.eq(end + 234, &STRING_MARKER) && !r.eq(end + 262, &STRING_MARKER) {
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
    let mut count = 0;
    while isclass(r, r.p, DISPLAY)? {
        r.ptr(None)?;
        if isclass(r, r.p, &["moFavoriteHandle_c"])? {
            r.ptr(None)?;
        }
        count += 1;
    }
    Ok(count)
}

pub(crate) fn display_within(r: &Reader<'_>, window: usize) -> Res<Option<usize>> {
    for q in r.p..r.p + window {
        if isclass(r, q, DISPLAY)? {
            return Ok(Some(q));
        }
    }
    Ok(None)
}

/// Whether a display object's class (a class tag or a class declaration) starts at `at` and its lead follows the class:
/// sixteen zero bytes and the marks of [`DISPLAY_LEAD_MARKS`].
pub(crate) fn display_object_at(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if !isclass(reader, at, DISPLAY)? {
        return Ok(false);
    }
    let lead = reader.body_at(at)?;
    Ok(reader.zeros(
        lead + display_lead::ZEROS,
        display_lead::MARKS - display_lead::ZEROS,
    ) && reader.eq(lead + display_lead::MARKS, &DISPLAY_LEAD_MARKS))
}

pub(crate) fn next_display_object(
    reader: &Reader<'_>,
    from: usize,
    window: usize,
) -> Res<Option<usize>> {
    let mut cursor = from;
    while cursor < from + window && cursor + 8 < reader.len() {
        if display_object_at(reader, cursor)? {
            return Ok(Some(cursor));
        }
        cursor += 1;
    }
    Ok(None)
}

pub(crate) fn display_object_within(reader: &Reader<'_>, at: usize) -> Res<bool> {
    if at + DISPLAY_PROBE >= reader.len() {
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
    use super::{dimhandle_tail, placement_with};
    use crate::framed_string::MARKER as STRING_MARKER;
    use crate::test_support::carchive::read_with;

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
