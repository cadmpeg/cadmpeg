use super::*;
use crate::records::sheet_metal_settings::PRESENTATION_GUID;
use crate::test_support::indexed_header;
use crate::test_support::optional_reference;
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::sheet_metal_rule::ALLOWANCE_GUID;
use cadmpeg_core::serde_erase::json;

fn reference(out: &mut Vec<u8>, index: u32, guid: Option<&str>) {
    optional_reference(out, u64::from(index), guid);
}

const SELECTION_GUID: &str = "2CA5A1CD-C99B-4C9B-91AF-57989148E841";
const WRAPPER_GUID: &str = "2E3AC990-483D-4A55-8662-C064B976A957";

#[test]
fn inline_reference_type_must_agree_with_registered_target() {
    let mut bytes = Vec::new();
    reference(&mut bytes, 10, Some(SELECTION_GUID));
    let types = crate::design::decode::meta::StreamTypes::from_iter([(10, (SETTINGS_GUID, 1))]);
    assert!(local(&mut View::over_retained(&bytes), &types, None).is_none());
    assert!(local(
        &mut View::over_retained(&bytes),
        &crate::design::decode::meta::StreamTypes::default(),
        Some(SETTINGS_GUID)
    )
    .is_none());
}

#[test]
fn rule_values_read_the_record_and_its_allowance() {
    for version in [0, 1] {
        let mut bytes = Vec::new();
        Rule::new(version).write(&mut bytes);
        let types = crate::design::decode::meta::StreamTypes::from_iter([
            (60, (RULE_GUID, version)),
            (61, (ALLOWANCE_GUID, 0)),
        ]);
        let read = |bytes: &[u8], types: &StreamTypes<'_>| {
            rule_values(bytes, &IndexedRecordOffsets::build(bytes), types, 60)
        };
        let values = read(&bytes, &types).unwrap();
        assert_eq!(values.bend_radius.unwrap().value.get(), 0.5);
        assert_eq!(values.thickness.unwrap().value.get(), 0.125);
        assert_eq!(values.k_factor.unwrap().value.get(), 0.3);
        assert!(read(
            &bytes,
            &crate::design::decode::meta::StreamTypes::from_iter([(60, (SETTINGS_GUID, version))])
        )
        .is_none());
        if version == 0 {
            bytes[21..25].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(read(&bytes, &types).is_none());
        }
    }
}

#[test]
fn the_settings_scan_checks_the_versioned_prefix_and_the_owner_boundary() {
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
            let types = crate::design::decode::meta::StreamTypes::from_iter([
                (30, (SETTINGS_GUID, version)),
                (60, (RULE_GUID, 1)),
            ]);
            let records = IndexedRecordOffsets::build(&bytes);
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                Some(60)
            );
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 81, UNFOLD_GUID),
                None
            );
            bytes[11] = 1;
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                None
            );
        }
    }
}

#[test]
fn the_settings_scan_takes_the_one_rule_that_a_frame_names() {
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
            let types = crate::design::decode::meta::StreamTypes::from_iter([
                (30, (SETTINGS_GUID, 3)),
                (60, (RULE_GUID, 1)),
                (61, (RULE_GUID, 0)),
                (70, (WRAPPER_GUID, 0)),
                (80, (UNFOLD_GUID, 0)),
            ]);
            let records = IndexedRecordOffsets::build(&bytes);
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                (!ambiguous).then_some(60)
            );
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 81, UNFOLD_GUID),
                None
            );
            bytes[11] = 1;
            assert_eq!(
                scanned_settings_rule(&bytes, &records, &types, 30, 80, UNFOLD_GUID),
                None
            );
        }
    }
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
            &StreamTypes::default(),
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
