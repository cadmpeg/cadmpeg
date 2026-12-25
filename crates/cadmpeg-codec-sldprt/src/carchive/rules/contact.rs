//! The contact and face selection rules: delete-face data and its face selection tails, curve
//! contacts and the contact data of sweep wire contacts.

use super::super::reader::{bad, Reader, Res, V};
use super::feature::axis::axistail;
use super::feature::{f64s, isver, objat, ptrs, u32s, M12345};

/// The most faces of a delete-face data.
const DELETE_FACES: u16 = 4096;

/// `moDelFaceData_c`: a u32, a little-endian u16 count and that many faces,
/// each a `moSingleFaceRef_w` and its selection tail.
pub(crate) fn delfacedata(r: &mut Reader<'_>) -> Res<V> {
    let flag = r.u32()?;
    let n = r.u16()?;
    if n > DELETE_FACES {
        return Err(bad("delete-face count"));
    }
    let mut faces = Vec::new();
    for _ in 0..n {
        let face = r.ptr(None)?;
        faces.push(V::List(vec![V::from(face), face_selection_tail(r)?]));
    }
    let mut value = V::map([("flag", V::from(flag)), ("faces", V::List(faces))]);
    let head = r.p + DELETE_FACE_TAIL_HEAD.len();
    let first = head
        + (0..DELETE_FACE_TAIL_WORDS)
            .take_while(|&z| r.zeros(head + z, 1))
            .count();
    // An object after the head's zero bytes belongs to the owner, not to a tail.
    if r.eq(r.p, &DELETE_FACE_TAIL_HEAD) && !objat(r, first) {
        if let Some(k) = (0..=DELETE_FACE_TAIL_WORDS).step_by(2).find(|&k| {
            r.pu16(head + k)
                .is_ok_and(|n| (1..=DELETE_FACE_EDGES).contains(&n))
                && objat(r, head + k + 2)
        }) {
            // u32 `1`, u16 `0`, u32 `1`, words and the count of the edge components that follow.
            r.p = head;
            let words = r.slice(head, k).to_vec();
            r.skip(k);
            let edges = r.u16()?;
            value.set("words", V::Bytes(words));
            value.set("edges", V::from(edges));
        }
    }
    Ok(value)
}

/// The words that open the tail of a delete-face data's face list: u32 `1`, u16 `0` and u32 `1`.
const DELETE_FACE_TAIL_HEAD: [u8; 10] = [1, 0, 0, 0, 0, 0, 1, 0, 0, 0];
/// The most bytes between that head and the edge count.
const DELETE_FACE_TAIL_WORDS: usize = 16;
/// The most edge components after a delete-face data.
const DELETE_FACE_EDGES: u16 = 256;

/// The zero bytes after a face selection's version with two i32 `-12345`.
const FACE_SELECTION_GAP: usize = 8;
/// The zero bytes after a face selection's version with three i32 `-12345`.
const FACE_SELECTION_LONG_GAP: usize = 12;
/// How far a face selection's handle block can reach to its -12345 run, besides the identifiers
/// that its first u32 counts.
const FACE_SELECTION_BLOCK_REACH: usize = 64;
/// The most zero bytes around the identifier after that block's version.
const FACE_SELECTION_BLOCK_ZEROS: usize = 16;
/// The largest u32 that opens a face selection's handle block with no box.
const FACE_SELECTION_WORDS_MAX: u32 = 8;
/// The zero bytes before a face selection's identifier.
const FACE_SELECTION_LEAD: usize = 10;

/// How far the -12345 run of a face selection's tail can stand from the reader's position.
const FACE_SELECTION_RUN_REACH: usize = 40;

/// Whether a face selection's tail of the long form stands at the reader's position: ten zero
/// bytes, no object, and the -12345 run of its handle block within reach.
pub(crate) fn selection_tail_follows(r: &Reader<'_>) -> bool {
    !objat(r, r.p)
        && r.zeros(r.p, FACE_SELECTION_LEAD)
        && r.find(
            &M12345,
            r.p + FACE_SELECTION_LEAD,
            r.p + FACE_SELECTION_RUN_REACH,
        )
        .is_some()
}

