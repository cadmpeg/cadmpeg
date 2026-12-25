// SPDX-License-Identifier: Apache-2.0

use super::*;

/// A whole-length direction states the distance from its first instance to its
/// last, and a bound count states its parameter.
#[test]
fn a_whole_length_direction_states_one_span_and_bound_counts() {
    let bound =
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#synthetic-count")
            .expect("parameter");
    let second_bound =
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#second-count")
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
                count_parameter: Some(second_bound.clone()),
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
            count: Some(Dimension::Parameter(bound)),
            span: Some(Dimension::Literal(length(12.0)))
        }
    );
    assert!(value.native_options.is_empty());
    assert_eq!(
        second.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Parameter(second_bound)),
            pitch: Some(Dimension::Literal(length(9.0)))
        }
    );
}

/// The count parameters of both directions of a typed linear pattern are the
/// parameters that the design layer states as integers.
#[test]
fn both_directions_of_a_linear_pattern_name_their_count_parameters() {
    let id = |key: &str| {
        cadmpeg_ir::design::ids::ParameterId::mint(format!("inventor:design:parameter#{key}"))
            .expect("parameter")
    };
    let mut fixture = crate::feature::pattern::tests::projected_pattern(23, true, 0);
    let operation::Operation::Pattern {
        law:
            operation::PatternLaw::Linear {
                count_parameter,
                second: Some(second),
                ..
            },
        ..
    } = &mut fixture.operation
    else {
        panic!("linear pattern")
    };
    *count_parameter = Some(id("first"));
    second.count_parameter = Some(id("second"));
    let ir = part(&fixture.operation);
    let operations = BTreeMap::from([(ir.node.record.clone(), fixture.operation.clone())]);
    let nodes = Nodes {
        nodes: std::slice::from_ref(&ir.node),
        operations: &operations,
    };
    assert_eq!(
        crate::design_v11::parameters::count_parameters(nodes),
        std::collections::BTreeSet::from([&id("first"), &id("second")])
    );
}

/// A circular record states the angle of the whole run or the angle of one
/// step, also at a full turn, and the angle and the count keep their parameters.
#[test]
fn a_circular_run_states_and_binds_its_angle_and_count() {
    use cadmpeg_ir::scalar::Angle;

    let parameter =
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#synthetic-angle")
            .expect("parameter");
    let count =
        cadmpeg_ir::design::ids::ParameterId::mint("inventor:design:parameter#synthetic-count")
            .expect("parameter");
    let spacing = |step: bool, bound: bool| {
        let mut operation = admit(&operation::Operation::Pattern {
            seeds: vec![operation::Seed::Feature(feature_id(
                "inventor:design:feature#seed",
            ))],
            law: operation::PatternLaw::Circular {
                origin: point(0.0, 0.0, 0.0),
                direction: direction(0.0, 0.0, 1.0),
                angle: Angle::FULL_TURN,
                count: 6,
                count_parameter: bound.then(|| count.clone()),
                step,
                omitted: Vec::new(),
            },
        });
        if bound {
            bind_circular_angle(&mut operation, [6].into_iter(), &|slot| {
                (slot == 6).then(|| parameter.clone())
            });
        }
        let FeatureOperation::Pattern(value) = operation else {
            panic!("pattern");
        };
        let PatternLayout::Circular(layout) = value.layout else {
            panic!("circular");
        };
        layout.angular.spacing
    };
    for (bound, angle, count) in [
        (
            false,
            Dimension::Literal(Angle::FULL_TURN),
            Dimension::Literal(6),
        ),
        (
            true,
            Dimension::Parameter(parameter.clone()),
            Dimension::Parameter(count.clone()),
        ),
    ] {
        let count = Some(count);
        assert_eq!(
            spacing(false, bound),
            Spacing::Span {
                count: count.clone(),
                span: Some(angle.clone())
            }
        );
        assert_eq!(
            spacing(true, bound),
            Spacing::Pitch {
                count,
                pitch: Some(angle)
            }
        );
    }
}
