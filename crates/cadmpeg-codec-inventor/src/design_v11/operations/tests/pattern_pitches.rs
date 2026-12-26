// SPDX-License-Identifier: Apache-2.0

use super::*;

fn linear_pattern_record(second: bool) -> operation::Operation {
    operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Linear {
            direction: Some(direction(1.0, 0.0, 0.0)),
            spacing: positive(6.0),
            count: 3,
            count_parameter: None,
            symmetric: false,
            second: second.then(|| operation::LinearAxis {
                direction: direction(0.0, 1.0, 0.0),
                spacing: positive(4.0),
                count: 2,
                count_parameter: None,
                symmetric: false,
                whole_length: false,
            }),
            omitted: Vec::new(),
            whole_length: false,
        },
    }
}

#[test]
fn rectangular_pattern_pitches_bind_their_spacing_parameters() {
    use crate::design::ParameterValue;
    for (version, base) in [(19, 12), (20, 12), (23, 18)] {
        for second in [false, true] {
            let record = crate::test_support::rectangular_pattern::pattern(
                version,
                if second { 6 } else { 3 },
                &[(base + 2, 71), (base + 3, 72)],
            );
            let (first, first_value) =
                crate::feature::fillet::tests::parameter(70, ParameterValue::Length(length(6.0)));
            let (next, next_value) =
                crate::feature::fillet::tests::parameter(71, ParameterValue::Length(length(4.0)));
            let recorded = linear_pattern_record(second);
            let mut ir = part(&recorded);
            ir.node.record = record.id();
            let read = [first_value.clone(), next_value.clone()];
            let operations = BTreeMap::from([(record.id(), recorded)]);
            let reads = crate::design_v11::Reads {
                parameters: &read,
                ..crate::design_v11::Reads::EMPTY
            };
            let losses = project_patterns_over(
                &mut ir,
                &[],
                std::slice::from_ref(&record),
                &[],
                &[first, next],
                &operations,
                reads,
            );
            assert!(losses.is_empty());
            let FeatureOperation::Pattern(value) = &ir.design.features[0].definition.operation
            else {
                panic!("pattern")
            };
            let PatternLayout::Linear(LinearLayout {
                first: first_run,
                second: second_run,
                ..
            }) = &value.layout
            else {
                panic!("linear")
            };
            assert_eq!(
                first_run.run.spacing,
                Spacing::Pitch {
                    count: Some(Dimension::Literal(3)),
                    pitch: Some(Dimension::Parameter(first_value.id.clone()))
                }
            );
            assert_eq!(second_run.is_some(), second);
            if let Some(second_run) = second_run {
                assert_eq!(
                    second_run.run.spacing,
                    Spacing::Pitch {
                        count: Some(Dimension::Literal(2)),
                        pitch: Some(Dimension::Parameter(next_value.id.clone()))
                    }
                );
            }
        }
    }
}

#[test]
fn rectangular_pattern_pitches_stay_literal_without_a_unique_parameter() {
    use crate::design::ParameterValue;
    let record = crate::test_support::rectangular_pattern::pattern(19, 3, &[(14, 71)]);
    let (first, first_value) =
        crate::feature::fillet::tests::parameter(70, ParameterValue::Length(length(6.0)));
    let recorded = linear_pattern_record(false);
    let mut ir = part(&recorded);
    ir.node.record = record.id();
    let read = [first_value];
    let operations = BTreeMap::from([(record.id(), recorded)]);
    let reads = crate::design_v11::Reads {
        parameters: &read,
        ..crate::design_v11::Reads::EMPTY
    };
    project_patterns_over(
        &mut ir,
        &[],
        std::slice::from_ref(&record),
        &[],
        &[first.clone(), first],
        &operations,
        reads,
    );
    let FeatureOperation::Pattern(value) = &ir.design.features[0].definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Linear(LinearLayout { first: run, .. }) = &value.layout else {
        panic!("linear")
    };
    assert_eq!(
        run.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            pitch: Some(Dimension::Literal(length(6.0)))
        }
    );
}
