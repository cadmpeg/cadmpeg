// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId};

use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure};

pub(crate) fn ruled_cube() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    for (index, surface) in ir.geometry.surfaces.iter_mut().enumerate() {
        let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane)) = &surface.geometry else {
            panic!("plane")
        };
        let origin = plane.origin().get();
        let u = *plane.frame().reference().as_raw();
        let v = plane.frame().axis().as_raw().cross(u);
        let curves = [-10.0, 10.0].map(|side| {
            let id = CurveId::mint(format!("test:model:curve#rail-{index}-{side}")).unwrap();
            let poles = [-10.0, 10.0].map(|along| origin.translated(u, along).translated(v, side));
            ir.geometry.curves.push(Curve {
                id: id.clone(),
                geometry: CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
                    NurbsCurve::new(
                        1,
                        vec![-10.0, -10.0, 10.0, 10.0],
                        NurbsPoles3::from_lanes(poles.to_vec(), None).unwrap(),
                        false,
                    )
                    .unwrap(),
                )),
                parameter_range: None,
                source_object: None,
            });
            id
        });
        let construction =
            ProceduralSurfaceId::mint(format!("test:model:construction#ruled-{index}")).unwrap();
        ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
            construction.clone(),
            ProceduralSurfaceDefinition::Ruled {
                first: curves[0].clone(),
                second: curves[1].clone(),
                cache: None,
            },
            None,
        ));
        surface.geometry = SurfaceGeometry::Procedural {
            construction,
            cache: None,
        };
    }
    for face in &mut ir.geometry.faces {
        let outer = face.loops.stated().next().unwrap().clone();
        face.loops = cadmpeg_ir::topology::FaceLoops::classified(outer, Vec::new());
    }
    ir.finalize();
    ir
}

#[test]
fn cacheless_ruled_cube_has_area_and_volume() {
    let ir = ruled_cube();
    let report = measure(&ir, &Selection::default());
    let body = &report.bodies()[0];
    assert_measured(body.area().as_ref().unwrap(), 600.0, 600.0);
    assert_measured(body.volume().as_ref().unwrap(), 1000.0, 1000.0);
}

#[test]
fn a_missing_ruled_directrix_keeps_the_member_unavailable() {
    let mut ir = ruled_cube();
    ir.geometry
        .curves
        .retain(|curve| !curve.id.as_str().contains("rail-0-"));
    ir.finalize();
    let report = measure(
        &ir,
        &Selection {
            all_faces: true,
            ..Selection::default()
        },
    );
    assert!(report.faces().iter().any(|face| matches!(face.measures().area(), crate::value::Quantity::Unavailable(value) if value.reason() == crate::reason::UnavailableReason::CarrierProceduralUnevaluated)));
}
