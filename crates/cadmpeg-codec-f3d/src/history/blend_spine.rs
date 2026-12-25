// SPDX-License-Identifier: Apache-2.0
//! The edge that a constant-radius blend face replaces.

use super::topology_rows::unique_rows;
use crate::history_records::fast_map::{FastMap, FastSet};
use crate::history_records::keyed_rows::KeyedRows;
use crate::history_records::{
    AsmHistoricalCurveAxis, AsmHistoricalEdgeSample, AsmHistoricalOptionalCarrierBinding,
    AsmHistoricalTopology,
};
use cadmpeg_ir::geometry::parallel;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::UnitVector3;

const BLEND_SPINE_POSITION_TOLERANCE: f64 = 1.0e-6;
const BLEND_SPINE_DIRECTION_TOLERANCE: f64 = 1.0e-9;
const BLEND_RADIUS_DISTANCE_TOLERANCE: f64 = 1.0e-6;
const CYLINDER_ROW_RADIUS_TOLERANCE: f64 = 1.0e-6;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BlendSpine {
    /// A cylinder blend replaces a straight edge parallel to the cylinder axis.
    Line { direction: Vector3 },
    /// A torus blend replaces a circle around the torus axis.
    Circle { origin: Point3, direction: Vector3 },
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct EdgeGeometry {
    axis: Option<(Point3, Vector3)>,
    tangent: Option<Vector3>,
}

impl EdgeGeometry {
    pub(super) fn tangent(self) -> Option<Vector3> {
        self.tangent
    }

    pub(super) fn is_classified(self) -> bool {
        self.axis
            .is_some_and(|(origin, direction)| finite(origin) && direction.unit().is_some())
            && self.tangent.is_some_and(|tangent| tangent.unit().is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CylinderAxis {
    origin: Point3,
    direction: Vector3,
    radius: f64,
}

impl CylinderAxis {
    pub(super) fn distance(self, point: Point3) -> f64 {
        point.vector_from(self.origin).cross(self.direction).norm()
    }

    pub(super) fn clears(self, radius: f64, point: Point3) -> bool {
        self.distance(point) > radius + BLEND_RADIUS_DISTANCE_TOLERANCE
    }

    pub(super) fn meets(self, radius: f64, point: Point3) -> bool {
        (self.distance(point) - radius).abs() <= BLEND_RADIUS_DISTANCE_TOLERANCE
    }

    pub(super) fn position(self, point: Point3) -> f64 {
        point.vector_from(self.origin).dot(self.direction)
    }

    pub(super) fn has_radius(self, radius: f64) -> bool {
        (self.radius - radius).abs() <= CYLINDER_ROW_RADIUS_TOLERANCE
    }

    pub(super) fn touches(self, radius: f64, (origin, normal): (Point3, Vector3)) -> Option<bool> {
        let normal = normal.unit().filter(|_| finite(origin))?;
        Some(
            perpendicular(normal, self.direction)
                && (self.origin.vector_from(origin).dot(normal).abs() - radius).abs()
                    <= BLEND_RADIUS_DISTANCE_TOLERANCE,
        )
    }
}

pub(super) fn cylinder_axes(result: &AsmHistoricalTopology) -> FastMap<i64, CylinderAxis> {
    unique_rows(
        result
            .surface_cylinders
            .iter()
            .map(|row| (row.surface, (row.origin, row.axis, row.radius))),
    )
    .into_iter()
    .filter_map(|(surface, row)| {
        let (origin, axis, radius) = row?;
        let direction = axis.unit().filter(|_| finite(origin))?;
        Some((
            surface,
            CylinderAxis {
                origin,
                direction,
                radius,
            },
        ))
    })
    .collect()
}

pub(super) fn edge_points(topology: &AsmHistoricalTopology) -> FastMap<i64, Option<Point3>> {
    unique_rows(
        topology
            .edge_samples
            .iter()
            .map(|row| (row.edge, row.interior)),
    )
    .into_iter()
    .map(|(edge, point)| (edge, point.filter(|point| finite(*point))))
    .collect()
}

pub(super) fn edge_ends(topology: &AsmHistoricalTopology) -> FastMap<i64, Option<[Point3; 2]>> {
    let vertices = unique_rows(
        topology
            .edge_vertices
            .iter()
            .map(|row| (row.edge, [row.start_vertex, row.end_vertex])),
    );
    let points = unique_rows(
        topology
            .vertex_points
            .iter()
            .map(|row| (row.entity, row.carrier)),
    );
    let positions = unique_rows(
        topology
            .point_positions
            .iter()
            .map(|row| (row.point, row.position)),
    );
    let position = |vertex| {
        unique(&points, vertex)
            .and_then(|point| unique(&positions, point))
            .filter(|position| finite(*position))
    };
    vertices
        .into_iter()
        .map(|(edge, ends)| {
            let ends = ends.and_then(|[start, end]| Some([position(start)?, position(end)?]));
            (edge, ends)
        })
        .collect()
}

pub(super) fn plane_rows(
    topology: &AsmHistoricalTopology,
) -> FastMap<i64, Option<(Point3, Vector3)>> {
    let curved = topology
        .surface_cylinders
        .iter()
        .map(|row| row.surface)
        .chain(topology.surface_axes.iter().map(|row| row.surface))
        .chain(topology.surface_radii.iter().map(|row| row.surface))
        .collect::<FastSet<_>>();
    let mut planes = unique_rows(
        topology
            .surface_planes
            .iter()
            .map(|row| (row.surface, (row.origin, row.normal))),
    );
    for (surface, plane) in &mut planes {
        if curved.contains(surface) {
            *plane = None;
        }
    }
    planes
}

fn finite(point: Point3) -> bool {
    point.x.is_finite() && point.y.is_finite() && point.z.is_finite()
}

fn unique<V: Copy>(rows: &FastMap<i64, Option<V>>, slot: i64) -> Option<V> {
    rows.get(&slot).copied().flatten()
}

pub(super) fn blend_spines(result: &AsmHistoricalTopology) -> FastMap<i64, BlendSpine> {
    let cylinders = unique_rows(
        result
            .surface_cylinders
            .iter()
            .map(|row| (row.surface, row.axis)),
    );
    let axes = unique_rows(
        result
            .surface_axes
            .iter()
            .map(|row| (row.surface, (row.origin, row.direction))),
    );
    let radii = unique_rows(
        result
            .surface_radii
            .iter()
            .map(|row| (row.surface, row.radius)),
    );
    let mut spines = FastMap::with_capacity_and_hasher(
        result.surfaces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for &surface in &result.surfaces {
        let spine = match (cylinders.get(&surface), unique(&axes, surface)) {
            (Some(Some(axis)), _) => axis.unit().map(|direction| BlendSpine::Line { direction }),
            (None, Some((origin, axis))) if unique(&radii, surface).is_some() && finite(origin) => {
                axis.unit()
                    .map(|direction| BlendSpine::Circle { origin, direction })
            }
            _ => None,
        };
        if let Some(spine) = spine {
            spines.insert(surface, spine);
        }
    }
    spines
}

pub(super) struct EdgeRows<'a> {
    curves: KeyedRows<'a, AsmHistoricalOptionalCarrierBinding>,
    axes: KeyedRows<'a, AsmHistoricalCurveAxis>,
    samples: KeyedRows<'a, AsmHistoricalEdgeSample>,
}

impl<'a> EdgeRows<'a> {
    pub(super) fn new(topology: &'a AsmHistoricalTopology) -> Self {
        Self {
            curves: KeyedRows::new(&topology.edge_curves),
            axes: KeyedRows::new(&topology.curve_axes),
            samples: KeyedRows::new(&topology.edge_samples),
        }
    }

    pub(super) fn geometry(&self, edge: i64) -> EdgeGeometry {
        let axis = self
            .curves
            .sole(edge)
            .and_then(|binding| binding.carrier)
            .and_then(|curve| self.axes.sole(curve))
            .map(|row| (row.origin, row.direction));
        let tangent = self.samples.sole(edge).and_then(|sample| sample.tangent);
        EdgeGeometry { axis, tangent }
    }
}

fn parallel(left: Vector3, right: Vector3) -> bool {
    left.unit()
        .is_some_and(|left| left.cross(right).norm() <= BLEND_SPINE_DIRECTION_TOLERANCE)
}

fn perpendicular(left: Vector3, right: Vector3) -> bool {
    left.unit()
        .is_some_and(|left| left.dot(right).abs() <= BLEND_SPINE_DIRECTION_TOLERANCE)
}

impl BlendSpine {
    pub(super) fn rules_out(self, edge: EdgeGeometry) -> bool {
        let Some(tangent) = edge.tangent.filter(|tangent| tangent.unit().is_some()) else {
            return false;
        };
        match self {
            Self::Line { direction } => !parallel(tangent, direction),
            Self::Circle { direction, .. } => !perpendicular(tangent, direction),
        }
    }

    pub(super) fn admits(self, edge: EdgeGeometry) -> bool {
        let (Some((origin, axis)), Some(tangent)) = (edge.axis, edge.tangent) else {
            return false;
        };
        match self {
            Self::Line { direction } => parallel(axis, direction) && parallel(tangent, direction),
            Self::Circle {
                origin: centre,
                direction,
            } => {
                parallel(axis, direction)
                    && perpendicular(tangent, direction)
                    && origin.vector_from(centre).cross(direction).norm()
                        <= BLEND_SPINE_POSITION_TOLERANCE
            }
        }
    }
}

const SAME_SURFACE_POSITION_TOLERANCE: f64 = 1.0e-9;
const SAME_SURFACE_DIRECTION_TOLERANCE: f64 = 1.0e-9;

fn only_plane(topology: &AsmHistoricalTopology, surface: i64) -> Option<PlaneRow> {
    let mut planes = topology
        .surface_planes
        .iter()
        .filter(|row| row.surface == surface);
    let plane = planes.next()?;
    let curved = topology
        .surface_cylinders
        .iter()
        .any(|row| row.surface == surface)
        || topology
            .surface_axes
            .iter()
            .any(|row| row.surface == surface)
        || topology
            .surface_radii
            .iter()
            .any(|row| row.surface == surface);
    if planes.next().is_some() || curved {
        return None;
    }
    plane.point_normal()
}

fn only_cylinder(topology: &AsmHistoricalTopology, surface: i64) -> Option<CylinderRow> {
    let mut cylinders = topology
        .surface_cylinders
        .iter()
        .filter(|row| row.surface == surface);
    let cylinder = cylinders.next()?;
    let planar = topology
        .surface_planes
        .iter()
        .any(|row| row.surface == surface);
    if cylinders.next().is_some() || planar {
        return None;
    }
    Some((cylinder.axis_line()?, cylinder.radius))
}

pub(super) fn same_surface(
    (before, before_surface): (&AsmHistoricalTopology, i64),
    (after, after_surface): (&AsmHistoricalTopology, i64),
) -> bool {
    compare_surfaces(
        only_plane(before, before_surface),
        only_plane(after, after_surface),
        only_cylinder(before, before_surface),
        only_cylinder(after, after_surface),
    )
}

type PlaneRow = (Point3, UnitVector3);
type CylinderRow = ((Point3, UnitVector3), f64);

pub(super) struct SurfaceIndex {
    planes: FastMap<i64, Option<(Point3, Vector3)>>,
    cylinders: FastMap<i64, Option<(Point3, Vector3, f64)>>,
}

impl SurfaceIndex {
    pub(super) fn new(topology: &AsmHistoricalTopology) -> Self {
        let planes = plane_rows(topology);
        let mut cylinders = unique_rows(
            topology
                .surface_cylinders
                .iter()
                .map(|row| (row.surface, (row.origin, row.axis, row.radius))),
        );
        cylinders.retain(|id, _| !planes.contains_key(id));
        Self { planes, cylinders }
    }

    fn plane(&self, id: i64) -> Option<PlaneRow> {
        let (origin, normal) = unique(&self.planes, id)?;
        Some((origin, UnitVector3::normalized(normal)?))
    }

    fn cylinder(&self, id: i64) -> Option<CylinderRow> {
        let (origin, axis, radius) = unique(&self.cylinders, id)?;
        Some(((origin, UnitVector3::normalized(axis)?), radius))
    }

    pub(super) fn matches(&self, left: i64, other: &Self, right: i64) -> bool {
        compare_surfaces(
            self.plane(left),
            other.plane(right),
            self.cylinder(left),
            other.cylinder(right),
        )
    }
}

fn compare_surfaces(
    left_plane: Option<PlaneRow>,
    right_plane: Option<PlaneRow>,
    left_cylinder: Option<CylinderRow>,
    right_cylinder: Option<CylinderRow>,
) -> bool {
    if let (Some(left), Some(right)) = (left_plane, right_plane) {
        return parallel::planes(left, right, SAME_SURFACE_DIRECTION_TOLERANCE)
            .is_some_and(|(_, distance)| distance.abs() <= SAME_SURFACE_POSITION_TOLERANCE);
    }
    if let (Some((left, left_radius)), Some((right, right_radius))) =
        (left_cylinder, right_cylinder)
    {
        return (left_radius - right_radius).abs() <= SAME_SURFACE_POSITION_TOLERANCE
            && parallel::lines(left, right, SAME_SURFACE_DIRECTION_TOLERANCE)
                .is_some_and(|(_, distance)| distance <= SAME_SURFACE_POSITION_TOLERANCE);
    }
    false
}

#[cfg(test)]
mod tests;
