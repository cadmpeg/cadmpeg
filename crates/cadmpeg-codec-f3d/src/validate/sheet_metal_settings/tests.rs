// SPDX-License-Identifier: Apache-2.0

use crate::records::sheet_metal_settings::{BEND_RADIUS_GUID, CONVERT_GUID};
use cadmpeg_core::serde_erase::json;

fn native() -> crate::native::F3dNative {
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    let types = [
        (super::SETTINGS_GUID, 2, vec![50]),
        (super::RULE_GUID, 0, vec![51]),
        (super::PRESENTATION_GUID, 0, vec![52]),
        (BEND_RADIUS_GUID, 0, vec![53]),
        (CONVERT_GUID, 0, vec![54]),
    ];
    crate::native::F3dNative {
        design_types: types.into_iter().enumerate().map(|(offset, (guid, version, entities))| {
            SegmentType::try_new(format!("f3d:Design1/MetaStream.dat:design-type#{offset}"), SegmentTypeData {
                byte_offset: cadmpeg_core::decode::u64_from_index(offset), type_guid: guid.to_owned().try_into().unwrap(), type_guid_offset: 4,
                base_type_guid: BaseTypeGuid::Absent, version, version_offset: 44, module: "Fusion".into(),
                entities: crate::records::identity::ReferenceRun::unlocated(entities),
            }).unwrap()
        }).collect(),
        design_record_headers: [50, 51, 52, 53, 54].into_iter().map(|index| crate::records::decal::DesignRecordHeader {
            id: format!("f3d:Design1/BulkStream.dat:design-record-header#{index}"), record_index: index,
            class_tag: "256".to_owned().try_into().unwrap(), byte_offset: if index == 50 {20} else {1000 + u64::from(index)},
        }).collect(),
        design_sheet_metal_settings: vec![json::from_value(cadmpeg_core::json!({
            "id": "f3d:Design1/BulkStream.dat:design-sheet-metal-settings#20", "record_index": 50,
            "byte_offset": 20, "paired_byte_offset": 100, "mask": 4, "inputs": {"version": "v2", "slots": [null, 53, null, null, null, null, null]},
            "rule_record_index": 51, "presentation_record_index": 52, "owner_record_index": 53, "context_record_index": 54,
        })).unwrap()],
        ..Default::default()
    }
}

/// Each tail form accepts its own paired offset and reports the next one.
#[track_caller]
fn assert_v3_paired_offsets(
    slots: [Option<u64>; 9],
    cases: [(
        crate::records::sheet_metal_settings::V3RuleReferenceTail,
        u64,
    ); 2],
) {
    use crate::records::sheet_metal_settings::DesignSheetMetalSettingsInputs;
    for (tail, paired_offset) in cases {
        for offset_delta in [0, 1] {
            let mut native = native();
            native.design_types[0].set_version(3);
            native.design_sheet_metal_settings[0].mask = 0;
            native.design_sheet_metal_settings[0].inputs = DesignSheetMetalSettingsInputs::V3 {
                slots,
                rule_reference_tail: tail,
            };
            native.design_sheet_metal_settings[0].paired_byte_offset = paired_offset + offset_delta;
            crate::test_support::with_decode_context(|decode| {
                let ir = cadmpeg_ir::CadIr::empty();
                let ctx = crate::validate::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::validate(&ctx, &mut findings);
                assert_eq!(findings.len(), usize::from(offset_delta != 0));
            });
        }
    }
}

#[test]
fn settings_native_links_require_the_retained_v3_tail_width() {
    use crate::records::sheet_metal_settings::V3RuleReferenceTail;
    assert_v3_paired_offsets(
        [None; 9],
        [
            (V3RuleReferenceTail::ZeroPair, 90),
            (V3RuleReferenceTail::OneZeroPair, 91),
        ],
    );
}

/// A second row can also register the settings record, whose class tag selects
/// its row, and the rule and presentation records, for which one row of the
/// expected type is enough.
#[test]
fn settings_native_links_accept_a_second_registration() {
    let mut native = native();
    native.design_types[3].set_entities(crate::records::identity::ReferenceRun::unlocated(vec![
        50, 51, 52, 53,
    ]));
    crate::test_support::with_decode_context(|decode| {
        let ir = cadmpeg_ir::CadIr::empty();
        let token = cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec);
        let ctx = crate::validate::Ctx::new(&ir, &native, decode, token);
        let mut findings = Vec::new();
        super::validate(&ctx, &mut findings);
        assert_eq!(findings.len(), 0);
    });
}

