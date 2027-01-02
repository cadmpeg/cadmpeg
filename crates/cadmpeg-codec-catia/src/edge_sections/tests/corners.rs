// SPDX-License-Identifier: Apache-2.0
//! The corners of a parameter curve between the samples of a lift.

use super::*;

#[test]
fn a_corner_of_a_parameter_curve_between_the_lift_samples_is_in_the_edge_curve() {
    use cadmpeg_ir::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use cadmpeg_ir::geometry::surface_curves::SurfaceCurveFamily;
    use cadmpeg_ir::scalar::DirectedParameterRange;

    let ends = [Point3::new(0.0, 2.0, 0.0), Point3::new(3.0, 2.0, 0.0)];
    let mut ir = edge_between(
        [plane(ORIGIN, Z, X), plane(Point3::new(0.0, 2.0, 0.0), Y, X)],
        &ends,
        false,
    );
    // The image runs ahead and back between the samples at 57/32 and 58.5/32.
    let pcurve = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.79, 1.8, 1.81, 3.0, 3.0],
        [0.0, 1.79, 2.3, 1.81, 3.0]
            .map(|u| Point2::new(u, 2.0))
            .to_vec(),
        None,
        false,
    )
    .expect("pcurve");
    let side = IntcurveSupportSide {
        surface: Some(ir.geometry.surfaces[0].id.clone()),
        pcurve: Some(SupportPcurve::new(
            PcurveGeometry::Nurbs { nurbs: pcurve },
            DirectedParameterRange::new([0.0, 3.0]).ok(),
        )),
        ..IntcurveSupportSide::new()
    };
    let support_ctx = IntcurveSupportContext::without_discontinuities(
        [side, IntcurveSupportSide::new()],
        [0.0, 1.0],
    )
    .expect("context");
    let construction = cadmpeg_ir::ids::ProceduralCurveId::mint("catia:test:procedural-curve#0")
        .expect("construction");
    let curve_id = ir.geometry.curves[0].id.clone();
    let _attached = ir.geometry.add_procedural_curve(
        &curve_id,
        cadmpeg_ir::geometry::ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::SurfaceCurve {
                family: SurfaceCurveFamily::Parametric {
                    context: support_ctx,
                    tail: None,
                },
                fit_tolerance: None,
            },
        ),
    );
    assert!(complete(&mut ir).is_empty());
    let (geometry, _) = curve(&ir);
    let corner = crate::test_support::with_service_context(|ctx| {
        cadmpeg_ir::eval::decode::curve_point(ctx, geometry, 1.8)
            .expect("point")
            .get()
    });
    assert!((corner.x - 2.3).abs() < 1.0e-6, "{corner:?}");
}
