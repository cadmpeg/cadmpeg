// SPDX-License-Identifier: Apache-2.0
//! Carriers stated as a placed basis, the form of a source that stores a
//! shape once and places it by a location.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::placement::{placed_curve, placed_surface};
use cadmpeg_ir::geometry::{
    CurveGeometry, PlacedCurve, PlacedSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::transform::Transform;

/// `ir` with each solved surface and curve stated as a basis under two
/// nested translations that place it where it was.
pub(crate) fn with_placed_carriers(mut ir: CadIr) -> CadIr {
    let along = |distance: f64| {
        Transform::affine([
            [1.0, 0.0, 0.0, distance],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 2.0 * distance],
        ])
        .expect("a translation")
    };
    for surface in &mut ir.geometry.surfaces {
        if let SurfaceGeometry::Solved(solved) = &mut surface.geometry {
            let basis = placed_surface(along(-12.0), solved).expect("a basis");
            let inner = PlacedSurface::try_new(Box::new(basis), along(8.0)).expect("a placement");
            let outer = PlacedSurface::try_new(
                Box::new(SolvedSurfaceGeometry::Transformed(inner)),
                along(4.0),
            )
            .expect("a placement");
            *solved = SolvedSurfaceGeometry::Transformed(outer);
        }
    }
    for curve in &mut ir.geometry.curves {
        if let CurveGeometry::Solved(solved) = &mut curve.geometry {
            let basis = placed_curve(along(-12.0), solved).expect("a basis");
            let inner = PlacedCurve::try_new(Box::new(basis), along(8.0)).expect("a placement");
            let outer = PlacedCurve::try_new(
                Box::new(SolvedCurveGeometry::Transformed(inner)),
                along(4.0),
            )
            .expect("a placement");
            *solved = SolvedCurveGeometry::Transformed(outer);
        }
    }
    ir
}
