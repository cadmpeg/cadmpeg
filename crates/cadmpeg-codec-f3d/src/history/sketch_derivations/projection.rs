// SPDX-License-Identifier: Apache-2.0
//! Whether the stored results of a sketch derivation are the exact projection
//! of one historical edge onto the plane of the sketch.
//!
//! Only straight and circular edges take part: their stored ends, interior
//! sample and axis determine the whole projection.

use cadmpeg_ir::math::{Point3, Vector3};

use crate::design::face_resolve::placement_origin;
use crate::history_records::AsmHistoricalTopology;
use crate::records::feature::scope_layout::sole;
use crate::records::sketch_geometry::SketchCurveGeometry;
use crate::records::sketch_placement::DesignSketchPlacement;

/// Largest distance in millimetres between a stored sketch point and the
/// projected point that it equals.
const EPS_PROJECTION: f64 = 1.0e-5;
/// Largest sine or cosine of a right or zero angle between unit directions.
const EPS_DIRECTION: f64 = 1.0e-9;

/// The stored geometry of one result of a derivation, in sketch coordinates.
#[derive(Clone, Copy)]
pub(super) enum ResultGeometry<'a> {
    Point(Point3),
    Curve(&'a SketchCurveGeometry),
}

/// The local coordinates of a placed sketch.
pub(super) struct SketchAxes {
    origin: Point3,
    axes: [Vector3; 3],
}

impl SketchAxes {
    /// `foot_origin` states that the placement is in the set of
    /// `work_planes::foot_origin_placements`.
    pub(super) fn of(placement: &DesignSketchPlacement, foot_origin: bool) -> Self {
        let matrix = placement.transform();
        let column =
            |index: usize| Vector3::new(matrix[0][index], matrix[1][index], matrix[2][index]);
        Self {
            origin: placement_origin(placement, foot_origin),
            axes: [column(0), column(1), column(2)],
        }
    }

    fn direction(&self, vector: Vector3) -> Vector3 {
        let [u, v, normal] = self.axes;
        Vector3::new(vector.dot(u), vector.dot(v), vector.dot(normal))
    }

    fn point(&self, point: Point3) -> Point3 {
        let local = self.direction(point.vector_from(self.origin));
        Point3::new(local.x, local.y, local.z)
    }
}

/// The part of a circle that an edge covers.
struct Arc {
    center: Point3,
    axis: Vector3,
    start: Point3,
    interior: Point3,
    end: Point3,
}

impl Arc {
    fn radius(&self) -> f64 {
        self.start.distance(self.center)
    }

    fn closed(&self) -> bool {
        same(self.start, self.end)
    }

    /// The angle about the axis from the start to a point of the circle.
    fn angle(&self, point: Point3) -> f64 {
        let start = self.start.vector_from(self.center);
        let to = point.vector_from(self.center);
        self.axis
            .dot(start.cross(to))
            .atan2(start.dot(to))
            .rem_euclid(std::f64::consts::TAU)
    }

    /// Whether the edge covers a point of its circle.
    fn covers(&self, point: Point3) -> bool {
        let end = self.angle(self.end);
        self.closed() || (self.angle(point) < end) == (self.angle(self.interior) < end)
    }
}

/// The projection of an edge onto the sketch plane, at the depth zero.
enum Projection {
    /// A segment between two of the landmarks, which contains all of them: the
    /// ends of the edge, and the points where a circle that is perpendicular to
    /// the plane turns back.
    Segment(Vec<Point3>),
    /// A circular edge that is parallel to the plane.
    Arc(Arc),
}

