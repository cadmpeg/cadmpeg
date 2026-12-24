// SPDX-License-Identifier: Apache-2.0
//! Swept surfaces with a straight profile.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::{
    AxisRevolutionSurfaceConstruction, LinearSweepSurfaceConstruction,
};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

#[derive(Clone, Copy)]
pub(crate) enum Sweep {
    /// Extrusion along a unit direction.
    Along(Vector3),
    /// Revolution about the Z direction through a point.
    About(Point3),
}

/// Adds the segment between `profile` and its sweep to `ir`, and returns the
/// geometry of the swept surface.
pub(crate) fn swept_segment(ir: &mut CadIr, profile: [Point3; 2], sweep: Sweep) -> SurfaceGeometry {
    let key = ir.geometry.procedural_surfaces.len();
    let directrix = CurveId::mint(format!("catia:test:profile#{key}")).expect("curve id");
    let construction =
        ProceduralSurfaceId::mint(format!("catia:test:sweep#{key}")).expect("construction id");
    let curve = NurbsCurve::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], profile.to_vec(), None, false)
        .expect("segment");
    ir.geometry.curves.push(Curve {
        id: directrix.clone(),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)),
        source_object: None,
        parameter_range: None,
    });
    let definition = match sweep {
        Sweep::Along(direction) => ProceduralSurfaceDefinition::LinearSweep(
            LinearSweepSurfaceConstruction::try_new(directrix, direction).expect("extrusion"),
        ),
        Sweep::About(origin) => ProceduralSurfaceDefinition::AxisRevolution(
            AxisRevolutionSurfaceConstruction::from_parts(
                directrix,
                FinitePoint3::new(origin).expect("finite origin"),
                UnitVector3::Z_AXIS,
            ),
        ),
    };
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    SurfaceGeometry::Procedural {
        construction,
        cache: None,
    }
}
