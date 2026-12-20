// SPDX-License-Identifier: Apache-2.0
//! Drilled-hole construction from the owned cylinders, cones, and the circular
//! edges that bound them.

use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface};
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;

use super::super::super::sketch::equations_coordinate::approximately_equal;
use super::super::super::uniqueness::exactly_one;
use super::super::counterbore::{cylinder_plane_boundary_circles, BoundaryCircle};
use crate::container::ContainerScan;
use crate::decode::source_carriers::SourceUnitCarriers;

/// A drilled hole read from its cylinders, cones, and boundary circles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::decode) struct BoundaryDrilledHole {
    /// Surface row of the plane the hole enters.
    pub(in crate::decode) entry_face: u32,
    /// Center of the entry circle.
    pub(in crate::decode) position: Point3,
    /// Unit direction from the entry toward the drill shoulder.
    pub(in crate::decode) direction: Vector3,
    /// Bore diameter.
    pub(in crate::decode) diameter: f64,
    /// Included drill-point angle in radians.
    pub(in crate::decode) point_angle: f64,
    /// Distance from the entry to the drill shoulder.
    pub(in crate::decode) depth: f64,
}

fn close(first: f64, second: f64) -> bool {
    FiniteReal::new(first)
        .zip(FiniteReal::new(second))
        .is_some_and(|(first, second)| approximately_equal(first, second))
}

fn dot(first: [f64; 3], second: [f64; 3]) -> f64 {
    first
        .iter()
        .zip(second)
        .map(|(left, right)| left * right)
        .sum()
}

fn parallel(first: [f64; 3], second: [f64; 3]) -> bool {
    close(dot(first, second).abs(), 1.0)
}

fn axis_of(axis: &Vector3) -> [f64; 3] {
    [axis.x, axis.y, axis.z]
}

fn raw(point: Point3) -> [f64; 3] {
    [point.x, point.y, point.z]
}

fn difference(first: [f64; 3], second: [f64; 3]) -> [f64; 3] {
    [
        first[0] - second[0],
        first[1] - second[1],
        first[2] - second[2],
    ]
}

/// Whether `point` lies on the line through `origin` along the unit `axis`.
fn on_axis(point: [f64; 3], origin: [f64; 3], axis: [f64; 3]) -> bool {
    let offset = difference(point, origin);
    let along = dot(offset, axis);
    let across = [
        offset[0] - along * axis[0],
        offset[1] - along * axis[1],
        offset[2] - along * axis[2],
    ];
    close(dot(across, across).sqrt(), 0.0)
}

/// The hole that two coaxial cylinder patches and two apex cones about the
/// same axis describe, with the circle where the cylinder meets an entry
/// plane and the center of the circle where it meets the cones. The entry is
/// the far cylinder end, the direction runs to the shoulder, and the apex
/// lies beyond the shoulder by `radius / tan(half angle)`. Any disagreement
/// between the carriers gives `None`.
pub(in crate::decode) fn drilled_hole_from_parts(
    cylinders: [&CylinderSurface; 2],
    cones: [&ConeSurface; 2],
    entry: BoundaryCircle,
    junction: Point3,
) -> Option<BoundaryDrilledHole> {
    let [first, second] = cylinders;
    let radius = first.radius().get();
    let axis = axis_of(first.frame().axis().as_raw());
    let origin = raw(first.origin().get());
    if !close(radius, second.radius().get())
        || !parallel(axis, axis_of(second.frame().axis().as_raw()))
        || !on_axis(raw(second.origin().get()), origin, axis)
    {
        return None;
    }
    let [near, far] = cones;
    let half_angle = near.half_angle().get();
    let apex = raw(near.origin().get());
    if half_angle <= 0.0
        || half_angle >= std::f64::consts::FRAC_PI_2
        || !close(half_angle, far.half_angle().get())
        || !close(near.radius().get(), 0.0)
        || !close(far.radius().get(), 0.0)
        || !close(near.ratio().get(), 1.0)
        || !close(far.ratio().get(), 1.0)
        || !parallel(axis, axis_of(near.frame().axis().as_raw()))
        || !parallel(axis, axis_of(far.frame().axis().as_raw()))
        || !on_axis(apex, origin, axis)
        || raw(far.origin().get())
            .into_iter()
            .zip(apex)
            .any(|(far, near)| !close(far, near))
    {
        return None;
    }
    let (entry_face, entry_center, entry_axis) = entry;
    let entry_center = raw(entry_center);
    let junction = raw(junction);
    if !parallel(axis, entry_axis)
        || !on_axis(entry_center, origin, axis)
        || !on_axis(junction, origin, axis)
    {
        return None;
    }
    let delta = difference(junction, entry_center);
    let depth = dot(delta, delta).sqrt();
    if depth.is_nan() || close(depth, 0.0) {
        return None;
    }
    let direction = [delta[0] / depth, delta[1] / depth, delta[2] / depth];
    let tip = dot(difference(apex, junction), direction);
    if !parallel(axis, direction) || !close(tip, radius / half_angle.tan()) {
        return None;
    }
    Some(BoundaryDrilledHole {
        entry_face,
        position: Point3::new(entry_center[0], entry_center[1], entry_center[2]),
        direction: Vector3::new(direction[0], direction[1], direction[2]),
        diameter: 2.0 * radius,
        point_angle: 2.0 * half_angle,
        depth,
    })
}

