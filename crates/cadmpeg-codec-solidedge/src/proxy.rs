// SPDX-License-Identifier: Apache-2.0
//! Topology proxies (`docs/formats/solidedge.md` §7.6): the geometry record of
//! a `CLSID_JMTopologyProxy` object, read from the byte after its geometry
//! class identifier. Edge and face picks carry their stored analytic geometry.
//!
//! Stored lengths are metres; the design states millimetres.

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{Base64Bytes, NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    Selection, Witness,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::extents::MM_PER_M;
use crate::layout::{bend_arc, spline_edge, spline_face, topology_proxy};
use crate::psm::Object;

/// The class of a topology proxy.
pub(crate) const PROXY_CLASS: &str = "CLSID_JMTopologyProxy";
/// Bytes of one `f64`.
const REAL: usize = 8;
/// The last ten bytes of the geometry class identifier of a topology proxy
/// (§7.6).
const GEOMETRY_TAIL: [u8; 10] = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
/// The first six bytes of the geometry class identifiers of a face (§7.6).
const PLANE_CLASS: [u8; 6] = [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a];
const CYLINDER_CLASS: [u8; 6] = [0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a];
const OTHER_FACE_CLASS: [u8; 6] = [0xa0, 0x09, 0x1d, 0x96, 0x16, 0x3a];
/// The first six bytes of the geometry class identifier of a spline edge
/// (§7.6).
const SPLINE_EDGE_CLASS: [u8; 6] = [0x2e, 0x54, 0xc8, 0x71, 0x16, 0x3a];
const FACE_CLASSES: [[u8; 6]; 3] = [PLANE_CLASS, CYLINDER_CLASS, OTHER_FACE_CLASS];
/// The entity kind of a proxy that picks a whole body (§7.6).
const ENTITY_BODY: u8 = 15;
/// The geometry kind bytes of a full circle and a circular arc (§7.6).
const GEOMETRY_CIRCLE: u8 = 15;
const GEOMETRY_ARC: u8 = 16;
/// The first six bytes of the geometry class identifiers of a full circle
/// and a circular arc (§7.6).
const CIRCLE_CLASS: [u8; 6] = [0x92, 0xda, 0x66, 0x66, 0x16, 0x3a];
const ARC_CLASS: [u8; 6] = [0x16, 0x66, 0x43, 0x6b, 0x16, 0x3a];
/// Framing of an edge moniker record in a topology proxy header (§7.6).
const MONIKER_PREFIX: [u8; 2] = [0x02, 0x93];
const EDGE_MONIKER_TAG: u8 = 0x42;
const MONIKER_VERSION: u8 = 0x02;
const MONIKER_SENTINEL: [u8; 4] = [0xff; 4];
const MONIKER_GUID_FLAG: u8 = 0x02;
const MONIKER_HEADER_BYTES: usize = 17;
const MONIKER_GUID_COUNT_OFFSET: usize = 13;
const MONIKER_GUID_BYTES: usize = 16;
const MONIKER_PAIR_BYTES: usize = 8;
/// Offset of the `u32` `0` trailer relative to the kind byte of a circular
/// edge record (§7.6).
const CIRCLE_TRAILER: usize = 81;
/// The geometry kind byte of a straight edge (§7.6).
const GEOMETRY_LINE: u8 = 3;
/// Bytes from the geometry kind byte of a straight edge to its start, its
/// direction and its length (§7.6).
const LINE_START: usize = 1;
const LINE_DIRECTION: usize = 25;
const LINE_LENGTH: usize = 57;
/// The bytes of a geometry class identifier.
const GEOMETRY_CLASS_BYTES: usize = 16;
/// Bytes from the record count of a proxy to its first geometry class
/// identifier (§7.6).
const RECORD_COUNT_BEFORE_CLASS: usize = 9;
/// Bytes of one count.
const WORD: usize = 4;
/// Bytes of one pole.
const POLE: usize = 3 * REAL;
/// A stored edge direction has unit length within this distance.
const EPS_DIRECTION_UNIT: f64 = 1e-6;

/// The straight edge a proxy stores, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EdgeLine {
    pub(crate) start: Vector3,
    pub(crate) direction: Vector3,
    pub(crate) length: f64,
}

