use super::{read, RuleValues, ALLOWANCE_GUID};
use crate::metastream::IndexedRecordOffsets;
use crate::test_support::sheet_metal_rule::Rule;
use cadmpeg_core::decode::View;
use std::collections::HashMap;

fn values(rule: Rule, allowance_version: u32) -> Option<RuleValues> {
    let mut bytes = Vec::new();
    rule.write(&mut bytes);
    let records = IndexedRecordOffsets::build(&bytes);
    let frame = |index: u32| {
        let (start, end) = records.frames(index).next()?;
        View::over_retained(&bytes).child(start, end)
    };
    let types = HashMap::from([(61, (ALLOWANCE_GUID, allowance_version))]);
    read(frame(60).unwrap(), rule.version, &types, frame)
}

#[test]
fn a_rule_states_its_second_entry_as_radius_and_its_k_factor() {
    for version in [0, 1] {
        let values = values(Rule::new(version), 0).unwrap();
        assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
        assert_eq!(values.k_factor.unwrap().value.get(), 0.3);
        assert_eq!(values.assumed, version == 0);
    }
}

#[test]
fn a_rule_without_a_finite_k_factor_keeps_its_lengths() {
    for version in [0, 1] {
        let values = values(
            Rule {
                k_factor: f64::INFINITY,
                ..Rule::new(version)
            },
            0,
        )
        .unwrap();
        assert!(values.k_factor.is_none());
        assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
    }
}

#[test]
fn the_k_factor_of_a_version_one_rule_needs_its_allowance_record() {
    assert!(values(Rule::new(1), 1).unwrap().k_factor.is_none());
    let elsewhere = Rule {
        allowance_index: 63,
        ..Rule::new(1)
    };
    assert!(values(elsewhere, 0).unwrap().k_factor.is_none());
}

#[test]
fn a_rule_with_two_trailers_or_another_version_is_refused() {
    for version in [0, 1] {
        let doubled = Rule {
            trailers: 2,
            ..Rule::new(version)
        };
        assert!(values(doubled, 0).is_none());
    }
    assert!(values(Rule::new(2), 0).is_none());
}
