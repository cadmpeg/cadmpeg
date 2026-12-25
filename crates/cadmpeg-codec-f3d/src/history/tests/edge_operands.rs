// SPDX-License-Identifier: Apache-2.0
//! Historical edge-operand binding tests.

use crate::history::edge_operand_history::bind_edge_operand_history_candidates;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

#[test]
fn sole_transition_deletion_does_not_supply_operand_identity() {
    use crate::history_records::{AsmDeltaState, AsmHistoricalTopology};

    let stream = "f3d:Design/BulkStream.dat";
    let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
        &format!("{stream}:design-parameter-scope#10"),
        crate::records::feature::scope::DesignFeatureKind::Fillet,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
        json::from_value(cadmpeg_core::json!({
            "id": format!("{stream}:design-edge-operand#20"),
            "scope_record_index": 10,
            "scope_reference_ordinal": 0,
            "record_index": 20,
            "byte_offset": 0,
            "class_tag": "297",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": 23,
            "recipe_record_byte_offset": 32,
            "recipe_id": format!("{stream}:construction-recipe#23"),
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_program_offset": 0,
            "recipe_program": [],
            "changed_boundary_edge_slots": [],
            "deleted_boundary_edge_slots": [],
            "next_record_index": 24,
            "next_byte_offset": 160
        }))
        .expect("edge operand");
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
            Some(topology),
            Vec::new(),
        )
    };
    let previous = state(
        1,
        AsmHistoricalTopology {
            edges: vec![17, 99].into(),
            ..AsmHistoricalTopology::default()
        },
        None,
    );
    let current = state(
        2,
        AsmHistoricalTopology {
            edges: vec![99].into(),
            ..AsmHistoricalTopology::default()
        },
        Some(1),
    );
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![previous, current],
    );
    let scope_histories = HashMap::from([(scope.id.clone(), history.id.clone())]);

    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut operand),
        std::slice::from_ref(&scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(std::slice::from_ref(&history)),
        &scope_histories,
    )
    .unwrap();

    assert_eq!(operand.recipe_state_id, Some(1));
    assert_eq!(operand.resolved_edge_slot, None);
}

#[test]
fn a_rebind_that_stops_before_the_transition_clears_its_deleted_edges() {
    use crate::history_records::{AsmDeltaState, AsmHistoricalTopology};

    let stream = "f3d:Design/BulkStream.dat";
    let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
        json::from_value(cadmpeg_core::json!({
            "id": format!("{stream}:design-edge-operand#20"),
            "scope_record_index": 10,
            "scope_reference_ordinal": 0,
            "record_index": 20,
            "byte_offset": 0,
            "class_tag": "297",
            "paired_byte_offset": 16,
            "paired_class_tag": "259",
            "recipe_record_index": 23,
            "recipe_record_byte_offset": 32,
            "recipe_id": format!("{stream}:construction-recipe#23"),
            "recipe_prefix_offset": 43,
            "recipe_prefix_bytes": "",
            "recipe_references": [],
            "recipe_program_offset": 0,
            "recipe_program": [],
            "changed_boundary_edge_slots": [],
            "deleted_boundary_edge_slots": [],
            "transition_deleted_edge_slots": [17],
            "next_record_index": 24,
            "next_byte_offset": 160
        }))
        .expect("edge operand");
    assert_eq!(operand.transition_deleted_edge_slots, [17]);
    let history = crate::test_support::history::history(
        "f3d:history".into(),
        0,
        None,
        false,
        vec![(
            AsmDeltaState {
                id: "f3d:history:state#1".into(),
                parent: "f3d:history".into(),
                byte_offset: 0,
                state_id: 1,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: 1,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology {
                edges: vec![17].into(),
                ..AsmHistoricalTopology::default()
            }),
            Vec::new(),
        )],
    );

    // No scope owns the operand, so binding stops before any transition is
    // read; the list from an earlier binding must not survive.
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut operand),
        &[],
        &[],
        crate::history::binding_histories::BindingHistories::Shared(std::slice::from_ref(&history)),
        &HashMap::new(),
    )
    .unwrap();

    assert!(operand.transition_deleted_edge_slots.is_empty());
}

