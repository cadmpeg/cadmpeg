//! In-context (assembly) references: `moContextChainComponent_c` and the
//! chain it names, and the backed-up sketch geometry records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::sync::Arc;

use super::super::reader::{bad, ComponentPath, Ptr, Reader, Res, V};
use super::feature::{class_ends_with, isver, objat, ver_or};
use super::frame::{frame, frame_end};
use crate::layout::context_form_a_tail as form_a_tail;
use crate::layout::context_form_a_tail_middle as form_a_middle;
use crate::layout::context_form_a_tail_short as form_a_short;
use cadmpeg_core::mfc_string::MARKER as STRING_MARKER;

/// `xform`: u8 1, u8 0, a flag, 12 or 3 f64, f64 1, u8 0.
pub(crate) fn xform(r: &mut Reader<'_>) -> Res<V> {
    let a = r.u8()?;
    let b = r.u8()?;
    if (a, b) != (1, 0) {
        return Err(bad("context transform head"));
    }
    let m = frame(r, "context transform")?;
    r.expect_bytes(&[0], "context transform u8 0")?;
    Ok(V::List(m))
}

/// A context component of a file below `swVersion` 11000 can hold a word other than 4 and 5 after
/// its pointers, and write the object of the referenced entity in place of the 16 bytes `ff`
/// (EV-57).
mod context_old {
    use super::{objat, ver_or, Reader};
    use crate::layout::context_old_lead as lead;

    pub(super) const WORD_VERSION: u32 = 11000;

    pub(super) fn reference_follows(r: &Reader<'_>) -> bool {
        ver_or(r, 99999) < WORD_VERSION
            && r.zeros(r.p, lead::ONE)
            && r.p
                .checked_add(lead::ONE)
                .is_some_and(|at| r.eq(at, &lead::ONE_VALUE.to_le_bytes()))
            && r.p
                .checked_add(lead::ZEROS_AFTER_ONE)
                .is_some_and(|at| r.zeros(at, lead::FLAG - lead::ZEROS_AFTER_ONE))
            && r.p
                .checked_add(lead::FLAG)
                .is_some_and(|at| r.pu32(at).is_ok_and(|flag| flag <= 1))
            && r.p
                .checked_add(lead::TAIL)
                .is_some_and(|at| r.zeros(at, lead::LEN - lead::TAIL))
            && r.p.checked_add(lead::LEN).is_some_and(|at| objat(r, at))
    }
}

/// A component placement: a flag byte, twelve little-endian f64 (a rotation
/// and a translation) when it is `1` and three (a translation) when it is
/// `0`, f64 `1` and a zero byte.
pub(crate) fn placement(r: &mut Reader<'_>) -> Res<V> {
    let values = frame(r, "placement")?;
    r.expect_bytes(&[0], "placement u8 0")?;
    Ok(V::List(values))
}

/// The tail of a component placement in a mate operand: a little-endian u32
/// (a Unicode `CString`, the entity's name, follows when it is `1`), the
/// optional version number, i32 `-1` and `00 8d 27 00`.
pub(crate) fn faceted_tail(r: &mut Reader<'_>) -> Res<V> {
    let named = r.u32()? == 1;
    let name = if named {
        V::from(r.cstring()?)
    } else {
        V::None
    };
    let version = isver(r, r.p);
    if version {
        r.skip(4);
    }
    if version
        && !r.eq(r.p, &FACETED_END)
        && r.p
            .checked_add(8)
            .is_some_and(|at| r.eq(at, &[1, 0, 0, 0, 0, 0, 0, 0]) || super::feature::objat(r, at))
    {
        return Ok(name);
    }
    if named || version || r.eq(r.p, &FACETED_END) {
        r.expect_bytes(&FACETED_END, "faceted tail")?;
    }
    Ok(name)
}

const FACETED_END: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0, 0x8d, 0x27, 0];

/// `moFacetedData_c`: u16 `0`, or u16 `1`, a u32 count and that many points;
/// a mate operand's entity, component, face identity, instance name and
/// component placement.
pub(crate) fn faceted(r: &mut Reader<'_>) -> Res<V> {
    let mut points = Vec::new();
    match r.u16()? {
        0 => {}
        1 => {
            let count = r.u32()?;
            if count > FACETED_POINTS {
                return Err(bad("faceted point count"));
            }
            let coords = count
                .checked_mul(3)
                .ok_or_else(|| bad("faceted point coordinate count"))?;
            for _ in 0..coords {
                points.push(V::from(r.f64()?));
            }
        }
        _ => return Err(bad("faceted u16 0")),
    }
    let entity = r.u32()?;
    let mut links = Vec::new();
    for _ in 0..3 {
        links.push(V::from(r.u32()?));
    }
    r.expect_zeros(4, "faceted u32 0")?;
    let component = r.u32()?;
    r.expect_bytes(&[0xff; 4], "faceted -1")?;
    let identity = match r.u32()? {
        0 => V::from(r.cstring()?),
        1 => V::None,
        _ => return Err(bad("faceted identity flag")),
    };
    r.expect_bytes(&[1, 0, 0, 0], "faceted u32 1")?;
    let instance = r.cstring()?;
    r.expect_zeros(4, "faceted placement u32 0")?;
    r.expect_bytes(&[1, 0, 0, 0], "faceted placement u32 1")?;
    let placement = placement(r)?;
    faceted_tail(r)?;
    Ok(V::map([
        ("entity", V::from(entity)),
        ("links", V::List(links)),
        ("component", V::from(component)),
        ("identity", identity),
        ("instance", V::from(instance)),
        ("placement", placement),
        ("points", V::List(points)),
    ]))
}

