// SPDX-License-Identifier: Apache-2.0
//! Edges that the clauses of `Fillet`, `Chamfer` and circular-pattern axis
//! edge recipes bind.

use crate::history::binding_histories::BindingHistories;
use crate::history::edge_operand_history::bind_edge_operand_history_candidates_with_notes;
use crate::history_records::{
    AsmDeltaState, AsmEntityVersion, AsmHistoricalCoedge, AsmHistoricalEdge,
    AsmHistoricalPersistentSubentityTag, AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

/// The edge that the treatment deletes, and its two faces.
const TREATED: i64 = 31;
const FACES: [i64; 2] = [10, 20];

/// One loop of one edge on each face of `edges`, an `(edge, faces, start
/// vertex, end vertex)` list.
fn topology(edges: &[(i64, &[i64], i64, i64)]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        faces: FACES.to_vec().into(),
        persistent_subentity_tags: FACES
            .into_iter()
            .zip(["first", "second"])
            .map(|(entity_ref, token)| AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref,
                selector: 1,
                token: token.into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![23, 50].into(),
                ordinal: 0,
            })
            .collect(),
        ..Default::default()
    };
    for &(edge, _, start_vertex, end_vertex) in edges {
        topology.edges.push(edge);
        topology.vertices.extend([start_vertex, end_vertex]);
        topology.edge_vertices.push(AsmHistoricalEdge {
            edge,
            start_vertex,
            end_vertex,
        });
    }
    topology.vertices.sort_unstable();
    topology.vertices.dedup();
    for face in FACES {
        let mut loops = Vec::new();
        for &(edge, faces, ..) in edges.iter().filter(|row| row.1.contains(&face)) {
            let loop_ = face * 100 + edge;
            let coedge = loop_ * 10;
            loops.push(loop_);
            topology.loops.push(loop_);
            topology.coedges.push(coedge);
            topology.loop_coedges.push(AsmHistoricalRelation {
                owner_ref: loop_,
                member_refs: vec![coedge],
            });
            let other = faces.iter().find(|other| **other != face);
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_,
                edge,
                next: coedge,
                previous: coedge,
                radial_next: other.map_or(coedge, |other| (other * 100 + edge) * 10),
            });
        }
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: loops,
        });
    }
    topology
}

/// The edge that a one-clause recipe of `values` selects across a transition
/// from `before` that deletes the treated edge, and the notes of the reading.
fn bind(
    kind: DesignFeatureKind,
    values: [i32; 2],
    before: AsmHistoricalTopology,
) -> (Option<i64>, Vec<String>) {
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 1, -1, 2, values[0], -1, values[1], -1, 0, 0, -1,
    ];
    let after = topology(&[(30, &[10], 6, 6), (32, &[20], 7, 7)]);
    let (operand, notes) = bind_recipe(
        kind,
        &program,
        &[&[("first", &[50])], &[("second", &[50])]],
        before,
        after,
    );
    assert_eq!(operand.recipe_structure.as_ref().unwrap().sides.len(), 1);
    assert!(operand.transition_deleted_edge_slots.contains(&TREATED));
    (operand.resolved_edge_slot, notes)
}

/// The names of one prefix reference, each a token and its Design references.
pub(super) type Names<'a> = &'a [(&'a str, &'a [i64])];

