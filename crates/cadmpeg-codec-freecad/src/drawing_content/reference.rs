// SPDX-License-Identifier: Apache-2.0
//! Verify saved dimension references against the stored source topology.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::NonzeroVector;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::transform::Transform;

use cadmpeg_brep::TextCurve;

pub(super) struct Sources<'a> {
    edges: BTreeMap<&'a str, Vec<(usize, &'a Edge, &'a Curve)>>,
    vertices: BTreeMap<&'a VertexId, Point3>,
    complete: bool,
    incomplete_owners: BTreeSet<&'a str>,
    surfaces: BTreeMap<&'a str, Vec<&'a Surface>>,
}

impl<'a> Sources<'a> {
    pub(super) fn new(geometry: &'a cadmpeg_ir::document::GeometryArenas) -> Self {
        let points = geometry
            .points
            .iter()
            .map(|point| (&point.id, point.position().get()))
            .collect::<BTreeMap<_, _>>();
        let vertices = geometry
            .vertices
            .iter()
            .filter_map(|vertex| Some((&vertex.id, *points.get(&vertex.point)?)))
            .collect();
        let used = geometry
            .faces
            .iter()
            .map(|face| &face.surface)
            .collect::<BTreeSet<_>>();
        let surfaces = geometry
            .surfaces
            .iter()
            .filter(|surface| used.contains(&surface.id))
            .collect::<Vec<_>>();
        let mut complete = geometry.bodies.iter().all(|body| body.transform.is_none())
            && surfaces.len() == used.len()
            && surfaces
                .iter()
                .all(|surface| surface.source_object.is_some());
        let mut by_source = BTreeMap::<_, Vec<_>>::new();
        for surface in surfaces {
            if let Some(source) = &surface.source_object {
                by_source
                    .entry(source.object_id.as_str())
                    .or_default()
                    .push(surface);
            }
        }
        let curves = geometry
            .curves
            .iter()
            .map(|curve| (&curve.id, curve))
            .collect::<BTreeMap<_, _>>();
        let mut by_owner = BTreeMap::<_, Vec<_>>::new();
        let mut missing_curve_edges = BTreeSet::new();
        for (i, edge) in geometry.edges.iter().enumerate() {
            let Some(&curve) = edge.curve().and_then(|id| curves.get(id)) else {
                missing_curve_edges.insert(&edge.id);
                continue;
            };
            if let Some(source) = &curve.source_object {
                by_owner
                    .entry(source.object_id.as_str())
                    .or_default()
                    .push((i, edge, curve));
            }
        }
        let mut incomplete_owners = BTreeSet::new();
        if !missing_curve_edges.is_empty() {
            let surface_owner = geometry
                .surfaces
                .iter()
                .filter_map(|surface| {
                    Some((
                        &surface.id,
                        surface.source_object.as_ref()?.object_id.as_str(),
                    ))
                })
                .collect::<BTreeMap<_, _>>();
            let face_owner = geometry
                .faces
                .iter()
                .filter_map(|face| Some((&face.id, *surface_owner.get(&face.surface)?)))
                .collect::<BTreeMap<_, _>>();
            let loop_owner = geometry
                .loops
                .iter()
                .filter_map(|loop_record| {
                    Some((&loop_record.id, *face_owner.get(&loop_record.face)?))
                })
                .collect::<BTreeMap<_, _>>();
            let mut attributed = BTreeSet::new();
            for coedge in &geometry.coedges {
                if !missing_curve_edges.contains(&coedge.edge) {
                    continue;
                }
                if let Some(&owner) = loop_owner.get(&coedge.owner_loop) {
                    incomplete_owners.insert(owner);
                    attributed.insert(&coedge.edge);
                } else {
                    complete = false;
                }
            }
            if attributed.len() != missing_curve_edges.len() {
                complete = false;
            }
        }
        Self {
            edges: by_owner,
            vertices,
            complete,
            incomplete_owners,
            surfaces: by_source,
        }
    }

