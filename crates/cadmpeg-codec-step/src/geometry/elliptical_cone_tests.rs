// SPDX-License-Identifier: Apache-2.0
use super::{elliptical_cone_net, is_elliptical_cone, ConeNetExtent};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::analytic_surface_parameters_solved;
use cadmpeg_ir::eval::decode::{nurbs_surface_point, surface_point_solved};
use cadmpeg_ir::geometry::analytic::ConeSurface;
use cadmpeg_ir::geometry::nurbs::NurbsSurface;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

const EPS_CONE_NET_POINT: f64 = 1.0e-9;

/// A cone whose section has two radii and whose height changes the section.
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

/// The net point at `(u, v)` lies on the cone, and the height the net states
/// is the height the cone's chart recovers for it.
///
/// The net's `u` parameter runs over four quarter arcs and is not the section
/// angle, so the comparison projects the written point back to the cone's
/// chart instead of comparing equal parameters.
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
    let analytic = surface_point_solved(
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

/// The net is the elliptical cone over its height band, as a point set.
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

/// A band that lies beyond the apex is the same surface with the opposite
/// parameter normal, and says so.
#[test]
fn a_band_beyond_the_apex_states_the_reversed_normal() {
    use cadmpeg_ir::math::portable::Portable;
    let cone = elliptical();
    // The apex is where the section radius vanishes: -radius / tan(half_angle).
    let apex = -10.0 / 0.3_f64.portable_tan();
    let extent = ConeNetExtent {
        heights: [apex - 20.0, apex - 5.0],
        start: 0.0,
    };
    let net = elliptical_cone_net(&cone, &extent).expect("a band past the apex has a net");
    assert!(net.normal_reversed());
    let v = apex - 10.0;
    assert_on_cone(&cone, &net, 1.0, v);
}

/// A band that ends at the apex keeps a row of equal poles there and keeps
/// the normal of the side it lies on.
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
            net.normal_reversed() == reversed,
            "the band keeps the normal of its side"
        );
        // Every pole of the apex row coincides, so every `u` states the apex.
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

/// The written knot vectors state the specification's values: the `u` knots
/// are the section angle of the first pole in radians with the quarter-turn
/// multiplicities 3, 2, 2, 2, 3, and the `v` knots are the band heights.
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
