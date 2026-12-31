// SPDX-License-Identifier: Apache-2.0
//! Face regions, vertices, and face sides of one exact stream (§8.18 to
//! §8.20).
//!
//! The stream stores no face side. [`resolve`] chooses, per face, whether
//! the neutral loops run with or against the stored order, so that the two
//! uses of every shared edge, and of every pair of coincident unshared
//! edges, run opposite ways. It then turns each component with few open
//! edges outward by a vote of its extreme points along the six axis
//! directions, and a component inside the material of another one inward. The
//! winding of a face's outer loop in its pcurve domain relates the loop
//! direction to the domain normal.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::regions::nesting::Nesting;
use cadmpeg_ir::disjoint_set;
use cadmpeg_ir::eval::end_order::{
    clamped_edge_tolerance, sense_from_arc_length, EndMisses, EndOrder,
};
use cadmpeg_ir::geometry::nurbs::sides::side_extent;
use cadmpeg_ir::math::array::{cross, distance, dot, norm, scale, sub};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::interpolate;
use cadmpeg_ir::topology::shell_volume::{mean_and_spread, turn_about};
use cadmpeg_ir::topology::Sense;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;

use super::eval::nearest_point_work;
use super::model::{CurveGeometry, ExactModel, Face, Vec2, Vec3};
use super::resolve::{
    band_winding, closure_gap, coedge_geometry, domain_periods, domain_point, edges_along,
    encloses, face_regions, face_slot, loop_polygon, pcurve_directions, signed_area,
    CoedgeGeometry, LoopPolygon, PcurveSlot, RegionLoops,
};
use crate::tolerance::ENDPOINT_TOLERANCE;

const VERTEX_JOIN_TOLERANCE: f64 = 1.0e-3;
const NORMAL_STEP: f64 = 1.0e-6;
const INTERIOR_SAMPLES: usize = 6;
const COLLAPSE_SAMPLES: usize = 8;
/// Cells of a face region along each domain axis for the enclosure test.
const ENCLOSURE_CELLS: usize = 24;
const INSIDE_TURN: f64 = 0.5;
const OPEN_CLASS_DIVISOR: usize = 4;
const SIDE_DECISION: f64 = 0.1;
const PARTIAL_WINDING_FLOOR: f64 = 1.0e-6;
// resource-cap: MAX_TOPOLOGY_WORK = 4
pub(crate) const MAX_TOPOLOGY_WORK: usize = 1 << 24;
const TOPOLOGY_WORK_PER_RECORD: usize = 1 << 10;
const PARTNER_FRACTIONS: [f64; 3] = [0.25, 0.5, 0.75];
const ARC_LENGTH_DIVISIONS: usize = 12;

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LoopTopology {
    pub(crate) index: usize,
    pub(crate) coedges: Vec<CoedgeGeometry>,
    pub(crate) directions: Vec<bool>,
    pub(crate) along: Vec<bool>,
    pub(crate) gap: Option<f64>,
    pub(crate) polygon: Option<LoopPolygon>,
}

