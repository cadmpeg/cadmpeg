// SPDX-License-Identifier: Apache-2.0
//! The source of a projection from its solved result curves.

use std::collections::{HashMap, HashSet};

use cadmpeg_core::decode::{BudgetExhausted, WorkBudget};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use crate::design::sketches::{SketchFrame, SketchGeometry};
use crate::history::topology_cache::BoundaryEdges;
use crate::history_records::AsmHistoricalTopology;

/// Largest distance in millimetres between a projected edge and a solved
/// result curve at each compared point.
const EPS_RESULT_MATCH_MM: f64 = 1.0e-3;

/// Side in millimetres of the cells that index the result curves.
const CELL_MM: f64 = 1.0e-2;

/// The most edges that one source search compares.
const MAX_SOURCE_SEARCH_WORK: usize = 4_000_000;

/// The start, the middle, and the end of each edge that has all three.
pub(super) struct EdgeTraces(HashMap<i64, [Point3; 3]>);

impl EdgeTraces {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let positions = unique(
            topology
                .point_positions
                .iter()
                .map(|point| (point.point, point.position)),
        );
        let points = unique(
            topology
                .vertex_points
                .iter()
                .map(|binding| (binding.entity, binding.carrier)),
        );
        let middles = unique(
            topology
                .edge_samples
                .iter()
                .map(|sample| (sample.edge, sample.interior)),
        );
        let vertices = unique(
            topology
                .edge_vertices
                .iter()
                .map(|edge| (edge.edge, [edge.start_vertex, edge.end_vertex])),
        );
        let position = |vertex: i64| *positions.get(&(*points.get(&vertex)?)?)?;
        Self(
            vertices
                .iter()
                .filter_map(|(&edge, ends)| {
                    let [start, end] = (*ends)?;
                    Some((
                        edge,
                        [position(start)?, (*middles.get(&edge)?)?, position(end)?],
                    ))
                })
                .collect(),
        )
    }
}

/// The value of each key; `None` for a key that repeats.
fn unique<T>(entries: impl Iterator<Item = (i64, T)>) -> HashMap<i64, Option<T>> {
    let mut out = HashMap::new();
    for (key, value) in entries {
        out.entry(key)
            .and_modify(|slot| *slot = None)
            .or_insert(Some(value));
    }
    out
}

enum ResultCurve {
    /// The two ends and the middle of a line or an arc.
    Segment {
        ends: [Point2; 2],
        middle: Point2,
    },
    Circle {
        center: Point2,
        radius: f64,
    },
}

