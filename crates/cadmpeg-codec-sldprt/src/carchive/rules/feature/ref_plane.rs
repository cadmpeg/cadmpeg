//! Reference planes: the plane-data classes (`PLNDATA`), a plane by references and its tails,
//! a plane's geometry object and an axis-plane intersection.

use super::component_transform::{
    component_transform_pair, component_transform_pair_end, component_transforms,
    component_transforms_at,
};
use super::{
    bodyhead, end_point_handle_len, f64s, feature, geo_end_found, geo_frame, isblob, isclass,
    isver, list, next_named_object, next_object_tag, next_object_within, objat, oldgeo, ptrs,
    two_handle_at, ver, ver_or, zff_twelve, BLOB_ZLIB_HEADER_AT, LINE_REFERENCE_VALUES, M12345,
    TWO_HANDLE_RUN, ZLIB_HEADER,
};
use crate::carchive::reader::{bad, Reader, Res, V};
use crate::carchive::rules::{contact, sketch};
use crate::layout::plane_geometry_handle_short as short_handle;
/// The tail of a plane by references whose last reference is a `moCompReferenceCurve_c`: four zero bytes, u32 `1` and
/// six zero bytes, before the next object.
const BYREF_CURVE_TAIL: [u8; 14] = [0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0];

/// The first `swVersion` whose plane writes 44 zero bytes before its three
/// f64; lower versions write 40 and their fields stand four bytes earlier
/// (§2.3). The same seam sets the tail of the plane-data object: its kind is
/// followed by four zero bytes below this version, six up to 12000 and twelve
/// from 12000.
const LONG_PLANE_LAYOUT_SINCE: u32 = 7000;

/// The first `swVersion` whose plane writes six zero bytes after the u32 at
/// +136; lower versions write four (§2.3).
const SIX_ZERO_PLANE_SINCE: u32 = 5800;

/// The four zero bytes of a plane of `swVersion` 5800 and above, whose u32 at
/// +136 stands two bytes before the run the version states.
const FOUR_ZERO_TAIL_ASSUMED: &str =
    "a reference plane of swVersion 5800 and above writes four zero bytes after its u32";

/// The run of a plane of `swVersion` 5800 and above that verifies as neither
/// four nor six zero bytes before its plane-data object.
const UNVERIFIED_TAIL_ASSUMED: &str =
    "a reference plane writes a zero run that no object of the stream follows";

/// `CONSTRAINTPLN`.
pub(crate) const CONSTRAINTPLN: &[&str] = &[
    "moConstraintCoincPlaneRefplaneData_c",
    "moConstraintMidPlaneRefplaneData_c",
    "moConstraintCoincLinePerpPlaneRefplaneData_c",
    "moConstraintCoincTwoLinesRefplaneData_c",
    "moConstraintCoincCurveRefplaneData_c",
    "moConstraintCoincLineParallelPlaneRefplaneData_c",
    "moConstraintCoincLineAtAnglePlaneRefplaneData_c",
    "moConstraintCoincTwoPointsPerpPlnRefplaneData_c",
    "moConstraintCoincLinePerpLineRefplaneData_c",
    "moConstraintPerpPlnTanOneCylinderRefplaneData_c",
    "moConstraintPrllPlnTanOneCylinderRefplaneData_c",
    "moConstraintTanCylAtAnglePlaneRefplaneData_c",
    "moConstraintCoincLineTanOneCylinderRefplaneData_c",
    "moConstraintCoincPointPerpTwoPlnsRefplaneData_c",
];

/// `REFPLN`.
pub(crate) const REFPLN: &[&str] = &[
    "moPerLinePtRefPlnData_c",
    "moLinePtRefPlnData_c",
    "moFacePtRefPlnData_c",
    "moRefAtAngleData_c",
    "moRefThreePtsData_c",
];

/// The plane-data classes that are in neither `CONSTRAINTPLN` nor `REFPLN`.
const PLANE_DATA: &[&str] = &[
    "moDefaultRefPlnData_c",
    "moFaceRefPlnData_c",
    "moAbsoluteRefPlnData_c",
    "moFixedRefPlnData_c",
];

