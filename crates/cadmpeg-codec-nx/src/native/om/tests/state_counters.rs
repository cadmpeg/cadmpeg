// SPDX-License-Identifier: Apache-2.0

use crate::native::om::roll_forward::{OmRollForwardStateGroup, OmRollForwardStateTable};
use crate::native::om::state_slot_lane::OmOperationStateSlotLane;
use crate::native::om::state_status::OmOperationStateStatus;
use crate::om::roll_forward::OperationStateGroupRow;
use crate::om::state_message::{StateMessage, StateMessageSeverity};
use crate::om::state_status::StateStatusPayload;
use crate::test_support::decode_prt;
use crate::test_support::nx_arena;
use crate::test_support::test_wire::{assert_canonical_wire, assert_rejects_edit};
use cadmpeg_core::bytes::find;
use cadmpeg_core::serde_erase::json;

use crate::container;
use crate::native::features::FeatureOperationStateJournalUse;
use crate::native::om::journal_group::OmOperationStateJournalGroup;
use crate::native::om::{
    audit_trail_rows, operation_state_counters, operation_state_groups,
    operation_state_journal_groups, operation_state_messages, operation_state_status_rows,
    OmAuditTrailRow, OmOperationStateCounter, OmOperationStateMessage,
};
use crate::test_support::test_om::composed_feature_history_payload_with_operation_state_statuses;
use crate::test_support::test_om::composed_feature_history_payload_with_state_journal;
use crate::test_support::test_om::segment_om_record_area_with_state_counter_map;
use crate::test_support::test_om::segment_om_record_area_with_state_groups_and_counter_map;
use crate::test_support::test_om::size_framed_audit_trail_section_with_record_area;
use crate::test_support::test_prt::ug_part_prt;

#[test]
fn operation_state_message_severity_uses_only_known_high_bytes() {
    assert_eq!(
        StateMessageSeverity::from_word(0x01ff),
        Some(StateMessageSeverity::Alert)
    );
    assert_eq!(
        StateMessageSeverity::from_word(0x0300),
        Some(StateMessageSeverity::Failure)
    );
    assert_eq!(StateMessageSeverity::from_word(0x0003), None);
}

#[test]
fn native_catalog_emits_feature_history_state_counter_rows() {
    let file = ug_part_prt(segment_om_record_area_with_state_counter_map());
    let container = container::scan_bytes(file).expect("required invariant");

    let rows = operation_state_counters(&crate::native::om::OmLinkIndex::new(&container).unwrap());
    assert_eq!(rows.len(), 2);
    assert_eq!(u8::from(rows[0].frame.kind()), 1);
    assert_eq!(rows[0].frame.object().value(), 0x320);
    assert_eq!(rows[0].frame.object().raw(), [0x83, 0x20]);
    assert_eq!(rows[0].frame.introduced(), 1);
    assert_eq!(rows[0].frame.modified(), 2);
    assert!(rows[0].frame.object_offset() > rows[0].frame.offset());
    assert_eq!(u8::from(rows[1].frame.kind()), 2);
    assert_eq!(rows[1].frame.object().value(), 0x1234);
    assert_eq!(rows[1].ordinal, 1);
    assert_eq!(rows[0].section_link, rows[1].section_link);

    let result = decode_prt(ug_part_prt(segment_om_record_area_with_state_counter_map()));
    let emitted = nx_arena::<OmOperationStateCounter>(result.ir(), "om_operation_state_counters");
    assert_eq!(emitted, rows.as_slice());
}

#[test]
fn native_catalog_emits_role_gated_audit_trail_rows() {
    let payload = audit_trail_test_payload();
    let file = ug_part_prt(payload);
    let container = container::scan_bytes(file).expect("required invariant");

    let rows = audit_trail_rows(&crate::native::om::OmLinkIndex::new(&container).unwrap());
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].record().ordinal.value(), 2);
    assert_eq!(rows[0].record().frame_selector, None);
    assert_eq!(rows[0].record().value.marker(), 0xe0);
    assert_eq!(rows[1].record().ordinal.value(), 3);
    assert_eq!(rows[1].record().frame_selector, Some(7));
    assert_eq!(rows[1].record().value.marker(), 0xc0);
    assert!(rows[1].source_offset() > rows[0].source_offset());

    let result = decode_prt(ug_part_prt(audit_trail_test_payload()));
    let emitted = nx_arena::<OmAuditTrailRow>(result.ir(), "om_audit_trail_rows");
    assert_eq!(emitted, rows.as_slice());
}

fn audit_trail_test_payload() -> Vec<u8> {
    let mut payload = Vec::new();
    for word in [32u32, 9, 11, 1, 1, 24] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.resize(32, 0);
    payload.extend_from_slice(&size_framed_audit_trail_section_with_record_area());
    payload
}