/// Origin of the winding of a face (§8.19).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindingSource {
    /// A whole outer loop or a periodic band gives it.
    Loops,
    /// A part of an outer loop gives it, or it is assumed.
    Estimate,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FaceTopology {
    pub(crate) slot: Option<PcurveSlot>,
    pub(crate) periods: [Option<f64>; 2],
    pub(crate) loops: Vec<LoopTopology>,
    pub(crate) regions: Vec<RegionLoops>,
    pub(crate) winding: f64,
    pub(crate) winding_source: WindingSource,
    pub(crate) reversed: bool,
    pub(crate) side_derived: bool,
    pub(crate) nesting_exhausted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EndSlots {
    pub(crate) start: usize,
    pub(crate) end: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Topology {
    pub(crate) faces: Vec<FaceTopology>,
    pub(crate) slot_vertex: Vec<usize>,
    pub(crate) vertices: Vec<Vec3>,
    pub(crate) unplaced: BTreeSet<usize>,
    pub(crate) vertex_spread: Vec<f64>,
    pub(crate) free_slots: BTreeMap<(usize, usize), usize>,
    pub(crate) singular_edges: BTreeSet<usize>,
    pub(crate) split_junctions: usize,
    pub(crate) side_conflicts: usize,
    pub(crate) work_exhausted: usize,
    /// Coincident partner of each single-use edge that one model edge stores
    /// once per use (§8.20): the edge with the smaller index that the class
    /// is written as, and whether both edges run the same way.
    pub(crate) partners: BTreeMap<usize, (usize, bool)>,
    /// Paired edges that also coincide with another edge.
    pub(crate) contested_partners: usize,
    /// Each face of a closed shell that lies inside the material of another
    /// closed shell, with one face of that shell (§8.20).
    pub(crate) voids: BTreeMap<usize, usize>,
}

impl Topology {
    pub(crate) fn written_edge(&self, edge: usize) -> (usize, bool) {
        self.partners.get(&edge).copied().unwrap_or((edge, true))
    }

    pub(crate) fn end_slots(
        &self,
        model: &ExactModel,
        loop_index: usize,
        position: usize,
        along: bool,
    ) -> Option<EndSlots> {
        let coedge = model.loops.get(loop_index)?.coedges.get(position)?;
        let (first, second) = match coedge.edge {
            Some(edge) => (edge.checked_mul(2)?, edge.checked_mul(2)?.checked_add(1)?),
            None => {
                let base = *self.free_slots.get(&(loop_index, position))?;
                (base, base.checked_add(1)?)
            }
        };
        Some(if along {
            EndSlots {
                start: first,
                end: second,
            }
        } else {
            EndSlots {
                start: second,
                end: first,
            }
        })
    }
}

pub(crate) fn resolve(model: &ExactModel, work: usize) -> Result<Topology, CodecError> {
    let budget = WorkBudget::new(work);
    let mut faces: Vec<FaceTopology> = (0..model.faces.len())
        .map(|face| face_topology(model, face, &budget))
        .collect();
    let regions_exhausted = faces.iter().filter(|face| face.nesting_exhausted).count();
    let mut free_slots = BTreeMap::new();
    let slot_overflow = || CodecError::malformed("exact stream has too many coedge ends");
    let mut next_slot = model.edges.len().checked_mul(2).ok_or_else(slot_overflow)?;
    for (face, record) in faces.iter().zip(&model.faces) {
        for (topology, index) in face.loops.iter().zip(&record.loops) {
            for (position, coedge) in model.loops[*index].coedges.iter().enumerate() {
                if coedge.edge.is_none() {
                    free_slots.insert((topology.index, position), next_slot);
                    next_slot = next_slot.checked_add(2).ok_or_else(slot_overflow)?;
                }
            }
        }
    }
    let singular_edges: BTreeSet<usize> = model
        .faces
        .iter()
        .flat_map(|face| face.singular_uses.iter().map(|singular| singular.edge))
        .filter(|edge| {
            model
                .edges
                .get(*edge)
                .is_some_and(|record| collapsed(&record.geometry))
        })
        .collect();
    settle_curveless_edges(model, &mut faces);
    let mut topology = Topology {
        faces: Vec::new(),
        slot_vertex: Vec::new(),
        vertices: Vec::new(),
        unplaced: BTreeSet::new(),
        vertex_spread: Vec::new(),
        free_slots,
        singular_edges,
        split_junctions: 0,
        side_conflicts: 0,
        work_exhausted: regions_exhausted,
        partners: BTreeMap::new(),
        contested_partners: 0,
        voids: BTreeMap::new(),
    };
    orient(model, &mut faces, &mut topology, &budget)?;
    topology.work_exhausted = topology
        .work_exhausted
        .checked_add(usize::from(budget.exhausted()))
        .ok_or_else(|| CodecError::malformed("PVZ topology work counter overflows"))?;
    topology.faces = faces;
    join_vertices(model, &mut topology, next_slot)?;
    Ok(topology)
}

pub(crate) fn work_limit(model: &ExactModel) -> usize {
    let coedges: Option<usize> = model
        .loops
        .iter()
        .try_fold(0_usize, |sum, record| sum.checked_add(record.coedges.len()));
    let records = coedges.and_then(|coedges| {
        model
            .faces
            .len()
            .checked_add(model.loops.len())
            .and_then(|n| n.checked_add(coedges))
            .and_then(|n| n.checked_add(model.edges.len()))
    });
    records
        .and_then(|n| n.checked_mul(TOPOLOGY_WORK_PER_RECORD))
        .map_or(MAX_TOPOLOGY_WORK, |work| work.max(MAX_TOPOLOGY_WORK))
}

fn collapsed(curve: &CurveGeometry<3>) -> bool {
    let Some([low, high]) = super::eval::curve_interval(curve) else {
        return false;
    };
    let mut samples = [Point3::new(0.0, 0.0, 0.0); COLLAPSE_SAMPLES + 1];
    let last = samples.len() - 1;
    for (step, sample) in samples.iter_mut().enumerate() {
        let fraction = cadmpeg_core::convert::f64_from_index(step)
            .zip(cadmpeg_core::convert::f64_from_index(last))
            .map(|(step, last)| step / last);
        let Some([x, y, z]) = fraction
            .and_then(|fraction| interpolate(low, high, fraction))
            .and_then(|t| super::eval::curve_point(curve, t.get()))
        else {
            return false;
        };
        *sample = Point3::new(x, y, z);
    }
    side_extent(samples).is_some_and(|extent| extent <= ENDPOINT_TOLERANCE)
}

fn face_topology(model: &ExactModel, face: usize, budget: &WorkBudget) -> FaceTopology {
    let record = &model.faces[face];
    let slot = face_slot(model, face);
    let periods = slot.map_or([None, None], |slot| {
        domain_periods(&record.surface.geometry, slot)
    });
    let loops: Vec<LoopTopology> = record
        .loops
        .iter()
        .map(|index| {
            let coedges = coedge_geometry(model, *index, slot);
            let orientations: Vec<u8> = model.loops[*index]
                .coedges
                .iter()
                .map(|coedge| coedge.orientation)
                .collect();
            let directions = pcurve_directions(&orientations, &coedges);
            let along = edges_along(&orientations, &coedges, &directions);
            let gap = closure_gap(&coedges, &directions);
            let polygon = loop_polygon(model, &coedges, &directions, periods);
            LoopTopology {
                index: *index,
                coedges,
                directions,
                along,
                gap,
                polygon,
            }
        })
        .collect();
    let inner: Vec<bool> = record
        .loops
        .iter()
        .map(|index| model.loops[*index].inner)
        .collect();
    let polygons: Vec<Option<LoopPolygon>> = loops
        .iter()
        .map(|topology| topology.polygon.clone())
        .collect();
    let nested = face_regions(&inner, &polygons, periods, budget);
    let nesting_exhausted = nested.is_none();
    let regions = nested.unwrap_or_else(|| {
        vec![RegionLoops {
            loops: (0..inner.len()).collect(),
            classified: false,
        }]
    });
    let side_of = |polygon: &LoopPolygon| {
        if signed_area(&polygon.points) < 0.0 {
            -1.0
        } else {
            1.0
        }
    };
    let outers = || {
        loops
            .iter()
            .zip(&inner)
            .filter(|(_, inner)| !**inner)
            .map(|(topology, _)| topology)
    };
    let read = regions
        .iter()
        .find(|region| region.classified)
        .and_then(|region| loops.get(*region.loops.first()?)?.polygon.as_ref())
        .map(side_of)
        .or_else(|| band_winding(&polygons, periods))
        .or_else(|| {
            outers()
                .filter_map(|topology| topology.polygon.as_ref())
                .find(|polygon| polygon.closes(periods))
                .map(side_of)
        });
    let winding_source = if read.is_some() {
        WindingSource::Loops
    } else {
        WindingSource::Estimate
    };
    let winding = read
        .or_else(|| outers().find_map(|topology| partial_winding(model, topology, periods)))
        .unwrap_or(1.0);
    FaceTopology {
        slot,
        periods,
        loops,
        regions,
        winding,
        winding_source,
        reversed: false,
        side_derived: false,
        nesting_exhausted,
    }
}

fn partial_winding(
    model: &ExactModel,
    topology: &LoopTopology,
    periods: [Option<f64>; 2],
) -> Option<f64> {
    let (coedges, directions): (Vec<CoedgeGeometry>, Vec<bool>) = topology
        .coedges
        .iter()
        .zip(&topology.directions)
        .filter(|(coedge, _)| coedge.interval.is_some() && coedge.uv_ends.is_some())
        .map(|(coedge, forward)| (coedge.clone(), *forward))
        .unzip();
    let polygon = loop_polygon(model, &coedges, &directions, periods)?;
    if !polygon.closes(periods) {
        return None;
    }
    let first = *polygon.points.first()?;
    let extent = polygon
        .points
        .iter()
        .map(|point| (point[0] - first[0]).hypot(point[1] - first[1]))
        .fold(0.0, f64::max);
    let area = signed_area(&polygon.points);
    (area.abs() > PARTIAL_WINDING_FLOOR * extent * extent).then(|| area.signum())
}

fn settle_curveless_edges(model: &ExactModel, faces: &mut [FaceTopology]) {
    let mut settled: BTreeMap<usize, [Vec3; 2]> = BTreeMap::new();
    for topology in faces.iter_mut().flat_map(|face| face.loops.iter_mut()) {
        let Some(record) = model.loops.get(topology.index) else {
            continue;
        };
        for (((coedge, geometry), forward), along) in record
            .coedges
            .iter()
            .zip(&topology.coedges)
            .zip(&topology.directions)
            .zip(&mut topology.along)
        {
            let (Some(edge), None, Some([first, last])) =
                (coedge.edge, geometry.edge_ends, geometry.ends)
            else {
                continue;
            };
            let [start, end] = if *forward {
                [first, last]
            } else {
                [last, first]
            };
            let Some([edge_start, edge_end]) = settled.get(&edge).copied() else {
                settled.insert(edge, if *along { [start, end] } else { [end, start] });
                continue;
            };
            let with = distance(start, edge_start).max(distance(end, edge_end));
            let against = distance(start, edge_end).max(distance(end, edge_start));
            if with.max(against) > ENDPOINT_TOLERANCE && with.total_cmp(&against).is_ne() {
                *along = with < against;
            }
        }
    }
}

fn edge_uses(model: &ExactModel, faces: &[FaceTopology]) -> Vec<Vec<(usize, bool)>> {
    let mut uses = vec![Vec::new(); model.edges.len()];
    for (face, topology) in faces.iter().enumerate() {
        for loop_topology in &topology.loops {
            let record = &model.loops[loop_topology.index];
            for (coedge, along) in record.coedges.iter().zip(&loop_topology.along) {
                if let Some(list) = coedge.edge.and_then(|edge| uses.get_mut(edge)) {
                    list.push((face, *along));
                }
            }
        }
    }
    uses
}

fn class_uses(
    uses: &[Vec<(usize, bool)>],
    partners: &BTreeMap<usize, (usize, bool)>,
) -> Vec<Vec<(usize, bool)>> {
    let mut classes = uses.to_vec();
    for (edge, (class, same)) in partners {
        let moved = std::mem::take(&mut classes[*edge]);
        classes[*class].extend(
            moved
                .into_iter()
                .map(|(face, along)| (face, along == *same)),
        );
    }
    classes
}

struct EdgeShape {
    ends: [Vec3; 2],
    interior: Vec<Vec3>,
    samples: Vec<Point3>,
    length: f64,
    interval: Vec2,
}

impl EdgeShape {
    fn of(curve: &CurveGeometry<3>) -> Option<Self> {
        let [low, high] = super::eval::curve_interval(curve)?;
        let at = |fraction: f64| super::eval::curve_point(curve, low + (high - low) * fraction);
        let interior = PARTNER_FRACTIONS
            .iter()
            .map(|fraction| at(*fraction))
            .collect::<Option<Vec<Vec3>>>()?;
        let ends = [at(0.0)?, at(1.0)?];
        let samples = match curve {
            CurveGeometry::Line { .. } => Vec::new(),
            CurveGeometry::Bspline(bspline) => {
                let mut breaks = vec![low];
                for knot in bspline
                    .knots
                    .iter()
                    .copied()
                    .filter(|knot| *knot > low && *knot < high)
                {
                    if breaks.last().is_some_and(|prev| knot > *prev) {
                        breaks.push(knot);
                    }
                }
                breaks.push(high);
                let span_count = breaks.len().checked_sub(1)?;
                let per_span = ARC_LENGTH_DIVISIONS
                    .checked_sub(1)?
                    .checked_div(span_count)?
                    .checked_add(1)?;
                let mut params = Vec::new();
                for pair in breaks.windows(2) {
                    let (a, b) = (pair[0], pair[1]);
                    for step in 0..per_span {
                        let fraction = f64::from(u32::try_from(step).ok()?)
                            / f64::from(u32::try_from(per_span).ok()?);
                        params.push(a + (b - a) * fraction);
                    }
                }
                params.push(high);
                params
                    .into_iter()
                    .map(|t| super::eval::curve_point(curve, t).map(Point3::from))
                    .collect::<Option<Vec<Point3>>>()?
            }
            _ => (0..=ARC_LENGTH_DIVISIONS)
                .map(|step| {
                    let fraction = f64::from(u32::try_from(step).ok()?)
                        / f64::from(u32::try_from(ARC_LENGTH_DIVISIONS).ok()?);
                    at(fraction).map(Point3::from)
                })
                .collect::<Option<Vec<Point3>>>()?,
        };
        let length: f64 = if samples.is_empty() {
            distance(ends[0], ends[1])
        } else {
            samples
                .windows(2)
                .map(|pair| pair[0].distance(pair[1]))
                .sum()
        };
        let finite = ends
            .iter()
            .chain(&interior)
            .all(|point| point.iter().all(|value| value.is_finite()))
            && length.is_finite();
        finite.then_some(Self {
            ends,
            interior,
            samples,
            length,
            interval: [low, high],
        })
    }
}

fn coincidence_gap(
    model: &ExactModel,
    (edge, shape): (usize, &EdgeShape),
    (other, other_shape): (usize, &EdgeShape),
    tolerance: f64,
) -> Option<f64> {
    let gaps = |points: &[Vec3], curve: usize, interval: Vec2| {
        points.iter().try_fold(0.0_f64, |worst, point| {
            let gap =
                super::eval::nearest_distance(&model.edges[curve].geometry, interval, *point)?;
            (gap <= tolerance).then_some(worst.max(gap))
        })
    };
    Some(
        gaps(&shape.interior, other, other_shape.interval)?.max(gaps(
            &other_shape.interior,
            edge,
            shape.interval,
        )?),
    )
}

/// Pairs each edge that has one coedge use, is not a point, and is not a
/// collapsed singular edge with a coincident edge of the same kind (§8.20):
/// both ends meet within the endpoint tolerance and the interior samples of
/// each lie on the other. Pairs are taken in order
/// of their largest sample distance, so an edge pairs with the nearest of
/// several coincident edges. The value is the partner with the smaller index
/// and whether both edges run the same way. The count is that of the paired
/// edges that coincide with a further edge. The candidate tests are charged
/// to `budget`; the search stops when it runs out.
fn coincident_partners(
    model: &ExactModel,
    uses: &[Vec<(usize, bool)>],
    singular: &BTreeSet<usize>,
    budget: &WorkBudget,
) -> (BTreeMap<usize, (usize, bool)>, usize) {
    let mut shapes = Vec::new();
    for (edge, list) in uses.iter().enumerate() {
        let geometry = &model.edges[edge].geometry;
        if list.len() != 1
            || singular.contains(&edge)
            || matches!(geometry, CurveGeometry::Point(_))
        {
            continue;
        }
        if let Some(shape) = EdgeShape::of(geometry) {
            shapes.push((edge, shape));
        }
    }
    let starts =
        PointGrid::<Vec3, 3>::of(ENDPOINT_TOLERANCE, shapes.iter().map(|(_, it)| it.ends[0]));
    let mut candidates: Vec<(f64, usize, usize, bool)> = Vec::new();
    'edges: for (number, (edge, shape)) in shapes.iter().enumerate() {
        let [start, end] = shape.ends;
        let near = [start, end].map(|point| starts.near(point));
        let near = near.iter().flatten().copied().collect::<BTreeSet<_>>();
        let Some(start_later) = number.checked_add(1) else {
            break 'edges;
        };
        for later in near.range(start_later..) {
            if !budget.charge() {
                break 'edges;
            }
            let (other, other_shape) = &shapes[*later];
            let tolerance =
                clamped_edge_tolerance(ENDPOINT_TOLERANCE, shape.length, other_shape.length);
            let misses = EndMisses::new(
                shape.ends.map(Point3::from),
                other_shape.ends.map(Point3::from),
            );
            let same = match misses.within(tolerance) {
                None => continue,
                Some(EndOrder::Along) => true,
                Some(EndOrder::Against) => false,
                Some(EndOrder::Either) => {
                    sense_from_arc_length(
                        &shape.samples,
                        shape.length,
                        &other_shape.samples,
                        other_shape.length,
                        ARC_LENGTH_DIVISIONS,
                    ) != Some(Sense::Reversed)
                }
            };
            let matched = if same {
                shape
                    .interior
                    .iter()
                    .zip(other_shape.interior.iter())
                    .map(|(a, b)| distance(*a, *b))
                    .fold(0.0_f64, f64::max)
            } else {
                shape
                    .interior
                    .iter()
                    .zip(other_shape.interior.iter().rev())
                    .map(|(a, b)| distance(*a, *b))
                    .fold(0.0_f64, f64::max)
            };
            let gap = if matched <= tolerance {
                matched
            } else {
                // The searches from the samples of both curves, scaled by knot spans.
                let Some(work) = nearest_point_work(&model.edges[*edge].geometry, shape.interval)
                    .zip(nearest_point_work(
                        &model.edges[*other].geometry,
                        other_shape.interval,
                    ))
                    .and_then(|(a, b)| a.checked_add(b))
                    .and_then(|sum| sum.checked_mul(PARTNER_FRACTIONS.len()))
                else {
                    break 'edges;
                };
                if !budget.charge_by(work) {
                    break 'edges;
                }
                let Some(gap) =
                    coincidence_gap(model, (*edge, shape), (*other, other_shape), tolerance)
                else {
                    continue;
                };
                gap
            };
            let ends = if same { misses.along } else { misses.against };
            candidates.push((gap.max(ends), *edge, *other, same));
        }
    }
    candidates.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let rivals = cadmpeg_core::decode::repeated_keys(
        candidates
            .iter()
            .flat_map(|(_, edge, other, _)| [*edge, *other]),
    );
    let mut paired = BTreeSet::new();
    let mut partners = BTreeMap::new();
    for (_, edge, other, same) in candidates {
        if paired.contains(&edge) || paired.contains(&other) {
            continue;
        }
        paired.insert(edge);
        paired.insert(other);
        partners.insert(other, (edge, same));
    }
    let contested = paired.intersection(&rivals).count();
    (partners, contested)
}

fn orient(
    model: &ExactModel,
    faces: &mut [FaceTopology],
    topology: &mut Topology,
    budget: &WorkBudget,
) -> Result<(), CodecError> {
    let singular = &topology.singular_edges;
    let uses = edge_uses(model, faces);
    let shared = uses
        .iter()
        .filter_map(|list| disjoint_set::opposed_pair(list.iter().copied()));
    let stated: Vec<Option<bool>> = faces.iter().map(|face| Some(face.reversed)).collect();
    let components = disjoint_set::flips(&stated, shared);
    let (partners, contested) = coincident_partners(model, &uses, singular, budget);
    let linked = partners.iter().filter_map(|(edge, (class, same))| {
        let ([(a, along_a)], [(b, along_b)]) = (uses[*class].as_slice(), uses[*edge].as_slice())
        else {
            return None;
        };
        // A partner of the opposite direction counts its use the other way.
        let pair = [(*a, *along_a), (*b, *along_b == *same)];
        let (a, b, apart) = disjoint_set::opposed_pair(pair)?;
        let (left, right) = (components.groups[a], components.groups[b]);
        (left != right).then_some((
            left,
            right,
            apart != (components.flipped[a] != components.flipped[b]),
        ))
    });
    let bodies = disjoint_set::flips(&vec![None; faces.len()], linked);
    let group_of = |face: usize| bodies.groups[components.groups[face]];
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); faces.len()];
    for (index, face) in faces.iter_mut().enumerate() {
        face.reversed = components.flipped[index] != bodies.flipped[components.groups[index]];
        members[group_of(index)].push(index);
    }
    let classes = class_uses(&uses, &partners);
    let mut closed_classes = vec![0_usize; faces.len()];
    let mut open_classes = closed_classes.clone();
    for (edge, list) in classes.iter().enumerate() {
        if singular.contains(&edge) {
            continue;
        }
        let owners: BTreeSet<usize> = list.iter().map(|(face, _)| group_of(*face)).collect();
        for owner in &owners {
            let balanced = owners.len() == 1 && {
                let mut balance = cadmpeg_ir::topology::edge_balance::EdgeBalance::default();
                for &(face, along) in list {
                    balance.add(
                        (),
                        if along == faces[face].reversed {
                            Sense::Reversed
                        } else {
                            Sense::Forward
                        },
                    );
                }
                balance.closes() == Some(true)
            };
            if balanced {
                closed_classes[*owner] = closed_classes[*owner]
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PVZ closed edge counter overflows"))?;
            } else {
                open_classes[*owner] = open_classes[*owner]
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PVZ open edge counter overflows"))?;
            }
        }
    }
    let edgeless = |face: &usize| {
        let mut loops = faces[*face].loops.iter();
        loops.any(|it| {
            let mut coedges = model.loops[it.index].coedges.iter();
            coedges.any(|coedge| coedge.edge.is_none())
        })
    };
    let closed: Vec<bool> = members
        .iter()
        .zip(&open_classes)
        .map(|(group_faces, open)| *open == 0 && !group_faces.iter().any(edgeless))
        .collect();
    let mut enclosing = Vec::new();
    for (group, group_faces) in members.iter().enumerate() {
        let total_classes = closed_classes[group].checked_add(open_classes[group]);
        let encloses = closed_classes[group] > 0
            && open_classes[group]
                .checked_mul(OPEN_CLASS_DIVISOR)
                .zip(total_classes)
                .is_some_and(|(open, total)| open <= total);
        if !encloses {
            continue;
        }
        let samples = shell_samples(model, faces, group_faces);
        if let Some(outward) = outward(model, faces, &samples) {
            for face in group_faces {
                if !outward {
                    faces[*face].reversed = !faces[*face].reversed;
                }
                faces[*face].side_derived = faces[*face].winding_source == WindingSource::Loops;
            }
            if closed[group] {
                enclosing.extend(Extent::of(&samples).map(|extent| (group_faces, extent)));
            }
        }
    }
    topology.side_conflicts = components.conflicts.len();
    topology.partners = partners;
    topology.contested_partners = contested;
    let nesting = shell_nesting(model, faces, &enclosing, budget);
    for (inner, (group_faces, _)) in enclosing.iter().enumerate() {
        let Some(exterior) = nesting
            .parent(inner)
            .filter(|_| !nesting.around(inner).len().is_multiple_of(2))
        else {
            continue;
        };
        for face in *group_faces {
            faces[*face].reversed = !faces[*face].reversed;
            topology.voids.insert(*face, enclosing[exterior].0[0]);
        }
    }
    Ok(())
}

