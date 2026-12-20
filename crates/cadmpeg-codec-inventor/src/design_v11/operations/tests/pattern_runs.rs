// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A whole-length direction states the distance from its first instance to its
/// last, and a bound count keeps its parameter next to the literal count.
#[test]
fn a_whole_length_direction_states_one_span_and_a_bound_count() {
    let bound =
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#synthetic-count")
            .expect("parameter");
    let FeatureOperation::Pattern(value) = admit(&operation::Operation::Pattern {
        seeds: vec![operation::Seed::Feature(feature_id(
            "inventor:design:feature#seed",
        ))],
        law: operation::PatternLaw::Linear {
            direction: Some(direction(1.0, 0.0, 0.0)),
            spacing: positive(12.0),
            count: 4,
            count_parameter: Some(bound.clone()),
            symmetric: false,
            second: Some(operation::LinearAxis {
                direction: direction(0.0, 1.0, 0.0),
                spacing: positive(9.0),
                count: 3,
                count_parameter: None,
                symmetric: false,
                whole_length: false,
            }),
            omitted: Vec::new(),
            whole_length: true,
        },
    }) else {
        panic!("pattern");
    };
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        ..
    }) = &value.layout
    else {
        panic!("linear");
    };
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(4)),
            span: Some(Dimension::Literal(length(12.0)))
        }
    );
    assert_eq!(
        value
            .native_options
            .get(&cadmpeg_ir::codec_name!("inventor:count-parameter")),
        Some(&cadmpeg_ir::design::options::NativeOption::Text(
            Dimension::Literal(
                cadmpeg_core::text::NonBlankString::new(bound.as_str()).expect("parameter id")
            )
        ))
    );
    assert_eq!(
        second.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            pitch: Some(Dimension::Literal(length(9.0)))
        }
    );
}