impl EdgeLine {
    /// The end point: the start advanced by the length along the direction.
    pub(crate) fn end(&self) -> Vector3 {
        Vector3::new(
            self.start.x + self.direction.x * self.length,
            self.start.y + self.direction.y * self.length,
            self.start.z + self.direction.z * self.length,
        )
    }
}

/// The offsets of the geometry records of a proxy, in stored order: the byte
/// after each geometry class identifier (§7.6).
fn geometry_records(bytes: &[u8]) -> impl Iterator<Item = usize> + '_ {
    bytes
        .windows(GEOMETRY_TAIL.len())
        .enumerate()
        .filter(|(_, window)| *window == GEOMETRY_TAIL)
        .map(|(at, _)| at + GEOMETRY_TAIL.len())
}

/// The offset of the first geometry record of a proxy.
fn geometry_at(bytes: &[u8]) -> Option<usize> {
    geometry_records(bytes).next()
}

/// The number of geometry records that a proxy states (§7.6).
fn stated_records(bytes: &[u8]) -> Option<usize> {
    let at = geometry_at(bytes)?
        .checked_sub(GEOMETRY_CLASS_BYTES)?
        .checked_sub(RECORD_COUNT_BEFORE_CLASS)?;
    usize::try_from(View::u32_le_at(bytes, at)?).ok()
}

/// The body identifier (§12.1) of the whole body that a proxy picks. `None`
/// where the proxy picks another entity or names a face (§7.6).
pub(crate) fn picked_body(bytes: &[u8]) -> Option<u32> {
    if bytes.get(topology_proxy::MARKER) != Some(&topology_proxy::MARKER_VALUE)
        || bytes.get(topology_proxy::ENTITY_KIND) != Some(&ENTITY_BODY)
        || View::u32_le_at(bytes, topology_proxy::FACE_NAME_COUNT)? != 0
    {
        return None;
    }
    View::u32_le_at(bytes, topology_proxy::BODY_KEY)
}

/// Whether a proxy holds more than one geometry record.
pub(crate) fn has_several_records(bytes: &[u8]) -> bool {
    geometry_records(bytes).nth(1).is_some()
}

/// Whether an edge proxy selects more than one edge. A repeated record selects
/// its edge once.
pub(crate) fn selects_several_edges(proxy: &Object<'_>) -> bool {
    let (picks, unread) = edge_picks(proxy);
    picks.iter().chain(&unread).nth(1).is_some()
}

/// Three consecutive finite `f64` at `at`, in metres.
fn vector(bytes: &[u8], at: usize) -> Option<Vector3> {
    let real = |index: usize| {
        index
            .checked_mul(REAL)
            .and_then(|offset| at.checked_add(offset))
            .and_then(|offset| View::f64_le_at(bytes, offset))
            .filter(|value| value.is_finite())
    };
    Some(Vector3::new(real(0)?, real(1)?, real(2)?))
}

/// The first edge line of the bytes of a topology proxy.
pub(crate) fn edge_line(bytes: &[u8]) -> Option<EdgeLine> {
    edge_line_at(bytes, geometry_at(bytes)?)
}

/// The edge line of the geometry record at `at`. `None` where the record
/// holds no straight edge, a value is not finite, the direction is not a unit
/// vector, or the length is not positive.
fn edge_line_at(bytes: &[u8], at: usize) -> Option<EdgeLine> {
    if bytes.get(at) != Some(&GEOMETRY_LINE) {
        return None;
    }
    let start = vector(bytes, at.checked_add(LINE_START)?)?;
    let direction = vector(bytes, at.checked_add(LINE_DIRECTION)?)?;
    let length = View::f64_le_at(bytes, at.checked_add(LINE_LENGTH)?)?;
    if (direction.norm() - 1.0).abs() > EPS_DIRECTION_UNIT || !length.is_finite() || length <= 0.0 {
        return None;
    }
    Some(EdgeLine {
        start: Vector3::new(start.x * MM_PER_M, start.y * MM_PER_M, start.z * MM_PER_M),
        direction,
        length: length * MM_PER_M,
    })
}