struct Extent {
    low: Vec3,
    high: Vec3,
    /// The sample of the shell nearest to the middle of its extent.
    inmost: Vec3,
}

impl Extent {
    fn of(samples: &[FaceSample]) -> Option<Self> {
        let first = samples.first()?.point;
        let (low, high) = samples.iter().fold((first, first), |(low, high), sample| {
            (
                std::array::from_fn(|axis| low[axis].min(sample.point[axis])),
                std::array::from_fn(|axis| high[axis].max(sample.point[axis])),
            )
        });
        let middle = middle(low, high);
        let inmost = samples
            .iter()
            .map(|sample| sample.point)
            .min_by(|a, b| distance(*a, middle).total_cmp(&distance(*b, middle)))?;
        Some(Self { low, high, inmost })
    }

    fn holds(&self, point: Vec3) -> bool {
        (0..3).all(|axis| self.low[axis] <= point[axis] && point[axis] <= self.high[axis])
    }
}

fn middle<const N: usize>(low: [f64; N], high: [f64; N]) -> [f64; N] {
    std::array::from_fn(|axis| f64::midpoint(low[axis], high[axis]))
}

/// Which closed shells lie inside which others (§8.20). When `budget` runs
/// out, the shells that are not yet tested hold none.
fn shell_nesting(
    model: &ExactModel,
    faces: &[FaceTopology],
    shells: &[(&Vec<usize>, Extent)],
    budget: &WorkBudget,
) -> Nesting {
    let held: Vec<BTreeSet<usize>> = shells
        .iter()
        .enumerate()
        .map(|(outer, (group_faces, extent))| {
            let mut near: Vec<(usize, Vec3, f64)> = shells
                .iter()
                .enumerate()
                .filter(|(inner, (_, other))| {
                    *inner != outer && extent.holds(middle(other.low, other.high))
                })
                .map(|(inner, (_, other))| (inner, other.inmost, 0.0))
                .collect();
            let Some(work) = near
                .len()
                .checked_add(1)
                .and_then(|count| ENCLOSURE_CELLS.checked_mul(count))
                .and_then(|row| ENCLOSURE_CELLS.checked_mul(row))
            else {
                return BTreeSet::new();
            };
            for face in *group_faces {
                if near.is_empty() || !budget.charge_by(work) {
                    return BTreeSet::new();
                }
                add_face_turns(&model.faces[*face], &faces[*face], &mut near);
            }
            near.into_iter()
                .filter(|(_, _, turns)| *turns > INSIDE_TURN)
                .map(|(inner, _, _)| inner)
                .collect()
        })
        .collect();
    Nesting::new(shells.len(), |outer, inner| held[outer].contains(&inner))
}