const FACETED_POINTS: u32 = 4096;

/// The largest word after a mate selection's u32 `1`.
pub(crate) const MATE_SELECTION_KIND_MAX: u32 = 8;

/// The bytes of u16 `0` and two u32 after a selection's compressed body.
const BODY_WORDS_END: usize = 10;
const SELECTION_BODY_GAP: usize = 40;

struct MateSelectionHead {
    entry: Ptr,
    id: u32,
    frames: Vec<V>,
    words: Vec<V>,
    marker: u32,
}

impl MateSelectionHead {
    fn into_value(self, extra: impl IntoIterator<Item = (&'static str, V)>) -> V {
        let mut map = V::map([
            ("entry", V::from(self.entry)),
            ("id", V::from(self.id)),
            ("frames", V::List(self.frames)),
            ("words", V::List(self.words)),
            ("marker", V::from(self.marker)),
        ]);
        for (key, value) in extra {
            map.set(key, value);
        }
        map
    }
}

/// A selected edge or face that writes a compressed body after its marker:
/// values, the body, eight `ff` bytes, six zero bytes, seven f64, a
/// little-endian u32 flag (`0` or `1`) and the direction (u16 `0`, or u16 `1`
/// and three f64).
fn bodied_selection(r: &mut Reader<'_>, mut head: MateSelectionHead, gap: usize) -> Res<V> {
    let lead = r.slice(r.p, gap).to_vec();
    r.skip(gap);
    super::sketch::blob(r)?;
    if r.zeros(r.p, 2)
        && r.p
            .checked_add(BODY_WORDS_END)
            .is_some_and(|at| r.zeros(at, 16))
        && r.p
            .checked_add(BODY_WORDS_END + 16)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        // u16 `0` and two little-endian u32 before the mate's tail.
        r.skip(2);
        head.words = vec![V::from(r.u32()?), V::from(r.u32()?)];
        return Ok(head.into_value([("lead", V::Bytes(lead))]));
    }
    r.expect_bytes(&[0xff; 8], "mate selection body ff")?;
    r.expect_zeros(6, "mate selection body zero bytes")?;
    let mut geometry = Vec::new();
    for _ in 0..7 {
        geometry.push(V::from(r.f64()?));
    }
    let flag = r.u32()?;
    if flag > 1 {
        return Err(bad("mate selection body flag"));
    }
    let mut direction = Vec::new();
    if r.eq(r.p, &[0, 0]) {
        r.skip(2);
    } else {
        r.expect_bytes(&[1, 0], "mate selection body u16 1")?;
        for _ in 0..3 {
            direction.push(V::from(r.f64()?));
        }
    }
    Ok(head.into_value([
        ("lead", V::Bytes(lead)),
        ("geometry", V::List(geometry)),
        ("flag", V::from(flag)),
        ("direction", V::List(direction)),
    ]))
}

/// The most bytes of values a selected plane can write after its frame before f64 `1`.
const PLANE_SELECTION_EXTRA: usize = 40;

const TEMP_AXIS_SELECTION_TAIL: usize = 64;

/// The bytes after the two f64 of a selected circle's short range: a zero
/// byte, eight `ff` bytes and six zero bytes.
const SHORT_RANGE_GAP: usize = 15;

