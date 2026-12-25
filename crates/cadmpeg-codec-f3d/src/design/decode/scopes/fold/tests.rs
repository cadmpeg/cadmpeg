use super::*;
use crate::test_support::optional_reference;
use crate::test_support::sheet_metal_rule::Rule;
use crate::test_support::sheet_metal_rule::ALLOWANCE_GUID;
use crate::test_support::sheet_metal_rule::RULE_GUID;
use crate::test_support::{indexed_header, lp_utf16, with_decode_context};

#[test]
fn unfold_states_the_k_factor_of_its_rule() {
    let mut scope = DesignParameterScope::empty(
        "f3d:test/Design1/BulkStream.dat:scope#10",
        DesignFeatureKind::Unfold,
        10,
    );
    crate::design::test_support::name_scope_references(&mut scope, [20, 30, 40]);
    scope
        .try_edit(|draft| crate::design::test_support::lengthen_scope_frame(draft, 512))
        .expect("scope bounds");
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"000", 10);
    bytes.extend([0; 9]);
    bytes.extend([0, 1]);
    for index in [20, 30, 35, 40] {
        reference(&mut bytes, index, None);
    }
    bytes.resize(512, 0);
    indexed_header(&mut bytes, *b"001", 10);
    indexed_header(&mut bytes, *b"000", 30);
    bytes.extend([0; 10]);
    bytes.extend(0_u32.to_le_bytes());
    bytes.extend([0; 6]);
    reference(&mut bytes, 60, None);
    bytes.extend([0; 4]);
    reference(&mut bytes, 70, None);
    bytes.push(0);
    reference(&mut bytes, 10, None);
    indexed_header(&mut bytes, *b"001", 30);
    Rule::new(1).write(&mut bytes);
    let records = IndexedRecordOffsets::build(&bytes);
    let types = crate::design::decode::meta::StreamTypes::from_iter([
        (10, (UNFOLD_GUID, 0)),
        (30, (SETTINGS_GUID, 1)),
        (60, (RULE_GUID, 1)),
        (61, (ALLOWANCE_GUID, 0)),
    ]);
    let value = unfold(
        &bytes,
        &records,
        &scope,
        &types,
        &ParameterScopeSources::default(),
    )
    .expect("unfold operation");
    assert_eq!(value.rule_record_index, Some(60));
    assert_eq!(
        value
            .rule_k_factor
            .expect("K factor of the rule")
            .value
            .get(),
        0.3
    );
    assert!(!value.rule_values_assumed);
}

fn reference(out: &mut Vec<u8>, index: u32, guid: Option<&str>) {
    optional_reference(out, u64::from(index), guid);
}

#[test]
fn unfold_prefix_reads_both_reference_forms_and_extension_widths() {
    for typed_references in [false, true] {
        for expanded in [false, true] {
            for flag in [0, 1, 7] {
                let mut scope = DesignParameterScope::empty(
                    "f3d:test/Design1/BulkStream.dat:scope#10",
                    DesignFeatureKind::Unfold,
                    10,
                );
                crate::design::test_support::name_scope_references(&mut scope, [20, 30, 40]);
                scope
                    .try_edit(|draft| crate::design::test_support::lengthen_scope_frame(draft, 512))
                    .unwrap();
                let mut bytes = Vec::new();
                indexed_header(&mut bytes, *b"000", 10);
                bytes.extend([0; 9]);
                bytes.push(u8::from(expanded));
                if expanded {
                    bytes.extend([0; 4]);
                }
                bytes.push(flag);
                for (index, guid) in [
                    (20, SELECTION_GUID),
                    (30, SETTINGS_GUID),
                    (35, WRAPPER_GUID),
                    (40, SELECTION_GUID),
                ] {
                    reference(&mut bytes, index, typed_references.then_some(guid));
                }
                bytes.resize(512, 0);
                let records = IndexedRecordOffsets::build(&bytes);
                let types =
                    crate::design::decode::meta::StreamTypes::from_iter([(10, (UNFOLD_GUID, 0))]);
                let value = unfold(
                    &bytes,
                    &records,
                    &scope,
                    &types,
                    &ParameterScopeSources::default(),
                )
                .unwrap();
                assert!(value.valid_for_scope(&scope));
                let mut unresolved_link = value.clone();
                unresolved_link.rule_reference_assumed = true;
                assert!(!unresolved_link.valid_for_scope(&scope));
                let mut invalid = value.clone();
                invalid.prefix_end += 1;
                assert!(!invalid.valid_for_scope(&scope));
                assert_eq!(value.control.value, flag);
                assert_eq!(value.control.offset, if expanded { 25 } else { 21 });
                assert_eq!(value.bend_group.value, 20);
                assert_eq!(value.settings.value, 30);
                assert_eq!(value.wrapper.value, 35);
                assert_eq!(value.stationary_group.value, 40);
                assert!(value.rule_k_factor.is_none());
                bytes[11] = 1;
                assert!(unfold(
                    &bytes,
                    &records,
                    &scope,
                    &types,
                    &ParameterScopeSources::default()
                )
                .is_none());
            }
        }
    }
}