/// Adds the turns of the cells of one face about each point of `near`. A cell
/// counts when its middle lies in a region of the face.
fn add_face_turns(record: &Face, face: &FaceTopology, near: &mut [(usize, Vec3, f64)]) {
    let Some(slot) = face.slot else {
        return;
    };
    let side = face.side();
    let classified: Vec<&RegionLoops> = face.classified_regions().collect();
    let fields: Vec<(Option<&RegionLoops>, [Vec2; 2])> = if classified.is_empty() {
        let polygons = face.loops.iter().filter_map(|loop_| loop_.polygon.as_ref());
        domain_box(polygons)
            .map(|field| (None, field))
            .into_iter()
            .collect()
    } else {
        classified
            .into_iter()
            .filter_map(|region| Some((Some(region), domain_box(face.outer_polygon(region))?)))
            .collect()
    };
    for (region, field) in fields {
        let row = |line: usize| -> Vec<Option<Vec3>> {
            (0..=ENCLOSURE_CELLS)
                .map(|column| {
                    domain_point(
                        record,
                        slot,
                        grid_point(field, [column, line], ENCLOSURE_CELLS),
                    )
                })
                .collect()
        };
        let mut below = row(0);
        for line in 0..ENCLOSURE_CELLS {
            let Some(next_line) = line.checked_add(1) else {
                break;
            };
            let above = row(next_line);
            for column in 0..ENCLOSURE_CELLS {
                let Some(next_column) = column.checked_add(1) else {
                    break;
                };
                let centre = middle(
                    grid_point(field, [column, line], ENCLOSURE_CELLS),
                    grid_point(field, [next_column, next_line], ENCLOSURE_CELLS),
                );
                let (Some(a), Some(b), Some(c), Some(d)) = (
                    below[column],
                    below[next_column],
                    above[next_column],
                    above[column],
                ) else {
                    continue;
                };
                if region.is_some_and(|region| !face.region_holds(region, centre)) {
                    continue;
                }
                for (_, point, turns) in near.iter_mut() {
                    for triangle in [[a, b, c], [a, c, d]] {
                        *turns += side * turn_about(triangle.map(Point3::from), (*point).into());
                    }
                }
            }
            below = above;
        }
    }
}