/// `PLNDATA`: the object at `at` is of one of the four plane-data classes, of `CONSTRAINTPLN` or
/// of `REFPLN`.
pub(crate) fn plndata_at(reader: &Reader<'_>, at: usize) -> Res<bool> {
    for names in [PLANE_DATA, CONSTRAINTPLN, REFPLN] {
        if isclass(reader, at, names)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `moRefPlane_c`, `moRefAxis_c` (both called with `c` = `moRefPlane_c`).
pub(crate) fn refplane(r: &mut Reader<'_>, c: &str) -> Res<V> {
    let n = feature(r, c)?;
    bodyhead(r, c)?;
    r.expect_zeros(6, "")?;
    r.u32()?;
    let short = ver_or(r, 99999) < LONG_PLANE_LAYOUT_SINCE;
    r.expect_zeros(if short { 40 } else { 44 }, "")?;
    r.f64()?;
    r.f64()?;
    r.f64()?;
    r.u32()?;
    let z = match ver(r) {
        Some(v) if v < SIX_ZERO_PLANE_SINCE => 4,
        Some(v) if v < 13000 => plane_tail(r),
        _ => 10,
    };
    r.expect_zeros(z, "")?;
    Ok(n)
}

/// The zero run after the u32 of a plane of `swVersion` 5800 up to 12999: the
/// six bytes that this band states where an object follows them, the four of
/// the band below where an object follows those, and the six of this band
/// where neither run ends at an object. A run the band does not state is
/// charged as a layout assumption, and so is one that none verifies.
fn plane_tail(r: &mut Reader<'_>) -> usize {
    let at = r.p;
    let six = r.zeros(at, 6) && objat(r, at + 6);
    if six {
        return 6;
    }
    if r.zeros(at, 4) && objat(r, at + 4) {
        r.layout_assumptions.push(FOUR_ZERO_TAIL_ASSUMED.to_owned());
        return 4;
    }
    r.layout_assumptions
        .push(UNVERIFIED_TAIL_ASSUMED.to_owned());
    6
}

/// The plane-data classes (`PLNDATA`).
pub(crate) fn refplndata(r: &mut Reader<'_>) -> Res<V> {
    let mut pt = Vec::new();
    for _ in 0..6 {
        pt.push(V::from(r.f64()?));
    }
    let fl = r.u8()?;
    if fl > 1 {
        return Err(bad("refplndata flag"));
    }
    let m = if fl != 0 {
        let mut m = Vec::new();
        for _ in 0..9 {
            m.push(V::from(r.f64()?));
        }
        V::List(m)
    } else {
        V::None
    };
    for _ in 0..4 {
        r.f64()?;
    }
    r.u8()?;
    let mut bx = Vec::new();
    for _ in 0..4 {
        bx.push(V::from(r.f64()?));
    }
    r.skip(6);
    r.u32()?;
    r.u32()?;
    r.u8()?;
    let last = r.last_class();
    let last = last.as_deref();
    let face = last == Some("moFaceRefPlnData_c");
    let absolute = matches!(last, Some("moAbsoluteRefPlnData_c" | "moFixedRefPlnData_c"));
    let constraint = last.is_some_and(|c| CONSTRAINTPLN.contains(&c));
    let byref = last.is_some_and(|c| REFPLN.contains(&c));
    if last == Some("moPntSurfRefPlnData_c") {
        return point_surface_plane(r, pt, m, bx);
    }
    if !(face || absolute || constraint || byref) {
        for _ in 0..3 {
            r.f64()?;
        }
    }
    let kind = r.u32()?;
    let accepted = kind == 1 || (face && kind == 5) || constraint || (byref && kind < 16);
    if !accepted {
        return Err(bad("refplndata u32 1"));
    }
    r.skip(match ver_or(r, 99999) {
        v if v < LONG_PLANE_LAYOUT_SINCE => 4,
        v if v < 12000 => 6,
        _ => 12,
    });
    if constraint {
        let refs = r.ptr(Some(&["moConstraintRefplaneInterfaceData_c"]))?;
        return Ok(V::map([
            ("pt", V::List(pt)),
            ("M", m),
            ("box", V::List(bx)),
            ("kind", V::from(kind)),
            ("refs", V::from(refs)),
        ]));
    }
    if byref {
        r.st.sk.set_byref(true);
        let mut refs = byref_refs(r);
        while let Ok(count) = refs {
            if let Some(end) = bare_face_end(r)? {
                // A face written without its reference class, in its in-context form: the last
                // reference.
                r.p = end;
                refs = Ok(count + 1);
                break;
            }
            let bare = r.zeros(r.p + 46, PLANE_REF_BARE_ZEROS)
                && objat(r, r.p + 46 + PLANE_REF_BARE_ZEROS + 24);
            if r.eq(r.p, &[0, 0, 1, 0, 0, 0, 0, 0, 0, 0])
                && r.eq(r.p + 26, &M12345)
                && (r.ffs(r.p + 58, 4) || bare)
            {
                // A handle-only reference: a back-reference, the handle block
                // and the point.
                r.skip(10);
                r.ptr(None)?;
                r.expect_zeros(14, "plane reference handle zero bytes")?;
                r.skip(M12345.len());
                r.expect_zeros(4, "plane reference handle u32 0")?;
                r.u32()?;
                if bare {
                    // Twelve zero bytes and no i32 `-1` before the point.
                    r.expect_zeros(PLANE_REF_BARE_ZEROS, "plane reference handle tail")?;
                } else {
                    r.expect_zeros(12, "plane reference handle tail")?;
                    r.skip(4);
                }
                if sketch::box_plane_at(r, r.p)? {
                    // The face's plane in the box form, then zero bytes and u32 `1` before the
                    // next object.
                    sketch::box_plane(r)?;
                    if let Some(z) = (0..=PLANE_REF_BOX_TAIL).find(|&z| {
                        r.zeros(r.p, z) && r.eq(r.p + z, &[1, 0, 0, 0]) && objat(r, r.p + z + 4)
                    }) {
                        r.skip(z + 4);
                    }
                    refs = Ok(count + 1);
                    break;
                }
                f64s(r, 3)?;
                refs = if objat(r, r.p) && super::next_named_object(r, r.p, 1)?.is_none() {
                    byref_refs(r).map(|more| count + 1 + more)
                } else {
                    Ok(count + 1)
                };
                continue;
            }
            if r.zeros(r.p, 4) && super::axis::tail_at(r, r.p + 4) {
                // The axis of a line reference: its values can hold the bytes of a class tag.
                break;
            }
            let gap = if r.zeros(r.p + 24, 4) && objat(r, r.p + 28) {
                4
            } else if objat(r, r.p + 24) {
                // The point, with no u32 `0`, before the next reference.
                0
            } else {
                break;
            };
            if objat(r, r.p) {
                break;
            }
            f64s(r, 3)?;
            r.skip(gap);
            refs = byref_refs(r).map(|more| count + more);
        }
        r.st.sk.set_byref(false);
        let refs = refs?;
        let done = V::map([
            ("pt", V::List(pt)),
            ("M", m),
            ("box", V::List(bx)),
            (
                "refs",
                V::from(u32::try_from(refs).map_err(|_| bad("reference count exceeds u32"))?),
            ),
        ]);
        if super::next_named_object(r, r.p, 1)?.is_some() {
            // The next feature follows the last reference's point at once.
            return Ok(done);
        }
        if let Some(len) = byref_tail_at(r, r.p) {
            r.skip(len);
            return Ok(done);
        }
        if r.eq(r.p, &BYREF_CURVE_TAIL) && objat(r, r.p + BYREF_CURVE_TAIL.len()) {
            r.skip(BYREF_CURVE_TAIL.len());
            return Ok(done);
        }
        let mut done = done;
        if component_transform_pair_end(r, r.p).is_some_and(|end| {
            r.zeros(end, 1) && isver(r, end + 17) && r.zeros(end + 21, PLANE_TRANSFORM_TAIL_ZEROS)
        }) {
            // The component transforms, a zero byte, four u32, the version and twelve zero bytes
            // before the plane's tail.
            let mut transforms = component_transform_pair(r)?;
            r.skip(1);
            let words = (0..4)
                .map(|_| r.u32().map(V::from))
                .collect::<Res<Vec<_>>>()?;
            r.skip(4 + PLANE_TRANSFORM_TAIL_ZEROS);
            transforms.set("words", V::List(words));
            done.set("transforms", transforms);
            let flag_at = r.p + 4 + 8 * PLANE_FRAME_LEAD_VALUES;
            if r.eq(r.p, &[1, 0, 0, 0]) && r.byte(flag_at).is_ok_and(|f| f <= 1) {
                // u32 `1`, the box and the point and normal, the frame and zero bytes before the
                // next object.
                r.skip(4);
                let mut frame = Vec::new();
                for _ in 0..PLANE_FRAME_LEAD_VALUES {
                    frame.push(V::from(r.f64()?));
                }
                let fl = r.u8()?;
                for _ in 0..if fl != 0 { 12 } else { 3 } {
                    frame.push(V::from(r.f64()?));
                }
                if r.f64()? != 1.0 {
                    return Err(bad(format!("plane transform frame scale at +{}", r.p)));
                }
                // Values up to the next object or the stream's end.
                let next = if r.len() - r.p <= PLANE_FRAME_TAIL_REACH {
                    r.len()
                } else {
                    let Some(next) = (r.p..r.p + PLANE_FRAME_TAIL_REACH).find(|&q| objat(r, q))
                    else {
                        return Err(bad(format!("plane transform frame tail at +{}", r.p)));
                    };
                    next
                };
                done.set("tail", V::Bytes(r.slice(r.p, next - r.p).to_vec()));
                r.p = next;
                done.set("frame", list(frame));
                return Ok(done);
            }
        }
        let done = done;
        if r.zeros(r.p, 2) && objat(r, r.p + 2) {
            // A tail of u16 `0` before the next object.
            r.skip(2);
            return Ok(done);
        }
        if r.p == r.len() {
            // The plane is the stream's last object.
            return Ok(done);
        }
        if r.zeros(r.p, 2) && r.eq(r.p + 2, &[1, 0]) && objat(r, r.p + 4) {
            // u16 `0`, u16 `1`, a component and a copy of the face's geometry,
            // up to the next named object.
            let start = r.p;
            r.skip(4);
            let component = r.ptr(None)?;
            let Some(next) = named_object_after_values(r, r.p, PLANE_REF_GEOMETRY_REACH)? else {
                return Err(bad(format!(
                    "plane by references: component tail at {start}"
                )));
            };
            if r.find(&[0xff, 0xff, 0x01, 0x00], r.p, next).is_some() {
                return Err(bad(format!(
                    "plane by references: object in the face geometry at {start}"
                )));
            }
            r.p = next;
            let mut done = done;
            done.set("component", V::from(component));
            return Ok(done);
        }
        if end_pointer_at(r, r.p) {
            // u16 `0` and an object pointer before the next object or the stream's end.
            r.skip(2);
            let mut done = done;
            done.set("end", V::from(r.ptr(None)?));
            return Ok(done);
        }
        let values = 8 * PLANE_REF_TAIL_VALUES;
        let short = 4 + values + PLANE_REF_SHORT_TAIL;
        let tail = if r.zeros(r.p, 4) && objat(r, r.p + 4 + values + PLANE_REF_TAIL) {
            r.skip(4);
            PLANE_REF_TAIL
        } else if r.zeros(r.p, 4) && objat(r, r.p + short) {
            // Four zero bytes, the values and a 9-byte tail.
            r.skip(4);
            PLANE_REF_SHORT_TAIL
        } else if objat(r, r.p + values + PLANE_REF_TAIL) {
            PLANE_REF_TAIL
        } else if let Some(next) = (r.p + 4..r.p + PLANE_REF_VALUES_REACH)
            .find(|&q| objat(r, q))
            .filter(|&q| {
                r.eq(q - 4, &[1, 0, 0, 0])
                    || (r.byte(r.p).is_ok_and(|b| b <= 1)
                        && r.ffs(r.p + 1, 8)
                        && r.slice(r.p + 9, q - r.p - 9).iter().all(|&b| b <= 1))
                    || (r.zeros(r.p, 2) && q >= r.p + 4 && r.zeros(q - 2, 2))
            })
        {
            // Values (a frame) and u32 `1`, a flag byte, eight `ff` bytes and flag words, or u16
            // `0`, values and u16 `0`, before the next object.
            let mut done = done;
            done.set("tail", V::Bytes(r.slice(r.p, next - r.p).to_vec()));
            r.p = next;
            return Ok(done);
        } else {
            return Err(bad(format!("plane by references: tail at {}", r.p)));
        };
        for _ in 0..PLANE_REF_TAIL_VALUES {
            r.f64()?;
        }
        r.skip(tail);
        return Ok(done);
    }
    let reference = if face { V::from(r.ptr(None)?) } else { V::None };
    if face && component_transforms_at(r, r.p) {
        // The in-context face's component transforms and geometry.
        let transforms = component_transforms(r)?;
        return Ok(V::map([
            ("pt", V::List(pt)),
            ("M", m),
            ("box", V::List(bx)),
            ("ref", reference),
            ("transforms", transforms),
        ]));
    }
    let mut zz = 0;
    while zz < 8 && r.byte(r.p + zz)? == 0 {
        zz += 1;
    }
    if face && r.eq(r.p, &[0, 0, 1, 0]) && isclass(r, r.p + 4, &["moContextChainComponent_c"])? {
        r.skip(4);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        if geo_end_found(r, r.p, r.p + 700) {
            geo_frame(r, 700)?;
        } else {
            // The in-context face geometry's fields of varying length (EV-18)
            // end at the next object when no trailer closes them.
            let Some(next) = next_object_tag(r, r.p)? else {
                return Err(bad("face geometry: no trailer"));
            };
            r.p = next;
        }
    } else if face
        && r.eq(r.p + zz, &[1, 0, 0, 0])
        && (zz >= 2 || r.slice(r.p, 48).windows(8).any(|x| x == &M12345[..8]))
    {
        if geo_end_found(r, r.p, r.p + 700) {
            geo_frame(r, 700)?;
        } else {
            oldgeo(r)?;
        }
    }
    Ok(V::map([
        ("pt", V::List(pt)),
        ("M", m),
        ("box", V::List(bx)),
        ("ref", reference),
    ]))
}

/// The most zero bytes between a handle-only plane reference's box-form plane and its u32 `1`.
const PLANE_REF_BOX_TAIL: usize = 32;

/// The references of a plane by references (inside `BYREF`).
/// The lengths of a plane by references' tail before the next object.
const BYREF_TAIL_LENGTHS: [usize; 2] = [12, 11];

/// The largest u32 in that tail.
const BYREF_TAIL_WORD_MAX: u32 = 2;

/// Whether a plane by references ends at `at` with u16 `0` and an object pointer: a null pointer
/// that ends the stream, or the index of an earlier object before the next object. The component
/// form (u16 `0`, u16 `1`, a component) begins with the same bytes and is read before it.
fn end_pointer_at(r: &Reader<'_>, at: usize) -> bool {
    let end = at + 4;
    r.zeros(at, 2)
        && r.pu16(at + 2).is_ok_and(|index| {
            if index == 0 {
                end == r.len()
            } else {
                index != 1 && index < 0x7fff && u32::from(index) < r.counter && objat(r, end)
            }
        })
}

/// The length of a plane by references' tail at `at` when the next object
/// follows it: zero bytes, then two small u32 that are not both `0`.
fn byref_tail_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    BYREF_TAIL_LENGTHS.into_iter().find(|&len| {
        let words = at + len - 8;
        let (Ok(a), Ok(b)) = (r.pu32(words), r.pu32(words + 4)) else {
            return false;
        };
        r.zeros(at, len - 8)
            && a <= BYREF_TAIL_WORD_MAX
            && b <= 1
            && (a, b) != (0, 0)
            && objat(r, at + len)
    })
}

/// The f64 values at the end of a plane by references.
/// How far a plane tail's copy of the face geometry can run.
const PLANE_REF_GEOMETRY_REACH: usize = 2048;

/// The first named object within `reach` bytes of `from`. The values before it can hold the bytes
/// of a known class tag, which no object of the values opens and which this search passes.
fn named_object_after_values(r: &Reader<'_>, from: usize, reach: usize) -> Res<Option<usize>> {
    let limit = from + reach;
    let mut at = from;
    while at < limit {
        let Some(found) = super::next_object_within(r, at, limit - at)? else {
            return Ok(None);
        };
        if super::next_named_object(r, found, 1)?.is_some() {
            return Ok(Some(found));
        }
        at = found + 1;
    }
    Ok(None)
}
const PLANE_REF_TAIL_VALUES: usize = 7;

/// The bytes after those values before the next object.
const PLANE_REF_TAIL: usize = 15;

/// How far a plane by references' value tail can run before the next object.
const PLANE_REF_VALUES_REACH: usize = 160;

/// The bytes after those values in the short form: u32 `0`, a byte and u32 `1`.
const PLANE_REF_SHORT_TAIL: usize = 9;

/// The length of a plane by references' flag tail.
const BYREF_FLAG_TAIL: usize = 14;

/// Whether a plane by references' flag tail stands at `at` before the next object: four zero
/// bytes, u32 `1` and six zero bytes.
pub(super) fn byref_flag_tail_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 4)
        && r.eq(at + 4, &[1, 0, 0, 0])
        && r.zeros(at + 8, BYREF_FLAG_TAIL - 8)
        && objat(r, at + BYREF_FLAG_TAIL)
}

