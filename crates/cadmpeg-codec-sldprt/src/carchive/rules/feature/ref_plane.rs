//! Reference planes: the plane-data classes (`PLNDATA`), a plane by references and its tails,
//! a plane's geometry object and an axis-plane intersection.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::component_transform::{
    component_transform_pair, component_transform_pair_end, component_transforms,
    component_transforms_at,
};
use super::{
    bodyhead, end_point_handle_len, f64s, feature, geo_end_found, geo_frame, isblob, isclass,
    isver, list, next_named_object, next_object_tag, next_object_within, objat, oldgeo, refgeo,
    two_handle_at, ver, ver_or, BLOB_MARK, BLOB_ZLIB_HEADER_AT, LINE_REFERENCE_VALUES, M12345,
    TWO_HANDLE_RUN, ZLIB_HEADER,
};
use crate::carchive::reader::{
    bad, PlaneRelation, Ptr, Reader, Res, WalkedPlane, WalkedPlaneReference, V,
};
use crate::carchive::rules::frame::{frame, frame_end};
use crate::carchive::rules::refs::{handle_only, handle_only_at, handle_run};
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

pub(crate) const REFPLN: &[&str] = &[
    "moPerLinePtRefPlnData_c",
    "moLinePtRefPlnData_c",
    "moFacePtRefPlnData_c",
    "moRefAtAngleData_c",
    "moRefThreePtsData_c",
];

const PLANE_DATA: &[&str] = &[
    "moDefaultRefPlnData_c",
    "moFaceRefPlnData_c",
    "moAbsoluteRefPlnData_c",
    "moFixedRefPlnData_c",
];

/// Whether `class` is that of the data object of a reference plane.
pub(crate) fn is_plane_data(class: &str) -> bool {
    [PLANE_DATA, CONSTRAINTPLN, REFPLN]
        .iter()
        .any(|names| names.contains(&class))
}

