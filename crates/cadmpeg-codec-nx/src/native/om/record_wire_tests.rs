// SPDX-License-Identifier: Apache-2.0
//! Byte identity and native admission for borrowed OM record wires.

use super::{
    DataBlockControlClassReference, DataBlockControlClassReferenceWire, DataBlockControlForm,
    DataBlockControlFormWire, DataBlockReference, DataBlockReferenceWire, ObjectRecord,
    ObjectRecordWire, StoreHeader, StoreHeaderWire,
};
use crate::test_support::test_wire::assert_borrowed_matches_owned;
use crate::test_support::test_wire::{
    assert_borrowed_wire, assert_canonical_wire, assert_native_limit_of_wire,
};

#[test]
fn object_record_borrowed_wire_preserves_bytes() {
    let wire = format!(
        "{{\"id\":\"nx:om:object-record#0\",\"object_id\":2,\"object_id_source_offset\":4,\"section_ordinal\":0,\"record_ordinal\":0,\"section_offset\":0,\"byte_len\":4,\"sha256\":\"{}\",\"dependencies\":[\"a\"],\"dependents\":[\"b\"],\"source_entry\":\"entry\",\"source_offset\":4}}",
        "0".repeat(64)
    );
    assert_borrowed_wire::<ObjectRecord, ObjectRecordWire>(&wire);
}

#[test]
fn object_record_native_limit_refuses_before_clone() {
    let wire = format!(
        "{{\"id\":\"nx:om:object-record#0\",\"object_id\":2,\"object_id_source_offset\":4,\"section_ordinal\":0,\"record_ordinal\":0,\"section_offset\":0,\"byte_len\":4,\"sha256\":\"{}\",\"source_entry\":\"entry\",\"source_offset\":4}}",
        "0".repeat(64)
    );
    let record = assert_canonical_wire::<ObjectRecord>(&wire);
    assert_native_limit_of_wire(&record, &wire);
}

#[test]
fn control_form_borrowed_wire_preserves_bytes() {
    for wire in [
        r#"{"id":"nx:om:control-form#0","data_block":"block","kind":"zero_prefixed","value_count":2,"byte_len":8,"source_offset":0}"#,
        r#"{"id":"nx:om:control-form#0","data_block":"block","kind":"product_anchored","value_count":2,"leading_value_width":2,"leading_value":0,"byte_len":26,"source_offset":0}"#,
    ] {
        assert_borrowed_wire::<DataBlockControlForm, DataBlockControlFormWire>(wire);
    }
}

#[test]
fn control_form_native_limit_refuses_before_clone() {
    let wire = r#"{"id":"nx:om:control-form#0","data_block":"block","kind":"zero_prefixed","value_count":2,"byte_len":8,"source_offset":0}"#;
    let record = assert_canonical_wire::<DataBlockControlForm>(wire);
    assert_native_limit_of_wire(&record, wire);
}

#[test]
fn control_class_borrowed_wire_preserves_bytes() {
    let wire = r#"{"id":"nx:om:control-class#0","data_block":"block","ordinal":0,"class_ordinal":1,"class_definition":"class","class_name":"UGS::Part","source_offset":4}"#;
    assert_borrowed_wire::<DataBlockControlClassReference, DataBlockControlClassReferenceWire>(
        wire,
    );
}

#[test]
fn control_class_native_limit_refuses_before_clone() {
    let wire = r#"{"id":"nx:om:control-class#0","data_block":"block","ordinal":0,"class_ordinal":1,"class_definition":"class","class_name":"UGS::Part","source_offset":4}"#;
    let record = assert_canonical_wire::<DataBlockControlClassReference>(wire);
    assert_native_limit_of_wire(&record, wire);
}

#[test]
fn block_reference_borrowed_wire_preserves_bytes() {
    let wire = r#"{"id":"nx:om:block-reference#0","data_block":"block","ordinal":0,"object_id":0,"raw_object_id":"00","target_record":"record","target_expression_declaration":"declaration","source_offset":4}"#;
    assert_borrowed_wire::<DataBlockReference, DataBlockReferenceWire>(wire);
}

#[test]
fn block_reference_native_limit_refuses_before_clone() {
    let wire = r#"{"id":"nx:om:block-reference#0","data_block":"block","ordinal":0,"object_id":0,"raw_object_id":"00","target_record":"record","target_expression_declaration":"declaration","source_offset":4}"#;
    let record = assert_canonical_wire::<DataBlockReference>(wire);
    assert_native_limit_of_wire(&record, wire);
}

#[test]
fn store_header_borrowed_wire_preserves_bytes() {
    for (wire, expected_id) in [
        (
            r#"{"object_id":null,"id":"nx:om:header#0","section_ordinal":0,"version":"NX 1","source_entry":"entry","source_offset":4}"#,
            None,
        ),
        (
            r#"{"object_id":2,"id":"nx:om:header#0","section_ordinal":0,"version":"NX 1","source_entry":"entry","source_offset":4}"#,
            Some(2),
        ),
    ] {
        let record = assert_canonical_wire::<StoreHeader>(wire);
        assert_eq!(record.header().id, "nx:om:header#0");
        assert_borrowed_matches_owned::<_, StoreHeaderWire>(&record);
        assert_eq!(
            matches!(record, StoreHeader::Fixed(_)),
            expected_id.is_some()
        );
    }
}

#[test]
fn store_header_native_limit_refuses_before_clone() {
    let wire = r#"{"object_id":2,"id":"nx:om:header#0","section_ordinal":0,"version":"NX 1","source_entry":"entry","source_offset":4}"#;
    let record = assert_canonical_wire::<StoreHeader>(wire);
    assert_native_limit_of_wire(&record, wire);
}
