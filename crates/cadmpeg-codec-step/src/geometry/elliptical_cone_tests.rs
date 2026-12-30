// SPDX-License-Identifier: Apache-2.0
use super::{elliptical_cone_net, is_elliptical_cone, ConeNetExtent};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::analytic_surface_parameters_solved;
use cadmpeg_ir::eval::decode::{nurbs_surface_point, surface_point};
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const EPS_CONE_NET_POINT: f64 = 1.0e-9;

fn elliptical() -> ConeSurface {
    ConeSurface::try_new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
        0.6,
        0.3,
    )
    .expect("finite elliptical cone")
}

fn assert_on_cone(cone: &ConeSurface, net: &NurbsSurface, u: f64, v: f64) {
    let source = SolvedSurfaceGeometry::Cone(*cone);
    let written = nurbs_surface_point(EvaluationAdmission::Standard, net, u, v)
        .expect("net point")
        .get();
    let parameters = analytic_surface_parameters_solved(&source, written).expect("cone projection");
    let parameters = Point2::from(parameters);
    assert!(
        (parameters.v - v).abs() < EPS_CONE_NET_POINT,
        "u {u} v {v}: net height {} against {v}",
        parameters.v
    );
    let analytic = surface_point(
        EvaluationAdmission::Standard,
        &source,
        parameters.u,
        parameters.v,
    )
    .expect("cone point")
    .get();
    assert!(
        written.distance(analytic) < EPS_CONE_NET_POINT,
        "u {u} v {v}: {written:?} against {analytic:?}"
    );
}

#[test]
fn the_net_is_the_elliptical_cone_over_its_height_band() {
    let cone = elliptical();
    let extent = ConeNetExtent {
        heights: [-4.0, 6.0],
        start: std::f64::consts::FRAC_PI_4,
    };
    let net = elliptical_cone_net(&cone, &extent).expect("a regular band has a net");
    assert_eq!(net.u_degree(), 2);
    assert_eq!(net.v_degree(), 1);
    assert!(net.u_periodic(), "the closed section is a periodic net");
    assert!(!net.normal_reversed());
    for v in [-4.0, -1.25, 0.0, 2.5, 6.0] {
        for step in 0..=16 {
            let u = extent.start + f64::from(step) * std::f64::consts::PI / 8.0;
            assert_on_cone(&cone, &net, u, v);
        }
    }
}

#[test]
fn a_band_beyond_the_apex_states_the_reversed_normal() {
    use cadmpeg_ir::math::portable::Portable;
    let cone = elliptical();
    let apex = -10.0 / 0.3_f64.portable_tan();
    let extent = ConeNetExtent {
        heights: [apex - 20.0, apex - 5.0],
        start: 0.0,
    };
    let net = elliptical_cone_net(&cone, &extent).expect("a band past the apex has a net");
    assert!(!net.normal_reversed());
    let v = apex - 10.0;
    assert_on_cone(&cone, &net, 1.0, v);
}

#[test]
fn a_band_that_reaches_the_apex_ends_its_net_there() {
    use cadmpeg_ir::math::portable::Portable;
    let cone = elliptical();
    let apex = -10.0 / 0.3_f64.portable_tan();
    let apex_point = Point3::new(1.0, 2.0, 3.0 + apex);
    for (heights, reversed) in [([apex, apex + 10.0], false), ([apex - 10.0, apex], true)] {
        let extent = ConeNetExtent {
            heights,
            start: 0.0,
        };
        let net =
            elliptical_cone_net(&cone, &extent).expect("a band that reaches the apex has a net");
        assert!(
            !net.normal_reversed(),
            "the patch parameterization already matches the cone normal on both sides of the apex"
        );
        for step in 0..=8 {
            let u = f64::from(step) * std::f64::consts::FRAC_PI_4;
            let written = nurbs_surface_point(EvaluationAdmission::Standard, &net, u, apex)
                .expect("net point at the apex row")
                .get();
            assert!(
                written.distance(apex_point) < EPS_CONE_NET_POINT,
                "u {u}: {written:?} against the apex {apex_point:?}"
            );
        }
        let mid = if reversed { apex - 5.0 } else { apex + 5.0 };
        assert_on_cone(&cone, &net, 1.0, mid);
    }
}

