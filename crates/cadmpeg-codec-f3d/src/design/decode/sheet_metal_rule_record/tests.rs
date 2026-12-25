use super::{read, RuleValues, ALLOWANCE_GUID};
use crate::metastream::IndexedRecordOffsets;
use crate::records::sheet_metal_settings::{DesignRuleReliefs, SETTINGS_GUID};
use crate::test_support::lp_utf16;
use crate::test_support::sheet_metal_rule::Rule;
use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::FiniteReal;

fn values(rule: Rule, allowance_version: u32) -> Option<RuleValues> {
    let mut bytes = Vec::new();
    rule.write(&mut bytes);
    let records = IndexedRecordOffsets::build(&bytes);
    let frame = |index: u32| {
        let start = *records.offsets(index).first()?;
        let end = records.next_offset(start + 1).unwrap_or(bytes.len());
        View::over_retained(&bytes).child(start, end)
    };
    let types = crate::design::decode::meta::StreamTypes::from_iter([(
        61,
        (ALLOWANCE_GUID, allowance_version),
    )]);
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

/// A rule whose gap, relief and corner values differ.
fn relieved(version: u32) -> Rule {
    Rule {
        three_bend_radius: Some(0.11),
        relief_width: 0.13,
        relief_words: [1, 2, 6, 3],
        ..Rule::new(version)
    }
}

fn assert_relieved(reliefs: Option<DesignRuleReliefs>) {
    let reliefs = reliefs.expect("the relief values");
    let words = [
        reliefs.three_bend_shape,
        reliefs.shape,
        reliefs.two_bend_placement,
        reliefs.two_bend_shape,
    ];
    assert_eq!(words, [1, 2, 6, 3]);
    let lengths = [
        reliefs.three_bend_radius,
        reliefs.depth,
        reliefs.remnant,
        reliefs.width,
        reliefs.two_bend_size,
        reliefs.gap,
    ];
    assert_eq!(
        lengths.map(FiniteReal::get),
        [0.11, 0.0625, 0.25, 0.13, 0.5, 0.07]
    );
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

/// A version-1 rule body with the inline tail in place of its second name and
/// the values after it.
fn inline_tail_body() -> Vec<u8> {
    let entry = |bytes: &mut Vec<u8>, expression: &str, value: f64| {
        lp_utf16(bytes, expression);
        bytes.extend(value.to_le_bytes());
    };
    let reference = |bytes: &mut Vec<u8>, index: u64| {
        bytes.push(1);
        bytes.extend(index.to_le_bytes());
        bytes.extend([0, 0]);
    };
    let mut bytes = vec![0; 11];
    bytes.extend(relieved(1).body());
    let mut name = Vec::new();
    lp_utf16(&mut name, "Alloy");
    let at = bytes.windows(name.len()).position(|part| part == name);
    bytes.truncate(at.expect("the second name"));
    bytes.extend(0.3_f64.to_le_bytes());
    lp_utf16(&mut bytes, "Alloy");
    entry(&mut bytes, "0.7 mm", 0.07);
    entry(&mut bytes, "1.25 mm", 0.125);
    reference(&mut bytes, 62);
    lp_utf16(&mut bytes, "mm");
    bytes.push(1);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000001");
    lp_utf16(&mut bytes, "Alloy (mm)");
    bytes.extend(2_u32.to_le_bytes());
    reference(&mut bytes, 30);
    reference(&mut bytes, 31);
    bytes
}

#[test]
fn a_version_one_rule_with_an_inline_tail_states_its_radius_and_name() {
    let bytes = inline_tail_body();
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (30, (SETTINGS_GUID, 3)),
        (31, (SETTINGS_GUID, 3)),
    ]);
    let values = read(View::over_retained(&bytes), 1, &types, |_| None).unwrap();
    assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
    assert_eq!(values.thickness.unwrap().value.get(), 0.125);
    assert!(values.k_factor.is_none());
    assert_eq!(values.name.as_deref(), Some("Alloy (mm)"));
    assert!(!values.assumed);
    assert_relieved(values.reliefs);
    assert!(values.reliefs.unwrap().gap_assumed);
}
