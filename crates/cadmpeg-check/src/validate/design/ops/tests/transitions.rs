// SPDX-License-Identifier: Apache-2.0
//! The members of a fillet's transitions.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::test_support::design::{id, parameter};

use super::super::super::fixture::design_findings;
use super::{assert_finding, assert_no_finding, assert_warning, edge_set, fillet, positive, with};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::dressup::{FilletSize, Transition, TransitionKind};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};

const LARGEST: &str = "design.bounded-value";
const LARGEST_WARNING: &str = "design.cached-values-parameters-dimensions-bind";

fn swept(radii: Vec<Dimension<PositiveLength>>) -> CadIr {
    let between = (0..u32::try_from(radii.len()).unwrap()).collect();
    let sets = radii
        .into_iter()
        .map(|radius| edge_set(Some(FilletSize::Radius(radius))))
        .collect();
    let transition = Transition {
        between,
        at: None,
        kind: Some(TransitionKind::SweptAround {
            radius: None,
            against: None,
        }),
        native_options: BTreeMap::new(),
    };
    with(fillet(sets, vec![transition]))
}

fn literal(radius: f64) -> Dimension<PositiveLength> {
    Dimension::Literal(positive(radius))
}

#[test]
fn a_swept_around_of_three_members_has_one_largest_piece() {
    let swept = |radii: [f64; 3]| {
        let sets = radii
            .iter()
            .map(|radius| {
                edge_set(Some(FilletSize::Radius(Dimension::Literal(positive(
                    *radius,
                )))))
            })
            .collect();
        let transition = Transition {
            between: BTreeSet::from([0, 1, 2]),
            at: None,
            kind: Some(TransitionKind::SweptAround {
                radius: None,
                against: None,
            }),
            native_options: BTreeMap::new(),
        };
        with(fillet(sets, vec![transition]))
    };
    let message = "design.bounded-value";
    assert_no_finding(&swept([1.0, 3.0, 2.0]), message);
    assert_finding(&swept([3.0, 1.0, 3.0]), message);
}

#[test]
fn a_swept_around_through_parameters_with_no_largest_piece_is_a_warning() {
    let radius = || Dimension::Parameter(id("parameter", "radius"));
    let mut ir = swept(vec![radius(), literal(1.0), radius()]);
    let mut cached = parameter("radius", ValueKind::Quantity(Quantity::LENGTH));
    cached.value = Some(ParameterValue::Number(FiniteReal::new(3.0).unwrap()));
    ir.design.parameters.push(cached);
    assert_warning(&ir, LARGEST_WARNING);
    assert!(design_findings(&ir)
        .iter()
        .all(|finding| finding.severity != Severity::Error || finding.rule.as_str() != LARGEST));
}

#[test]
fn a_swept_around_of_two_members_has_no_largest_piece_to_judge() {
    assert_no_finding(&swept(vec![literal(3.0), literal(3.0)]), LARGEST);
}
