// SPDX-License-Identifier: Apache-2.0
//! Values the writer computes from admitted geometry are admitted before
//! they are written: a 3DM archive states no non-finite number.

use cadmpeg_core::CodecError;
use cadmpeg_ir::math::{Point3, Vector3};

fn assert_refused(written: Result<Vec<u8>, CodecError>, field: &str) {
    let Err(CodecError::NotImplemented(message)) = written else {
        panic!("{field}: {written:?}");
    };
    assert!(message.contains(field), "{message}");
}

#[test]
fn non_finite_computed_values_are_refused() {
    use cadmpeg_ir::geometry::nurbs::{
        NurbsCurve, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes,
    };

    assert_refused(
        super::super::circle_payload(
            Point3::new(1.7e308, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0e308,
            [0.0, std::f64::consts::TAU],
        ),
        "circle arc point coordinate",
    );
    assert_refused(
        super::super::plane_surface_payload(
            Point3::new(1.7e308, 1.7e308, 0.0),
            Vector3::new(0.6, 0.8, 0.0),
            Vector3::new(0.8, -0.6, 0.0),
        ),
        "plane equation constant",
    );

    let curve = NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point3::new(1.0e300, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)],
        Some(vec![1.0e10, 1.0]),
        false,
    )
    .expect("finite poles and positive weights are admitted by the IR");
    assert_refused(
        super::super::nurbs_curve_payload(&curve),
        "NURBS curve homogeneous pole coordinate",
    );

    let surface = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(1.0e300, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
            Some(vec![vec![1.0e10, 1.0], vec![1.0, 1.0]]),
        ),
        false,
    )
    .expect("finite poles and positive weights are admitted by the IR");
    assert_refused(
        super::super::nurbs_surface_payload(&surface, 4),
        "NURBS surface homogeneous pole coordinate",
    );

    assert_refused(
        super::super::bounded_line_payload([0.0; 3], [f64::INFINITY, 0.0, 0.0], [0.0, 1.0], 2),
        "line endpoint coordinate",
    );
}

#[test]
fn placed_brep_refuses_near_singular_transform() {
    let ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let near_singular = cadmpeg_ir::transform::Transform::affine([
        [1.0, 1.0, 0.0, 0.0],
        [1.0, 1.0 + 1.0e-14, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("finite affine transform");
    let err = super::super::placed_brep(&ir, near_singular)
        .expect_err("near-singular placement must be refused");
    assert!(
        err.to_string().contains("singular"),
        "expected singular error, got {err:?}"
    );
}

#[test]
fn brep_scope_keeps_loop_vertex_and_vertex_pcurve_and_mirror_reverses_it() {
    use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
    use cadmpeg_ir::ids::PcurveId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::{LoopBoundary, PcurveUse};

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let vertex_id = ir.geometry.vertices[0].id.clone();
    let pcurve_id = PcurveId::mint("test:vertex-loop:pcurve#0").expect("id");
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve_id.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line"),
        ),
        metadata: PcurveMetadata::general(None, None, None),
    });
    ir.geometry.loops[0].boundary = LoopBoundary::Vertex {
        vertex: vertex_id.clone(),
        pcurves: vec![PcurveUse {
            parameter_range: Some(DirectedParameterRange::new([0.0, 2.0]).expect("range")),
            ..PcurveUse::new(pcurve_id.clone())
        }],
    };
    let index = cadmpeg_ir::queries::body_reach::BodyIndex::new(&ir.geometry);
    let body = &ir.geometry.bodies[0];
    let region = &ir.geometry.regions[0];
    let shell = &ir.geometry.shells[0].id;
    let faces = ir.geometry.faces.iter().collect::<Vec<_>>();
    let scope =
        super::super::brep_scope(&ir, &index, "scope".to_owned(), body, region, shell, &faces);
    assert!(
        scope.ir.geometry.vertices.iter().any(|v| v.id == vertex_id),
        "loop vertex must stay in brep_scope"
    );
    assert!(
        scope.ir.geometry.pcurves.iter().any(|p| p.id == pcurve_id),
        "loop vertex pcurve must stay in brep_scope"
    );
    let mirror = cadmpeg_ir::transform::Transform::affine([
        [-1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .expect("mirror");
    let (placed, _) = super::super::placed_brep(&scope.ir, mirror).expect("placed mirror");
    let LoopBoundary::Vertex { pcurves, .. } = &placed.geometry.loops[0].boundary else {
        panic!("expected vertex loop");
    };
    assert_eq!(
        pcurves[0]
            .parameter_range
            .map(DirectedParameterRange::endpoints),
        Some([2.0, 0.0]),
        "vertex pcurve must reverse on mirrored body"
    );
}

#[test]
fn admit_pcurve_accepts_use_range_within_rounding_of_knot_domain() {
    use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs};
    use cadmpeg_ir::ids::PcurveId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::DirectedParameterRange;
    use cadmpeg_ir::topology::PcurveUse;

    let lo = 1.982_011_485_064_447_7_f64;
    let hi = 2.411_853_222_428_135_3_f64;
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![lo, lo, hi, hi],
        vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)],
        None,
        false,
    )
    .expect("pcurve nurbs");
    let pcurve = Pcurve {
        id: PcurveId::mint("test:rounding:pcurve#0").expect("id"),
        geometry: PcurveGeometry::Nurbs { nurbs },
        metadata: PcurveMetadata::general(None, None, None),
    };
    let use_ = PcurveUse {
        parameter_range: Some(
            DirectedParameterRange::new([lo + 8.882e-16, hi + 8.882e-16]).expect("range"),
        ),
        ..PcurveUse::new(pcurve.id.clone())
    };
    let admitted = super::super::admit_pcurve(None, &use_, &pcurve, false)
        .expect("use range within rounding must admit the pcurve");
    assert_eq!(admitted.domain, [lo, hi]);
    let sub = PcurveUse {
        parameter_range: Some(DirectedParameterRange::new([lo + 0.05, hi]).expect("range")),
        ..PcurveUse::new(pcurve.id.clone())
    };
    assert!(
        matches!(
            super::super::admit_pcurve(None, &sub, &pcurve, false),
            Err(cadmpeg_core::CodecError::NotImplemented(_))
        ),
        "genuine sub-interval must still be refused"
    );
}
