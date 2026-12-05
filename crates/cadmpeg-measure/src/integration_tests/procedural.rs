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

fn ruled_cube() -> cadmpeg_ir::CadIr {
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

#[test]
fn unrelated_rows_do_not_sample_a_procedural_face() {
    use cadmpeg_core::decode::{
        DecodeArena, DecodeContext, DecodePolicy, ResourceDimension, WorkBudget,
    };
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::ProceduralCurve;
    use cadmpeg_ir::ids::ProceduralCurveId;
    use cadmpeg_ir::topology::IncreasingParameterInterval;
    use cadmpeg_ir::transform::Transform;

    use crate::{MeasureError, MeasureInput, MeasureOptions, Measurer};

    let mut ir = ruled_cube();
    let analytic_geometry = cadmpeg_ir::examples::unit_cube().unwrap().geometry.surfaces[1]
        .geometry
        .clone();
    ir.geometry.surfaces[1].geometry = analytic_geometry;
    let procedural = ir.geometry.faces[0].id.clone();
    let analytic = ir.geometry.faces[1].id.clone();
    let edge = ir.geometry.edges[0].id.clone();
    let definition = ir.geometry.procedural_surfaces[0].definition().clone();
    let ProceduralSurfaceDefinition::Ruled { first, second, .. } = definition else {
        panic!("ruled carrier")
    };
    let mut source = first;
    for ordinal in 0..WorkBudget::RECURSION_DEPTH {
        let replica = CurveId::mint(format!("test:model:curve#replica-{ordinal}")).unwrap();
        ir.geometry.curves.push(Curve {
            id: replica.clone(),
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None }),
            parameter_range: Some(IncreasingParameterInterval::new([-10.0, 10.0]).unwrap()),
            source_object: None,
        });
        ir.geometry
            .add_procedural_curve(
                &replica,
                ProceduralCurve::new(
                    ProceduralCurveId::mint(format!("test:model:procedural#replica-{ordinal}"))
                        .unwrap(),
                    ProceduralCurveDefinition::Replica {
                        source,
                        transform: Transform::identity(),
                    },
                ),
            )
            .unwrap();
        source = replica;
    }
    ir.geometry.procedural_surfaces[0].edit_definition(|definition| {
        *definition = ProceduralSurfaceDefinition::Ruled {
            first: source,
            second,
            cache: None,
        };
    });
    ir.finalize();
    let measurer = Measurer::new(
        MeasureInput {
            ir: &ir,
            fidelity: None,
            geometry_transferred: true,
        },
        MeasureOptions::default(),
    );
    let policy = DecodePolicy::desktop();
    for selection in [
        Selection {
            edges: vec![edge],
            ..Selection::default()
        },
        Selection {
            faces: vec![analytic],
            ..Selection::default()
        },
    ] {
        let arena = DecodeArena::new();
        let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
        let report = measurer.measure(&ctx, &selection).unwrap();
        assert_eq!(report.edges().len() + report.faces().len(), 1);
        assert!(ctx.resource_refusal().is_none());
    }
    let arena = DecodeArena::new();
    let ctx = DecodeContext::for_loaded_input(&arena, &policy, 0).unwrap();
    let selection = Selection {
        faces: vec![procedural],
        ..Selection::default()
    };
    let Err(MeasureError::Codec(cadmpeg_core::CodecError::ResourceLimit(limit))) =
        measurer.measure(&ctx, &selection)
    else {
        panic!("the ruled fit must exceed the work slice recursion limit");
    };
    assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
    assert_eq!(limit.limit, WorkBudget::RECURSION_DEPTH as u64);
    assert_eq!(limit.operation, "work_budget_recursion");
    assert!(ctx.resource_refusal().is_none());
}