pub(crate) fn mateselection(
    r: &mut Reader<'_>,
    class: &str,
    entry: super::super::reader::Ptr,
) -> Res<V> {
    // An in-place mate's orthogonal plane has the layout of a plane.
    let class = if class == "moOrthogonalPlaneRef_w" {
        "moPlaneRef_w"
    } else {
        class
    };
    let lead_word = r.u32()?;
    if !matches!(lead_word, 0 | 1 | 3) {
        return Err(bad("mate selection u32 1"));
    }
    let kind = r.u32()?;
    if lead_word == 3 {
        // A u32 between the kind and the identifier.
        r.u32()?;
    }
    if kind > MATE_SELECTION_KIND_MAX {
        return Err(bad(format!("mate selection kind {kind}")));
    }
    let id = r.u32()?;
    let mut frames = Vec::new();
    for _ in 0..2 {
        if r.eq(r.p, &[1, 0]) {
            frames.push(xform(r)?);
        } else {
            r.expect_bytes(&[0, 0], "mate selection empty frame")?;
            frames.push(V::None);
        }
    }
    let lead = r.u32()?;
    r.expect_zeros(4, "mate selection u32 0")?;
    let mut words = vec![V::from(lead)];
    // Before 12000: three words, the version and eight zero bytes, with no marker.
    let old = super::feature::ver_or(r, 99999) < 12000
        && r.p.checked_add(12).is_some_and(|at| isver(r, at))
        && r.p.checked_add(16).is_some_and(|at| r.zeros(at, 8));
    for _ in 0..if old { 3 } else { 4 } {
        words.push(V::from(r.u32()?));
    }
    if !isver(r, r.p) {
        return Err(bad(format!("mate selection version at {}", r.p)));
    }
    r.skip(4);
    r.expect_zeros(if old { 8 } else { 12 }, "mate selection 12 zero")?;
    let marker = r.pu32(r.p)?;
    let marker = if old {
        0
    } else if matches!(marker, 1 | 3 | u32::MAX) {
        r.skip(4);
        marker
    } else {
        // A u32 `0` marker, where the direction or the plane frame follows it.
        let cylinder = |at: usize| {
            at.checked_add(8 * (4 + 7))
                .is_some_and(|p| r.eq(p, &[1, 0]))
        };
        let plane = |at: usize| {
            at.checked_add(8 * (4 + 6))
                .is_some_and(|p| frame_end(r, p).is_some())
        };
        let shifted =
            |fits: &dyn Fn(usize) -> bool| !fits(r.p) && r.p.checked_add(4).is_some_and(fits);
        let zero_marker = match class {
            "moCylinderRef_w" => shifted(&cylinder),
            "moPlaneRef_w" => shifted(&plane),
            _ => false,
        };
        if r.zeros(r.p, 4) && zero_marker {
            r.skip(4);
        }
        0
    };
    let head = MateSelectionHead {
        entry,
        id,
        frames,
        words,
        marker,
    };
    if class == "moLineRef_w" {
        return line_selection(r, head);
    }
    if class == "moEndPointRef_w"
        && r.p.checked_add(32).is_some_and(|at| r.zeros(at, 4))
        && r.p
            .checked_add(36)
            .is_some_and(|at| super::feature::objat(r, at))
    {
        // The point (three f64), an f64 and u32 `0`.
        let mut point = Vec::new();
        for _ in 0..3 {
            point.push(V::from(r.f64()?));
        }
        let parameter = r.f64()?;
        r.skip(4);
        return Ok(head.into_value([
            ("geometry", V::List(point)),
            ("parameter", V::from(parameter)),
        ]));
    }
    if class == "moPointRef_w" {
        let mut point = Vec::new();
        for _ in 0..3 {
            point.push(V::from(r.f64()?));
        }
        return Ok(head.into_value([("geometry", V::List(point))]));
    }
    if !matches!(class, "moPlaneRef_w" | "moConeRef_w") {
        if let Some(gap) = (0..=SELECTION_BODY_GAP).find(|&k| {
            r.p.checked_add(k).is_some_and(|at| {
                super::feature::isblob(r, at).unwrap_or(false)
                    && at
                        .checked_add(10)
                        .is_some_and(|m| r.eq(m, &super::feature::BLOB_MARK))
            })
        }) {
            return bodied_selection(r, head, gap);
        }
    }
    let mut range = Vec::new();
    let short_range = class == "moCircleRef_w"
        && r.p.checked_add(16).is_some_and(|at| r.eq(at, &[0]))
        && r.p.checked_add(17).is_some_and(|at| r.ffs(at, 8))
        && r.p.checked_add(25).is_some_and(|at| r.zeros(at, 6));
    for _ in 0..if short_range { 2 } else { 4 } {
        range.push(V::from(r.f64()?));
    }
    if short_range {
        r.skip(SHORT_RANGE_GAP);
    }
    let count = match class {
        "moPlaneRef_w" => 6,
        "moConeRef_w" => 8,
        "moSphereRef_w" => 4,
        _ => 7,
    };
    let mut geometry = Vec::new();
    for _ in 0..count {
        geometry.push(V::from(r.f64()?));
    }
    let mut direction = Vec::new();
    if matches!(class, "moConeRef_w" | "moSphereRef_w") {
    } else if class == "moTempAxisRef_w" {
        // Zero bytes up to the next object, or up to the sixteen bytes and two empty strings
        // that end the mate.
        let tail = [0xff, 0xfe, 0xff, 0, 0xff, 0xfe, 0xff, 0];
        let Some(z) = (0..=TEMP_AXIS_SELECTION_TAIL).find_map(|z| {
            let at = r.p.checked_add(z)?;
            if !r.zeros(r.p, z) {
                None
            } else if objat(r, at) {
                Some(z)
            } else if z >= 16 && r.eq(at, &tail) {
                z.checked_sub(16)
            } else {
                None
            }
        }) else {
            return Err(bad("mate temporary axis tail"));
        };
        r.skip(z);
    } else if class == "moPlaneRef_w" {
        direction.extend(frame(r, "mate plane frame")?);
        r.expect_bytes(&[0], "mate plane u8 0")?;
        for _ in 0..3 {
            r.f64()?;
        }
        // Values ending in f64 `1`, then eight or sixteen zero bytes before the next selection.
        if let Some(k) = (0..=PLANE_SELECTION_EXTRA).find(|&j| {
            let Some(val_at) = r.p.checked_add(j) else {
                return false;
            };
            let Some(z_at) = val_at.checked_add(8) else {
                return false;
            };
            r.pf64(val_at).is_ok_and(|value| value == 1.0)
                && !r.slice(r.p, j).contains(&0xff)
                && [8_usize, 16]
                    .into_iter()
                    .any(|z| r.zeros(z_at, z) && z_at.checked_add(z).is_some_and(|at| objat(r, at)))
        }) {
            let z: usize = if r
                .p
                .checked_add(k)
                .and_then(|at| at.checked_add(16))
                .is_some_and(|at| objat(r, at))
                && r.p
                    .checked_add(k)
                    .and_then(|at| at.checked_add(8))
                    .is_some_and(|at| r.zeros(at, 8))
            {
                8
            } else {
                16
            };
            r.skip(
                k.checked_add(8)
                    .and_then(|n| n.checked_add(z))
                    .ok_or_else(|| bad("mate plane skip overflow"))?,
            );
        }
    } else {
        if short_range {
            r.expect_bytes(&[1, 0, 0, 0], "mate circle direction u32 1")?;
        }
        r.expect_bytes(&[1, 0], "mate selection direction u16 1")?;
        for _ in 0..3 {
            direction.push(V::from(r.f64()?));
        }
    }
    Ok(head.into_value([
        ("range", V::List(range)),
        ("geometry", V::List(geometry)),
        ("direction", V::List(direction)),
    ]))
}