impl Projection {
    fn of(topology: &AsmHistoricalTopology, edge: i64, axes: &SketchAxes) -> Option<Self> {
        let ends = sole(topology.edge_vertices.iter().filter(|row| row.edge == edge))?;
        let position = |vertex: i64| {
            let bound = sole(
                topology
                    .vertex_points
                    .iter()
                    .filter(|row| row.entity == vertex),
            )?;
            let held = sole(
                topology
                    .point_positions
                    .iter()
                    .filter(|row| row.point == bound.carrier),
            )?;
            Some(axes.point(held.position))
        };
        let (start, end) = (position(ends.start_vertex)?, position(ends.end_vertex)?);
        let sample = sole(topology.edge_samples.iter().filter(|row| row.edge == edge))?;
        let interior = axes.point(sample.interior);
        let curve = sole(topology.edge_curves.iter().filter(|row| row.entity == edge))?.carrier?;
        let carrier = sole(topology.curve_axes.iter().filter(|row| row.curve == curve))?;
        let center = axes.point(carrier.origin);
        let axis = axes.direction(carrier.direction).unit()?;

        let offsets = [start, interior, end].map(|point| point.vector_from(center));
        if offsets
            .iter()
            .all(|offset| offset.cross(axis).norm() <= EPS_PROJECTION)
        {
            return Some(Self::Segment(vec![flat(start), flat(end)]));
        }
        let radius = offsets[0].norm();
        if !offsets.iter().all(|offset| {
            offset.dot(axis).abs() <= EPS_PROJECTION
                && (offset.norm() - radius).abs() <= EPS_PROJECTION
        }) {
            return None;
        }
        let arc = Arc {
            center,
            axis,
            start,
            interior,
            end,
        };
        if 1.0 - axis.z.abs() <= EPS_DIRECTION {
            return Some(Self::Arc(Arc {
                center: flat(center),
                axis: Vector3::new(0.0, 0.0, axis.z.signum()),
                start: flat(start),
                interior: flat(interior),
                end: flat(end),
            }));
        }
        if axis.z.abs() > EPS_DIRECTION {
            return None;
        }
        let along = Vector3::new(-axis.y, axis.x, 0.0);
        let turns = [radius, -radius].map(|reach| center.translated(along, reach));
        let mut landmarks = vec![flat(start), flat(end)];
        landmarks.extend(turns.into_iter().filter(|turn| arc.covers(*turn)).map(flat));
        Some(Self::Segment(landmarks))
    }

    fn is_curve(&self, curve: &SketchCurveGeometry) -> bool {
        match (self, curve) {
            (Self::Segment(landmarks), SketchCurveGeometry::Line { start, end, .. }) => {
                let ends = [start.get(), end.get()];
                !same(ends[0], ends[1])
                    && ends
                        .iter()
                        .all(|end| landmarks.iter().any(|mark| same(*mark, *end)))
                    && landmarks.iter().all(|mark| {
                        mark.distance(ends[0]) + mark.distance(ends[1])
                            <= ends[0].distance(ends[1]) + EPS_PROJECTION
                    })
            }
            (
                Self::Arc(arc),
                SketchCurveGeometry::Arc {
                    center,
                    normal,
                    reference_direction,
                    radius,
                    start_angle,
                    end_angle,
                },
            ) => {
                let (center, radius) = (center.get(), radius.get());
                let across = normal.as_raw().cross(*reference_direction.as_raw());
                let at = |angle: f64| {
                    center
                        .translated(*reference_direction.as_raw(), radius * angle.cos())
                        .translated(across, radius * angle.sin())
                };
                let [first, middle, last] = [
                    start_angle.get(),
                    start_angle.get().midpoint(end_angle.get()),
                    end_angle.get(),
                ]
                .map(at);
                same(center, arc.center)
                    && (radius - arc.radius()).abs() <= EPS_PROJECTION
                    && 1.0 - normal.as_raw().z.abs() <= EPS_DIRECTION
                    && if arc.closed() {
                        same(first, last) && !same(first, middle)
                    } else {
                        arc.covers(middle)
                            && ((same(first, arc.start) && same(last, arc.end))
                                || (same(first, arc.end) && same(last, arc.start)))
                    }
            }
            _ => false,
        }
    }

    fn has_end(&self, point: Point3) -> bool {
        match self {
            Self::Segment(landmarks) => landmarks.iter().any(|mark| same(*mark, point)),
            Self::Arc(arc) => same(arc.start, point) || same(arc.end, point),
        }
    }
}

