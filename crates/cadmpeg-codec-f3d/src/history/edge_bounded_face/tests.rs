// SPDX-License-Identifier: Apache-2.0
use super::unique_edge_bounded_face;
use crate::history::topology_cache::TopologyQueryCache;
use cadmpeg_f3d_native::history_records::AsmHistoricalTopology;
use cadmpeg_f3d_native::records::dimensions::DesignRecipeReference;
use cadmpeg_f3d_native::records::topology::face::DesignFaceOperand;

const WALL: i64 = 9;
const FAR_CAP: i64 = 13;
const NEAR_CAP: i64 = 42;
const NEAR_EDGE: i64 = 10;

fn reference(face: Option<i64>, edge: Option<i64>) -> DesignRecipeReference {
    DesignRecipeReference {
        candidate_edges: edge
            .map(|edge| {
                cadmpeg_ir::ids::EdgeId::compose(
                    &cadmpeg_ir::identity_namespace!("f3d", "brep", "entity"),
                    edge,
                )
            })
            .into_iter()
            .collect(),
        ..crate::test_support::history::unlocated_recipe_reference(
            1,
            &format!("t{}", face.or(edge).unwrap_or_default()),
            303,
            face.as_slice(),
        )
    }
}

fn operand(cap: i64, edge: i64, wall: i64, fallback: i64) -> DesignFaceOperand {
    let mut operand = crate::test_support::history::face_operand_21(2, &[0, -1, 1, 1, -1, 2]);
    operand.recipe_references = vec![
        reference(Some(cap), None),
        reference(None, Some(edge)),
        reference(Some(wall), None),
    ];
    operand.candidate_faces = [wall, FAR_CAP, NEAR_CAP]
        .into_iter()
        .map(cadmpeg_f3d_native::ids::brep_face_id)
        .collect();
    operand.unreferenced_candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(fallback)];
    operand.preceding_candidate_faces = vec![cadmpeg_f3d_native::ids::brep_face_id(fallback)];
    operand
}

fn fallback_of(operand: &DesignFaceOperand) -> Vec<i64> {
    operand
        .preceding_candidate_faces
        .iter()
        .filter_map(|face| crate::history::body_closures::stable_ref(face.as_str()))
        .collect()
}

#[test]
fn a_fallback_face_on_a_named_edge_is_kept() {
    let topology = crate::test_support::history::cylinder_topology(NEAR_CAP, WALL, FAR_CAP);
    let mut queries = TopologyQueryCache::default();
    let operand = operand(NEAR_CAP, NEAR_EDGE, WALL, NEAR_CAP);
    assert_eq!(
        unique_edge_bounded_face(&operand, &fallback_of(&operand), &topology, &mut queries),
        None
    );
    let operand = self::operand(NEAR_CAP, NEAR_EDGE, WALL, WALL);
    assert_eq!(
        unique_edge_bounded_face(&operand, &fallback_of(&operand), &topology, &mut queries),
        None
    );
}

#[test]
fn the_edge_bounded_face_wins_over_a_first_reference_face_on_the_named_edge() {
    let (operand, _) = bound_start(WALL, NEAR_CAP, false);
    assert_eq!(operand.resolved_face_slots, [NEAR_CAP]);
    assert_eq!(
        operand.preceding_candidate_faces,
        [cadmpeg_f3d_native::ids::brep_face_id(NEAR_CAP)]
    );
}

