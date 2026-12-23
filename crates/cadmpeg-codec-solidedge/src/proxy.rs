// SPDX-License-Identifier: Apache-2.0
//! Topology proxies (`docs/formats/solidedge.md` §7.6): the geometry record of
//! a `CLSID_JMTopologyProxy` object, read from the byte after its geometry
//! class identifier. Edge and face picks carry their stored analytic geometry.
//!
//! Stored lengths are metres; the design states millimetres.

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, NativeOwner, OrderedSelection, PickTarget, Picked, Picks,
    Selection, Witness,
};
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, PlaneSurface};
use cadmpeg_ir::geometry::{InlineCurve, InlineSurface};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::extents::MM_PER_M;
use crate::layout::bend_arc;
use crate::psm::Object;

/// The class of a topology proxy.
pub(crate) const PROXY_CLASS: &str = "CLSID_JMTopologyProxy";
/// Bytes of one `f64`.
const REAL: usize = 8;
/// The last ten bytes of the geometry class identifier of a topology proxy
/// (§7.6).
const GEOMETRY_TAIL: [u8; 10] = [0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02];
/// The geometry kind byte of a straight edge (§7.6).
const GEOMETRY_LINE: u8 = 3;
/// Bytes from the geometry kind byte of a straight edge to its start, its
/// direction and its length (§7.6).
const LINE_START: usize = 1;
const LINE_DIRECTION: usize = 25;
const LINE_LENGTH: usize = 57;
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

fn edge_witness(bytes: &[u8], at: usize) -> Option<Witness> {
    if let Some(line) = edge_line_at(bytes, at) {
        return Some(Witness {
            direction: UnitVector3::normalized(line.direction),
            endpoints: Some([point(line.start)?, point(line.end())?]),
            ..empty_witness()
        });
    }
    let kind = *bytes.get(at)?;
    if kind != 15 && kind != 16 {
        return None;
    }
    geometry_class(
        bytes,
        at,
        if kind == 15 {
            [0x92, 0xda, 0x66, 0x66, 0x16, 0x3a]
        } else {
            [0x16, 0x66, 0x43, 0x6b, 0x16, 0x3a]
        },
    )?;
    if View::f64_le_at(bytes, at.checked_add(bend_arc::ONE)?)? != 1.0
        || View::f64_le_at(bytes, at.checked_add(bend_arc::START_ANGLE)?)? != 0.0
    {
        return None;
    }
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
    let endpoints = if kind == 16 {
        let angle = View::f64_le_at(bytes, at.checked_add(bend_arc::END_ANGLE)?)?;
        if !angle.is_finite() {
            return None;
        }
        let end = add(
            add(center, radial.scale(angle.cos())),
            axis.cross(radial).scale(angle.sin()),
        );
        Some([point(add(center, radial))?, point(end)?])
    } else {
        None
    };
    Some(Witness {
        curves: vec![InlineCurve::Circle(curve)],
        endpoints,
        ..empty_witness()
    })
}

pub(crate) fn face_witness(bytes: &[u8]) -> Option<Witness> {
    let at = geometry_at(bytes)?;
    let kind = *bytes.get(at)?;
    if kind != 14 && kind != 23 {
        return None;
    }
    geometry_class(
        bytes,
        at,
        if kind == 14 {
            [0x76, 0xe3, 0xfe, 0x7c, 0x16, 0x3a]
        } else {
            [0xbe, 0xda, 0xbe, 0x91, 0x16, 0x3a]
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

pub(crate) fn face_selection<O: MemberOrder>(proxy: &Object<'_>) -> (Selection<O>, bool) {
    selection(
        face_witness(proxy.bytes)
            .map(|witness| native_pick(None, Some(witness)))
            .into_iter()
            .collect(),
        true,
    )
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

/// The distinct edges of the records that read, and one named pick for each
/// other record.
fn edge_picks(proxy: &Object<'_>) -> (Vec<Picked>, Vec<Picked>) {
    let mut picks: Vec<Picked> = Vec::new();
    let mut unread: Vec<Picked> = Vec::new();
    for (index, at) in (0_i64..).zip(geometry_records(proxy.bytes)) {
        match edge_witness(proxy.bytes, at) {
            Some(witness) => {
                let pick = native_pick(None, Some(witness));
                if !picks.contains(&pick) {
                    picks.push(pick);
                }
            }
            None => unread.push(native_pick(
                Some(NativeName {
                    codec: cadmpeg_ir::codec_id!("solidedge"),
                    value: NativeNameValue::Integers(vec![i64::from(proxy.id), index]),
                }),
                None,
            )),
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
