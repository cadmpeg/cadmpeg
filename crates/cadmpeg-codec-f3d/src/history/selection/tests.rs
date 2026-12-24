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
    crate::test_support::history::face_operand_21(2, &[0, -1, 1])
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
        face_loops: vec![relation(1, vec![10, 11, 12]), relation(2, vec![12, 13])].into(),
        loop_coedges: vec![
            relation(10, vec![20, 21]),
            relation(11, vec![20]),
            relation(12, vec![22]),
            relation(13, vec![21]),
        ]
        .into(),
        coedge_pcurves: vec![
            AsmHistoricalOptionalCarrierBinding {
                entity: 20,
                carrier: Some(30),
            },
            AsmHistoricalOptionalCarrierBinding {
                entity: 21,
                carrier: Some(31),
            },
        ]
        .into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 1,
                carrier: 40,
            },
            AsmHistoricalCarrierBinding {
                entity: 2,
                carrier: 40,
            },
        ]
        .into(),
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
            faces: vec![1, 2].into(),
            loops: vec![10].into(),
            face_loops: vec![AsmHistoricalRelation {
                owner_ref: 1,
                member_refs: vec![10],
            }]
            .into(),
            face_surfaces: vec![AsmHistoricalCarrierBinding {
                entity: 1,
                carrier: 40,
            }]
            .into(),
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

