use super::{
    DesignEntityHeader, DesignEntityHeaderWire, DesignFeatureTimeline, DesignFeatureTimelineWire,
    SegmentType, SegmentTypeWire, ENTITY_HEADER_CLONE_COUNT, SEGMENT_TYPE_CLONE_COUNT,
    TIMELINE_CLONE_COUNT,
};
use cadmpeg_core::serde_erase::json;

fn timeline() -> DesignFeatureTimeline {
    serde_json::from_str(
        r#"{"id":"f3d:Design/BulkStream.dat:design-feature-timeline#200","byte_offset":200,"class_tag":"256","record_index":35,"source_ordinal":0,"frame_length":100,"context_record_index":17,"context_record_index_offset":220,"item_count_offset":240,"item_record_indices":[101,102],"item_record_index_offsets":[245,256]}"#,
    )
    .unwrap()
}

fn header() -> DesignEntityHeader {
    serde_json::from_str(
        r#"{"id":"f3d:Design/BulkStream.dat:design-entity-header#0","byte_offset":0,"entity_id":"0_1","class_tag":"256","optional_slot_present":false,"module":"MSketch","record_reference":33,"record_reference_offset":40,"declared_reference_count":2,"reference_indices":[34,35],"reference_offsets":[50,61],"member_indices":[11],"member_offsets":[0]}"#,
    )
    .unwrap()
}

#[test]
fn feature_timeline_borrowed_wire_matches_owned_wire_bytes() {
    let record = timeline();
    let owned = DesignFeatureTimelineWire::from(record.clone());
    assert_eq!(
        json::to_vec(&record).unwrap(),
        json::to_vec(&owned).unwrap()
    );
}

#[test]
fn a_timeline_item_history_matches_its_owned_wire() {
    let plain = json::to_vec(&timeline()).unwrap();
    let with = |history: &str| {
        let mut wire = String::from_utf8(plain.clone()).unwrap();
        assert_eq!(wire.pop(), Some('}'));
        let flags = r#"{"suppression":[false,false],"unevaluated":false,"state_offset":0,"no_result":false,"rolled_back":false,"no_result_offset":3}"#;
        serde_json::from_str::<DesignFeatureTimeline>(&format!(
            r#"{wire},"item_tails":[{{"record_index":101,"flags":{flags},"history":{history}}}]}}"#
        ))
    };
    for stated in [
        r#"{"operation_base_version":4,"associated_scopes":[7],"previous_state":4}"#,
        r#"{"operation_base_version":3,"state":5,"other_references":true}"#,
        r#"{"operation_base_version":1}"#,
    ] {
        let record = with(stated).unwrap();
        assert!(record.item_tails()[0].history.is_some());
        let bytes = json::to_vec(&record).unwrap();
        assert!(String::from_utf8(bytes.clone())
            .unwrap()
            .contains(&format!(r#""history":{stated}"#)));
        assert_eq!(
            bytes,
            json::to_vec(&DesignFeatureTimelineWire::from(record)).unwrap()
        );
    }
    for refused in [
        "null",
        "{}",
        r#"{"operation_base_version":4,"state":null}"#,
        r#"{"operation_base_version":4,"previous_state":null}"#,
        r#"{"operation_base_version":4,"next_state":5}"#,
        r#"{"operation_base_version":2,"state":5}"#,
    ] {
        assert!(with(refused).is_err(), "{refused}");
    }
}

#[test]
fn feature_timeline_native_retained_limit_refuses_before_record_clone() {
    let record = timeline();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_feature_timelines",
        &TIMELINE_CLONE_COUNT,
    );
}

#[test]
fn entity_header_borrowed_wire_matches_owned_wire_bytes() {
    for wire in [
        r#"{"id":"header","byte_offset":0,"entity_id":"0_1","class_tag":"256","optional_slot_present":false,"reference_indices":[],"reference_offsets":[]}"#,
        r#"{"id":"header","byte_offset":0,"entity_id":"0_1","class_tag":"256","optional_slot_present":false,"module":"MSketch","record_reference":33,"record_reference_offset":40,"declared_reference_count":2,"reference_indices":[34,35],"reference_offsets":[50,61],"member_indices":[11],"member_offsets":[0]}"#,
    ] {
        let record: DesignEntityHeader = serde_json::from_str(wire).unwrap();
        let owned = DesignEntityHeaderWire::from(record.clone());
        assert_eq!(
            json::to_vec(&record).unwrap(),
            json::to_vec(&owned).unwrap()
        );
    }
}

#[test]
fn entity_header_native_retained_limit_refuses_before_record_clone() {
    let record = header();
    crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &record,
        "design_entity_headers",
        &ENTITY_HEADER_CLONE_COUNT,
    );
}

fn segment(base_fields: &str) -> SegmentType {
    let wire = format!(
        r#"{{"id":"f3d:native/MetaStream.dat:design-type#0","byte_offset":0,"type_guid":"11111111-2222-3333-4444-555555555555","type_guid_offset":4{base_fields},"version":1,"version_offset":80,"module":"Fusion","entity_ids":[10,11],"entity_id_offsets":[90,98]}}"#
    );
    serde_json::from_str(&wire).unwrap()
}

#[test]
fn segment_type_borrowed_wire_matches_owned_wire_bytes() {
    for base_fields in [
        "",
        r#", "base_type_guid":"","base_type_guid_offset":44"#,
        r#", "base_type_guid":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","base_type_guid_offset":44"#,
    ] {
        let entry = segment(base_fields);
        let owned = SegmentTypeWire::from(entry.clone());
        assert_eq!(json::to_vec(&entry).unwrap(), json::to_vec(&owned).unwrap());
    }
}

#[test]
fn segment_type_native_retained_limit_refuses_before_record_clone() {
    let entry = segment(
        r#", "base_type_guid":"aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee","base_type_guid_offset":44"#,
    );
    let stored = crate::test_support::native_fixture::assert_borrowed_native_retained_limit(
        &entry,
        "design_types",
        &SEGMENT_TYPE_CLONE_COUNT,
    );
    assert_eq!(stored, json::to_value(&entry).unwrap());
}

#[test]
fn segment_type_rejects_unbound_native_identity() {
    let valid = segment("");
    for id in [
        "",
        "f3d:native/MetaStream.dat:design-type#1",
        "f3d:native/MetaStream.dat:other#0",
        "f3d:native/BulkStream.dat:design-type#0",
    ] {
        let mut wire = SegmentTypeWire::from(valid.clone());
        wire.id = id.into();
        assert!(SegmentType::try_from(wire).is_err());
        let mut wire = json::to_value(&valid).unwrap();
        wire["id"] = cadmpeg_core::json!(id);
        assert!(json::from_value::<SegmentType>(wire).is_err());
    }
}
