// SPDX-License-Identifier: Apache-2.0
use crate::design::scope_members::{Operands, ScopeGroups};
use crate::history::profile_face_groups::bind_profile_face_group_cardinality;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::history_records::AsmDeltaState;
use cadmpeg_f3d_native::history_records::AsmEntityVersion;
use cadmpeg_f3d_native::history_records::AsmHistoricalCarrierBinding;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;

#[test]
fn nested_extrude_profile_uses_root_cardinality_and_member_order() {
    use crate::design::profiles::PlanarProfileRef;
    use cadmpeg_f3d_native::records::{
        feature::scope::DesignParameterScope,
        topology::{construction::DesignConstructionOperandGroup, face::DesignFaceOperand},
    };

    let group = |record_index, scope_reference_ordinal, members: Vec<u32>| {
        let member_offsets = (0..members.len())
            .map(|index| u64_from_index(index) * 11)
            .collect::<Vec<_>>();
        json::from_value::<DesignConstructionOperandGroup>(cadmpeg_core::json!({
            "id": format!(
                "f3d:Design/BulkStream.dat:design-construction-operand-group#{record_index}"
            ),
            "scope_record_index": 42,
            "scope_reference_ordinal": scope_reference_ordinal,
            "record_index": record_index,
            "byte_offset": 0,
            "class_tag": "267",
            "members": members,
            "member_offsets": member_offsets,
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role": 279_172_874_240_u64,
            "extrude_role": "profile",
            "role_offset": 0,
            "paired_class_tag": "260",
            "paired_byte_offset": 0
        }))
        .expect("profile group")
    };
    let paired_prefix = || {
        let mut prefix = vec![0; 10];
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&2u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.push(b'2');
        prefix.extend_from_slice(&[0; 4]);
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&305u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.push(b'3');
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix.extend_from_slice(&1u32.to_le_bytes());
        prefix.extend_from_slice(&305u32.to_le_bytes());
        prefix.extend_from_slice(&0u32.to_le_bytes());
        prefix
    };
    let face_operand = |record_index, group_record_index, scope_reference_ordinal| {
        let mut operand = json::from_value::<DesignFaceOperand>(cadmpeg_core::json!({
            "id": format!("f3d:Design/BulkStream.dat:design-face-operand#{record_index}"),
            "scope_record_index": 42,
            "scope_reference_ordinal": scope_reference_ordinal,
            "group_record_index": group_record_index,
            "group_member_ordinal": 0,
            "record_index": record_index,
            "byte_offset": 0,
            "class_tag": "297",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": record_index + 3,
            "recipe_record_byte_offset": 32,
            "recipe_id": format!("f3d:Design/BulkStream.dat:construction-recipe#{}", record_index + 3),
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "next_record_index": record_index + 4,
            "next_byte_offset": 160
        }))
        .expect("profile face operand");
        *operand.recipe_prefix_bytes = paired_prefix();
        operand.recipe_references =
            crate::design::decode::dimension_frames::decode_recipe_references(
                &operand.recipe_prefix_bytes,
                0,
            );
        operand
    };

    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#42",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        42,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members = {
                let reference_values: Vec<u32> = vec![100, 110, 111, 120, 121];
                let reference_offsets = (0..reference_values.len())
                    .map(|ordinal| 14 + 11 * u64_from_index(ordinal))
                    .collect();
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                    reference_values,
                    reference_offsets,
                    "reference_members",
                )
                .unwrap()
            };
            draft.reference_count_offset = *draft.reference_members.offsets().next().unwrap() - 5;
            draft.layout_fixture_frame();
        })
        .unwrap();
    let groups = vec![
        group(100, 0, vec![110, 120]),
        group(110, 1, vec![111]),
        group(120, 3, vec![121]),
    ];
    let mut operands = vec![face_operand(111, 110, 1), face_operand(121, 120, 3)];
    operands[0].candidate_faces =
        vec![
            cadmpeg_ir::ids::FaceId::mint(cadmpeg_f3d_native::ids::brep_entity_id(10))
                .expect("identity grammar"),
        ];
    operands[1].unreferenced_candidate_faces =
        vec![
            cadmpeg_ir::ids::FaceId::mint(cadmpeg_f3d_native::ids::brep_entity_id(11))
                .expect("identity grammar"),
        ];

    let roots = crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::face_resolve::extrude_profile_group_roots(
            decode_ctx,
            &scope,
            &ScopeGroups::of(&groups),
        )
    })
    .unwrap()
    .expect("valid profile hierarchy");
    assert_eq!(
        roots
            .iter()
            .map(|group| group.record_index)
            .collect::<Vec<_>>(),
        [100]
    );
    assert_eq!(
        crate::test_support::with_decode_context(|decode_ctx| {
            crate::design::face_resolve::extrude_profile_group_operand_indices(
                decode_ctx,
                roots[0],
                &ScopeGroups::of(&groups),
                &Operands::of(&operands),
            )
        })
        .unwrap()
        .expect("one leaf operand per root member"),
        [0, 1]
    );
    let mut repeated_child = groups.clone();
    let repeated_members = repeated_child[0]
        .members()
        .iter()
        .copied()
        .chain([cadmpeg_f3d_native::records::identity::Located {
            value: 110,
            offset: repeated_child[0].members().last().unwrap().offset + 11,
        }])
        .collect();
    repeated_child[0].try_set_members(repeated_members).unwrap();
    assert!(crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::face_resolve::extrude_profile_group_roots(
            decode_ctx,
            &scope,
            &ScopeGroups::of(&repeated_child),
        )
    })
    .unwrap()
    .is_none());

    let previous_topology = AsmHistoricalTopology {
        faces: vec![10, 11, 20].into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 1000,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 1001,
            },
            AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 2000,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };
    let state = |state_id, topology, next_ref| {
        (
            AsmDeltaState {
                id: format!("f3d:history:state#{state_id}"),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            topology,
            Vec::new(),
        )
    };
    let previous = state(1, Some(previous_topology), None);
    let current = state(
        2,
        Some(AsmHistoricalTopology {
            faces: vec![20].into(),
            ..Default::default()
        }),
        Some(1),
    );
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![previous, current],
    );
    let bound_history_id = history.id.clone();
    let mut unrelated_history = history.clone();
    unrelated_history.id = "f3d:other-history".into();
    crate::test_support::history::edit(&mut unrelated_history, 0, |topology, _| {
        topology.faces = vec![30, 31, 40].into();
    });
    let histories = vec![history, unrelated_history];
    let scope_histories =
        crate::test_support::history::drafted_histories([(scope.id.clone(), bound_history_id)]);

    let unbound = operands.clone();
    let mut sources = crate::history::fallback_face::Withdrawals::default();
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_profile_face_group_cardinality(
            decode_ctx,
            &mut operands,
            std::slice::from_ref(&scope),
            &groups,
            &histories,
            &scope_histories,
            &mut sources,
        )
    })
    .unwrap();
    assert_eq!(operands[0].resolved_face_slots, [10]);
    assert_eq!(operands[1].resolved_face_slots, [11]);
    let given =
        [(&operands[0], 10), (&operands[1], 11)].map(|(operand, face)| (operand.id.clone(), face));
    assert_eq!(sources.unnamed_faces, given.into_iter().collect());
    let profile = crate::test_support::with_decode_context(|decode_ctx| {
        crate::design::face_resolve::resolved_extrude_profile_face_group(
            decode_ctx,
            &scope,
            roots[0],
            &ScopeGroups::of(&groups),
            &Operands::of(&operands),
        )
    })
    .unwrap()
    .expect("resolved root profile");
    assert_eq!(
        profile,
        PlanarProfileRef::historical_faces(1, vec![10, 11], vec![groups[0].id.clone()]).unwrap()
    );

    let mut withdrawn = unbound.clone();
    let mut withdrawals = crate::history::fallback_face::Withdrawals::default();
    withdrawals.faces.insert(withdrawn[0].id.clone(), vec![10]);
    crate::test_support::with_decode_context(|decode_ctx| {
        bind_profile_face_group_cardinality(
            decode_ctx,
            &mut withdrawn,
            std::slice::from_ref(&scope),
            &groups,
            &histories,
            &scope_histories,
            &mut withdrawals,
        )
    })
    .unwrap();
    assert!(withdrawn[0].resolved_face_slots.is_empty());
    assert!(withdrawn[1].resolved_face_slots.is_empty());
    assert_eq!(withdrawals.losses.len(), 1);

    let mut previous_box = crate::test_support::history::box_topology();
    previous_box.face_surfaces = previous_box
        .faces
        .iter()
        .map(|face| AsmHistoricalCarrierBinding {
            entity: *face,
            carrier: face + 1000,
        })
        .collect();
    let current_box = AsmHistoricalTopology {
        faces: vec![30, 40, 50, 60].into(),
        ..AsmHistoricalTopology::default()
    };
    let box_histories = vec![crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![
            state(1, Some(previous_box), None),
            state(2, Some(current_box), Some(1)),
        ],
    )];
    let box_scope_histories = crate::test_support::history::drafted_histories([(
        scope.id.clone(),
        box_histories[0].id.clone(),
    )]);
    let carrier = |member: usize| {
        let mut operands = unbound.clone();
        operands[member].recipe_references = vec![
            crate::test_support::history::recipe_operand_reference(0, "2", 305, &[30]),
            crate::test_support::history::recipe_operand_reference(1, "3", 305, &[30]),
        ];
        let mut withdrawals = crate::history::fallback_face::Withdrawals::default();
        withdrawals
            .faces
            .insert(operands[member].id.clone(), vec![60]);
        crate::test_support::with_decode_context(|decode_ctx| {
            bind_profile_face_group_cardinality(
                decode_ctx,
                &mut operands,
                std::slice::from_ref(&scope),
                &groups,
                &box_histories,
                &box_scope_histories,
                &mut withdrawals,
            )
        })
        .unwrap();
        (
            operands
                .iter()
                .map(|operand| operand.resolved_face_slots.clone())
                .collect::<Vec<_>>(),
            withdrawals.losses.len(),
        )
    };
    assert_eq!(carrier(1), (vec![vec![], vec![]], 1));
    assert_eq!(carrier(0), (vec![vec![10], vec![20]], 1));
}

