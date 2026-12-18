use super::{rolling_ball_jet_point, EvaluationFailure};
use crate::geometry::blends::{
    RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
};
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::math::{Point3, Vector3};

fn zero_derivative() -> RollingBallJetDerivative {
    RollingBallJetDerivative {
        first_limit: Vector3::new(0.0, 0.0, 0.0),
        second_limit: Vector3::new(0.0, 0.0, 0.0),
        center: Vector3::new(0.0, 0.0, 0.0),
        angle: 0.0,
    }
}

fn station_at(knot: f64, radius: f64, angle: f64) -> RollingBallJetStation {
    let (sin_a, cos_a) = angle.sin_cos();
    RollingBallJetStation {
        knot,
        multiplicity: 6,
        site: RollingBallJetSite {
            first_limit: Point3::new(radius, 0.0, knot),
            second_limit: Point3::new(radius * cos_a, radius * sin_a, knot),
            center: Point3::new(0.0, 0.0, knot),
            angle,
            first_derivative: zero_derivative(),
            second_derivative: zero_derivative(),
        },
    }
}

#[test]
fn rolling_ball_jet_admits_sub_tolerance_station_radius_jitter_and_pinched_end() {
    const TEST_TOL: f64 = 1e-4;
    let base_r = 3.0;
    let jittered_r = base_r * (1.0 + 2.0e-6);
    let pinched = ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::try_new(
            5,
            vec![
                station_at(0.0, base_r, 0.0),
                station_at(10.0, jittered_r, std::f64::consts::FRAC_PI_2),
            ],
        )
        .expect("admitted rolling-ball stations"),
    );

    let at_pinch = rolling_ball_jet_point(&pinched, 0.0, 0.5)
        .expect("exact pinch point")
        .get();
    assert!(at_pinch.distance(Point3::new(base_r, 0.0, 0.0)) < TEST_TOL);

    // Near-zero Hermite parameter where interpolated angle is non-zero but <= 1e-12.
    let near_pinch = rolling_ball_jet_point(&pinched, 1.0e-4, 0.5)
        .expect("near-pinch point")
        .get();
    assert!(near_pinch.distance(Point3::new(base_r, 0.0, 0.0)) < TEST_TOL);

    let mid = rolling_ball_jet_point(&pinched, 10.0, 0.5)
        .expect("open-end midpoint")
        .get();
    let expected_xy = base_r * std::f64::consts::FRAC_1_SQRT_2;
    assert!((mid.x - expected_xy).abs() < TEST_TOL);
    assert!((mid.y - expected_xy).abs() < TEST_TOL);
}

#[test]
fn rolling_ball_jet_still_rejects_large_station_radius_disagreement() {
    let base_r = 3.0;
    let bad_r = base_r * (1.0 + 5.0e-5);
    let mismatched = ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::try_new(
            5,
            vec![
                station_at(0.0, base_r, std::f64::consts::FRAC_PI_2),
                station_at(10.0, bad_r, std::f64::consts::FRAC_PI_2),
            ],
        )
        .expect("stations with distinct per-station radii"),
    );
    assert_eq!(
        rolling_ball_jet_point(&mismatched, 5.0, 0.5),
        Err(EvaluationFailure::NoValue)
    );
}