/// The zero bytes between a bare face's context component and its i32 `-1`.
const BARE_FACE_CONTEXT_ZEROS: usize = 12;
/// The f64 of a bare face's plane before its frame: a box, a point and a normal.
const BARE_FACE_PLANE_VALUES: usize = 10;

/// Whether u16 `0`, u16 `1` and a context component stand at `at`.
pub(crate) fn bare_face_context_at(r: &Reader<'_>, at: usize) -> bool {
    r.zeros(at, 2)
        && r.eq(at + 2, &[1, 0])
        && r.tagged_class_at(at + 4)
            .is_some_and(|c| &**c == "moContextChainComponent_c")
}

/// Where a plane's face reference written without its reference class ends: u16 `0`, a
/// `moCompFace_c`, u16 `0`, u16 `1` and a context component, twelve zero bytes and i32 `-1`, the
/// box, point and normal (ten f64), a flag byte, twelve f64 (three when the flag is `0`) and f64
/// `1`. `None`, with the reader where it was, when that form does not stand at the reader.
pub(super) fn bare_face_end(r: &mut Reader<'_>) -> Res<Option<usize>> {
    if !(r.zeros(r.p, 2) && isclass(r, r.p + 2, &["moCompFace_c"])?) {
        return Ok(None);
    }
    let snapshot = r.snapshot();
    r.skip(2);
    r.ptr(None)?;
    if bare_face_context_at(r, r.p) {
        r.skip(4);
        r.ptr(None)?;
        if r.zeros(r.p, BARE_FACE_CONTEXT_ZEROS) && r.ffs(r.p + BARE_FACE_CONTEXT_ZEROS, 4) {
            r.skip(BARE_FACE_CONTEXT_ZEROS + 4);
            f64s(r, BARE_FACE_PLANE_VALUES)?;
            let flag = r.u8()?;
            f64s(r, if flag != 0 { 12 } else { 3 })?;
            if flag <= 1 && r.f64()? == 1.0 {
                let end = r.p;
                return Ok(Some(end));
            }
        }
    }
    r.restore(snapshot);
    Ok(None)
}