#[test]
fn primary_reference_edges_bind_in_the_named_input_topology() {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalPersistentSubentityTag,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0, -1,
        0, 0, -1,
    ];
    for kind in [DesignFeatureKind::Fillet, DesignFeatureKind::Chamfer] {
        for (second_edges, truncate, missing, expected) in [
            (vec![31, 32], false, false, Some(31)),
            (vec![30, 31], false, false, None),
            (vec![31, 32], true, false, None),
            (vec![31, 32], false, true, None),
        ] {
            let stream = "f3d:Design/BulkStream.dat";
            let mut scope = DesignParameterScope::empty(
                &format!("{stream}:design-parameter-scope#10"),
                kind.clone(),
                10,
            );
            scope
                .try_edit(|draft| {
                    draft.history_state_id = Some(2);
                    draft.previous_history_state_id = Some(1);
                    draft.layout_fixture_tail();
                })
                .unwrap();
            let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
                json::from_value(cadmpeg_core::json!({
                    "id": format!("{stream}:design-edge-operand#20"),
                    "scope_record_index": 10,
                    "scope_reference_ordinal": 0,
                    "record_index": 20,
                    "byte_offset": 0,
                    "class_tag": "297",
                    "paired_byte_offset": 16,
                    "paired_class_tag": "259",
                    "recipe_record_index": 23,
                    "recipe_record_byte_offset": 32,
                    "recipe_id": format!("{stream}:construction-recipe#23"),
                    "recipe_prefix_offset": 43,
                    "recipe_prefix_bytes": "",
                    "recipe_references": [
                        {"selector": 1, "selector_offset": 0, "token": "first", "token_offset": 0, "design_reference": 50, "design_reference_offset": 0},
                        {"selector": 1, "selector_offset": 0, "token": "second", "token_offset": 0, "design_reference": 50, "design_reference_offset": 0}
                    ],
                    "recipe_program_offset": 0,
                    "recipe_program": program,
                    "next_record_index": 24,
                    "next_byte_offset": 160
                })).unwrap();
            operand.recipe_structure =
                crate::design::decode::operands::recipe_structure::edge_recipe_structure(
                    &cadmpeg_core::decode::test_support::service_decode_context(),
                    &program,
                )
                .unwrap();
            assert!(operand.recipe_structure.is_some());
            let relation = |owner_ref, member_refs| AsmHistoricalRelation {
                owner_ref,
                member_refs,
            };
            let mut topology = AsmHistoricalTopology {
                faces: vec![10, 20].into(),
                loops: vec![100, 200].into(),
                edges: vec![30, 31, 32].into(),
                coedges: vec![300, 301, 302, 303].into(),
                face_loops: vec![relation(10, vec![100]), relation(20, vec![200])].into(),
                loop_coedges: vec![relation(100, vec![300, 301]), relation(200, vec![302, 303])]
                    .into(),
                persistent_subentity_tags: [(10, "first"), (20, "second")]
                    .into_iter()
                    .map(|(entity_ref, token)| AsmHistoricalPersistentSubentityTag {
                        entity_kind: AsmHistoricalEntityKind::Face,
                        entity_ref,
                        selector: 1,
                        token: token.into(),
                        token_integer: 0,
                        discriminator: 0,
                        design_references: vec![50].into(),
                        ordinal: 0,
                    })
                    .collect(),
                ..Default::default()
            };
            let rows = [
                (300, 100, 30),
                (301, 100, 31),
                (302, 200, second_edges[0]),
                (303, 200, second_edges[1]),
            ];
            for &(coedge, owner_loop, edge) in &rows {
                let neighbour = rows
                    .iter()
                    .find(|row| row.1 == owner_loop && row.0 != coedge)
                    .unwrap()
                    .0;
                let radial_next = rows
                    .iter()
                    .find(|row| row.2 == edge && row.0 != coedge)
                    .map_or(coedge, |row| row.0);
                topology.coedge_topology.push(AsmHistoricalCoedge {
                    coedge,
                    owner_loop,
                    edge,
                    next: neighbour,
                    previous: neighbour,
                    radial_next,
                });
            }
            if truncate {
                topology.coedge_topology.pop();
            }
            let state = |state_id, next_ref, topology| {
                (
                    AsmDeltaState {
                        id: format!("f3d:test:state#{state_id}"),
                        parent: "f3d:test:history".into(),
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
            let states = vec![
                state(2, Some(1), topology.clone()),
                state(1, None, topology),
            ];
            let mut history = crate::test_support::history::history(
                "f3d:test:history".into(),
                0,
                None,
                false,
                states,
            );
            if missing {
                history.states_mut()[1].state_id = 99;
            }
            let recipe = crate::records::recipes::ConstructionRecipe {
                id: operand.recipe_id.clone(),
                byte_offset: 44,
                kind: crate::records::recipes::ConstructionRecipeKind::Edge,
                design: None,
                recipe_index: 0,
                record_index: Some(crate::records::identity::RecordedValue {
                    value: 23,
                    offset: 32,
                }),
            };
            let owners = HashMap::from([(scope.id.clone(), history.id.clone())]);
            bind_edge_operand_history_candidates(
                std::slice::from_mut(&mut operand),
                &[scope],
                &[recipe],
                crate::history::binding_histories::BindingHistories::Shared(&[history]),
                &owners,
            )
            .unwrap();
            assert!(operand.preceding_candidate_faces.is_empty());
            assert_eq!(operand.resolved_edge_slot, expected);
            if expected.is_some() {
                assert_eq!(operand.recipe_state_id, Some(1));
            }
        }
    }
}

#[test]
fn revolve_axis_edge_is_shared_by_the_first_recipe_side_faces() {
    first_side_faces_share_the_operand_edge(
        &crate::records::feature::scope::DesignFeatureKind::Revolve,
        0,
    );
}

#[test]
fn sweep_path_edge_is_shared_by_the_first_recipe_side_faces() {
    first_side_faces_share_the_operand_edge(
        &crate::records::feature::scope::DesignFeatureKind::Sweep,
        0,
    );
}

#[test]
fn a_face_with_a_discriminator_is_a_candidate_where_its_name_settles_the_edge() {
    first_side_faces_share_the_operand_edge(
        &crate::records::feature::scope::DesignFeatureKind::Sweep,
        0x0400_0200,
    );
}

/// An edge recipe of a `kind` scope without selector contexts resolves to the
/// edge that its first side's support faces share, and a Revolve also states
/// the axis of that edge. The name and the tag of face 22 store
/// `discriminator`.
fn first_side_faces_share_the_operand_edge(
    kind: &crate::records::feature::scope::DesignFeatureKind,
    discriminator: u32,
) {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalCurveAxis,
        AsmHistoricalOptionalCarrierBinding, AsmHistoricalPersistentSubentityTag,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::feature::scope::DesignParameterScope;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use cadmpeg_ir::math::{Point3, Vector3};
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 0, -1, 2, -1, 1, -1, 0, 0, -1, 3, 3, -1, 0, -1, 1, -1,
        0, 0, 0,
    ];
    // Faces 14 and 92 share edge 60; faces 22 and 11 bound its ends. Every
    // face tag carries the recipe record index 23 and Design reference 50.
    let faces = [
        (14, "5", [60, 64, 102, 154]),
        (92, "1", [40, 60, 100, 114]),
        (22, "4", [100, 102, 149, 184]),
        (11, "6", [40, 63, 64, 107]),
    ];
    for (second_token, expected) in [("1", Some(60)), ("missing", None)] {
        let stream = "f3d:Design/BulkStream.dat";
        let mut scope = DesignParameterScope::empty(
            &format!("{stream}:design-parameter-scope#10"),
            kind.clone(),
            10,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let word = |token: &str| if token == "4" { discriminator } else { 0 };
        let reference = |token: &str| cadmpeg_core::json!({"selector": 1, "selector_offset": 0, "token": token, "discriminator": word(token), "token_offset": 0, "design_reference": 50, "design_reference_offset": 0});
        let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
            json::from_value(cadmpeg_core::json!({
                "id": format!("{stream}:design-edge-operand#20"),
                "scope_record_index": 10,
                "scope_reference_ordinal": 0,
                "record_index": 20,
                "byte_offset": 0,
                "class_tag": "361",
                "paired_byte_offset": 16,
                "paired_class_tag": "262",
                "recipe_record_index": 23,
                "recipe_record_byte_offset": 32,
                "recipe_id": format!("{stream}:construction-recipe#23"),
                "recipe_prefix_offset": 43,
                "recipe_prefix_bytes": "",
                "recipe_references": [reference("5"), reference(second_token), reference("4"), reference("6")],
                "recipe_program_offset": 0,
                "recipe_program": program,
                "next_record_index": 24,
                "next_byte_offset": 160
            }))
            .unwrap();
        operand.recipe_structure =
            crate::design::decode::operands::recipe_structure::edge_recipe_structure(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                &program,
            )
            .unwrap();
        let relation = |owner_ref, member_refs| AsmHistoricalRelation {
            owner_ref,
            member_refs,
        };
        let mut topology = AsmHistoricalTopology {
            edge_curves: vec![AsmHistoricalOptionalCarrierBinding {
                entity: 60,
                carrier: Some(600),
            }]
            .into(),
            curve_axes: vec![AsmHistoricalCurveAxis {
                curve: 600,
                origin: Point3::new(-5.0, 0.0, 0.0),
                direction: Vector3::new(0.0, 1.0, 0.0),
            }]
            .into(),
            ..Default::default()
        };
        let mut rows = Vec::new();
        for (face, token, edges) in faces {
            let face_loop = face * 10;
            topology.faces.push(face);
            topology.loops.push(face_loop);
            topology.face_loops.push(relation(face, vec![face_loop]));
            let coedges = (0..4)
                .map(|ordinal| face_loop * 10 + ordinal)
                .collect::<Vec<_>>();
            topology.coedges.extend(coedges.iter().copied());
            topology
                .loop_coedges
                .push(relation(face_loop, coedges.clone()));
            for (ordinal, edge) in edges.into_iter().enumerate() {
                rows.push((coedges[ordinal], face_loop, edge, coedges.clone(), ordinal));
            }
            topology
                .persistent_subentity_tags
                .push(AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Face,
                    entity_ref: face,
                    selector: 1,
                    token: token.into(),
                    token_integer: 0,
                    discriminator: word(token),
                    design_references: vec![23, 50].into(),
                    ordinal: 0,
                });
        }
        let mut edges = rows.iter().map(|row| row.2).collect::<Vec<_>>();
        edges.sort_unstable();
        edges.dedup();
        topology.edges = edges.into();
        topology.faces.sort_unstable();
        topology.loops.sort_unstable();
        topology.coedges.sort_unstable();
        topology
            .face_loops
            .sort_by_key(|relation| relation.owner_ref);
        topology
            .loop_coedges
            .sort_by_key(|relation| relation.owner_ref);
        topology
            .persistent_subentity_tags
            .sort_by_key(|tag| tag.entity_ref);
        rows.sort_by_key(|row| row.0);
        for (coedge, owner_loop, edge, siblings, ordinal) in &rows {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: *coedge,
                owner_loop: *owner_loop,
                edge: *edge,
                next: siblings[(ordinal + 1) % 4],
                previous: siblings[(ordinal + 3) % 4],
                radial_next: rows
                    .iter()
                    .find(|row| row.2 == *edge && row.0 != *coedge)
                    .map_or(*coedge, |row| row.0),
            });
        }
        let state = |state_id, next_ref, topology| {
            (
                AsmDeltaState {
                    id: format!("f3d:test:state#{state_id}"),
                    parent: "f3d:test:history".into(),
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
        let history = crate::test_support::history::history(
            "f3d:test:history".into(),
            0,
            None,
            false,
            vec![
                state(2, Some(1), topology.clone()),
                state(1, None, topology),
            ],
        );
        let recipe = crate::records::recipes::ConstructionRecipe {
            id: operand.recipe_id.clone(),
            byte_offset: 44,
            kind: crate::records::recipes::ConstructionRecipeKind::Edge,
            design: None,
            recipe_index: 0,
            record_index: Some(crate::records::identity::RecordedValue {
                value: 23,
                offset: 32,
            }),
        };
        let owners = HashMap::from([(scope.id.clone(), history.id.clone())]);
        bind_edge_operand_history_candidates(
            std::slice::from_mut(&mut operand),
            &[scope],
            &[recipe],
            crate::history::binding_histories::BindingHistories::Shared(&[history]),
            &owners,
        )
        .unwrap();
        assert_eq!(operand.resolved_edge_slot, expected, "{second_token}");
        assert_eq!(
            operand
                .candidate_faces
                .contains(&crate::ids::brep_face_id(22)),
            discriminator == 0 || expected.is_some(),
            "{second_token}"
        );
        assert_eq!(
            operand.resolved_axis,
            expected
                .filter(|_| *kind == crate::records::feature::scope::DesignFeatureKind::Revolve)
                .and_then(|_| crate::records::recipes::DesignAxis::from_parts(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(-5.0, 0.0, 0.0))?,
                    cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0))?,
                )),
            "{second_token}"
        );
    }
}