fn grid_point([low, high]: [Vec2; 2], at: [usize; 2], cells: usize) -> Vec2 {
    std::array::from_fn(|axis| {
        let fraction = cadmpeg_core::convert::f64_from_index(at[axis]).unwrap_or(0.0)
            / cadmpeg_core::convert::f64_from_index(cells).unwrap_or(1.0);
        low[axis] + (high[axis] - low[axis]) * fraction
    })
}

fn domain_box<'a>(polygons: impl IntoIterator<Item = &'a LoopPolygon>) -> Option<[Vec2; 2]> {
    let mut points = polygons.into_iter().flat_map(|polygon| &polygon.points);
    let first = *points.next()?;
    Some(points.fold([first, first], |[low, high], point| {
        [
            [low[0].min(point[0]), low[1].min(point[1])],
            [high[0].max(point[0]), high[1].max(point[1])],
        ]
    }))
}

impl FaceTopology {
    /// The sign of the outward normal against the domain normal.
    fn side(&self) -> f64 {
        if self.reversed {
            -self.winding
        } else {
            self.winding
        }
    }

    fn classified_regions(&self) -> impl Iterator<Item = &RegionLoops> {
        self.regions.iter().filter(|region| region.classified)
    }

    fn outer_polygon(&self, region: &RegionLoops) -> Option<&LoopPolygon> {
        self.loops.get(*region.loops.first()?)?.polygon.as_ref()
    }

