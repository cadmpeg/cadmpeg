// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::topology::FaceLoops;

use super::{curve_geometry, import, pcurve_geometry, unit};
use crate::brep::primitive::{plane, sphere};
use crate::brep::{AnalyticCurve, AnalyticPcurve, Brep, Catalog, CurveKind, Frame, PcurveKind};
use crate::schema::intrinsic::Axis;
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::{Point2, Vector3};

#[test]
fn a_face_whose_loops_are_all_dropped_is_partial() {
    let mut brep = plane(2.0, 2.0, Axis::Z);
    let loop_ = brep.faces[0].loops[0];
    brep.loops[loop_].oriented_edges.clear();
    brep.loops[loop_].vertex = None;
    let imported = import(&brep, "p", 1.0).unwrap();
    let [face] = imported.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(
        face.loops,
        FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    let [reason] = imported.unstated.as_slice() else {
        panic!("one unstated face: {:?}", imported.unstated);
    };
    assert_eq!(
        reason,
        &format!(
            "{}: no loop with an edge or vertex on a plane, which no face covers whole",
            face.id
        )
    );
}

#[test]
fn a_sphere_whose_pole_loop_is_dropped_is_whole() {
    let imported = import(&sphere(1.0), "s", 1.0).unwrap();
    let [face] = imported.faces.as_slice() else {
        panic!("one face");
    };
    assert_eq!(face.loops, FaceLoops::unspecified(Vec::new()));
    assert!(imported.unstated.is_empty(), "{:?}", imported.unstated);
}

#[test]
fn a_direction_of_any_finite_length_is_a_direction() {
    for length in [1e200, 1e-200, 1.0] {
        assert_eq!(
            unit([length, 0.0, 0.0]).map(|unit| *unit.as_raw()),
            Some(Vector3::new(1.0, 0.0, 0.0))
        );
    }
    assert_eq!(unit([0.0; 3]), None);
    assert_eq!(unit([f64::NAN, 0.0, 1.0]), None);
}

#[test]
fn issues_of_a_probed_only_brep_array_are_flushed() {
    let text =
        b"#usda 1.0\ndef BrepArray \"B\"\n{\n    double[] brep:intersectTol3d = \"bad\"\n}\n";
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(text, &arena, &policy)
        .expect("context");
    let layer = crate::test_support::parse_layer(&ctx, text).expect("layer");
    let layers = crate::layers::Layers::single(layer);
    let stage = crate::stage::compose(&ctx, &layers).expect("stage");
    let prim = stage.find("/B").expect("prim");
    let mut cache = std::collections::BTreeMap::new();
    assert!(!super::has_breps(&mut cache, prim));
    let mut issues = crate::schema::Issues::default();
    for entry in cache.into_values() {
        super::merge_issues(&mut issues, entry.issues);
    }
    assert!(
        issues
            .malformed
            .iter()
            .any(|(path, _)| path == "/B.brep:intersectTol3d"),
        "{:?}",
        issues.malformed
    );
    ctx.finish_session().expect("session");
}

#[test]
fn a_pcurve_direction_of_any_finite_length_is_a_direction() {
    let circle = |length: f64| {
        let brep = Brep {
            analytic_pcurves: vec![AnalyticPcurve {
                kind: PcurveKind::Circle,
                position: [0.0; 2],
                ref_direction: [0.0, length],
                params: vec![2.0],
                range: [0.0, 1.0],
            }],
            angle_scale: 1.0,
            ..Brep::default()
        };
        pcurve_geometry(&brep, (Catalog::Analytic, 0), [1.0; 2], 1.0)
    };
    for length in [1e200, 1e-200, 1.0] {
        let Ok((PcurveGeometry::Circle(circle), _)) = circle(length) else {
            panic!("a circle for the length {length}");
        };
        assert_eq!(circle.x_axis().get(), Point2::new(0.0, 1.0));
    }
    for length in [0.0, f64::NAN] {
        assert!(circle(length).is_err_and(|error| error.contains("reference direction")));
    }
}

#[test]
fn a_reference_direction_close_to_the_axis_gives_a_perpendicular_frame() {
    let frame = crate::brep::Frame {
        position: [0.0; 3],
        axis: [1.0; 3],
        ref_direction: [1.0 + 1.0e-12, 1.0, 1.0],
    };
    let (_, axis, reference) = super::orthonormal(&frame, 1.0).expect("the directions differ");
    assert!(axis.dot(reference).abs() < 1.0e-12);
    assert!((reference.norm() - 1.0).abs() < 1.0e-12);
}

#[test]
fn an_ellipse_with_its_second_radius_above_its_first_is_read() {
    let brep = Brep {
        analytic_curves: vec![AnalyticCurve {
            kind: CurveKind::Ellipse,
            frame: Frame {
                position: [0.0; 3],
                axis: [0.0, 0.0, 1.0],
                ref_direction: [1.0, 0.0, 0.0],
            },
            params: vec![3.0, 5.0],
        }],
        ..Brep::default()
    };

    let (SolvedCurveGeometry::Ellipse(ellipse), shift) =
        curve_geometry(&brep, (Catalog::Analytic, 0), 1.0).expect("an ellipse")
    else {
        panic!("an ellipse");
    };

    assert_eq!(ellipse.major_radius().get(), 5.0);
    assert_eq!(ellipse.minor_radius().get(), 3.0);
    assert_eq!(shift, -std::f64::consts::FRAC_PI_2);
}