#[test]
fn parallel_body_recipe_and_edge_identity_match_serial() {
    use crate::history::binding_histories::BindingHistories;
    use crate::history::body_recipe_operands::bind_body_recipe_operand_history_candidates;
    use crate::history::selection::bind_edge_identity_history;
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCarrierBinding, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::topology::body_recipe::{
        DesignBodyRecipeOperand, DesignBodyRecipeOperandDraft, DesignBodyRecipeReference,
        DesignOperandOwner,
    };
    use crate::records::topology::edge_identity::DesignEdgeIdentityOperand;
    use cadmpeg_core::serde_erase::json as json_wire;
    use cadmpeg_ir::ids::FaceId;
    use std::collections::{HashMap, HashSet};

    let candidate = FaceId::mint("f3d:brep:entity#10").expect("identity grammar");
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let make_body_topo = |edge_base: i64| AsmHistoricalTopology {
        bodies: vec![1, 4].into(),
        regions: vec![2, 5].into(),
        shells: vec![3, 6].into(),
        faces: vec![10, 11, 12, 20].into(),
        edges: vec![edge_base, edge_base + 2].into(),
        surfaces: vec![100, 101, 102, 200].into(),
        body_regions: vec![relation(1, vec![2]), relation(4, vec![5])].into(),
        region_shells: vec![relation(2, vec![3]), relation(5, vec![6])].into(),
        shell_faces: vec![relation(3, vec![10, 11, 12]), relation(6, vec![20])].into(),
        shell_wire_edges: vec![relation(3, Vec::new()), relation(6, Vec::new())].into(),
        shell_free_vertices: vec![relation(3, Vec::new()), relation(6, Vec::new())].into(),
        face_loops: vec![
            relation(10, Vec::new()),
            relation(11, Vec::new()),
            relation(12, Vec::new()),
            relation(20, Vec::new()),
        ]
        .into(),
        face_surfaces: vec![
            AsmHistoricalCarrierBinding {
                entity: 10,
                carrier: 100,
            },
            AsmHistoricalCarrierBinding {
                entity: 11,
                carrier: 101,
            },
            AsmHistoricalCarrierBinding {
                entity: 12,
                carrier: 102,
            },
            AsmHistoricalCarrierBinding {
                entity: 20,
                carrier: 200,
            },
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    };

    let mut histories = Vec::new();
    let mut recipe_scopes = Vec::new();
    let mut recipe_operands = Vec::new();
    let mut edge_scopes = Vec::new();
    let mut edge_operands = Vec::new();
    let mut scope_histories = HashMap::new();

    for index in 0..4_u32 {
        let base_state = i64::from(index) * 10 + 1;
        let prev_id = base_state;
        let curr_id = base_state + 1;
        let edge_base = i64::from(index) * 10 + 17;
        let hist_id = format!("f3d:Breps.BlobParts/BREP.{index}");
        let make_state = |state_id: i64, topology: AsmHistoricalTopology, next_ref| {
            (
                AsmDeltaState {
                    id: format!("{hist_id}:asm-delta-state#{state_id}"),
                    parent: hist_id.clone(),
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
                Some(topology),
                Vec::new(),
            )
        };
        let previous = make_state(prev_id, make_body_topo(edge_base), None);
        let mut current_topo = make_body_topo(edge_base);
        current_topo.edges.retain(|&edge| edge != edge_base);
        let current = make_state(curr_id, current_topo, Some(prev_id));
        histories.push(crate::test_support::history::history(
            hist_id.clone(),
            0,
            None,
            false,
            vec![current, previous],
        ));

        let scope_idx = 10 + index * 20;
        let mut r_scope = DesignParameterScope::empty(
            &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{scope_idx}"),
            DesignFeatureKind::Extrude,
            scope_idx,
        );
        r_scope
            .try_edit(|draft| {
                draft.history_state_id = Some(curr_id);
            })
            .unwrap();
        scope_histories.insert(r_scope.id.clone(), hist_id.clone());
        recipe_scopes.push(r_scope);

        recipe_operands.push(
            DesignBodyRecipeOperand::try_new(DesignBodyRecipeOperandDraft {
                id: format!(
                    "f3d:Design/BulkStream.dat:design-body-recipe-operand#{}",
                    scope_idx + 1
                ),
                scope_record_index: scope_idx,
                owner: DesignOperandOwner::Group {
                    group_record_index: scope_idx + 10,
                    group_member_ordinal: 0,
                },
                record_index: scope_idx + 1,
                byte_offset: 0,
                class_tag: crate::records::references::DesignClassTag::try_from("365".to_owned())
                    .unwrap(),
                asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
                )
                .unwrap(),
                asset_id_offset: 56,
                context_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
                    "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e".to_owned(),
                )
                .unwrap(),
                context_id_offset: 132,
                selector_tail: None,
                references: vec![DesignBodyRecipeReference {
                    design_reference: 301 + u64::from(index),
                    design_reference_offset: 25,
                    form: 33,
                    form_offset: 33,
                    candidate_faces: vec![candidate.clone()],
                    preceding_candidate_faces: Vec::new(),
                    preceding_body_slots: Vec::new(),
                }],
                nested_record_index: u64::from(scope_idx + 4),
                nested_record_index_offset: 38,
                recipe_id: "recipe".into(),
                resolved_face_slot: None,
                resolved_body_state_id: None,
                resolved_body_slot: None,
                resolved_body_face_slots: Vec::new(),
                next_record_index: scope_idx + 5,
                next_byte_offset: 256,
            })
            .unwrap(),
        );

        let fillet_idx = 100 + index * 20;
        let fillet_scope: DesignParameterScope = json_wire::from_value(cadmpeg_core::json!({
            "id": format!("f3d:Design/BulkStream.dat:scope#{fillet_idx}"),
            "byte_offset": 0,
            "class_tag": "300",
            "record_index": fillet_idx,
            "frame_length": 200,
            "kind": "Fillet",
            "kind_offset": 32,
            "feature_ordinal": index + 1,
            "feature_ordinal_offset": 128,
            "history_state_id": curr_id,
            "history_state_id_offset": 24,
            "previous_history_state_id": prev_id,
            "previous_history_state_id_offset": 158,
            "reference_count_offset": 9,
            "reference_members": [fillet_idx + 1],
            "reference_member_offsets": [14],
            "paired_class_tag": "261",
            "paired_byte_offset": 200
        }))
        .expect("Fillet scope");
        scope_histories.insert(fillet_scope.id.clone(), hist_id.clone());
        edge_scopes.push(fillet_scope);

        edge_operands.push(
            json_wire::from_value::<DesignEdgeIdentityOperand>(cadmpeg_core::json!({
                "id": format!("f3d:Design/BulkStream.dat:identity#{}", fillet_idx + 2),
                "scope_record_index": fillet_idx,
                "group_record_index": fillet_idx + 1,
                "group_member_ordinal": 0,
                "record_index": fillet_idx + 2,
                "byte_offset": 0,
                "class_tag": "277",
                "compact_layout": true,
                "local_id": edge_base,
                "local_id_offset": 23,
                "asset_id": "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d",
                "asset_id_offset": 41,
                "context_id": "1b2c3d4e-5f6a-4b7c-8d9e-0f1a2b3c4d5e",
                "context_id_offset": 117
            }))
            .expect("edge identity"),
        );
    }

    let mut parallel_recipes = recipe_operands.clone();
    let mut serial_recipes = recipe_operands;
    let mut release_histories = histories.clone();
    bind_body_recipe_operand_history_candidates(
        &mut parallel_recipes,
        &[],
        &recipe_scopes,
        BindingHistories::Release(&mut release_histories),
    )
    .unwrap();
    bind_body_recipe_operand_history_candidates(
        &mut serial_recipes,
        &[],
        &recipe_scopes,
        BindingHistories::Shared(&histories),
    )
    .unwrap();
    assert_eq!(parallel_recipes, serial_recipes);
    assert!(parallel_recipes
        .iter()
        .all(|op| op.resolved_face_slot == Some(10) && op.resolved_body_slot == Some(1)));

    let mut parallel_edges = edge_operands.clone();
    let mut serial_edges = edge_operands;
    let mut release_edge_histories = histories.clone();
    bind_edge_identity_history(
        &mut parallel_edges,
        &[],
        &edge_scopes,
        BindingHistories::Release(&mut release_edge_histories),
        &scope_histories,
        &HashSet::new(),
    );
    bind_edge_identity_history(
        &mut serial_edges,
        &[],
        &edge_scopes,
        BindingHistories::Shared(&histories),
        &scope_histories,
        &HashSet::new(),
    );
    assert_eq!(parallel_edges, serial_edges);
    assert!(parallel_edges.iter().enumerate().all(
        |(i, op)| op.resolved_edge_slot == Some(i64::from(u32::try_from(i).unwrap()) * 10 + 17)
    ));
}

#[test]
fn rows_whose_directions_are_both_off_unit_length_are_one_plane_and_one_axis() {
    use super::{mirror_planes_coincident, HistoricalMirrorPlane};
    use crate::history_records::{same_axis_line, AsmHistoricalCylinder};
    use cadmpeg_ir::math::{Point3, Vector3};

    let direction = Vector3::new(0.0, 0.0, 1.0 + 0.9e-9);
    let plane = |x| HistoricalMirrorPlane {
        origin: Point3::new(x, 0.0, 3.0),
        normal: direction,
    };
    assert!(mirror_planes_coincident(&plane(0.0), &plane(5.0)));

    let axis = |z| {
        AsmHistoricalCylinder {
            surface: 70,
            origin: Point3::new(1.0, 2.0, z),
            axis: direction,
            radius: 4.0,
        }
        .axis_line()
        .expect("an axis with a length")
    };
    assert!(same_axis_line(axis(0.0), axis(5.0)));
}