#[test]
fn assembly_registry_keeps_complete_audit_rows() {
    let mut section = size_framed_audit_trail_section_with_record_area();
    let product = b"\x05\x01\x0eNX 2027.3102\0";
    let product_at = find(&section, product).unwrap();
    let record_area = product_at - 12;
    let pointer = u32::try_from(record_area).unwrap().to_le_bytes();
    let pointer_at = find(&section, &pointer).unwrap();
    let insertion = find(&section, b"m_target").unwrap() - 1;
    let name = b"UGS::OCC_instance";
    let mut declaration = vec![u8::try_from(name.len() + 1).unwrap()];
    declaration.extend_from_slice(name);
    declaration.push(0xa1);
    let added = declaration.len();
    section.splice(insertion..insertion, declaration);
    let revised = u32::try_from(record_area + added).unwrap().to_le_bytes();
    section[pointer_at + added..pointer_at + added + 4].copy_from_slice(&revised);
    let payload_len = u32::try_from(section.len() - 16).unwrap();
    section[8..12].copy_from_slice(&payload_len.to_be_bytes());
    let mut payload = Vec::new();
    for word in [32u32, 9, 11, 1, 1, 24] {
        payload.extend_from_slice(&word.to_le_bytes());
    }
    payload.resize(32, 0);
    payload.extend(section);
    let file = ug_part_prt(payload);
    let container = container::scan_bytes(file).unwrap();

    let links = crate::native::segments::segment_om_links(&container).unwrap();
    assert!(links
        .iter()
        .any(|link| link.schema_role == super::super::OmSchemaRole::Assembly));
    assert_eq!(
        audit_trail_rows(&crate::native::om::OmLinkIndex::new(&container).unwrap()).len(),
        2
    );
}

#[test]
fn native_catalog_emits_anchored_operation_state_journal_groups() {
    let payload = composed_feature_history_payload_with_state_journal();
    let file = ug_part_prt(payload.clone());
    let container = container::scan_bytes(file).expect("required invariant");

    let groups =
        operation_state_journal_groups(&crate::native::om::OmLinkIndex::new(&container).unwrap());
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].frame.selector(), [0x01, 0x02]);
    assert_eq!(groups[0].frame.rows().len(), 1);
    assert_eq!(groups[0].frame.rows().first().value().marker(), 0xc0);
    assert_eq!(groups[0].frame.rows().first().value().value(), 0x0001_0203);
    assert_eq!(groups[0].frame.rows().first().schema().value(), 0x310);
    assert_eq!(groups[0].frame.rows().first().ordinal().value(), 2);
    assert_eq!(groups[1].frame.selector(), [0x05, 0x06]);
    assert_eq!(groups[1].frame.rows().first().value().marker(), 0xa0);
    assert_eq!(groups[1].frame.rows().first().value().value(), 0x0102);
    assert_eq!(groups[1].frame.rows().first().ordinal().value(), 3);
    assert!(groups[1].frame.offset() > groups[0].frame.offset());

    let result = decode_prt(ug_part_prt(payload));
    let emitted =
        nx_arena::<OmOperationStateJournalGroup>(result.ir(), "om_operation_state_journal_groups");
    assert_eq!(emitted, groups.as_slice());

    let uses = nx_arena::<FeatureOperationStateJournalUse>(
        result.ir(),
        "feature_operation_state_journal_uses",
    );
    assert_eq!(uses.len(), 1);
    assert_eq!(json::to_value(&uses[0]).unwrap()["state_ordinal"], 2);
    assert_eq!(uses[0].journal_row_ordinal, 0);
}

