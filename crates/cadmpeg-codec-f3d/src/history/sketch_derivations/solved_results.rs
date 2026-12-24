// SPDX-License-Identifier: Apache-2.0
//! The source of a projection from its solved result curves.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cadmpeg_core::collections::unique_values;
use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::design::sketches::{SketchFrame, SketchGeometry};
use crate::history::topology_cache::BoundaryEdges;
use crate::history_records::AsmHistoricalTopology;

/// Largest distance in millimetres between a projected edge and a solved
/// result curve at each compared point.
const EPS_RESULT_MATCH_MM: f64 = 1.0e-3;

/// Largest sine of the angle between two directions that count as parallel.
const EPS_RESULT_DIRECTION: f64 = 1.0e-3;

/// Side in millimetres of the cells that index the ends of the result curves.
const CELL_MM: f64 = 1.0e-2;

/// The three points of an edge, and its unit tangent at the middle.
#[derive(Clone, Copy)]
struct EdgeTrace {
    points: [Point3; 3],
    tangent: Option<Vector3>,
}

/// The start, the middle of the parameter range, and the end of each live edge
/// that has all three.
pub(super) struct EdgeTraces(HashMap<i64, EdgeTrace>);

impl EdgeTraces {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let positions = unique_values(
            topology
                .point_positions
                .iter()
                .map(|point| (point.point, point.position)),
        );
        let points = unique_values(
            topology
                .vertex_points
                .iter()
                .map(|binding| (binding.entity, binding.carrier)),
        );
        let middles = unique_values(
            topology
                .edge_samples
                .iter()
                .map(|sample| (sample.edge, (sample.interior, sample.tangent))),
        );
        let vertices = unique_values(
            topology
                .edge_vertices
                .iter()
                .map(|edge| (edge.edge, [edge.start_vertex, edge.end_vertex])),
        );
        let position = |vertex: i64| *positions.get(&(*points.get(&vertex)?)?)?;
        Self(
            topology
                .edges
                .iter()
                .filter_map(|&edge| {
                    let [start, end] = (*vertices.get(&edge)?)?;
                    let (middle, tangent) = (*middles.get(&edge)?)?;
                    Some((
                        edge,
                        EdgeTrace {
                            points: [position(start)?, middle, position(end)?],
                            tangent,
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

/// An edge on the plane of the sketch.
struct Projected {
    points: [Point2; 3],
    /// The projection of the unit tangent at the middle.
    tangent: Option<[f64; 2]>,
}

/// The entity that solved results select in one model state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResultPick {
    /// No admitted entity projects to the results.
    NoMatch,
    One(i64),
    /// Several entities can project to the results, or the comparison does not
    /// settle one.
    Open,
}

/// How an entity compares with the results.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    No,
    /// The compared points agree, and a direction differs or is unknown, or
    /// an edge is not read.
    Unsettled,
    Yes,
}

/// The solved result curves of one projection, on the plane of its sketch.
pub(super) struct SolvedResults {
    origin: Point3,
    axes: [Vector3; 2],
    curves: Vec<ResultCurve>,
    /// The lines and the arcs by the cell of each end.
    ends: HashMap<[u64; 2], Vec<usize>>,
    circles: Vec<usize>,
}

impl SolvedResults {
    /// `None` where a curve is not a line, an arc, or a circle, and where
    /// there is no curve.
    pub(super) fn new(frame: &SketchFrame, results: &[SketchGeometry]) -> Option<Self> {
        let u = frame.u_axis.unit_nonzero()?;
        let normal = frame.normal.unit_nonzero()?;
        let curves = results
            .iter()
            .map(ResultCurve::new)
            .collect::<Option<Vec<_>>>()?;
        if curves.is_empty() {
            return None;
        }
        let mut ends_by_cell = HashMap::<_, Vec<_>>::new();
        let mut circles = Vec::new();
        for (index, curve) in curves.iter().enumerate() {
            match curve {
                ResultCurve::Line { ends } | ResultCurve::Arc { ends, .. } => {
                    for key in ends
                        .iter()
                        .map(|end| cell(*end, [0.0, 0.0]))
                        .collect::<BTreeSet<_>>()
                    {
                        ends_by_cell.entry(key).or_default().push(index);
                    }
                }
                ResultCurve::Circle { .. } => circles.push(index),
            }
        }
        Some(Self {
            origin: *frame.origin.as_raw(),
            axes: [u, normal.cross(u)],
            curves,
            ends: ends_by_cell,
            circles,
        })
    }

    /// The one edge that the references admit and whose projection is the one
    /// result curve. `references` gives the live faces of each reference, and
    /// `edges` its live edges. The edge is in the boundaries of two live faces
    /// that the references name and of a face of each reference that names
    /// faces, and it is an edge of each reference that names edges.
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
            .map(|faces| faces.iter().copied().collect::<HashSet<_>>())
            .collect::<Vec<_>>();
        if self.curves.len() != 1 || named.len() < 2 {
            return Ok(ResultPick::NoMatch);
        }
        let named_edges = edges
            .iter()
            .filter(|edges| !edges.is_empty())
            .map(|edges| edges.iter().copied().collect::<HashSet<_>>())
            .collect::<Vec<_>>();
        let mut faces_of = BTreeMap::<i64, Vec<i64>>::new();
        for face in named.iter().flatten().copied().collect::<BTreeSet<_>>() {
            let Some(edges) = boundaries.get(&face) else {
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
                Some(edge) => self
                    .fits(&edge, budget)?
                    .first()
                    .map_or(Fit::No, |(_, fit)| *fit),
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

    /// The one live face whose boundary projects to the result curves: each
    /// edge that does not project to a point is a result curve, and each result
    /// curve is an edge. A reference must name that face.
    pub(super) fn face(
        &self,
        references: &[Vec<i64>],
        live_faces: &[i64],
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> ResultPick {
        self.search_face(references, live_faces, boundaries, traces, budget)
            .unwrap_or(ResultPick::Open)
    }

    fn search_face(
        &self,
        references: &[Vec<i64>],
        live_faces: &[i64],
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<ResultPick, BudgetExhausted> {
        if self.curves.len() < 2 {
            return Ok(ResultPick::NoMatch);
        }
        let named = references
            .iter()
            .flatten()
            .copied()
            .collect::<BTreeSet<_>>();
        let mut found = None;
        for face in &named {
            let fit = self.bounds(*face, boundaries, traces, budget)?;
            if fit == Fit::No {
                continue;
            }
            if found.is_some() {
                return Ok(ResultPick::Open);
            }
            found = Some((*face, fit));
        }
        if found.is_none() {
            return Ok(ResultPick::NoMatch);
        }
        for face in live_faces {
            spend(budget)?;
            if !named.contains(face) && self.bounds(*face, boundaries, traces, budget)? != Fit::No {
                return Ok(ResultPick::Open);
            }
        }
        Ok(settled(found))
    }

    /// Whether the boundary of `face` projects to the result curves.
    fn bounds(
        &self,
        face: i64,
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<Fit, BudgetExhausted> {
        spend(budget)?;
        let Some(edges) = boundaries.get(&face) else {
            return Ok(Fit::Unsettled);
        };
        let mut matched = HashSet::new();
        let mut unread = false;
        let mut settled = true;
        for edge in edges {
            spend(budget)?;
            let Some(edge) = self.project(traces, *edge) else {
                unread = true;
                continue;
            };
            let [start, middle, end] = edge.points;
            if near(start, middle) && near(middle, end) {
                unread |= edge
                    .tangent
                    .is_none_or(|tangent| length(tangent) > EPS_RESULT_DIRECTION);
                continue;
            }
            let fits = self.fits(&edge, budget)?;
            if fits.is_empty() {
                return Ok(Fit::No);
            }
            settled &= fits.iter().all(|(_, fit)| *fit == Fit::Yes);
            matched.extend(fits.into_iter().map(|(index, _)| index));
        }
        Ok(if unread {
            Fit::Unsettled
        } else if matched.len() != self.curves.len() {
            Fit::No
        } else if settled {
            Fit::Yes
        } else {
            Fit::Unsettled
        })
    }

    fn project(&self, traces: &EdgeTraces, edge: i64) -> Option<Projected> {
        let trace = traces.0.get(&edge)?;
        let [u, v] = self.axes;
        Some(Projected {
            points: trace.points.map(|point| {
                let offset = point.vector_from(self.origin);
                Point2::new(offset.dot(u), offset.dot(v))
            }),
            tangent: trace
                .tangent
                .map(|tangent| [tangent.dot(u), tangent.dot(v)]),
        })
    }

    /// The result curves that agree with the points of `edge`.
    fn fits(
        &self,
        edge: &Projected,
        budget: &WorkBudget,
    ) -> Result<Vec<(usize, Fit)>, BudgetExhausted> {
        let steps = [-1.0, 0.0, 1.0];
        let by_end = steps
            .into_iter()
            .flat_map(|du| steps.map(|dv| cell(edge.points[0], [du, dv])))
            .filter_map(|key| self.ends.get(&key))
            .flatten();
        let mut fits = BTreeMap::new();
        for index in by_end.chain(&self.circles) {
            spend(budget)?;
            let fit = self.curves[*index].fit(edge);
            if fit != Fit::No {
                fits.insert(*index, fit);
            }
        }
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
            PlanarCurve::Line { start, end } => Some(Self::Line {
                ends: [start.get(), end.get()],
            }),
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            } => {
                let center = center.get();
                let at = |angle: f64| {
                    Point2::new(
                        center.u + radius.get() * angle.cos(),
                        center.v + radius.get() * angle.sin(),
                    )
                };
                let (start, end) = (start.get(), end.get());
                Some(Self::Arc {
                    ends: [at(start), at(end)],
                    middle: at(f64::midpoint(start, end)),
                    center,
                })
            }
            PlanarCurve::Circle { center, radius } => Some(Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }),
            _ => None,
        }
    }

    fn fit(&self, edge: &Projected) -> Fit {
        let [start, middle, end] = edge.points;
        let joins = |[first, last]: [Point2; 2]| {
            (near(start, first) && near(end, last)) || (near(start, last) && near(end, first))
        };
        let around = |center: Point2| {
            edge.tangent.is_some_and(|tangent| {
                1.0 - dot(tangent, tangent) <= EPS_RESULT_DIRECTION * EPS_RESULT_DIRECTION
                    && direction(center, middle)
                        .is_some_and(|radial| dot(radial, tangent).abs() <= EPS_RESULT_DIRECTION)
            })
        };
        let (points, tangent) = match self {
            Self::Line { ends } => {
                let along = direction(ends[0], ends[1]);
                let on = along.is_some_and(|along| {
                    let offset = [middle.u - ends[0].u, middle.v - ends[0].v];
                    let reach = dot(offset, along);
                    cross(along, offset).abs() <= EPS_RESULT_MATCH_MM
                        && reach >= -EPS_RESULT_MATCH_MM
                        && reach <= distance(ends[0], ends[1]) + EPS_RESULT_MATCH_MM
                });
                (
                    joins(*ends) && on,
                    along.zip(edge.tangent).is_some_and(|(along, tangent)| {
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
            Self::Circle { center, radius } => {
                let on = |point| (distance(point, *center) - radius).abs() <= EPS_RESULT_MATCH_MM;
                (
                    near(start, end) && !near(start, middle) && on(start) && on(middle),
                    around(*center),
                )
            }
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

fn length(vector: [f64; 2]) -> f64 {
    vector[0].hypot(vector[1])
}

/// The unit direction from `first` to `second`; `None` where they are one
/// point.
fn direction(first: Point2, second: Point2) -> Option<[f64; 2]> {
    let length = distance(first, second);
    (length > 0.0).then(|| [(second.u - first.u) / length, (second.v - first.v) / length])
}

/// The cell of a point, as the bits of its whole-number coordinates.
fn cell(point: Point2, shift: [f64; 2]) -> [u64; 2] {
    let index = |value: f64, shift: f64| ((value / CELL_MM).floor() + shift + 0.0).to_bits();
    [index(point.u, shift[0]), index(point.v, shift[1])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalEdge, AsmHistoricalEdgeSample, AsmHistoricalPoint,
    };
    use cadmpeg_ir::scalar::Length;

    /// A prism over the square of side 10 at the origin, 5 high: vertices 0 to
    /// 3 at the bottom and 4 to 7 at the top, edges 100 to 103 at the bottom,
    /// 104 to 107 at the top, and 108 to 111 upright.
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
                    AsmHistoricalEdgeSample {
                        edge: 100 + id(index),
                        interior: Point3::new(
                            f64::midpoint(start.x, end.x),
                            f64::midpoint(start.y, end.y),
                            f64::midpoint(start.z, end.z),
                        ),
                        tangent: end.vector_from(start).unit(),
                        bounds: None,
                        carrier: None,
                    }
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
        [
            (BOTTOM, vec![100, 101, 102, 103]),
            (TOP, vec![104, 105, 106, 107]),
            (FRONT, vec![100, 109, 104, 108]),
            (RIGHT, vec![101, 110, 105, 109]),
        ]
        .into_iter()
        .map(|(face, edges)| (face, edges.into_iter().collect()))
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
        live: &[i64],
    ) -> ResultPick {
        SolvedResults::new(&ground(), curves).unwrap().face(
            named,
            live,
            &boundaries(),
            &EdgeTraces::new(topology),
            &budget(),
        )
    }

    fn face(curves: &[SketchGeometry], named: &[Vec<i64>], live: &[i64]) -> ResultPick {
        face_of(&prism(), curves, named, live)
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

    /// The prism with the middle and the tangent of `edge` replaced.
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

    /// One edge between two faces, with its start, its middle, its end, and
    /// the tangent at its middle.
    fn one_edge(points: [[f64; 3]; 3], tangent: [f64; 3]) -> AsmHistoricalTopology {
        let [start, middle, end] = points.map(|[x, y, z]| Point3::new(x, y, z));
        AsmHistoricalTopology {
            edges: vec![100],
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
            edge_samples: vec![AsmHistoricalEdgeSample {
                edge: 100,
                interior: middle,
                tangent: Vector3::new(tangent[0], tangent[1], tangent[2]).unit(),
                bounds: None,
                carrier: None,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        }
    }

    fn one_edge_pick(
        points: [[f64; 3]; 3],
        tangent: [f64; 3],
        result: SketchGeometry,
    ) -> ResultPick {
        let faces = [
            (BOTTOM, HashSet::from_iter([100])),
            (FRONT, HashSet::from_iter([100])),
        ]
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

    use ResultPick::{NoMatch, One, Open};

    #[test]
    fn the_named_face_whose_boundary_gives_the_results_is_the_source() {
        let named = [vec![BOTTOM], vec![FRONT, RIGHT]];
        assert_eq!(
            face(&square(), &named, &[BOTTOM, FRONT, RIGHT]),
            One(BOTTOM)
        );
    }

    #[test]
    fn a_second_live_face_with_the_same_projection_gives_no_source() {
        let live = [BOTTOM, TOP, FRONT, RIGHT];
        assert_eq!(face(&square(), &[vec![BOTTOM]], &live), Open);
        assert_eq!(face(&square(), &[vec![BOTTOM, TOP]], &live), Open);
    }

    #[test]
    fn a_face_that_no_reference_names_is_not_a_source() {
        assert_eq!(face(&square(), &[vec![FRONT]], &[BOTTOM, FRONT]), NoMatch);
    }

    #[test]
    fn each_boundary_edge_and_each_result_must_match() {
        let live = [BOTTOM, FRONT];
        let named = [vec![BOTTOM]];
        assert_eq!(face(&square()[..3], &named, &live), NoMatch);
        let mut extra = square();
        extra.push(line([20.0, 0.0], [30.0, 0.0]));
        assert_eq!(face(&extra, &named, &live), NoMatch);
    }

    #[test]
    fn one_result_curve_names_no_face() {
        assert_eq!(
            face(&[line([0.0, 0.0], [10.0, 0.0])], &[vec![FRONT]], &[FRONT]),
            NoMatch
        );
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
    fn an_edge_of_several_results_is_not_a_source() {
        assert_eq!(edge(&square(), &[vec![BOTTOM], vec![FRONT]]), NoMatch);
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
            &[vec![FRONT]],
            &[BOTTOM, FRONT, RIGHT],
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
        assert_eq!(face_of(&topology, &square(), &named, &[BOTTOM]), Open);
        topology.edge_samples = Vec::new().into();
        assert_eq!(face_of(&topology, &square(), &named, &[BOTTOM]), Open);
    }

    #[test]
    fn a_second_live_face_with_no_read_edge_leaves_the_source_open() {
        let mut topology = prism();
        topology.edge_samples = topology
            .edge_samples
            .iter()
            .filter(|sample| !(104..108).contains(&sample.edge))
            .cloned()
            .collect::<Vec<_>>()
            .into();
        let pick = |live: &[i64]| face_of(&topology, &square(), &[vec![BOTTOM]], live);
        assert_eq!(pick(&[BOTTOM]), One(BOTTOM));
        assert_eq!(pick(&[BOTTOM, TOP]), Open);
    }

    #[test]
    fn an_edge_that_is_not_live_is_not_compared() {
        let mut topology = prism();
        topology.edges.retain(|edge| *edge != 100);
        assert_eq!(
            face_of(&topology, &square(), &[vec![BOTTOM]], &[BOTTOM]),
            Open
        );
    }

    #[test]
    fn an_edge_that_projects_to_a_point_needs_no_result() {
        let mut results = square();
        results.truncate(1);
        results.push(line([0.0, 0.0], [0.0, 10.0]));
        let mut faces = boundaries();
        faces.insert(FRONT, HashSet::from_iter([100, 108, 103]));
        let pick = |topology: &AsmHistoricalTopology| {
            SolvedResults::new(&ground(), &results).unwrap().face(
                &[vec![FRONT]],
                &[FRONT],
                &faces,
                &EdgeTraces::new(topology),
                &budget(),
            )
        };
        assert_eq!(pick(&prism()), One(FRONT));
        // The compared points of edge 108 are one point on the sketch plane,
        // and the edge leaves the direction of projection.
        let slanted = bent(108, [0.0, 0.0, 2.5], Some([1.0, 0.0, 0.0]));
        assert_eq!(pick(&slanted), Open);
        assert_eq!(pick(&bent(108, [0.0, 0.0, 2.5], None)), Open);
    }

    #[test]
    fn a_face_whose_boundary_is_not_read_leaves_the_source_open() {
        assert_eq!(face(&square(), &[vec![BOTTOM]], &[BOTTOM, 99]), Open);
        assert_eq!(face(&square(), &[vec![99]], &[99]), Open);
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM, 99], vec![FRONT]]), Open);
    }

    #[test]
    fn a_face_with_no_edge_is_not_a_source() {
        let mut faces = boundaries();
        faces.insert(99, HashSet::default());
        let found = SolvedResults::new(&ground(), &square()).unwrap().face(
            &[vec![BOTTOM, 99]],
            &[BOTTOM, 99],
            &faces,
            &EdgeTraces::new(&prism()),
            &budget(),
        );
        assert_eq!(found, One(BOTTOM));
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
                results.face(&[vec![BOTTOM]], &[BOTTOM], &boundaries(), &traces, &budget),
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
    fn a_slanted_edge_gives_the_line_of_its_projection() {
        assert_eq!(
            one_edge_pick(
                [[0.0, 0.0, 0.0], [5.0, 0.0, 5.0], [10.0, 0.0, 10.0]],
                [1.0, 0.0, 1.0],
                line([10.0, 0.0], [0.0, 0.0]),
            ),
            One(100)
        );
    }

    #[test]
    fn a_circle_matches_a_closed_edge_on_it() {
        let pick = |points, tangent| one_edge_pick(points, tangent, circle(3.0));
        let (east, west) = ([3.0, 0.0, 1.0], [-3.0, 0.0, 1.0]);
        let along = [0.0, -1.0, 0.0];
        assert_eq!(pick([east, west, east], along), One(100));
        // A closed edge that is not on the circle at its start or its middle.
        assert_eq!(
            pick([[4.0, 0.0, 1.0], west, [4.0, 0.0, 1.0]], along),
            NoMatch
        );
        assert_eq!(pick([east, [-4.0, 0.0, 1.0], east], along), NoMatch);
        // An open edge, and an edge whose compared points are one point.
        assert_eq!(pick([east, west, [0.0, 3.0, 1.0]], along), NoMatch);
        assert_eq!(pick([east, [3.0, 0.0, 9.0], east], along), NoMatch);
        // A tangent that leaves the sketch plane, then the normal of the
        // radius, by a sine on each side of the limit.
        assert_eq!(pick([east, west, east], [0.0, -1.0, 8.0e-4]), One(100));
        assert_eq!(pick([east, west, east], [0.0, -1.0, 1.2e-3]), Open);
        assert_eq!(pick([east, west, east], [8.0e-4, -1.0, 0.0]), One(100));
        assert_eq!(pick([east, west, east], [1.2e-3, -1.0, 0.0]), Open);
        // A circle in a plane that is tilted about the line of the points.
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

    #[test]
    fn a_result_that_is_no_line_arc_or_circle_gives_no_solved_results() {
        let point = SketchGeometry::point(Point2::new(0.0, 0.0)).unwrap();
        assert!(SolvedResults::new(&ground(), &[circle(3.0), point]).is_none());
        assert!(SolvedResults::new(&ground(), &[]).is_none());
    }
}