/// The rest of a selected line after its marker: a parameter range (two
/// f64), the line (a point and a direction, six f64), and a zero byte, or 21
/// zero bytes, u16 `1`, six zero bytes and a direction (three f64).
fn line_selection(r: &mut Reader<'_>, head: MateSelectionHead) -> Res<V> {
    const LINE_SELECTION_BLOCK: usize = 8 * LINE_SELECTION_FRAME_VALUES;
    const LINE_SELECTION_TRANSFORM: usize = 2 + 8 * 3;
    let mut range = Vec::new();
    for _ in 0..2 {
        range.push(V::from(r.f64()?));
    }
    let mut geometry = Vec::new();
    for _ in 0..6 {
        geometry.push(V::from(r.f64()?));
    }
    if r.eq(r.p, &[0])
        && (r
            .p
            .checked_add(1)
            .is_some_and(|at| super::feature::objat(r, at))
            || (r.p.checked_add(1).is_some_and(|at| r.zeros(at, 16))
                && r.p
                    .checked_add(17)
                    .is_some_and(|at| r.eq(at, &STRING_MARKER)))
            || (r.p.checked_add(1).is_some_and(|at| r.zeros(at, 8))
                && r.p.checked_add(9).is_some_and(|at| {
                    super::feature::isclass(r, at, &["moMateAnalysisData_c"]).unwrap_or(false)
                })))
    {
        r.skip(1);
        return Ok(head.into_value([("range", V::List(range)), ("geometry", V::List(geometry))]));
    }
    if r.p
        .checked_add(LINE_SELECTION_BLOCK)
        .is_some_and(|at| super::frame::transform_pair_at(r, at))
        && r.p
            .checked_add(LINE_SELECTION_BLOCK + 2 * LINE_SELECTION_TRANSFORM + 24)
            .is_some_and(|at| r.eq(at, &[0, 1, 0, 0, 0]))
    {
        // A box and a point and normal, then two transforms (u16 `0`, three f64 and a scale f64 `1`),
        // an f64, a zero byte, u32 `1` and a little-endian u32.
        let frame = super::feature::f64s(r, LINE_SELECTION_FRAME_VALUES)?;
        let transforms = super::frame::read_transform_pair(r, false)?
            .into_iter()
            .map(V::List)
            .collect();
        let tail = r.f64()?;
        r.expect_bytes(&[0, 1, 0, 0, 0], "line selection transform tail")?;
        let word = r.u32()?;
        return Ok(head.into_value([
            ("range", V::List(range)),
            ("geometry", V::List(geometry)),
            ("frame", V::List(frame)),
            ("transforms", V::List(transforms)),
            ("tail", V::from(tail)),
            ("word", V::from(word)),
        ]));
    }
    let flagged = r.zeros(r.p, 1)
        && r.p.checked_add(1).is_some_and(|at| r.eq(at, &[1]))
        && r.p.checked_add(2).is_some_and(|at| r.zeros(at, 19));
    if flagged {
        r.skip(21);
    } else {
        r.expect_zeros(21, "line selection zero bytes")?;
    }
    r.expect_bytes(&[1, 0], "line selection u16 1")?;
    r.expect_zeros(6, "line selection six zero bytes")?;
    let mut direction = Vec::new();
    for _ in 0..3 {
        direction.push(V::from(r.f64()?));
    }
    if flagged {
        for _ in 0..LINE_SELECTION_FLAGGED_VALUES {
            direction.push(V::from(r.f64()?));
        }
    }
    Ok(head.into_value([
        ("range", V::List(range)),
        ("geometry", V::List(geometry)),
        ("direction", V::List(direction)),
    ]))
}

