// SPDX-License-Identifier: Apache-2.0
//! Topology proxies (`docs/formats/solidedge.md` §7.6): the geometry record of
//! a `CLSID_JMTopologyProxy` object, read from the byte after its geometry
//! class identifier. Edge and face picks carry their stored analytic geometry.
//!
//! Stored lengths are metres; the design states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{Base64Bytes, NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, Continuity, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked,
    Picks, Propagation, RuleTerm, Selection, SelectionRule, Witness,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, EllipseCurve, PlaneSurface};
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsPoles3, NurbsSurface, NurbsSurfaceAxis,
};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::numeric::planar::ellipse;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::transform::Turn;

pub(crate) mod monikers;

use crate::layout::{
    bend_arc, spline_edge, spline_face, topology_proxy, topology_proxy_bodies as bodies,
    topology_proxy_body as member,
};
use crate::psm::Object;
use crate::slots::unit_axis;
use crate::units::MM_PER_M;

pub(crate) const PROXY_CLASS: &str = "CLSID_JMTopologyProxy";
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
const GEOMETRY_CLASS_BYTES: usize = 16;
/// Bytes from the record count of a proxy to its first geometry class
/// identifier (§7.6).
const RECORD_COUNT_BEFORE_CLASS: usize = 9;
const WORD: usize = 4;
const POLE: usize = 3 * REAL;
const EPS_DIRECTION_UNIT: f64 = 1e-6;

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub(crate) struct EdgeLine {
    pub(crate) start: Vector3,
    pub(crate) direction: Vector3,
    pub(crate) length: f64,
}

