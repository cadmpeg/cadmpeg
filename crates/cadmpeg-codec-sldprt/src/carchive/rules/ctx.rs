//! In-context (assembly) references: `moContextChainComponent_c` and the
//! chain it names, and the backed-up sketch geometry records.

use std::sync::Arc;

use super::super::reader::{bad, ComponentPath, Ptr, Reader, Res, V};
use super::feature::{isver, objat, ver_or, FFFEFF};
use crate::layout::context_form_a_tail as form_a_tail;
use crate::layout::context_form_a_tail_middle as form_a_middle;
use crate::layout::context_form_a_tail_short as form_a_short;

/// `xform`: u8 1, u8 0, a flag, 12 or 3 f64, f64 1, u8 0.
pub(crate) fn xform(r: &mut Reader<'_>) -> Res<V> {
    let a = r.u8()?;
    let b = r.u8()?;
    let fl = r.u8()?;
    if (a, b) != (1, 0) || fl > 1 {
        return Err(bad("context transform head"));
    }
    let mut m = Vec::new();
    for _ in 0..if fl != 0 { 12 } else { 3 } {
        m.push(V::from(r.f64()?));
    }
    if r.f64()? != 1.0 {
        return Err(bad("context transform scale"));
    }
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

    /// Whether the lead and an object follow at the read position.
    pub(super) fn reference_follows(r: &Reader<'_>) -> bool {
        ver_or(r, 99999) < WORD_VERSION
            && r.zeros(r.p, lead::ONE)
            && r.eq(r.p + lead::ONE, &lead::ONE_VALUE.to_le_bytes())
            && r.zeros(
                r.p + lead::ZEROS_AFTER_ONE,
                lead::FLAG - lead::ZEROS_AFTER_ONE,
            )
            && r.pu32(r.p + lead::FLAG).is_ok_and(|flag| flag <= 1)
            && r.zeros(r.p + lead::TAIL, lead::LEN - lead::TAIL)
            && objat(r, r.p + lead::LEN)
    }
}

/// A component placement: a flag byte, twelve little-endian f64 (a rotation
/// and a translation) when it is `1` and three (a translation) when it is
/// `0`, f64 `1` and a zero byte.
pub(crate) fn placement(r: &mut Reader<'_>) -> Res<V> {
    let flag = r.u8()?;
    if flag > 1 {
        return Err(bad("placement flag"));
    }
    let mut values = Vec::new();
    for _ in 0..if flag == 1 { 12 } else { 3 } {
        values.push(V::from(r.f64()?));
    }
    if r.f64()? != 1.0 {
        return Err(bad("placement scale"));
    }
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
        && (r.eq(r.p + 8, &[1, 0, 0, 0, 0, 0, 0, 0]) || super::feature::objat(r, r.p + 8))
    {
        return Ok(name);
    }
    if named || version || r.eq(r.p, &FACETED_END) {
        r.expect_bytes(&FACETED_END, "faceted tail")?;
    }
    Ok(name)
}

/// The bytes that end a faceted placement's tail.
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
            for _ in 0..3 * count {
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

/// The most points a faceted record lists.
const FACETED_POINTS: u32 = 4096;

/// The largest word after a mate selection's u32 `1`.
pub(crate) const MATE_SELECTION_KIND_MAX: u32 = 8;

/// The bytes of u16 `0` and two u32 after a selection's compressed body.
const BODY_WORDS_END: usize = 10;
/// The most bytes between a selection's marker and its compressed body.
const SELECTION_BODY_GAP: usize = 40;

/// A selected edge or face that writes a compressed body after its marker:
/// values, the body, eight `ff` bytes, six zero bytes, seven f64, a
/// little-endian u32 flag (`0` or `1`) and the direction (u16 `0`, or u16 `1`
/// and three f64).
fn bodied_selection(
    r: &mut Reader<'_>,
    entry: super::super::reader::Ptr,
    id: u32,
    frames: Vec<V>,
    words: Vec<V>,
    marker: u32,
    gap: usize,
) -> Res<V> {
    let lead = r.slice(r.p, gap).to_vec();
    r.skip(gap);
    super::sketch::blob(r)?;
    if r.zeros(r.p, 2)
        && r.zeros(r.p + BODY_WORDS_END, 16)
        && r.eq(r.p + BODY_WORDS_END + 16, &super::feature::FFFEFF)
    {
        // u16 `0` and two little-endian u32 before the mate's tail.
        r.skip(2);
        let words = vec![V::from(r.u32()?), V::from(r.u32()?)];
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("id", V::from(id)),
            ("frames", V::List(frames)),
            ("words", V::List(words)),
            ("marker", V::from(marker)),
            ("lead", V::Bytes(lead)),
        ]));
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
    Ok(V::map([
        ("entry", V::from(entry)),
        ("id", V::from(id)),
        ("frames", V::List(frames)),
        ("words", V::List(words)),
        ("marker", V::from(marker)),
        ("lead", V::Bytes(lead)),
        ("geometry", V::List(geometry)),
        ("flag", V::from(flag)),
        ("direction", V::List(direction)),
    ]))
}