    fn region_holds(&self, region: &RegionLoops, point: Vec2) -> bool {
        region.loops.iter().enumerate().all(|(rank, position)| {
            self.loops
                .get(*position)
                .and_then(|loop_| loop_.polygon.as_ref())
                .is_none_or(|polygon| {
                    encloses(&polygon.points, point, self.periods) == Ok(rank == 0)
                })
        })
    }
}

pub(crate) fn domain_normal(
    model: &ExactModel,
    face: usize,
    slot: PcurveSlot,
    uv: Vec2,
) -> Option<Vec3> {
    let record = model.faces.get(face)?;
    let step = |value: f64| NORMAL_STEP * value.abs().max(1.0);
    let [u, v] = uv;
    let du = sub(
        domain_point(record, slot, [u + step(u), v])?,
        domain_point(record, slot, [u - step(u), v])?,
    );
    let dv = sub(
        domain_point(record, slot, [u, v + step(v)])?,
        domain_point(record, slot, [u, v - step(v)])?,
    );
    let normal = cross(du, dv);
    let length = norm(normal);
    (length > 0.0 && length.is_finite()).then(|| scale(normal, length.recip()))
}

fn face_samples(face: &FaceTopology) -> Vec<Vec2> {
    let mut samples = Vec::new();
    for topology in &face.loops {
        if let Some(polygon) = &topology.polygon {
            samples.extend(polygon.points.iter().copied());
        }
    }
    for region in face.classified_regions() {
        let Some(field) = domain_box(face.outer_polygon(region)) else {
            continue;
        };
        for i in 1..INTERIOR_SAMPLES {
            for j in 1..INTERIOR_SAMPLES {
                let point = grid_point(field, [i, j], INTERIOR_SAMPLES);
                if face.region_holds(region, point) {
                    samples.push(point);
                }
            }
        }
    }
    samples
}