fn bound_start(
    first: i64,
    support: i64,
    touching: bool,
) -> (DesignFaceOperand, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use crate::history::face_operand_history::bind_face_operand_history_candidates;
    use cadmpeg_f3d_native::history_records::{
        AsmDeltaState, AsmEntityVersion, AsmHistoricalPersistentSubentityTag,
    };
    use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;
    use std::collections::HashMap;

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
    let versions = |with_new_face: bool| {
        let mut faces = vec![WALL, FAR_CAP, NEAR_CAP];
        if with_new_face {
            faces.push(77);
        }
        faces
            .into_iter()
            .map(|entity_ref| AsmEntityVersion {
                entity_ref,
                record_ref: entity_ref,
            })
            .collect::<Vec<_>>()
    };
    let mut preceding = crate::test_support::history::cylinder_topology(NEAR_CAP, WALL, FAR_CAP);
    if touching {
        preceding.edge_vertices[1].start_vertex = 1;
        preceding.edge_vertices[1].end_vertex = 1;
    }
    let recipe = operand(first, NEAR_EDGE, support, FAR_CAP);
    for (reference, (kind, slot)) in recipe.recipe_references.iter().zip([
        (AsmHistoricalEntityKind::Face, first),
        (AsmHistoricalEntityKind::Edge, NEAR_EDGE),
        (AsmHistoricalEntityKind::Face, support),
    ]) {
        preceding
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: kind,
                entity_ref: slot,
                selector: reference.selector,
                token: reference.token.as_str().into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![reference.design_reference].into(),
                ordinal: 0,
            });
    }
    let mut after = crate::test_support::history::cylinder_topology(NEAR_CAP, WALL, FAR_CAP);
    after.faces.push(77);
    let history = crate::test_support::history::history(
        "f3d:test:history".into(),
        0,
        None,
        false,
        vec![
            state(47, after, versions(true)),
            state(45, preceding, versions(false)),
        ],
    );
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
    let group = cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:construction-group#20", "scope_record_index": 10,
        "scope_reference_ordinal": 2, "record_index": 20, "byte_offset": 0, "class_tag": "338",
        "members": [21], "member_offsets": [0],
        "frame": {
            "member_count_offset": 0, "auxiliary_record_indices": [],
            "auxiliary_record_offsets": [], "auxiliary_paths": [],
            "trailing_record_indices": [], "trailing_record_offsets": [],
            "trailing_transforms": [], "trailing_dual_transforms": [], "trailing_flags": [],
            "opaque_index": 1, "opaque_index_offset": 18, "opaque_scalar": 0.0,
            "opaque_scalar_offset": 22, "variant": false
        },
        "role": cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole::FACES.raw(),
        "extrude_role": "faces", "extrude_face_role": "start", "role_offset": 0,
        "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap();
    let mut operands = vec![recipe];
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_face_operand_history_candidates(
            ctx,
            &mut operands,
            &[scope],
            &[group],
            &[],
            &[history],
            &HashMap::new(),
        )
    })
    .unwrap();
    (operands.remove(0), losses)
}

#[test]
fn incomplete_boundary_rows_refuse_selection_and_fallback() {
    // Selected face has two loops; loop 1 matches NEAR_EDGE, loop 2 has no loop_coedges row.
    let mut selected_incomplete =
        crate::test_support::history::cylinder_topology(NEAR_CAP, WALL, FAR_CAP);
    selected_incomplete.loops.push(999);
    selected_incomplete.loops.sort_unstable();
    let row = selected_incomplete
        .face_loops
        .iter_mut()
        .find(|row| row.owner_ref == NEAR_CAP)
        .expect("cap face_loops row");
    row.member_refs.push(999);
    let mut queries = TopologyQueryCache::default();
    let op = operand(NEAR_CAP, NEAR_EDGE, WALL, FAR_CAP);
    assert_eq!(
        unique_edge_bounded_face(&op, &[FAR_CAP], &selected_incomplete, &mut queries),
        None
    );

    // Fallback face has two loops; loop 1 has no NEAR_EDGE, loop 2 has no loop_coedges row.
    let mut fallback_incomplete =
        crate::test_support::history::cylinder_topology(NEAR_CAP, WALL, FAR_CAP);
    fallback_incomplete.loops.push(888);
    fallback_incomplete.loops.sort_unstable();
    let row = fallback_incomplete
        .face_loops
        .iter_mut()
        .find(|row| row.owner_ref == FAR_CAP)
        .expect("far cap face_loops row");
    row.member_refs.push(888);
    let mut queries = TopologyQueryCache::default();
    assert_eq!(
        unique_edge_bounded_face(&op, &[FAR_CAP], &fallback_incomplete, &mut queries),
        None
    );
}