#[test]
fn a_band_that_crosses_the_apex_and_a_circular_cone_have_no_net() {
    use cadmpeg_ir::math::portable::Portable;
    let cone = elliptical();
    let apex = -10.0 / 0.3_f64.portable_tan();
    let across = ConeNetExtent {
        heights: [apex - 1.0, apex + 1.0],
        start: 0.0,
    };
    assert!(elliptical_cone_net(&cone, &across).is_none());
    let tiny_cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0,
        0.6,
        std::f64::consts::FRAC_PI_4,
    )
    .expect("unit elliptical cone");
    let barely_past_apex = ConeNetExtent {
        heights: [-1.0 - 5.0e-10, 5.0],
        start: 0.0,
    };
    assert!(elliptical_cone_net(&tiny_cone, &barely_past_apex).is_none());
    let small_cone = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        1.0e-4,
        0.6,
        1.0e-5,
    )
    .expect("shallow small elliptical cone");
    let small_across = ConeNetExtent {
        heights: [-10.0 - 7.6e-6, -10.0 + 7.6e-6],
        start: 0.0,
    };
    assert!(elliptical_cone_net(&small_cone, &small_across).is_none());
    let empty = ConeNetExtent {
        heights: [2.0, 2.0],
        start: 0.0,
    };
    assert!(elliptical_cone_net(&cone, &empty).is_none());
    assert!(is_elliptical_cone(&elliptical()));
    let circular = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
        1.0,
        0.3,
    )
    .expect("finite circular cone");
    assert!(!is_elliptical_cone(&circular));
    let cylinder = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        10.0,
        0.6,
        0.0,
    )
    .expect("finite elliptical cylinder");
    assert!(!is_elliptical_cone(&cylinder));
}

#[test]
fn the_net_states_its_knot_values_in_radians_and_height() {
    let cone = elliptical();
    let start = std::f64::consts::FRAC_PI_4;
    let extent = ConeNetExtent {
        heights: [-4.0, 6.0],
        start,
    };
    let net = elliptical_cone_net(&cone, &extent).expect("a regular band has a net");
    let mut expected_u = Vec::new();
    for (quarter, multiplicity) in (0_u32..).zip([3_u32, 2, 2, 2, 3]) {
        for _ in 0..multiplicity {
            expected_u.push(f64::from(quarter).mul_add(std::f64::consts::PI / 2.0, start));
        }
    }
    assert_eq!(net.u_knots().as_slice(), expected_u.as_slice());
    assert_eq!(net.v_knots().as_slice(), [-4.0, -4.0, 6.0, 6.0]);
}

#[test]
fn a_net_trim_keeps_its_ends_in_the_order_of_its_direction() {
    const FORWARD: bool = true;
    let cone = elliptical();
    let extent = ConeNetExtent {
        heights: [-4.0, 6.0],
        start: 0.3,
    };
    let net = elliptical_cone_net(&cone, &extent).expect("a regular band has a net");
    let source = SolvedSurfaceGeometry::Cone(cone);
    let parts = [
        ([0.4, 1.0], FORWARD),
        ([2.0, 5.9], FORWARD),
        ([6.0, 6.5], FORWARD),
        ([5.9, 0.2], FORWARD),
        ([1.2, 0.4], !FORWARD),
        ([0.2, 5.0], !FORWARD),
    ];
    for (angles, forward) in parts {
        let trim = extent.net_trim([angles, [-9.0, 2.0]], forward);
        let ([us, vs], senses) = trim.expect("a part beside the start of the net");
        assert_eq!(vs, [-4.0, 2.0]);
        assert_eq!(senses, [forward, true]);
        assert_eq!(us[1] > us[0], forward, "{angles:?}: {us:?}");
        for (u, angle) in us.into_iter().zip(angles) {
            let written = nurbs_surface_point(EvaluationAdmission::Standard, &net, u, 2.0);
            let stated = surface_point(EvaluationAdmission::Standard, &source, angle, 2.0);
            let (written, stated) = (written.expect("net point"), stated.expect("cone point"));
            assert!(
                written.get().distance(stated.get()) < EPS_CONE_NET_POINT,
                "{angle}"
            );
        }
    }
    let turn = [0.3, 0.3 + std::f64::consts::TAU];
    let whole = [1.0, 1.0 + std::f64::consts::TAU];
    let written = extent.net_trim([whole, [0.0, 1.0]], FORWARD);
    assert_eq!(written.expect("the whole turn").0[0], turn);
    for (angles, heights) in [([0.2, 1.4], [0.0, 1.0]), ([0.4, 1.0], [7.0, 9.0])] {
        assert!(extent.net_trim([angles, heights], FORWARD).is_none());
    }
}
