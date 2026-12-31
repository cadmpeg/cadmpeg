// SPDX-License-Identifier: Apache-2.0
//! The source of a projection from its solved result curves.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};

use cadmpeg_core::decode::{unique_index, BudgetExhausted, WorkBudget};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::point_grid::CellGrid;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint2;

use crate::design::sketches::{SketchFrame, SketchGeometry};
use crate::history::topology_cache::BoundaryEdges;
use cadmpeg_f3d_native::history_records::face_points::VertexPositions;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;

const EPS_RESULT_MATCH_MM: f64 = 1.0e-3;

const EPS_RESULT_DIRECTION: f64 = 1.0e-3;

const CELL_MM: f64 = 1.0e-2;

#[derive(Clone, Copy)]
struct EdgeTrace {
    ends: [Point3; 2],
    middle: Option<(Point3, Option<Vector3>)>,
}

pub(super) struct EdgeTraces(FastMap<i64, EdgeTrace>);

impl EdgeTraces {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let vertices = VertexPositions::new(topology);
        let middles = unique_index(
            topology
                .edge_samples
                .iter()
                .map(|sample| (sample.edge, (sample.interior, sample.tangent))),
        );
        Self(
            topology
                .edges
                .iter()
                .filter_map(|&edge| {
                    let [start, end] = vertices.edge_ends(edge)?;
                    Some((
                        edge,
                        EdgeTrace {
                            ends: [start, end],
                            middle: middles.get(&edge).copied().flatten(),
                        },
                    ))
                })
                .collect(),
        )
    }
}

enum ResultCurve {
    Line {
        ends: [Point2; 2],
    },
    Arc {
        ends: [Point2; 2],
        middle: Point2,
        center: Point2,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
}

struct Projected {
    ends: [Point2; 2],
    middle: Option<(Point2, Option<[f64; 2]>)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResultPick {
    NoMatch,
    One(i64),
    /// The one face of the first operand, where the results do not rule out a
    /// face of another operand.
    OfFirstOperand(i64),
    Open,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    No,
    Unsettled,
    Yes,
}

pub(super) struct SolvedResults {
    origin: Point3,
    axes: [Vector3; 2],
    curves: Vec<ResultCurve>,
    ends: CellGrid<[f64; 2], 2>,
    end_curves: Vec<usize>,
    circles: Vec<usize>,
}

impl SolvedResults {
    pub(super) fn new(frame: &SketchFrame, results: &[SketchGeometry]) -> Option<Self> {
        let unit = frame.unit()?;
        let u = unit.u_axis.get();
        let v = unit.v_axis();
        let curves = results
            .iter()
            .map(ResultCurve::new)
            .collect::<Option<Vec<_>>>()?;
        if curves.is_empty() {
            return None;
        }
        let mut ends = CellGrid::new(CELL_MM);
        let mut end_curves = Vec::new();
        let mut circles = Vec::new();
        for (index, curve) in curves.iter().enumerate() {
            match curve {
                ResultCurve::Line { ends: pair } | ResultCurve::Arc { ends: pair, .. } => {
                    let mut seen = BTreeSet::new();
                    for end in pair {
                        let point = [end.u, end.v];
                        if seen.insert(ends.cell_of(point)) {
                            ends.push(point);
                            end_curves.push(index);
                        }
                    }
                }
                ResultCurve::Circle { .. } => circles.push(index),
            }
        }
        Some(Self {
            origin: *unit.origin.as_raw(),
            axes: [u, v],
            curves,
            ends,
            end_curves,
            circles,
        })
    }