/// A face selection's tail after its `moSingleFaceRef_w`: ten zero bytes,
/// the u32 identifier, u32 `0`, i32 `-1` or `0`, u32 `0`, two i32 `-12345`, u32
/// `0`, the version and eight zero bytes (or three i32 `-12345`, u32 `0`, the
/// version and twelve zero bytes), the parameter box of four f64, u32
/// `0` and two u32.
pub(crate) fn face_selection_tail(r: &mut Reader<'_>) -> Res<V> {
    if objat(r, r.p) {
        // The face reference holds its handle block and box: no tail.
        return Ok(V::None);
    }
    if let Some(words) = r
        .pu32(r.p)
        .ok()
        .filter(|n| (1..=FACE_SELECTION_WORDS_MAX).contains(n))
        .and_then(|n| usize::try_from(n).ok())
    {
        let reach = FACE_SELECTION_BLOCK_REACH + 4 * words;
        if let Some(run) = r.find(&M12345, r.p, r.p + reach) {
            // A small u32 (`1`, or a count of the identifiers that follow it), a reference's
            // handle block up to the -12345 run, the version, zero bytes, an identifier and zero
            // bytes up to the next object: no box.
            let words = r.slice(r.p, run - r.p).to_vec();
            r.p = run + M12345.len();
            r.expect_zeros(4, "face selection block u32 0")?;
            let version = r.u32()?;
            let end = (0..=FACE_SELECTION_BLOCK_ZEROS)
                .filter(|&z| r.zeros(r.p, z) && !r.zeros(r.p + z, 4))
                .find_map(|z| {
                    (0..=FACE_SELECTION_BLOCK_ZEROS)
                        .find(|&t| r.zeros(r.p + z + 4, t) && objat(r, r.p + z + 4 + t))
                        .map(|t| (z, t))
                });
            let Some((z, t)) = end else {
                return Err(bad(format!("face selection block at +{}", r.p)));
            };
            r.skip(z);
            let id = r.u32()?;
            r.skip(t);
            return Ok(V::map([
                ("words", V::Bytes(words)),
                ("version", V::from(version)),
                ("id", V::from(id)),
            ]));
        }
    }
    if r.zeros(r.p, 2) && r.eq(r.p + 2, &[1, 0, 0, 0]) && r.zeros(r.p + 6, 4) {
        // u16 `0`, u32 `1` and u32 `0` in place of the ten zero bytes.
        r.skip(FACE_SELECTION_LEAD);
    } else {
        r.expect_zeros(FACE_SELECTION_LEAD, "face selection zero bytes")?;
    }
    let id = r.u32()?;
    r.expect_zeros(4, "face selection u32 0")?;
    if r.zeros(r.p, 4) {
        r.skip(4);
    } else {
        r.expect_bytes(&[0xff; 4], "face selection -1")?;
    }
    r.expect_zeros(4, "face selection u32 0")?;
    let three = r.eq(r.p, &M12345);
    if three {
        r.skip(M12345.len());
    } else {
        r.expect_bytes(&M12345[..8], "face selection -12345")?;
    }
    r.expect_zeros(4, "face selection u32 0")?;
    r.u32()?;
    let gap = if three {
        FACE_SELECTION_LONG_GAP
    } else {
        FACE_SELECTION_GAP
    };
    r.expect_zeros(gap, "face selection version zero bytes")?;
    if three && r.ffs(r.p, 4) && r.pf64(r.p + 4).is_ok_and(f64::is_finite) {
        // An i32 `-1` before the box.
        r.skip(4);
    }
    let range = f64s(r, 4)?;
    r.expect_zeros(4, "face selection range u32 0")?;
    let words = u32s(r, 2)?;
    Ok(V::map([
        ("id", V::from(id)),
        ("range", V::from(range)),
        ("words", V::from(words)),
    ]))
}

/// The zero bytes before and after the version that can open a contact's face selection.
const CONTACT_VERSION_LEAD: usize = 10;
/// The zero bytes after that version.
const CONTACT_VERSION_GAP: usize = 8;
/// The most zero bytes before a contact's f64 `1`.
const CONTACT_SCALE_LEAD: usize = 32;
/// How far a direction contact's values run before the next object.
const CONTACT_DIRECTION_REACH: usize = 128;
/// The most u32 words after a contact's f64 `1`.
const CONTACT_WORDS: usize = 4;
/// The largest magnitude of the tolerance that can stand before a contact's f64 `1`.
const CONTACT_TOLERANCE_MAX: f64 = 1e-3;
/// The bytes of that tolerance and its u32 flag.
const CONTACT_TOLERANCE_LEN: usize = 12;

