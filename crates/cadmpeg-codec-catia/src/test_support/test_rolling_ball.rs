// SPDX-License-Identifier: Apache-2.0
//! A rolling-ball construction with a known cylinder form.

use cadmpeg_ir::geometry::blends::{
    RollingBallJetDerivative, RollingBallJetSite, RollingBallJetStation, RollingBallJetStations,
};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::math::{Point3, Vector3};

/// A rolling ball of radius 3 with a straight spine along Z. `turns` holds the
/// angle of each station.
pub(crate) fn rolling_ball(turns: [f64; 2]) -> ProceduralSurfaceDefinition {
    let rest = Vector3::new(0.0, 0.0, 0.0);
    let along = Vector3::new(0.0, 0.0, 1.0);
    let derivative = |vector| RollingBallJetDerivative {
        first_limit: vector,
        second_limit: vector,
        center: vector,
        angle: 0.0,
    };
    let station = |(knot, angle): (f64, f64)| RollingBallJetStation {
        knot,
        multiplicity: 6,
        site: RollingBallJetSite {
            first_limit: Point3::new(3.0, 0.0, knot),
            second_limit: Point3::new(3.0 * angle.cos(), 3.0 * angle.sin(), knot),
            center: Point3::new(0.0, 0.0, knot),
            angle,
            first_derivative: derivative(along),
            second_derivative: derivative(rest),
        },
    };
    ProceduralSurfaceDefinition::RollingBallJet(
        RollingBallJetStations::try_new(
            5,
            [0.0, 10.0].into_iter().zip(turns).map(station).collect(),
        )
        .expect("stations"),
    )
}
