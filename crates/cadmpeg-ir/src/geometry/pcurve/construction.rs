// SPDX-License-Identifier: Apache-2.0
//! Pole pairing and construction for polar parameter-space NURBS carriers.

use super::{PolarNurbsPole, PolarNurbsPoles, PolarPcurveNurbs, WeightedPolarNurbsPole};
use crate::geometry::nurbs::{
    admit_knots, map_pole_with, pair_optional_weights, validate_curve_header, KnotValue,
    NurbsError, PoleValue, WeightValue,
};
use crate::scalar::FinitePoint2;
use crate::scalar::FiniteReal;

pub(super) fn pair_polar_lanes<P, S, W: WeightValue>(
    poles: Vec<PolarNurbsPole<P, S>>,
    weights: Option<Vec<W>>,
) -> Result<PolarNurbsPoles<P, S>, NurbsError> {
    pair_optional_weights(
        poles,
        weights,
        "polar poles",
        |poles| PolarNurbsPoles::Polynomial { poles },
        |poles| PolarNurbsPoles::Rational { poles },
        |pole, weight| WeightedPolarNurbsPole {
            radial: pole.radial,
            axial: pole.axial,
            weight,
        },
    )
}

pub(super) fn build_polar<P: PoleValue<FinitePoint2>, S: PoleValue<FiniteReal>, K: KnotValue>(
    degree: u32,
    knots: K,
    poles: PolarNurbsPoles<P, S>,
    periodic: bool,
) -> Result<PolarPcurveNurbs, NurbsError> {
    validate_curve_header(
        degree,
        knots.knot_count(),
        poles.count(),
        "poles",
        Some("polar NURBS degree must be positive"),
    )?;
    let map_polar =
        |radial: P, axial: S| map_pole_with((radial, axial), "poles contain a non-finite value");
    let poles = poles.try_map_poles(map_polar)?;
    let knots = admit_knots(knots, "")?;
    Ok(PolarPcurveNurbs {
        degree,
        knots,
        poles,
        periodic,
    })
}
