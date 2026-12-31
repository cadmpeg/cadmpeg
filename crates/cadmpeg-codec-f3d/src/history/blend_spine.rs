// SPDX-License-Identifier: Apache-2.0
//! The edge that a constant-radius blend face replaces.

use cadmpeg_f3d_native::history_records::fast_map::{FastMap, FastSet};
use cadmpeg_f3d_native::history_records::keyed_rows::{unique_rows, KeyedRows};
use cadmpeg_f3d_native::history_records::surface_rows::StateRows;
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCurveAxis, AsmHistoricalCylinder, AsmHistoricalEdgeSample,
    AsmHistoricalOptionalCarrierBinding, AsmHistoricalSurfaceAxis, AsmHistoricalTopology,
};
use cadmpeg_ir::math::{Point3, Vector3};

const BLEND_SPINE_POSITION_TOLERANCE: f64 = 1.0e-6;
const BLEND_SPINE_DIRECTION_TOLERANCE: f64 = 1.0e-9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BlendSpine {
    Line { direction: Vector3 },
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
    fn line(self) -> cadmpeg_ir::design::sketch_measure::Straight {
        straight(self.origin, self.direction)
    }

    pub(super) fn distance(self, point: Point3) -> f64 {
        self.line()
            .distance(Vector3::new(point.x, point.y, point.z))
    }

    pub(super) fn clears(self, radius: f64, point: Point3) -> bool {
        self.distance(point) > radius + super::fillet_blends::FILLET_BLEND_RADIUS_TOLERANCE
    }

    pub(super) fn meets(self, radius: f64, point: Point3) -> bool {
        (self.distance(point) - radius).abs() <= super::fillet_blends::FILLET_BLEND_RADIUS_TOLERANCE
    }

    pub(super) fn position(self, point: Point3) -> f64 {
        self.line().along(Vector3::new(point.x, point.y, point.z))
    }

    pub(super) fn has_radius(self, radius: f64) -> bool {
        (self.radius - radius).abs() <= super::fillet_blends::FILLET_BLEND_RADIUS_TOLERANCE
    }

    pub(super) fn touches(self, radius: f64, (origin, normal): (Point3, Vector3)) -> Option<bool> {
        let normal = normal.unit().filter(|_| finite(origin))?;
        Some(
            perpendicular(normal, self.direction)
                && (straight(origin, normal)
                    .along(Vector3::new(self.origin.x, self.origin.y, self.origin.z))
                    .abs()
                    - radius)
                    .abs()
                    <= super::fillet_blends::FILLET_BLEND_RADIUS_TOLERANCE,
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

pub(super) fn blend_spine_for_carrier(
    carrier: i64,
    cylinders: &KeyedRows<'_, AsmHistoricalCylinder>,
    axes: &KeyedRows<'_, AsmHistoricalSurfaceAxis>,
    has_radius: bool,
) -> Option<BlendSpine> {
    match cylinders.at_most_one(carrier) {
        Ok(Some(cylinder)) => cylinder
            .axis
            .unit()
            .map(|direction| BlendSpine::Line { direction }),
        Ok(None) => axes.sole(carrier).and_then(|axis| {
            if has_radius && finite(axis.origin) {
                axis.direction.unit().map(|direction| BlendSpine::Circle {
                    origin: axis.origin,
                    direction,
                })
            } else {
                None
            }
        }),
        Err(_) => None,
    }
}

pub(super) fn blend_spines(result: &AsmHistoricalTopology) -> FastMap<i64, BlendSpine> {
    let cylinders = KeyedRows::new(&result.surface_cylinders);
    let axes = KeyedRows::new(&result.surface_axes);
    let radii = KeyedRows::new(&result.surface_radii);
    let mut spines = FastMap::with_capacity_and_hasher(
        result.surfaces.len(),
        std::hash::BuildHasherDefault::default(),
    );
    for &surface in &result.surfaces {
        let has_radius = radii.sole(surface).is_some();
        if let Some(spine) = blend_spine_for_carrier(surface, &cylinders, &axes, has_radius) {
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

fn straight(origin: Point3, direction: Vector3) -> cadmpeg_ir::design::sketch_measure::Straight {
    cadmpeg_ir::design::sketch_measure::Straight::new(
        Vector3::new(origin.x, origin.y, origin.z),
        direction,
    )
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
                    && straight(centre, direction)
                        .distance(Vector3::new(origin.x, origin.y, origin.z))
                        <= BLEND_SPINE_POSITION_TOLERANCE
            }
        }
    }
}

const SAME_SURFACE_POSITION_TOLERANCE: f64 = 1.0e-9;
const SAME_SURFACE_DIRECTION_TOLERANCE: f64 = 1.0e-9;

pub(super) fn same_surface(
    (before, before_surface): (&StateRows<'_>, i64),
    (after, after_surface): (&StateRows<'_>, i64),
) -> bool {
    before
        .surface_carrier(before_surface)
        .zip(after.surface_carrier(after_surface))
        .is_some_and(|(before, after)| {
            before
                .same_surface(
                    after,
                    SAME_SURFACE_POSITION_TOLERANCE,
                    SAME_SURFACE_DIRECTION_TOLERANCE,
                )
                .is_some()
        })
}

#[cfg(test)]
mod tests;