const LINE_SELECTION_FRAME_VALUES: usize = 10;
const LINE_SELECTION_FLAGGED_VALUES: usize = 6;

const CONTEXT_SHORT_REACH: usize = 64;

/// Where form A's sixteen `ff` bytes start after the component identifier.
const CONTEXT_FF_AT: usize = 32;

pub(crate) fn contextcomp(r: &mut Reader<'_>) -> Res<V> {
    let chain_at =
        r.p.checked_add(2)
            .ok_or_else(|| bad("context chain offset"))?;
    let value = contextcomp_body(r)?;
    if let V::Map(fields) = &value {
        if let (Some(V::Ptr(chain)), Some(V::Str(form))) = (fields.get("chain"), fields.get("form"))
        {
            if let Some(path) = r.pointed_component_path(chain_at, chain) {
                r.note_context(matches!(form.as_str(), "B" | "C"), path);
            }
        }
    }
    Ok(value)
}

fn contextcomp_body(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("context u16 2"));
    }
    let chain = r.ptr(None)?;
    let comp = r.ptr(None)?;
    if !r.eq(r.p, &[0, 0]) || r.p.checked_add(4).is_none_or(|at| !r.eq(at, &[1, 0, 0, 0])) {
        return Err(bad("context 0 4 1 0"));
    }
    r.skip(2);
    let kind = r.u16()?;
    r.skip(4);
    let _fl = r.u32()?;
    let cid = r.u32()?;
    if r.pu32(r.p)? == cid
        && r.p
            .checked_add(CONTEXT_FF_AT)
            .is_none_or(|at| !r.eq(at, &[0xff; 16]))
        && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 8))
        && r.p
            .checked_add(12)
            .is_some_and(|at| r.pu32(at).is_ok_and(|w| w == 1))
    {
        if let Some(tail_at) = r.p.checked_add(16) {
            let z = 16_usize
                .checked_add(r.zero_run(tail_at, CONTEXT_SHORT_REACH - 16))
                .ok_or_else(|| bad("context short zero run overflow"))?;
            if r.p
                .checked_add(z)
                .is_some_and(|at| super::feature::objat(r, at))
            {
                r.skip(z.checked_sub(1).ok_or_else(|| bad("context short skip"))?);
                return Ok(V::map([
                    ("chain", V::from(chain)),
                    ("comp", V::from(comp)),
                    ("id", V::from(cid)),
                    ("form", V::from("D")),
                    ("kind", V::from(kind)),
                ]));
            }
        }
    }
    let mut entity = Ptr::Null;
    let form = if r.pu32(r.p)? == cid
        || r.p
            .checked_add(CONTEXT_FF_AT)
            .is_some_and(|at| r.eq(at, &[0xff; 16]))
    {
        r.u32()?;
        r.u32()?;
        if context_old::reference_follows(r) {
            r.skip(crate::layout::context_old_lead::LEN);
            entity = r.ptr(None)?;
        } else {
            r.skip(24);
            r.expect_bytes(&[0xff; 16], "context ff")?;
            // The form A tail: zero bytes whose count the file's version selects.
            match ver_or(r, 99999) {
                11000 => r.expect_zeros(form_a_short::LEN, "context ff tail")?,
                12000 => r.expect_zeros(form_a_middle::LEN, "context ff tail")?,
                _ => r.skip(form_a_tail::LEN),
            }
        }
        "A"
    } else {
        xform(r)?;
        let mut c = vec![0; 12];
        c.extend_from_slice(&[0xff; 4]);
        if r.zeros(r.p, 10)
            && r.p.checked_add(26).is_some_and(|at| isver(r, at))
            && r.p.checked_add(30).is_some_and(|at| r.eq(at, &c))
        {
            r.skip(10);
            let mut v = Vec::new();
            for _ in 0..4 {
                v.push(V::from(r.u32()?));
            }
            r.skip(20);
            return Ok(V::map([
                ("chain", V::from(chain)),
                ("comp", V::from(comp)),
                ("id", V::from(cid)),
                ("form", V::from("C")),
                ("kind", V::from(kind)),
                ("v", V::List(v)),
            ]));
        }
        xform(r)?;
        for _ in 0..6 {
            r.u32()?;
        }
        "B"
    };
    if isver(r, r.p) {
        r.skip(4);
    }
    Ok(V::map([
        ("chain", V::from(chain)),
        ("comp", V::from(comp)),
        ("id", V::from(cid)),
        ("form", V::from(form)),
        ("kind", V::from(kind)),
        ("entity", V::from(entity)),
    ]))
}