#[test]
fn profile_face_group_cardinality_emits_order_assumed_loss() {
    use cadmpeg_f3d_native::records::{
        feature::scope::DesignParameterScope,
        topology::{construction::DesignConstructionOperandGroup, face::DesignFaceOperand},
    };
    let group = |record_index, scope_reference_ordinal, members: Vec<u32>| {
        let member_offsets = (0..members.len())
            .map(|index| u64_from_index(index) * 11)
            .collect::<Vec<_>>();
        json::from_value::<DesignConstructionOperandGroup>(cadmpeg_core::json!({
            "id": format!(
                "f3d:Design/BulkStream.dat:design-construction-operand-group#{record_index}"
            ),
            "scope_record_index": 42,
            "scope_reference_ordinal": scope_reference_ordinal,
            "record_index": record_index,
            "byte_offset": 0,
            "class_tag": "267",
            "members": members,
            "member_offsets": member_offsets,
            "frame": {
                "member_count_offset": 0,
                "opaque_index": 1,
                "opaque_index_offset": 18,
                "opaque_scalar": 0.0,
                "opaque_scalar_offset": 22,
                "variant": false
            },
            "role": 279_172_874_240_u64,
            "extrude_role": "profile",
            "role_offset": 0,
            "paired_class_tag": "260",
            "paired_byte_offset": 0
        }))
        .unwrap()
    };
    let operand = |record_index, group_record_index, group_member_ordinal| {
        json::from_value::<DesignFaceOperand>(cadmpeg_core::json!({
            "id": format!("f3d:Design/BulkStream.dat:design-face-operand#{record_index}"),
            "scope_record_index": 42,
            "scope_reference_ordinal": 0,
            "group_record_index": group_record_index,
            "group_member_ordinal": group_member_ordinal,
            "record_index": record_index,
            "byte_offset": 0,
            "class_tag": "297",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": record_index + 3,
            "recipe_record_byte_offset": 32,
            "recipe_id": format!(
                "f3d:Design/BulkStream.dat:construction-recipe#{}",
                record_index + 3
            ),
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_kind": "bounded_face",
            "recipe_program_offset": 0,
            "recipe_program": [0],
            "recipe_node_offsets": [],
            "recipe_nodes": [],
            "next_record_index": record_index + 4,
            "next_byte_offset": 160
        }))
        .expect("profile face operand")
    };
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#42",
        cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind::Extrude,
        42,
    )
    .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.reference_members =
                cadmpeg_f3d_native::records::identity::ReferenceRun::from_columns(
                    vec![100, 110, 120],
                    vec![14, 25, 36],
                    "reference_members",
                )
                .unwrap();
            draft.reference_count_offset = 9;
            draft.layout_fixture_frame();
        })
        .unwrap();
    let groups = vec![group(100, 0, vec![110, 120])];
    let state = |state_id, topology, next_ref| {
        (
            AsmDeltaState {
                id: format!("f3d:history:state#{state_id}"),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            topology,
            Vec::new(),
        )
    };
    let previous_topology = AsmHistoricalTopology {
        faces: vec![10, 11, 20].into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 100,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 100,
            },
            AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 200,
            },
        ]
        .into(),
        ..Default::default()
    };
    let order = crate::loss::F3dLossCode::FeatureExtrudeProfileFaceOrderAssumed.kind();
    for (kept, deleted) in [(&[20][..], &[10, 11][..]), (&[11, 20], &[10])] {
        let mut operands = [operand(110, 100, 0), operand(120, 100, 1)];
        let mut previous = state(1, Some(previous_topology.clone()), None);
        let mut current = state(
            2,
            Some(AsmHistoricalTopology {
                faces: kept.to_vec().into(),
                ..Default::default()
            }),
            Some(1),
        );
        for (state, record_ref) in [(&mut previous, 1), (&mut current, 2)] {
            state.2 = vec![AsmEntityVersion {
                entity_ref: 11,
                record_ref,
            }];
        }
        let history = crate::test_support::history::history(
            "f3d:history".into(),
            0,
            None,
            false,
            vec![previous, current],
        );
        let scope_histories = crate::test_support::history::drafted_histories([(
            scope.id.clone(),
            history.id.clone(),
        )]);
        let mut withdrawals = crate::history::fallback_face::Withdrawals::default();
        crate::test_support::with_decode_context(|decode_ctx| {
            bind_profile_face_group_cardinality(
                decode_ctx,
                &mut operands,
                std::slice::from_ref(&scope),
                &groups,
                std::slice::from_ref(&history),
                &scope_histories,
                &mut withdrawals,
            )
        })
        .unwrap();
        assert_eq!(operands[0].resolved_face_slots, [10]);
        assert_eq!(operands[1].resolved_face_slots, [11]);
        assert!(
            withdrawals.losses.iter().any(|loss| loss.code == order),
            "expected {order:?}, got {:?}",
            withdrawals.losses
        );
        let given = operands
            .iter()
            .zip([10, 11])
            .filter(|(_, face)| deleted.contains(face))
            .map(|(operand, face)| (operand.id.clone(), face));
        assert_eq!(withdrawals.unnamed_faces, given.collect());
    }
}