fn byref_refs(r: &mut Reader<'_>) -> Res<usize> {
    let mut refs = 1;
    r.ptr(None)?;
    loop {
        if byref_tail_at(r, r.p).is_some() || byref_flag_tail_at(r, r.p) {
            break;
        }
        if r.zeros(r.p, 4) && r.zeros(r.p + 28, 4) && objat(r, r.p + 32) {
            r.skip(4);
            for _ in 0..3 {
                r.f64()?;
            }
            r.skip(4);
        } else if !objat(r, r.p) && r.zeros(r.p + 8, 8) && objat(r, r.p + 16) {
            r.f64()?;
            r.skip(8);
        } else if !objat(r, r.p) && r.zeros(r.p, 4) && objat(r, r.p + 20) {
            r.skip(4);
            r.f64()?;
            r.f64()?;
        } else if !objat(r, r.p) && objat(r, r.p + 16) {
            r.f64()?;
            r.f64()?;
        } else if !objat(r, r.p)
            && r.zeros(r.p + 8 * LINE_REFERENCE_VALUES, 1)
            && objat(r, r.p + 8 * LINE_REFERENCE_VALUES + 1)
        {
            for _ in 0..LINE_REFERENCE_VALUES {
                r.f64()?;
            }
            r.skip(1);
        }
        if let Some(len) = end_point_handle_len(r, r.p)? {
            r.skip(len);
        }
        if !objat(r, r.p) {
            break;
        }
        r.ptr(None)?;
        refs += 1;
    }
    Ok(refs)
}

