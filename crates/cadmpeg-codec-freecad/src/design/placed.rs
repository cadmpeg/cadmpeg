// SPDX-License-Identifier: Apache-2.0
//! Stored carriers in model coordinates. A shape of a `.brp` entry that has a
//! location holds its surface and curves unplaced, under that location.

use std::borrow::Cow;

use cadmpeg_ir::geometry::placement::{composed, placed_curve, placed_surface};
use cadmpeg_ir::geometry::{Curve, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface};

/// The geometry of `surface` with its placements applied. `None` where it has
/// no solved geometry, or none in model coordinates.
pub(super) fn surface(surface: &Surface) -> Option<Cow<'_, SolvedSurfaceGeometry>> {
    let mut geometry = surface.geometry.solved()?;
    let mut placements = Vec::new();
    while let SolvedSurfaceGeometry::Transformed(placed) = geometry {
        placements.push(placed.transform());
        geometry = placed.basis();
    }
    if placements.is_empty() {
        return Some(Cow::Borrowed(geometry));
    }
    placed_surface(composed(&placements)?, geometry).map(Cow::Owned)
}

/// The geometry of `curve` with its placements applied. `None` where it has no
/// solved geometry, or none in model coordinates.
pub(super) fn curve(curve: &Curve) -> Option<Cow<'_, SolvedCurveGeometry>> {
    let mut geometry = curve.geometry.solved()?;
    let mut placements = Vec::new();
    while let SolvedCurveGeometry::Transformed(placed) = geometry {
        placements.push(placed.transform());
        geometry = placed.basis();
    }
    if placements.is_empty() {
        return Some(Cow::Borrowed(geometry));
    }
    placed_curve(composed(&placements)?, geometry).map(Cow::Owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::{PlacedSurface, SurfaceGeometry};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::transform::Transform;
    use cadmpeg_ir::units::{FinitePoint3, OrthonormalFrame3};

    fn transform(rows: [[f64; 4]; 3]) -> Transform {
        Transform::affine(rows).expect("affine")
    }

    #[test]
    fn every_placement_of_a_plane_applies_from_the_inside_out() {
        let plane = SolvedSurfaceGeometry::Plane(PlaneSurface::new(
            FinitePoint3::new(Point3::new(1.0, 0.0, 0.0)).expect("point"),
            OrthonormalFrame3::new(Vector3::new(1.0, 0.0, 0.0), Vector3::new(0.0, 1.0, 0.0))
                .expect("frame"),
        ));
        let up = transform([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 2.0],
        ]);
        let turn = transform([
            [0.0, -1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ]);
        let turned = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(plane), turn).expect("placed"),
        );
        let lifted = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(Box::new(turned), up).expect("placed"),
        );
        let stored = Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint("fcstd:model:surface#placed").expect("id"),
            geometry: SurfaceGeometry::Solved(lifted),
            source_object: None,
        };
        let shown = surface(&stored).expect("placed plane");
        let SolvedSurfaceGeometry::Plane(plane) = shown.as_ref() else {
            panic!("{shown:?}")
        };
        assert_eq!(plane.origin().get(), Point3::new(0.0, 1.0, 2.0));
        assert_eq!(*plane.frame().axis().as_raw(), Vector3::new(0.0, 1.0, 0.0));
    }
}