struct FaceSample {
    face: usize,
    slot: PcurveSlot,
    uv: Vec2,
    point: Vec3,
}

fn shell_samples(model: &ExactModel, faces: &[FaceTopology], shell: &[usize]) -> Vec<FaceSample> {
    let mut samples = Vec::new();
    for &face in shell {
        let Some(slot) = faces[face].slot else {
            continue;
        };
        samples.extend(face_samples(&faces[face]).into_iter().filter_map(|uv| {
            Some(FaceSample {
                face,
                slot,
                uv,
                point: domain_point(&model.faces[face], slot, uv)?,
            })
        }));
    }
    samples
}

const SIDE_DIRECTIONS: [Vec3; 6] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

fn outward(model: &ExactModel, faces: &[FaceTopology], samples: &[FaceSample]) -> Option<bool> {
    let votes = side_votes(model, faces, samples);
    let outward = votes.iter().filter(|vote| **vote == Some(true)).count();
    let inward = votes.iter().filter(|vote| **vote == Some(false)).count();
    match outward.cmp(&inward) {
        std::cmp::Ordering::Greater => Some(true),
        std::cmp::Ordering::Less => Some(false),
        std::cmp::Ordering::Equal => None,
    }
}

fn side_votes(
    model: &ExactModel,
    faces: &[FaceTopology],
    samples: &[FaceSample],
) -> [Option<bool>; 6] {
    SIDE_DIRECTIONS.map(|direction| {
        let top = samples
            .iter()
            .map(|sample| dot(sample.point, direction))
            .fold(f64::NEG_INFINITY, f64::max);
        let mut decision: Option<(f64, bool)> = None;
        for sample in samples {
            if top - dot(sample.point, direction) > ENDPOINT_TOLERANCE {
                continue;
            }
            let Some(normal) = domain_normal(model, sample.face, sample.slot, sample.uv) else {
                continue;
            };
            let along = dot(scale(normal, faces[sample.face].side()), direction);
            if decision.is_none_or(|(magnitude, _)| along.abs() > magnitude) {
                decision = Some((along.abs(), along > 0.0));
            }
        }
        decision
            .filter(|(magnitude, _)| *magnitude >= SIDE_DECISION)
            .map(|(_, outward)| outward)
    })
}