#[test]
fn a_field_declared_history_section_keeps_its_state_journal() {
    let payload = composed_feature_history_payload_with_state_journal();
    let section_at = 32;
    let payload_len = u32::from_be_bytes(
        payload[section_at + 8..section_at + 12]
            .try_into()
            .expect("section length"),
    );
    let section_len = 16 + usize::try_from(payload_len).expect("section length");
    let mut section = payload[section_at..section_at + section_len].to_vec();

    let class = b"UGS::FEATURE_RECORD";
    let class_at = find(&section, class).expect("feature class");
    let other = b"UGS::OTHER_HISTORY!";
    assert_eq!(class.len(), other.len());
    section[class_at..class_at + class.len()].copy_from_slice(other);

    let marker = b"unframed UGS::PayloadText";
    let field = b"\x14m_rollForwardStates\xa0\x12\x8b";
    let field_at = find(&section, marker).expect("registry tail");
    section.splice(field_at..field_at, field.iter().copied());
    let pointer_at = field_at + marker.len() + field.len();
    let pointer = u32::from_le_bytes(
        section[pointer_at..pointer_at + 4]
            .try_into()
            .expect("record-area pointer"),
    );
    section[pointer_at..pointer_at + 4].copy_from_slice(
        &(pointer + u32::try_from(field.len()).expect("field length")).to_le_bytes(),
    );

    let counters = [
        0x05, 0x01, 0x83, 0x20, 0x01, 0x02, 0x4e, 0x05, 0x02, 0x90, 0x12, 0x34, 0x03, 0x04, 0x4e,
    ];
    section.extend_from_slice(&counters);
    let grown = u32::try_from(field.len() + counters.len()).expect("added bytes");
    let len = u32::from_be_bytes(section[8..12].try_into().expect("section length"));
    section[8..12].copy_from_slice(&(len + grown).to_be_bytes());

    let parsed = crate::om::sections(&section)
        .expect("section bytes")
        .into_iter()
        .next()
        .expect("one section");
    assert!(parsed
        .fields
        .iter()
        .any(|definition| definition.name == "m_rollForwardStates"));
    assert!(parsed
        .types
        .iter()
        .all(|definition| definition.name != "UGS::FEATURE_RECORD"));
    assert_eq!(
        (
            parsed.operation_state_counter_map().is_some(),
            parsed.operation_state_journal_groups().is_some(),
        ),
        (true, true)
    );
}

#[test]
fn native_catalog_emits_field_declared_roll_forward_groups() {
    let file = ug_part_prt(segment_om_record_area_with_state_groups_and_counter_map());
    let container = container::scan_bytes(file).expect("required invariant");

    let tables = crate::test_support::with_decode_context(|ctx| {
        operation_state_groups(
            ctx,
            &crate::native::om::OmLinkIndex::new(&container).unwrap(),
        )
    })
    .unwrap();
    let groups = tables
        .iter()
        .flat_map(OmRollForwardStateTable::groups)
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 3);
    assert_eq!(groups[0].frame.members().count().declared_count(), 3);
    assert_eq!(groups[0].frame.members().rows().len(), 2);
    assert!(matches!(
        groups[0].frame.members().rows()[0],
        OperationStateGroupRow::List {
            object_index,
            ..
        } if object_index.value() == 0x3ba
    ));
    assert!(matches!(
        groups[1].frame.members().rows()[0],
        OperationStateGroupRow::Pair {
            tag: crate::om::discriminators::OperationStatePairTag::Form4f,
            first,
            second,
            ..
        } if first.value() == 0x42d && second.value() == 0x3e1
    ));
    assert_eq!(groups[2].frame.members().count().declared_count(), 0);
    assert_eq!(tables[0].table_footer().bytes(), [0x01, 0x01]);
    assert!(tables[0].table_end_offset() > groups[0].frame.offset());

    let result = decode_prt(ug_part_prt(
        segment_om_record_area_with_state_groups_and_counter_map(),
    ));
    let emitted = nx_arena::<OmRollForwardStateGroup>(result.ir(), "om_roll_forward_state_groups");
    assert_eq!(emitted.iter().collect::<Vec<_>>(), groups);
}

#[test]
fn native_catalog_emits_bounded_operation_state_messages() {
    let file = ug_part_prt(segment_om_record_area_with_state_groups_and_counter_map());
    let container = container::scan_bytes(file).expect("required invariant");

    let messages = crate::test_support::with_decode_context(|ctx| {
        operation_state_messages(
            ctx,
            &crate::native::om::OmLinkIndex::new(&container).unwrap(),
        )
    })
    .unwrap();
    assert_eq!(messages.len(), 1);
    assert_eq!(messages[0].body.text.as_str(), "state warning");
    assert_eq!(messages[0].body.value.marker(), 0xaa);
    assert_eq!(messages[0].body.value.value(), 0x000a_606b);
    assert_eq!(messages[0].body.count_or_severity, 0x0100);
    assert_eq!(
        messages[0].body.severity(),
        Some(StateMessageSeverity::Alert)
    );

    let result = decode_prt(ug_part_prt(
        segment_om_record_area_with_state_groups_and_counter_map(),
    ));
    let emitted = nx_arena::<OmOperationStateMessage>(result.ir(), "om_operation_state_messages");
    assert_eq!(emitted, messages.as_slice());
}

