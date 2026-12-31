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

#[test]
fn an_owner_states_places_only_from_one_list_with_distinct_places() {
    let rows = [
        ("kept", 1, "a", Some(4)),
        ("kept", 1, "b", Some(2)),
        ("two lists", 1, "c", Some(0)),
        ("two lists", 2, "d", Some(1)),
        ("shared place", 1, "e", Some(3)),
        ("shared place", 1, "f", Some(3)),
        ("unplaced", 1, "g", Some(0)),
        ("unplaced", 1, "h", None),
    ];
    assert_eq!(
        listed_positions(rows),
        BTreeMap::from([("a", 4), ("b", 2), ("g", 0)])
    );
}
