// SPDX-License-Identifier: Apache-2.0

use crate::design::decode::scopes::combine::{
    exact_combine_operation, take_external_reference_identity, MiddleLists,
};
use crate::design::decode::scopes::parameter_scope::{
    parse_parameter_scope, parse_parameter_scope_with_type_guid,
};
use crate::records::decal::DesignRecordHeader;
use crate::records::feature::combine::{
    DesignCombineBodySelection, DesignCombineForm, DesignCombineOperation,
};
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::indexed_header;
use crate::test_support::lp_utf16;
use crate::test_support::push_reference_u64;

#[test]
fn external_reference_text_fields_keep_link_and_version() {
    let asset = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    let link = "component-body-link";
    let property = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    let version = "urn:test:version:2";
    let mut bytes = vec![1];
    bytes.extend_from_slice(&7_u64.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    lp_utf16(&mut bytes, asset);
    bytes.push(0);
    lp_utf16(&mut bytes, link);
    bytes.push(1);
    lp_utf16(&mut bytes, property);
    lp_utf16(&mut bytes, version);
    let mut cursor = 0;
    let identity = take_external_reference_identity(&bytes, &mut cursor)
        .unwrap()
        .expect("admitted external reference");
    assert_eq!(cursor, bytes.len());
    assert_eq!(identity.link_name, link);
    assert_eq!(identity.version.unwrap().version_urn.value, version);
}

#[test]
fn combine_tools_keep_first_and_additional_records() {
    fn operation_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"283", record_index);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&24u32.to_le_bytes());
        bytes.extend_from_slice(b"DcFeatureOperationIdFlag");
        bytes.extend_from_slice(&23u32.to_le_bytes());
        bytes.extend_from_slice(b"IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&7u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"259", record_index);
    }
    fn target_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"283", record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"259", record_index);
    }
    let references = [91u32, 92, 93, 94, 95, 96];
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"382", 90);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 7]);
    bytes.resize(64, 0);
    bytes.extend_from_slice(
        &(u32::try_from(references.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for reference in references {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&17u32.to_le_bytes());
    lp_utf16(&mut bytes, "Combine");
    let mut tail = [0; 78];
    tail[0..4].copy_from_slice(&2u32.to_le_bytes());
    tail[31..35].copy_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(&mut bytes, *b"259", 90);
    for (ordinal, pair) in references.chunks_exact(2).enumerate() {
        if ordinal == 2 {
            target_record(&mut bytes, pair[0], pair[1]);
        } else {
            operation_record(&mut bytes, pair[0], pair[1]);
        }
        indexed_header(&mut bytes, *b"389", pair[1]);
        lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000001");
        lp_utf16(&mut bytes, "10000000-0000-0000-0000-000000000001");
        indexed_header(&mut bytes, *b"306", pair[1]);
    }
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let header = DesignRecordHeader {
        id: "generated:scope-header#0".into(),
        record_index: 90,
        class_tag: crate::records::references::DesignClassTag::try_from("382".to_owned()).unwrap(),
        byte_offset: 0,
    };
    let scope = parse_parameter_scope(
        &bytes,
        &records,
        header.record_index,
        &header.class_tag,
        header.byte_offset,
    )
    .unwrap()
    .expect("Combine scope");
    let mut losses = Vec::new();
    let operation = exact_combine_operation(
        &bytes,
        &records,
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated,
        ),
        &mut losses,
    )
    .unwrap()
    .expect("two admitted Combine tools");
    assert_eq!(operation.tools.first.record_index, 92);
    assert_eq!(operation.tools.additional[0].record_index, 94);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn combine_scope_projects_ordered_target_tools_and_retention() {
    fn operation_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"283", record_index);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&24u32.to_le_bytes());
        bytes.extend_from_slice(b"DcFeatureOperationIdFlag");
        bytes.extend_from_slice(&23u32.to_le_bytes());
        bytes.extend_from_slice(b"IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&7u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"259", record_index);
    }
    fn target_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"283", record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"259", record_index);
    }
    fn selection_record(bytes: &mut Vec<u8>, record_index: u32, suffix: u8) {
        indexed_header(bytes, *b"389", record_index);
        lp_utf16(
            bytes,
            &format!("00000000-0000-0000-0000-0000000000{suffix:02x}"),
        );
        lp_utf16(
            bytes,
            &format!("10000000-0000-0000-0000-0000000000{suffix:02x}"),
        );
        indexed_header(bytes, *b"306", record_index);
    }

    let scope_record_index = 90u32;
    let references = [91u32, 92, 93, 94, 95, 96];
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"382", scope_record_index);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(0);
    bytes.push(1);
    bytes.extend_from_slice(&[0; 7]);
    bytes.resize(64, 0);
    bytes.extend_from_slice(
        &(u32::try_from(references.len()).expect("fixture value fits u32")).to_le_bytes(),
    );
    for reference in references {
        bytes.push(1);
        bytes.extend_from_slice(&reference.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
    }
    bytes.extend_from_slice(&17u32.to_le_bytes());
    lp_utf16(&mut bytes, "Combine");
    let mut tail = [0; 78];
    tail[0..4].copy_from_slice(&2u32.to_le_bytes());
    tail[31..35].copy_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&tail);
    indexed_header(&mut bytes, *b"259", scope_record_index);
    for (ordinal, pair) in references.chunks_exact(2).enumerate() {
        if ordinal == 2 {
            target_record(&mut bytes, pair[0], pair[1]);
        } else {
            operation_record(&mut bytes, pair[0], pair[1]);
        }
        selection_record(&mut bytes, pair[1], u8::try_from(pair[1]).unwrap());
    }

    let header = DesignRecordHeader {
        id: "generated:scope-header#0".into(),
        record_index: scope_record_index,
        class_tag: crate::records::references::DesignClassTag::try_from("382".to_owned()).unwrap(),
        byte_offset: 0,
    };
    let scope = parse_parameter_scope(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        header.record_index,
        &header.class_tag,
        header.byte_offset,
    )
    .unwrap()
    .expect("Combine scope");
    let operation = exact_combine_operation(
        &bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&bytes),
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated,
        ),
        &mut Vec::new(),
    )
    .unwrap()
    .expect("Combine construction");
    assert_eq!(
        operation,
        DesignCombineOperation {
            form: DesignCombineForm::Standard,
            operation: crate::records::feature::combine::BooleanKind::Join,
            operation_offset: 20,
            keep_tools: true,
            keep_tools_offset: 25,
            target_record_index: 96,
            target_body_node: None,
            tools: crate::records::feature::combine::DesignCombineTools {
                first: DesignCombineBodySelection {
                    record_index: 92,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: None,
                },
                additional: vec![DesignCombineBodySelection {
                    record_index: 94,
                    external_identity: None,
                    legacy_external_identity: None,
                    body_node: None,
                },]
            },

            destination: Default::default(),
            created_body_nodes: Vec::new(),
            consumed_body_nodes: Vec::new(),
        }
    );
    let mut compact_bytes = bytes.clone();
    compact_bytes[4..7].copy_from_slice(b"901");
    compact_bytes[11..21].fill(0);
    compact_bytes[21..25].copy_from_slice(&1u32.to_le_bytes());
    compact_bytes[25] = 0;
    compact_bytes[26..29].fill(0);
    compact_bytes[29..31].copy_from_slice(&[1, 0]);
    compact_bytes[31..35].copy_from_slice(&1u32.to_le_bytes());
    compact_bytes[35] = 1;
    compact_bytes[36..44].copy_from_slice(&200u64.to_le_bytes());
    compact_bytes[44..46].fill(0);
    let mut compact_scope = scope.clone();
    compact_scope.class_tag =
        crate::records::references::DesignClassTag::try_from("901".to_owned()).unwrap();
    compact_scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("902".to_owned()).unwrap();
    compact_scope
        .try_edit(|draft| {
            draft.frame_length = 328;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    let compact = exact_combine_operation(
        &compact_bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(&compact_bytes),
        &compact_scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated,
        ),
        &mut Vec::new(),
    )
    .unwrap()
    .expect("compact Combine construction");
    assert_eq!(
        compact.operation,
        crate::records::feature::combine::BooleanKind::Join
    );
    assert_eq!(compact.operation_offset, 21);
    assert!(!compact.keep_tools);
    assert_eq!(compact.form, DesignCombineForm::Compact);
    assert_eq!(compact.target_record_index, 96);
    assert_eq!(
        compact
            .tools
            .iter()
            .map(|tool| tool.record_index)
            .collect::<Vec<_>>(),
        [92, 94]
    );

    let mut malformed_compact_tail = compact_bytes;
    malformed_compact_tail[45] = 1;
    assert!(exact_combine_operation(
        &malformed_compact_tail,
        &crate::design::test_support::indexed_record_offsets_for_test(&malformed_compact_tail),
        &compact_scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated
        ),
        &mut Vec::new()
    )
    .unwrap()
    .is_none());
}