/// The referenced entity that a component's context chain component holds in place, when the
/// owner's next context component follows: u16 `0` and u16 `0` or `1` before it, or, after an
/// edge, the edge context lead. Such a face, edge or vertex component writes no byte and no entity
/// pointer after its context component.
pub(crate) fn context_entity(r: &Reader<'_>, component: &Ptr) -> Option<Ptr> {
    let V::Ptr(entity) = component.value()?.get("entity") else {
        return None;
    };
    let context_at = |at: usize| {
        r.tagged_class_at(at)
            .is_some_and(|class| &**class == "moContextChainComponent_c")
    };
    let edge_lead = if super::feature::before_named_string(r) {
        crate::layout::edge_context_lead_narrow::LEN
    } else {
        crate::layout::edge_context_lead::LEN
    };
    let follows = (r.zeros(r.p, 2)
        && r.p
            .checked_add(2)
            .is_some_and(|at| r.pu16(at).is_ok_and(|word| word <= 1))
        && r.p.checked_add(4).is_some_and(context_at))
        || (entity.class() == Some("moEdgeRef_c")
            && r.zeros(r.p, edge_lead)
            && r.p.checked_add(edge_lead).is_some_and(context_at));
    (entity.is_obj() && follows).then(|| (**entity).clone())
}

pub(crate) fn chaincomp(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("chain component u16 2"));
    }
    let chain = r.ptr(None)?;
    let id = r.u32()?;
    if r.p.checked_add(76).is_some_and(|end| end <= r.len())
        && r.p.checked_add(40).is_some_and(|at| r.eq(at, &[0xff; 16]))
    {
        let short = CHAIN_COMPONENT_SHORT_TAIL;
        let selection = r.p.checked_add(short + 8);
        if super::feature::ver_or(r, 99999) < 13000
            && ((r
                .p
                .checked_add(short)
                .is_some_and(|at| r.byte(at).is_ok_and(|byte| byte <= 1))
                && r.p
                    .checked_add(short + 1)
                    .is_some_and(|at| super::feature::objat(r, at)))
                || selection
                    .is_some_and(|sel| super::sketch::mate_selection_start(r, sel) == Some(sel)))
        {
            // Eight bytes after the `ff` run, before a component's byte and
            // pointer, or before a feature number, a time stamp and a selection.
            r.skip(short);
        } else {
            r.skip(76);
            if isver(r, r.p) {
                r.skip(4);
            }
        }
    } else if super::feature::ver_or(r, 99999) < 11000
        && r.p
            .checked_add(CHAIN_COMPONENT_OLD_WORDS)
            .is_some_and(|at| r.zeros(at, CHAIN_COMPONENT_OLD_LEAD - CHAIN_COMPONENT_OLD_WORDS))
    {
        // Before 11000: three u32 and zero bytes, forty bytes with no `ff` run.
        r.skip(CHAIN_COMPONENT_OLD_LEAD);
    }
    Ok(V::map([("chain", V::from(chain)), ("id", V::from(id))]))
}

/// The bytes after a chain component's identifier, before `swVersion` 11000.
const CHAIN_COMPONENT_OLD_LEAD: usize = 40;
/// The bytes from a chain component's identifier to the end of its short
/// form: forty bytes, sixteen `ff` bytes and eight bytes.
const CHAIN_COMPONENT_SHORT_TAIL: usize = 64;
const CHAIN_COMPONENT_OLD_WORDS: usize = 12;

pub(crate) fn refchain(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    let at = r.p;
    let list = r.ptr(Some(&["moExtFeatureList_c"]))?;
    if let Some(path) = r.pointed_component_path(at, &list) {
        r.note_component_path(path);
    }
    Ok(V::from(list))
}

pub(crate) fn extfeatlist(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u32()?;
    let (mut fs, mut names) = (Vec::new(), Vec::new());
    for _ in 0..n {
        let at = r.p;
        let feature = r.ptr(Some(&["moExtFeature_c"]))?;
        names.push(r.pointed_external_feature(at, &feature).cloned());
        fs.push(feature);
    }
    r.u32()?;
    let cfg = r.cstring()?;
    if let Some(path) = component_path(&names, &cfg) {
        r.note_component_path(Arc::new(path));
    }
    r.u32()?;
    if r.zeros(r.p, 4)
        && r.p
            .checked_add(4)
            .is_some_and(|at| r.pu16(at).is_ok_and(|w| w != 0))
    {
        r.skip(4);
    }
    Ok(V::map([("features", V::from(fs)), ("cfg", V::from(cfg))]))
}

fn component_path(
    features: &[Option<[Option<String>; 2]>],
    configuration: &str,
) -> Option<ComponentPath> {
    let [assembly, _] = features.first()?.as_ref()?;
    Some(ComponentPath {
        assembly: assembly.clone()?,
        instances: features
            .iter()
            .map(|feature| feature.as_ref()?[1].clone())
            .collect::<Option<_>>()?,
        configuration: (!configuration.trim().is_empty()).then(|| configuration.to_owned()),
    })
}