    pub(super) fn edge(
        &self,
        references: &[Vec<i64>],
        edges: &[Vec<i64>],
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> ResultPick {
        self.search_edge(references, edges, boundaries, traces, budget)
            .unwrap_or(ResultPick::Open)
    }

    fn search_edge(
        &self,
        references: &[Vec<i64>],
        edges: &[Vec<i64>],
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<ResultPick, BudgetExhausted> {
        let named = references
            .iter()
            .filter(|faces| !faces.is_empty())
            .map(|faces| faces.iter().copied().collect::<FastSet<_>>())
            .collect::<Vec<_>>();
        if self.curves.len() != 1 || named.len() < 2 {
            return Ok(ResultPick::NoMatch);
        }
        let named_edges = edges
            .iter()
            .filter(|edges| !edges.is_empty())
            .map(|edges| edges.iter().copied().collect::<FastSet<_>>())
            .collect::<Vec<_>>();
        let mut faces_of = BTreeMap::<i64, Vec<i64>>::new();
        for face in named.iter().flatten().copied().collect::<BTreeSet<_>>() {
            let Some(edges) = boundaries.get(face) else {
                return Ok(ResultPick::Open);
            };
            for edge in edges {
                spend(budget)?;
                faces_of.entry(*edge).or_default().push(face);
            }
        }
        let mut found = None;
        for (edge, faces) in faces_of.iter().filter(|(_, faces)| faces.len() >= 2) {
            let mut admitted = true;
            for reference in &named {
                let mut bounds = false;
                for face in faces {
                    spend(budget)?;
                    bounds |= reference.contains(face);
                }
                admitted &= bounds;
            }
            for reference in &named_edges {
                spend(budget)?;
                admitted &= reference.contains(edge);
            }
            if !admitted {
                continue;
            }
            let fit = match self.project(traces, *edge) {
                Some(edge) => match self.fits(&edge, budget)?.first() {
                    Some((_, fit)) => *fit,
                    None => Fit::No,
                },
                None => Fit::Unsettled,
            };
            if fit == Fit::No {
                continue;
            }
            if found.is_some() {
                return Ok(ResultPick::Open);
            }
            found = Some((*edge, fit));
        }
        Ok(settled(found))
    }

    /// The face that gives the results. The first `own` of `references` are
    /// those of the first operand of the recipe.
    pub(super) fn face(
        &self,
        (references, own): (&[Vec<i64>], usize),
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> ResultPick {
        self.search_face((references, own), boundaries, traces, budget)
            .unwrap_or(ResultPick::Open)
    }

    fn search_face(
        &self,
        (references, own): (&[Vec<i64>], usize),
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<ResultPick, BudgetExhausted> {
        if self.curves.len() < 2 {
            return Ok(ResultPick::NoMatch);
        }
        let faces = |references: &[Vec<i64>]| references.iter().flatten().copied().collect();
        let own: BTreeSet<i64> = faces(references.get(..own).unwrap_or(references));
        let first = self.search_named(&own, boundaries, traces, budget)?;
        if first == ResultPick::Open {
            return Ok(first);
        }
        let mut others: BTreeSet<i64> = faces(references);
        others.retain(|face| !own.contains(face));
        let other = self.search_named(&others, boundaries, traces, budget);
        match (first, other) {
            (ResultPick::One(_), Ok(ResultPick::NoMatch)) => Ok(first),
            (ResultPick::One(face), _) => Ok(ResultPick::OfFirstOperand(face)),
            (_, other) => other,
        }
    }

    fn search_named(
        &self,
        faces: &BTreeSet<i64>,
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<ResultPick, BudgetExhausted> {
        let mut found = None;
        for &face in faces {
            let fit = self.bounds(face, boundaries, traces, budget)?;
            if fit == Fit::No {
                continue;
            }
            if found.is_some() {
                return Ok(ResultPick::Open);
            }
            found = Some((face, fit));
        }
        Ok(settled(found))
    }

    fn bounds(
        &self,
        face: i64,
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<Fit, BudgetExhausted> {
        spend(budget)?;
        let Some(edges) = boundaries.get(face) else {
            return Ok(Fit::Unsettled);
        };
        let mut matched = FastSet::default();
        // Each of these edges can give one more result at most: those of
        // `ended` one of `reached`, and the others any result.
        let mut unread = 0_usize;
        let mut ended = 0_usize;
        let mut reached = FastSet::default();
        let mut settled = true;
        for edge in edges {
            spend(budget)?;
            let Some(edge) = self.project(traces, *edge) else {
                unread = unread.checked_add(1).ok_or(BudgetExhausted)?;
                continue;
            };
            let [start, end] = edge.ends;
            if let Some((_, tangent)) = edge
                .middle
                .filter(|(middle, _)| near(start, *middle) && near(*middle, end))
            {
                // An edge that turns back in the plane of view can give a line.
                if tangent.is_none_or(|tangent| length(tangent) > EPS_RESULT_DIRECTION) {
                    unread = unread.checked_add(1).ok_or(BudgetExhausted)?;
                }
                continue;
            }
            let fits = self.fits(&edge, budget)?;
            if fits.is_empty() {
                if edge.middle.is_some() || !near(start, end) {
                    return Ok(Fit::No);
                }
                settled = false;
            }
            settled &= fits.iter().all(|(_, fit)| *fit == Fit::Yes);
            let fits = fits.into_iter().map(|(index, _)| index);
            if edge.middle.is_some() {
                matched.extend(fits);
            } else {
                if fits.len() > 0 {
                    ended = ended.checked_add(1).ok_or(BudgetExhausted)?;
                }
                reached.extend(fits);
            }
        }
        let more = reached.difference(&matched).count().min(ended);
        let enough = matched
            .len()
            .checked_add(more)
            .and_then(|count| count.checked_add(unread))
            .is_none_or(|count| count >= self.curves.len());
        Ok(if !enough {
            Fit::No
        } else if unread == 0 && settled {
            Fit::Yes
        } else {
            Fit::Unsettled
        })
    }

    fn project(&self, traces: &EdgeTraces, edge: i64) -> Option<Projected> {
        let trace = traces.0.get(&edge)?;
        let [u, v] = self.axes;
        let on_plane = |point: Point3| {
            let offset = point.vector_from(self.origin);
            Point2::new(offset.dot(u), offset.dot(v))
        };
        Some(Projected {
            ends: trace.ends.map(on_plane),
            middle: trace.middle.map(|(middle, tangent)| {
                let tangent = tangent.map(|tangent| [tangent.dot(u), tangent.dot(v)]);
                (on_plane(middle), tangent)
            }),
        })
    }

    fn fits(
        &self,
        edge: &Projected,
        budget: &WorkBudget,
    ) -> Result<Vec<(usize, Fit)>, BudgetExhausted> {
        let mut fits = BTreeMap::new();
        let mut compare = |index: usize| -> Result<(), BudgetExhausted> {
            spend(budget)?;
            let fit = self.curves[index].fit(edge);
            if fit != Fit::No {
                fits.insert(index, fit);
            }
            Ok(())
        };
        if edge.middle.is_none() {
            (0..self.curves.len()).try_for_each(compare)?;
            return Ok(fits.into_iter().collect());
        }
        let base = self.ends.cell_of([edge.ends[0].u, edge.ends[0].v]);
        let steps = [-1_i64, 0, 1];
        let by_end = steps
            .into_iter()
            .flat_map(|du| {
                steps.into_iter().filter_map(move |dv| {
                    Some([base[0].checked_add(du)?, base[1].checked_add(dv)?])
                })
            })
            .flat_map(|key| self.ends.in_cell(key))
            .map(|ordinal| self.end_curves[ordinal]);
        by_end
            .chain(self.circles.iter().copied())
            .try_for_each(compare)?;
        Ok(fits.into_iter().collect())
    }
}

fn spend(budget: &WorkBudget) -> Result<(), BudgetExhausted> {
    if budget.charge() {
        Ok(())
    } else {
        Err(BudgetExhausted)
    }
}

fn settled(found: Option<(i64, Fit)>) -> ResultPick {
    match found {
        None => ResultPick::NoMatch,
        Some((slot, Fit::Yes)) => ResultPick::One(slot),
        Some(_) => ResultPick::Open,
    }
}

impl ResultCurve {
    fn new(geometry: &SketchGeometry) -> Option<Self> {
        let SketchGeometry::Curve(curve) = geometry else {
            return None;
        };
        match curve {
            PlanarCurve::Line { .. } => Some(Self::Line {
                ends: curve.ends()?.map(FinitePoint2::get),
            }),
            PlanarCurve::Arc {
                center, start, end, ..
            } => Some(Self::Arc {
                ends: curve.ends()?.map(FinitePoint2::get),
                middle: curve
                    .conic_point(f64::midpoint(start.get(), end.get()))?
                    .get(),
                center: center.get(),
            }),
            PlanarCurve::Circle { center, radius } => Some(Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }),
            _ => None,
        }
    }

    /// Whether `point` is on the curve.
    fn holds(&self, point: Point2) -> bool {
        let around = |center: Point2, radius: f64| {
            (distance(point, center) - radius).abs() <= EPS_RESULT_MATCH_MM
        };
        match self {
            Self::Line {
                ends: [first, last],
            } => direction(*first, *last).is_some_and(|along| {
                let offset = between(*first, point);
                let reach = dot(offset, along);
                cross(along, offset).abs() <= EPS_RESULT_MATCH_MM
                    && reach >= -EPS_RESULT_MATCH_MM
                    && reach <= distance(*first, *last) + EPS_RESULT_MATCH_MM
            }),
            Self::Arc {
                ends: [first, last],
                middle,
                center,
            } => {
                let side = |point| cross(between(*first, *last), between(*first, point));
                around(*center, distance(*center, *first))
                    && (near(point, *first)
                        || near(point, *last)
                        || side(point) * side(*middle) >= 0.0)
            }
            Self::Circle { center, radius } => around(*center, *radius),
        }
    }

    fn fit(&self, edge: &Projected) -> Fit {
        let [start, end] = edge.ends;
        let joins = |[first, last]: [Point2; 2]| {
            (near(start, first) && near(end, last)) || (near(start, last) && near(end, first))
        };
        let Some((middle, edge_tangent)) = edge.middle else {
            // Such an edge can turn back beyond its ends.
            return if self.holds(start) && self.holds(end) {
                Fit::Unsettled
            } else {
                Fit::No
            };
        };
        let around = |center: Point2| {
            edge_tangent.is_some_and(|tangent| {
                1.0 - dot(tangent, tangent) <= EPS_RESULT_DIRECTION * EPS_RESULT_DIRECTION
                    && direction(center, middle)
                        .is_some_and(|radial| dot(radial, tangent).abs() <= EPS_RESULT_DIRECTION)
            })
        };
        let (points, tangent) = match self {
            Self::Line { ends } => {
                let along = direction(ends[0], ends[1]);
                (
                    joins(*ends) && self.holds(middle),
                    along.zip(edge_tangent).is_some_and(|(along, tangent)| {
                        length(tangent) > EPS_RESULT_DIRECTION
                            && cross(along, tangent).abs() <= EPS_RESULT_DIRECTION * length(tangent)
                    }),
                )
            }
            Self::Arc {
                ends,
                middle: solved,
                center,
            } => (joins(*ends) && near(middle, *solved), around(*center)),
            Self::Circle { center, .. } => (
                near(start, end) && !near(start, middle) && self.holds(start) && self.holds(middle),
                around(*center),
            ),
        };
        match (points, tangent) {
            (false, _) => Fit::No,
            (true, false) => Fit::Unsettled,
            (true, true) => Fit::Yes,
        }
    }
}

fn distance(first: Point2, second: Point2) -> f64 {
    (first.u - second.u).hypot(first.v - second.v)
}

fn near(first: Point2, second: Point2) -> bool {
    distance(first, second) <= EPS_RESULT_MATCH_MM
}

fn dot(first: [f64; 2], second: [f64; 2]) -> f64 {
    first[0] * second[0] + first[1] * second[1]
}

fn cross(first: [f64; 2], second: [f64; 2]) -> f64 {
    first[0] * second[1] - first[1] * second[0]
}

fn between(first: Point2, second: Point2) -> [f64; 2] {
    [second.u - first.u, second.v - first.v]
}

fn length(vector: [f64; 2]) -> f64 {
    vector[0].hypot(vector[1])
}

fn direction(first: Point2, second: Point2) -> Option<[f64; 2]> {
    let length = distance(first, second);
    (length > 0.0).then(|| [(second.u - first.u) / length, (second.v - first.v) / length])
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_f3d_native::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalEdgeSample, AsmHistoricalPoint,
    };
    use cadmpeg_ir::scalar::Length;

    fn prism() -> AsmHistoricalTopology {
        let corners = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        let positions = [0.0, 5.0]
            .into_iter()
            .flat_map(|z| corners.map(|[x, y]| Point3::new(x, y, z)))
            .collect::<Vec<_>>();
        let ends = (0..4_usize)
            .map(|index| [index, (index + 1) % 4])
            .chain((0..4).map(|index| [index + 4, (index + 1) % 4 + 4]))
            .chain((0..4).map(|index| [index, index + 4]))
            .collect::<Vec<_>>();
        let id = |index: usize| i64::try_from(index).unwrap();
        AsmHistoricalTopology {
            edges: (0..ends.len()).map(|index| 100 + id(index)).collect(),
            edge_vertices: ends
                .iter()
                .enumerate()
                .map(|(index, [start, end])| AsmHistoricalEdge {
                    edge: 100 + id(index),
                    start_vertex: id(*start),
                    end_vertex: id(*end),
                })
                .collect::<Vec<_>>()
                .into(),
            vertex_points: (0..positions.len())
                .map(|index| AsmHistoricalCarrierBinding {
                    entity: id(index),
                    carrier: 50 + id(index),
                })
                .collect::<Vec<_>>()
                .into(),
            point_positions: positions
                .iter()
                .enumerate()
                .map(|(index, position)| AsmHistoricalPoint {
                    point: 50 + id(index),
                    position: *position,
                })
                .collect::<Vec<_>>()
                .into(),
            edge_samples: ends
                .iter()
                .enumerate()
                .map(|(index, [start, end])| {
                    let (start, end) = (positions[*start], positions[*end]);
                    AsmHistoricalEdgeSample::compact(
                        100 + id(index),
                        Point3::new(
                            f64::midpoint(start.x, end.x),
                            f64::midpoint(start.y, end.y),
                            f64::midpoint(start.z, end.z),
                        ),
                        end.vector_from(start).unit(),
                    )
                })
                .collect::<Vec<_>>()
                .into(),
            ..AsmHistoricalTopology::default()
        }
    }

    const BOTTOM: i64 = 1;
    const TOP: i64 = 2;
    const FRONT: i64 = 3;
    const RIGHT: i64 = 4;

    fn boundaries() -> BoundaryEdges {
        boundaries_with([])
    }

    fn boundaries_with<const N: usize>(changed: [(i64, Vec<i64>); N]) -> BoundaryEdges {
        [
            (BOTTOM, vec![100, 101, 102, 103]),
            (TOP, vec![104, 105, 106, 107]),
            (FRONT, vec![100, 109, 104, 108]),
            (RIGHT, vec![101, 110, 105, 109]),
        ]
        .into_iter()
        .chain(changed)
        .collect()
    }

    fn frame(origin: Point3, normal: Vector3, u_axis: Vector3) -> SketchFrame {
        SketchFrame::new(origin, normal, u_axis).unwrap()
    }

    fn ground() -> SketchFrame {
        frame(
            Point3::new(0.0, 0.0, -20.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
    }

    fn line(start: [f64; 2], end: [f64; 2]) -> SketchGeometry {
        SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1])).unwrap()
    }

    fn square() -> Vec<SketchGeometry> {
        vec![
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 10.0], [10.0, 0.0]),
            line([10.0, 10.0], [0.0, 10.0]),
            line([0.0, 0.0], [0.0, 10.0]),
        ]
    }

    fn budget() -> WorkBudget {
        WorkBudget::new(10_000)
    }

    fn face_of(
        topology: &AsmHistoricalTopology,
        curves: &[SketchGeometry],
        named: &[Vec<i64>],
    ) -> ResultPick {
        SolvedResults::new(&ground(), curves).unwrap().face(
            (named, 1),
            &boundaries(),
            &EdgeTraces::new(topology),
            &budget(),
        )
    }

    fn face(curves: &[SketchGeometry], named: &[Vec<i64>]) -> ResultPick {
        face_of(&prism(), curves, named)
    }

    fn edge_of(
        topology: &AsmHistoricalTopology,
        curves: &[SketchGeometry],
        named: &[Vec<i64>],
    ) -> ResultPick {
        SolvedResults::new(&ground(), curves).unwrap().edge(
            named,
            &[],
            &boundaries(),
            &EdgeTraces::new(topology),
            &budget(),
        )
    }

    fn edge(curves: &[SketchGeometry], named: &[Vec<i64>]) -> ResultPick {
        edge_of(&prism(), curves, named)
    }

    fn bent(edge: i64, interior: [f64; 3], tangent: Option<[f64; 3]>) -> AsmHistoricalTopology {
        let mut topology = prism();
        let mut samples = topology.edge_samples.to_vec();
        for sample in samples.iter_mut().filter(|sample| sample.edge == edge) {
            sample.interior = Point3::new(interior[0], interior[1], interior[2]);
            sample.tangent = tangent.and_then(|[x, y, z]| Vector3::new(x, y, z).unit());
        }
        topology.edge_samples = samples.into();
        topology
    }

    fn one_edge(points: [[f64; 3]; 3], tangent: [f64; 3]) -> AsmHistoricalTopology {
        let [start, middle, end] = points.map(|[x, y, z]| Point3::new(x, y, z));
        AsmHistoricalTopology {
            edges: vec![100].into(),
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 100,
                start_vertex: 0,
                end_vertex: 1,
            }]
            .into(),
            vertex_points: [0, 1]
                .map(|index| AsmHistoricalCarrierBinding {
                    entity: index,
                    carrier: 50 + index,
                })
                .to_vec()
                .into(),
            point_positions: [(50, start), (51, end)]
                .map(|(point, position)| AsmHistoricalPoint { point, position })
                .to_vec()
                .into(),
            edge_samples: vec![AsmHistoricalEdgeSample::compact(
                100,
                middle,
                Vector3::new(tangent[0], tangent[1], tangent[2]).unit(),
            )]
            .into(),
            ..AsmHistoricalTopology::default()
        }
    }

