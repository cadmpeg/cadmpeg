use super::{read, RuleValues, ALLOWANCE_GUID};
use crate::metastream::IndexedRecordOffsets;
use crate::records::sheet_metal_settings::SETTINGS_GUID;
use crate::test_support::lp_utf16;
use crate::test_support::sheet_metal_rule::Rule;
use cadmpeg_core::decode::View;
use std::collections::HashMap;

fn values(rule: Rule, allowance_version: u32) -> Option<RuleValues> {
    let mut bytes = Vec::new();
    rule.write(&mut bytes);
    let records = IndexedRecordOffsets::build(&bytes);
    let frame = |index: u32| {
        let start = *records.offsets(index).first()?;
        View::over_retained(&bytes).child(start, bytes.len())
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
fn a_rule_that_closes_states_its_name() {
    for version in [0, 1] {
        let named = Rule {
            name: Some("Steel (Convert)"),
            ..Rule::new(version)
        };
        let values = values(named, 0).unwrap();
        assert_eq!(values.name.as_deref(), Some("Steel (Convert)"));
        assert_eq!(values.k_factor.unwrap().value.get(), 0.3);
    }
    assert!(values(Rule::new(1), 0).unwrap().name.is_none());
}

#[test]
fn a_rule_can_state_a_sharp_bend_and_a_zero_k_factor() {
    for version in [0, 1] {
        let zero = Rule {
            bend_radius: 0.0,
            k_factor: 0.0,
            ..Rule::new(version)
        };
        let zero = values(zero, 0).unwrap();
        assert_eq!(zero.bend_radius.unwrap().value.get(), 0.0);
        assert_eq!(zero.k_factor.unwrap().value.get(), 0.0);
        let unread = Rule {
            bend_radius: -0.5,
            thickness: 0.0,
            ..Rule::new(version)
        };
        let unread = values(unread, 0).unwrap();
        assert!(unread.bend_radius.is_none());
        assert!(unread.thickness.is_none());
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
fn the_gap_of_a_rule_is_not_its_thickness() {
    for version in [0, 1] {
        let wide = Rule {
            gap: 0.9,
            ..Rule::new(version)
        };
        let values = values(wide, 0).unwrap();
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
        assert_eq!(values.k_factor.unwrap().value.get(), 0.3);
    }
}

#[test]
fn the_reference_run_of_a_version_zero_rule_names_settings_records() {
    let mut bytes = vec![0; 11];
    bytes.extend(Rule::new(0).body());
    let read = |guid| {
        let types = HashMap::from([(30, (guid, 2))]);
        read(View::over_retained(&bytes), 0, &types, |_| None)
    };
    assert!(read(SETTINGS_GUID).is_some());
    assert!(read(ALLOWANCE_GUID).is_none());
}

#[test]
fn a_version_zero_rule_keeps_its_values_behind_another_identifier() {
    let mut bytes = vec![0; 11];
    bytes.extend(Rule::new(0).body());
    let types = HashMap::new();
    let read = |bytes: &[u8]| {
        let values = read(View::over_retained(bytes), 0, &types, |_| None).unwrap();
        (values.k_factor.unwrap().value.get(), values.assumed)
    };
    assert_eq!(read(&bytes), (0.3, true));
    let uuid = [b'0', 0].repeat(8);
    let at = bytes.windows(uuid.len()).position(|part| part == uuid);
    bytes[at.expect("the UUID")] = b'z';
    assert_eq!(read(&bytes), (0.3, true));
}

#[test]
fn a_rule_with_a_long_expression_keeps_its_values() {
    let expression = |text: &str| {
        let mut bytes = Vec::new();
        lp_utf16(&mut bytes, text);
        bytes
    };
    let short = expression("Thickness * 0.5");
    let long = expression(&format!("Thickness * 0.5{}", " + 0 mm".repeat(40)));
    for version in [0, 1] {
        let mut bytes = vec![0; 11];
        bytes.extend(Rule::new(version).body());
        let at = bytes.windows(short.len()).position(|part| part == short);
        let at = at.expect("the third entry");
        bytes.splice(at..at + short.len(), long.iter().copied());
        let types = HashMap::new();
        let values = read(View::over_retained(&bytes), version, &types, |_| None).unwrap();
        assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
    }
}

#[test]
fn a_truncated_rule_or_another_version_is_refused() {
    let types = HashMap::new();
    for version in [0, 1] {
        let mut bytes = vec![0; 11];
        bytes.extend(Rule::new(version).body());
        let read = |bytes| read(View::over_retained(bytes), version, &types, |_| None);
        assert!(read(&bytes[..]).is_some());
        assert!(read(&bytes[..bytes.len() - 1]).is_none());
        // Inside the entries.
        assert!(read(&bytes[..120]).is_none());
    }
    assert!(values(Rule::new(2), 0).is_none());
}