/// The solved result curves of one projection, on the plane of its sketch.
pub(super) struct SolvedResults {
    origin: Point3,
    axes: [Vector3; 2],
    curves: Vec<ResultCurve>,
    segments: HashMap<[u64; 2], Vec<usize>>,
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
        let mut segments = HashMap::<_, Vec<_>>::new();
        let mut circles = Vec::new();
        for (index, curve) in curves.iter().enumerate() {
            match curve {
                ResultCurve::Segment { middle, .. } => {
                    segments
                        .entry(cell(*middle, [0.0, 0.0]))
                        .or_default()
                        .push(index);
                }
                ResultCurve::Circle { .. } => circles.push(index),
            }
        }
        Some(Self {
            origin: *frame.origin.as_raw(),
            axes: [u, normal.cross(u)],
            curves,
            segments,
            circles,
        })
    }

    /// The one edge that the references admit and whose projection is the one
    /// result curve. `references` gives the live faces of each reference, and
    /// `edges` its live edges. The edge is in the boundary of a face of each
    /// reference that names faces, and it is an edge of each reference that
    /// names edges.
    pub(super) fn edge(
        &self,
        references: &[Vec<i64>],
        edges: &[Vec<i64>],
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
    ) -> Option<i64> {
        if self.curves.len() != 1 {
            return None;
        }
        let mut named = references.iter().filter(|faces| !faces.is_empty());
        let edges_of = |faces: &Vec<i64>| {
            faces
                .iter()
                .filter_map(|face| boundaries.get(face))
                .flatten()
                .copied()
                .collect::<HashSet<_>>()
        };
        let mut shared = edges_of(named.next()?);
        let mut compared = 1;
        for faces in named {
            let edges = edges_of(faces);
            shared.retain(|edge| edges.contains(edge));
            compared += 1;
        }
        if compared < 2 {
            return None;
        }
        for named in edges.iter().filter(|named| !named.is_empty()) {
            shared.retain(|edge| named.contains(edge));
        }
        only(
            shared
                .into_iter()
                .filter(|edge| !self.matches(traces, *edge).is_empty()),
        )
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
    ) -> Option<i64> {
        if self.curves.len() < 2 {
            return None;
        }
        let budget = WorkBudget::new(MAX_SOURCE_SEARCH_WORK);
        let named = references.iter().flatten().copied().collect::<HashSet<_>>();
        let mut found = None;
        for faces in [
            named.iter().copied().collect::<Vec<_>>(),
            live_faces
                .iter()
                .copied()
                .filter(|face| !named.contains(face))
                .collect(),
        ] {
            for face in faces {
                match self.bounds(face, boundaries, traces, &budget) {
                    Ok(true) if found.is_some() => return None,
                    Ok(true) => found = Some(face),
                    Ok(false) => {}
                    Err(BudgetExhausted) => return None,
                }
            }
            found?;
        }
        found
    }

    /// Whether the boundary of `face` projects to the result curves.
    fn bounds(
        &self,
        face: i64,
        boundaries: &BoundaryEdges,
        traces: &EdgeTraces,
        budget: &WorkBudget,
    ) -> Result<bool, BudgetExhausted> {
        let Some(edges) = boundaries.get(&face) else {
            return Ok(false);
        };
        let mut matched = HashSet::new();
        for edge in edges {
            if !budget.charge() {
                return Err(BudgetExhausted);
            }
            let Some(trace) = self.project(traces, *edge) else {
                return Ok(false);
            };
            if near(trace[0], trace[1]) && near(trace[1], trace[2]) {
                continue;
            }
            let curves = self.matches(traces, *edge);
            if curves.is_empty() {
                return Ok(false);
            }
            matched.extend(curves);
        }
        Ok(matched.len() == self.curves.len())
    }

    fn project(&self, traces: &EdgeTraces, edge: i64) -> Option<[Point2; 3]> {
        Some(traces.0.get(&edge)?.map(|point| {
            let offset = point.vector_from(self.origin);
            Point2::new(offset.dot(self.axes[0]), offset.dot(self.axes[1]))
        }))
    }

    /// The result curves that the projection of `edge` equals.
    fn matches(&self, traces: &EdgeTraces, edge: i64) -> Vec<usize> {
        let Some([start, middle, end]) = self.project(traces, edge) else {
            return Vec::new();
        };
        let steps = [-1.0, 0.0, 1.0];
        let near_segments = steps
            .into_iter()
            .flat_map(|du| steps.map(|dv| cell(middle, [du, dv])))
            .filter_map(|key| self.segments.get(&key))
            .flatten();
        near_segments
            .chain(&self.circles)
            .copied()
            .filter(|index| match &self.curves[*index] {
                ResultCurve::Segment {
                    ends: [first, last],
                    middle: solved,
                } => {
                    near(middle, *solved)
                        && ((near(start, *first) && near(end, *last))
                            || (near(start, *last) && near(end, *first)))
                }
                ResultCurve::Circle { center, radius } => {
                    let on =
                        |point| (distance(point, *center) - radius).abs() <= EPS_RESULT_MATCH_MM;
                    near(start, end) && !near(start, middle) && on(start) && on(middle)
                }
            })
            .collect()
    }
}

