// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::identity::ReferenceRun;
use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::{indexed_header, push_reference_u64};
use cadmpeg_core::serde_erase::json;

const STREAM: &str = "f3d:test/Design1/BulkStream.dat";
const CONVERSION: u32 = 10;
const MADE: &str = "Steel (mm) (Convert)";

/// A selection record, with its paired header, and the recipe `recipe` that it
/// names.
fn select(bytes: &mut Vec<u8>, index: u32, version: u32, recipe: &[u8]) {
    indexed_header(bytes, *b"000", index);
    bytes.extend(vec![0; if version == 2 { 10 } else { 11 }]);
    bytes.push(0);
    push_reference_u64(bytes, u64::from(index + 3));
    indexed_header(bytes, *b"001", index);
    indexed_header(bytes, *b"000", index + 3);
    bytes.extend_from_slice(recipe);
}

/// The settings record of a later feature, whose slot 0 names `conversion`.
fn settings(conversion: u32, rule: u32) -> DesignSheetMetalSettings {
    json::from_value(cadmpeg_core::json!({
        "id": format!("{STREAM}:design-sheet-metal-settings#300"),
        "record_index": 150, "byte_offset": 300, "paired_byte_offset": 400, "mask": 0,
        "inputs": {"version": "v2", "slots": [conversion, null, null, null, null, null, null]},
        "rule_record_index": rule, "presentation_record_index": 161,
        "owner_record_index": 170, "context_record_index": 162,
    }))
    .expect("settings record")
}

fn made(index: u32, name: &'static str) -> Rule {
    Rule {
        index,
        allowance_index: index + 1,
        name: Some(name),
        ..Rule::new(1)
    }
}

/// The operation of a conversion whose face groups and point pick select by
/// `recipes`, in a design with `conversions` conversions and `rules`.
fn converted(
    recipes: [&[u8]; 3],
    selection_version: u32,
    conversions: &[u32],
    rules: &[Rule],
    settings: &[DesignSheetMetalSettings],
) -> DesignConvertOperation {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:scope#{CONVERSION}"),
        DesignFeatureKind::ConvertToSheetMetal,
        CONVERSION,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members = ReferenceRun::unlocated(vec![100, 101, 110, 111, 120, 121]);
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .expect("the reference table of a conversion");
    let mut bytes = Vec::new();
    for (index, recipe) in [101, 111, 121].into_iter().zip(recipes) {
        select(&mut bytes, index, selection_version, recipe);
    }
    let mut types =
        crate::design::decode::meta::StreamTypes::from_iter([(120, (POINT_DATA_TYPE_GUID, 3))]);
    for index in [101, 111, 121] {
        types.insert(index, (SELECTION_TYPE, selection_version));
    }
    for conversion in conversions {
        types.insert(u64::from(*conversion), (CONVERT_GUID, 0));
    }
    for rule in rules {
        rule.write(&mut bytes);
        types.insert(u64::from(rule.index), (RULE_GUID, rule.version));
    }
    indexed_header(&mut bytes, *b"000", 999);
    let sources = ParameterScopeSources {
        sheet_metal_settings: settings,
        ..ParameterScopeSources::default()
    };
    let records = IndexedRecordOffsets::build(&bytes);
    let mut scopes = [scope];
    bind(&bytes, &records, &types, &sources, &mut scopes);
    scopes[0].convert_operation().expect("conversion").clone()
}

#[test]
fn the_point_pick_repeats_the_recipe_of_the_first_face() {
    let repeats = |recipes, version| {
        converted(recipes, version, &[CONVERSION], &[], &[]).point_pick_repeats_first_face
    };
    for version in [2, 3] {
        assert!(repeats([b"top", b"base", b"top"], version));
        assert!(!repeats([b"top", b"base", b"base"], version));
        assert!(!repeats([b"top", b"base", b"side"], version));
        assert!(!repeats([b"top", b"top", b"top"], version));
        assert!(!repeats([b"", b"base", b""], version));
    }
    assert!(!repeats([b"top", b"base", b"top"], 4));
}

#[test]
fn the_one_rule_that_a_conversion_made_is_the_rule_of_the_one_conversion() {
    let rule = |conversions: &[u32], rules: &[Rule], settings: &[DesignSheetMetalSettings]| {
        converted([b"top", b"base", b"top"], 3, conversions, rules, settings)
            .rule
            .map(|rule| rule.record_index)
    };
    let [own, other] = [made(60, MADE), made(70, "Steel (mm)")];
    let one = [CONVERSION];
    assert_eq!(rule(&one, &[own, other], &[]), Some(60));
    assert_eq!(rule(&one, &[own, other], &[settings(10, 60)]), Some(60));
    assert_eq!(rule(&one, &[own, other], &[settings(11, 70)]), Some(60));
    assert_eq!(rule(&one, &[own, other], &[settings(10, 70)]), None);
    assert_eq!(rule(&one, &[own, made(70, MADE)], &[]), None);
    assert_eq!(rule(&one, &[other], &[]), None);
    assert_eq!(rule(&[CONVERSION, 11], &[own], &[]), None);
    let unnamed = Rule {
        name: None,
        ..other
    };
    let unread = Rule {
        version: 2,
        ..other
    };
    assert_eq!(rule(&one, &[own, unnamed], &[]), None);
    assert_eq!(rule(&one, &[own, unread], &[]), None);
}

#[test]
fn the_rule_of_a_conversion_carries_its_values() {
    for version in [0, 1] {
        let own = Rule {
            version,
            ..made(60, MADE)
        };
        let rule = converted([b"top", b"base", b"top"], 3, &[CONVERSION], &[own], &[])
            .rule
            .expect("rule");
        assert_eq!(rule.thickness.expect("thickness").value.get(), 0.125);
        assert_eq!(rule.bend_radius.expect("bend radius").value.get(), 0.5);
        assert_eq!(rule.k_factor.is_some(), version == 0);
        assert_eq!(rule.values_assumed, version == 0);
    }
}