/// The zero bytes between a handle-only plane reference's version and its
/// point when it writes no i32 `-1`.
const PLANE_REF_BARE_ZEROS: usize = 12;

/// The values after the value and u16 `0` that stand in place of a plane geometry's frame.
const PLANE_GEOM_CURVE_VALUES: usize = 5;

/// `moConstraintRefplaneInterfaceData_c`.
/// `moRefPlaneAngleGeom_c`: the plane geometry, then the angle (an f64) and a zero byte when an
/// object follows them.
/// Whether an angle plane's angle stands at the reader's position: a finite f64 and a byte `0`
/// or `1`, then the next object.
fn angle_at(r: &Reader<'_>) -> bool {
    r.pf64(r.p).is_ok_and(f64::is_finite)
        && r.byte(r.p + 8).is_ok_and(|flag| flag <= 1)
        && objat(r, r.p + 9)
}

pub(crate) fn angleplanegeom(r: &mut Reader<'_>) -> Res<V> {
    let mut n = planegeom(r)?;
    if angle_at(r) {
        let angle = r.f64()?;
        r.skip(1);
        n.set("angle", V::from(angle));
    }
    Ok(n)
}

pub(crate) fn planeiface(r: &mut Reader<'_>) -> Res<V> {
    Ok(V::from(ptrs(r, 3)?))
}

/// The bytes from a plane geometry's handle block to its frame block when
/// no box and frame stand there: eight zero bytes and two f64.
const PLANE_GEOM_FRAMED_LEAD: usize = 24;

/// The most zero bytes before a plane geometry's handle block.
pub(crate) const PLANE_GEOM_LEAD: usize = 64;

/// How far a plane geometry's face geometry can reach after its component transforms.
pub(crate) const PLANE_GEOM_FACE_REACH: usize = 700;

/// The f64 values of a plane geometry's component transform with its flag set: a 3x3 rotation
/// and a translation (three f64, the translation, with the flag clear).
pub(crate) const PLANE_GEOM_TRANSFORM_VALUES: usize = 12;

/// The f64 values before a plane frame's flag byte: a box and a point and normal.
pub(crate) const PLANE_FRAME_LEAD_VALUES: usize = 10;

/// The most bytes after a plane frame before the next object.
const PLANE_FRAME_TAIL_REACH: usize = 64;

/// The zero bytes after the version of a plane reference's transform tail.
pub(crate) const PLANE_TRANSFORM_TAIL_ZEROS: usize = 12;

/// The f64 values of a plane geometry's point form.
const PLANE_GEOM_POINT_VALUES: usize = 3;

/// The most bytes of values before a plane geometry's compressed curve body.
const PLANE_GEOM_BLOB_LEAD: usize = 24;

/// How far the next object can stand after that body.
const PLANE_GEOM_BLOB_TAIL_REACH: usize = 1024;

/// The zero bytes a two-sentinel handle block writes after its version from `swVersion` 9000.
const PLANE_GEOM_VERSION_GAP: usize = 8;