/// The point a vertex proxy stores, in millimetres. `None` where the proxy
/// holds no geometry record or a value is not finite.
pub(crate) fn vertex_point(bytes: &[u8]) -> Option<Vector3> {
    let point = vector(bytes, geometry_at(bytes)?)?;
    Some(Vector3::new(
        point.x * MM_PER_M,
        point.y * MM_PER_M,
        point.z * MM_PER_M,
    ))
}

/// A limiting vertex with the full vertex geometry class identifier.
pub(crate) fn key_point(bytes: &[u8]) -> Option<Vector3> {
    let at = geometry_at(bytes)?;
    if bytes.get(at.checked_sub(16)?..at.checked_sub(10)?)? != [0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a]
    {
        return None;
    }
    vertex_point(bytes)
}

fn point(at: Vector3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
}

fn add(a: Vector3, b: Vector3) -> Vector3 {
    Vector3::new(a.x + b.x, a.y + b.y, a.z + b.z)
}

fn empty_witness() -> Witness {
    Witness {
        point: None,
        direction: None,
        endpoints: None,
        frame: None,
        curves: Vec::new(),
        surface: None,
        body: None,
    }
}

fn geometry_class(bytes: &[u8], at: usize, class: [u8; 6]) -> Option<()> {
    (bytes.get(at.checked_sub(16)?..at.checked_sub(10)?)? == class).then_some(())
}

fn arc_point(center: Vector3, axis: Vector3, radial: Vector3, angle: f64) -> Vector3 {
    add(
        add(center, radial.scale(angle.cos())),
        axis.cross(radial).scale(angle.sin()),
    )
}

fn edge_witness(bytes: &[u8], at: usize) -> Option<Witness> {
    if let Some(line) = edge_line_at(bytes, at) {
        return Some(Witness {
            direction: UnitVector3::normalized(line.direction),
            endpoints: Some([point(line.start)?, point(line.end())?]),
            ..empty_witness()
        });
    }
    let kind = *bytes.get(at)?;
    if kind == spline_edge::KIND_VALUE {
        geometry_class(bytes, at, SPLINE_EDGE_CLASS)?;
        return spline_edge_witness(bytes, at);
    }
    if kind != GEOMETRY_CIRCLE && kind != GEOMETRY_ARC {
        return None;
    }
    geometry_class(
        bytes,
        at,
        if kind == GEOMETRY_CIRCLE {
            CIRCLE_CLASS
        } else {
            ARC_CLASS
        },
    )?;
    if View::f64_le_at(bytes, at.checked_add(bend_arc::ONE)?)? != 1.0 {
        return None;
    }
    let angles = if kind == GEOMETRY_CIRCLE {
        if View::u32_le_at(bytes, at.checked_add(CIRCLE_TRAILER)?)? != 0 {
            return None;
        }
        None
    } else {
        let start = View::f64_le_at(bytes, at.checked_add(bend_arc::START_ANGLE)?)?;
        let end = View::f64_le_at(bytes, at.checked_add(bend_arc::END_ANGLE)?)?;
        if !start.is_finite() || !end.is_finite() {
            return None;
        }
        Some((start, end))
    };
    let center = vector(bytes, at.checked_add(bend_arc::CENTER)?)?.scale(MM_PER_M);
    let axis = vector(bytes, at.checked_add(bend_arc::NORMAL)?)?;
    let radial = vector(bytes, at.checked_add(bend_arc::RADIUS_VECTOR)?)?.scale(MM_PER_M);
    let radius = radial.norm();
    let curve = CircleCurve::try_new(
        Point3::new(center.x, center.y, center.z),
        axis,
        radial.scale(1.0 / radius),
        radius,
    )
    .ok()?;
    let endpoints = match angles {
        Some((start, end)) => Some([
            point(arc_point(center, axis, radial, start))?,
            point(arc_point(center, axis, radial, end))?,
        ]),
        None => None,
    };
    Some(Witness {
        curves: vec![InlineCurve::Circle(curve)],
        endpoints,
        ..empty_witness()
    })
}

