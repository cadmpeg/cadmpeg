// SPDX-License-Identifier: Apache-2.0
use super::*;

fn real(value: f64) -> FiniteReal {
    FiniteReal::new(value).expect("finite")
}

fn deviations(lower: f64, upper: f64) -> Deviations {
    Deviations {
        lower: real(lower),
        upper: real(upper),
    }
}

#[test]
fn a_stored_pair_is_ordered_reversed_or_equal() {
    assert_eq!(
        DeviationPair::new(real(-0.1), real(0.2)),
        DeviationPair::Ordered(deviations(-0.1, 0.2))
    );
    assert_eq!(
        DeviationPair::new(real(0.2), real(-0.1)),
        DeviationPair::Reversed(deviations(-0.1, 0.2))
    );
    assert_eq!(
        DeviationPair::new(real(-0.0), real(0.0)),
        DeviationPair::Equal(real(0.0))
    );
}

#[test]
fn a_limit_states_the_shortest_deviation_that_gives_it_back() {
    let nominal = real(10.0);
    assert_eq!(
        DeviationPair::of_limits(nominal, real(9.9), real(10.1)),
        Some(DeviationPair::Ordered(deviations(-0.1, 0.1)))
    );
    assert_eq!(
        DeviationPair::of_limits(nominal, real(10.1), real(9.9)),
        Some(DeviationPair::Reversed(deviations(-0.1, 0.1)))
    );
    assert_eq!(
        DeviationPair::of_limits(nominal, nominal, nominal),
        Some(DeviationPair::Equal(real(0.0)))
    );
    assert_eq!(
        DeviationPair::of_limits(real(-f64::MAX), real(0.0), real(f64::MAX)),
        None
    );
}
