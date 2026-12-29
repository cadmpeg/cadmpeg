// SPDX-License-Identifier: Apache-2.0

use super::super::axis::SectionAxis;
use super::{SectionCoordinateVariable, SectionEqualLengthConstraint, SectionEquationFixture};
use std::collections::BTreeMap;

#[test]
fn unsigned_distance_branches_resolve_only_a_fully_anchored_chain() {
    for fully_anchored in [false, true] {
        let mut equations = vec![SectionEquationFixture::point_value(1, SectionAxis::U, 0.0)];
        if fully_anchored {
            equations.extend((2..=13).map(|point| {
                SectionEquationFixture::point_value(point, SectionAxis::U, f64::from(point - 1))
            }));
        }
        let distances = (1..=12)
            .map(|point| (point, point + 1, SectionAxis::U, 1.0))
            .collect::<Vec<_>>();
        let stored = BTreeMap::from([((1, SectionAxis::U), 0.0)]);
        let solved = crate::decode::with_service_context(|ctx| {
            super::solve_unsigned_dimension_coordinates(
                ctx,
                &equations,
                &stored,
                &distances,
                &mut Vec::new(),
            )
        })
        .expect("4096 sign choices share one system");
        let expected = if fully_anchored {
            (2..=13)
                .map(|point| ((point, SectionAxis::U), f64::from(point - 1)))
                .collect()
        } else {
            BTreeMap::new()
        };
        assert_eq!(solved, expected);
    }
}

#[test]
fn numerical_followup_equal_length_tangency_keeps_its_single_coordinate() {
    let coordinates = BTreeMap::from([
        (1, [Some(0.0), Some(0.0)]),
        (2, [Some(0.3), Some(0.4)]),
        (3, [None, Some(0.0)]),
        (4, [Some(0.0), Some(0.5)]),
    ]);
    let constraints = [SectionEqualLengthConstraint {
        first: [1, 2],
        second: [3, 4],
        equation_id: 7,
        offset: 0,
        active: Some(true),
    }];
    let expected: BTreeMap<SectionCoordinateVariable, Option<f64>> =
        BTreeMap::from([((3, SectionAxis::U), Some(0.0))]);
    assert_eq!(
        super::section_equal_length_coordinate_values(&constraints, &coordinates),
        expected
    );
}

fn equal_length_tangency_u(
    segment: [f64; 2],
    partner_u: f64,
    length: f64,
) -> BTreeMap<SectionCoordinateVariable, Option<f64>> {
    let coordinates = BTreeMap::from([
        (1, [Some(0.0), Some(0.0)]),
        (2, [Some(segment[0]), Some(segment[1])]),
        (3, [None, Some(0.0)]),
        (4, [Some(partner_u), Some(length)]),
    ]);
    let constraints = [SectionEqualLengthConstraint {
        first: [1, 2],
        second: [3, 4],
        equation_id: 7,
        offset: 0,
        active: Some(true),
    }];
    super::section_equal_length_coordinate_values(&constraints, &coordinates)
}

#[test]
fn numerical_followup_equal_length_tangency_states_its_off_axis_root() {
    for (segment, partner_u, length) in [
        ([3.3, 4.3], 0.001, 5.420_332_093_147_061),
        ([0.3, 0.4], 0.001, 0.5),
        ([1.1, 2.2], 0.01, 2.459_674_775_249_769),
    ] {
        let expected: BTreeMap<SectionCoordinateVariable, Option<f64>> =
            BTreeMap::from([((3, SectionAxis::U), Some(partner_u))]);
        assert_eq!(
            equal_length_tangency_u(segment, partner_u, length),
            expected
        );
    }
}

#[test]
fn sign_branch_cap_skips_the_component_and_names_the_bound() {
    let equations = [SectionEquationFixture::point_value(1, SectionAxis::U, 0.0)];
    let distances = (1..=13)
        .map(|point| (point, point + 1, SectionAxis::U, 1.0))
        .collect::<Vec<_>>();
    let stored = BTreeMap::from([((1, SectionAxis::U), 0.0)]);
    let mut losses = Vec::new();
    let solved = crate::decode::with_service_context(|ctx| {
        super::solve_unsigned_dimension_coordinates(
            ctx,
            &equations,
            &stored,
            &distances,
            &mut losses,
        )
    })
    .expect("a local sign-branch cap is not a decode failure");
    assert!(solved.is_empty());
    assert!(losses.iter().any(|loss| {
        loss.code == crate::loss::CreoLossCode::SectionSignBranchesCapped.kind()
            && loss.message.contains("MAX_SIGNED_BRANCHES")
    }));
}

#[test]
fn sign_branch_cap_of_the_same_component_is_reported_once() {
    let equations = [SectionEquationFixture::point_value(1, SectionAxis::U, 0.0)];
    let distances = (1..=13)
        .map(|point| (point, point + 1, SectionAxis::U, 1.0))
        .collect::<Vec<_>>();
    let stored = BTreeMap::from([((1, SectionAxis::U), 0.0)]);
    let mut losses = Vec::new();
    let solve = |losses: &mut Vec<_>| {
        crate::decode::with_service_context(|ctx| {
            super::solve_unsigned_dimension_coordinates(
                ctx, &equations, &stored, &distances, losses,
            )
        })
        .expect("a repeated sign-branch cap is not a decode failure")
    };
    assert!(solve(&mut losses).is_empty());
    assert!(solve(&mut losses).is_empty());
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::CreoLossCode::SectionSignBranchesCapped.kind())
            .count(),
        1
    );
}

#[test]
fn sign_branch_cap_of_two_distinct_same_size_components_reports_both() {
    let equations = [
        SectionEquationFixture::point_value(1, SectionAxis::U, 0.0),
        SectionEquationFixture::point_value(101, SectionAxis::U, 0.0),
    ];
    let distances = (1..=13)
        .chain(101..=113)
        .map(|point| (point, point + 1, SectionAxis::U, 1.0))
        .collect::<Vec<_>>();
    let stored = BTreeMap::from([((1, SectionAxis::U), 0.0), ((101, SectionAxis::U), 0.0)]);
    let mut losses = Vec::new();
    let solved = crate::decode::with_service_context(|ctx| {
        super::solve_unsigned_dimension_coordinates(
            ctx,
            &equations,
            &stored,
            &distances,
            &mut losses,
        )
    })
    .expect("two capped components");
    assert!(solved.is_empty());
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code == crate::loss::CreoLossCode::SectionSignBranchesCapped.kind())
            .count(),
        2
    );
}