/// Whether the values after a plane geometry's handle block start at `at`: a point, a box-form
/// plane or a compressed curve body.
fn plane_geom_values_at(r: &Reader<'_>, at: usize) -> bool {
    plane_geom_point_at(r, at)
        || sketch::box_plane_at(r, at).unwrap_or(false)
        || (0..=PLANE_GEOM_BLOB_LEAD).any(|z| {
            isblob(r, at + z).unwrap_or(false)
                && r.byte(at + z + BLOB_ZLIB_HEADER_AT)
                    .is_ok_and(|b| b == ZLIB_HEADER)
        })
}

/// Whether a plane geometry's point form stands at `at`: three f64, two non-zero f64, 24 zero
/// bytes and the next object.
pub(crate) fn plane_geom_point_at(r: &Reader<'_>, at: usize) -> bool {
    let point_end = at + 8 * PLANE_GEOM_POINT_VALUES;
    r.pf64(point_end).is_ok_and(|a| a != 0.0)
        && r.zeros(point_end + 16, 24)
        && objat(r, point_end + 40)
}

/// The constraint-plane geometry classes (`planegeom`).
pub(crate) fn planegeom(r: &mut Reader<'_>) -> Res<V> {
    r.st.sk.set_mirror(true);
    let rf = r.ptr(None);
    r.st.sk.set_mirror(false);
    let rf = rf?;
    if !rf.is_null() && objat(r, r.p) {
        // A line reference whose slot ends at once: the next geometry object follows.
        return Ok(V::map([("ref", V::from(rf)), ("v", V::None)]));
    }
    if !rf.is_null() && r.eq(r.p, &[0, 0, 1, 0]) && objat(r, r.p + 4) {
        // The in-context form: a context component and the face's geometry.
        r.skip(4);
        r.ptr(None)?;
        if geo_end_found(r, r.p, r.p + 700) {
            geo_frame(r, 700)?;
        } else {
            let Some(next) = next_object_tag(r, r.p)? else {
                return Err(bad("plane geometry: no trailer"));
            };
            r.p = next;
        }
        return Ok(V::map([("ref", V::from(rf)), ("v", V::None)]));
    }
    let one0 = [1, 0, 0, 0, 0, 0, 0, 0];
    let mut z0 = 0;
    while z0 < PLANE_GEOM_LEAD && r.byte(r.p + z0)? == 0 {
        z0 += 1;
    }
    if !r.eq(r.p + z0, &one0) {
        z0 = 0;
    }
    let from = if isver(r, r.p) { r.p + 4 } else { r.p };
    if rf.is_obj() && component_transforms_at(r, from) {
        // An optional version, then the component transforms.
        r.p = from;
        let mut n = component_transforms(r)?;
        n.set("ref", V::from(rf));
        return Ok(n);
    }
    if rf.is_obj() && r.eq(r.p + z0, &one0) {
        r.skip(z0);
        r.skip(8);
        r.u32()?;
        let mut z = 0;
        while r.byte(r.p + z)? == 0 && z < 32 {
            z += 1;
        }
        r.skip(z);
        if r.pu32(r.p).is_ok_and(|w| w != 0) && r.zeros(r.p + 4, 4) && r.eq(r.p + 8, &M12345) {
            // A u32 and u32 `0` before the three i32 `-12345`.
            r.u32()?;
            r.skip(4);
        }
        let short_shaped = r.eq(r.p, &M12345[..8])
            && !r.eq(r.p, &M12345)
            && r.zeros(r.p + short_handle::ZERO, 4)
            && r.zeros(
                r.p + short_handle::VERSION + 4,
                short_handle::LEN - short_handle::VERSION - 4,
            );
        if two_handle_at(r, r.p) {
            r.skip(TWO_HANDLE_RUN);
            r.u32()?;
            if !sketch::before_handle_gap(r) {
                r.expect_zeros(8, "plane geom 8 zero after the version")?;
            } else if r.zeros(r.p, PLANE_GEOM_VERSION_GAP)
                && plane_geom_values_at(r, r.p + PLANE_GEOM_VERSION_GAP)
                && !plane_geom_values_at(r, r.p)
            {
                // Before 9000 the eight zero bytes stand only where the values follow them.
                r.skip(PLANE_GEOM_VERSION_GAP);
            }
        } else if short_shaped {
            // The shorter handle block: two i32 `-12345`, u32 `0`, the version word and eight zero bytes.
            r.skip(short_handle::LEN);
        } else {
            let mut m = M12345.to_vec();
            m.extend_from_slice(&[0; 4]);
            r.expect_bytes(&m, "plane geom -12345")?;
            r.u32()?;
            if r.zeros(r.p, 12) && !r.ffs(r.p + 12, 4) {
                // Twelve zero bytes and no i32 `-1`.
                r.skip(12);
            } else {
                r.expect_bytes(&zff_twelve(4, 0), "plane geom -1")?;
            }
        }
        let flag_at = r.p + PLANE_GEOM_FRAMED_LEAD + PLANE_GEOM_FRAME_FLAG;
        if plane_geom_point_at(r, r.p) {
            // A point in place of the box, the frame and the scale: read with the values below.
        } else if r.zeros(r.p, 8)
            && r.byte(flag_at)? <= 1
            && objat(r, r.p + PLANE_GEOM_FRAMED_LEAD + PLANE_GEOM_FRAME + 24)
        {
            // No box and frame: four zero bytes before the u32 `0`, the two
            // f64 and the frame block.
            r.skip(4);
        } else if let Some(z) = (0..=PLANE_GEOM_BLOB_LEAD).find(|&z| {
            isblob(r, r.p + z).unwrap_or(false)
                && r.byte(r.p + z + BLOB_ZLIB_HEADER_AT)
                    .is_ok_and(|b| b == ZLIB_HEADER)
        }) {
            // A curve: values, its compressed body and values up to the next object.
            let values = r.slice(r.p, z).to_vec();
            r.skip(z);
            let body = sketch::blob(r)?;
            let Some(next) = next_object_within(r, r.p, PLANE_GEOM_BLOB_TAIL_REACH)? else {
                return Err(bad(format!("plane geom curve tail at +{}", r.p)));
            };
            let tail = r.slice(r.p, next - r.p).to_vec();
            r.p = next;
            return Ok(V::map([
                ("ref", V::from(rf)),
                ("values", V::Bytes(values)),
                ("body", body),
                ("tail", V::Bytes(tail)),
            ]));
        } else {
            f64s(r, 4)?;
            f64s(r, 6)?;
            let curve_end = r.p + 8 + 2 + 8 * PLANE_GEOM_CURVE_VALUES + 1;
            if r.byte(r.p)? > 1
                && r.zeros(r.p + 8, 2)
                && r.byte(curve_end - 1)? <= 1
                && objat(r, curve_end)
            {
                // A value, u16 `0`, five values and a flag byte before the next object, in place
                // of the frame.
                let value = r.f64()?;
                r.skip(2);
                let values = f64s(r, PLANE_GEOM_CURVE_VALUES)?;
                let flag = r.u8()?;
                return Ok(V::map([
                    ("value", V::from(value)),
                    ("values", V::List(values)),
                    ("flag", V::from(flag)),
                ]));
            }
            let fl = r.u8()?;
            if fl > 1 {
                return Err(bad(format!("plane geom flag at +{}", r.p)));
            }
            f64s(r, if fl != 0 { 12 } else { 3 })?;
            if r.f64()? != 1.0 {
                return Err(bad("plane geom scale"));
            }
            r.expect_zeros(21, "plane geom 21 zero")?;
        }
    }
    if !rf.is_null() && plane_geom_point_at(r, r.p) {
        f64s(r, PLANE_GEOM_POINT_VALUES)?;
    }
    let values_follow =
        r.pf64(r.p)? != 0.0 && (r.zeros(r.p + 16, 24) || plane_geom_frame_at(r, r.p + 16)?);
    if !rf.is_null() && !values_follow {
        r.expect_zeros(4, "plane geom u32 0")?;
    }
    let a = r.f64()?;
    let b = r.f64()?;
    let mut frame = Vec::new();
    if plane_geom_frame_at(r, r.p)? {
        frame = f64s(r, 5)?;
        r.u8()?;
        frame.extend(f64s(r, 2)?);
    }
    r.expect_zeros(24, "plane geom 24 zero")?;
    let mut flag = V::None;
    if r.byte(r.p).is_ok_and(|b| b <= 1) && objat(r, r.p + 1) && !objat(r, r.p) {
        flag = V::from(r.u8()?);
    } else if !objat(r, r.p) && r.eq(r.p + 1, &[0xff, 0xff, 0xff]) && objat(r, r.p + 4) {
        r.skip(4);
    }
    Ok(V::map([
        ("ref", V::from(rf)),
        ("v", list(vec![V::from(a), V::from(b)])),
        ("frame", list(frame)),
        ("flag", flag),
    ]))
}