/// The geometry of the first face a proxy selects.
pub(crate) fn face_witness(bytes: &[u8]) -> Option<Witness> {
    face_witness_at(bytes, geometry_at(bytes)?)
}

/// `count` consecutive finite `f64` at `at`, and the offset after them.
fn reals(bytes: &[u8], at: usize, count: usize) -> Option<(Vec<f64>, usize)> {
    let count = bounded_len(
        u64::try_from(count).ok()?,
        REAL,
        bytes.len().checked_sub(at)?,
    )?;
    let end = at.checked_add(count.checked_mul(REAL)?)?;
    let values = (at..end)
        .step_by(REAL)
        .map(|offset| View::f64_le_at(bytes, offset).filter(|value| value.is_finite()))
        .collect::<Option<Vec<_>>>()?;
    Some((values, end))
}

/// The full knot vector of one direction with `poles` poles at `at`, and the
/// offset after it.
fn knots(bytes: &[u8], at: usize, poles: usize) -> Option<(NurbsSurfaceAxis, usize)> {
    let count = usize::try_from(View::u32_le_at(bytes, at)?).ok()?;
    let degree = u32::try_from(count.checked_sub(poles)?.checked_sub(1)?).ok()?;
    let (values, next) = reals(bytes, at.checked_add(WORD)?, count)?;
    Some((NurbsSurfaceAxis::new(degree, values, false), next))
}

/// The spline surface of the face record whose kind byte is at `at`, in
/// millimetres (§7.6).
fn spline_surface(bytes: &[u8], at: usize) -> Option<NurbsSurface> {
    let count = |field: usize| {
        at.checked_add(field)
            .and_then(|offset| View::u32_le_at(bytes, offset))
            .and_then(|count| usize::try_from(count).ok())
            .filter(|count| *count > 0)
    };
    let u_count = count(spline_face::U_COUNT)?;
    let v_count = count(spline_face::V_COUNT)?;
    let first = at.checked_add(spline_face::LEN)?;
    let pole_count = bounded_len(
        u64::try_from(u_count.checked_mul(v_count)?).ok()?,
        POLE,
        bytes.len().checked_sub(first)?,
    )?;
    let flag_at = first.checked_add(pole_count.checked_mul(POLE)?)?;
    let after_flag = flag_at.checked_add(WORD)?;
    let (weights, u_at) = match View::u32_le_at(bytes, flag_at)? {
        0 => (None, after_flag),
        1 => {
            let (weights, next) = reals(bytes, after_flag, pole_count)?;
            (Some(weights), next)
        }
        _ => return None,
    };
    let (u, v_at) = knots(bytes, u_at, u_count)?;
    let (v, _) = knots(bytes, v_at, v_count)?;
    let mut rows = Vec::new();
    let mut weight_rows = weights.as_ref().map(|_| Vec::new());
    for u_index in 0..u_count {
        let mut row = Vec::new();
        let mut weight_row = Vec::new();
        for v_index in 0..v_count {
            let index = v_index.checked_mul(u_count)?.checked_add(u_index)?;
            let pole = vector(bytes, first.checked_add(index.checked_mul(POLE)?)?)?.scale(MM_PER_M);
            row.push(Point3::new(pole.x, pole.y, pole.z));
            if let Some(weights) = &weights {
                weight_row.push(*weights.get(index).filter(|weight| **weight > 0.0)?);
            }
        }
        rows.push(row);
        if let Some(weight_rows) = &mut weight_rows {
            weight_rows.push(weight_row);
        }
    }
    let poles = NurbsPoleGrid::from_lanes(rows, weight_rows).ok()?;
    NurbsSurface::new(u, v, poles, false).ok()
}

