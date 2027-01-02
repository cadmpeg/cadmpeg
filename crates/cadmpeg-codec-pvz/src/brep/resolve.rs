// SPDX-License-Identifier: Apache-2.0
//! Derived topology of §8.17 to §8.20: coedge sense, loop traversal, face
//! regions, vertices, and shells.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::convert::Infallible;
use std::f64::consts::TAU;

use cadmpeg_core::decode::{work_units, WorkBudget};
use cadmpeg_ir::eval::end_order::{sense_from_inside, EndMisses, EndOrder};
use cadmpeg_ir::geometry::periods::LoopWalk;
use cadmpeg_ir::math::array::distance;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::numeric::planar;
use cadmpeg_ir::topology::Sense;

use super::eval::{bspline_surface_point, curve_ends, curve_interval, curve_point};
use super::model::{CurveGeometry, ExactModel, Face, SurfaceGeometry, Vec2, Vec3};
use crate::tolerance::ENDPOINT_TOLERANCE;

/// Smallest area of a band around a periodic direction, relative to its
/// bounding rectangle, that gives the winding of a face.
const BAND_AREA_FLOOR: f64 = 1.0e-6;
const CLOSED_EDGE_PROBE: f64 = 0.25;
const POLYGON_SAMPLES: usize = 16;
const DOMAIN_JOIN_TOLERANCE: f64 = 1.0e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PcurveSlot {
    Native,
    Secondary,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CoedgeGeometry {
    pub(crate) pcurve: Option<(usize, PcurveSlot)>,
    pub(crate) interval: Option<Vec2>,
    pub(crate) uv_ends: Option<[Vec2; 2]>,
    pub(crate) ends: Option<[Vec3; 2]>,
    pub(crate) edge_ends: Option<[Vec3; 2]>,
    pub(crate) sense: Option<Sense>,
    pub(crate) residual: Option<f64>,
}

pub(crate) fn face_slot(model: &ExactModel, face: usize) -> Option<PcurveSlot> {
    let record = model.faces.get(face)?;
    let coedges = || {
        record
            .loops
            .iter()
            .filter_map(|index| model.loops.get(*index))
            .flat_map(|record| record.coedges.iter())
    };
    let native = !matches!(record.surface.geometry, SurfaceGeometry::Undefined { .. })
        && coedges().all(|coedge| coedge.pcurve.is_some());
    let secondary =
        record.surface.embedded.is_some() && coedges().all(|coedge| coedge.secondary.is_some());
    if native {
        Some(PcurveSlot::Native)
    } else if secondary {
        Some(PcurveSlot::Secondary)
    } else {
        None
    }
}

pub(crate) fn domain_point(face: &Face, slot: PcurveSlot, uv: Vec2) -> Option<Vec3> {
    match slot {
        PcurveSlot::Native => super::eval::surface_point(&face.surface.geometry, uv),
        PcurveSlot::Secondary => face
            .surface
            .embedded
            .as_ref()
            .and_then(|embedded| bspline_surface_point(embedded, uv)),
    }
}

pub(crate) fn coedge_geometry(
    model: &ExactModel,
    loop_index: usize,
    slot: Option<PcurveSlot>,
) -> Vec<CoedgeGeometry> {
    let Some(record) = model.loops.get(loop_index) else {
        return Vec::new();
    };
    let Some(face) = model.faces.get(record.face) else {
        return Vec::new();
    };
    record
        .coedges
        .iter()
        .map(|coedge| {
            let choice = slot.and_then(|slot| {
                let index = match slot {
                    PcurveSlot::Native => coedge.pcurve,
                    PcurveSlot::Secondary => coedge.secondary,
                }?;
                Some((index, slot))
            });
            let surface_at = |uv: Vec2| domain_point(face, choice?.1, uv);
            let pcurve = choice.and_then(|(index, _)| model.pcurves.get(index));
            let interval = pcurve.and_then(|pcurve| curve_interval(&pcurve.geometry));
            let uv_ends = pcurve.and_then(|pcurve| curve_ends(&pcurve.geometry));
            let ends =
                uv_ends.and_then(|[start, end]| Some([surface_at(start)?, surface_at(end)?]));
            let edge = coedge.edge.and_then(|edge| model.edges.get(edge));
            let edge_ends = edge.and_then(|edge| curve_ends(&edge.geometry));
            let (sense, residual) = match (ends, edge_ends, edge) {
                (Some(ends), Some(edge_ends), Some(edge)) => {
                    let probe = pcurve.zip(interval).and_then(|(pcurve, [start, end])| {
                        let t = start + (end - start) * CLOSED_EDGE_PROBE;
                        surface_at(curve_point(&pcurve.geometry, t)?)
                    });
                    let (sense, residual) = sense_from_ends(ends, edge_ends, probe, &edge.geometry);
                    (Some(sense), Some(residual))
                }
                _ => (None, None),
            };
            CoedgeGeometry {
                pcurve: choice,
                interval,
                uv_ends,
                ends,
                edge_ends,
                sense,
                residual,
            }
        })
        .collect()
}

/// Sense from the endpoint test of §8.17. When both senses agree within
/// tolerance the edge is closed, and the interior probe point decides.
fn sense_from_ends(
    ends: [Vec3; 2],
    edge_ends: [Vec3; 2],
    probe: Option<Vec3>,
    edge: &CurveGeometry<3>,
) -> (Sense, f64) {
    let misses = EndMisses::new(ends.map(Point3::from), edge_ends.map(Point3::from));
    let sense = if misses.within(ENDPOINT_TOLERANCE) == Some(EndOrder::Either) {
        probe
            .zip(curve_interval(edge))
            .and_then(|(probe, [low, high])| {
                let early = curve_point(edge, low + (high - low) * CLOSED_EDGE_PROBE)?;
                let late = curve_point(edge, high - (high - low) * CLOSED_EDGE_PROBE)?;
                sense_from_inside(probe.into(), [early.into(), late.into()])
            })
    } else {
        misses.nearer()
    };
    match sense {
        Some(Sense::Reversed) => (Sense::Reversed, misses.against),
        Some(Sense::Forward) | None => (Sense::Forward, misses.along),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
struct DirectionCost(f64, f64, usize);

impl DirectionCost {
    fn plus(self, other: Self) -> Option<Self> {
        Some(Self(
            self.0 + other.0,
            self.1 + other.1,
            self.2.checked_add(other.2)?,
        ))
    }

    fn below(self, other: Self) -> bool {
        self.partial_cmp(&other) == Some(std::cmp::Ordering::Less)
    }
}

/// Direction of each coedge pcurve along the stored coedge order of a loop
/// (§8.18): `true` when the pcurve runs from the end it shares with the
/// previous coedge to the end it shares with the next. The directions of a
/// loop are chosen together so that the junctions of the closed chain have
/// the smallest gaps, first in model space, then in the pcurve domain. A tie
/// keeps the direction that the `orientation` byte and the sense give: the
/// byte is 1 when the edge curve runs along the stored order.
pub(crate) fn pcurve_directions(orientations: &[u8], coedges: &[CoedgeGeometry]) -> Vec<bool> {
    let count = coedges.len();
    let by_byte: Vec<bool> = coedges
        .iter()
        .enumerate()
        .map(|(position, coedge)| {
            orientations
                .get(position)
                .is_none_or(|byte| (*byte == 1) == (coedge.sense != Some(Sense::Reversed)))
        })
        .collect();
    if count < 2 {
        return by_byte;
    }
    let junction = |position: usize, here: bool, next: bool| {
        let following = match position.checked_add(1) {
            Some(next_pos) if next_pos < count => next_pos,
            _ => 0,
        };
        let gap = |ends: fn(&CoedgeGeometry) -> Option<[[f64; 3]; 2]>, tolerance: f64| match (
            ends(&coedges[position]),
            ends(&coedges[following]),
        ) {
            (Some(a), Some(b)) => {
                let gap = distance(a[usize::from(here)], b[usize::from(!next)]);
                if gap <= tolerance {
                    0.0
                } else {
                    gap
                }
            }
            _ => 0.0,
        };
        DirectionCost(
            gap(|coedge| coedge.ends, ENDPOINT_TOLERANCE),
            gap(
                |coedge| coedge.uv_ends.map(|ends| ends.map(|[u, v]| [u, v, 0.0])),
                DOMAIN_JOIN_TOLERANCE,
            ),
            0,
        )
    };
    let byte_cost = |position: usize, forward: bool| {
        DirectionCost(0.0, 0.0, usize::from(forward != by_byte[position]))
    };
    let mut best: Option<(DirectionCost, Vec<bool>)> = None;
    for first in [true, false] {
        let mut cost: [Option<DirectionCost>; 2] = [None, None];
        cost[usize::from(first)] = Some(byte_cost(0, first));
        let mut back: Vec<[bool; 2]> = Vec::with_capacity(count);
        back.push([first, first]);
        for position in 1..count {
            let Some(prev) = position.checked_sub(1) else {
                continue;
            };
            let mut next: [Option<DirectionCost>; 2] = [None, None];
            let mut from = [false, false];
            for forward in [false, true] {
                for previous in [false, true] {
                    let Some(prefix) = cost[usize::from(previous)] else {
                        continue;
                    };
                    let Some(candidate) = prefix
                        .plus(junction(prev, previous, forward))
                        .and_then(|cost| cost.plus(byte_cost(position, forward)))
                    else {
                        continue;
                    };
                    let slot = &mut next[usize::from(forward)];
                    if slot.is_none_or(|current| candidate.below(current)) {
                        *slot = Some(candidate);
                        from[usize::from(forward)] = previous;
                    }
                }
            }
            cost = next;
            back.push(from);
        }
        for last in [false, true] {
            let Some(prefix) = cost[usize::from(last)] else {
                continue;
            };
            let Some(last_pos) = count.checked_sub(1) else {
                continue;
            };
            let Some(total) = prefix.plus(junction(last_pos, last, first)) else {
                continue;
            };
            if best
                .as_ref()
                .is_some_and(|(current, _)| !total.below(*current))
            {
                continue;
            }
            let mut directions = Vec::with_capacity(count);
            let mut forward = last;
            for position in (0..count).rev() {
                directions.push(forward);
                forward = back[position][usize::from(forward)];
            }
            directions.reverse();
            best = Some((total, directions));
        }
    }
    best.map_or(by_byte, |(_, directions)| directions)
}

pub(crate) fn closure_gap(coedges: &[CoedgeGeometry], directions: &[bool]) -> Option<f64> {
    let count = coedges.len();
    let oriented = |position: usize| -> Option<[Vec3; 2]> {
        let [start, end] = coedges.get(position)?.ends?;
        Some(if *directions.get(position)? {
            [start, end]
        } else {
            [end, start]
        })
    };
    let mut worst: f64 = 0.0;
    for position in 0..count {
        let [_, end] = oriented(position)?;
        let next = match position.checked_add(1) {
            Some(next_pos) if next_pos < count => next_pos,
            _ => 0,
        };
        let [start, _] = oriented(next)?;
        worst = worst.max(distance(end, start));
    }
    Some(worst)
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoopPolygon {
    pub(crate) points: Vec<Vec2>,
    pub(crate) wrap: Vec2,
}

impl LoopPolygon {
    pub(crate) fn closes(&self, periods: [Option<f64>; 2]) -> bool {
        (0..2).all(|axis| periods[axis].is_none_or(|period| self.wrap[axis].abs() < period / 2.0))
    }
}

pub(crate) fn loop_polygon(
    model: &ExactModel,
    coedges: &[CoedgeGeometry],
    directions: &[bool],
    periods: [Option<f64>; 2],
) -> Option<LoopPolygon> {
    let mut points: Vec<Vec2> = Vec::new();
    let mut walk = LoopWalk::new(periods);
    let mut wrap = [0.0; 2];
    for (coedge, forward) in coedges.iter().zip(directions) {
        let (index, _) = coedge.pcurve?;
        let pcurve = &model.pcurves.get(index)?.geometry;
        let [low, high] = coedge.interval?;
        let [start, end] = if *forward { [low, high] } else { [high, low] };
        let last = curve_point(pcurve, end)?;
        let shift = walk.step([curve_point(pcurve, start)?, last]).shift;
        for step in 0..POLYGON_SAMPLES {
            let fraction = cadmpeg_core::convert::f64_from_index(step)?
                / cadmpeg_core::convert::f64_from_index(POLYGON_SAMPLES)?;
            let point = curve_point(pcurve, start + (end - start) * fraction)?;
            points.push([point[0] + shift[0], point[1] + shift[1]]);
        }
        let first = *points.first()?;
        wrap = std::array::from_fn(|axis| last[axis] + shift[axis] - first[axis]);
    }
    (!points.is_empty()).then_some(LoopPolygon { points, wrap })
}

/// Signed area of a closed polygon; positive for counter-clockwise order.
pub(crate) fn signed_area(polygon: &[Vec2]) -> f64 {
    cadmpeg_ir::numeric::planar::polygon_area_twice(polygon)
        .map_or(f64::NAN, cadmpeg_ir::scalar::FiniteReal::get)
        * 0.5
}

/// Winding of a face whose loops wrap around the one periodic direction of
/// its domain: `+1` when the loops leave the face on their left. The wraps of
/// all loops cancel, so the enclosed area does not depend on the period in
/// which each loop starts. `None` when a loop has no polygon, the wraps do not
/// cancel, or both directions are periodic.
pub(crate) fn band_winding(
    polygons: &[Option<LoopPolygon>],
    periods: [Option<f64>; 2],
) -> Option<f64> {
    let (around, across, period, handedness) = match periods {
        [Some(period), None] => (0, 1, period, -1.0),
        [None, Some(period)] => (1, 0, period, 1.0),
        _ => return None,
    };
    let mut wrap = 0.0;
    let mut wraps = false;
    let mut area = 0.0;
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for polygon in polygons {
        let polygon = polygon.as_ref()?;
        let first = *polygon.points.first()?;
        let end = [first[0] + polygon.wrap[0], first[1] + polygon.wrap[1]];
        let ends = polygon.points.iter().skip(1).chain([&end]);
        for (a, b) in polygon.points.iter().zip(ends) {
            area += f64::midpoint(a[across], b[across]) * (b[around] - a[around]);
            low = low.min(a[across]);
            high = high.max(a[across]);
        }
        wrap += polygon.wrap[around];
        wraps |= !polygon.closes(periods);
    }
    let decides = area.abs() > BAND_AREA_FLOOR * period * (high - low);
    (wraps && wrap.abs() < period / 2.0 && decides).then(|| (handedness * area).signum())
}

/// Periods of the pcurve domain `slot` of a surface (§8.19). The embedded
/// B-spline domain has no period.
pub(crate) fn domain_periods(surface: &SurfaceGeometry, slot: PcurveSlot) -> [Option<f64>; 2] {
    if slot == PcurveSlot::Secondary {
        return [None, None];
    }
    match surface {
        SurfaceGeometry::Cylinder { .. }
        | SurfaceGeometry::Cone { .. }
        | SurfaceGeometry::Sphere { .. } => [Some(TAU), None],
        SurfaceGeometry::Torus(_) => [Some(TAU), Some(TAU)],
        SurfaceGeometry::Plane { .. }
        | SurfaceGeometry::Bspline(_)
        | SurfaceGeometry::Undefined { .. } => [None, None],
    }
}

pub(crate) fn edges_along(
    orientations: &[u8],
    coedges: &[CoedgeGeometry],
    directions: &[bool],
) -> Vec<bool> {
    let derived: Vec<Option<bool>> = coedges
        .iter()
        .zip(directions)
        .map(|(coedge, forward)| {
            coedge
                .sense
                .map(|sense| *forward == (sense == Sense::Forward))
        })
        .collect();
    let chained = coedges
        .iter()
        .zip(&derived)
        .any(|(coedge, along)| along.is_none() && coedge.edge_ends.is_some())
        .then(|| edge_chain(orientations, coedges, &derived));
    derived
        .iter()
        .enumerate()
        .map(|(position, along)| {
            along
                .or_else(|| chained.as_ref()?.get(position).copied())
                .or_else(|| Some(*orientations.get(position)? == 1))
                .unwrap_or(true)
        })
        .collect()
}

fn edge_chain(
    orientations: &[u8],
    coedges: &[CoedgeGeometry],
    derived: &[Option<bool>],
) -> Vec<bool> {
    let bytes: Vec<u8> = derived
        .iter()
        .zip(orientations)
        .map(|(along, byte)| along.map_or(*byte, u8::from))
        .collect();
    let edges: Vec<CoedgeGeometry> = coedges
        .iter()
        .map(|coedge| CoedgeGeometry {
            pcurve: None,
            interval: None,
            uv_ends: None,
            ends: coedge.edge_ends,
            edge_ends: None,
            sense: None,
            residual: None,
        })
        .collect();
    let mut chain = pcurve_directions(&bytes, &edges);
    // Both directions of a chain of two edges close it.
    let ambiguous = edges.len() == 2 && edges.iter().all(|edge| edge.ends.is_some());
    let contradicted = chain
        .iter()
        .zip(derived)
        .any(|(along, known)| known.is_some_and(|known| known != *along));
    if ambiguous && contradicted {
        for along in &mut chain {
            *along = !*along;
        }
    }
    chain
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegionLoops {
    pub(crate) loops: Vec<usize>,
    pub(crate) classified: bool,
}

/// Splits the loops of one face into regions (§8.19). `inner[i]` marks loop
/// `i` as an inner loop and `polygons[i]` is its domain polygon. Each outer
/// loop bounds one region; each inner loop is a hole of the innermost outer
/// loop that contains it. A region is classified when each of its loops has
/// a polygon that closes in the domain. An inner loop that no closed outer
/// polygon contains is a region of its own and is not classified. Returns
/// `None` when `budget` runs out.
pub(crate) fn face_regions(
    inner: &[bool],
    polygons: &[Option<LoopPolygon>],
    periods: [Option<f64>; 2],
    budget: &WorkBudget,
) -> Option<Vec<RegionLoops>> {
    let outers: Vec<usize> = (0..inner.len()).filter(|loop_| !inner[*loop_]).collect();
    let holes = (0..inner.len()).filter(|loop_| inner[*loop_]);
    let closed = |loop_: usize| {
        polygons
            .get(loop_)?
            .as_ref()
            .filter(|polygon| polygon.closes(periods))
    };
    match outers.as_slice() {
        [] if inner.is_empty() => return Some(Vec::new()),
        [] => {
            return Some(vec![RegionLoops {
                loops: (0..inner.len()).collect(),
                classified: false,
            }])
        }
        [outer] => {
            return Some(vec![RegionLoops {
                loops: std::iter::once(*outer).chain(holes).collect(),
                classified: (0..inner.len()).all(|loop_| closed(loop_).is_some()),
            }])
        }
        _ => {}
    }
    let areas: Vec<f64> = outers
        .iter()
        .map(|outer| {
            closed(*outer).map_or(f64::INFINITY, |polygon| signed_area(&polygon.points).abs())
        })
        .collect();
    let mut regions: Vec<RegionLoops> = outers
        .iter()
        .map(|outer| RegionLoops {
            loops: vec![*outer],
            classified: closed(*outer).is_some(),
        })
        .collect();
    let nesting =
        cadmpeg_ir::design::regions::nesting::Nesting::try_new(inner.len(), |outer, candidate| {
            if inner[outer] || !inner[candidate] {
                return Ok(false);
            }
            let (Some(outer_poly), Some(hole_poly)) = (closed(outer), closed(candidate)) else {
                return Ok(false);
            };
            let Some(span) = planar::points_bounds(
                outer_poly
                    .points
                    .iter()
                    .copied()
                    .map(cadmpeg_ir::math::Point2::from),
            ) else {
                return Ok(false);
            };
            for &point in &hole_poly.points {
                let Some(twice) = outer_poly.points.len().checked_mul(2) else {
                    return Err(());
                };
                if !budget.charge_by(work_units(twice)) {
                    return Err(());
                }
                match planar::find_periodic_lift(
                    span,
                    cadmpeg_ir::math::Point2::from(point),
                    periods,
                    |lifted| {
                        let lifted = [lifted.u, lifted.v];
                        !on_polygon_boundary(&outer_poly.points, lifted)
                            && planar::encloses(outer_poly.points.iter().copied(), lifted)
                    },
                ) {
                    Ok(Some(_)) => return Ok(true),
                    Ok(None) => {}
                    Err(_) => return Err(()),
                }
            }
            Ok(false)
        })
        .ok()?;
    let mut ranks: Vec<usize> = (0..outers.len()).collect();
    for hole in holes {
        let around = nesting.around(hole);
        let Ok(found) = Nesting::nearest_owner(
            &mut ranks,
            |&rank| areas[rank],
            |&rank| Ok::<_, Infallible>(around.contains(&outers[rank]).then_some(())),
        );
        let owner = found.map(|(&rank, ())| rank);
        match owner.and_then(|rank| regions.get_mut(rank)) {
            Some(region) => region.loops.push(hole),
            None => regions.push(RegionLoops {
                loops: vec![hole],
                classified: false,
            }),
        }
    }
    Some(regions)
}

fn on_polygon_boundary(polygon: &[Vec2], point: Vec2) -> bool {
    let p = cadmpeg_ir::math::Point2::new(point[0], point[1]);
    polygon.iter().enumerate().any(|(i, a)| {
        let next = match i.checked_add(1) {
            Some(next_pos) if next_pos < polygon.len() => next_pos,
            _ => 0,
        };
        let b = polygon[next];
        point[0] >= a[0].min(b[0])
            && point[0] <= a[0].max(b[0])
            && point[1] >= a[1].min(b[1])
            && point[1] <= a[1].max(b[1])
            && planar::orientation(
                cadmpeg_ir::math::Point2::new(a[0], a[1]),
                cadmpeg_ir::math::Point2::new(b[0], b[1]),
                p,
            ) == Some(std::cmp::Ordering::Equal)
    })
}

pub(crate) fn encloses(
    polygon: &[Vec2],
    point: Vec2,
    periods: [Option<f64>; 2],
) -> Result<bool, cadmpeg_ir::math::period::LiftError> {
    planar::encloses_periodic(polygon, point, periods)
}

#[cfg(test)]
mod tests;