/// The operand of a recipe `program` over the prefix references
/// `references`, read across the transition from `before` to `after`, and the
/// notes of the reading.
pub(super) fn bind_recipe(
    kind: DesignFeatureKind,
    program: &[i32],
    references: &[Names<'_>],
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
) -> (DesignEdgeOperand, Vec<String>) {
    bind_recipe_updating(kind, program, references, before, after, &[])
}

/// As [`bind_recipe`], across a transition that also gives each entity of
/// `updated` a new record revision.
pub(super) fn bind_recipe_updating(
    kind: DesignFeatureKind,
    program: &[i32],
    references: &[Names<'_>],
    before: AsmHistoricalTopology,
    after: AsmHistoricalTopology,
    updated: &[i64],
) -> (DesignEdgeOperand, Vec<String>) {
    let stream = "f3d:Design/BulkStream.dat";
    let mut scope =
        DesignParameterScope::empty(&format!("{stream}:design-parameter-scope#10"), kind, 10);
    scope
        .try_edit(|draft| {
            draft.history_state_id = Some(2);
            draft.previous_history_state_id = Some(1);
            draft.layout_fixture_tail();
        })
        .unwrap();
    let references = references
        .iter()
        .enumerate()
        .flat_map(|(operand, names)| {
            names
                .iter()
                .enumerate()
                .flat_map(move |(name, (token, design_references))| {
                    design_references.iter().map(move |design_reference| {
                        cadmpeg_core::json!({
                            "selector": 1, "selector_offset": name, "token": token,
                            "token_offset": name, "design_reference": design_reference,
                            "design_reference_offset": 0, "operand_offset": operand + 1
                        })
                    })
                })
        })
        .collect::<Vec<_>>();
    let mut operand: DesignEdgeOperand = json::from_value(cadmpeg_core::json!({
        "id": format!("{stream}:design-edge-operand#20"),
        "scope_record_index": 10, "scope_reference_ordinal": 0,
        "record_index": 20, "byte_offset": 0, "class_tag": "297",
        "paired_byte_offset": 16, "paired_class_tag": "259",
        "recipe_record_index": 23, "recipe_record_byte_offset": 32,
        "recipe_id": format!("{stream}:construction-recipe#23"),
        "recipe_prefix_offset": 43, "recipe_prefix_bytes": "",
        "recipe_references": references,
        "recipe_program_offset": 0, "recipe_program": program,
        "next_record_index": 24, "next_byte_offset": 160
    }))
    .unwrap();
    operand.recipe_structure =
        crate::design::decode::operands::recipe_structure::edge_recipe_structure(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            program,
        )
        .unwrap();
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
            updated
                .iter()
                .map(|&entity_ref| AsmEntityVersion {
                    entity_ref,
                    record_ref: state_id,
                })
                .collect(),
        )
    };
    let history = crate::test_support::history::history(
        "f3d:test:history".into(),
        0,
        None,
        false,
        vec![state(2, Some(1), after), state(1, None, before)],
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
    let (_, notes) = bind_edge_operand_history_candidates_with_notes(
        std::slice::from_mut(&mut operand),
        &[scope],
        &[recipe],
        BindingHistories::Shared(&[history]),
        &owners,
    )
    .unwrap();
    let notes = notes
        .iter()
        .map(|note| note.code.local_code().to_owned())
        .collect();
    (operand, notes)
}

/// The edges that a recipe without endpoint clauses over the prefix references
/// `references` binds across a transition from `before`, the edge that it
/// selects, and the notes of the reading.
fn bind_without_clauses(
    references: &[Names<'_>],
    before: &AsmHistoricalTopology,
) -> (Vec<i64>, Option<i64>, Vec<String>) {
    let read = |kind| {
        let (operand, notes) = bind_recipe(
            kind,
            &[-1, -1, 2, 0, -1, 1, -1, 0, -1],
            references,
            before.clone(),
            topology(&[(30, &[10], 6, 6), (32, &[20], 7, 7)]),
        );
        assert_eq!(operand.recipe_structure, None);
        assert!(operand.transition_deleted_edge_slots.contains(&TREATED));
        assert_eq!(
            crate::design::edge_resolve::resolved_edge_operand(&operand),
            operand.resolved_edge_slot
        );
        (operand.clause_edge_slots, operand.resolved_edge_slot, notes)
    };
    let fillet = read(DesignFeatureKind::Fillet);
    assert_eq!(read(DesignFeatureKind::Chamfer), fillet);
    fillet
}

/// One prefix reference for each face of [`FACES`].
const ONE_NAME_EACH: [Names<'static>; 2] = [&[("first", &[50])], &[("second", &[50])]];

#[test]
fn a_recipe_without_clauses_binds_the_treated_closed_edge_of_its_two_faces() {
    // Edge 30 stays, and edge 34 bounds one named face.
    let before = topology(&[
        (30, &FACES, 6, 6),
        (TREATED, &FACES, 5, 5),
        (34, &[10], 8, 8),
    ]);
    // No face joins the Design reference 60 or the name `lost`.
    let with_unbound_reference: [Names<'_>; 2] = [
        &[("first", &[50, 60])],
        &[("second", &[50]), ("lost", &[50])],
    ];
    for references in [ONE_NAME_EACH, with_unbound_reference] {
        assert_eq!(
            bind_without_clauses(&references, &before),
            (vec![TREATED], Some(TREATED), Vec::new())
        );
    }
}

#[test]
fn a_recipe_without_clauses_keeps_several_treated_closed_edges_as_candidates() {
    let before = topology(&[(TREATED, &FACES, 5, 5), (34, &FACES, 6, 6)]);
    assert_eq!(
        bind_without_clauses(&ONE_NAME_EACH, &before),
        (vec![TREATED, 34], None, Vec::new())
    );
}

#[test]
fn a_recipe_without_clauses_binds_no_open_edge() {
    let before = topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 8)]);
    assert_eq!(
        bind_without_clauses(&ONE_NAME_EACH, &before),
        (Vec::new(), None, Vec::new())
    );
}

const INFERRED: &str = "history.edge-selection-inferred";