/// The first `swVersion` whose `moExtFeature_c` always writes its second `CString`.
const SECOND_STRING_VERSION: u32 = 9000;

pub(crate) fn extfeature(r: &mut Reader<'_>) -> Res<V> {
    let value = extfeature_body(r)?;
    if let V::Map(fields) = &value {
        let names = ["path", "inst"].map(|field| match fields.get(field)? {
            V::Ptr(pointer) => r
                .pointed_string(pointer)
                .filter(|text| !text.trim().is_empty()),
            _ => None,
        });
        r.note_external_feature(names);
    }
    Ok(value)
}

fn extfeature_body(r: &mut Reader<'_>) -> Res<V> {
    let path = r.ptr(None)?;
    let title = r.ptr(None)?;
    r.skip(3);
    let ts = r.u32()?;
    r.cstring()?;
    if !(ver_or(r, SECOND_STRING_VERSION) < SECOND_STRING_VERSION && r.eq(r.p, &[0xff; 4])) {
        // Before 9000 i32 `-1` can follow the first `CString`, with no second one.
        r.cstring()?;
    }
    if !r.eq(r.p, &[0xff; 4]) {
        r.cstring()?;
    }
    // A file of some versions writes the i32 `-1` at once, with no byte and
    // `CString` before it; a fourth `CString` can stand in place of the byte and `CString`.
    if r.eq(r.p, &STRING_MARKER) {
        r.cstring()?;
    } else if !r.eq(r.p, &[0xff; 4]) {
        r.u8()?;
        r.cstring()?;
    }
    if r.zeros(r.p, 5) && !r.ffs(r.p, 4) && r.p.checked_add(5).is_some_and(|at| !r.ffs(at, 4)) {
        // A zero byte, u32 `0`, a u32, the instance name, u16 `0` and i32 `-1` end the feature.
        r.skip(5);
        r.u32()?;
        let inst = r.ptr(None)?;
        r.expect_zeros(2, "ext feature instance u16 0")?;
        r.expect_bytes(&[0xff; 4], "ext feature instance -1")?;
        return Ok(V::map([
            ("path", V::from(path)),
            ("title", V::from(title)),
            ("ts", V::from(ts)),
            ("inst", V::from(inst)),
        ]));
    }
    if r.u32()? != 0xffff_ffff {
        return Err(bad("ext feature -1"));
    }
    r.u8()?;
    r.u32()?;
    let inst = r.ptr(None)?;
    if r.ffs(r.p, 4)
        && r.p
            .checked_add(8)
            .is_some_and(|at| r.eq(at, &STRING_MARKER))
    {
        // i32 `-1` with no u16 `0` before it; the list's u32 and configuration name follow.
        let b0 = r.u32()?;
        return Ok(V::map([
            ("path", V::from(path)),
            ("title", V::from(title)),
            ("ts", V::from(ts)),
            ("inst", V::from(inst)),
            ("b0", V::from(b0)),
        ]));
    }
    if r.pu16(r.p)? != 0 {
        return assembly_extfeature(r, path, title, ts, inst);
    }
    r.expect_bytes(&[0, 0], "ext feature u16 0")?;
    let b0 = r.u32()?;
    Ok(V::map([
        ("path", V::from(path)),
        ("title", V::from(title)),
        ("ts", V::from(ts)),
        ("inst", V::from(inst)),
        ("b0", V::from(b0)),
    ]))
}

const ASSEMBLY_EXT_LEAD_ZEROS: usize = 12;
const ASSEMBLY_EXT_TAIL_ZEROS: usize = 12;

/// The rest of an assembly component's `moExtFeature_c` after its instance name: a back-reference
/// to the owning `moReference_c`, i32 `-1` (a pattern instance's item number in a
/// `moReferencePattern_c`), a little-endian u32, two `CString` values, twelve zero bytes, three
/// little-endian u32, twelve zero bytes, i32 `-1` and, in a pattern instance, the item number again.
fn assembly_extfeature(r: &mut Reader<'_>, path: Ptr, title: Ptr, ts: u32, inst: Ptr) -> Res<V> {
    let owner = r.ptr(None)?;
    let item = r.u32()?;
    let word = r.u32()?;
    let first = r.cstring()?;
    let second = r.cstring()?;
    r.expect_zeros(ASSEMBLY_EXT_LEAD_ZEROS, "assembly ext feature zero bytes")?;
    let words = (0..3)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    r.expect_zeros(
        ASSEMBLY_EXT_TAIL_ZEROS,
        "assembly ext feature tail zero bytes",
    )?;
    r.expect_bytes(&[0xff; 4], "assembly ext feature tail -1")?;
    let pattern_item = if item == u32::MAX {
        V::None
    } else {
        V::from(r.u32()?)
    };
    Ok(V::map([
        ("path", V::from(path)),
        ("title", V::from(title)),
        ("ts", V::from(ts)),
        ("inst", V::from(inst)),
        ("owner", V::from(owner)),
        ("item", V::from(item)),
        ("pattern item", pattern_item),
        ("word", V::from(word)),
        ("strings", V::List(vec![V::from(first), V::from(second)])),
        ("words", V::List(words)),
    ]))
}