impl EdgeLine {
    pub(crate) fn end(&self) -> Vector3 {
        let offset = self.direction.scale(self.length);
        Vector3::new(
            self.start.x + offset.x,
            self.start.y + offset.y,
            self.start.z + offset.z,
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
        .map_while(|(at, _)| at.checked_add(GEOMETRY_TAIL.len()))
}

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

/// The face count of an older feature whose stored count agrees with its
/// geometry records (§6.7).
pub(crate) fn listed_faces(bytes: &[u8]) -> Option<usize> {
    let stated = stated_records(bytes)?;
    let mut count = 0_usize;
    for at in geometry_records(bytes) {
        if !FACE_CLASSES
            .iter()
            .any(|class| geometry_class(bytes, at, *class).is_some())
        {
            return None;
        }
        count = count.checked_add(1)?;
    }
    (count == stated).then_some(count)
}

const EXTENDED_HEADER_FLAG: u32 = 0x8000_0000;
const EXTENDED_HEADER_SHIFT: usize = 4;

/// The body identifier (§12.1) of the whole body that a proxy picks. `None`
/// where the proxy picks another entity or names a face (§7.6). Handles the
/// four-byte extended header shift when bit `0x80000000` is set in the
/// offset-8 flags word.
pub(crate) fn picked_body(bytes: &[u8]) -> Option<u32> {
    let shift = if View::u32_le_at(bytes, 8)? & EXTENDED_HEADER_FLAG != 0 {
        EXTENDED_HEADER_SHIFT
    } else {
        0
    };
    let marker = topology_proxy::MARKER.checked_add(shift)?;
    let kind = topology_proxy::ENTITY_KIND.checked_add(shift)?;
    let face_count = topology_proxy::FACE_NAME_COUNT.checked_add(shift)?;
    let body_key = topology_proxy::BODY_KEY.checked_add(shift)?;
    if bytes.get(marker) != Some(&topology_proxy::MARKER_VALUE)
        || bytes.get(kind) != Some(&ENTITY_BODY)
        || View::u32_le_at(bytes, face_count)? != 0
    {
        return None;
    }
    View::u32_le_at(bytes, body_key)
}

/// The offset of the geometry record of an object that holds only one.
pub(crate) fn lone_geometry_at(bytes: &[u8]) -> Option<usize> {
    let mut records = geometry_records(bytes);
    let first = records.next()?;
    records.next().is_none().then_some(first)
}

pub(crate) fn picked_bodies(bytes: &[u8]) -> Option<BTreeSet<u32>> {
    if let Some(body) = picked_body(bytes) {
        return Some(BTreeSet::from([body]));
    }
    if bytes.get(bodies::MARKER) != Some(&bodies::MARKER_VALUE)
        || bytes.get(bodies::ENTITY_KIND) != Some(&8)
    {
        return None;
    }
    let count = View::u32_le_at(bytes, bodies::COUNT)?;
    let count = bounded_len(
        u64::from(count),
        member::LEN,
        bytes.len().checked_sub(bodies::LEN)?,
    )?;
    let mut picked = BTreeSet::new();
    for index in 0..count {
        let at = bodies::LEN.checked_add(index.checked_mul(member::LEN)?)?;
        if bytes.get(at.checked_add(member::ENTITY_KIND)?) != Some(&ENTITY_BODY)
            || !picked.insert(View::u32_le_at(bytes, at.checked_add(member::BODY_KEY)?)?)
        {
            return None;
        }
    }
    (!picked.is_empty()).then_some(picked)
}

/// The offset of the sole geometry record of a proxy that states one record
/// and holds no other.
fn sole_geometry_at(bytes: &[u8]) -> Option<usize> {
    let first = lone_geometry_at(bytes)?;
    let count_at = first
        .checked_sub(GEOMETRY_CLASS_BYTES)?
        .checked_sub(RECORD_COUNT_BEFORE_CLASS)?;
    (View::u32_le_at(bytes, count_at) == Some(1)).then_some(first)
}

/// Whether a proxy states one geometry record and holds no other.
pub(crate) fn holds_one_record(bytes: &[u8]) -> bool {
    sole_geometry_at(bytes).is_some()
}

/// Whether a proxy selects one edge and holds each record that it states.
pub(crate) fn selects_one_edge(proxy: &Object<'_>) -> bool {
    let (picks, unread, count_matches) = edge_picks(proxy);
    count_matches && picks.len().checked_add(unread.len()) == Some(1)
}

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

pub(crate) fn edge_line(bytes: &[u8]) -> Option<EdgeLine> {
    edge_line_at(bytes, geometry_at(bytes)?)
}

fn edge_line_at(bytes: &[u8], at: usize) -> Option<EdgeLine> {
    if bytes.get(at) != Some(&GEOMETRY_LINE) {
        return None;
    }
    let start = vector(bytes, at.checked_add(LINE_START)?)?;
    let direction = vector(bytes, at.checked_add(LINE_DIRECTION)?)?;
    let length = View::f64_le_at(bytes, at.checked_add(LINE_LENGTH)?)?;
    if unit_axis(direction, EPS_DIRECTION_UNIT).is_none() || !length.is_finite() || length <= 0.0 {
        return None;
    }
    Some(EdgeLine {
        start: start.scale(MM_PER_M),
        direction,
        length: length * MM_PER_M,
    })
}

pub(crate) fn vertex_point(bytes: &[u8]) -> Option<Vector3> {
    Some(vector(bytes, sole_geometry_at(bytes)?)?.scale(MM_PER_M))
}

pub(crate) fn key_point(bytes: &[u8]) -> Option<Vector3> {
    let at = sole_geometry_at(bytes)?;
    if bytes.get(at.checked_sub(16)?..at.checked_sub(10)?)? != [0x72, 0xc7, 0xd4, 0x1d, 0x15, 0x3a]
    {
        return None;
    }
    Some(vector(bytes, at)?.scale(MM_PER_M))
}

fn point(at: Vector3) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z))
}

fn empty_witness() -> Witness {
    Witness::new()
}