pub(crate) fn plndata_at(reader: &Reader<'_>, at: usize) -> Res<bool> {
    for names in [PLANE_DATA, CONSTRAINTPLN, REFPLN] {
        if isclass(reader, at, names)? {
            return Ok(true);
        }
    }
    Ok(false)
}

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
    let six = r.zeros(at, 6) && at.checked_add(6).is_some_and(|next| objat(r, next));
    if six {
        return 6;
    }
    if r.zeros(at, 4) && at.checked_add(4).is_some_and(|next| objat(r, next)) {
        r.layout_assumptions.push(FOUR_ZERO_TAIL_ASSUMED.to_owned());
        return 4;
    }
    r.layout_assumptions
        .push(UNVERIFIED_TAIL_ASSUMED.to_owned());
    6
}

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
        let start = r.p;
        let refs = super::super::with_flag(
            r,
            |st| st.sk.byref(),
            |st, v| st.sk.set_byref(v),
            true,
            |r| {
                let mut refs = byref_refs(r);
                while let Ok(count) = refs {
                    if let Some(end) = bare_face_end(r)? {
                        // A face written without its reference class, in its in-context form: the last
                        // reference.
                        r.p = end;
                        refs = Ok(count.checked_add(1).ok_or_else(|| bad("reference count"))?);
                        break;
                    }
                    let bare =
                        r.p.checked_add(46)
                            .is_some_and(|at| r.zeros(at, PLANE_REF_BARE_ZEROS))
                            && r.p
                                .checked_add(const { 46 + PLANE_REF_BARE_ZEROS + 24 })
                                .is_some_and(|at| objat(r, at));
                    if handle_only_at(r)
                        && (r.p.checked_add(58).is_some_and(|at| r.ffs(at, 4)) || bare)
                    {
                        // The handle block and the point.
                        handle_only(r)?;
                        if sketch::box_plane_at(r, r.p)? {
                            // The face's plane in the box form, then zero bytes and u32 `1` before the
                            // next object.
                            sketch::box_plane(r)?;
                            if let Some(z) = (0..=PLANE_REF_BOX_TAIL).find(|&z| {
                                r.zeros(r.p, z)
                                    && r.p.checked_add(z).is_some_and(|at| {
                                        at.checked_add(4).is_some_and(|end| {
                                            r.eq(at, &[1, 0, 0, 0]) && objat(r, end)
                                        })
                                    })
                            }) {
                                let skip =
                                    z.checked_add(4).ok_or_else(|| bad("plane ref box tail"))?;
                                r.skip(skip);
                            }
                            refs =
                                Ok(count.checked_add(1).ok_or_else(|| bad("reference count"))?);
                            break;
                        }
                        f64s(r, 3)?;
                        let next_count =
                            count.checked_add(1).ok_or_else(|| bad("reference count"))?;
                        refs = if objat(r, r.p) && super::next_named_object(r, r.p, 1)?.is_none() {
                            byref_refs(r).and_then(|more| {
                                next_count
                                    .checked_add(more)
                                    .ok_or_else(|| bad("reference count"))
                            })
                        } else {
                            Ok(next_count)
                        };
                        continue;
                    }
                    if r.zeros(r.p, 4)
                        && r.p
                            .checked_add(4)
                            .is_some_and(|at| super::axis::tail_at(r, at))
                    {
                        // The axis of a line reference: its values can hold the bytes of a class tag.
                        break;
                    }
                    let gap = if r.p.checked_add(24).is_some_and(|at| r.zeros(at, 4))
                        && r.p.checked_add(28).is_some_and(|at| objat(r, at))
                    {
                        4
                    } else if r.p.checked_add(24).is_some_and(|at| objat(r, at)) {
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
                    refs = byref_refs(r).and_then(|more| {
                        count
                            .checked_add(more)
                            .ok_or_else(|| bad("reference count"))
                    });
                }
                refs
            },
        )?;
        if last == Some("moRefAtAngleData_c") {
            note_angled_plane(r, start);
        }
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
            return Ok(done);
        }
        if let Some(len) = byref_tail_at(r, r.p) {
            r.skip(len);
            return Ok(done);
        }
        if let Some(body_end) = byref_curve_body_end(r, r.p) {
            // The compressed body of the curve that the last reference names.
            r.skip(1);
            sketch::blob(r)?;
            if r.p != body_end {
                return Err(bad(format!("plane by references: curve body at {}", r.p)));
            }
            r.skip(BYREF_CURVE_BODY_TAIL.len());
            return Ok(done);
        }
        if r.eq(r.p, &BYREF_CURVE_TAIL)
            && r.p
                .checked_add(BYREF_CURVE_TAIL.len())
                .is_some_and(|at| objat(r, at))
        {
            r.skip(BYREF_CURVE_TAIL.len());
            return Ok(done);
        }
        let mut done = done;
        if component_transform_pair_end(r, r.p).is_some_and(|end| {
            r.zeros(end, 1)
                && end.checked_add(17).is_some_and(|at| isver(r, at))
                && end
                    .checked_add(21)
                    .is_some_and(|at| r.zeros(at, PLANE_TRANSFORM_TAIL_ZEROS))
        }) {
            // The component transforms, a zero byte, four u32, the version and twelve zero bytes
            // before the plane's tail.
            const TRANSFORM_TAIL_SKIP: usize = 4 + PLANE_TRANSFORM_TAIL_ZEROS;
            const FRAME_FLAG_OFF: usize = 4 + 8 * PLANE_FRAME_LEAD_VALUES;
            let mut transforms = component_transform_pair(r)?;
            r.skip(1);
            let words = (0..4)
                .map(|_| r.u32().map(V::from))
                .collect::<Res<Vec<_>>>()?;
            r.skip(TRANSFORM_TAIL_SKIP);
            transforms.set("words", V::List(words));
            done.set("transforms", transforms);
            if r.eq(r.p, &[1, 0, 0, 0])
                && r.p
                    .checked_add(FRAME_FLAG_OFF)
                    .is_some_and(|at| r.byte(at).is_ok_and(|f| f <= 1))
            {
                // u32 `1`, the box and the point and normal, the frame and zero bytes before the
                // next object.
                r.skip(4);
                let mut values = f64s(r, PLANE_FRAME_LEAD_VALUES)?;
                values.extend(frame(r, "plane transform frame")?);
                let next =
                    if r.len()
                        .checked_sub(r.p)
                        .is_some_and(|rem| rem <= PLANE_FRAME_TAIL_REACH)
                    {
                        r.len()
                    } else {
                        let reach = r.p.checked_add(PLANE_FRAME_TAIL_REACH).ok_or_else(|| {
                            bad(format!("plane transform frame tail at +{}", r.p))
                        })?;
                        let Some(next) = (r.p..reach).find(|&q| objat(r, q)) else {
                            return Err(bad(format!("plane transform frame tail at +{}", r.p)));
                        };
                        next
                    };
                let tail_len = next
                    .checked_sub(r.p)
                    .ok_or_else(|| bad(format!("plane transform frame tail at +{}", r.p)))?;
                done.set("tail", V::Bytes(r.slice(r.p, tail_len).to_vec()));
                r.jump(next)?;
                done.set("frame", list(values));
                return Ok(done);
            }
        }
        let done = done;
        if r.zeros(r.p, 2) && r.p.checked_add(2).is_some_and(|at| objat(r, at)) {
            // A tail of u16 `0` before the next object.
            r.skip(2);
            return Ok(done);
        }
        if r.p == r.len() {
            return Ok(done);
        }
        if r.zeros(r.p, 2)
            && r.p.checked_add(2).is_some_and(|at| r.eq(at, &[1, 0]))
            && r.p.checked_add(4).is_some_and(|at| objat(r, at))
        {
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
            r.jump(next)?;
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
        let tail = if r.zeros(r.p, 4)
            && r.p
                .checked_add(const { 4 + 8 * PLANE_REF_TAIL_VALUES + PLANE_REF_TAIL })
                .is_some_and(|at| objat(r, at))
        {
            r.skip(4);
            PLANE_REF_TAIL
        } else if r.zeros(r.p, 4)
            && r.p
                .checked_add(const { 4 + 8 * PLANE_REF_TAIL_VALUES + PLANE_REF_SHORT_TAIL })
                .is_some_and(|at| objat(r, at))
        {
            // Four zero bytes, the values and a 9-byte tail.
            r.skip(4);
            PLANE_REF_SHORT_TAIL
        } else if r
            .p
            .checked_add(const { 8 * PLANE_REF_TAIL_VALUES + PLANE_REF_TAIL })
            .is_some_and(|at| objat(r, at))
        {
            PLANE_REF_TAIL
        } else if let (Some(from), Some(reach)) =
            (r.p.checked_add(4), r.p.checked_add(PLANE_REF_VALUES_REACH))
        {
            if let Some(next) = (from..reach).find(|&q| objat(r, q)).filter(|&q| {
                q.checked_sub(4).is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
                    || (r.byte(r.p).is_ok_and(|b| b <= 1)
                        && r.p.checked_add(1).is_some_and(|at| r.ffs(at, 8))
                        && r.p.checked_add(9).is_some_and(|start| {
                            q.checked_sub(start)
                                .is_some_and(|len| r.slice(start, len).iter().all(|&b| b <= 1))
                        }))
                    || (r.zeros(r.p, 2)
                        && q >= from
                        && q.checked_sub(2).is_some_and(|at| r.zeros(at, 2)))
            }) {
                // Values (a frame) and u32 `1`, a flag byte, eight `ff` bytes and flag words, or u16
                // `0`, values and u16 `0`, before the next object.
                let mut done = done;
                let tail_len = next
                    .checked_sub(r.p)
                    .ok_or_else(|| bad(format!("plane by references: tail at {}", r.p)))?;
                done.set("tail", V::Bytes(r.slice(r.p, tail_len).to_vec()));
                r.jump(next)?;
                return Ok(done);
            }
            return Err(bad(format!("plane by references: tail at {}", r.p)));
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
    let zz = r.zero_run(r.p, 8);
    if face
        && r.eq(r.p, &[0, 0, 1, 0])
        && match r.p.checked_add(4) {
            Some(at) => isclass(r, at, &["moContextChainComponent_c"])?,
            None => false,
        }
    {
        r.skip(4);
        r.ptr(Some(&["moContextChainComponent_c"]))?;
        let geo_limit =
            r.p.checked_add(700)
                .ok_or_else(|| bad("face geometry: reach overflow"))?;
        if geo_end_found(r, r.p, geo_limit) {
            geo_frame(r, 700)?;
        } else {
            // The in-context face geometry's fields of varying length (EV-18)
            // end at the next object when no trailer closes them.
            let Some(next) = next_object_tag(r, r.p)? else {
                return Err(bad("face geometry: no trailer"));
            };
            r.jump(next)?;
        }
    } else if face
        && r.p
            .checked_add(zz)
            .is_some_and(|at| r.eq(at, &[1, 0, 0, 0]))
        && (zz >= 2 || r.slice(r.p, 48).windows(8).any(|x| x == &M12345[..8]))
    {
        let geo_limit =
            r.p.checked_add(700)
                .ok_or_else(|| bad("face geometry: reach overflow"))?;
        if geo_end_found(r, r.p, geo_limit) {
            geo_frame(r, 700)?;
        } else {
            oldgeo(r);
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

const BYREF_TAIL_LENGTHS: [usize; 2] = [12, 11];

const BYREF_TAIL_WORD_MAX: u32 = 2;

/// Whether a plane by references ends at `at` with u16 `0` and an object pointer: a null pointer
/// that ends the stream, or the index of an earlier object before the next object. The component
/// form (u16 `0`, u16 `1`, a component) begins with the same bytes and is read before it.
fn end_pointer_at(r: &Reader<'_>, at: usize) -> bool {
    let Some(index_at) = at.checked_add(2) else {
        return false;
    };
    let Some(end) = at.checked_add(4) else {
        return false;
    };
    r.zeros(at, 2)
        && if r.zeros(index_at, 2) {
            end == r.len()
        } else {
            r.back_ref_at(index_at)
                .is_some_and(|index| index != 1 && index < r.counter)
                && objat(r, r.tag_end(index_at))
        }
}

/// The length of a plane by references' tail at `at` when the next object
/// follows it: zero bytes, then two small u32 that are not both `0`.
fn byref_tail_at(r: &Reader<'_>, at: usize) -> Option<usize> {
    BYREF_TAIL_LENGTHS.into_iter().find(|&len| {
        let Some(zero_len) = len.checked_sub(8) else {
            return false;
        };
        let Some(words) = at.checked_add(zero_len) else {
            return false;
        };
        let Some(word_b) = words.checked_add(4) else {
            return false;
        };
        let Some(end) = at.checked_add(len) else {
            return false;
        };
        let (Ok(a), Ok(b)) = (r.pu32(words), r.pu32(word_b)) else {
            return false;
        };
        r.zeros(at, zero_len)
            && a <= BYREF_TAIL_WORD_MAX
            && b <= 1
            && (a, b) != (0, 0)
            && objat(r, end)
    })
}

/// The bytes after the compressed body of a plane's curve reference: eight `ff` bytes, six zero
/// bytes, u32 `1` and ten zero bytes.
const BYREF_CURVE_BODY_TAIL: [u8; 28] = [
    0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0,
];

/// Where the compressed body ends that a plane by references holds at `at` after the parameter
/// range of its curve: a byte `1` and the body, then [`BYREF_CURVE_BODY_TAIL`] and the next object.
fn byref_curve_body_end(r: &Reader<'_>, at: usize) -> Option<usize> {
    const LENGTH_AT: usize = 6;
    const MARK_AT: usize = LENGTH_AT + 4;
    let body = at.checked_add(1)?;
    let mark = body.checked_add(MARK_AT)?;
    if !(r.eq(at, &[1]) && isblob(r, body).unwrap_or(false) && r.eq(mark, &BLOB_MARK)) {
        return None;
    }
    let length = usize::try_from(r.pu32(body.checked_add(LENGTH_AT)?).ok()?).ok()?;
    let end = mark.checked_add(length)?;
    let next = end.checked_add(BYREF_CURVE_BODY_TAIL.len())?;
    (r.eq(end, &BYREF_CURVE_BODY_TAIL) && objat(r, next)).then_some(end)
}

const PLANE_REF_GEOMETRY_REACH: usize = 2048;

fn named_object_after_values(r: &Reader<'_>, from: usize, reach: usize) -> Res<Option<usize>> {
    let limit = from
        .checked_add(reach)
        .ok_or_else(|| bad("plane by references: reach overflow"))?;
    let mut at = from;
    while at < limit {
        let Some(rem) = limit.checked_sub(at) else {
            break;
        };
        let Some(found) = super::next_object_within(r, at, rem)? else {
            return Ok(None);
        };
        if super::next_named_object(r, found, 1)?.is_some() {
            return Ok(Some(found));
        }
        at = found
            .checked_add(1)
            .ok_or_else(|| bad("plane by references: offset overflow"))?;
    }
    Ok(None)
}
const PLANE_REF_TAIL_VALUES: usize = 7;

const PLANE_REF_TAIL: usize = 15;

const PLANE_REF_VALUES_REACH: usize = 160;

/// The bytes after those values in the short form: u32 `0`, a byte and u32 `1`.
const PLANE_REF_SHORT_TAIL: usize = 9;

const BYREF_FLAG_TAIL: usize = 14;
const BYREF_FLAG_TAIL_ZEROS: usize = BYREF_FLAG_TAIL - 8;

/// Whether a plane by references' flag tail stands at `at` before the next object: four zero
/// bytes, u32 `1` and six zero bytes.
pub(super) fn byref_flag_tail_at(r: &Reader<'_>, at: usize) -> bool {
    let (Some(word_at), Some(zeros_at), Some(end)) = (
        at.checked_add(4),
        at.checked_add(8),
        at.checked_add(BYREF_FLAG_TAIL),
    ) else {
        return false;
    };
    r.zeros(at, 4)
        && r.eq(word_at, &[1, 0, 0, 0])
        && r.zeros(zeros_at, BYREF_FLAG_TAIL_ZEROS)
        && objat(r, end)
}

/// The zero bytes between a bare face's context component and its i32 `-1`.
const BARE_FACE_CONTEXT_ZEROS: usize = 12;
const BARE_FACE_PLANE_VALUES: usize = 10;

/// Whether u16 `0`, u16 `0` or `1` (when `allow_zero_flag`, else `1`) and a context component
/// stand at `at`.
pub(crate) fn context_component_at(r: &Reader<'_>, at: usize, allow_zero_flag: bool) -> bool {
    let (Some(word_at), Some(class_at)) = (at.checked_add(2), at.checked_add(4)) else {
        return false;
    };
    r.zeros(at, 2)
        && r.pu16(word_at).is_ok_and(|word| {
            if allow_zero_flag {
                word <= 1
            } else {
                word == 1
            }
        })
        && r.tagged_class_at(class_at)
            .is_some_and(|c| &**c == "moContextChainComponent_c")
}

/// Where a plane's face reference written without its reference class ends: u16 `0`, a
/// `moCompFace_c`, u16 `0`, u16 `1` and a context component, twelve zero bytes and i32 `-1`, the
/// box, point and normal (ten f64), a flag byte, twelve f64 (three when the flag is `0`) and f64
/// `1`. `None`, with the reader where it was, when that form does not stand at the reader.
pub(super) fn bare_face_end(r: &mut Reader<'_>) -> Res<Option<usize>> {
    if !(r.zeros(r.p, 2)
        && match r.p.checked_add(2) {
            Some(at) => isclass(r, at, &["moCompFace_c"])?,
            None => false,
        })
    {
        return Ok(None);
    }
    r.form(|r| {
        r.skip(2);
        r.ptr(None)?;
        if context_component_at(r, r.p, false) {
            r.skip(4);
            r.ptr(None)?;
            if r.zeros(r.p, BARE_FACE_CONTEXT_ZEROS)
                && r.p
                    .checked_add(BARE_FACE_CONTEXT_ZEROS)
                    .is_some_and(|at| r.ffs(at, 4))
            {
                const CONTEXT_SKIP: usize = BARE_FACE_CONTEXT_ZEROS + 4;
                r.skip(CONTEXT_SKIP);
                f64s(r, BARE_FACE_PLANE_VALUES)?;
                if let Some(end) = frame_end(r, r.p) {
                    r.p = end;
                    return Ok(Some(end));
                }
            }
        }
        Ok(None)
    })
}

fn byref_refs(r: &mut Reader<'_>) -> Res<usize> {
    const LINE_REF_BYTES: usize = 8 * LINE_REFERENCE_VALUES;
    const LINE_REF_NEXT: usize = LINE_REF_BYTES + 1;
    let mut refs = 1_usize;
    r.ptr(None)?;
    loop {
        if byref_tail_at(r, r.p).is_some() || byref_flag_tail_at(r, r.p) {
            break;
        }
        if r.zeros(r.p, 4)
            && r.p.checked_add(28).is_some_and(|at| r.zeros(at, 4))
            && r.p.checked_add(32).is_some_and(|at| objat(r, at))
        {
            r.skip(4);
            for _ in 0..3 {
                r.f64()?;
            }
            r.skip(4);
        } else if !objat(r, r.p)
            && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 8))
            && r.p.checked_add(16).is_some_and(|at| objat(r, at))
        {
            r.f64()?;
            r.skip(8);
        } else if !objat(r, r.p)
            && r.zeros(r.p, 4)
            && r.p.checked_add(20).is_some_and(|at| objat(r, at))
        {
            r.skip(4);
            r.f64()?;
            r.f64()?;
        } else if !objat(r, r.p) && r.p.checked_add(16).is_some_and(|at| objat(r, at)) {
            r.f64()?;
            r.f64()?;
        } else if !objat(r, r.p)
            && r.p
                .checked_add(LINE_REF_BYTES)
                .is_some_and(|at| r.zeros(at, 1))
            && r.p
                .checked_add(LINE_REF_NEXT)
                .is_some_and(|at| objat(r, at))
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
        let reference = r.ptr(None)?;
        refs = refs.checked_add(1).ok_or_else(|| bad("reference count"))?;
        if reference.obj_class() == Some("moCompRefPlane_c")
            && super::next_named_object(r, r.p, 1)?.is_some()
        {
            // The plane component read its zero bytes and u32 `1` up to the next feature.
            break;
        }
    }
    Ok(refs)
}

/// The zero bytes between a handle-only plane reference's version and its
/// point when it writes no i32 `-1`.
const PLANE_REF_BARE_ZEROS: usize = 12;

/// The values after the value and u16 `0` that stand in place of a plane geometry's frame.
const PLANE_GEOM_CURVE_VALUES: usize = 5;

/// Whether an angle plane's angle stands at the reader's position: a finite f64 and a byte `0`
/// or `1`, then the next object.
fn angle_at(r: &Reader<'_>) -> bool {
    r.pf64(r.p).is_ok_and(f64::is_finite)
        && r.p
            .checked_add(8)
            .is_some_and(|at| r.byte(at).is_ok_and(|flag| flag <= 1))
        && r.p.checked_add(9).is_some_and(|at| objat(r, at))
}

/// `moRefPlaneAngleGeom_c`: the plane geometry, then the angle (an f64) and a zero byte when an
/// object follows them.
pub(crate) fn angleplanegeom(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let mut n = planegeom(r)?;
    if angle_at(r) {
        let angle = r.f64()?;
        r.skip(1);
        n.set("angle", V::from(angle));
    } else if n.get(GEOMETRY_IN_REFERENCE).truthy() {
        // The object of the reference, read just before, holds the plane geometry and the angle.
        if let Some(angle) = angle_in(r, start..r.p) {
            n.set("angle", V::from(angle));
        }
    }
    Ok(n)
}

/// The angle at the end of the object in `span`: the two values and the 24 zero bytes that end a
/// plane geometry stand before it in the object.
pub(crate) fn angle_in(r: &Reader<'_>, span: std::ops::Range<usize>) -> Option<f64> {
    const GEOM_CLOSE_ZEROS: usize = PLANE_GEOM_CLOSE - 16;
    let at = span.end.checked_sub(ANGLE_LEN)?;
    let close = at.checked_sub(PLANE_GEOM_CLOSE)?;
    if close < span.start {
        return None;
    }
    let second = close.checked_add(8)?;
    let ends = [close, second].map(|at| r.pf64(at));
    let geometry = ends
        .into_iter()
        .all(|value| value.is_ok_and(|value| value.is_finite() && value != 0.0))
        && r.zeros(close.checked_add(16)?, GEOM_CLOSE_ZEROS);
    let angle = r.pf64(at).ok().filter(|angle| angle.is_finite())?;
    (geometry && r.byte(at.checked_add(8)?).ok()? <= 1).then_some(angle)
}

/// Whether the object of a plane geometry's reference, written in place, ends the geometry.
const GEOMETRY_IN_REFERENCE: &str = "inline";

/// The bytes of an angle and the byte after it.
const ANGLE_LEN: usize = 9;

/// The two f64 and the 24 zero bytes at the end of a plane geometry.
const PLANE_GEOM_CLOSE: usize = 40;

/// `moConstraintRefplaneInterfaceData_c`.
///
/// The references of the plane whose object is the last one before this object.
pub(crate) fn planeiface(r: &mut Reader<'_>) -> Res<V> {
    let start = r.p;
    let mut slots = Vec::new();
    let mut references = Vec::new();
    for _ in 0..3 {
        let at = r.p;
        let slot = r.ptr(None)?;
        if let Some(reference) = plane_reference(r, at, &slot) {
            references.push(reference);
        }
        slots.push(V::from(slot));
    }
    push_plane(r, start, references);
    Ok(V::List(slots))
}

/// Keep `references` for the last plane whose object stands before `start`.
fn push_plane(r: &mut Reader<'_>, start: usize, references: Vec<WalkedPlaneReference>) {
    let mut planes = r.trace.iter().rev().filter(|object| object.at < start);
    let plane = planes.find(|object| &*object.class == "moRefPlane_c");
    let named = plane.and_then(|plane| Some((plane.at, r.names.get(&plane.at)?.clone())));
    if let Some((at, name)) = named {
        let number = r.feature_numbers.get(&at).copied();
        r.plane_references.push(WalkedPlane {
            name,
            number,
            references,
        });
    }
}

/// Keep the two references of a plane at an angle (`moRefAtAngleData_c`), which stand from `start`
/// on: the plane or face that the angle is from, and the line in the plane.
pub(crate) fn note_angled_plane(r: &mut Reader<'_>, start: usize) {
    let entities = r.entities_in(start..r.p);
    // The walk can read further objects as references of the plane.
    let [Some(from), line, ..] = &entities[..] else {
        return;
    };
    let reads = r.entity_reads.iter();
    let mut reads = reads.filter(|(end, _)| *end > start);
    let second = reads.nth(1).map_or(start, |(end, _)| *end);
    let mut lines = r.lines.iter();
    let held = lines
        .find(|held| (start..second).contains(&held.at))
        .copied();
    if line.is_none() && held.is_none() {
        return;
    }
    let references = vec![
        WalkedPlaneReference {
            relation: Some(PlaneRelation::DimensionAngle),
            entity: Some(from.clone()),
            line: None,
        },
        WalkedPlaneReference {
            relation: Some(PlaneRelation::Coincident),
            entity: line.clone(),
            line: held.filter(|_| line.is_none()),
        },
    ];
    push_plane(r, start, references);
}

/// The reference that the geometry object `slot`, read from `at` on, holds. `None` for a null slot
/// and for an object with a null reference.
fn plane_reference(r: &Reader<'_>, at: usize, slot: &Ptr) -> Option<WalkedPlaneReference> {
    let class = slot.obj_class()?;
    let value = slot.value()?;
    if matches!(value.get("ref"), V::Ptr(reference) if reference.is_null()) {
        return None;
    }
    let relation = match class {
        "moRefPlaneCoincidentGeom_c" => Some(PlaneRelation::Coincident),
        "moRefPlaneParallelGeom_c" => Some(PlaneRelation::Parallel),
        "moRefPlanePerpendicularGeom_c" => Some(PlaneRelation::Perpendicular),
        "moRefPlaneTangentGeom_c" => Some(PlaneRelation::Tangent),
        "moRefPlaneMidPlaneGeom_c" => Some(PlaneRelation::Midway),
        _ => match value.get("angle") {
            V::F(angle) => Some(PlaneRelation::Angle(*angle)),
            _ => None,
        },
    };
    Some(WalkedPlaneReference {
        relation,
        entity: r.entity_in(at..r.p),
        line: None,
    })
}

/// The bytes from a plane geometry's handle block to its frame block when
/// no box and frame stand there: eight zero bytes and two f64.
const PLANE_GEOM_FRAMED_LEAD: usize = 24;

pub(crate) const PLANE_GEOM_LEAD: usize = 64;

pub(crate) const PLANE_GEOM_FACE_REACH: usize = 700;

pub(crate) const PLANE_FRAME_LEAD_VALUES: usize = 10;

const PLANE_FRAME_TAIL_REACH: usize = 64;

pub(crate) const PLANE_TRANSFORM_TAIL_ZEROS: usize = 12;

const PLANE_GEOM_POINT_VALUES: usize = 3;

const PLANE_GEOM_BLOB_LEAD: usize = 24;

const PLANE_GEOM_BLOB_TAIL_REACH: usize = 1024;

/// The zero bytes a two-sentinel handle block writes after its version from `swVersion` 9000.
const PLANE_GEOM_VERSION_GAP: usize = 8;

fn plane_geom_blob_offset(r: &Reader<'_>, at: usize) -> Option<usize> {
    (0..=PLANE_GEOM_BLOB_LEAD).find(|&z| {
        let Some(blob_at) = at.checked_add(z) else {
            return false;
        };
        let Some(hdr_at) = blob_at.checked_add(BLOB_ZLIB_HEADER_AT) else {
            return false;
        };
        isblob(r, blob_at).unwrap_or(false) && r.byte(hdr_at).is_ok_and(|b| b == ZLIB_HEADER)
    })
}

fn plane_geom_values_at(r: &Reader<'_>, at: usize) -> bool {
    plane_geom_point_at(r, at)
        || sketch::box_plane_at(r, at).unwrap_or(false)
        || plane_geom_blob_offset(r, at).is_some()
}

fn skip_context_geo_frame(
    r: &mut Reader<'_>,
    reach: usize,
    overflow_msg: &str,
    missing_msg: &str,
) -> Res<()> {
    let geo_limit = r.p.checked_add(reach).ok_or_else(|| bad(overflow_msg))?;
    if geo_end_found(r, r.p, geo_limit) {
        geo_frame(r, reach)?;
    } else {
        let Some(next) = next_object_tag(r, r.p)? else {
            return Err(bad(missing_msg));
        };
        r.jump(next)?;
    }
    Ok(())
}

/// Whether a plane geometry's point form stands at `at`: three f64, two non-zero f64, 24 zero
/// bytes and the next object.
pub(crate) fn plane_geom_point_at(r: &Reader<'_>, at: usize) -> bool {
    const POINT_BYTES: usize = 8 * PLANE_GEOM_POINT_VALUES;
    let Some(point_end) = at.checked_add(POINT_BYTES) else {
        return false;
    };
    let Some(zeros_at) = point_end.checked_add(16) else {
        return false;
    };
    let Some(obj_at) = point_end.checked_add(40) else {
        return false;
    };
    r.pf64(point_end).is_ok_and(|a| a != 0.0) && r.zeros(zeros_at, 24) && objat(r, obj_at)
}

pub(crate) fn planegeom(r: &mut Reader<'_>) -> Res<V> {
    let rf = super::super::with_flag(
        r,
        |st| st.sk.mirror(),
        |st, v| st.sk.set_mirror(v),
        true,
        |r| r.ptr(None),
    )?;
    if !rf.is_null() && objat(r, r.p) {
        let inline = V::from(rf.is_obj());
        return Ok(V::map([
            ("ref", V::from(rf)),
            ("v", V::None),
            (GEOMETRY_IN_REFERENCE, inline),
        ]));
    }
    if !rf.is_null()
        && r.eq(r.p, &[0, 0, 1, 0])
        && r.p.checked_add(4).is_some_and(|at| objat(r, at))
    {
        // The in-context form: a context component and the face's geometry.
        r.skip(4);
        r.ptr(None)?;
        skip_context_geo_frame(
            r,
            700,
            "plane geometry: reach overflow",
            "plane geometry: no trailer",
        )?;
        return Ok(V::map([("ref", V::from(rf)), ("v", V::None)]));
    }
    let one0 = [1, 0, 0, 0, 0, 0, 0, 0];
    let mut z0 = r.zero_run(r.p, PLANE_GEOM_LEAD);
    if r.p.checked_add(z0).is_none_or(|at| !r.eq(at, &one0)) {
        z0 = 0;
    }
    let from = if isver(r, r.p) {
        r.p.checked_add(4)
            .ok_or_else(|| bad("plane geometry: offset overflow"))?
    } else {
        r.p
    };
    if rf.is_obj() && component_transforms_at(r, from) {
        // An optional version, then the component transforms.
        r.p = from;
        let mut n = component_transforms(r)?;
        n.set("ref", V::from(rf));
        return Ok(n);
    }
    if rf.is_obj() && r.p.checked_add(z0).is_some_and(|at| r.eq(at, &one0)) {
        const SHORT_TAIL_LEN: usize = short_handle::LEN - short_handle::VERSION - 4;
        const SHORT_TAIL_OFF: usize = short_handle::VERSION + 4;
        const FRAMED_FLAG_OFF: usize = PLANE_GEOM_FRAMED_LEAD + PLANE_GEOM_FRAME_FLAG;
        const FRAMED_OBJ_OFF: usize = PLANE_GEOM_FRAMED_LEAD + PLANE_GEOM_FRAME + 24;
        const CURVE_LEN: usize = 8 + 2 + 8 * PLANE_GEOM_CURVE_VALUES + 1;
        r.skip(z0);
        r.skip(8);
        r.u32()?;
        let z = r.zero_run(r.p, 32);
        r.skip(z);
        if r.pu32(r.p).is_ok_and(|w| w != 0)
            && r.p.checked_add(4).is_some_and(|at| r.zeros(at, 4))
            && r.p.checked_add(8).is_some_and(|at| r.eq(at, &M12345))
        {
            // A u32 and u32 `0` before the three i32 `-12345`.
            r.u32()?;
            r.skip(4);
        }
        let short_shaped = r.eq(r.p, &M12345[..8])
            && !r.eq(r.p, &M12345)
            && r.p
                .checked_add(short_handle::ZERO)
                .is_some_and(|at| r.zeros(at, 4))
            && r.p
                .checked_add(SHORT_TAIL_OFF)
                .is_some_and(|at| r.zeros(at, SHORT_TAIL_LEN));
        if two_handle_at(r, r.p) {
            r.skip(TWO_HANDLE_RUN);
            r.u32()?;
            if !sketch::before_handle_gap(r) {
                r.expect_zeros(8, "plane geom 8 zero after the version")?;
            } else if r.zeros(r.p, PLANE_GEOM_VERSION_GAP)
                && r.p
                    .checked_add(PLANE_GEOM_VERSION_GAP)
                    .is_some_and(|at| plane_geom_values_at(r, at))
                && !plane_geom_values_at(r, r.p)
            {
                // Before 9000 the eight zero bytes stand only where the values follow them.
                r.skip(PLANE_GEOM_VERSION_GAP);
            }
        } else if short_shaped {
            // The shorter handle block: two i32 `-12345`, u32 `0`, the version word and eight zero bytes.
            r.skip(short_handle::LEN);
        } else {
            handle_run(r)?;
        }
        let flag_at = r.p.checked_add(FRAMED_FLAG_OFF);
        let framed_obj_at = r.p.checked_add(FRAMED_OBJ_OFF);
        if plane_geom_point_at(r, r.p) {
        } else if r.zeros(r.p, 8)
            && flag_at.is_some_and(|at| r.byte(at).is_ok_and(|b| b <= 1))
            && framed_obj_at.is_some_and(|at| objat(r, at))
        {
            // No box and frame: four zero bytes before the u32 `0`, the two
            // f64 and the frame block.
            r.skip(4);
        } else if let Some(z) = plane_geom_blob_offset(r, r.p) {
            // A curve: values, its compressed body and values up to the next object.
            let values = r.slice(r.p, z).to_vec();
            r.skip(z);
            let body = sketch::blob(r)?;
            let Some(next) = next_object_within(r, r.p, PLANE_GEOM_BLOB_TAIL_REACH)? else {
                return Err(bad(format!("plane geom curve tail at +{}", r.p)));
            };
            let tail_len = next
                .checked_sub(r.p)
                .ok_or_else(|| bad(format!("plane geom curve tail at +{}", r.p)))?;
            let tail = r.slice(r.p, tail_len).to_vec();
            r.jump(next)?;
            return Ok(V::map([
                ("ref", V::from(rf)),
                ("values", V::Bytes(values)),
                ("body", body),
                ("tail", V::Bytes(tail)),
            ]));
        } else {
            f64s(r, 4)?;
            f64s(r, 6)?;
            let curve_end =
                r.p.checked_add(CURVE_LEN)
                    .ok_or_else(|| bad("plane geom curve end overflow"))?;
            let curve_flag_at = curve_end
                .checked_sub(1)
                .ok_or_else(|| bad("plane geom curve end overflow"))?;
            if r.byte(r.p)? > 1
                && r.p.checked_add(8).is_some_and(|at| r.zeros(at, 2))
                && r.byte(curve_flag_at)? <= 1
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
            frame(r, "plane geom")?;
            r.expect_zeros(21, "plane geom 21 zero")?;
        }
    }
    if !rf.is_null() && plane_geom_point_at(r, r.p) {
        f64s(r, PLANE_GEOM_POINT_VALUES)?;
    }
    let values_follow = r.pf64(r.p)? != 0.0
        && match r.p.checked_add(16) {
            Some(at) => r.zeros(at, 24) || plane_geom_frame_at(r, at)?,
            None => false,
        };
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
    if r.byte(r.p).is_ok_and(|b| b <= 1)
        && r.p.checked_add(1).is_some_and(|at| objat(r, at))
        && !objat(r, r.p)
    {
        flag = V::from(r.u8()?);
    } else if !objat(r, r.p)
        && r.p
            .checked_add(1)
            .is_some_and(|at| r.eq(at, &[0xff, 0xff, 0xff]))
        && r.p.checked_add(4).is_some_and(|at| objat(r, at))
    {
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
    const END_OFF: usize = PLANE_GEOM_FRAME + 24;
    let Some(end) = at.checked_add(END_OFF) else {
        return Ok(false);
    };
    let Some(flag_at) = at.checked_add(PLANE_GEOM_FRAME_FLAG) else {
        return Ok(false);
    };
    let Some(zeros_at) = at.checked_add(PLANE_GEOM_FRAME) else {
        return Ok(false);
    };
    Ok(!r.zeros(at, 24)
        && r.byte(flag_at)? <= 1
        && r.zeros(zeros_at, 24)
        && (objat(r, end)
            || (r.byte(end).is_ok_and(|b| b <= 1)
                && end.checked_add(1).is_some_and(|next| objat(r, next)))))
}

/// The offset of the flag byte in a plane geometry's frame block of five
/// f64.
const PLANE_GEOM_FRAME_FLAG: usize = 40;

/// The bytes of a plane geometry's frame block: the f64 values, the flag
/// byte and two f64.
const PLANE_GEOM_FRAME: usize = 57;

const PLANE_DATA_VALUES_REACH: usize = 1024;

pub(crate) fn plndata(r: &mut Reader<'_>) -> Res<V> {
    let reach =
        r.p.checked_add(PLANE_DATA_VALUES_REACH)
            .ok_or_else(|| bad(format!("plane data values at +{}", r.p)))?;
    let named =
        (r.p..reach).find(|&q| next_named_object(r, q, 1).is_ok_and(|named| named == Some(q)));
    let unnamed = || {
        // The closing words u32 `1`, i32 `-1` and u32 `0` before an object that has no name.
        let words = r.find(&PLANE_DATA_CLOSE, r.p, reach)?;
        let tail_start = words.checked_add(PLANE_DATA_CLOSE.len())?;
        next_object_within(r, tail_start, PLANE_DATA_TAIL_REACH)
            .ok()
            .flatten()
    };
    let derived_close = || {
        // In a reference to a source part's feature, the closing words end the plane's data.
        r.open
            .iter()
            .any(|(class, _)| &**class == "moDerivedFeatRef_w")
            .then(|| r.find(&PLANE_DATA_CLOSE, r.p, reach))
            .flatten()
            .and_then(|words| words.checked_add(PLANE_DATA_CLOSE.len()))
    };
    let Some(next) = named.or_else(unnamed).or_else(derived_close) else {
        return Err(bad(format!("plane data values at +{}", r.p)));
    };
    let len = next
        .checked_sub(r.p)
        .ok_or_else(|| bad(format!("plane data values at +{}", r.p)))?;
    let values = r.slice(r.p, len).to_vec();
    r.jump(next)?;
    Ok(V::Bytes(values))
}

const PLANE_DATA_CLOSE: [u8; 12] = [1, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

const PLANE_DATA_TAIL_REACH: usize = 16;

const POINT_SURFACE_PLANE_REACH: usize = 64;

const CYLINDER_REFERENCE: &str = "moCylinderRef_w";

/// `moPntSurfRefPlnData_c` after the box: a little-endian u32 type, zero
/// bytes, the face reference, and the point reference. The handle block and the
/// geometry follow a `moCylinderRef_w`, and a selection tail follows another
/// face reference.
fn point_surface_plane(r: &mut Reader<'_>, pt: Vec<V>, m: V, bx: Vec<V>) -> Res<V> {
    let kind = r.u32()?;
    let Some(z) = (0..POINT_SURFACE_PLANE_REACH)
        .find(|&z| r.p.checked_add(z).is_some_and(|at| objat(r, at)) && r.zeros(r.p, z))
    else {
        return Err(bad("point-and-surface plane face"));
    };
    r.skip(z);
    let face = r.ptr(None)?;
    let cylinder = face.obj_class() == Some(CYLINDER_REFERENCE)
        && r.attempt(|r| {
            refgeo(r, CYLINDER_REFERENCE)?;
            if objat(r, r.p) {
                Ok(())
            } else {
                Err(bad("point-and-surface plane point"))
            }
        })?
        .is_ok();
    let selection = if cylinder {
        V::None
    } else {
        contact::face_selection_tail(r)?
    };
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

const PLANE_AXIS_FRAME_REACH: usize = 256;

const PLANE_AXIS_FRAME_BACK: usize = 16;

const PLANE_AXIS_VALUES_REACH: usize = 64;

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
            let reach =
                r.p.checked_add(PLANE_AXIS_VALUES_REACH)
                    .ok_or_else(|| bad("plane axis values reach overflow"))?;
            let Some(next) = (r.p..reach)
                .find(|&at| isclass(r, at, &["moPlaneRef_w"]).unwrap_or(false))
                .filter(|_| !planes.is_empty())
            else {
                break;
            };
            r.jump(next)?;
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
        if plane.obj_class() == Some("moPointRef_w")
            && r.p
                .checked_add(PLANE_AXIS_POINT_BYTES)
                .is_some_and(|at| objat(r, at))
        {
            // A point reference's point (three f64) before the next object.
            planes.push(V::List(vec![V::from(plane), list(f64s(r, 3)?)]));
            continue;
        }
        if r.eq(r.p, &[0, 0, 1, 0]) && r.p.checked_add(4).is_some_and(|at| objat(r, at)) {
            // The in-context form: a context component and the face's geometry.
            r.skip(4);
            r.ptr(None)?;
            skip_context_geo_frame(
                r,
                700,
                "plane axis geometry: reach overflow",
                "plane axis geometry: no trailer",
            )?;
            planes.push(V::from(plane));
            continue;
        }
        let back =
            r.p.checked_sub(PLANE_AXIS_FRAME_BACK)
                .ok_or_else(|| bad("plane axis frame before the stream"))?;
        let reach =
            r.p.checked_add(PLANE_AXIS_FRAME_REACH)
                .ok_or_else(|| bad("plane axis frame reach overflow"))?;
        let Some(at) = (back..reach).find(|&at| sketch::box_plane_at(r, at).unwrap_or(false))
        else {
            let mut z = r.zero_run(r.p, PLANE_AXIS_FRAME_REACH);
            if let Some(prev) = z.checked_sub(1) {
                if r.p.checked_add(z).is_none_or(|at| !objat(r, at))
                    && r.p.checked_add(prev).is_some_and(|at| objat(r, at))
                {
                    // The next object's tag opens with a zero byte.
                    z = prev;
                }
            }
            if r.p.checked_add(z).is_none_or(|at| !objat(r, at)) {
                return Err(bad(format!("plane axis: no plane frame at +{}", r.p)));
            }
            r.skip(z);
            planes.push(V::from(plane));
            continue;
        };
        if let Some(next) = (r.p..at)
            .find(|&q| isclass(r, q, &["moPlaneRef_w"]).unwrap_or(false))
            .filter(|_| planes.is_empty())
        {
            r.jump(next)?;
            planes.push(V::from(plane));
            continue;
        }
        while let Some(chain) =
            (r.p..at).find(|&q| isclass(r, q, &["moContextChainComponent_c"]).unwrap_or(false))
        {
            r.jump(chain)?;
            r.ptr(None)?;
        }
        r.p = at;
        planes.push(sketch::box_plane(r)?);
        let z = r.zero_run(r.p, PLANE_AXIS_FRAME_REACH);
        r.skip(z);
    }
    Ok(V::map([("values", list(v)), ("planes", list(planes))]))
}

#[cfg(test)]
mod tests {
    use super::{byref_refs, point_surface_plane, refplndata, BLOB_MARK};
    use crate::carchive::reader::{Stop, Trace, V};
    use crate::test_support::carchive::{read_with_classes, reader_over};
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;
    use std::io::Write;

    /// A plane by references with one null reference, then `tail` and the next object. Returns the
    /// bytes left at the end of the plane, or the stop.
    fn plane_with_tail(tail: &[u8]) -> Result<usize, Stop> {
        let mut bytes = vec![0; 6 * 8 + 1 + 4 * 8 + 1 + 4 * 8 + 6 + 4 + 4 + 1];
        push_fields(&mut bytes, "u32:1 00*12 00 00");
        bytes.extend(tail);
        push_fields(&mut bytes, "01 80 11*8");
        let classes = HashMap::from([(1, "moLineRef_w".into())]);
        read_with_classes(&bytes, classes, 9, Some(17_000), |reader| {
            reader.trace.push(Trace {
                class: "moPerLinePtRefPlnData_c".into(),
                body: 0,
                at: 0,
            });
            refplndata(reader).map(|_| bytes.len() - reader.p)
        })
    }

    #[test]
    fn a_plane_by_references_reads_the_body_of_its_curve() {
        let body = |tail: &str| {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(b"x").unwrap();
            let compressed = encoder.finish().unwrap();
            let length = u32::try_from(compressed.len()).unwrap();
            let mut bytes = vec![1, 0];
            bytes.extend((length + 29).to_le_bytes());
            bytes.push(0);
            bytes.extend((length + 24).to_le_bytes());
            bytes.extend(BLOB_MARK);
            push_fields(&mut bytes, "00*12 u32:1");
            bytes.extend(length.to_le_bytes());
            bytes.extend(compressed);
            push_fields(&mut bytes, tail);
            bytes
        };
        assert_eq!(plane_with_tail(&body("ff*8 00*6 u32:1 00*10")), Ok(10));
        // The tail with no body.
        let mut plain = Vec::new();
        push_fields(&mut plain, "00*4 u32:1 00*6");
        assert_eq!(plane_with_tail(&plain), Ok(10));
        // Another word after the body.
        assert!(matches!(
            plane_with_tail(&body("ff*8 00*6 u32:2 00*10")),
            Err(Stop::Bad(_))
        ));
    }

    #[test]
    fn a_plane_of_a_point_and_a_cylinder_reads_the_geometry_of_the_cylinder() {
        let block =
            "00*2 01 00*7 u32:9 00*12 i32:-12345 i32:-12345 i32:-12345 00*4 u32:14000 00*12";
        let cylinder =
            "f64:-0.04 f64:0.05 f64:1 f64:-1 f64:0 f64:0 f64:0.05 f64:0 f64:0 f64:-1 f64:0.06 00*2";
        let selection = "f64:-0.04 f64:0.05 f64:1 f64:-1 00*4 u32:0 u32:0";
        for (class, geometry) in [
            ("moCylinderRef_w", cylinder),
            ("moCylinderRef_w", selection),
            ("moSingleFaceRef_w", selection),
        ] {
            let mut bytes = Vec::new();
            for text in ["u32:4 00*6 01 80 00*2", block, geometry] {
                push_fields(&mut bytes, text);
            }
            let point = bytes.len();
            push_fields(&mut bytes, "02 80 00*2 11*8");
            let classes = HashMap::from([(1, class.into()), (2, "moPointRef_w".into())]);
            read_with_classes(&bytes, classes, 9, Some(14_000), |reader| {
                let plane = point_surface_plane(reader, Vec::new(), V::None, Vec::new());
                assert!(plane.is_ok(), "{class} {geometry}");
                assert_eq!(
                    reader.positions.iter().map(|(_, at)| *at).max(),
                    Some(point),
                    "{class}"
                );
            });
        }
    }

    /// A plane component stands without a reference class, and reads the bytes up to the next
    /// feature itself.
    #[test]
    fn a_feature_after_a_plane_component_is_not_a_reference() {
        let plane = "03 80 01 80 02 00 00 00 00*39 ff*4 u32:7 05 00";
        let feature = "02 80 04 80 ff fe ff 01 61 00";
        for planes in [1_usize, 2] {
            let mut bytes = vec![0, 0];
            for _ in 0..planes {
                push_fields(&mut bytes, plane);
            }
            let end = bytes.len();
            push_fields(&mut bytes, feature);
            let classes = HashMap::from([
                (1, "moUnitComponent_c".into()),
                (2, "moRefPlane_c".into()),
                (3, "moCompRefPlane_c".into()),
                (4, "moNodeName_c".into()),
            ]);
            read_with_classes(&bytes, classes, 9, Some(9000), |reader| {
                reader.objs.insert(5, "moRefPlane_c".into());
                assert_eq!(byref_refs(reader), Ok(planes + 1));
                assert_eq!(reader.p, end);
            });
        }
    }

    #[test]
    fn refplndata_clears_byref_state_when_handle_only_errors() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[0; 6 * 8 + 1 + 4 * 8 + 1 + 4 * 8 + 6 + 4 + 4 + 1]);
        bytes.extend_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 12]);
        // Null reference read by byref_refs.
        bytes.extend_from_slice(&[0, 0]);
        // Handle-only lead, null ref, 14 zero bytes, three -12345, u32 0,
        // non-version word, corrupted zero tail (byte 1), and 0xff sentinel.
        bytes.extend_from_slice(&[0, 0, 1, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0, 0]);
        bytes.extend_from_slice(&[0; 14]);
        for _ in 0..3 {
            bytes.extend_from_slice(&(-12345_i32).to_le_bytes());
        }
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&[0xff; 4]);

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let mut reader = reader_over(&ctx, &bytes);
        reader.trace.push(Trace {
            class: "moRefAtAngleData_c".into(),
            body: 0,
            at: 0,
        });
        let err = refplndata(&mut reader).expect_err("truncated handle run must error");
        assert!(
            matches!(err, Stop::Bad(ref msg) if msg.contains("handle run")),
            "unexpected error: {err:?}"
        );
        assert!(!reader.st.sk.byref());
    }
}

#[cfg(test)]
mod long_reference_tests {
    use super::end_pointer_at;
    use crate::test_support::carchive::{declaration, read_with_classes};
    use cadmpeg_test_support::bytes::push_fields;
    use std::collections::HashMap;

    #[test]
    fn a_plane_by_references_can_end_at_an_object_above_the_short_references() {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "00 00 ff 7f u32:0x8001");
        bytes.extend(declaration("moRefPlane_c"));
        read_with_classes(&bytes, HashMap::new(), 0x9000, None, |reader| {
            assert!(end_pointer_at(reader, 0));
        });
    }
}
