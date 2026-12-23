// SPDX-License-Identifier: Apache-2.0
//! Resource admission for native wire views built during binary decode.

use cadmpeg_core::serde_erase::json;

#[test]
fn entity_reference_borrowed_wire_preserves_json_bytes() {
    for reference in [
        crate::native::CatiaEntityReference::Null { entity_id: 0 },
        crate::native::CatiaEntityReference::Unresolved { entity_id: 7 },
        crate::native::CatiaEntityReference::Resolved {
            entity_id: 8,
            entity: "catia:test:entity#8".to_owned(),
            class_name: Some("Example".to_owned()),
        },
    ] {
        let owned: crate::native::CatiaEntityReferenceWire = reference.clone().into();
        assert_eq!(
            json::to_vec(&reference).expect("borrowed reference JSON"),
            json::to_vec(&owned).expect("owned reference JSON")
        );
    }
}

#[test]
fn entity_reference_retained_limit_refuses_json_record() {
    let reference = crate::native::CatiaEntityReference::Resolved {
        entity_id: 8,
        entity: "catia:test:entity#8".to_owned(),
        class_name: Some("Example".to_owned()),
    };

    let record = crate::test_support::IdentifiedRecord {
        id: "catia:test:entity-reference#0",
        value: &reference,
    };
    let arena_name = "entity_references";
    let json_len = json::to_vec(&record).expect("reference JSON").len();
    crate::test_support::assert_retained_limit_refuses(arena_name, &record, json_len);
    crate::test_support::with_service_context(|ctx| {
        crate::test_support::store_record(ctx, arena_name, &record);
    });
}

fn signature_cohort() -> crate::native::CatiaReferenceSignatureCohort {
    crate::native::CatiaReferenceSignatureCohort {
        references: crate::entity_table::ConsecutiveReferences::new(3).expect("two references"),
        id: "catia:test:cohort#0".to_owned(),
        parent: "catia:test:graph#0".to_owned(),
        ordinal: 0,
        first_entity: crate::native::CatiaEntityReference::Resolved {
            entity_id: 3,
            entity: "catia:test:entity#3".to_owned(),
            class_name: None,
        },
        second_entity: crate::native::CatiaEntityReference::Unresolved { entity_id: 4 },
        schema_selection: None,
        members: vec!["catia:test:member#0".to_owned()],
    }
}

#[test]
fn signature_cohort_borrowed_wire_preserves_json_bytes() {
    let cohort = signature_cohort();
    let owned: crate::native::CatiaReferenceSignatureCohortWire = cohort.clone().into();
    assert_eq!(
        json::to_vec(&cohort).expect("borrowed cohort JSON"),
        json::to_vec(&owned).expect("owned cohort JSON")
    );
}

#[test]
fn signature_cohort_retained_limit_refuses_json_record() {
    let cohort = signature_cohort();
    let arena_name = "reference_signature_cohorts";
    let json_len = json::to_vec(&cohort).expect("cohort JSON").len();
    crate::test_support::assert_retained_limit_refuses(arena_name, &cohort, json_len);
    crate::test_support::with_service_context(|ctx| {
        crate::test_support::store_record(ctx, arena_name, &cohort);
    });
}

fn object_record_reference() -> crate::native::CatiaObjectRecordReference {
    crate::native::CatiaObjectRecordReference::from_parts(
        9,
        12,
        crate::native::CatiaObjectRecordReferenceSource::Field,
        false,
        Some("catia:test:record#9".to_owned()),
        Some("catia:test:design#0".to_owned()),
    )
}

#[test]
fn object_record_reference_borrowed_wire_preserves_json_bytes() {
    let reference = object_record_reference();
    let owned: crate::native::CatiaObjectRecordReferenceWire = reference.clone().into();
    assert_eq!(
        json::to_vec(&reference).expect("borrowed record reference JSON"),
        json::to_vec(&owned).expect("owned record reference JSON")
    );
}

#[test]
fn object_record_reference_retained_limit_refuses_json_record() {
    let reference = object_record_reference();

    let record = crate::test_support::IdentifiedRecord {
        id: "catia:test:record-reference#0",
        value: &reference,
    };
    let arena_name = "object_record_references";
    let json_len = json::to_vec(&record).expect("record reference JSON").len();
    crate::test_support::assert_retained_limit_refuses(arena_name, &record, json_len);
    crate::test_support::with_service_context(|ctx| {
        crate::test_support::store_record(ctx, arena_name, &record);
    });
}

#[test]
fn e5_edge_wire_views_keep_null_unresolved_and_allocation_fields() {
    let mut bytes = Vec::new();
    crate::test_support::test_e5::append_e5_record(
        &mut bytes,
        0xff,
        7,
        &[0x85, 0x80, 0x8a, 0x90, 0x8e, 0x8f, 0x22],
    );
    let native = crate::native::CatiaNative::decode(&bytes);
    let mut borrowed = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut borrowed)
        .expect("store borrowed source operands");
    let mut owned = cadmpeg_ir::NativeNamespace::default();
    native
        .clone()
        .store_owned(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut owned,
        )
        .expect("store owned source operands");
    assert_eq!(borrowed, owned);
    assert_eq!(
        crate::native::CatiaNative::load(&owned).expect("load source operands"),
        native
    );
    let rows: Vec<serde_json::Value> = owned.arena_as("e5_edges").expect("typed wire view");
    assert_eq!(
        rows,
        [cadmpeg_core::json!({
            "id":"catia:e5:edge-use#0", "byte_offset":0, "byte_len":20,
            "record_id":7, "object_references":[0,10,16,14,15],
            "allocation_terminal":{"raw_byte":34,"value":8,"encoding":"selector2"}
        })]
    );
}