#[test]
fn combine_extended_reference_scope_retains_external_tool_identity() {
    fn operation_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"304", record_index);
        bytes.extend_from_slice(&[0; 9]);
        bytes.push(1);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&24u32.to_le_bytes());
        bytes.extend_from_slice(b"DcFeatureOperationIdFlag");
        bytes.extend_from_slice(&23u32.to_le_bytes());
        bytes.extend_from_slice(b"IntrinsicMetaTypeuint64");
        bytes.extend_from_slice(&7u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"261", record_index);
    }
    fn target_record(bytes: &mut Vec<u8>, record_index: u32, selection_record_index: u32) {
        indexed_header(bytes, *b"304", record_index);
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&selection_record_index.to_le_bytes());
        bytes.extend_from_slice(&[0; 6]);
        indexed_header(bytes, *b"261", record_index);
    }
    fn external_selection_record(bytes: &mut Vec<u8>, scope: u32, record_index: u32) {
        const ASSET: &str = "11111111-1111-4111-8111-111111111111";
        const CONTEXT: &str = "22222222-2222-4222-8222-222222222222";
        indexed_header(bytes, *b"312", record_index);
        bytes.extend_from_slice(&[0; 14]);
        push_reference_u64(bytes, u64::from(record_index + 3));
        bytes.extend_from_slice(&1u32.to_le_bytes());
        lp_utf16(bytes, ASSET);
        lp_utf16(bytes, CONTEXT);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        push_reference_u64(bytes, 5_001);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&6_001u64.to_le_bytes());
        bytes.push(1);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        lp_utf16(bytes, ASSET);
        bytes.push(0);
        lp_utf16(bytes, "component-body-link");
        bytes.push(1);
        lp_utf16(bytes, "33333333-3333-4333-8333-333333333333");
        lp_utf16(bytes, "urn:example:version:4");
        bytes.extend_from_slice(&9u32.to_le_bytes());
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&11u64.to_le_bytes());
        bytes.extend_from_slice(&48u32.to_le_bytes());
        bytes.extend_from_slice(&12u64.to_le_bytes());
        push_reference_u64(bytes, u64::from(record_index + 2));
        bytes.extend_from_slice(&[0; 2]);
        push_reference_u64(bytes, u64::from(record_index + 1));
        bytes.push(0);
        push_reference_u64(bytes, u64::from(scope));
        indexed_header(bytes, *b"261", record_index);
    }
    fn simple_selection_record(bytes: &mut Vec<u8>, record_index: u32) {
        indexed_header(bytes, *b"312", record_index);
        lp_utf16(bytes, "44444444-4444-4444-8444-444444444444");
        lp_utf16(bytes, "55555555-5555-4555-8555-555555555555");
        indexed_header(bytes, *b"261", record_index);
    }

    let scope_record_index = 90u32;
    let mut bytes = vec![0; 363];
    bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"903");
    bytes[7..11].copy_from_slice(&scope_record_index.to_le_bytes());
    bytes[29] = 1;
    bytes[30] = 1;
    bytes[31..35].copy_from_slice(&2u32.to_le_bytes());
    bytes[35] = 1;
    bytes[36..44].copy_from_slice(&700u64.to_le_bytes());
    bytes[44..46].fill(0);
    indexed_header(&mut bytes, *b"261", scope_record_index);
    operation_record(&mut bytes, 91, 92);
    external_selection_record(&mut bytes, scope_record_index, 92);
    target_record(&mut bytes, 93, 94);
    simple_selection_record(&mut bytes, 94);

    let mut scope = DesignParameterScope::empty(
        "scope",
        crate::records::feature::scope::DesignFeatureKind::Combine,
        scope_record_index,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 0;
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope.class_tag =
        crate::records::references::DesignClassTag::try_from("903".to_owned()).unwrap();
    scope.paired_class_tag =
        crate::records::references::DesignClassTag::try_from("904".to_owned()).unwrap();
    scope
        .try_edit(|draft| {
            draft.frame_length = 363;
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![91, 92, 93, 94]);
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let operation = exact_combine_operation(
        &bytes,
        &records,
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated,
        ),
        &mut Vec::new(),
    )
    .unwrap()
    .expect("extended-reference Combine construction");
    assert_eq!(operation.form, DesignCombineForm::ExtendedReference);
    assert_eq!(
        operation.operation,
        crate::records::feature::combine::BooleanKind::Cut
    );
    assert_eq!(operation.operation_offset, 31);
    assert!(operation.keep_tools);
    assert_eq!(operation.keep_tools_offset, 30);
    assert_eq!(operation.target_record_index, 94);
    assert!(operation.tools.additional.is_empty());
    let tool = &operation.tools.first;
    let identity = tool
        .external_identity
        .as_ref()
        .expect("cross-document body identity");
    assert_eq!(identity.occurrence_reference(), 5_001);
    assert_eq!(identity.external_body_reference(), 6_001);
    assert_eq!(identity.external_segment(), 7);
    assert_eq!(identity.external_link_name(), "component-body-link");
    assert_eq!(
        identity
            .external_version()
            .map(|version| version.property_key.value.as_str()),
        Some("33333333-3333-4333-8333-333333333333")
    );
    assert_eq!(
        identity
            .external_version()
            .map(|version| version.version_urn.value.as_str()),
        Some("urn:example:version:4")
    );
    assert_eq!(identity.tail_values(), [11, 12]);
    assert_eq!(
        identity.tail_value_offsets()[1],
        identity.tail_value_offsets()[0] + 12
    );

    let stamp_at = usize::try_from(identity.tail_value_offsets()[0]).unwrap();
    let scalar_at = usize::try_from(identity.tail_value_offsets()[1]).unwrap();
    let tail_at = stamp_at - crate::layout::combine_external_selector_tail::SELECTION_PAYLOAD_STAMP;
    let epoch_at = tail_at + crate::layout::combine_external_selector_tail::EVALUATION_EPOCH;
    for (epoch, scalar) in [(0_u32, 0.0_f64), (7, 0.375), (u32::MAX, f64::MAX)] {
        let mut changed = bytes.clone();
        changed[epoch_at..epoch_at + 4].copy_from_slice(&epoch.to_le_bytes());
        changed[scalar_at..scalar_at + 8].copy_from_slice(&scalar.to_le_bytes());
        let operation = exact_combine_operation(
            &changed,
            &records,
            &scope,
            (
                &crate::design::decode::meta::StreamTypes::default(),
                MiddleLists::Unstated,
            ),
            &mut Vec::new(),
        )
        .unwrap()
        .expect("complete external selector");
        let identity = operation.tools.first.external_identity.as_ref().unwrap();
        assert_eq!(identity.tail_values(), [11, scalar.to_bits()]);
        assert_eq!(
            identity.tail_value_offsets(),
            [
                u64::try_from(stamp_at).unwrap(),
                u64::try_from(scalar_at).unwrap()
            ]
        );
    }
    for scalar in [-0.375_f64, f64::INFINITY, f64::NAN] {
        let mut changed = bytes.clone();
        changed[scalar_at..scalar_at + 8].copy_from_slice(&scalar.to_le_bytes());
        let operation = exact_combine_operation(
            &changed,
            &records,
            &scope,
            (
                &crate::design::decode::meta::StreamTypes::default(),
                MiddleLists::Unstated,
            ),
            &mut Vec::new(),
        )
        .unwrap()
        .expect("operation retains its native selector");
        assert!(operation.tools.first.external_identity.is_none());
    }

    let mut malformed_scope = scope.clone();
    malformed_scope
        .try_edit(|draft| {
            draft.frame_length = 367;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_tail();
        })
        .unwrap();
    assert!(exact_combine_operation(
        &bytes,
        &records,
        &malformed_scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated
        ),
        &mut Vec::new()
    )
    .unwrap()
    .is_none());
    let mut malformed_reference = bytes.clone();
    malformed_reference[35] = 0;
    assert!(exact_combine_operation(
        &malformed_reference,
        &crate::design::test_support::indexed_record_offsets_for_test(&malformed_reference),
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated
        ),
        &mut Vec::new()
    )
    .unwrap()
    .is_none());

    let mut malformed_external_asset = bytes;
    malformed_external_asset[usize::try_from(identity.external_asset_id_offset()).unwrap()] = b'g';
    let operation = exact_combine_operation(
        &malformed_external_asset,
        &crate::design::test_support::indexed_record_offsets_for_test(&malformed_external_asset),
        &scope,
        (
            &crate::design::decode::meta::StreamTypes::default(),
            MiddleLists::Unstated,
        ),
        &mut Vec::new(),
    )
    .unwrap()
    .expect("operation remains exact when only the optional external identity is malformed");
    assert!(operation.tools.first.external_identity.is_none());
}