/// The witness of the spline edge record whose kind byte is at `at`. The edge
/// covers the knot range of its curve, so the first and the last pole of a
/// clamped curve are its end points. A closed edge states no end point.
fn spline_edge_witness(bytes: &[u8], at: usize) -> Option<Witness> {
    let count = usize::try_from(View::u32_le_at(
        bytes,
        at.checked_add(spline_edge::POLE_COUNT)?,
    )?)
    .ok()?;
    let first = at.checked_add(spline_edge::LEN)?;
    let (coordinates, flag_at) = reals(bytes, first, count.checked_mul(3)?)?;
    if View::u32_le_at(bytes, flag_at)? != 0 {
        return None;
    }
    let knot_count_at = flag_at.checked_add(WORD)?;
    let knot_count = usize::try_from(View::u32_le_at(bytes, knot_count_at)?).ok()?;
    let order = knot_count.checked_sub(count).filter(|order| *order > 1)?;
    let (knots, _) = reals(bytes, knot_count_at.checked_add(WORD)?, knot_count)?;
    let poles = coordinates
        .chunks_exact(3)
        .map(|pole| {
            point(Vector3::new(
                pole[0] * MM_PER_M,
                pole[1] * MM_PER_M,
                pole[2] * MM_PER_M,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let (start, end) = (*poles.first()?, *poles.last()?);
    let repeated = |run: &[f64]| run.iter().all(|knot| Some(knot) == run.first());
    let clamped = repeated(knots.get(..order)?) && repeated(knots.get(count..)?);
    let degree = u32::try_from(order.checked_sub(1)?).ok()?;
    let curve = NurbsCurve::new(
        degree,
        knots,
        NurbsPoles3::Polynomial { points: poles },
        false,
    )
    .ok()?;
    Some(Witness {
        curves: vec![InlineCurve::Nurbs(curve)],
        endpoints: (clamped && start != end).then_some([start, end]),
        ..empty_witness()
    })
}

/// The surface of the face record whose kind byte is at `at`.
fn face_witness_at(bytes: &[u8], at: usize) -> Option<Witness> {
    let kind = *bytes.get(at)?;
    if kind == spline_face::KIND_VALUE {
        geometry_class(bytes, at, OTHER_FACE_CLASS)?;
        return Some(Witness {
            surface: Some(InlineSurface::Nurbs(spline_surface(bytes, at)?)),
            ..empty_witness()
        });
    }
    if kind != 14 && kind != 23 {
        return None;
    }
    geometry_class(
        bytes,
        at,
        if kind == 14 {
            PLANE_CLASS
        } else {
            CYLINDER_CLASS
        },
    )?;
    let origin = vector(bytes, at.checked_add(bend_arc::CENTER)?)?.scale(MM_PER_M);
    let axis = vector(bytes, at.checked_add(bend_arc::NORMAL)?)?;
    let reference = vector(bytes, at.checked_add(bend_arc::RADIUS_VECTOR)?)?;
    let origin = Point3::new(origin.x, origin.y, origin.z);
    let surface = if kind == 14 {
        InlineSurface::Plane(PlaneSurface::try_new(origin, axis, reference).ok()?)
    } else {
        let radius = reference.norm();
        InlineSurface::Cylinder(
            CylinderSurface::try_new(
                origin,
                axis,
                reference.scale(1.0 / radius),
                radius * MM_PER_M,
            )
            .ok()?,
        )
    };
    Some(Witness {
        surface: Some(surface),
        ..empty_witness()
    })
}

/// The faces a proxy selects, one pick for each geometry record, and whether
/// each of them states its surface and their number is the stored one. Two
/// faces can share one surface, so each pick is named by its object and its
/// index in the proxy. A record of another geometry class leaves the selection
/// unread.
pub(crate) fn face_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    let mut picks = Vec::new();
    let mut complete = stated_records(proxy.bytes) == Some(geometry_records(proxy.bytes).count());
    for (index, at) in (0_i64..).zip(geometry_records(proxy.bytes)) {
        if !FACE_CLASSES
            .iter()
            .any(|class| geometry_class(proxy.bytes, at, *class).is_some())
        {
            return selection(Vec::new(), false);
        }
        let witness = face_witness_at(proxy.bytes, at);
        complete &= witness.is_some();
        picks.push(native_pick(Some(record_name(proxy, index)), witness));
    }
    selection(picks, complete)
}

/// The native name of the geometry record `index` of a proxy.
fn record_name(proxy: &Object<'_>, index: i64) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("solidedge"),
        value: NativeNameValue::Integers(vec![i64::from(proxy.id), index]),
    }
}

/// The edges a proxy selects, and whether each of them reads. A selection is
/// unread when none reads. When only some read, each other record is a pick
/// named by its object and its index in the proxy.
pub(crate) fn edge_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    let (mut picks, mut unread) = edge_picks(proxy);
    let complete = unread.is_empty();
    if !picks.is_empty() {
        picks.append(&mut unread);
    }
    selection(picks, complete)
}

/// The edge selection of a flange or hem, and whether each record reads. A
/// proxy without a readable record is an error.
pub(crate) fn sheet_edges<O: MemberOrder>(
    proxy: &Object<'_>,
) -> Result<(Selection<O>, bool), String> {
    let (selection, stated) = edge_selection(proxy);
    if matches!(selection.picks, Picks::Named(_)) {
        Ok((selection, stated))
    } else {
        Err("the edge object does not store a straight edge".to_owned())
    }
}

/// The reason that a flange or hem states for [`sheet_edges`] with an unread
/// record.
pub(crate) const UNREAD_EDGE_RECORD: &str = "a record of the edge object does not read";

/// The offset after the one occurrence of `name` in `bytes` that follows its
/// own `u32` byte count. `name` includes its zero byte. `None` where the bytes
/// hold no counted occurrence or more than one.
pub(crate) fn counted_name_end(bytes: &[u8], name: &[u8]) -> Option<usize> {
    let mut ends = bytes
        .windows(name.len())
        .enumerate()
        .filter_map(|(at, value)| {
            (value == name
                && at
                    .checked_sub(4)
                    .and_then(|start| View::u32_le_at(bytes, start))
                    .and_then(|count| usize::try_from(count).ok())
                    == Some(name.len()))
            .then_some(at.checked_add(name.len())?)
        });
    let end = ends.next()?;
    ends.next().is_none().then_some(end)
}

/// Whether `bytes` contains at least one occurrence of `name` immediately
/// after its own `u32` byte count. `name` includes its zero byte.
pub(crate) fn has_counted_name(bytes: &[u8], name: &[u8]) -> bool {
    bytes.windows(name.len()).enumerate().any(|(at, value)| {
        value == name
            && at
                .checked_sub(4)
                .and_then(|start| View::u32_le_at(bytes, start))
                .and_then(|count| usize::try_from(count).ok())
                == Some(name.len())
    })
}

/// The edges of a curve that feature `owner` made, as a sweep path, and
/// whether each record reads. A proxy without a readable record is an error.
pub(crate) fn curve_path(
    proxy: &Object<'_>,
    owner: &FeatureId,
) -> Result<(OrderedSelection, bool), String> {
    let (mut picks, mut unread) = edge_picks(proxy);
    if picks.is_empty() {
        return Err("the path curve does not store a readable edge".to_owned());
    }
    let complete = unread.is_empty();
    picks.append(&mut unread);
    for pick in &mut picks {
        pick.target = PickTarget::Native {
            within: Some(NativeOwner::Feature(owner.clone())),
        };
    }
    let (selection, stated) = selection(picks, complete);
    if matches!(selection.picks, Picks::Named(_)) {
        Ok((selection, stated))
    } else {
        Err("the path curve selection is invalid".to_owned())
    }
}

/// The `0x42` edge moniker records before the first geometry record of a
/// proxy, in stored order (§7.6). Returns `None` when a record uses another
/// tag, fails validation, or no record is present.
fn edge_monikers(bytes: &[u8]) -> Option<Vec<&[u8]>> {
    let header = bytes.get(..geometry_at(bytes)?)?;
    let mut monikers = Vec::new();
    let mut at = 0_usize;
    while let Some(prefix_end) = at.checked_add(MONIKER_HEADER_BYTES) {
        if prefix_end > header.len() {
            break;
        }
        if header.get(at..at + 2) != Some(&MONIKER_PREFIX)
            || header.get(at + 3) != Some(&MONIKER_VERSION)
            || header.get(at + 8..at + 12) != Some(&MONIKER_SENTINEL)
            || header.get(at + 12) != Some(&MONIKER_GUID_FLAG)
        {
            at += 1;
            continue;
        }
        if header.get(at + 2) != Some(&EDGE_MONIKER_TAG) {
            return None;
        }
        let guid_count =
            usize::try_from(View::u32_le_at(header, at + MONIKER_GUID_COUNT_OFFSET)?).ok()?;
        if guid_count == 0 {
            return None;
        }
        let mut cursor = prefix_end.checked_add(guid_count.checked_mul(MONIKER_GUID_BYTES)?)?;
        if cursor > header.len() {
            return None;
        }
        for _ in 0..2 {
            let pair_count = usize::try_from(View::u32_le_at(header, cursor)?).ok()?;
            if pair_count == 0 {
                return None;
            }
            cursor = cursor.checked_add(WORD)?;
            let pairs_end = cursor.checked_add(pair_count.checked_mul(MONIKER_PAIR_BYTES)?)?;
            if pairs_end > header.len() {
                return None;
            }
            for pair_at in (cursor..pairs_end).step_by(MONIKER_PAIR_BYTES) {
                let guid_index = usize::try_from(View::u32_le_at(header, pair_at)?).ok()?;
                if guid_index >= guid_count {
                    return None;
                }
            }
            cursor = pairs_end;
        }
        monikers.push(header.get(at..cursor)?);
        at = cursor;
    }
    (!monikers.is_empty()).then_some(monikers)
}

/// The distinct edges of the records that read, and one named pick for each
/// other record. When every record has a matching `0x42` edge moniker in the
/// header and the record count matches the proxy's stated count, each readable
/// pick preserves that moniker verbatim in `native`.
fn edge_picks(proxy: &Object<'_>) -> (Vec<Picked>, Vec<Picked>) {
    let mut picks: Vec<Picked> = Vec::new();
    let mut unread: Vec<Picked> = Vec::new();
    let records: Vec<usize> = geometry_records(proxy.bytes).collect();
    let monikers = (stated_records(proxy.bytes) == Some(records.len()))
        .then(|| edge_monikers(proxy.bytes))
        .flatten()
        .filter(|list| list.len() == records.len());
    for (index, at) in (0_i64..).zip(records) {
        match edge_witness(proxy.bytes, at) {
            Some(witness) => {
                let native = monikers
                    .as_ref()
                    .and_then(|list| usize::try_from(index).ok().and_then(|i| list.get(i)))
                    .map(|bytes| NativeName {
                        codec: cadmpeg_ir::codec_id!("solidedge"),
                        value: NativeNameValue::Bytes(Base64Bytes(bytes.to_vec())),
                    });
                let pick = native_pick(native, Some(witness));
                if !picks.contains(&pick) {
                    picks.push(pick);
                }
            }
            None => unread.push(native_pick(Some(record_name(proxy, index)), None)),
        }
    }
    (picks, unread)
}

fn native_pick(native: Option<NativeName>, witness: Option<Witness>) -> Picked {
    Picked {
        target: PickTarget::Native { within: None },
        context: None,
        native,
        domain: None,
        witness,
        resolved: None,
        resolution: None,
    }
}

fn selection<O: MemberOrder>(picks: Vec<Picked>, complete: bool) -> (Selection<O>, bool) {
    let read = (!picks.is_empty())
        .then(|| Members::new(picks).ok())
        .flatten();
    let stated = complete && read.is_some();
    let picks = read.map_or(Picks::Unread, Picks::Named);
    (
        Selection {
            at: Anchor::Input,
            picks,
            native: None,
        },
        stated,
    )
}

#[cfg(test)]
mod tests;