fn geometry_class(bytes: &[u8], at: usize, class: [u8; 6]) -> Option<()> {
    (bytes.get(at.checked_sub(16)?..at.checked_sub(10)?)? == class).then_some(())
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
    let ratio = View::f64_le_at(bytes, at.checked_add(bend_arc::ONE)?)?;
    if !ratio.is_finite()
        || ratio <= 0.0
        || ratio > 1.0
        || (kind == GEOMETRY_CIRCLE && ratio != 1.0)
    {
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
    let origin = Point3::new(center.x, center.y, center.z);
    let major_direction = radial.scale(1.0 / radius);
    let (curve, endpoints) = if ratio == 1.0 {
        let curve = CircleCurve::try_new(origin, axis, major_direction, radius).ok()?;
        let endpoints = match angles {
            Some((start, end)) => {
                let axis = *curve.frame().axis();
                let at = |angle| {
                    let offset = Turn::new(axis, angle).vector(radial);
                    FinitePoint3::new(Point3::new(
                        origin.x + offset.x,
                        origin.y + offset.y,
                        origin.z + offset.z,
                    ))
                };
                Some([at(start)?, at(end)?])
            }
            None => None,
        };
        (InlineCurve::Circle(curve), endpoints)
    } else {
        let curve =
            EllipseCurve::try_new(origin, axis, major_direction, radius, radius * ratio).ok()?;
        let endpoints = match angles {
            Some((start, end)) => {
                let major = *curve.frame().reference().as_raw();
                let across = *curve.frame().binormal().as_raw();
                let at = |angle: f64| {
                    let [[x, y], _] = ellipse::offsets([radius, radius * ratio], angle);
                    FinitePoint3::new(Point3::new(
                        origin.x + x * major.x + y * across.x,
                        origin.y + x * major.y + y * across.y,
                        origin.z + x * major.z + y * across.z,
                    ))
                };
                Some([at(start)?, at(end)?])
            }
            None => None,
        };
        (InlineCurve::Ellipse(curve), endpoints)
    };
    Some(Witness {
        curves: vec![curve],
        endpoints,
        ..empty_witness()
    })
}

pub(crate) fn face_witness(bytes: &[u8]) -> Option<Witness> {
    face_witness_at(bytes, geometry_at(bytes)?)
}

fn finite_reals(bytes: &[u8]) -> Option<Vec<f64>> {
    bytes
        .chunks_exact(REAL)
        .map(|real| View::f64_le_at(real, 0).filter(|value| value.is_finite()))
        .collect()
}

fn knots(bytes: &[u8], at: usize, poles: usize) -> Option<(NurbsSurfaceAxis, usize)> {
    let (knots, next) = crate::counted_span(bytes, at, REAL)?;
    let knots = finite_reals(knots)?;
    let degree = u32::try_from(knots.len().checked_sub(poles)?.checked_sub(1)?).ok()?;
    Some((NurbsSurfaceAxis::new(degree, knots, false), next))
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
            let next = after_flag.checked_add(pole_count.checked_mul(REAL)?)?;
            (Some(finite_reals(bytes.get(after_flag..next)?)?), next)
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

fn spline_edge_witness(bytes: &[u8], at: usize) -> Option<Witness> {
    let (poles, flag_at) = crate::counted_rows(
        bytes,
        at.checked_add(spline_edge::POLE_COUNT)?,
        at.checked_add(spline_edge::LEN)?,
        POLE,
    )?;
    let coordinates = finite_reals(poles)?;
    let count = poles.len().checked_div(POLE)?;
    if View::u32_le_at(bytes, flag_at)? != 0 {
        return None;
    }
    let (knots, _) = crate::counted_span(bytes, flag_at.checked_add(WORD)?, REAL)?;
    let knots = finite_reals(knots)?;
    let order = knots.len().checked_sub(count).filter(|order| *order > 1)?;
    let poles = coordinates
        .chunks_exact(3)
        .map(|pole| {
            let [x, y, z] = pole else {
                return None;
            };
            point(Vector3::new(x * MM_PER_M, y * MM_PER_M, z * MM_PER_M))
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

/// The `0x01 vv 42 02` face moniker bytes of a single-face proxy, when the
/// header frames sequentially and states one record.
pub(crate) fn single_face_moniker(bytes: &[u8]) -> Option<&[u8]> {
    let first_class_at = geometry_at(bytes)?.checked_sub(GEOMETRY_CLASS_BYTES)?;
    let mut records =
        monikers::monikers(bytes, first_class_at, 1, monikers::MonikerQuery::Face)?.into_iter();
    let first = records.next()?;
    records.next().is_none().then_some(first)
}

fn framed_monikers<'a>(
    bytes: &'a [u8],
    records: &[usize],
    query: monikers::MonikerQuery,
) -> Option<Vec<&'a [u8]>> {
    let first_class_at = records.first()?.checked_sub(GEOMETRY_CLASS_BYTES)?;
    if stated_records(bytes) != Some(records.len()) {
        return None;
    }
    monikers::monikers(bytes, first_class_at, records.len(), query)
}

/// The faces a proxy selects, one pick for each geometry record, and whether
/// each of them states its surface and their number is the stored one. Two
/// faces can share one surface, so each pick carries its `0x01 vv 42 02`
/// moniker when the header frames cleanly, or its object and record index. A
/// record of another geometry class stays a witnessless named pick and marks
/// the selection incomplete.
pub(crate) fn face_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    let mut picks = Vec::new();
    let records: Vec<usize> = geometry_records(proxy.bytes).collect();
    let mut complete = stated_records(proxy.bytes) == Some(records.len());
    let monikers = framed_monikers(proxy.bytes, &records, monikers::MonikerQuery::Face);
    for (index, at) in (0_i64..).zip(records) {
        let known_class = FACE_CLASSES
            .iter()
            .any(|class| geometry_class(proxy.bytes, at, *class).is_some());
        let witness = known_class
            .then(|| face_witness_at(proxy.bytes, at))
            .flatten();
        complete &= witness.is_some();
        let native = known_class
            .then(|| {
                monikers
                    .as_ref()
                    .and_then(|list| usize::try_from(index).ok().and_then(|i| list.get(i)))
                    .map(|raw| NativeName {
                        codec: cadmpeg_ir::codec_id!("solidedge"),
                        value: NativeNameValue::Bytes(Base64Bytes(raw.to_vec())),
                    })
            })
            .flatten()
            .unwrap_or_else(|| record_name(proxy, index));
        picks.push(native_pick(Some(native), witness));
    }
    selection(picks, complete)
}

fn record_name(proxy: &Object<'_>, index: i64) -> NativeName {
    NativeName {
        codec: cadmpeg_ir::codec_id!("solidedge"),
        value: NativeNameValue::Integers(vec![i64::from(proxy.id), index]),
    }
}

/// The edge selection of a round or chamfer proxy. When every record reads
/// without a 1-to-1 edge moniker and the header frames cleanly as
/// `SEGetSmoothEdgeSeq` wrappers over `0x02 vv 42 02` start-edge monikers,
/// returns a G1 tangent-connected rule selection retaining all geometry
/// witnesses in `resolved`.
pub(crate) fn dressup_edge_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    let (picks, unread, count_matches) = edge_picks(proxy);
    if count_matches
        && !picks.is_empty()
        && unread.is_empty()
        && picks.iter().all(|pick| pick.native.is_none())
    {
        let records: Vec<usize> = geometry_records(proxy.bytes).collect();
        let raw_seeds =
            framed_monikers(proxy.bytes, &records, monikers::MonikerQuery::SmoothEdgeSeq);
        if let Some(raw_seeds) = raw_seeds {
            let mut seed_picks = Vec::new();
            for raw in raw_seeds {
                let pick = native_pick(
                    Some(NativeName {
                        codec: cadmpeg_ir::codec_id!("solidedge"),
                        value: NativeNameValue::Bytes(Base64Bytes(raw.to_vec())),
                    }),
                    None,
                );
                if !seed_picks.contains(&pick) {
                    seed_picks.push(pick);
                }
            }
            if let (Ok(seeds), Ok(resolved)) =
                (Members::new(seed_picks), Members::new(picks.clone()))
            {
                return (
                    Selection::new(
                        Anchor::Input,
                        Picks::Rule {
                            terms: vec![RuleTerm {
                                propagation: Some(Propagation::Connected {
                                    continuity: Some(Continuity::G1),
                                    angle: None,
                                    gap: None,
                                }),
                                ..RuleTerm::new(SelectionRule::Explicit, seeds)
                            }],
                            excluded: Vec::new(),
                            resolved: Some(resolved),
                        },
                    ),
                    true,
                );
            }
        }
    }
    edge_selection_from(picks, unread, count_matches)
}

pub(crate) fn edge_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    let (picks, unread, count_matches) = edge_picks(proxy);
    edge_selection_from(picks, unread, count_matches)
}

