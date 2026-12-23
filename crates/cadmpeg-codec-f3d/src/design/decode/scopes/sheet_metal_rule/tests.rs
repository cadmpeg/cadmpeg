use super::*;
use crate::test_support::indexed_header;
use crate::test_support::sheet_metal_rule::{Rule, ALLOWANCE_GUID};
use cadmpeg_core::serde_erase::json;

fn reference(out: &mut Vec<u8>, index: u32, guid: Option<&str>) {
    out.push(1);
    out.extend(u64::from(index).to_le_bytes());
    if let Some(guid) = guid {
        out.extend(36_u32.to_le_bytes());
        out.extend(guid.as_bytes());
    }
    out.extend([0, 0]);
}

const SELECTION_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const WRAPPER_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

#[test]
fn inline_reference_type_must_agree_with_registered_target() {
    let mut bytes = Vec::new();
    reference(&mut bytes, 10, Some(SELECTION_GUID));
    let types = HashMap::from([(10, (SETTINGS_GUID, 1))]);
    assert!(local(&mut View::over_retained(&bytes), &types, None).is_none());
    assert!(local(
        &mut View::over_retained(&bytes),
        &HashMap::new(),
        Some(SETTINGS_GUID)
    )
    .is_none());
}

#[test]
fn rule_values_read_the_record_and_its_allowance() {
    for version in [0, 1] {
        let mut bytes = Vec::new();
        Rule::new(version).write(&mut bytes);
        let types = HashMap::from([(60, (RULE_GUID, version)), (61, (ALLOWANCE_GUID, 0))]);
        let read = |bytes: &[u8], types: &Types<'_>| {
            rule_values(bytes, &IndexedRecordOffsets::build(bytes), types, 60)
        };
        let values = read(&bytes, &types).unwrap();
        assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
        assert_eq!(values.k_factor.unwrap().value.get(), 0.3);
        assert!(read(&bytes, &HashMap::from([(60, (SETTINGS_GUID, version))])).is_none());
        if version == 0 {
            bytes[21..25].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(read(&bytes, &types).is_none());
        }
    }
}

#[test]
fn settings_rule_checks_versioned_optional_slots_and_owner_boundary() {
    for (version, slots) in [(1, 6), (2, 7), (3, 9)] {
        for typed_references in [false, true] {
            let mut bytes = Vec::new();
            indexed_header(&mut bytes, *b"000", 30);
            bytes.extend([0; 10]);
            bytes.extend(0_u32.to_le_bytes());
            bytes.extend(std::iter::repeat_n(0, slots));
            reference(&mut bytes, 60, typed_references.then_some(RULE_GUID));
            bytes.extend(if version == 3 { vec![0; 2] } else { vec![0; 4] });
            reference(
                &mut bytes,
                31,
                typed_references.then_some(PRESENTATION_GUID),
            );
            bytes.push(0);
            reference(&mut bytes, 80, typed_references.then_some(UNFOLD_GUID));
            indexed_header(&mut bytes, *b"001", 30);
            let types = HashMap::from([(30, (SETTINGS_GUID, version))]);
            let records = IndexedRecordOffsets::build(&bytes);
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                Some((60, false))
            );
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 81, UNFOLD_GUID),
                None
            );
            bytes[11] = 1;
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                None
            );
        }
    }
}