    pub(super) fn project(
        &self,
        direction: &NonzeroVector<3>,
        x_direction: &NonzeroVector<3>,
        owners: &[&str],
    ) -> Option<Projection> {
        if !self.complete || owners.is_empty() {
            return None;
        }
        let normal = UnitVector3::normalized(Vector3::from(*direction.as_raw()))?;
        let horizontal = normal.perpendicular_direction(Vector3::from(*x_direction.as_raw()))?;
        let [normal, horizontal] = [normal, horizontal].map(|axis| *axis.as_raw());
        let vertical = normal.cross(horizontal);
        let mut selected = Vec::new();
        for owner in owners.iter().copied().collect::<BTreeSet<_>>() {
            if self.incomplete_owners.contains(owner) {
                return None;
            }
            selected.extend_from_slice(self.edges.get(owner)?);
            for surface in self.surfaces.get(owner).into_iter().flatten() {
                if !bounded_by_edges(surface.geometry.solved()?, normal) {
                    return None;
                }
            }
        }
        selected.sort_unstable_by_key(|(i, _, _)| *i);
        let point = |value: Vector3| [horizontal.dot(value), -vertical.dot(value)];
        let mut primitives = Vec::new();
        for (_, edge, curve) in selected {
            let range = edge.param_range()?.get();
            let geometry = curve.geometry.solved()?;
            let mut offset = Vector3::new(0.0, 0.0, 0.0);
            for transform in geometry.placements() {
                offset = offset + translation(transform)?;
                if !offset.is_finite() {
                    return None;
                }
            }
            let primitive = match geometry.unplaced() {
                SolvedCurveGeometry::Line(_) => {
                    let first = self.vertices.get(edge.start()?)?;
                    let second = self.vertices.get(edge.end()?)?;
                    Primitive::Line([
                        point(Vector3::new(first.x, first.y, first.z)),
                        point(Vector3::new(second.x, second.y, second.z)),
                    ])
                }
                SolvedCurveGeometry::Circle(circle) => {
                    if range != [0.0, std::f64::consts::TAU]
                        || circle.frame().axis().as_raw().dot(normal).abs() != 1.0
                    {
                        return None;
                    }
                    let center = circle.center().get();
                    Primitive::Circle {
                        center: point(Vector3::new(center.x, center.y, center.z) + offset),
                        radius: circle.radius().get(),
                    }
                }
                _ => return None,
            };
            primitives.push(primitive);
        }
        if primitives.is_empty() {
            return None;
        }
        let mut low = [f64::INFINITY; 2];
        let mut high = [f64::NEG_INFINITY; 2];
        for primitive in &primitives {
            let (minimum, maximum) = match primitive {
                Primitive::Line([first, second]) => {
                    if first.iter().chain(second).any(|value| !value.is_finite()) {
                        return None;
                    }
                    (
                        [first[0].min(second[0]), first[1].min(second[1])],
                        [first[0].max(second[0]), first[1].max(second[1])],
                    )
                }
                Primitive::Circle { center, radius } => (
                    [center[0] - radius, center[1] - radius],
                    [center[0] + radius, center[1] + radius],
                ),
            };
            for axis in 0..2 {
                if !minimum[axis].is_finite() || !maximum[axis].is_finite() {
                    return None;
                }
                low[axis] = low[axis].min(minimum[axis]);
                high[axis] = high[axis].max(maximum[axis]);
            }
        }
        let center = [
            f64::midpoint(low[0], high[0]),
            f64::midpoint(low[1], high[1]),
        ];
        for primitive in &mut primitives {
            match primitive {
                Primitive::Line(points) => {
                    for point in points {
                        point[0] -= center[0];
                        point[1] -= center[1];
                    }
                }
                Primitive::Circle { center: point, .. } => {
                    point[0] -= center[0];
                    point[1] -= center[1];
                }
            }
        }
        Some(Projection { primitives })
    }
}

pub(super) use crate::native::CONFUSION_MM as POINT_TOLERANCE;

pub(super) fn near(first: [f64; 2], second: [f64; 2]) -> bool {
    (first[0] - second[0]).hypot(first[1] - second[1]) <= POINT_TOLERANCE
}

enum Primitive {
    Line([[f64; 2]; 2]),
    Circle { center: [f64; 2], radius: f64 },
}

pub(super) struct Projection {
    primitives: Vec<Primitive>,
}

impl Projection {
    pub(super) fn has_point(&self, point: [f64; 2]) -> bool {
        self.primitives.iter().any(|primitive| match primitive {
            Primitive::Line([first, second]) => near(*first, point) || near(*second, point),
            Primitive::Circle { center, .. } => near(*center, point),
        })
    }

    pub(super) fn has_line(&self, [start, end]: [[f64; 2]; 2]) -> bool {
        self.primitives.iter().any(|primitive| {
            let Primitive::Line([first, second]) = primitive else {
                return false;
            };
            near(*first, start) && near(*second, end) || near(*first, end) && near(*second, start)
        })
    }

    pub(super) fn contains(
        &self,
        curve: &TextCurve,
        range: [cadmpeg_ir::scalar::FiniteReal; 2],
    ) -> bool {
        match curve {
            TextCurve::Line { origin, direction } => {
                let origin = origin.get();
                let direction = direction.get();
                if origin.z != 0.0 || direction.z != 0.0 {
                    return false;
                }
                let points = range.map(|parameter| {
                    [
                        origin.x + direction.x * parameter.get(),
                        origin.y + direction.y * parameter.get(),
                    ]
                });
                self.has_line(points)
            }
            TextCurve::Circle { center, radius, .. } => {
                let center = center.get();
                center.z == 0.0 && self.primitives.iter().any(|primitive| matches!(primitive, Primitive::Circle { center: candidate, radius: candidate_radius } if near(*candidate, [center.x, center.y]) && (candidate_radius - radius.get()).abs() <= POINT_TOLERANCE))
            }
            _ => false,
        }
    }
}

fn translation(transform: &Transform) -> Option<Vector3> {
    let rows = transform.affine_rows();
    (rows.map(|row| [row[0], row[1], row[2]])
        == [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]])
    .then_some(Vector3::new(rows[0][3], rows[1][3], rows[2][3]))
}

fn bounded_by_edges(geometry: &SolvedSurfaceGeometry, normal: Vector3) -> bool {
    match geometry.unplaced() {
        SolvedSurfaceGeometry::Plane(_) => true,
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            geometry
                .placements()
                .all(|transform| translation(transform).is_some())
                && cylinder.frame().axis().as_raw().dot(normal).abs() == 1.0
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface, SphereSurface};

    #[test]
    fn envelopes_refuse_surfaces_that_need_silhouettes() {
        let origin = Point3::new(0.0, 0.0, 0.0);
        let normal = Vector3::new(0.0, 0.0, 1.0);
        let horizontal = Vector3::new(1.0, 0.0, 0.0);
        let plane = SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(origin, normal, horizontal).unwrap(),
        );
        let cylinder = SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(origin, normal, horizontal, 7.0).unwrap(),
        );
        let sphere = SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(origin, normal, horizontal, 7.0).unwrap(),
        );
        assert!(bounded_by_edges(&plane, horizontal));
        assert!(bounded_by_edges(&cylinder, normal));
        assert!(!bounded_by_edges(&cylinder, horizontal));
        assert!(!bounded_by_edges(&sphere, normal));
        assert!(!bounded_by_edges(
            &SolvedSurfaceGeometry::Unknown { record: None },
            normal
        ));
    }
}