#[test]
fn a_bend_line_keeps_its_control_bytes_and_its_position() {
    const START: usize = 11;
    let located = |value, at: usize| Located {
        value,
        offset: u64_from_index(START + at),
    };
    let record = Located {
        value: 30,
        offset: 5,
    };
    for (control, position) in [([1_u8, 0], 0_u32), ([1, 0], 1), ([1, 0], 2), ([0, 7], 9)] {
        for typed_references in [false, true] {
            let mut bytes = Vec::new();
            indexed_header(&mut bytes, *b"001", 10);
            indexed_header(&mut bytes, *b"000", 30);
            bytes.extend([0; 10]);
            bytes.extend(control);
            bytes.extend(position.to_le_bytes());
            reference(&mut bytes, 70, None);
            reference(&mut bytes, 80, typed_references.then_some(SELECTION_GUID));
            indexed_header(&mut bytes, *b"002", 31);
            let read = |bytes: &[u8]| {
                let records = IndexedRecordOffsets::build(bytes);
                bend_line(
                    bytes,
                    &records,
                    &crate::design::decode::meta::StreamTypes::default(),
                    record,
                )
            };
            assert_eq!(
                read(&bytes),
                Some(DesignBendLine {
                    record,
                    control_bytes: Located {
                        value: control.into(),
                        offset: u64_from_index(START + 21),
                    },
                    line_position: located(position, 23),
                    angle_owner: located(70, 27),
                    line_group: located(80, 38),
                })
            );
            bytes[START + 11] = 1;
            assert_eq!(read(&bytes), None);
        }
    }
}

fn group_bytes(typed_references: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"000", 90);
    bytes.extend([0; 10]);
    lp_utf16(&mut bytes, "UnfoldRefoldGroupMode");
    bytes.extend(1_u32.to_le_bytes());
    bytes.push(1);
    bytes.extend(4_u32.to_le_bytes());
    for (index, guid) in [
        (80, UNFOLD_GUID),
        (200, WRAPPER_GUID),
        (150, WRAPPER_GUID),
        (20, REFOLD_GUID),
    ] {
        reference(&mut bytes, index, typed_references.then_some(guid));
    }
    bytes.extend([0; 5]);
    bytes
}