/// The most bytes of values a selected plane can write after its frame before f64 `1`.
const PLANE_SELECTION_EXTRA: usize = 40;

/// The most zero bytes after a selected temporary axis's geometry.
const TEMP_AXIS_SELECTION_TAIL: usize = 64;

/// The bytes after the two f64 of a selected circle's short range: a zero
/// byte, eight `ff` bytes and six zero bytes.
const SHORT_RANGE_GAP: usize = 15;

/// A mate's selected entity after its entry: the two component frames, the
/// entity kind, the surface geometry and a direction.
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
    let old =
        super::feature::ver_or(r, 99999) < 12000 && isver(r, r.p + 12) && r.zeros(r.p + 16, 8);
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
        let cylinder = |at: usize| r.eq(at + 8 * (4 + 7), &[1, 0]);
        let plane = |at: usize| {
            let flag = at + 8 * (4 + 6);
            r.byte(flag).is_ok_and(|flag| flag <= 1)
                && r.pf64(
                    flag + 1
                        + 8 * if r.byte(flag).is_ok_and(|f| f == 1) {
                            12
                        } else {
                            3
                        },
                )
                .is_ok_and(|scale| scale == 1.0)
        };
        let shifted = |fits: &dyn Fn(usize) -> bool| !fits(r.p) && fits(r.p + 4);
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
    if class == "moLineRef_w" {
        return line_selection(r, entry, id, frames, words, marker);
    }
    if class == "moEndPointRef_w" && r.zeros(r.p + 32, 4) && super::feature::objat(r, r.p + 36) {
        // The point (three f64), an f64 and u32 `0`.
        let mut point = Vec::new();
        for _ in 0..3 {
            point.push(V::from(r.f64()?));
        }
        let parameter = r.f64()?;
        r.skip(4);
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("id", V::from(id)),
            ("frames", V::List(frames)),
            ("words", V::List(words)),
            ("marker", V::from(marker)),
            ("geometry", V::List(point)),
            ("parameter", V::from(parameter)),
        ]));
    }
    if class == "moPointRef_w" {
        let mut point = Vec::new();
        for _ in 0..3 {
            point.push(V::from(r.f64()?));
        }
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("id", V::from(id)),
            ("frames", V::List(frames)),
            ("words", V::List(words)),
            ("marker", V::from(marker)),
            ("geometry", V::List(point)),
        ]));
    }
    if !matches!(class, "moPlaneRef_w" | "moConeRef_w") {
        if let Some(gap) = (0..=SELECTION_BODY_GAP).find(|&k| {
            super::feature::isblob(r, r.p + k).unwrap_or(false)
                && r.eq(r.p + k + 10, &super::feature::BLOB_MARK)
        }) {
            return bodied_selection(r, entry, id, frames, words, marker, gap);
        }
    }
    let mut range = Vec::new();
    let short_range = class == "moCircleRef_w"
        && r.eq(r.p + 16, &[0])
        && r.ffs(r.p + 17, 8)
        && r.zeros(r.p + 25, 6);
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
            if !r.zeros(r.p, z) {
                None
            } else if objat(r, r.p + z) {
                Some(z)
            } else if z >= 16 && r.eq(r.p + z, &tail) {
                Some(z - 16)
            } else {
                None
            }
        }) else {
            return Err(bad("mate temporary axis tail"));
        };
        r.skip(z);
    } else if class == "moPlaneRef_w" {
        let flag = r.u8()?;
        if flag > 1 {
            return Err(bad("mate plane frame flag"));
        }
        for _ in 0..if flag == 1 { 12 } else { 3 } {
            direction.push(V::from(r.f64()?));
        }
        if r.f64()? != 1.0 {
            return Err(bad("mate plane frame scale"));
        }
        r.expect_bytes(&[0], "mate plane u8 0")?;
        for _ in 0..3 {
            r.f64()?;
        }
        // Values ending in f64 `1`, then eight or sixteen zero bytes before the next selection.
        if let Some(k) = (0..=PLANE_SELECTION_EXTRA).find(|&j| {
            r.pf64(r.p + j).is_ok_and(|value| value == 1.0)
                && !r.slice(r.p, j).contains(&0xff)
                && [8, 16]
                    .into_iter()
                    .any(|z| r.zeros(r.p + j + 8, z) && objat(r, r.p + j + 8 + z))
        }) {
            let z = if objat(r, r.p + k + 16) && r.zeros(r.p + k + 8, 8) {
                8
            } else {
                16
            };
            r.skip(k + 8 + z);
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
    Ok(V::map([
        ("entry", V::from(entry)),
        ("id", V::from(id)),
        ("frames", V::List(frames)),
        ("words", V::List(words)),
        ("marker", V::from(marker)),
        ("range", V::List(range)),
        ("geometry", V::List(geometry)),
        ("direction", V::List(direction)),
    ]))
}

/// The rest of a selected line after its marker: a parameter range (two
/// f64), the line (a point and a direction, six f64), and a zero byte, or 21
/// zero bytes, u16 `1`, six zero bytes and a direction (three f64).
fn line_selection(
    r: &mut Reader<'_>,
    entry: super::super::reader::Ptr,
    id: u32,
    frames: Vec<V>,
    words: Vec<V>,
    marker: u32,
) -> Res<V> {
    let mut range = Vec::new();
    for _ in 0..2 {
        range.push(V::from(r.f64()?));
    }
    let mut geometry = Vec::new();
    for _ in 0..6 {
        geometry.push(V::from(r.f64()?));
    }
    if r.eq(r.p, &[0])
        && (super::feature::objat(r, r.p + 1)
            || (r.zeros(r.p + 1, 16) && r.eq(r.p + 17, &[0xff, 0xfe, 0xff]))
            || (r.zeros(r.p + 1, 8)
                && super::feature::isclass(r, r.p + 9, &["moMateAnalysisData_c"])?))
    {
        r.skip(1);
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("id", V::from(id)),
            ("frames", V::List(frames)),
            ("words", V::List(words)),
            ("marker", V::from(marker)),
            ("range", V::List(range)),
            ("geometry", V::List(geometry)),
        ]));
    }
    let block = 8 * LINE_SELECTION_FRAME_VALUES;
    let transform = 2 + 8 * 3;
    if r.zeros(r.p + block, 2)
        && r.pf64(r.p + block + transform).is_ok_and(|v| v == 1.0)
        && r.zeros(r.p + block + transform + 8, 2)
        && r.pf64(r.p + block + 2 * transform + 8)
            .is_ok_and(|v| v == 1.0)
        && r.eq(r.p + block + 2 * transform + 24, &[0, 1, 0, 0, 0])
    {
        // A box and a point and normal, then two transforms (u16 `0`, three f64 and a scale f64 `1`),
        // an f64, a zero byte, u32 `1` and a little-endian u32.
        let frame = (0..LINE_SELECTION_FRAME_VALUES)
            .map(|_| r.f64().map(V::from))
            .collect::<Res<Vec<_>>>()?;
        let mut transforms = Vec::new();
        for _ in 0..2 {
            r.expect_zeros(2, "line selection transform u16 0")?;
            let values = (0..3)
                .map(|_| r.f64().map(V::from))
                .collect::<Res<Vec<_>>>()?;
            r.f64()?;
            transforms.push(V::List(values));
        }
        let tail = r.f64()?;
        r.expect_bytes(&[0, 1, 0, 0, 0], "line selection transform tail")?;
        let word = r.u32()?;
        return Ok(V::map([
            ("entry", V::from(entry)),
            ("id", V::from(id)),
            ("frames", V::List(frames)),
            ("words", V::List(words)),
            ("marker", V::from(marker)),
            ("range", V::List(range)),
            ("geometry", V::List(geometry)),
            ("frame", V::List(frame)),
            ("transforms", V::List(transforms)),
            ("tail", V::from(tail)),
            ("word", V::from(word)),
        ]));
    }
    let flagged = r.zeros(r.p, 1) && r.eq(r.p + 1, &[1]) && r.zeros(r.p + 2, 19);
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
    Ok(V::map([
        ("entry", V::from(entry)),
        ("id", V::from(id)),
        ("frames", V::List(frames)),
        ("words", V::List(words)),
        ("marker", V::from(marker)),
        ("range", V::List(range)),
        ("geometry", V::List(geometry)),
        ("direction", V::List(direction)),
    ]))
}