/// Whether a plane geometry's frame block (five f64, a flag byte and two
/// f64) stands at `at`, followed by 24 zero bytes, an optional flag byte
/// `0` or `1` and the next object.
fn plane_geom_frame_at(r: &Reader<'_>, at: usize) -> Res<bool> {
    let end = at + PLANE_GEOM_FRAME + 24;
    Ok(!r.zeros(at, 24)
        && r.byte(at + PLANE_GEOM_FRAME_FLAG)? <= 1
        && r.zeros(at + PLANE_GEOM_FRAME, 24)
        && (objat(r, end) || (r.byte(end).is_ok_and(|b| b <= 1) && objat(r, end + 1))))
}

/// The offset of the flag byte in a plane geometry's frame block of five
/// f64.
const PLANE_GEOM_FRAME_FLAG: usize = 40;

/// The bytes of a plane geometry's frame block: the f64 values, the flag
/// byte and two f64.
const PLANE_GEOM_FRAME: usize = 57;

/// How far a `moRefPlnData_c` body's values run before the next named object.
const PLANE_DATA_VALUES_REACH: usize = 1024;

/// `moRefPlnData_c`: a reference plane's data with no references: values (frames, points and
/// extents) up to the next named object.
pub(crate) fn plndata(r: &mut Reader<'_>) -> Res<V> {
    let named = (r.p..r.p + PLANE_DATA_VALUES_REACH)
        .find(|&q| next_named_object(r, q, 1).is_ok_and(|named| named == Some(q)));
    let unnamed = || {
        // The closing words u32 `1`, i32 `-1` and u32 `0` before an object that has no name.
        let words = r.find(&PLANE_DATA_CLOSE, r.p, r.p + PLANE_DATA_VALUES_REACH)?;
        next_object_within(r, words + PLANE_DATA_CLOSE.len(), PLANE_DATA_TAIL_REACH)
            .ok()
            .flatten()
    };
    let derived_close = || {
        // In a reference to a source part's feature, the closing words end the plane's data.
        r.open
            .iter()
            .any(|(class, _)| &**class == "moDerivedFeatRef_w")
            .then(|| r.find(&PLANE_DATA_CLOSE, r.p, r.p + PLANE_DATA_VALUES_REACH))
            .flatten()
            .map(|words| words + PLANE_DATA_CLOSE.len())
    };
    let Some(next) = named.or_else(unnamed).or_else(derived_close) else {
        return Err(bad(format!("plane data values at +{}", r.p)));
    };
    let values = r.slice(r.p, next - r.p).to_vec();
    r.p = next;
    Ok(V::Bytes(values))
}

