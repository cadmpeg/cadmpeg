// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;

#[test]
fn null_locus_native_retained_limit_refuses_before_owned_wire_conversion() {
    use crate::records::dimension_null_locus_wire::{Wire, OWNED_WIRE_CONVERSIONS};
    use crate::records::dimensions::DesignDimensionLocusPair;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};

    let pair: DesignDimensionLocusPair = serde_json::from_str(
        r#"{"id":"f3d:test:dimension-locus-pair#0","companion_record_index":1,"governing_companion_record_index":2,"byte_offset":10,"class_tag":"274","record_index":3,"frame_length":80,"first_geometry_record_index":0,"first_geometry_reference_offset":35,"first_role":0,"first_role_offset":45,"second_geometry_record_index":41,"second_geometry_reference_offset":50,"second_role":1,"second_role_offset":60,"paired_class_tag":"273","paired_byte_offset":90}"#,
    )
    .unwrap();
    let record_bytes = json::to_vec(&Wire::from(&pair)).unwrap().len();
    let native = super::F3dNative {
        design_dimension_null_locus_pairs: vec![pair].try_into().unwrap(),
        ..super::F3dNative::default()
    };
    let name = "design_dimension_null_locus_pairs";
    let retained_limit = u64::try_from(record_bytes - 1).unwrap();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_retained_bytes = retained_limit;
    let (limited, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    OWNED_WIRE_CONVERSIONS.with(|count| count.set(0));
    let error = native.store(&limited, &mut namespace).unwrap_err();
    assert_eq!(OWNED_WIRE_CONVERSIONS.with(std::cell::Cell::get), 0);
    assert!(namespace.arenas().values().all(Vec::is_empty));
    let cadmpeg_core::CodecError::ResourceLimit(first) = cadmpeg_core::CodecError::from(error)
    else {
        panic!("native storage refusal");
    };
    assert_eq!(first.dimension, ResourceDimension::RetainedBytes);
    assert_eq!(first.limit, retained_limit);
    assert_eq!(first.operation, "serialize native record");
    assert_eq!(limited.resource_refusal(), Some(first));
    namespace.arenas_mut().clear();
    native
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut namespace,
        )
        .unwrap();
    assert_eq!(namespace.arenas()[name].len(), 1);
}

#[test]
fn native_load_refuses_orphan_history_row_with_child_and_parent() {
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    crate::native::F3dNative::default()
        .store(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut namespace,
        )
        .unwrap();
    let board = crate::history_records::AsmBulletinBoard {
        id: "f3d:native:bulletin#1".into(),
        parent: "f3d:native:missing-state#1".into(),
        byte_offset: 0,
        owner_ref: 0,
        number: 0,
        changes: Vec::new(),
    };
    namespace.arenas_mut().insert(
        cadmpeg_core::nonblank_literal!("asm_bulletin_boards"),
        cadmpeg_ir::native::arena_from(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            [Ok::<_, cadmpeg_ir::NativeConvertError>(board)],
        )
        .unwrap(),
    );
    let error = crate::native::F3dNative::load_inner(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &namespace,
    )
    .unwrap_err();
    let message = error.to_string();
    assert!(message.contains("f3d:native:bulletin#1"));
    assert!(message.contains("f3d:native:missing-state#1"));
}

#[test]
fn native_load_refuses_a_state_that_two_histories_can_own() {
    use crate::history_records::{AsmDeltaState, AsmHistory};

    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let state = AsmDeltaState {
        id: "f3d:native:state#1".into(),
        parent: "f3d:native:history#1".into(),
        byte_offset: 0,
        state_id: 1,
        version_flag: 0,
        state_flag: 0,
        previous_ref: None,
        next_ref: None,
        node_index: 0,
        partner_ref: None,
        owner_ref: 0,
        bulletin_boards: Vec::new(),
        records: Vec::new(),
        transition: None,
    };
    let history = |states| AsmHistory::new("f3d:native:history#1".into(), 0, None, false, states);
    let native = crate::native::F3dNative {
        asm_histories: vec![history(vec![state]), history(Vec::new())],
        ..Default::default()
    };
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native.store(&ctx, &mut namespace).unwrap();
    let error = crate::native::F3dNative::load_inner(&ctx, &namespace).unwrap_err();
    assert!(
        matches!(error, cadmpeg_ir::NativeConvertError::InvalidOwner(_)),
        "{error}"
    );
}

#[test]
fn canonical_asm_change_and_history_record_fast_paths_match_serde() {
    use crate::history_records::{
        AsmEntityChange, AsmEntityChangeKind, AsmHistoryRecord, AsmHistoryRecordFraming,
    };
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let changes = [
        AsmEntityChange {
            id: "f3d:brep:change#0".to_owned().into(),
            parent: "f3d:brep:board#0".to_owned().into(),
            byte_offset: 42,
            kind: AsmEntityChangeKind::Insert { new: 7 },
        },
        AsmEntityChange {
            id: "f3d:brep:change#1".to_owned().into(),
            parent: "f3d:brep:board#0".to_owned().into(),
            byte_offset: 99,
            kind: AsmEntityChangeKind::Delete { old: -1 },
        },
        AsmEntityChange {
            id: "f3d:brep:change#2".to_owned().into(),
            parent: "f3d:brep:board#0".to_owned().into(),
            byte_offset: 123_456,
            kind: AsmEntityChangeKind::Update { old: 100, new: 12 },
        },
    ];
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    namespace
        .set_arena(&ctx, "asm_entity_changes", &changes)
        .unwrap();
    for (rec, change) in namespace.arenas()["asm_entity_changes"]
        .iter()
        .zip(&changes)
    {
        let json = json::to_string(rec).unwrap();
        let parsed = super::history::try_parse_canonical_asm_entity_change(&json).unwrap();
        assert_eq!(&parsed, change);
    }

    let records = [
        AsmHistoryRecord {
            id: "f3d:brep:rec#0".to_owned().into(),
            parent: "f3d:brep:state#0".to_owned().into(),
            revision_id: Some(15),
            byte_offset: 512,
            framing: AsmHistoryRecordFraming::Framed {
                index: 3,
                name: "face".to_owned(),
                entity_references: vec![1, -1, 42],
            },
            raw_bytes: vec![0x00, 0xab, 0xcd, 0xff].into(),
        },
        AsmHistoryRecord {
            id: "f3d:brep:rec#1".to_owned().into(),
            parent: "f3d:brep:state#0".to_owned().into(),
            revision_id: None,
            byte_offset: 0,
            framing: AsmHistoryRecordFraming::Framed {
                index: 0,
                name: "End-of-ASM-data".to_owned(),
                entity_references: Vec::new(),
            },
            raw_bytes: vec![0x11].into(),
        },
    ];
    namespace
        .set_arena(&ctx, "asm_history_records", &records)
        .unwrap();
    for (rec, record) in namespace.arenas()["asm_history_records"]
        .iter()
        .zip(&records)
    {
        let json = json::to_string(rec).unwrap();
        let parsed = super::history::try_parse_canonical_asm_history_record(&json).unwrap();
        assert_eq!(&parsed, record);
    }
}