    fn one_edge_pick(
        points: [[f64; 3]; 3],
        tangent: [f64; 3],
        result: SketchGeometry,
    ) -> ResultPick {
        let faces = [(BOTTOM, vec![100]), (FRONT, vec![100])]
            .into_iter()
            .collect();
        SolvedResults::new(&ground(), &[result]).unwrap().edge(
            &[vec![BOTTOM], vec![FRONT]],
            &[],
            &faces,
            &EdgeTraces::new(&one_edge(points, tangent)),
            &budget(),
        )
    }

    fn circle(radius: f64) -> SketchGeometry {
        SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap()).unwrap()
    }

    use ResultPick::{NoMatch, OfFirstOperand, One, Open};

    #[test]
    fn the_named_face_whose_boundary_gives_the_results_is_the_source() {
        let named = [vec![BOTTOM], vec![FRONT, RIGHT]];
        assert_eq!(face(&square(), &named), One(BOTTOM));
    }

    #[test]
    fn only_a_second_named_face_with_the_same_projection_leaves_the_source_open() {
        assert_eq!(face(&square(), &[vec![BOTTOM]]), One(BOTTOM));
        assert_eq!(face(&square(), &[vec![TOP]]), One(TOP));
        assert_eq!(face(&square(), &[vec![BOTTOM, TOP]]), Open);
        assert_eq!(face(&square(), &[vec![FRONT], vec![BOTTOM, TOP]]), Open);
    }