#[test]
fn native_catalog_emits_bounded_operation_state_statuses_and_slot_lanes() {
    let payload = composed_feature_history_payload_with_operation_state_statuses();
    let file = ug_part_prt(payload.clone());
    let container = container::scan_bytes(file).expect("required invariant");

    let (statuses, lanes) = crate::test_support::with_decode_context(|ctx| {
        operation_state_status_rows(
            ctx,
            &crate::native::om::OmLinkIndex::new(&container).unwrap(),
        )
    })
    .unwrap();
    assert_eq!(statuses.len(), 2);
    assert_eq!(statuses[0].frame.body().status_code.value(), 0x41);
    assert_eq!(statuses[0].frame.body().object_index.value(), 0x20);
    assert_eq!(statuses[0].frame.body().status_code.raw(), [0x41]);
    assert!(matches!(
        statuses[0].frame.body().payload,
        StateStatusPayload::Plain
    ));
    assert_eq!(statuses[1].frame.body().status_code.value(), 0x44);
    assert_eq!(statuses[1].frame.body().object_index.value(), 0x21);
    assert!(matches!(
        statuses[1].frame.body().payload,
        StateStatusPayload::Linked {
            link_code,
            object_index,
            ..
        } if u8::from(link_code) == 0x4b && object_index.value() == 0x22
    ));

    assert_eq!(lanes.len(), 1);
    assert_eq!(lanes[0].frame.slots().len(), 3);
    assert_eq!(
        lanes[0].frame.slots().as_slice()[0].map(crate::om::state_index::StateIndexToken::value),
        None
    );
    assert_eq!(
        lanes[0].frame.slots().as_slice()[1].map(crate::om::state_index::StateIndexToken::value),
        Some(0x3ad)
    );
    assert_eq!(
        lanes[0].frame.slots().as_slice()[2].map(crate::om::state_index::StateIndexToken::value),
        None
    );

    let result = decode_prt(ug_part_prt(payload));
    let emitted_statuses =
        nx_arena::<OmOperationStateStatus>(result.ir(), "om_operation_state_statuses");
    let emitted_lanes =
        nx_arena::<OmOperationStateSlotLane>(result.ir(), "om_operation_state_slot_lanes");
    assert_eq!(emitted_statuses, statuses.as_slice());
    assert_eq!(emitted_lanes, lanes.as_slice());
}

#[test]
fn message_body_preserves_flat_tagged_value_wire() {
    let json = r#"{"declared_length":3,"text":"A","value_marker":160,"value":0,"raw_value":"a00000","count_or_severity":0}"#;
    assert_canonical_wire::<StateMessage<String>>(json);
    assert_rejects_edit::<StateMessage<String>>(json, "/value", 1, "value");
}

#[test]
fn message_body_rejects_text_length_mismatch() {
    let json = r#"{"declared_length":4,"text":"A","value_marker":160,"value":0,"raw_value":"a00000","count_or_severity":0}"#;
    assert!(serde_json::from_str::<StateMessage<String>>(json)
        .unwrap_err()
        .to_string()
        .contains("declared_length"));
}

#[test]
fn roll_forward_groups_preserve_zero_row_headers_and_reject_count_mismatch() {
    for (prefix, count) in [("null", 0), ("1", 0), ("1", 1)] {
        let json = format!(
            r#"{{"id":"group","opener":"0100","count_prefix":{prefix},"declared_count":{count},"rows":[],"source_offset":0}}"#
        );
        let group: OmRollForwardStateGroup = serde_json::from_str(&json).unwrap();
        assert_eq!(json::to_string(&group).unwrap(), json);
    }
    let json = r#"{"id":"group","opener":"0100","count_prefix":1,"declared_count":2,"rows":[],"source_offset":0}"#;
    assert!(serde_json::from_str::<OmRollForwardStateGroup>(json)
        .unwrap_err()
        .to_string()
        .contains("declared_count/rows"));
}

#[test]
fn roll_forward_group_derives_row_ordinals() {
    let json = r#"{"id":"group","opener":"0100","count_prefix":1,"declared_count":2,"rows":[{"List":{"ordinal":0,"object_index":1,"raw_object_index":"01","position":1,"raw_position":"01","source_offset":4}}],"source_offset":0}"#;
    assert_canonical_wire::<OmRollForwardStateGroup>(json);
    assert_rejects_edit::<OmRollForwardStateGroup>(json, "/rows/0/List/ordinal", 1, "rows.ordinal");
}

#[test]
fn state_slot_lane_derives_ordinals_and_preserves_null_tokens() {
    let json = r#"{"id":"lane","section_link":"section","ordinal":0,"slots":[{"ordinal":0,"object_index":null,"raw_object_index":"ff"},{"ordinal":1,"object_index":255,"raw_object_index":"9000ff"}],"source_entry":"om","source_offset":0,"end_offset":9}"#;
    assert_canonical_wire::<OmOperationStateSlotLane>(json);
    assert_rejects_edit::<OmOperationStateSlotLane>(json, "/slots/1/ordinal", 0, "slots.ordinal");
}