#[test]
fn side_one_support_faces_prove_an_edge_on_the_candidate_face_boundaries_and_infer_one_off_them() {
    use crate::history_records::{
        AsmHistoricalCoedge, AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::dimensions::DesignRecipeReference;
    use cadmpeg_ir::ids::FaceId;
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 3, 1, -1, 0, -1, 2, -1, 0, 0, -1, 3, 0, -1, 0, -1, 0, -1,
        0, 0, -1,
    ];
    let structure = crate::design::decode::operands::recipe_structure::edge_recipe_structure(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &program,
    )
    .unwrap()
    .unwrap();
    // Faces 10 and 20 share only edge 31.
    let relation = |owner_ref, member_refs| AsmHistoricalRelation {
        owner_ref,
        member_refs,
    };
    let mut topology = AsmHistoricalTopology {
        faces: vec![10, 20].into(),
        loops: vec![100, 200].into(),
        edges: vec![30, 31, 32].into(),
        coedges: vec![300, 301, 302, 303].into(),
        face_loops: vec![relation(10, vec![100]), relation(20, vec![200])].into(),
        loop_coedges: vec![relation(100, vec![300, 301]), relation(200, vec![302, 303])].into(),
        ..Default::default()
    };
    for (coedge, owner_loop, edge, neighbour, radial_next) in [
        (300, 100, 30, 301, 300),
        (301, 100, 31, 300, 302),
        (302, 200, 31, 303, 301),
        (303, 200, 32, 302, 303),
    ] {
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop,
            edge,
            next: neighbour,
            previous: neighbour,
            radial_next,
        });
    }
    let reference = |operand: u64, face: Option<i64>| DesignRecipeReference {
        selector: 1,
        selector_offset: operand * 100,
        token: operand.to_string(),
        token_integer: 0,
        discriminator: 0,
        token_offset: operand * 100 + 8,
        design_reference: 50,
        design_reference_offset: 0,
        candidate_faces: face
            .map(|face| FaceId::mint(crate::ids::brep_entity_id(face)).unwrap())
            .into_iter()
            .collect(),
        candidate_edges: Vec::new(),
        alternate_selector_faces: Vec::new(),
        alternate_selector_edges: Vec::new(),
        operand_offset: Some(operand * 100),
    };
    let resolve = |references: &[DesignRecipeReference], candidate_edges: &[i64]| {
        let mut queries = crate::history::topology_cache::TopologyQueryCache::default();
        crate::history::reference_face::side_one_reference_face_edge(
            Some(&structure),
            references,
            candidate_edges,
            &[],
            &topology,
            &mut queries,
        )
        .map(|edge| (edge.slot, edge.inferred))
    };
    let both = [reference(1, Some(10)), reference(2, Some(20))];
    assert_eq!(resolve(&both, &[31, 32]), Some((31, false)));
    // The candidate faces do not bound the support faces' common edge: the
    // support faces alone still read it, as an inference.
    assert_eq!(resolve(&both, &[30, 32]), Some((31, true)));
    assert_eq!(resolve(&both, &[]), Some((31, true)));
    let lane = [
        reference(1, Some(10)),
        reference(2, Some(10)),
        reference(2, Some(20)),
    ];
    assert_eq!(resolve(&lane, &[31]), None);
    let lane = [
        reference(1, Some(10)),
        reference(2, None),
        reference(2, Some(20)),
    ];
    assert_eq!(resolve(&lane, &[31]), Some((31, false)));
}

