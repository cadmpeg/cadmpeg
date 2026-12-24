// SPDX-License-Identifier: Apache-2.0
use super::*;

fn close(actual: Option<FinitePoint3>, expected: Point3) {
    assert!(actual.unwrap().get().distance(expected) < 1.0e-12);
}

#[test]
fn planar_line_and_circle_offsets() {
    let normal = Vector3::new(0.0, 0.0, 1.0);
    for t in [0.0_f64, 0.25, 1.0, 2.0] {
        close(
            offset(
                Point3::new(t, 0.0, 0.0),
                Vector3::new(1.0, 0.0, 0.0),
                normal,
                2.0,
            ),
            Point3::new(t, 2.0, 0.0),
        );
        close(
            offset(
                Point3::new(3.0 * t.cos(), 3.0 * t.sin(), 0.0),
                Vector3::new(-t.sin(), t.cos(), 0.0),
                normal,
                1.0,
            ),
            Point3::new(2.0 * t.cos(), 2.0 * t.sin(), 0.0),
        );
    }
    assert!(offset(Point3::new(0.0, 0.0, 0.0), normal, normal, 1.0).is_none());
}

#[test]
fn a_projection_onto_a_cone_ends_at_the_plane_of_the_apex() {
    use crate::geometry::analytic::{ConeSurface, LineCurve};
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::surface_curves::ProjectionTail;
    use crate::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use crate::ids::{CurveId, SurfaceId};

    let mut ir = crate::CadIr::empty();
    let source = CurveId::mint("test:projection:curve#source").unwrap();
    let support = SurfaceId::mint("test:projection:surface#cone").unwrap();
    let up = Vector3::new(0.0, 0.0, 1.0);
    // The source runs along the axis at the distance 3. The apex is at z = 0.
    let line = LineCurve::try_new(Point3::new(3.0, 0.0, 0.0), up).unwrap();
    let cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        up,
        Vector3::new(1.0, 0.0, 0.0),
        0.0,
        1.0,
        std::f64::consts::FRAC_PI_4,
    );
    ir.geometry.curves.push(Curve {
        id: source.clone(),
        source_object: None,
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(line)),
    });
    ir.geometry.surfaces.push(Surface {
        id: support.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone.unwrap())),
    });
    let side = |surface| IntcurveSupportSide {
        surface,
        pcurve: None,
    };
    let context = IntcurveSupportContext::try_new(
        [side(Some(support)), side(None)],
        [-1.0, 1.0],
        std::array::from_fn(|_| Vec::new()),
    );
    let payload = ProjectionCurvePayload::try_new(
        context.unwrap(),
        false,
        source,
        ProjectionTail::EarlyClose { flag: false },
    )
    .unwrap();
    let index = ModelIndex::build(&ir);
    let projected =
        |height| projection_point(EvaluationAdmission::Standard, &index, &payload, height);
    close(projected(1.0).ok(), Point3::new(2.0, 0.0, 2.0));
    close(projected(0.0).ok(), Point3::new(1.5, 0.0, 1.5));
    assert!(matches!(projected(-1.0), Err(EvaluationFailure::NoValue)));
}