fn edge_selection_from<O: MemberOrder>(
    mut picks: Vec<Picked>,
    mut unread: Vec<Picked>,
    count_matches: bool,
) -> (Selection<O>, bool) {
    let complete = unread.is_empty() && count_matches;
    picks.append(&mut unread);
    selection(picks, complete)
}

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

pub(crate) const UNREAD_EDGE_RECORD: &str = "a record of the edge object does not read";

pub(crate) fn counted_name_ends<'a>(
    bytes: &'a [u8],
    name: &'a [u8],
) -> impl Iterator<Item = usize> + 'a {
    bytes
        .windows(name.len())
        .enumerate()
        .filter(move |&(at, value)| {
            value == name
                && at
                    .checked_sub(4)
                    .and_then(|start| View::u32_le_at(bytes, start))
                    .and_then(|count| usize::try_from(count).ok())
                    == Some(name.len())
        })
        .map_while(move |(at, _)| at.checked_add(name.len()))
}

pub(crate) fn counted_name_end(bytes: &[u8], name: &[u8]) -> Option<usize> {
    let mut ends = counted_name_ends(bytes, name);
    let end = ends.next()?;
    ends.next().is_none().then_some(end)
}

pub(crate) fn has_counted_name(bytes: &[u8], name: &[u8]) -> bool {
    counted_name_ends(bytes, name).next().is_some()
}

