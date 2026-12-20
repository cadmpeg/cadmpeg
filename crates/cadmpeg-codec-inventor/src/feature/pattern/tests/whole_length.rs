// SPDX-License-Identifier: Apache-2.0

use super::*;

/// The fixture of `source` with the listed property slots replaced.
fn with_slots(source: &PmDcPatternFeature, changes: &[(usize, u32)]) -> PmDcPatternFeature {
    let mut payload = (**source).clone();
    for (slot, index) in changes {
        payload.property_slots[*slot] = reference(*index);
    }
    Located::new(
        payload,
        source.identity.type_id.clone(),
        source.identity.segment_token.clone(),
        source.identity.record_ordinal,
    )
}

/// A true Boolean property at ordinal 94, which slot index 95 names.
fn whole_length_control(properties: &mut Vec<PmDcFeatureProperty>) {
    properties.push(test_property(
        94,
        PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: true,
        },
    ));
}

#[test]
fn whole_length_direction_states_one_distance_from_first_to_last() {
    for (version, base) in [(19, 12), (25, 18), (29, 18)] {
        let source = with_slots(&pattern(version, false), &[(base + 6, 95)]);
        let feature = project_fixture(&source, |_, _, properties| whole_length_control(properties))
            .expect("whole-length direction");
        let Operation::Pattern {
            law:
                PatternLaw::Linear {
                    spacing,
                    count,
                    whole_length,
                    count_parameter,
                    ..
                },
            ..
        } = feature
        else {
            panic!("linear pattern")
        };
        assert!(whole_length);
        assert_eq!(count, 3);
        assert_eq!(spacing.get(), 6.0);
        assert!(count_parameter.is_none());
    }
}

#[test]
fn step_direction_states_one_distance_between_neighbours() {
    let feature = project_fixture(&pattern(25, false), |_, _, _| {}).expect("step direction");
    let Operation::Pattern {
        law:
            PatternLaw::Linear {
                spacing,
                whole_length,
                ..
            },
        ..
    } = feature
    else {
        panic!("linear pattern")
    };
    assert!(!whole_length);
    assert_eq!(spacing.get(), 6.0);
}

#[test]
fn a_whole_length_direction_needs_two_instances() {
    let source = with_slots(&pattern(19, true), &[(12 + 6, 95)]);
    let reached = project_fixture(&source, |_, _, properties| {
        properties[3] = test_property(
            86,
            PmDcFeaturePropertyKind::RdxVariable {
                name: String::new(),
                name_value: 0,
                nominal_value: 1,
                model_value: 1,
            },
        );
        whole_length_control(properties);
    });
    assert!(reached.is_none());
}

#[test]
fn the_second_direction_carries_its_own_whole_length_state() {
    let source = with_slots(&pattern(25, true), &[(18 + 7, 95)]);
    let feature = project_fixture(&source, |_, _, properties| whole_length_control(properties))
        .expect("whole-length second direction");
    let Operation::Pattern {
        law:
            PatternLaw::Linear {
                whole_length,
                second,
                ..
            },
        ..
    } = feature
    else {
        panic!("linear pattern")
    };
    assert!(!whole_length);
    let second = second.expect("second direction");
    assert!(second.whole_length);
    assert_eq!(second.spacing.get(), 4.0);
    assert_eq!(second.count, 2);
}