/// `moContactData_c`: a face reference, an optional version (ten zero bytes, the version and eight
/// zero bytes), the face's selection tail, a u32, an optional tolerance and u32 flag, zero bytes,
/// f64 `1` and up to four u32 before the next object; the next object can follow the u32 at once.
pub(crate) fn contactdata(r: &mut Reader<'_>) -> Res<V> {
    let face = r.ptr(None)?;
    let mut version = V::None;
    if r.zeros(r.p, CONTACT_VERSION_LEAD)
        && isver(r, r.p + CONTACT_VERSION_LEAD)
        && r.zeros(r.p + CONTACT_VERSION_LEAD + 4, CONTACT_VERSION_GAP)
    {
        r.skip(CONTACT_VERSION_LEAD);
        version = V::from(r.u32()?);
        r.skip(CONTACT_VERSION_GAP);
    }
    if face.obj_class() == Some("moDirectionSpec_c") {
        if let Some(end) = (r.p..r.p + CONTACT_DIRECTION_REACH).find(|&q| objat(r, q)) {
            // A direction contact: values up to the next object.
            let values = r.slice(r.p, end - r.p).to_vec();
            r.p = end;
            return Ok(V::map([
                ("face", V::from(face)),
                ("version", version),
                ("values", V::Bytes(values)),
            ]));
        }
    }
    let selection = face_selection_tail(r)?;
    let word = r.u32()?;
    if objat(r, r.p) {
        // The next object follows the word: no f64 `1` and no words.
        return Ok(V::map([
            ("face", V::from(face)),
            ("version", version),
            ("selection", selection),
            ("word", V::from(word)),
        ]));
    }
    let scale_at = |r: &Reader<'_>, at: usize| {
        (0..=CONTACT_SCALE_LEAD).find(|&z| r.zeros(at, z) && r.pf64(at + z).is_ok_and(|v| v == 1.0))
    };
    let mut tolerance = V::None;
    if scale_at(r, r.p).is_none()
        && r.pf64(r.p)
            .is_ok_and(|v| v != 0.0 && v.abs() <= CONTACT_TOLERANCE_MAX)
        && r.pu32(r.p + 8).is_ok_and(|w| w <= 1)
        && scale_at(r, r.p + CONTACT_TOLERANCE_LEN).is_some()
    {
        // A tolerance and a u32 flag before the zero bytes.
        tolerance = V::from(r.f64()?);
        r.u32()?;
    }
    let Some(z) = scale_at(r, r.p) else {
        return Err(bad(format!("contact f64 1 at +{}", r.p)));
    };
    r.skip(z + 8);
    let Some(n) = (0..=CONTACT_WORDS).find(|&n| objat(r, r.p + 4 * n)) else {
        return Err(bad(format!("contact words at +{}", r.p)));
    };
    let words = (0..n)
        .map(|_| r.u32().map(V::from))
        .collect::<Res<Vec<_>>>()?;
    Ok(V::map([
        ("face", V::from(face)),
        ("version", version),
        ("selection", selection),
        ("word", V::from(word)),
        ("tolerance", tolerance),
        ("words", V::List(words)),
    ]))
}

/// The most curves of a curve contact list.
const CURVE_CONTACTS: u16 = 4096;

/// `moCurveContact_c`: a little-endian u16 count and that many
/// `moCurveContactData_c`.
pub(crate) fn curvecontact(r: &mut Reader<'_>) -> Res<V> {
    let n = r.u16()?;
    if n > CURVE_CONTACTS {
        return Err(bad("curve contact count"));
    }
    Ok(V::from(ptrs(r, usize::from(n))?))
}

/// The most zero bytes before a curve contact line's axis tail.
const CURVE_CONTACT_AXIS_LEAD: usize = 128;
/// The most zero bytes before the f64 `1` that can open a curve contact's tail.
const CURVE_CONTACT_SCALE_LEAD: usize = 8;

/// The zero bytes before a curve contact's closing u32.
const CURVE_CONTACT_ZEROS: usize = 8;

/// How far the f64 `1` of a curve contact's value block stands from its start.
const CURVE_CONTACT_BLOCK_SCALE_REACH: usize = 40;
/// How far a curve contact's value block reaches.
const CURVE_CONTACT_BLOCK_REACH: usize = 128;