/// The f64 values of a line selection's box and point and normal before its transforms.
const LINE_SELECTION_FRAME_VALUES: usize = 10;
/// The f64 values a line selection with its flag byte set writes after its direction.
const LINE_SELECTION_FLAGGED_VALUES: usize = 6;

/// The most bytes from a short context block's repeated identifier to the
/// next object.
const CONTEXT_SHORT_REACH: usize = 64;

/// Where form A's sixteen `ff` bytes start after the component identifier.
const CONTEXT_FF_AT: usize = 32;

/// `moContextChainComponent_c`. Forms A and D hold the place of the referenced entity's component,
/// forms B and C the place of the part itself.
pub(crate) fn contextcomp(r: &mut Reader<'_>) -> Res<V> {
    let chain_at = r.p + 2;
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
    if !r.eq(r.p, &[0, 0]) || !r.eq(r.p + 4, &[1, 0, 0, 0]) {
        return Err(bad("context 0 4 1 0"));
    }
    r.skip(2);
    let kind = r.u16()?;
    r.skip(4);
    let _fl = r.u32()?;
    let cid = r.u32()?;
    if r.pu32(r.p)? == cid
        && !r.eq(r.p + CONTEXT_FF_AT, &[0xff; 16])
        && r.zeros(r.p + 4, 8)
        && r.pu32(r.p + 12)? == 1
    {
        let mut z = 16;
        while z < CONTEXT_SHORT_REACH && r.zeros(r.p + z, 1) {
            z += 1;
        }
        if super::feature::objat(r, r.p + z) {
            r.skip(z - 1);
            return Ok(V::map([
                ("chain", V::from(chain)),
                ("comp", V::from(comp)),
                ("id", V::from(cid)),
                ("form", V::from("D")),
                ("kind", V::from(kind)),
            ]));
        }
    }
    let mut entity = Ptr::Null;
    let form = if r.pu32(r.p)? == cid || r.eq(r.p + CONTEXT_FF_AT, &[0xff; 16]) {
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
        if r.zeros(r.p, 10) && isver(r, r.p + 26) && r.eq(r.p + 30, &c) {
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
    let follows =
        (r.zeros(r.p, 2) && r.pu16(r.p + 2).is_ok_and(|word| word <= 1) && context_at(r.p + 4))
            || (entity.class() == Some("moEdgeRef_c")
                && r.zeros(r.p, edge_lead)
                && context_at(r.p + edge_lead));
    (entity.is_obj() && follows).then(|| (**entity).clone())
}

/// `moChainComponent_c`.
pub(crate) fn chaincomp(r: &mut Reader<'_>) -> Res<V> {
    if r.u16()? != 2 {
        return Err(bad("chain component u16 2"));
    }
    let chain = r.ptr(None)?;
    let id = r.u32()?;
    if r.p + 76 <= r.len() && r.eq(r.p + 40, &[0xff; 16]) {
        let short = CHAIN_COMPONENT_SHORT_TAIL;
        let selection = r.p + short + 8;
        if super::feature::ver_or(r, 99999) < 13000
            && ((r.byte(r.p + short).is_ok_and(|byte| byte <= 1)
                && super::feature::objat(r, r.p + short + 1))
                || super::sketch::mate_selection_start(r, selection) == Some(selection))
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
        && r.zeros(
            r.p + CHAIN_COMPONENT_OLD_WORDS,
            CHAIN_COMPONENT_OLD_LEAD - CHAIN_COMPONENT_OLD_WORDS,
        )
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
/// The u32 words that open those bytes.
const CHAIN_COMPONENT_OLD_WORDS: usize = 12;

/// `moReferenceChain_c`.
pub(crate) fn refchain(r: &mut Reader<'_>) -> Res<V> {
    r.u16()?;
    let at = r.p;
    let list = r.ptr(Some(&["moExtFeatureList_c"]))?;
    if let Some(path) = r.pointed_component_path(at, &list) {
        r.note_component_path(path);
    }
    Ok(V::from(list))
}

/// `moExtFeatureList_c`.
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
    if r.zeros(r.p, 4) && r.pu16(r.p + 4)? != 0 {
        r.skip(4);
    }
    Ok(V::map([("features", V::from(fs)), ("cfg", V::from(cfg))]))
}

/// The component path of a list of external features: the document of the first is the assembly,
/// and each names one instance, from the assembly down. None where a name is unread.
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

/// `moExtFeature_c`.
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
    if r.eq(r.p, &FFFEFF) {
        r.cstring()?;
    } else if !r.eq(r.p, &[0xff; 4]) {
        r.u8()?;
        r.cstring()?;
    }
    if r.zeros(r.p, 5) && !r.ffs(r.p, 4) && !r.ffs(r.p + 5, 4) {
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
    if r.ffs(r.p, 4) && r.eq(r.p + 8, &FFFEFF) {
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

/// The zero bytes before an assembly external feature's three words.
const ASSEMBLY_EXT_LEAD_ZEROS: usize = 12;
/// The zero bytes after an assembly external feature's three words.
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

/// `moSegmentBackedUpData_c`: its two end points and an f64.
pub(crate) fn segmentbackup(r: &mut Reader<'_>) -> Res<V> {
    let first = r.ptr(None)?;
    let second = r.ptr(None)?;
    let value = r.f64()?;
    Ok(V::List(vec![
        V::from(first),
        V::from(second),
        V::from(value),
    ]))
}

/// `moArcBackedUpData_c`: two points, an f64, a u32, a point and an f64 (or a further point).
pub(crate) fn arcbackup(reader: &mut Reader<'_>) -> Res<V> {
    let first = reader.ptr(None)?;
    let second = reader.ptr(None)?;
    let x_value = reader.f64()?;
    let found = reader.u32()?;
    let class = reader.ptr(None)?;
    let y_value = if super::feature::objat(reader, reader.p) {
        // A further point in place of the closing f64.
        V::from(reader.ptr(None)?)
    } else {
        V::from(reader.f64()?)
    };
    Ok(V::List(vec![
        V::from(first),
        V::from(second),
        V::from(x_value),
        V::from(found),
        V::from(class),
        y_value,
    ]))
}

/// `moEllipseBackedUpData_c`.
pub(crate) fn ellipsebackup(r: &mut Reader<'_>) -> Res<V> {
    let a = r.ptr(None)?;
    let b = r.ptr(None)?;
    let x = r.f64()?;
    if r.u32()? != 1 {
        return Err(bad("ellipse backup u32 1"));
    }
    let mut pts = Vec::new();
    for _ in 0..5 {
        pts.push(r.ptr(None)?);
    }
    Ok(V::List(vec![
        V::from(a),
        V::from(b),
        V::from(x),
        V::from(pts),
    ]))
}

/// `moParabolaBackedUpData_c`: two points, an f64, two points, a u32 and
/// two f64.
pub(crate) fn parabolabackup(r: &mut Reader<'_>) -> Res<V> {
    let first = r.ptr(None)?;
    let second = r.ptr(None)?;
    let value = r.f64()?;
    let third = r.ptr(None)?;
    let fourth = r.ptr(None)?;
    r.u32()?;
    let start = r.f64()?;
    let end = r.f64()?;
    Ok(V::List(vec![
        V::from(first),
        V::from(second),
        V::from(value),
        V::from(third),
        V::from(fourth),
        V::from(start),
        V::from(end),
    ]))
}

/// `moLineBackedUpData_c`.
pub(crate) fn linebackup(r: &mut Reader<'_>) -> Res<V> {
    let a = r.ptr(None)?;
    let b = r.ptr(None)?;
    let x = r.f64()?;
    Ok(V::List(vec![V::from(a), V::from(b), V::from(x)]))
}

#[cfg(test)]
mod tests;

/// The most zero bytes that open an in-place mate before its selections.
pub(crate) const IN_PLACE_HEAD: usize = 24;
/// The most bytes between an in-place mate's selections.
const IN_PLACE_GAP: usize = 64;

/// An in-place mate (`moMateInPlace`): zero bytes, then the selected entities
/// (`*Ref_w` objects) up to the next object of another class.
pub(crate) fn in_place_mate(r: &mut Reader<'_>, mut n: V) -> Res<V> {
    let mut selections = Vec::new();
    // Zero bytes, or values of the previous selection and at least eight zero bytes, before
    // each selection.
    while let Some(z) = (0..=IN_PLACE_GAP)
        .find(|&z| (r.zeros(r.p, z) || (z >= 8 && r.zeros(r.p + z - 8, 8))) && objat(r, r.p + z))
    {
        let q = r.p + z;
        let selection = if r.pu16(q)? == 0xffff {
            let len = usize::from(r.pu16(q + 4)?);
            r.slice(q + 6, len).ends_with(b"Ref_w")
        } else {
            r.tagged_class_at(q)
                .is_some_and(|class| class.ends_with("Ref_w"))
        };
        r.skip(z);
        if !selection {
            break;
        }
        selections.push(V::from(r.ptr(None)?));
    }
    n.set("selections", V::List(selections));
    Ok(n)
}

/// A selected plane of the assembly itself (a selection with no component
/// frame) that no mated entity of the mate states.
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

/// A selected point, line or plane of a component that the mate states only
/// in its selection list: its geometry and the component's frame.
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