#[test]
fn combine_compact_and_extended_reference_accept_localized_and_non_387_tags() {
    let make_scope = |class_tag: &str,
                      paired_class_tag: &str,
                      frame_length: u64,
                      kind_name: &str,
                      type_guid: Option<&str>| {
        let scope_record_index = 90u32;
        let is_extended = class_tag == "329";
        let ref_count_at = if is_extended { 51 } else { 66 };
        let ref_pairs = if is_extended { 9usize } else { 6usize };
        let references: Vec<u32> = (91u32..91u32 + u32::try_from(ref_pairs * 2).unwrap()).collect();
        let total = usize::try_from(frame_length).unwrap();
        let mut bytes = vec![0; total];
        bytes[0..4].copy_from_slice(&3u32.to_le_bytes());
        bytes[4..7].copy_from_slice(class_tag.as_bytes());
        bytes[7..11].copy_from_slice(&scope_record_index.to_le_bytes());
        if is_extended {
            bytes[29] = 1;
            bytes[30] = 1;
            bytes[31..35].copy_from_slice(&2u32.to_le_bytes());
            bytes[35] = 1;
            bytes[36..44].copy_from_slice(&700u64.to_le_bytes());
        } else {
            bytes[21..25].copy_from_slice(&1u32.to_le_bytes());
            bytes[25] = 0;
            bytes[29..31].copy_from_slice(&[1, 0]);
            bytes[31..35].copy_from_slice(&1u32.to_le_bytes());
            bytes[35] = 1;
            bytes[36..44].copy_from_slice(&200u64.to_le_bytes());
        }
        bytes[ref_count_at..ref_count_at + 4]
            .copy_from_slice(&u32::try_from(references.len()).unwrap().to_le_bytes());
        for (i, reference) in references.iter().enumerate() {
            let at = ref_count_at + 4 + i * 11;
            bytes[at] = 1;
            bytes[at + 1..at + 5].copy_from_slice(&reference.to_le_bytes());
        }
        let kind_at = ref_count_at + 4 + references.len() * 11 + 4;
        let mut kind = Vec::new();
        lp_utf16(&mut kind, kind_name);
        bytes[kind_at..kind_at + kind.len()].copy_from_slice(&kind);
        let ordinal_at = kind_at + kind.len();
        bytes[ordinal_at..ordinal_at + 4].copy_from_slice(&17u32.to_le_bytes());
        indexed_header(
            &mut bytes,
            paired_class_tag.as_bytes().try_into().unwrap(),
            scope_record_index,
        );
        for (ordinal, pair) in references.chunks_exact(2).enumerate() {
            indexed_header(&mut bytes, *b"304", pair[0]);
            if ordinal + 1 == ref_pairs {
                bytes.extend_from_slice(&[0; 10]);
            } else {
                bytes.extend_from_slice(&[0; 9]);
                bytes.push(1);
                bytes.extend_from_slice(&1u32.to_le_bytes());
                bytes.extend_from_slice(&24u32.to_le_bytes());
                bytes.extend_from_slice(b"DcFeatureOperationIdFlag");
                bytes.extend_from_slice(&23u32.to_le_bytes());
                bytes.extend_from_slice(b"IntrinsicMetaTypeuint64");
                bytes.extend_from_slice(&7u64.to_le_bytes());
            }
            bytes.extend_from_slice(&1u32.to_le_bytes());
            bytes.push(1);
            bytes.extend_from_slice(&pair[1].to_le_bytes());
            bytes.extend_from_slice(&[0; 6]);
            indexed_header(&mut bytes, *b"261", pair[0]);
            indexed_header(&mut bytes, *b"389", pair[1]);
            lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000001");
            lp_utf16(&mut bytes, "10000000-0000-0000-0000-000000000001");
            indexed_header(&mut bytes, *b"306", pair[1]);
        }
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let scope = parse_parameter_scope_with_type_guid(
            &bytes,
            &records,
            scope_record_index,
            &class_tag.to_owned().try_into().unwrap(),
            0,
            type_guid,
        )
        .unwrap()
        .expect(kind_name);
        let operation = exact_combine_operation(
            &bytes,
            &records,
            &scope,
            (
                &crate::design::decode::meta::StreamTypes::default(),
                MiddleLists::Unstated,
            ),
            &mut Vec::new(),
        )
        .unwrap()
        .expect(kind_name);
        (scope, operation)
    };

    let (compact_scope, compact_op) = make_scope(
        "370",
        "260",
        336,
        "Kombinieren",
        Some("2A94257F-2020-4B19-9A68-103A2672F1B7"),
    );
    assert_eq!(compact_op.form, DesignCombineForm::Compact);
    assert_eq!(compact_scope.source_kind.as_deref(), Some("Kombinieren"));

    let (extended_scope, extended_op) = make_scope(
        "329",
        "261",
        371,
        "Kombinieren",
        Some("2A94257F-2020-4B19-9A68-103A2672F1B7"),
    );
    assert_eq!(extended_op.form, DesignCombineForm::ExtendedReference);
    assert_eq!(extended_scope.canonical_name_frame_length(), Some(363));
}