impl ResultCurve {
    fn new(geometry: &SketchGeometry) -> Option<Self> {
        let SketchGeometry::Curve(curve) = geometry else {
            return None;
        };
        match curve {
            PlanarCurve::Line { start, end } => {
                let (start, end) = (start.get(), end.get());
                Some(Self::Segment {
                    ends: [start, end],
                    middle: Point2::new((start.u + end.u) / 2.0, (start.v + end.v) / 2.0),
                })
            }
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
                Some(Self::Segment {
                    ends: [at(start), at(end)],
                    middle: at((start + end) / 2.0),
                })
            }
            PlanarCurve::Circle { center, radius } => Some(Self::Circle {
                center: center.get(),
                radius: radius.get(),
            }),
            _ => None,
        }
    }
}

fn distance(first: Point2, second: Point2) -> f64 {
    (first.u - second.u).hypot(first.v - second.v)
}

fn near(first: Point2, second: Point2) -> bool {
    distance(first, second) <= EPS_RESULT_MATCH_MM
}

/// The cell of a point, as the bits of its whole-number coordinates.
fn cell(point: Point2, shift: [f64; 2]) -> [u64; 2] {
    let index = |value: f64, shift: f64| ((value / CELL_MM).floor() + shift + 0.0).to_bits();
    [index(point.u, shift[0]), index(point.v, shift[1])]
}

