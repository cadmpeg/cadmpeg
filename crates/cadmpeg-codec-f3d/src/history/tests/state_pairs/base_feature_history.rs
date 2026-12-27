// SPDX-License-Identifier: Apache-2.0
//! Scope history binding through the body entity suffixes of a Base Feature.

use crate::history::scope_histories::{bind_scope_histories, named_by_stored_data};
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::{AsmDeltaState, AsmHistoricalTopology};

#[test]
fn ambiguous_base_feature_histories_use_the_blob_of_its_body_entity_suffix() {
    use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };

    let state = |history: &str, state_id: i64, previous_state_id: Option<i64>| {
        (
            AsmDeltaState {
                id: format!("{history}:asm-delta-state#{state_id}"),
                parent: history.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: previous_state_id,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )
    };
    let history = |source: &str| {
        let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
        crate::test_support::history::history(
            id.clone(),
            0,
            None,
            false,
            vec![state(&id, 4, Some(3)), state(&id, 3, None)],
        )
    };
    let histories = [history("first"), history("second")];
    let stream = "f3d:Design/BulkStream.dat";
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#100"),
        DesignFeatureKind::BaseFeature,
        100,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(4);
            draft.previous_history_state_id = Some(3);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let DesignScopePayloadMut::BaseFeature(slot) = scope.payload_mut() else {
        panic!("Base Feature payload");
    };
    *slot = Some(
        json::from_value(cadmpeg_core::json!({
            "body_entity_fields": ["000000000000"],
            "body_entity_suffix_offsets": [24],
            "body_entity_suffixes": [80],
            "body_reference_fields": ["000000000000"],
            "body_reference_record_offsets": [39],
            "body_reference_records": [90],
            "metadata_field": "000000000000",
            "metadata_record": 104,
            "metadata_record_offset": 81,
            "repeated_reference_fields": ["000000000000"],
            "result_fields": ["000000000000"],
            "result_record_offsets": [100],
            "result_records": [108]
        }))
        .unwrap(),
    );
    let binding = |entity_suffix, source: &str| {
        DesignBodyBinding::try_from(cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
            id: format!("{stream}:design-body-binding#0"),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 1,
            asm_body_key_offset: 0,
            entity_suffix,
            entity_suffix_offset: 8,
            blob_name: format!("BREP.{source}.smbh"),
            blob_name_offset: 16,
            state: cadmpeg_f3d_native::records::bodies::DesignBodyBindingState {
                component_owner: None,
                component_owner_unresolved: false,
                history_only: true,
                selector_ordinal: false,
                consumers: Vec::new(),
                body: None,
            },
        })
        .unwrap()
    };
    let bind = |bindings: &[DesignBodyBinding]| {
        bind_scope_histories(
            std::slice::from_ref(&scope),
            bindings,
            &[],
            Default::default(),
            &histories,
            &[],
            &mut Vec::new(),
        )
    };
    assert_eq!(bind(&[binding(80, "second")])[&scope.id], histories[1].id);
    for (suffix, named) in [(80, Some(&histories[1].id)), (90, None)] {
        let bodies = [binding(suffix, "second")];
        let found = named_by_stored_data(std::slice::from_ref(&scope), &bodies, &histories);
        assert_eq!(found.get(&scope.id), named, "{suffix}");
    }
    assert!(!bind(&[binding(90, "second")]).contains_key(&scope.id));
    // Equal pairs of one suffix are one pair (f3d.md §3).
    let repeated = [binding(80, "second"), binding(80, "second")];
    assert_eq!(bind(&repeated)[&scope.id], histories[1].id);
    let contradictory = [binding(80, "second"), binding(80, "first")];
    assert!(!bind(&contradictory).contains_key(&scope.id));

    let DesignScopePayloadMut::BaseFeature(slot) = scope.payload_mut() else {
        panic!("Base Feature payload");
    };
    *slot = Some(
        json::from_value(cadmpeg_core::json!({
            "body_entity_fields": ["000000000000", "000000000000"],
            "body_entity_suffix_offsets": [24, 32],
            "body_entity_suffixes": [80, 81],
            "body_reference_fields": ["000000000000", "000000000000"],
            "body_reference_record_offsets": [39, 47],
            "body_reference_records": [90, 91],
            "metadata_field": "000000000000",
            "metadata_record": 104,
            "metadata_record_offset": 81,
            "repeated_reference_fields": ["000000000000", "000000000000"],
            "result_fields": ["000000000000", "000000000000"],
            "result_record_offsets": [100, 108],
            "result_records": [108, 109]
        }))
        .unwrap(),
    );
    let partial_bound = bind_scope_histories(
        std::slice::from_ref(&scope),
        &[binding(80, "second")],
        &[],
        Default::default(),
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert!(!partial_bound.contains_key(&scope.id));
    let both_bound = bind_scope_histories(
        std::slice::from_ref(&scope),
        &[binding(80, "second"), binding(81, "second")],
        &[],
        Default::default(),
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(both_bound[&scope.id], histories[1].id);
}

#[test]
fn a_base_feature_reads_the_history_of_its_stored_body_before_a_later_suffix() {
    use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };

    let state = |history: &str, state_id: i64, previous_state_id: Option<i64>| {
        (
            AsmDeltaState {
                id: format!("{history}:asm-delta-state#{state_id}"),
                parent: history.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: previous_state_id,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )
    };
    let history = |source: &str| {
        let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
        crate::test_support::history::history(
            id.clone(),
            0,
            None,
            false,
            vec![state(&id, 4, Some(3)), state(&id, 3, None)],
        )
    };
    let histories = [history("first"), history("second")];
    let stream = "f3d:Design/BulkStream.dat";
    let base_scope = |record_index: u32, suffix: u64| {
        let mut scope = DesignParameterScope::try_empty(
            &format!("{stream}:design-parameter-scope#{record_index}"),
            DesignFeatureKind::BaseFeature,
            record_index,
        )
        .unwrap();
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(4);
                draft.previous_history_state_id = Some(3);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let DesignScopePayloadMut::BaseFeature(slot) = scope.payload_mut() else {
            panic!("Base Feature payload");
        };
        *slot = Some(
            json::from_value(cadmpeg_core::json!({
                "body_entity_fields": ["000000000000"],
                "body_entity_suffix_offsets": [24],
                "body_entity_suffixes": [suffix],
                "body_reference_fields": ["000000000000"],
                "body_reference_record_offsets": [39],
                "body_reference_records": [u64::from(record_index) - 10],
                "metadata_field": "000000000000",
                "metadata_record": u64::from(record_index) + 4,
                "metadata_record_offset": 81,
                "repeated_reference_fields": ["000000000000"],
                "result_fields": ["000000000000"],
                "result_record_offsets": [100],
                "result_records": [u64::from(record_index) + 8]
            }))
            .unwrap(),
        );
        scope
    };
    let binding = |entity_suffix, source: &str| {
        DesignBodyBinding::try_from(cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
            id: format!("{stream}:design-body-binding#0"),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 1,
            asm_body_key_offset: 0,
            entity_suffix,
            entity_suffix_offset: 8,
            blob_name: format!("BREP.{source}.smbh"),
            blob_name_offset: 16,
            state: cadmpeg_f3d_native::records::bodies::DesignBodyBindingState {
                component_owner: None,
                component_owner_unresolved: false,
                history_only: true,
                selector_ordinal: false,
                consumers: Vec::new(),
                body: None,
            },
        })
        .unwrap()
    };
    let earlier = base_scope(100, 80);
    let later = base_scope(200, 150);
    let bound = bind_scope_histories(
        &[earlier.clone(), later.clone()],
        &[binding(80, "second"), binding(150, "first")],
        &[],
        Default::default(),
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(bound[&earlier.id], histories[1].id);
    assert_eq!(bound[&later.id], histories[0].id);

    let mut extrude = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#100"),
        DesignFeatureKind::Extrude,
        100,
    )
    .unwrap();
    extrude
        .try_edit(|draft| {
            draft.history_state_id = Some(4);
            draft.previous_history_state_id = Some(3);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let bound = bind_scope_histories(
        &[extrude.clone(), later],
        &[binding(120, "second"), binding(150, "first")],
        &[],
        Default::default(),
        &histories,
        &[],
        &mut Vec::new(),
    );
    assert_eq!(bound[&extrude.id], histories[1].id);
}

#[test]
fn ambiguous_combine_histories_use_the_blob_of_its_body_nodes() {
    use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;
    use cadmpeg_f3d_native::records::feature::combine::{
        BooleanKind, DesignCombineBodyNode, DesignCombineBodySelection, DesignCombineDestination,
        DesignCombineForm, DesignCombineOperation, DesignCombineTools,
    };
    use cadmpeg_f3d_native::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayloadMut,
    };

    let state = |history: &str, state_id: i64, previous_state_id: Option<i64>| {
        (
            AsmDeltaState {
                id: format!("{history}:asm-delta-state#{state_id}"),
                parent: history.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: previous_state_id,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology::default()),
            Vec::new(),
        )
    };
    let history = |source: &str| {
        let id = format!("f3d:asset/Breps.BlobParts/BREP.{source}.smbh:asm-history#1");
        crate::test_support::history::history(
            id.clone(),
            0,
            None,
            false,
            vec![state(&id, 4, Some(3)), state(&id, 3, None)],
        )
    };
    let histories = [history("first"), history("second")];
    let stream = "f3d:Design/BulkStream.dat";
    let mut scope = DesignParameterScope::try_empty(
        &format!("{stream}:design-parameter-scope#100"),
        DesignFeatureKind::Combine,
        100,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(4);
            draft.previous_history_state_id = Some(3);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let node = |record_index, body_entity_suffix| DesignCombineBodyNode {
        record_index,
        body_entity_suffix,
        creating_scope_record_index: 50,
    };
    let DesignScopePayloadMut::Combine(slot) = scope.payload_mut() else {
        panic!("Combine payload");
    };
    slot.operation = Some(DesignCombineOperation {
        form: DesignCombineForm::OperandLists,
        target_record_index: 101,
        target_body_node: Some(node(201, 80)),
        operation: BooleanKind::Join,
        operation_offset: 8,
        keep_tools: false,
        keep_tools_offset: 12,
        destination: DesignCombineDestination::TargetComponent,
        tools: DesignCombineTools {
            first: DesignCombineBodySelection {
                record_index: 102,
                external_identity: None,
                legacy_external_identity: None,
                body_node: Some(node(202, 81)),
            },
            additional: Vec::new(),
        },
        created_body_nodes: Vec::new(),
        consumed_body_nodes: Vec::new(),
    });
    let binding = |entity_suffix, source: &str| {
        DesignBodyBinding::try_from(cadmpeg_f3d_native::records::bodies::DesignBodyBindingWire {
            id: format!("{stream}:design-body-binding#0"),
            stream: "Design/BulkStream.dat".into(),
            pair_count: 1,
            pair_ordinal: 0,
            asm_body_key: 1,
            asm_body_key_offset: 0,
            entity_suffix,
            entity_suffix_offset: 8,
            blob_name: format!("BREP.{source}.smbh"),
            blob_name_offset: 16,
            state: cadmpeg_f3d_native::records::bodies::DesignBodyBindingState {
                component_owner: None,
                component_owner_unresolved: false,
                history_only: true,
                selector_ordinal: false,
                consumers: Vec::new(),
                body: None,
            },
        })
        .unwrap()
    };
    let bind = |bindings: &[DesignBodyBinding]| {
        bind_scope_histories(
            std::slice::from_ref(&scope),
            bindings,
            &[],
            Default::default(),
            &histories,
            &[],
            &mut Vec::new(),
        )
    };
    assert_eq!(
        bind(&[binding(80, "second"), binding(81, "second")])[&scope.id],
        histories[1].id
    );
    assert!(!bind(&[binding(80, "second"), binding(81, "first")]).contains_key(&scope.id));
    assert!(!bind(&[binding(80, "second")]).contains_key(&scope.id));
}
