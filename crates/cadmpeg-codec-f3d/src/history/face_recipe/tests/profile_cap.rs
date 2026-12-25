// SPDX-License-Identifier: Apache-2.0
use crate::test_support::history::cylinder_topology;
use crate::test_support::history::four_face_bounded_operand;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::topology::face::{DesignFaceOperand, DesignFaceRecipeNode};
fn cap_operand(cap: i64, wall: i64) -> DesignFaceOperand {
    let mut operand = four_face_bounded_operand();
    operand.recipe_references.truncate(2);
    for (reference, face) in operand.recipe_references.iter_mut().zip([cap, wall]) {
        reference.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(face)];
    }
    operand.candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(wall)];
    operand.preceding_candidate_faces = operand.candidate_faces.clone();
    operand.changed_candidate_faces = operand.candidate_faces.clone();
    let fields = [1, -1, 0, -1, 1, -1, 2, 1, -1, 0, -1, 0, 0, -1];
    let structure = crate::test_support::with_decode_context(|ctx| {
        crate::design::decode::operands::recipe_structure::face_recipe_structure(ctx, &fields)
            .unwrap()
            .unwrap()
    });
    let mut program = vec![-1, -1, 2];
    program.extend(fields);
    operand.recipe_program = vec![0, -1, 1];
    operand.recipe_program.extend(&program);
    operand.recipe_nodes = vec![DesignFaceRecipeNode {
        byte_offset: 12,
        end_byte_offset: 80,
        program,
        recipe_structure: Some(structure),
    }];
    operand
}
#[test]
fn extrude_history_binding_replaces_changed_wall_with_selected_cap() {
    use crate::history::binding_histories::BindingHistories;
    use crate::history::face_operand_history::bind_face_operand_history_candidates;
    use cadmpeg_f3d_native::history_records::{
        AsmDeltaState, AsmEntityVersion, AsmHistoricalPersistentSubentityTag,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use std::collections::HashMap;

    let mut operand = cap_operand(42, 9);
    let mut preceding = cylinder_topology(42, 9, 13);
    for (reference, face) in operand.recipe_references.iter_mut().zip([42, 9]) {
        reference.design_reference += 401;
        preceding
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: face,
                selector: 1,
                token: reference.token.as_str().into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![reference.design_reference].into(),
                ordinal: 0,
            });
    }
    let state = |state_id, mut topology: AsmHistoricalTopology, versions| {
        topology.faces.sort_unstable();
        topology.face_loops.sort_by_key(|row| row.owner_ref);
        topology
            .persistent_subentity_tags
            .sort_by_key(|row| row.entity_ref);
        (
            AsmDeltaState {
                id: format!("f3d:test:state#{state_id}"),
                parent: "f3d:test:history".into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(topology),
            versions,
        )
    };
    let versions = |wall_record| {
        [
            AsmEntityVersion {
                entity_ref: 9,
                record_ref: wall_record,
            },
            AsmEntityVersion {
                entity_ref: 13,
                record_ref: 13,
            },
        ]
        .to_vec()
    };
    let mut preceding_versions = versions(9);
    preceding_versions.push(AsmEntityVersion {
        entity_ref: 42,
        record_ref: 42,
    });
    let mut result_versions = versions(90);
    result_versions.push(AsmEntityVersion {
        entity_ref: 7,
        record_ref: 7,
    });
    let history = crate::test_support::history::history(
        "f3d:test:history".into(),
        0,
        None,
        false,
        vec![
            state(47, cylinder_topology(7, 9, 13), result_versions),
            state(45, preceding, preceding_versions),
        ],
    );
    let transition = history.states()[0].transition.as_ref().unwrap();
    assert_eq!(transition.topology.faces.deleted, [42]);
    assert_eq!(transition.topology.faces.updated, [9]);
    let mut scope =
        DesignParameterScope::try_empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10)
            .unwrap();
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(47);
            draft.previous_history_state_id = Some(45);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut operands = vec![operand];
    crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            &[scope],
            &[],
            &[],
            BindingHistories::Shared(&[history]),
            &HashMap::new(),
        )
    })
    .unwrap();
    assert_eq!(
        operands[0].preceding_candidate_faces,
        [cadmpeg_f3d_native::ids::brep_face_id(9)]
    );
    assert_eq!(
        operands[0].changed_candidate_faces,
        [cadmpeg_f3d_native::ids::brep_face_id(9)]
    );
    assert_eq!(operands[0].resolved_face_slots, [42]);
}