pub(crate) fn curve_path(
    proxy: &Object<'_>,
    owner: &FeatureId,
) -> Result<(OrderedSelection, bool), String> {
    let (mut picks, mut unread, count_matches) = edge_picks(proxy);
    if picks.is_empty() {
        return Err("the path curve does not store a readable edge".to_owned());
    }
    let complete = unread.is_empty() && count_matches;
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

/// The distinct edges of the records that read, one named pick for each
/// other record, and whether the proxy states the same number of records as
/// were parsed. When the header frames sequentially as `0x02 vv 42 02` edge
/// monikers matching the stated geometry record count, each readable pick
/// preserves that moniker verbatim in `native`.
fn edge_picks(proxy: &Object<'_>) -> (Vec<Picked>, Vec<Picked>, bool) {
    let mut picks: Vec<Picked> = Vec::new();
    let mut unread: Vec<Picked> = Vec::new();
    let mut seen: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let records: Vec<usize> = geometry_records(proxy.bytes).collect();
    let count_matches = stated_records(proxy.bytes) == Some(records.len());
    let monikers = framed_monikers(proxy.bytes, &records, monikers::MonikerQuery::Edge);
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
                let key = format!("{pick:?}").replace("-0.0", "0.0");
                let bucket = seen.entry(key).or_default();
                if !bucket.iter().any(|&at| picks.get(at) == Some(&pick)) {
                    bucket.push(picks.len());
                    picks.push(pick);
                }
            }
            None => unread.push(native_pick(Some(record_name(proxy, index)), None)),
        }
    }
    (picks, unread, count_matches)
}

fn native_pick(native: Option<NativeName>, witness: Option<Witness>) -> Picked {
    Picked {
        native,
        witness,
        ..Picked::new(PickTarget::Native { within: None })
    }
}

fn selection<O: MemberOrder>(picks: Vec<Picked>, complete: bool) -> (Selection<O>, bool) {
    let read = (!picks.is_empty())
        .then(|| Members::new(picks).ok())
        .flatten();
    let stated = complete && read.is_some();
    let picks = read.map_or(Picks::Unread, Picks::Named);
    (Selection::new(Anchor::Input, picks), stated)
}

#[cfg(test)]
mod tests;