fn only(mut items: impl Iterator<Item = i64>) -> Option<i64> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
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
                        tangent: None,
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

    fn face(curves: &[SketchGeometry], named: &[Vec<i64>], live: &[i64]) -> Option<i64> {
        SolvedResults::new(&ground(), curves)?.face(
            named,
            live,
            &boundaries(),
            &EdgeTraces::new(&prism()),
        )
    }

    fn edge(curves: &[SketchGeometry], named: &[Vec<i64>]) -> Option<i64> {
        SolvedResults::new(&ground(), curves)?.edge(
            named,
            &[],
            &boundaries(),
            &EdgeTraces::new(&prism()),
        )
    }

    #[test]
    fn the_named_face_whose_boundary_gives_the_results_is_the_source() {
        let named = [vec![BOTTOM], vec![FRONT, RIGHT]];
        assert_eq!(
            face(&square(), &named, &[BOTTOM, FRONT, RIGHT]),
            Some(BOTTOM)
        );
    }

    #[test]
    fn a_second_live_face_with_the_same_projection_gives_no_source() {
        let live = [BOTTOM, TOP, FRONT, RIGHT];
        assert_eq!(face(&square(), &[vec![BOTTOM]], &live), None);
        assert_eq!(face(&square(), &[vec![BOTTOM, TOP]], &live), None);
    }

    #[test]
    fn a_face_that_no_reference_names_is_not_a_source() {
        assert_eq!(face(&square(), &[vec![FRONT]], &[BOTTOM, FRONT]), None);
    }

    #[test]
    fn each_boundary_edge_and_each_result_must_match() {
        let live = [BOTTOM, FRONT];
        let named = [vec![BOTTOM]];
        assert_eq!(face(&square()[..3], &named, &live), None);
        let mut extra = square();
        extra.push(line([20.0, 0.0], [30.0, 0.0]));
        assert_eq!(face(&extra, &named, &live), None);
    }

    #[test]
    fn one_result_curve_names_no_face() {
        assert_eq!(
            face(&[line([0.0, 0.0], [10.0, 0.0])], &[vec![FRONT]], &[FRONT]),
            None
        );
    }

    #[test]
    fn the_edge_between_the_named_faces_that_gives_the_result_is_the_source() {
        let result = [line([10.0, 0.0], [0.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM], vec![FRONT]]), Some(100));
        assert_eq!(
            edge(&result, &[vec![BOTTOM], Vec::new(), vec![FRONT]]),
            Some(100)
        );
    }

    #[test]
    fn two_edges_with_the_same_projection_give_no_source() {
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM, TOP], vec![FRONT]]), None);
    }

    #[test]
    fn an_edge_outside_a_named_face_is_not_a_source() {
        let result = [line([0.0, 0.0], [10.0, 0.0])];
        assert_eq!(edge(&result, &[vec![BOTTOM], vec![RIGHT]]), None);
        assert_eq!(edge(&result, &[vec![BOTTOM]]), None);
    }

    #[test]
    fn an_edge_of_several_results_is_not_a_source() {
        assert_eq!(edge(&square(), &[vec![BOTTOM], vec![FRONT]]), None);
    }

    #[test]
    fn a_result_farther_than_the_tolerance_does_not_match() {
        let shifted = |offset: f64| [line([0.0, offset], [10.0, offset])];
        let named = [vec![BOTTOM], vec![FRONT]];
        assert_eq!(edge(&shifted(5.0e-4), &named), Some(100));
        assert_eq!(edge(&shifted(-5.0e-4), &named), Some(100));
        assert_eq!(edge(&shifted(2.0e-3), &named), None);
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
        );
        assert_eq!(found, Some(FRONT));
    }

    #[test]
    fn an_edge_without_a_middle_gives_its_face_no_match() {
        let mut topology = prism();
        topology.edge_samples = Vec::new().into();
        let found = SolvedResults::new(&ground(), &square()).unwrap().face(
            &[vec![BOTTOM]],
            &[BOTTOM],
            &boundaries(),
            &EdgeTraces::new(&topology),
        );
        assert_eq!(found, None);
    }

    #[test]
    fn a_circle_matches_a_closed_edge_on_it() {
        let topology = AsmHistoricalTopology {
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 100,
                start_vertex: 0,
                end_vertex: 0,
            }]
            .into(),
            vertex_points: vec![AsmHistoricalCarrierBinding {
                entity: 0,
                carrier: 50,
            }]
            .into(),
            point_positions: vec![AsmHistoricalPoint {
                point: 50,
                position: Point3::new(3.0, 0.0, 1.0),
            }]
            .into(),
            edge_samples: vec![AsmHistoricalEdgeSample {
                edge: 100,
                interior: Point3::new(-3.0, 0.0, 1.0),
                tangent: None,
                bounds: None,
                carrier: None,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let faces = [
            (BOTTOM, HashSet::from([100])),
            (FRONT, HashSet::from([100])),
        ]
        .into_iter()
        .collect();
        let pick = |radius: f64| {
            let circle =
                SketchGeometry::circle(Point2::new(0.0, 0.0), Length::new(radius).unwrap())
                    .unwrap();
            SolvedResults::new(&ground(), &[circle]).unwrap().edge(
                &[vec![BOTTOM], vec![FRONT]],
                &[],
                &faces,
                &EdgeTraces::new(&topology),
            )
        };
        assert_eq!(pick(3.0), Some(100));
        assert_eq!(pick(4.0), None);
    }

    #[test]
    fn an_arc_matches_an_edge_with_its_ends_and_its_middle() {
        use cadmpeg_ir::scalar::Angle;
        let half = 3.0 * std::f64::consts::FRAC_1_SQRT_2;
        let topology = |middle: [f64; 2]| AsmHistoricalTopology {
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
            point_positions: [(50, 3.0, 0.0), (51, 0.0, 3.0)]
                .map(|(point, x, y)| AsmHistoricalPoint {
                    point,
                    position: Point3::new(x, y, 1.0),
                })
                .to_vec()
                .into(),
            edge_samples: vec![AsmHistoricalEdgeSample {
                edge: 100,
                interior: Point3::new(middle[0], middle[1], 1.0),
                tangent: None,
                bounds: None,
                carrier: None,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        };
        let faces = [
            (BOTTOM, HashSet::from([100])),
            (FRONT, HashSet::from([100])),
        ]
        .into_iter()
        .collect();
        let arc = SketchGeometry::arc(
            Point2::new(0.0, 0.0),
            Length::new(3.0).unwrap(),
            Angle::new(0.0).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        )
        .unwrap();
        let results = SolvedResults::new(&ground(), &[arc]).unwrap();
        let pick = |middle| {
            results.edge(
                &[vec![BOTTOM], vec![FRONT]],
                &[],
                &faces,
                &EdgeTraces::new(&topology(middle)),
            )
        };
        assert_eq!(pick([half, half]), Some(100));
        assert_eq!(pick([1.5, 1.5]), None);
    }
}