/// Joins coedge ends into vertices (§8.20). A vertex lies at the mean of the
/// edge curve ends it joins. When no edge at the vertex has a curve that
/// evaluates, it lies at the mean of the pcurve images of the coedge ends.
fn join_vertices(
    model: &ExactModel,
    topology: &mut Topology,
    slots: usize,
) -> Result<(), CodecError> {
    let slot_pair = |edge: usize| -> Result<(usize, usize), CodecError> {
        let first = edge
            .checked_mul(2)
            .ok_or_else(|| CodecError::malformed("PVZ edge vertex slot overflows"))?;
        let second = first
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("PVZ edge vertex slot overflows"))?;
        Ok((first, second))
    };
    let mut parent: Vec<usize> = (0..slots).collect();
    let mut points: Vec<Option<Vec3>> = vec![None; parent.len()];
    for (edge, record) in model.edges.iter().enumerate() {
        if let Some([start, end]) = super::eval::curve_ends(&record.geometry) {
            let (first, second) = slot_pair(edge)?;
            points[first] = Some(start);
            points[second] = Some(end);
        }
    }
    let loops: BTreeMap<usize, &LoopTopology> = topology
        .faces
        .iter()
        .flat_map(|face| face.loops.iter())
        .map(|loop_| (loop_.index, loop_))
        .collect();
    for ((loop_index, position), base) in &topology.free_slots {
        let ends = loops
            .get(loop_index)
            .and_then(|loop_| loop_.coedges.get(*position)?.ends);
        if let Some([start, end]) = ends {
            let second = base
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PVZ free vertex slot overflows"))?;
            points[*base] = Some(start);
            points[second] = Some(end);
        }
    }
    for edge in &topology.singular_edges {
        let (first, second) = slot_pair(*edge)?;
        disjoint_set::union_to_least(&mut parent, first, second);
    }
    for (edge, (class, same)) in &topology.partners {
        let (edge_start, edge_end) = slot_pair(*edge)?;
        let (class_first, class_second) = slot_pair(*class)?;
        let (start, end) = if *same {
            (class_first, class_second)
        } else {
            (class_second, class_first)
        };
        disjoint_set::union_to_least(&mut parent, edge_start, start);
        disjoint_set::union_to_least(&mut parent, edge_end, end);
    }
    let mut split = 0_usize;
    let mut images: Vec<Option<Vec3>> = vec![None; parent.len()];
    for face in &topology.faces {
        for loop_ in &face.loops {
            let count = loop_.along.len();
            for position in 0..count {
                if let (Some(slots), Some([first, last]), Some(forward)) = (
                    topology.end_slots(model, loop_.index, position, loop_.along[position]),
                    loop_.coedges.get(position).and_then(|coedge| coedge.ends),
                    loop_.directions.get(position),
                ) {
                    let (start, end) = if *forward {
                        (first, last)
                    } else {
                        (last, first)
                    };
                    if let Some(image) = images.get_mut(slots.start) {
                        image.get_or_insert(start);
                    }
                    if let Some(image) = images.get_mut(slots.end) {
                        image.get_or_insert(end);
                    }
                }
                let next = match position.checked_add(1) {
                    Some(next_pos) if next_pos < count => next_pos,
                    _ => 0,
                };
                let (Some(here), Some(there)) = (
                    topology.end_slots(model, loop_.index, position, loop_.along[position]),
                    topology.end_slots(model, loop_.index, next, loop_.along[next]),
                ) else {
                    continue;
                };
                let joined = match (points[here.end], points[there.start]) {
                    (Some(a), Some(b)) => distance(a, b) <= VERTEX_JOIN_TOLERANCE,
                    _ => true,
                };
                if joined {
                    disjoint_set::union_to_least(&mut parent, here.end, there.start);
                } else {
                    split = split.checked_add(1).ok_or_else(|| {
                        CodecError::malformed("PVZ split junction count overflows")
                    })?;
                }
            }
        }
    }
    let mut vertex_of_root: Vec<Option<usize>> = vec![None; parent.len()];
    let mut slot_vertex = vec![0; parent.len()];
    let mut members: Vec<Vec<Point3>> = Vec::new();
    for slot in 0..parent.len() {
        let root = disjoint_set::root(&mut parent, slot);
        let vertex = *vertex_of_root[root].get_or_insert_with(|| {
            let index = members.len();
            members.push(Vec::new());
            index
        });
        slot_vertex[slot] = vertex;
        if let (Some(point), Some(list)) = (points[slot], members.get_mut(vertex)) {
            let [x, y, z] = point;
            list.push(Point3::new(x, y, z));
        }
    }
    let placed: Vec<bool> = members.iter().map(|list| !list.is_empty()).collect();
    for (image, vertex) in images.iter().zip(&slot_vertex) {
        if let (Some(false), Some(image), Some(list)) =
            (placed.get(*vertex), image, members.get_mut(*vertex))
        {
            let [x, y, z] = *image;
            list.push(Point3::new(x, y, z));
        }
    }
    topology.unplaced = members
        .iter()
        .enumerate()
        .filter_map(|(vertex, list)| list.is_empty().then_some(vertex))
        .collect();
    let mut positions = Vec::new();
    let mut spread = Vec::new();
    for list in &members {
        // An unplaced vertex has no point and stands at the origin.
        let (mean, farthest) = mean_and_spread(list).unwrap_or((Point3::new(0.0, 0.0, 0.0), 0.0));
        positions.push([mean.x, mean.y, mean.z]);
        spread.push(farthest);
    }
    topology.slot_vertex = slot_vertex;
    topology.vertices = positions;
    topology.vertex_spread = spread;
    topology.split_junctions = split;
    Ok(())
}

#[cfg(test)]
mod tests;