#[test]
fn an_inferred_side_one_edge_names_its_operand_state_and_slot() {
    let note = crate::history::edge_operand_history::inferred_edge_selection_note(
        "f3d:test:operand#20",
        7,
        31,
    );
    assert_eq!(
        note.code,
        crate::loss::F3dLossCode::HistoricalEdgeSelectionInferred.kind()
    );
    assert!(note
        .message
        .starts_with("edge operand f3d:test:operand#20 reads edge slot 31 of history state 7"));
    assert!(note
        .message
        .contains("bounds none of the recipe's candidate faces"));
}

#[test]
fn a_zero_based_one_side_edge_names_its_operand_state_and_slot() {
    let note = crate::history::edge_operand_history::one_side_zero_based_note(
        "f3d:test:operand#20",
        7,
        31,
    );
    assert_eq!(
        note.code,
        crate::loss::F3dLossCode::HistoricalEdgeOneSideBaseAssumed.kind()
    );
    assert!(note
        .message
        .starts_with("edge operand f3d:test:operand#20 reads edge slot 31 of history state 7"));
    assert!(note
        .message
        .contains("zero-based prefix-reference ordinals"));
}

#[test]
fn cross_history_pattern_direction_edge_binds_only_a_unique_same_member_sibling() {
    use crate::history_records::{
        AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalPersistentSubentityTag,
        AsmHistoricalRelation, AsmHistoricalTopology,
    };
    use crate::records::dimensions::DesignRecipeReference;
    use crate::records::feature::scope::DesignFeatureKind;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use crate::records::topology::edge_recipe::{
        DesignEdgeRecipeStructure, DesignTopologyRecipeSide,
    };

    let member_stream = "f3d:member-a.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";
    let make_scope = |kind| {
        let mut scope = crate::records::feature::scope::DesignParameterScope::empty(
            &format!("{member_stream}:design-parameter-scope#10"),
            kind,
            10,
        );
        scope
            .try_edit(|draft| {
                draft.history_state_id = Some(5);
                draft.previous_history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        scope
    };
    let make_operand = || {
        let mut operand: crate::records::topology::edge_identity::DesignEdgeOperand =
            json::from_value(cadmpeg_core::json!({
                "id": format!("{member_stream}:design-edge-operand#20"),
                "scope_record_index": 10,
                "scope_reference_ordinal": 0,
                "record_index": 20,
                "byte_offset": 0,
                "class_tag": "350",
                "paired_byte_offset": 16,
                "paired_class_tag": "260",
                "recipe_record_index": 23,
                "recipe_record_byte_offset": 32,
                "recipe_id": format!("{member_stream}:construction-recipe#23"),
                "recipe_prefix_offset": 43,
                "recipe_prefix_bytes": "",
                "recipe_references": [],
                "recipe_program_offset": 0,
                "recipe_program": [1],
                "changed_boundary_edge_slots": [],
                "deleted_boundary_edge_slots": [],
                "next_record_index": 24,
                "next_byte_offset": 160
            }))
            .expect("edge operand");
        operand.recipe_references = vec![
            DesignRecipeReference {
                selector: 1,
                selector_offset: 100,
                token: "6".to_owned(),
                token_integer: 0,
                discriminator: 0,
                token_offset: 108,
                design_reference: 303,
                design_reference_offset: 116,
                candidate_faces: Vec::new(),
                candidate_edges: Vec::new(),
                alternate_selector_faces: Vec::new(),
                alternate_selector_edges: Vec::new(),
                operand_offset: Some(100),
            },
            DesignRecipeReference {
                selector: 1,
                selector_offset: 120,
                token: "2".to_owned(),
                token_integer: 0,
                discriminator: 0,
                token_offset: 128,
                design_reference: 303,
                design_reference_offset: 136,
                candidate_faces: Vec::new(),
                candidate_edges: Vec::new(),
                alternate_selector_faces: Vec::new(),
                alternate_selector_edges: Vec::new(),
                operand_offset: Some(120),
            },
        ];
        operand.recipe_structure = Some(DesignEdgeRecipeStructure {
            root: 2,
            sides: vec![
                DesignTopologyRecipeSide {
                    header_value: 0,
                    payload_prefix: vec![0],
                    scalars: vec![1, 2],
                    entries: Vec::new(),
                },
                DesignTopologyRecipeSide {
                    header_value: 0,
                    payload_prefix: vec![0],
                    scalars: vec![2, 1],
                    entries: Vec::new(),
                },
            ],
        });
        operand
    };
    let state = |parent: &str, state_id, topology, next_ref| {
        (
            AsmDeltaState {
                id: format!("{parent}:state#{state_id}"),
                parent: parent.to_owned(),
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
    let tag = |entity_ref, token: &str| AsmHistoricalPersistentSubentityTag {
        entity_ref,
        entity_kind: AsmHistoricalEntityKind::Face,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![303].into(),
        ordinal: 0,
    };
    let sibling_topology = || AsmHistoricalTopology {
        faces: vec![10, 20].into(),
        edges: vec![30, 31, 32].into(),
        face_loops: vec![
            AsmHistoricalRelation {
                owner_ref: 10,
                member_refs: vec![100],
            },
            AsmHistoricalRelation {
                owner_ref: 20,
                member_refs: vec![200],
            },
        ]
        .into(),
        loop_coedges: vec![
            AsmHistoricalRelation {
                owner_ref: 100,
                member_refs: vec![300, 301],
            },
            AsmHistoricalRelation {
                owner_ref: 200,
                member_refs: vec![302, 303],
            },
        ]
        .into(),
        coedge_topology: vec![
            AsmHistoricalCoedge {
                coedge: 300,
                owner_loop: 100,
                edge: 30,
                next: 301,
                previous: 301,
                radial_next: 300,
            },
            AsmHistoricalCoedge {
                coedge: 301,
                owner_loop: 100,
                edge: 31,
                next: 300,
                previous: 300,
                radial_next: 302,
            },
            AsmHistoricalCoedge {
                coedge: 302,
                owner_loop: 200,
                edge: 31,
                next: 303,
                previous: 303,
                radial_next: 301,
            },
            AsmHistoricalCoedge {
                coedge: 303,
                owner_loop: 200,
                edge: 32,
                next: 302,
                previous: 302,
                radial_next: 303,
            },
        ]
        .into(),
        persistent_subentity_tags: vec![tag(10, "6"), tag(20, "2")].into(),
        ..AsmHistoricalTopology::default()
    };

    let own_id =
        "f3d:member-a.f3d@FusionAssetName[Active]/Breps.BlobParts/BREP.own.smbh:asm-history#1";
    let own_history = crate::test_support::history::history(
        own_id.to_owned(),
        0,
        None,
        false,
        vec![
            state(own_id, 4, AsmHistoricalTopology::default(), None),
            state(own_id, 5, AsmHistoricalTopology::default(), Some(4)),
        ],
    );
    let sibling_id =
        "f3d:member-a.f3d@FusionAssetName[Active]/Breps.BlobParts/BREP.sib.smbh:asm-history#2";
    let sibling_history = crate::test_support::history::history(
        sibling_id.to_owned(),
        0,
        None,
        false,
        vec![state(sibling_id, 7, sibling_topology(), None)],
    );
    let sibling_dup_id =
        "f3d:member-a.f3d@FusionAssetName[Active]/Breps.BlobParts/BREP.dup.smbh:asm-history#3";
    let sibling_dup_history = crate::test_support::history::history(
        sibling_dup_id.to_owned(),
        0,
        None,
        false,
        vec![state(sibling_dup_id, 8, sibling_topology(), None)],
    );
    let other_member_id =
        "f3d:member-b.f3d@FusionAssetName[Active]/Breps.BlobParts/BREP.other.smbh:asm-history#4";
    let other_member_history = crate::test_support::history::history(
        other_member_id.to_owned(),
        0,
        None,
        false,
        vec![state(other_member_id, 9, sibling_topology(), None)],
    );

    // Positive: unique sibling history in the same member binds edge 31 and its source.
    let scope = make_scope(DesignFeatureKind::RPattern);
    let scope_histories = HashMap::from([(scope.id.clone(), own_history.id.clone())]);
    let mut operand = make_operand();
    let histories = vec![own_history.clone(), sibling_history.clone()];
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut operand),
        std::slice::from_ref(&scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(&histories),
        &scope_histories,
    )
    .unwrap();
    assert_eq!(operand.resolved_edge_slot, Some(31));
    assert_eq!(operand.resolved_edge_source.as_deref(), Some("sib.smbh"));
    assert_eq!(operand.recipe_state_id, Some(7));

    // Negative: two matching sibling histories in the same member stay unresolved.
    let mut ambiguous = make_operand();
    let histories = vec![own_history.clone(), sibling_history, sibling_dup_history];
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut ambiguous),
        std::slice::from_ref(&scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(&histories),
        &scope_histories,
    )
    .unwrap();
    assert_eq!(ambiguous.resolved_edge_slot, None);
    assert_eq!(ambiguous.resolved_edge_source, None);

    // Negative: matching history in a different archive member stays unresolved.
    let mut cross_member = make_operand();
    let histories = vec![own_history.clone(), other_member_history];
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut cross_member),
        std::slice::from_ref(&scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(&histories),
        &scope_histories,
    )
    .unwrap();
    assert_eq!(cross_member.resolved_edge_slot, None);
    assert_eq!(cross_member.resolved_edge_source, None);

    // Negative: non-pattern scope kinds stay unresolved.
    let fillet_scope = make_scope(DesignFeatureKind::Fillet);
    let fillet_histories = HashMap::from([(fillet_scope.id.clone(), own_history.id.clone())]);
    let mut fillet_operand = make_operand();
    let histories = vec![
        own_history,
        crate::test_support::history::history(
            sibling_id.to_owned(),
            0,
            None,
            false,
            vec![state(sibling_id, 7, sibling_topology(), None)],
        ),
    ];
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut fillet_operand),
        std::slice::from_ref(&fillet_scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(&histories),
        &fillet_histories,
    )
    .unwrap();
    assert_eq!(fillet_operand.resolved_edge_slot, None);
    assert_eq!(fillet_operand.resolved_edge_source, None);
}