#[test]
fn group_keeps_nonmonotonic_authored_order_and_checks_boundaries() {
    with_decode_context(|ctx| {
        for typed_references in [false, true] {
            let mut bytes = group_bytes(typed_references);
            assert_eq!(bytes.len(), if typed_references { 285 } else { 125 });
            let value = group(
                ctx,
                &bytes,
                0,
                bytes.len(),
                &crate::design::decode::meta::StreamTypes::default(),
                90,
            )
            .unwrap()
            .unwrap();
            assert!(value
                .members
                .iter()
                .map(|member| member.value)
                .eq([80, 200, 150, 20]));
            let scope = DesignParameterScope::empty(
                "f3d:test/Design1/BulkStream.dat:scope#20",
                DesignFeatureKind::Refold,
                20,
            );
            assert!(value.valid_for_scope(&scope));
            let mut invalid = value.clone();
            invalid.group_paired_byte_offset += 1;
            assert!(!invalid.valid_for_scope(&scope));
            assert_eq!(
                value.members.first().map(|member| &member.offset),
                Some(&76)
            );
            assert!(group(
                ctx,
                &bytes,
                0,
                bytes.len() - 1,
                &crate::design::decode::meta::StreamTypes::default(),
                90
            )
            .unwrap()
            .is_none());
            bytes[71] = 0;
            assert!(group(
                ctx,
                &bytes,
                0,
                bytes.len(),
                &crate::design::decode::meta::StreamTypes::default(),
                90
            )
            .unwrap()
            .is_none());
            bytes[71] = 1;
            bytes[72..76].copy_from_slice(&u32::MAX.to_le_bytes());
            assert!(group(
                ctx,
                &bytes,
                0,
                bytes.len(),
                &crate::design::decode::meta::StreamTypes::default(),
                90
            )
            .unwrap()
            .is_none());
        }
    });
}

#[test]
fn group_source_uses_registered_type_and_order_before_refold() {
    with_decode_context(|ctx| {
        let mut bytes = group_bytes(true);
        indexed_header(&mut bytes, *b"001", 90);
        let types = crate::design::decode::meta::StreamTypes::from_iter([
            (90, (GROUP_GUID, 0)),
            (80, (UNFOLD_GUID, 0)),
            (20, (REFOLD_GUID, 1)),
        ]);
        let mut scopes = [DesignParameterScope::empty(
            "f3d:test/Design1/BulkStream.dat:scope#20",
            DesignFeatureKind::Refold,
            20,
        )];
        bind(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &types,
            &ParameterScopeSources::default(),
            &mut scopes,
        )
        .unwrap();
        assert_eq!(
            scopes[0].refold_operation().unwrap().preceding_unfolds,
            vec![80]
        );
    });
}

#[test]
fn equivalent_group_carriers_keep_one_source_and_incompatible_groups_refuse_it() {
    with_decode_context(|ctx| {
        let mut bytes = group_bytes(false);
        indexed_header(&mut bytes, *b"001", 90);
        let mut second = group_bytes(false);
        second[7..11].copy_from_slice(&91_u32.to_le_bytes());
        indexed_header(&mut second, *b"001", 91);
        let second_at = bytes.len();
        bytes.extend(second);
        let types = crate::design::decode::meta::StreamTypes::from_iter([
            (90, (GROUP_GUID, 0)),
            (91, (GROUP_GUID, 0)),
            (80, (UNFOLD_GUID, 0)),
            (100, (UNFOLD_GUID, 0)),
            (20, (REFOLD_GUID, 1)),
        ]);
        let mut scopes = [DesignParameterScope::empty(
            "f3d:test/Design1/BulkStream.dat:scope#20",
            DesignFeatureKind::Refold,
            20,
        )];
        bind(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &types,
            &ParameterScopeSources::default(),
            &mut scopes,
        )
        .unwrap();
        assert_eq!(
            scopes[0].refold_operation().unwrap().preceding_unfolds,
            vec![80]
        );
        bytes[second_at + 77..second_at + 85].copy_from_slice(&100_u64.to_le_bytes());
        bind(
            ctx,
            &bytes,
            &IndexedRecordOffsets::build(&bytes),
            &types,
            &ParameterScopeSources::default(),
            &mut scopes,
        )
        .unwrap();
        assert!(scopes[0].refold_operation().is_none());
    });
}