/// The words that close a plane data object's values before an object with no name.
const PLANE_DATA_CLOSE: [u8; 12] = [1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

/// How far after those words that object can stand.
const PLANE_DATA_TAIL_REACH: usize = 16;

/// The most zero bytes between a point-and-surface plane's type and its
/// face reference.
const POINT_SURFACE_PLANE_REACH: usize = 64;

/// `moPntSurfRefPlnData_c` after the box: a little-endian u32 type, zero
/// bytes, the `moSingleFaceRef_w` and its selection tail, and the point
/// reference.
fn point_surface_plane(r: &mut Reader<'_>, pt: Vec<V>, m: V, bx: Vec<V>) -> Res<V> {
    let kind = r.u32()?;
    let Some(z) = (0..POINT_SURFACE_PLANE_REACH).find(|&z| objat(r, r.p + z) && r.zeros(r.p, z))
    else {
        return Err(bad("point-and-surface plane face"));
    };
    r.skip(z);
    let face = r.ptr(None)?;
    let selection = contact::face_selection_tail(r)?;
    let point = r.ptr(None)?;
    Ok(V::map([
        ("pt", V::List(pt)),
        ("M", m),
        ("box", V::List(bx)),
        ("kind", V::from(kind)),
        ("face", V::from(face)),
        ("selection", selection),
        ("point", V::from(point)),
    ]))
}

/// The most bytes from a plane reference to its frame, and of zero bytes
/// after the frame.
const PLANE_AXIS_FRAME_REACH: usize = 256;

/// How far before a plane reference's end its frame can start.
const PLANE_AXIS_FRAME_BACK: usize = 16;

/// The most bytes of values between a plane axis's first plane frame and its
/// second plane reference.
const PLANE_AXIS_VALUES_REACH: usize = 64;

/// The bytes of the point after an axis's point reference.
const PLANE_AXIS_POINT_BYTES: usize = 24;

/// `moPlaneInterAxisData_c` (an axis where two planes meet) and `moPlanePtAxisData_c` (an axis
/// through a point, normal to a plane): fourteen f64, then for each plane its reference, its
/// handle block, its box-form frame and zero bytes; a point reference is followed by its point.
pub(crate) fn planeinteraxis(r: &mut Reader<'_>) -> Res<V> {
    let v = f64s(r, 14)?;
    let mut planes = Vec::new();
    loop {
        if planes.len() == 2 {
            break;
        }
        if !objat(r, r.p) {
            let Some(next) = (r.p..r.p + PLANE_AXIS_VALUES_REACH)
                .find(|&at| isclass(r, at, &["moPlaneRef_w"]).unwrap_or(false))
                .filter(|_| !planes.is_empty())
            else {
                break;
            };
            r.p = next;
        }
        let plane = r.ptr(None)?;
        if objat(r, r.p) {
            planes.push(V::from(plane));
            continue;
        }
        if let Some(point_at) = (plane.obj_class() == Some("moPointRef_w"))
            .then(|| sketch::point_after_handle(r))
            .flatten()
        {
            // Words, the point's handle block and zero bytes, then the point (three f64).
            r.p = point_at;
            planes.push(V::List(vec![V::from(plane), list(f64s(r, 3)?)]));
            continue;
        }
        if plane.obj_class() == Some("moPointRef_w") && objat(r, r.p + PLANE_AXIS_POINT_BYTES) {
            // A point reference's point (three f64) before the next object.
            planes.push(V::List(vec![V::from(plane), list(f64s(r, 3)?)]));
            continue;
        }
        if r.eq(r.p, &[0, 0, 1, 0]) && objat(r, r.p + 4) {
            // The in-context form: a context component and the face's geometry.
            r.skip(4);
            r.ptr(None)?;
            if geo_end_found(r, r.p, r.p + 700) {
                geo_frame(r, 700)?;
            } else {
                let Some(next) = next_object_tag(r, r.p)? else {
                    return Err(bad("plane axis geometry: no trailer"));
                };
                r.p = next;
            }
            planes.push(V::from(plane));
            continue;
        }
        let back =
            r.p.checked_sub(PLANE_AXIS_FRAME_BACK)
                .ok_or_else(|| bad("plane axis frame before the stream"))?;
        let Some(at) = (back..r.p + PLANE_AXIS_FRAME_REACH)
            .find(|&at| sketch::box_plane_at(r, at).unwrap_or(false))
        else {
            let mut z = 0;
            while z < PLANE_AXIS_FRAME_REACH && r.zeros(r.p + z, 1) {
                z += 1;
            }
            if z > 0 && !objat(r, r.p + z) && objat(r, r.p + z - 1) {
                // The next object's tag opens with a zero byte.
                z -= 1;
            }
            if !objat(r, r.p + z) {
                return Err(bad(format!("plane axis: no plane frame at +{}", r.p)));
            }
            // The reference held its own frame.
            r.skip(z);
            planes.push(V::from(plane));
            continue;
        };
        if let Some(next) = (r.p..at)
            .find(|&q| isclass(r, q, &["moPlaneRef_w"]).unwrap_or(false))
            .filter(|_| planes.is_empty())
        {
            // The reference held its own frame: the second plane follows.
            r.p = next;
            planes.push(V::from(plane));
            continue;
        }
        while let Some(chain) =
            (r.p..at).find(|&q| isclass(r, q, &["moContextChainComponent_c"]).unwrap_or(false))
        {
            r.p = chain;
            r.ptr(None)?;
        }
        r.p = at;
        planes.push(sketch::box_plane(r)?);
        let mut z = 0;
        while z < PLANE_AXIS_FRAME_REACH && r.zeros(r.p + z, 1) {
            z += 1;
        }
        r.skip(z);
    }
    Ok(V::map([("values", list(v)), ("planes", list(planes))]))
}

#[cfg(test)]
mod tests;