    #[test]
    fn a_face_of_the_first_operand_comes_before_the_other_named_faces() {
        for (first, second) in [(BOTTOM, TOP), (TOP, BOTTOM)] {
            let named = [vec![first], vec![second]];
            assert_eq!(face(&square(), &named), OfFirstOperand(first));
        }
        assert_eq!(face(&square(), &[vec![BOTTOM], vec![BOTTOM]]), One(BOTTOM));
        assert_eq!(face(&square(), &[vec![FRONT], vec![BOTTOM]]), One(BOTTOM));
        assert_eq!(face(&square(), &[Vec::new(), vec![BOTTOM]]), One(BOTTOM));
        assert_eq!(face(&square(), &[vec![BOTTOM, TOP], vec![FRONT]]), Open);
    }

    #[test]
    fn the_rows_of_the_first_operand_name_its_faces_together() {
        let pick = |own| {
            SolvedResults::new(&ground(), &square()).unwrap().face(
                (&[vec![TOP], vec![BOTTOM]], own),
                &boundaries(),
                &EdgeTraces::new(&prism()),
                &budget(),
            )
        };
        assert_eq!(pick(2), Open);
        assert_eq!(pick(1), OfFirstOperand(TOP));
    }

    #[test]
    fn a_face_that_no_reference_names_is_not_a_source() {
        assert_eq!(face(&square(), &[vec![FRONT]]), NoMatch);
    }