/// The drilled hole that the simple-drilled recipe's own surfaces describe
/// when no dimension tuple is stored for the feature. The recipe's two
/// cylinder rows and two cone rows must have solved carriers. The cylinders
/// must meet one plane in one circle each and the cones in one circle each.
pub(in crate::decode) fn drilled_hole_from_boundaries(
    scan: &ContainerScan,
    ir: &CadIr,
    source_carriers: &SourceUnitCarriers,
    feature_id: u32,
    table: &crate::feature::entity::FeatureEntityTable,
) -> Result<Option<BoundaryDrilledHole>, CodecError> {
    let owned = |kind| {
        table
            .surface_ids_iter()
            .filter(|surface_id| {
                crate::surface::unique_surface_row(&scan.surfaces.rows, *surface_id)
                    .is_some_and(|row| row.feature_id == feature_id && row.kind == kind)
            })
            .collect::<Vec<u32>>()
    };
    let (Ok(cylinder_ids), Ok(cone_ids)) = (
        <[u32; 2]>::try_from(owned(crate::surface::SurfaceKind::Cylinder)),
        <[u32; 2]>::try_from(owned(crate::surface::SurfaceKind::Cone)),
    ) else {
        return Ok(None);
    };
    // A table entry that names one surface row twice is one surface, not two.
    if cylinder_ids[0] == cylinder_ids[1] || cone_ids[0] == cone_ids[1] {
        return Ok(None);
    }
    let solved = |surface_id: u32| -> Option<&SolvedSurfaceGeometry> {
        let face = exactly_one(ir.geometry.faces.iter().filter(|face| {
            crate::identity::matches_numbered_identity(
                face.id.as_str(),
                "creo:visibgeom:face#",
                surface_id,
            )
        }))?;
        let surface = exactly_one(
            ir.geometry
                .surfaces
                .iter()
                .filter(|surface| surface.id == face.surface),
        )?;
        match source_carriers.surface_geometry(surface) {
            SurfaceGeometry::Solved(geometry) => Some(geometry),
            SurfaceGeometry::Procedural { .. } => None,
        }
    };
    let cylinder = |surface_id| match solved(surface_id)? {
        SolvedSurfaceGeometry::Cylinder(cylinder) => Some(cylinder),
        _ => None,
    };
    let cone = |surface_id| match solved(surface_id)? {
        SolvedSurfaceGeometry::Cone(cone) => Some(cone),
        _ => None,
    };
    let (Some(first), Some(second), Some(near), Some(far)) = (
        cylinder(cylinder_ids[0]),
        cylinder(cylinder_ids[1]),
        cone(cone_ids[0]),
        cone(cone_ids[1]),
    ) else {
        return Ok(None);
    };
    let radius = first.radius().get();
    let Some(entry) = cylinder_plane_boundary_circles(
        scan,
        ir,
        source_carriers,
        feature_id,
        &cylinder_ids,
        radius,
    )?
    .and_then(|circles| match circles.as_slice() {
        [circle] => Some(*circle),
        _ => None,
    }) else {
        return Ok(None);
    };
    let unique_edges =
        crate::identity::uniquely_identified_rows(&scan.curves.topology_rows, |row| row.id);
    let junction_for = |cylinder_id: u32| -> Option<Point3> {
        let cylinder = std::num::NonZeroU32::new(cylinder_id)?;
        exactly_one(unique_edges.iter().copied().filter_map(|edge| {
            (edge.feature_id == feature_id && edge.type_byte == 0).then_some(())?;
            let other = match edge.faces {
                [Some(left), Some(right)] if left == cylinder => right.get(),
                [Some(left), Some(right)] if right == cylinder => left.get(),
                _ => return None,
            };
            cone_ids.contains(&other).then_some(())?;
            let curve = exactly_one(ir.geometry.curves.iter().filter(|curve| {
                crate::identity::matches_numbered_identity(
                    curve.id.as_str(),
                    "creo:visibgeom:curve#",
                    edge.id,
                )
            }))?;
            let Some(SolvedCurveGeometry::Circle(circle)) =
                source_carriers.curve_geometry(curve).solved()
            else {
                return None;
            };
            close(circle.radius().get(), radius).then_some(circle.center().get())
        }))
    };
    let (Some(first_junction), Some(second_junction)) =
        (junction_for(cylinder_ids[0]), junction_for(cylinder_ids[1]))
    else {
        return Ok(None);
    };
    if raw(first_junction)
        .into_iter()
        .zip(raw(second_junction))
        .any(|(left, right)| !close(left, right))
    {
        return Ok(None);
    }
    Ok(drilled_hole_from_parts(
        [first, second],
        [near, far],
        entry,
        first_junction,
    ))
}

#[cfg(test)]
mod tests;