fn backup_head(r: &mut Reader<'_>) -> Res<Vec<V>> {
    let first = r.ptr(None)?;
    let second = r.ptr(None)?;
    let value = r.f64()?;
    Ok(vec![V::from(first), V::from(second), V::from(value)])
}

pub(crate) fn segmentbackup(r: &mut Reader<'_>) -> Res<V> {
    backup_head(r).map(V::List)
}

/// `moArcBackedUpData_c`: two points, an f64, a u32, a point and an f64 (or a further point).
pub(crate) fn arcbackup(reader: &mut Reader<'_>) -> Res<V> {
    let mut out = backup_head(reader)?;
    out.push(V::from(reader.u32()?));
    out.push(V::from(reader.ptr(None)?));
    out.push(if super::feature::objat(reader, reader.p) {
        // A further point in place of the closing f64.
        V::from(reader.ptr(None)?)
    } else {
        V::from(reader.f64()?)
    });
    Ok(V::List(out))
}

pub(crate) fn ellipsebackup(r: &mut Reader<'_>) -> Res<V> {
    let mut out = backup_head(r)?;
    if r.u32()? != 1 {
        return Err(bad("ellipse backup u32 1"));
    }
    let mut pts = Vec::new();
    for _ in 0..5 {
        pts.push(r.ptr(None)?);
    }
    out.push(V::from(pts));
    Ok(V::List(out))
}

/// `moParabolaBackedUpData_c`: two points, an f64, two points, a u32 and
/// two f64.
pub(crate) fn parabolabackup(r: &mut Reader<'_>) -> Res<V> {
    let mut out = backup_head(r)?;
    out.push(V::from(r.ptr(None)?));
    out.push(V::from(r.ptr(None)?));
    r.u32()?;
    out.push(V::from(r.f64()?));
    out.push(V::from(r.f64()?));
    Ok(V::List(out))
}

pub(crate) const IN_PLACE_HEAD: usize = 24;
const IN_PLACE_GAP: usize = 64;

/// An in-place mate (`moMateInPlace`): zero bytes, then the selected entities
/// (`*Ref_w` objects) up to the next object of another class.
pub(crate) fn in_place_mate(r: &mut Reader<'_>, mut n: V) -> Res<V> {
    let mut selections = Vec::new();
    // Zero bytes, or values of the previous selection and at least eight zero bytes, before
    // each selection.
    while let Some(z) = (0..=IN_PLACE_GAP).find(|&z| {
        (r.zeros(r.p, z)
            || (z >= 8
                && z.checked_sub(8)
                    .and_then(|off| r.p.checked_add(off))
                    .is_some_and(|at| r.zeros(at, 8))))
            && r.p.checked_add(z).is_some_and(|at| objat(r, at))
    }) {
        let q =
            r.p.checked_add(z)
                .ok_or_else(|| bad("in-place mate offset"))?;
        let selection = class_ends_with(r, q, &["Ref_w"]);
        r.skip(z);
        if !selection {
            break;
        }
        selections.push(V::from(r.ptr(None)?));
    }
    n.set("selections", V::List(selections));
    Ok(n)
}

pub(crate) fn assembly_operand(selection: &Ptr, operands: &[V]) -> Option<V> {
    if selection.class() != Some("moPlaneRef_w") {
        return None;
    }
    let value = selection.value()?;
    let frames = value.get("frames").as_list()?;
    if frames.is_empty() || frames.iter().any(V::truthy) {
        return None;
    }
    let geometry = value.get("geometry");
    if operands
        .iter()
        .any(|operand| operand.get("geometry") == geometry)
    {
        return None;
    }
    Some(V::map([
        ("reference", V::from("moPlaneRef_w")),
        ("owner", V::from("assembly")),
        ("kind", V::from("plane")),
        ("geometry", geometry.clone()),
    ]))
}

pub(crate) fn placed_operand(selection: &Ptr) -> Option<V> {
    let kind = match selection.class()? {
        "moPointRef_w" => "point",
        "moLineRef_w" => "line",
        "moPlaneRef_w" => "plane",
        _ => return None,
    };
    let value = selection.value()?;
    let frame = value
        .get("frames")
        .as_list()?
        .iter()
        .rev()
        .find(|frame| frame.truthy())?
        .clone();
    Some(V::map([
        ("reference", V::from(selection.class()?)),
        ("owner", V::from("placement")),
        ("frame", frame),
        ("kind", V::from(kind)),
        ("geometry", value.get("geometry").clone()),
    ]))
}

/// `moMateEntityHelpData_c`: a mate's helper data for one entity: a
/// little-endian u16, two f64 and six zero bytes.
pub(crate) fn mate_entity_help(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    let values = vec![V::from(r.f64()?), V::from(r.f64()?)];
    r.expect_zeros(6, "mate entity help zero bytes")?;
    Ok(V::List(values))
}
