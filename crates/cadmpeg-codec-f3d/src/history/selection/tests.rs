// SPDX-License-Identifier: Apache-2.0
use super::bind_face_selection;
use crate::design::face_resolve::FaceSelection;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::face::DesignFaceOperand;

fn group(face_role: &str) -> DesignConstructionOperandGroup {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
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
        "role": crate::records::topology::extrude_selection::DesignOperandRole::FACES.raw(),
        "extrude_role": "faces", "extrude_face_role": face_role, "role_offset": 0,
        "paired_class_tag": "261", "paired_byte_offset": 0
    }))
    .unwrap()
}

fn operand() -> DesignFaceOperand {
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
        "id": "f3d:test:face-operand#21", "scope_record_index": 10, "scope_reference_ordinal": 2,
        "group_record_index": 20, "group_member_ordinal": 0, "record_index": 21, "byte_offset": 0,
        "class_tag": "282", "paired_byte_offset": 12, "paired_class_tag": "259",
        "recipe_record_index": 24, "recipe_record_byte_offset": 24, "recipe_id": "f3d:test:recipe#22",
        "recipe_prefix_offset": 35, "recipe_prefix_bytes": "", "recipe_references": [],
        "recipe_kind": "bounded_face", "recipe_program_offset": 0, "recipe_program": [0, -1, 1],
        "recipe_node_offsets": [], "recipe_nodes": [], "next_record_index": 23, "next_byte_offset": 36
    }))
    .unwrap()
}

fn bind(group: &DesignConstructionOperandGroup, operand: &DesignFaceOperand) -> FaceSelection {
    let scope = DesignParameterScope::empty("f3d:test:scope#10", DesignFeatureKind::Extrude, 10);
    let mut selection = FaceSelection::Native(group.id.clone());
    bind_face_selection(
        &mut selection,
        &scope,
        std::slice::from_ref(group),
        std::slice::from_ref(operand),
        &[],
    );
    selection
}

fn faces(selection: &FaceSelection) -> Option<Vec<String>> {
    match selection {
        FaceSelection::Resolved { faces, .. } => {
            Some(faces.iter().map(|face| face.as_str().to_owned()).collect())
        }
        _ => None,
    }
}

#[test]
fn a_start_face_without_a_candidate_binds_the_resolved_slot() {
    let group = group("start");
    let mut operand = operand();
    assert_eq!(
        bind(&group, &operand),
        FaceSelection::Native(group.id.clone())
    );
    operand.resolved_face_slots = vec![107];
    assert_eq!(
        faces(&bind(&group, &operand)),
        Some(vec![crate::ids::brep_face_id(107).as_str().to_owned()])
    );
}

#[test]
fn a_start_face_candidate_lane_wins_over_the_resolved_slot() {
    let group = group("start");
    let mut operand = operand();
    operand.candidate_faces = vec![crate::ids::brep_face_id(5)];
    operand.preceding_candidate_faces = vec![crate::ids::brep_face_id(5)];
    operand.resolved_face_slots = vec![107];
    assert_eq!(
        faces(&bind(&group, &operand)),
        Some(vec![crate::ids::brep_face_id(5).as_str().to_owned()])
    );
}

#[test]
fn shared_loops_and_coedges_preserve_face_ambiguity() {
    use super::AsmHistoricalEntityKind::{Coedge, Face, Loop, Pcurve, Surface};
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalOptionalCarrierBinding, AsmHistoricalRelation,
        AsmHistoricalTopology,
    };
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let topology = AsmHistoricalTopology {
        face_loops: vec![relation(1, vec![10, 11, 12]), relation(2, vec![12, 13])],
        loop_coedges: vec![
            relation(10, vec![20, 21]),
            relation(11, vec![20]),
            relation(12, vec![22]),
            relation(13, vec![21]),
        ],
        coedge_pcurves: vec![
            AsmHistoricalOptionalCarrierBinding {
                entity: 20,
                carrier: Some(30),
            },
            AsmHistoricalOptionalCarrierBinding {
                entity: 21,
                carrier: Some(31),
            },
        ],
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 1,
                carrier: 40,
            },
            AsmHistoricalCarrierBinding {
                entity: 2,
                carrier: 40,
            },
        ],
        ..Default::default()
    };
    let queries = super::FastSet::from_iter([
        (Face, 1),
        (Loop, 10),
        (Loop, 12),
        (Coedge, 20),
        (Coedge, 21),
        (Coedge, 22),
        (Pcurve, 30),
        (Pcurve, 31),
        (Surface, 40),
    ]);
    let mut found = super::FastMap::default();
    super::identity_faces(&topology, &queries, |kind, key, face| {
        found.insert((kind, key), face);
    });
    for key in queries {
        assert_eq!(
            found.get(&key).copied(),
            super::unique_identity_face(key, &topology)
        );
    }
    assert_eq!(found.len(), 4);
}

#[test]
fn state_faces_checkpoint_chunks_match_visit_topologies() {
    use crate::history_records::{
        AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

    let state_count = 70usize;
    let mut states = Vec::with_capacity(state_count);
    for step in (1..=state_count).rev() {
        let state_id = i64::try_from(step).unwrap();
        let prev = (step > 1).then_some(state_id - 1);
        let mut s = crate::test_support::history::linked_state(state_id, prev);
        s.1 = Some(AsmHistoricalTopology {
            faces: vec![1, 2],
            loops: vec![10],
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 1,
                member_refs: vec![10],
            }],
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 1,
                carrier: 40,
            }],
            ..Default::default()
        });
        states.push(s);
    }
    let history =
        crate::test_support::history::history("f3d:history".into(), 0, None, false, states);
    let mut queries = super::FastMap::default();
    for idx in 0..state_count {
        queries.insert(
            idx,
            super::FastSet::from_iter([(AsmHistoricalEntityKind::Loop, 10)]),
        );
    }
    let parallel = super::StateFaces::collect_history_faces(&history, &queries);
    let serial = super::StateFaces::collect_history_faces_serial(&history, &queries);
    assert_eq!(parallel, serial);
    assert_eq!(parallel.len(), state_count);
}