#[test]
fn settings_native_links_size_each_inline_type_of_version_one() {
    use crate::records::sheet_metal_settings::DesignSheetMetalSettingsInputs;
    for (inline_types, paired_offset) in [(0, 89), (1, 129), (4, 249)] {
        for offset_delta in [0, 1] {
            let mut native = native();
            native.design_types[0].set_version(1);
            let settings = &mut native.design_sheet_metal_settings[0];
            settings.mask = 0;
            settings.inputs = DesignSheetMetalSettingsInputs::V1 {
                slots: [None; 6],
                inline_types,
            };
            settings.paired_byte_offset = paired_offset + offset_delta;
            crate::test_support::with_decode_context(|decode| {
                let ir = cadmpeg_ir::CadIr::empty();
                let ctx = crate::validate::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::validate(&ctx, &mut findings);
                assert_eq!(findings.len(), usize::from(offset_delta != 0));
            });
        }
    }
}

#[test]
fn settings_native_links_size_each_present_reference() {
    use crate::records::sheet_metal_settings::V3RuleReferenceTail;
    let mut slots = [None; 9];
    slots[0] = Some(54);
    assert_v3_paired_offsets(
        slots,
        [
            (V3RuleReferenceTail::ZeroPair, 100),
            (V3RuleReferenceTail::OneZeroPair, 101),
        ],
    );
}

#[test]
fn settings_native_links_reject_missing_references_wrong_types_and_duplicate_carriers() {
    for case in 0..9 {
        let mut native = native();
        match case {
            0 => {}
            1 => native.design_sheet_metal_settings[0].owner_record_index = 99,
            2 => native.design_sheet_metal_settings[0].rule_record_index = 52,
            3 => {
                native.design_sheet_metal_settings[0].inputs =
                    crate::records::sheet_metal_settings::DesignSheetMetalSettingsInputs::V3 {
                        slots: [None; 9],
                        rule_reference_tail:
                            crate::records::sheet_metal_settings::V3RuleReferenceTail::OneZeroPair,
                    };
            }
            4 => native
                .design_sheet_metal_settings
                .push(native.design_sheet_metal_settings[0].clone()),
            5 => native.design_record_headers[0].byte_offset = 21,
            6 => native.design_sheet_metal_settings[0].paired_byte_offset = 21,
            7 => native.design_record_headers[0].class_tag = "257".to_owned().try_into().unwrap(),
            8 => native.design_types.reverse(),
            _ => panic!("unexpected branch"),
        }
        crate::test_support::with_decode_context(|decode| {
            let ir = cadmpeg_ir::CadIr::empty();
            let ctx = crate::validate::Ctx::new(
                &ir,
                &native,
                decode,
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
            );
            let mut findings = Vec::new();
            super::validate(&ctx, &mut findings);
            assert_eq!(
                findings.len(),
                usize::from(case != 0 && case != 8),
                "case {case}"
            );
        });
    }
}

#[test]
fn settings_native_links_couple_the_slot_roles_to_their_assumption() {
    use crate::records::sheet_metal_settings::DesignSheetMetalSettingsInputs;
    let slot = |at: usize, record: u64| {
        let mut slots = [None; 7];
        slots[at] = Some(record);
        slots
    };
    for (mask, slots, holds) in [
        (4, slot(1, 53), true),
        (0, slot(0, 54), true),
        (0, [None; 7], true),
        (4, slot(1, 54), false),
        (0, slot(1, 53), false),
        (4, [None; 7], false),
        (4, slot(0, 54), false),
        (0, slot(0, 53), false),
        (0, slot(3, 53), false),
        (0x700, [None; 7], false),
    ] {
        for assumed in [false, true] {
            let mut native = native();
            let settings = &mut native.design_sheet_metal_settings[0];
            settings.mask = mask;
            settings.inputs = DesignSheetMetalSettingsInputs::V2 { slots };
            settings.slot_roles_assumed = assumed;
            settings.paired_byte_offset = if slots == [None; 7] { 90 } else { 100 };
            crate::test_support::with_decode_context(|decode| {
                let ir = cadmpeg_ir::CadIr::empty();
                let ctx = crate::validate::Ctx::new(
                    &ir,
                    &native,
                    decode,
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                );
                let mut findings = Vec::new();
                super::validate(&ctx, &mut findings);
                assert_eq!(
                    findings.len(),
                    usize::from(assumed == holds),
                    "{mask} {slots:?} {assumed}"
                );
            });
        }
    }
}
