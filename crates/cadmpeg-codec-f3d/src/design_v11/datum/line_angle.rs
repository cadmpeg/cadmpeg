// SPDX-License-Identifier: Apache-2.0
//! The plane from which a compact angle plane measures its turn about a sketch
//! line (open item DR-12).

use cadmpeg_ir::design::selection::Witness;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::topology::parallel;

use super::{work_plane, Source};

/// The normal from which a compact angle plane measures its turn about `line`:
/// +z without its part along the line, or +y without that part for a line
/// parallel to z.
pub(super) fn reference_normal(line: UnitVector3, sin_angular: f64) -> Option<UnitVector3> {
    let reference = if parallel::directions(line, UnitVector3::Z_AXIS, sin_angular).is_some() {
        UnitVector3::Y_AXIS
    } else {
        UnitVector3::Z_AXIS
    };
    UnitVector3::normalized(line.perpendicular_part(*reference.as_raw()))
}

/// Whether `normal` is `reference` turned by the signed `angle` about `axis`,
/// by the right-hand rule.
pub(super) fn is_turned(
    normal: Vector3,
    reference: Vector3,
    axis: Vector3,
    angle: f64,
    sin_angular: f64,
) -> bool {
    let (sin, cos) = angle.portable_sin_cos();
    let base = reference.scale(cos);
    let perp = axis.cross(reference).scale(sin);
    let turned = Vector3::new(base.x + perp.x, base.y + perp.y, base.z + perp.z);
    normal.dot(turned) > 0.0 && normal.cross(turned).norm() <= sin_angular
}

/// The plane from which a compact angle plane measures `angle` about the sketch
/// line `[start, end]`. `None` where the solved frame does not hold the line or
/// is not turned by the signed value from that plane.
pub(super) fn parent(
    source: &Source<'_>,
    [start, end]: [Point3; 2],
    angle: f64,
) -> Option<Witness> {
    let tolerances = source.read.tolerances;
    let frame = work_plane(source.scope, &tolerances)?;
    let normal = *frame.normal.as_raw();
    let sin_angular = tolerances.angular.get().portable_sin();
    let line = UnitVector3::normalized(end.vector_from(start))?;
    if start.vector_from(frame.origin.get()).dot(normal).abs() > tolerances.linear.get() {
        return None;
    }
    let reference = reference_normal(line, sin_angular)?;
    if !is_turned(
        normal,
        *reference.as_raw(),
        *line.as_raw(),
        angle,
        sin_angular,
    ) {
        return None;
    }
    let surface = PlaneSurface::try_new(start, reference.into(), line.into()).ok()?;
    Some(Witness {
        surface: Some(InlineSurface::Plane(surface)),
        ..Default::default()
    })
}
