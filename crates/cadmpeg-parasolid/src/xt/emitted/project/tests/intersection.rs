// SPDX-License-Identifier: Apache-2.0
//! Unit tests of the intersection support pcurve.

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::Point3;

fn test_nurbs_curve(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<Point3>,
    weights: Option<Vec<f64>>,
) -> NurbsCurve {
    NurbsCurve::from_lanes(degree, knots, control_points, weights, false)
        .expect("valid test NURBS curve")
}

#[test]
fn an_off_contract_support_pcurve_is_cleared_and_a_matching_one_kept() {
    use cadmpeg_ir::geometry::analytic::PlaneSurface;
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::geometry::{
        intersection_curves::IntcurveSupportContext, intersection_curves::IntcurveSupportSide,
        procedural_curves::ProceduralCurveDefinition, Curve, CurveGeometry, ProceduralCurve,
        SolvedCurveGeometry, Surface,
    };
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, SurfaceId};
    use cadmpeg_ir::math::{Point2, Vector3};

    let plane = |key: &str, normal: Vector3, u_axis: Vector3| Surface {
        id: SurfaceId::mint(format!("test:model:entity#synthetic:{key}")).unwrap(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
            PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), normal, u_axis).unwrap(),
        )),
    };
    let floor = plane(
        "floor",
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    );
    let wall = plane(
        "wall",
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
    );
    let line = |from: Point2, to: Point2| PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(1, vec![0.0, 0.0, 1.0, 1.0], vec![from, to], None, false)
            .unwrap(),
    };
    let side = |surface: &Surface, pcurve: PcurveGeometry| IntcurveSupportSide {
        surface: Some(surface.id.clone()),
        pcurve: Some(pcurve.into()),
    };
    let context = IntcurveSupportContext::try_new(
        [
            side(&floor, line(Point2::new(0.0, 0.0), Point2::new(0.0, 10.0))),
            side(&wall, line(Point2::new(5.0, 5.0), Point2::new(10.0, 5.0))),
        ],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    let construction = ProceduralCurveId::mint("test:model:entity#synthetic:meet").unwrap();
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry.surfaces = vec![floor, wall];
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        id: CurveId::mint("test:model:entity#synthetic:meet-curve").unwrap(),
        parameter_range: None,
        source_object: None,
        geometry: CurveGeometry::Procedural {
            construction,
            cache: Some(SolvedCurveGeometry::Nurbs(test_nurbs_curve(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                None,
            ))),
        },
    });
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let cleared =
        crate::xt::emitted::project::site::clear_off_contract_support_pcurves(&ctx, &mut ir)
            .unwrap();
    assert_eq!(cleared, 1);
    let ProceduralCurveDefinition::Intersection { context, .. } =
        ir.geometry.procedural_curves[0].definition()
    else {
        panic!("intersection construction");
    };
    assert!(context.sides()[0].pcurve.is_some());
    assert!(context.sides()[1].pcurve.is_none());
}