#[test]
fn a_recipe_without_clauses_whose_names_join_different_faces_is_inferred() {
    let references: [Names<'_>; 2] = [&[("first", &[50]), ("second", &[50])], &[("second", &[50])]];
    let one = topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 5)]);
    assert_eq!(
        bind_without_clauses(&references, &one),
        (vec![TREATED], Some(TREATED), vec![INFERRED.to_owned()])
    );
    // Each candidate of an operand without a selected edge has its note.
    let two = topology(&[(TREATED, &FACES, 5, 5), (34, &FACES, 6, 6)]);
    assert_eq!(
        bind_without_clauses(&references, &two),
        (vec![TREATED, 34], None, vec![INFERRED.to_owned(); 2])
    );
}

#[test]
fn a_recipe_without_clauses_that_reads_the_faces_of_any_name_is_inferred() {
    // Face 29 carries both names of the first reference and does not bound
    // the treated edge. Face 10 carries one of them.
    let mut before = topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 5)]);
    before.faces.push(29);
    for token in ["first", "third"] {
        let mut tag = before.persistent_subentity_tags[0].clone();
        tag.entity_ref = 29;
        tag.token = token.into();
        before.persistent_subentity_tags.push(tag);
    }
    let references: [Names<'_>; 2] = [&[("first", &[50]), ("third", &[50])], &[("second", &[50])]];
    assert_eq!(
        bind_without_clauses(&references, &before),
        (vec![TREATED], Some(TREATED), vec![INFERRED.to_owned()])
    );
}

const ASSUMED: &str = "feature.edge-recipe-one-side-zero-based-assumed";

#[test]
fn a_one_clause_recipe_binds_the_closed_edge_whose_vertex_fan_it_stores() {
    for kind in [DesignFeatureKind::Fillet, DesignFeatureKind::Chamfer] {
        for values in [[0, 1], [1, 0]] {
            let before = topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 5)]);
            assert_eq!(
                bind(kind.clone(), values, before),
                (Some(TREATED), Vec::new()),
                "{kind:?} {values:?}"
            );
        }
    }
}

#[test]
fn the_topology_entries_of_a_clause_do_not_change_the_edge_that_it_binds() {
    for entry in [[0, 6, 4, 4, 4, 3, 2, 3], [0, 6, 4, 2, 5, 6, 6, 1]] {
        let mut program = vec![-1, -1, 2, 0, -1, 1, -1, 1, -1, 2, 0, -1, 1, -1, 0, 1];
        program.extend(entry);
        program.push(-1);
        let (operand, notes) = bind_recipe(
            DesignFeatureKind::Fillet,
            &program,
            &[&[("first", &[50])], &[("second", &[50])]],
            topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 5)]),
            topology(&[(30, &[10], 6, 6), (32, &[20], 7, 7)]),
        );
        assert_eq!(operand.resolved_edge_slot, Some(TREATED), "{entry:?}");
        assert_eq!(notes, Vec::<String>::new());
    }
}

#[test]
fn a_one_clause_recipe_whose_fan_the_edge_does_not_match_stays_assumed() {
    let open = topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 8)]);
    let met_by_another_edge =
        topology(&[(30, &[10], 6, 6), (TREATED, &FACES, 5, 5), (33, &[], 5, 9)]);
    for before in [open, met_by_another_edge] {
        assert_eq!(
            bind(DesignFeatureKind::Fillet, [0, 1], before),
            (Some(TREATED), vec![ASSUMED.to_owned()])
        );
    }
}

#[test]
fn a_one_clause_recipe_selects_no_edge_from_two_treated_edges() {
    let before = topology(&[(TREATED, &FACES, 5, 5), (34, &FACES, 6, 6)]);
    assert_eq!(
        bind(DesignFeatureKind::Fillet, [0, 1], before),
        (None, Vec::new())
    );
}

/// The axis recipe of a circular pattern names an edge that the pattern keeps.
/// Its first prefix reference is the edge, and its clause names the two faces
/// after it.
#[test]
fn the_axis_recipe_of_a_circular_pattern_binds_the_closed_edge_that_the_pattern_keeps() {
    let program = [
        0, -1, 2, 1, -1, 2, -1, 1, -1, 2, 1, -1, 2, -1, 1, 0, -1, 0, 0, -1, 1, 0, 2, 2, 2, 2, 1, 0,
        1, 0,
    ];
    let references: [Names<'_>; 3] = [
        &[("edge", &[50])],
        &[("first", &[50])],
        &[("second", &[50])],
    ];
    let one = [(30, &[10][..], 6, 6), (TREATED, &FACES[..], 5, 5)];
    let two = [(TREATED, &FACES[..], 5, 5), (34, &FACES[..], 6, 6)];
    for (edges, expected) in [(one, Some(TREATED)), (two, None)] {
        for kind in [
            DesignFeatureKind::CPattern,
            DesignFeatureKind::CircularPattern,
        ] {
            let (operand, notes) = bind_recipe(
                kind,
                &program,
                &references,
                topology(&edges),
                topology(&edges),
            );
            assert_eq!(operand.resolved_edge_slot, expected);
            assert!(operand.recipe_reference_contexts.is_empty());
            assert!(notes.is_empty());
        }
    }
}