/// Whether every result is the exact projection of the edge `edge` or an end
/// of it, and the results are more than one point.
pub(super) fn results_are_projection(
    topology: &AsmHistoricalTopology,
    edge: i64,
    axes: &SketchAxes,
    results: &[ResultGeometry<'_>],
) -> bool {
    let Some(projection) = Projection::of(topology, edge, axes) else {
        return false;
    };
    let mut points = results.iter().filter_map(|result| match result {
        ResultGeometry::Point(point) => Some(*point),
        ResultGeometry::Curve(_) => None,
    });
    let determined = results
        .iter()
        .any(|result| matches!(result, ResultGeometry::Curve(_)))
        || points
            .next()
            .is_some_and(|first| points.any(|point| !same(first, point)));
    determined
        && results.iter().all(|result| match result {
            ResultGeometry::Point(point) => projection.has_end(*point),
            ResultGeometry::Curve(curve) => projection.is_curve(curve),
        })
}

fn flat(point: Point3) -> Point3 {
    Point3::new(point.x, point.y, 0.0)
}

fn same(left: Point3, right: Point3) -> bool {
    left.distance(right) <= EPS_PROJECTION
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalCurveAxis, AsmHistoricalEdge,
        AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding, AsmHistoricalPoint,
    };
    use std::f64::consts::{FRAC_PI_2, PI, TAU};

    const X: Vector3 = Vector3 {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    const Y: Vector3 = Vector3 {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    const Z: Vector3 = Vector3 {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    fn at(x: f64, y: f64, z: f64) -> Point3 {
        Point3::new(x, y, z)
    }

    /// The edge 1 from `start` through `interior` to `end` on a carrier with
    /// the axis `axis` at `origin`.
    fn edge(
        [start, interior, end]: [Point3; 3],
        origin: Point3,
        direction: Vector3,
    ) -> AsmHistoricalTopology {
        AsmHistoricalTopology {
            edge_vertices: vec![AsmHistoricalEdge {
                edge: 1,
                start_vertex: 2,
                end_vertex: 3,
            }]
            .into(),
            vertex_points: [(2, 4), (3, 5)]
                .map(|(entity, carrier)| AsmHistoricalCarrierBinding { entity, carrier })
                .to_vec()
                .into(),
            point_positions: [(4, start), (5, end)]
                .map(|(point, position)| AsmHistoricalPoint { point, position })
                .to_vec()
                .into(),
            edge_samples: vec![AsmHistoricalEdgeSample {
                edge: 1,
                interior,
                tangent: None,
                bounds: None,
                carrier: None,
            }]
            .into(),
            edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 1,
                carrier: Some(6),
            }]
            .into(),
            curve_axes: vec![AsmHistoricalCurveAxis {
                curve: 6,
                origin,
                direction,
            }]
            .into(),
            ..AsmHistoricalTopology::default()
        }
    }

    fn confirmed(topology: &AsmHistoricalTopology, results: &[ResultGeometry<'_>]) -> bool {
        let axes = SketchAxes {
            origin: at(0.0, 0.0, 0.0),
            axes: [X, Y, Z],
        };
        results_are_projection(topology, 1, &axes, results)
    }

    fn line(start: Point3, end: Point3) -> SketchCurveGeometry {
        let direction = end.vector_from(start).unit().unwrap();
        SketchCurveGeometry::line(start, end, direction, Z).unwrap()
    }

    fn arc(center: Point3, radius: f64, start: f64, end: f64) -> SketchCurveGeometry {
        SketchCurveGeometry::arc(center, Z, X, radius, start, end).unwrap()
    }

    #[test]
    fn a_circle_perpendicular_to_the_sketch_projects_to_its_diameter() {
        // A circle of radius 2 about (3, 0, 7) in the plane y = 0.
        let center = at(3.0, 0.0, 7.0);
        let seam = at(3.0, 0.0, 9.0);
        let closed = edge([seam, at(3.0, 0.0, 5.0), seam], center, Y);
        let (low, high) = (at(1.0, 0.0, 0.0), at(5.0, 0.0, 0.0));
        let diameter = line(high, low);
        assert!(confirmed(&closed, &[ResultGeometry::Curve(&diameter)]));
        assert!(confirmed(
            &closed,
            &[ResultGeometry::Point(low), ResultGeometry::Point(high)]
        ));
        assert!(!confirmed(&closed, &[ResultGeometry::Point(low)]));
        assert!(!confirmed(
            &closed,
            &[ResultGeometry::Point(low), ResultGeometry::Point(low)]
        ));
        let half = line(at(3.0, 0.0, 0.0), high);
        assert!(!confirmed(&closed, &[ResultGeometry::Curve(&half)]));

        // The quarter from the seam to (5, 0, 7), and the other three quarters.
        let diagonal = 2.0_f64.sqrt();
        let end = at(5.0, 0.0, 7.0);
        let near = at(3.0 + diagonal, 0.0, 7.0 + diagonal);
        let far = at(3.0 - diagonal, 0.0, 7.0 - diagonal);
        let quarter = edge([seam, near, end], center, Y);
        assert!(confirmed(&quarter, &[ResultGeometry::Curve(&half)]));
        assert!(!confirmed(&quarter, &[ResultGeometry::Curve(&diameter)]));
        let rest = edge([seam, far, end], center, Y);
        assert!(!confirmed(&rest, &[ResultGeometry::Curve(&half)]));
        assert!(confirmed(&rest, &[ResultGeometry::Curve(&diameter)]));
    }

    #[test]
    fn a_circle_parallel_to_the_sketch_projects_to_an_equal_arc() {
        let center = at(3.0, 1.0, 7.0);
        let (start, end) = (at(5.0, 1.0, 7.0), at(1.0, 1.0, 7.0));
        let upper = edge([start, at(3.0, 3.0, 7.0), end], center, Z);
        let flat_center = at(3.0, 1.0, 0.0);
        let matches = |topology: &AsmHistoricalTopology, geometry: SketchCurveGeometry| {
            confirmed(topology, &[ResultGeometry::Curve(&geometry)])
        };
        assert!(matches(&upper, arc(flat_center, 2.0, 0.0, PI)));
        assert!(!matches(&upper, arc(flat_center, 2.0, PI, TAU)));
        assert!(!matches(&upper, arc(flat_center, 2.0, 0.0, FRAC_PI_2)));
        assert!(!matches(&upper, arc(flat_center, 2.0, 0.0, TAU)));

        let closed = edge([start, end, start], center, Z);
        assert!(matches(&closed, arc(flat_center, 2.0, 0.0, TAU)));
        assert!(!matches(&closed, arc(flat_center, 2.5, 0.0, TAU)));
        assert!(!matches(&closed, arc(at(4.0, 1.0, 0.0), 2.0, 0.0, TAU)));
        assert!(!matches(&closed, arc(flat_center, 2.0, 0.0, PI)));
    }

    #[test]
    fn an_edge_that_is_not_fully_known_confirms_no_result() {
        let ends = [at(0.0, 0.0, 1.0), at(1.0, 0.0, 1.0), at(2.0, 0.0, 1.0)];
        let straight = line(at(0.0, 0.0, 0.0), at(2.0, 0.0, 0.0));
        let results = [ResultGeometry::Curve(&straight)];
        let known = edge(ends, ends[0], X);
        assert!(confirmed(&known, &results));

        let mut no_sample = known.clone();
        no_sample.edge_samples = Vec::new().into();
        assert!(!confirmed(&no_sample, &results));
        let mut no_axis = known;
        no_axis.curve_axes = Vec::new().into();
        assert!(!confirmed(&no_axis, &results));
        // A circle that is neither parallel nor perpendicular to the sketch.
        let half = 0.5_f64.sqrt();
        let tilted = edge(
            [
                at(2.0, 0.0, 0.0),
                at(0.0, 2.0 * half, 2.0 * half),
                at(-2.0, 0.0, 0.0),
            ],
            at(0.0, 0.0, 0.0),
            Vector3::new(0.0, -half, half),
        );
        assert!(!confirmed(&tilted, &results));
    }
}