#[test]
fn settings_rule_assumes_a_version_three_frame_that_differs_from_the_stored_order() {
    for typed_references in [false, true] {
        for (mask_first, ambiguous, tail) in [
            (false, false, [1, 0, 0]),
            (false, true, [1, 0, 0]),
            (true, false, [1, 0, 0]),
            (true, true, [1, 0, 0]),
            (false, false, [1, 1, 0]),
        ] {
            let mut bytes = Vec::new();
            indexed_header(&mut bytes, *b"000", 30);
            bytes.extend([0; 10]);
            if mask_first {
                bytes.extend(4_u32.to_le_bytes());
            }
            bytes.push(0);
            reference(&mut bytes, 70, typed_references.then_some(WRAPPER_GUID));
            bytes.extend([0; 7]);
            if !mask_first {
                bytes.extend(4_u32.to_le_bytes());
            }
            reference(&mut bytes, 60, typed_references.then_some(RULE_GUID));
            if ambiguous {
                reference(&mut bytes, 61, typed_references.then_some(RULE_GUID));
            }
            bytes.extend(tail);
            reference(
                &mut bytes,
                31,
                typed_references.then_some(PRESENTATION_GUID),
            );
            bytes.push(0);
            reference(&mut bytes, 80, typed_references.then_some(UNFOLD_GUID));
            indexed_header(&mut bytes, *b"001", 30);
            let types = HashMap::from([
                (30, (SETTINGS_GUID, 3)),
                (60, (RULE_GUID, 1)),
                (61, (RULE_GUID, 0)),
                (70, (WRAPPER_GUID, 0)),
                (80, (UNFOLD_GUID, 0)),
            ]);
            let records = IndexedRecordOffsets::build(&bytes);
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                (!ambiguous).then_some((60, mask_first || tail != [1, 0, 0]))
            );
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 81, UNFOLD_GUID),
                None
            );
            bytes[11] = 1;
            assert_eq!(
                settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                None
            );
        }
    }
}

#[test]
fn a_mask_first_frame_of_version_three_names_a_rule_of_any_version() {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"000", 30);
    bytes.extend([0; 10]);
    bytes.extend(4_u32.to_le_bytes());
    bytes.extend([0; 9]);
    reference(&mut bytes, 60, None);
    bytes.extend([0; 2]);
    reference(&mut bytes, 31, None);
    bytes.push(0);
    reference(&mut bytes, 80, None);
    indexed_header(&mut bytes, *b"001", 30);
    let types = HashMap::from([(30, (SETTINGS_GUID, 3)), (60, (RULE_GUID, 2))]);
    let records = IndexedRecordOffsets::build(&bytes);
    assert_eq!(
        settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
        Some((60, true))
    );
}

#[test]
fn linked_settings_rule_takes_the_decoded_record_for_the_owning_scope() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::sheet_metal_settings::DesignSheetMetalSettings;
    let settings = |stream: &str, owner: u64| -> DesignSheetMetalSettings {
        json::from_value(cadmpeg_core::json!({
            "id": format!("f3d:{stream}/BulkStream.dat:design-sheet-metal-settings#20"),
            "record_index": 30, "byte_offset": 20, "paired_byte_offset": 100,
            "mask": 0,
            "inputs": {
                "version": "v3",
                "slots": [55, null, null, null, null, null, null, null, null],
                "rule_reference_tail": "0000",
            },
            "rule_record_index": 60, "presentation_record_index": 31,
            "owner_record_index": owner, "context_record_index": 32,
        }))
        .unwrap()
    };
    let scope = DesignParameterScope::empty(
        "f3d:Design1/BulkStream.dat:scope#80",
        DesignFeatureKind::Unfold,
        80,
    );
    let link = |decoded: &[DesignSheetMetalSettings]| {
        let sources = ParameterScopeSources {
            sheet_metal_settings: decoded,
            ..Default::default()
        };
        linked_settings_rule(
            &[],
            &IndexedRecordOffsets::build(&[]),
            &Types::new(),
            30,
            &scope,
            UNFOLD_GUID,
            &sources,
        )
    };
    assert_eq!(link(&[settings("Design1", 80)]), Some((60, false)));
    assert_eq!(link(&[settings("Design1", 81)]), None);
    assert_eq!(link(&[settings("Other", 80)]), None);
    assert_eq!(
        link(&[settings("Design1", 80), settings("Design1", 80)]),
        None
    );
    assert_eq!(link(&[]), None);
}
