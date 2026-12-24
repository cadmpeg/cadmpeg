// SPDX-License-Identifier: Apache-2.0

use super::Fit;
use crate::design::ops::shared::Interpolation;
use crate::eval::blend_rails::Unproven;

const RESOLUTION: f64 = 1.0e-5;
const LENGTH: f64 = 10.0;

fn linear(t: f64) -> f64 {
    1.0 + 2.0 * t
}

fn smooth(t: f64) -> f64 {
    1.0 + 2.0 * t * t * (3.0 - 2.0 * t)
}

/// Places at each millimetre of the edge, up to `reach`, with the measure that
/// `radius` gives for the fraction of the edge.
fn places(reach: u8, radius: impl Fn(f64) -> f64) -> Vec<(f64, f64)> {
    (0..=reach)
        .map(|step| (f64::from(step), radius(f64::from(step) / LENGTH)))
        .collect()
}

fn law(places: &[(f64, f64)]) -> Result<Interpolation, Unproven> {
    let fit = Fit::new(places, LENGTH, RESOLUTION)?;
    fit.law(RESOLUTION).map(|(law, _)| law)
}

#[test]
fn a_measure_is_linear_only_along_the_whole_edge_and_where_it_changes() {
    assert_eq!(law(&places(10, linear)), Ok(Interpolation::Linear));
    assert_eq!(law(&places(9, linear)), Err(Unproven::RailsStopShort));
    assert_eq!(law(&places(10, |_| 2.0)), Err(Unproven::OneRadius));
    assert_eq!(law(&[]), Err(Unproven::NoRails));
}

#[test]
fn a_smooth_measure_fits_the_cubic_and_not_the_line() {
    let fit = Fit::new(&places(10, smooth), LENGTH, RESOLUTION).unwrap();
    assert!(fit.smooth <= RESOLUTION, "{}", fit.smooth);
    // `2 (3t² - 2t³ - t)` is 0.192 at the fractions 0.2 and 0.8.
    assert!((fit.linear - 0.192).abs() < 1.0e-9, "{}", fit.linear);
    let (law, ends) = fit.law(RESOLUTION).unwrap();
    assert_eq!(law, Interpolation::Smooth);
    assert!((ends[0] - 1.0).abs() < 1.0e-9 && (ends[1] - 3.0).abs() < 1.0e-9);

    let fit = Fit::new(&places(10, linear), LENGTH, RESOLUTION).unwrap();
    assert!(fit.linear <= RESOLUTION, "{}", fit.linear);
    assert!((fit.smooth - 0.192).abs() < 1.0e-9, "{}", fit.smooth);
}

#[test]
fn a_measure_between_the_two_laws_fits_neither() {
    let between = |t: f64| f64::midpoint(linear(t), smooth(t));
    assert_eq!(law(&places(10, between)), Err(Unproven::OtherLaw));
}

#[test]
fn places_beyond_the_edge_fit_only_the_line() {
    let beyond = |law: fn(f64) -> f64| {
        let mut places = places(10, law);
        places.push((11.0, law(1.1)));
        places
    };
    assert_eq!(law(&beyond(linear)), Ok(Interpolation::Linear));
    assert_eq!(law(&beyond(smooth)), Err(Unproven::OtherLaw));
}

#[test]
fn a_measure_that_is_not_a_number_fits_no_law() {
    let mut places = places(10, linear);
    places[5].1 = f64::NAN;
    assert_eq!(law(&places), Err(Unproven::OtherLaw));
}