/// The zero bytes between a curve contact's closing u32 and the f64 `1` of the values after it.
const CURVE_CONTACT_ZEROS_BEFORE_SCALE: usize = 14;

/// Where a curve contact's value block ends: values with f64 `1` in their first
/// [`CURVE_CONTACT_BLOCK_SCALE_REACH`] bytes and no eight `ff` bytes up to the byte after that
/// f64, up to the next object. The position of that f64, then the end.
fn curve_contact_block(r: &Reader<'_>) -> Option<(usize, usize)> {
    let scale = r.find(
        &1.0_f64.to_le_bytes(),
        r.p,
        r.p + CURVE_CONTACT_BLOCK_SCALE_REACH,
    )?;
    if r.ffs(scale + 9, 8) || (r.p..scale + 9).any(|o| r.ffs(o, 8)) {
        return None;
    }
    let end = (scale + 8..r.p + CURVE_CONTACT_BLOCK_REACH).find(|&q| objat(r, q))?;
    Some((scale, end))
}

/// `moCurveContactData_c`: the curve reference, a byte, two i32 `-1`, eight
/// zero bytes and a u32.
pub(crate) fn curvecontactdata(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let curve = r.ptr(None)?;
    let mut axis = V::None;
    if curve.obj_class() == Some("moLineRef_w") {
        let mut z = 0;
        while z < CURVE_CONTACT_AXIS_LEAD && r.zeros(r.p + z, 1) {
            z += 1;
        }
        if r.eq(r.p + z, &[1, 0, 0, 0, 0, 0, 0, 0]) {
            // The line's axis tail: its handle block and seven f64.
            axis = axistail(r)?;
        }
    }
    let mut scale = V::None;
    if let Some(z) = (0..=CURVE_CONTACT_SCALE_LEAD).find(|&z| {
        r.zeros(r.p, z) && r.pf64(r.p + z).is_ok_and(|v| v == 1.0) && r.ffs(r.p + z + 9, 8)
    }) {
        // Zero bytes and f64 `1` after the edge's handle block.
        r.skip(z);
        scale = V::from(r.f64()?);
    }
    if matches!(scale, V::None) {
        if let Some((scale, end)) = curve_contact_block(r) {
            // Values with f64 `1` up to the next object in place of the flag and its tail.
            let body = r.p;
            let block = r.slice(body, end - body).to_vec();
            r.p = end;
            // The contact's closing u32 and 14 zero bytes stand before the f64 `1`.
            let zeros = scale.checked_sub(CURVE_CONTACT_ZEROS_BEFORE_SCALE);
            let zeros = zeros.filter(|&at| r.zeros(at, CURVE_CONTACT_ZEROS_BEFORE_SCALE));
            let word = zeros.and_then(|at| at.checked_sub(size_of::<u32>()));
            let word = match word.filter(|&at| at >= body) {
                Some(at) => Some(r.pu32(at)?),
                None => None,
            };
            r.note_curve_contact(start, word);
            return Ok(V::map([
                ("curve", V::from(curve)),
                ("axis", axis),
                ("block", V::Bytes(block)),
            ]));
        }
    }
    let flag = r.u8()?;
    let short = if !r.ffs(r.p, 8) && objat(r, r.p + 4) {
        Some(0)
    } else if r.zeros(r.p, 1) && !r.ffs(r.p + 1, 8) && objat(r, r.p + 5) {
        Some(1)
    } else {
        None
    };
    if let Some(gap) = short {
        // A u32 and no i32 `-1` pair before the next object, after an optional zero byte.
        r.skip(gap);
        let word = r.u32()?;
        r.note_curve_contact(start, Some(word));
        return Ok(V::map([
            ("curve", V::from(curve)),
            ("axis", axis),
            ("scale", scale),
            ("flag", V::from(flag)),
            ("word", V::from(word)),
        ]));
    }
    r.expect_bytes(&[0xff; 8], "curve contact -1")?;
    r.expect_zeros(CURVE_CONTACT_ZEROS, "curve contact zero bytes")?;
    let word = r.u32()?;
    r.note_curve_contact(start, Some(word));
    Ok(V::map([
        ("curve", V::from(curve)),
        ("axis", axis),
        ("scale", scale),
        ("flag", V::from(flag)),
        ("word", V::from(word)),
    ]))
}

#[cfg(test)]
mod tests;