    #[test]
    fn each_boundary_edge_and_each_result_must_match() {
        let named = [vec![BOTTOM]];
        assert_eq!(face(&square()[..3], &named), NoMatch);
        let mut extra = square();
        extra.push(line([20.0, 0.0], [30.0, 0.0]));
        assert_eq!(face(&extra, &named), NoMatch);
    }

    #[test]
    fn the_edge_between_the_named_faces_that_gives_the_result_is_the_source() {
        let result = [line([10.0, 0.0], [0.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM], vec![FRONT]]), One(100));
        assert_eq!(
            edge(&result, &[vec![BOTTOM], Vec::new(), vec![FRONT]]),
            One(100)
        );
    }

    #[test]
    fn two_edges_with_the_same_projection_give_no_source() {
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM, TOP], vec![FRONT]]), Open);
    }

    #[test]
    fn an_edge_outside_a_named_face_is_not_a_source() {
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM], vec![RIGHT]]), NoMatch);
        assert_eq!(edge(&result, &[vec![BOTTOM, FRONT]]), NoMatch);
        assert_eq!(edge(&result, &[vec![BOTTOM], vec![BOTTOM]]), NoMatch);
        assert_eq!(
            edge(
                &result,
                &[vec![BOTTOM, FRONT], vec![BOTTOM, FRONT], vec![RIGHT]]
            ),
            NoMatch
        );
    }

    #[test]
    fn a_result_farther_than_the_tolerance_does_not_match() {
        let shifted = |offset: f64| [line([0.0, offset], [10.0, offset])];
        let named = [vec![BOTTOM], vec![FRONT]];
        assert_eq!(edge(&shifted(5.0e-4), &named), One(100));
        assert_eq!(edge(&shifted(-5.0e-4), &named), One(100));
        assert_eq!(edge(&shifted(2.0e-3), &named), NoMatch);

        let along = |offset: f64| [line([offset, 0.0], [10.0 + offset, 0.0])];
        assert_eq!(edge(&along(5.0e-4), &named), One(100));
        assert_eq!(edge(&along(-5.0e-4), &named), One(100));
        assert_eq!(edge(&along(2.0e-3), &named), NoMatch);
    }

    #[test]
    fn a_tilted_plane_projects_along_its_normal() {
        let plane = frame(
            Point3::new(0.0, -30.0, 0.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        );
        let results = [
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 0.0], [10.0, 5.0]),
            line([10.0, 5.0], [0.0, 5.0]),
            line([0.0, 5.0], [0.0, 0.0]),
        ];
        let found = SolvedResults::new(&plane, &results).unwrap().face(
            (&[vec![FRONT]], 1),
            &boundaries(),
            &EdgeTraces::new(&prism()),
            &budget(),
        );
        assert_eq!(found, One(FRONT));
    }

    #[test]
    fn a_face_with_an_unread_edge_is_not_settled() {
        let mut topology = prism();
        topology.edge_samples = topology
            .edge_samples
            .iter()
            .filter(|sample| sample.edge != 100)
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let named = [vec![BOTTOM]];
        assert_eq!(face_of(&topology, &square(), &named), Open);
        topology.edge_samples = Vec::new().into();
        assert_eq!(face_of(&topology, &square(), &named), Open);
        assert_eq!(
            edge_of(&topology, &square()[..1], &[vec![BOTTOM], vec![FRONT]]),
            Open
        );
    }

    #[test]
    fn the_ends_of_an_unread_edge_can_rule_out_its_face() {
        let mut topology = prism();
        topology.edge_samples = topology
            .edge_samples
            .iter()
            .filter(|sample| (100..104).contains(&sample.edge))
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let named = [vec![BOTTOM, FRONT, RIGHT]];
        // Each upright face has too few edges to give the four results.
        assert_eq!(face_of(&topology, &square(), &named), One(BOTTOM));
        topology.edge_vertices = topology
            .edge_vertices
            .iter()
            .map(|row| AsmHistoricalEdge {
                end_vertex: if row.edge == 105 { 7 } else { row.end_vertex },
                ..row.clone()
            })
            .collect::<Vec<_>>()
            .into();
        // Edge 105 is now a diagonal, whose ends no result joins.
        let named = [vec![BOTTOM, TOP]];
        assert_eq!(face_of(&topology, &square(), &named), One(BOTTOM));
        assert_eq!(
            edge_of(
                &topology,
                &[line([0.0, 0.0], [0.0, 10.0])],
                &[vec![TOP], vec![RIGHT]]
            ),
            NoMatch
        );
    }

    /// f3d.md: a line can end where a circular edge turns back, beyond the
    /// projected ends of the edge.
    #[test]
    fn an_unread_edge_can_turn_back_beyond_its_ends() {
        let short = |edge: i64, start: [f64; 3]| {
            let mut topology = prism();
            topology.edge_samples = topology
                .edge_samples
                .iter()
                .filter(|sample| sample.edge != edge)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            let mut points = topology.point_positions.to_vec();
            points.push(AsmHistoricalPoint {
                point: 70,
                position: Point3::new(start[0], start[1], start[2]),
            });
            topology.point_positions = points.into();
            let mut carriers = topology.vertex_points.to_vec();
            carriers.push(AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 70,
            });
            topology.vertex_points = carriers.into();
            topology.edge_vertices = topology
                .edge_vertices
                .iter()
                .map(|row| AsmHistoricalEdge {
                    start_vertex: if row.edge == edge {
                        20
                    } else {
                        row.start_vertex
                    },
                    ..row.clone()
                })
                .collect::<Vec<_>>()
                .into();
            topology
        };
        let faces = [vec![BOTTOM, TOP]];
        for (start, expected) in [
            ([3.0, 0.0, 0.0], Open),
            ([3.0, 1.0, 0.0], One(TOP)),
            ([-3.0, 0.0, 0.0], One(TOP)),
        ] {
            assert_eq!(
                face_of(&short(100, start), &square(), &faces),
                expected,
                "{start:?}"
            );
        }

        let shared = boundaries_with([
            (BOTTOM, vec![100, 101, 102, 103, 104]),
            (FRONT, vec![100, 109, 104, 108]),
        ]);
        let edge = |start| {
            let topology = short(104, start);
            SolvedResults::new(&ground(), &[line([0.0, 0.0], [10.0, 0.0])])
                .unwrap()
                .edge(
                    &[vec![BOTTOM], vec![FRONT]],
                    &[],
                    &shared,
                    &EdgeTraces::new(&topology),
                    &budget(),
                )
        };
        assert_eq!(edge([3.0, 0.0, 5.0]), Open);
        assert_eq!(edge([3.0, 1.0, 5.0]), One(100));
    }

    #[test]
    fn an_unread_edge_can_give_only_a_curve_that_holds_its_ends() {
        use cadmpeg_ir::scalar::Angle;
        let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
        let arc = SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(3.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(1.5 * std::f64::consts::PI).unwrap(),
        )
        .unwrap();
        let fit = |result: &SketchGeometry, end: [f64; 2]| {
            ResultCurve::new(result).unwrap().fit(&Projected {
                ends: [Point2::new(0.0, 3.0), Point2::new(end[0], end[1])],
                middle: None,
            })
        };
        for (end, of_arc) in [
            ([-half, half], Fit::Unsettled),
            ([half, half], Fit::Unsettled),
            ([3.0, 0.0], Fit::Unsettled),
            ([half, -half], Fit::No),
        ] {
            assert!(fit(&arc, end) == of_arc, "{end:?}");
            assert!(fit(&circle(3.0), end) == Fit::Unsettled, "{end:?}");
        }
        assert!(fit(&circle(3.0), [0.0, 0.0]) == Fit::No);
    }

    #[test]
    fn unread_edges_that_reach_the_same_results_give_one_each() {
        let mut topology = prism();
        topology.edge_samples = Vec::new().into();
        let results = [line([0.0, 0.0], [10.0, 0.0]), line([0.0, 0.0], [0.0, 10.0])];
        let pick = |edges: Vec<i64>| {
            SolvedResults::new(&ground(), &results).unwrap().face(
                (&[vec![FRONT]], 1),
                &boundaries_with([(FRONT, edges)]),
                &EdgeTraces::new(&topology),
                &budget(),
            )
        };
        // Edge 108 projects to the point that the two lines share.
        assert_eq!(pick(vec![108]), NoMatch);
        assert_eq!(pick(vec![108, 100]), Open);
        assert_eq!(pick(vec![100, 104]), NoMatch);
    }

    #[test]
    fn a_face_with_too_few_unread_edges_for_the_results_is_ruled_out() {
        let without_ends = |edge: i64| {
            let mut topology = prism();
            topology.edge_vertices = topology
                .edge_vertices
                .iter()
                .filter(|row| row.edge != edge)
                .cloned()
                .collect::<Vec<_>>()
                .into();
            topology
        };
        let named = [vec![BOTTOM, FRONT]];
        assert_eq!(face_of(&without_ends(108), &square(), &named), One(BOTTOM));
        assert_eq!(face_of(&without_ends(101), &square(), &named), Open);
    }

    #[test]
    fn an_unread_closed_edge_can_be_a_circle_or_a_point() {
        let closed = one_edge(
            [[5.0, 0.0, 0.0], [-5.0, 0.0, 0.0], [5.0, 0.0, 0.0]],
            [0.0, -1.0, 0.0],
        );
        let unread = AsmHistoricalTopology {
            edge_samples: Vec::new().into(),
            ..closed
        };
        let traces = EdgeTraces::new(&unread);
        let faces = boundaries_with([(BOTTOM, vec![100])]);
        let fit = |results: &[SketchGeometry]| {
            SolvedResults::new(&ground(), results)
                .unwrap()
                .bounds(BOTTOM, &faces, &traces, &budget())
                .unwrap()
        };
        assert!(fit(&[circle(5.0)]) == Fit::Unsettled);
        assert!(fit(&[circle(6.0)]) == Fit::No);
        assert!(fit(&[circle(5.0), circle(6.0)]) == Fit::No);

        let results = [circle(5.0), line([5.0, 0.0], [-5.0, 0.0])];
        assert!(fit(&results) == Fit::No);
        let mut two = unread.clone();
        two.edges.push(101);
        let mut rows = two.edge_vertices.to_vec();
        rows.push(AsmHistoricalEdge {
            edge: 101,
            ..rows[0].clone()
        });
        two.edge_vertices = rows.into();
        let both = SolvedResults::new(&ground(), &results)
            .unwrap()
            .bounds(
                BOTTOM,
                &boundaries_with([(BOTTOM, vec![100, 101])]),
                &EdgeTraces::new(&two),
                &budget(),
            )
            .unwrap();
        assert!(both == Fit::Unsettled);

        let mut topology = prism();
        topology.edges.push(120);
        let mut rows = topology.edge_vertices.to_vec();
        rows.push(AsmHistoricalEdge {
            edge: 120,
            start_vertex: 0,
            end_vertex: 0,
        });
        topology.edge_vertices = rows.into();
        let faces = boundaries_with([(BOTTOM, vec![100, 101, 102, 103, 120])]);
        let with = |start, end| {
            let mut results = square();
            results.push(line(start, end));
            results
        };
        for (results, expected) in [
            (square(), Open),
            (with([-5.0, 0.0], [0.0, 0.0]), Open),
            (with([20.0, 0.0], [30.0, 0.0]), NoMatch),
        ] {
            let found = SolvedResults::new(&ground(), &results).unwrap().face(
                (&[vec![BOTTOM]], 1),
                &faces,
                &EdgeTraces::new(&topology),
                &budget(),
            );
            assert_eq!(found, expected);
        }

        let straight = [line([0.0, 0.0], [10.0, 0.0])];
        let named = [vec![BOTTOM], vec![FRONT]];
        for (closed, expected) in [(false, One(100)), (true, Open)] {
            let shared = closed.then_some(120);
            let faces = boundaries_with([
                (
                    BOTTOM,
                    [100, 101, 102, 103].into_iter().chain(shared).collect(),
                ),
                (
                    FRONT,
                    [100, 109, 104, 108].into_iter().chain(shared).collect(),
                ),
            ]);
            let found = SolvedResults::new(&ground(), &straight).unwrap().edge(
                &named,
                &[],
                &faces,
                &EdgeTraces::new(&topology),
                &budget(),
            );
            assert_eq!(found, expected);
        }
    }

    #[test]
    fn an_edge_that_projects_to_a_point_needs_no_result() {
        let mut results = square();
        results.truncate(1);
        results.push(line([0.0, 0.0], [0.0, 10.0]));
        let faces = boundaries_with([(FRONT, vec![100, 108, 103])]);
        let mut extra = results.clone();
        extra.push(line([0.0, 0.0], [-2.0, 0.0]));
        let pick = |topology: &AsmHistoricalTopology, results: &[SketchGeometry]| {
            SolvedResults::new(&ground(), results).unwrap().face(
                (&[vec![FRONT]], 1),
                &faces,
                &EdgeTraces::new(topology),
                &budget(),
            )
        };
        assert_eq!(pick(&prism(), &results), One(FRONT));
        assert_eq!(pick(&prism(), &extra), NoMatch);
        for tangent in [Some([1.0, 0.0, 0.0]), None] {
            let slanted = bent(108, [0.0, 0.0, 2.5], tangent);
            assert_eq!(pick(&slanted, &results), Open);
            assert_eq!(pick(&slanted, &extra), Open);
        }
    }

    #[test]
    fn a_search_past_its_budget_settles_nothing() {
        let results = SolvedResults::new(&ground(), &square()).unwrap();
        let traces = EdgeTraces::new(&prism());
        let first = &square()[..1];
        let one = SolvedResults::new(&ground(), first).unwrap();
        for limit in [0, 3] {
            let budget = WorkBudget::new(limit);
            assert_eq!(
                results.face((&[vec![BOTTOM]], 1), &boundaries(), &traces, &budget),
                Open
            );
            assert_eq!(
                one.edge(
                    &[vec![BOTTOM], vec![FRONT]],
                    &[],
                    &boundaries(),
                    &traces,
                    &budget
                ),
                Open
            );
        }
    }

    #[test]
    fn a_budget_that_ends_at_another_operand_marks_the_face_of_the_first() {
        let results = SolvedResults::new(&ground(), &square()).unwrap();
        let traces = EdgeTraces::new(&prism());
        let picks = (0..200)
            .map(|limit| {
                results.face(
                    (&[vec![BOTTOM], vec![FRONT]], 1),
                    &boundaries(),
                    &traces,
                    &WorkBudget::new(limit),
                )
            })
            .collect::<Vec<_>>();
        let marked = picks.partition_point(|pick| *pick == Open);
        let compared =
            marked + picks[marked..].partition_point(|pick| *pick == OfFirstOperand(BOTTOM));
        assert!(0 < marked && marked < compared && compared < picks.len());
        assert!(picks[compared..].iter().all(|pick| *pick == One(BOTTOM)));
    }

    #[test]
    fn a_face_of_the_first_operand_is_compared_once() {
        let results = SolvedResults::new(&ground(), &square()).unwrap();
        let traces = EdgeTraces::new(&prism());
        let needed = |own| {
            (0..200).find(|limit| {
                let pick = results.face(
                    (&[vec![FRONT], vec![BOTTOM]], own),
                    &boundaries(),
                    &traces,
                    &WorkBudget::new(*limit),
                );
                pick == One(BOTTOM)
            })
        };
        assert!(needed(2).is_some());
        assert_eq!(needed(1), needed(2));
    }

    #[test]
    fn a_line_needs_the_middle_and_the_direction_of_the_edge_on_it() {
        let named = [vec![BOTTOM], vec![FRONT]];
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        let pick = |interior, tangent| edge_of(&bent(100, interior, tangent), &result, &named);
        let along = Some([1.0, 0.0, 0.0]);
        assert_eq!(pick([2.0, 0.0, 0.0], along), One(100));
        assert_eq!(pick([2.0, 0.0, 0.0], Some([-1.0, 0.0, 0.0])), One(100));
        assert_eq!(pick([5.0, 1.0, 0.0], along), NoMatch);
        assert_eq!(pick([12.0, 0.0, 0.0], along), NoMatch);
        assert_eq!(pick([-2.0, 0.0, 0.0], along), NoMatch);
        assert_eq!(pick([5.0, 0.0, 0.0], Some([1.0, 8.0e-4, 0.0])), One(100));
        assert_eq!(pick([5.0, 0.0, 0.0], Some([1.0, 1.2e-3, 0.0])), Open);
        assert_eq!(pick([5.0, 0.0, 0.0], Some([1.0, 1.0, 0.0])), Open);
        assert_eq!(pick([5.0, 0.0, 0.0], Some([0.0, 0.0, 1.0])), Open);
        assert_eq!(pick([5.0, 0.0, 0.0], None), Open);
    }

    #[test]
    fn a_circle_matches_a_closed_edge_on_it() {
        let pick = |points, tangent| one_edge_pick(points, tangent, circle(3.0));
        let (east, west) = ([3.0, 0.0, 1.0], [-3.0, 0.0, 1.0]);
        let along = [0.0, -1.0, 0.0];
        assert_eq!(pick([east, west, east], along), One(100));
        assert_eq!(
            pick([[4.0, 0.0, 1.0], west, [4.0, 0.0, 1.0]], along),
            NoMatch
        );
        assert_eq!(pick([east, [-4.0, 0.0, 1.0], east], along), NoMatch);
        assert_eq!(pick([east, west, [0.0, 3.0, 1.0]], along), NoMatch);
        assert_eq!(pick([east, [3.0, 0.0, 9.0], east], along), NoMatch);
        assert_eq!(pick([east, west, east], [0.0, -1.0, 8.0e-4]), One(100));
        assert_eq!(pick([east, west, east], [0.0, -1.0, 1.2e-3]), Open);
        assert_eq!(pick([east, west, east], [8.0e-4, -1.0, 0.0]), One(100));
        assert_eq!(pick([east, west, east], [1.2e-3, -1.0, 0.0]), Open);
        assert_eq!(pick([east, west, east], [0.0, -0.5, 0.75_f64.sqrt()]), Open);
        assert_eq!(pick([east, west, east], [1.0, -1.0, 0.0]), Open);
    }

    #[test]
    fn an_arc_matches_an_edge_with_its_ends_and_its_middle() {
        use cadmpeg_ir::scalar::Angle;
        let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
        let pick = |middle: [f64; 2], tangent| {
            let arc = SketchGeometry::arc(
                Point2::new(0.0, 0.0),
                Length::new(3.0).unwrap(),
                Angle::new(0.0).unwrap(),
                Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            )
            .unwrap();
            one_edge_pick(
                [
                    [3.0, 0.0, 1.0],
                    [middle[0], middle[1], 1.0],
                    [0.0, 3.0, 1.0],
                ],
                tangent,
                arc,
            )
        };
        assert_eq!(pick([half, half], [-1.0, 1.0, 0.0]), One(100));
        assert_eq!(pick([half, half], [-1.0, 1.0, 1.0]), Open);
        assert_eq!(pick([1.5, 1.5], [-1.0, 1.0, 0.0]), NoMatch);
        assert_eq!(pick([-half, -half], [-1.0, 1.0, 0.0]), NoMatch);
    }
}
