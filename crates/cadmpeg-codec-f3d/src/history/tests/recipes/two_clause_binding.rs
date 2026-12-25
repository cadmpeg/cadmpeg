// SPDX-License-Identifier: Apache-2.0
//! Binding of an edge operand through the two-clause recipe tail.

use crate::history::edge_operand_history::{
    bind_active_edge_operand_for_scope, bind_edge_operand_history_candidates_with_notes,
    two_clause_tail_note, EdgeReading,
};
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalPersistentSubentityTag, AsmHistoricalRelation,
    AsmHistoricalTopology,
};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::two_clause_edge_recipe::{
    decoded, decoded_with, decoded_with_the_tail_alone, Decoded, DESIGN_REFERENCE, NAMES,
    TWO_FACE_PROGRAM,
};
use cadmpeg_ir::ids::{EdgeId, FaceId};
use std::collections::HashMap;

const FACE: i64 = 10;
const TARGET: i64 = 22;
const KINDS: [DesignFeatureKind; 2] = [
    DesignFeatureKind::SurfacePatch,
    DesignFeatureKind::SurfaceExtend,
];

/// One face whose loop uses `edges`, one persistent name per prefix
/// reference, and the target edge, on the face or off it.
fn topology(edges: [i64; 4]) -> AsmHistoricalTopology {
    let coedge = |place: usize| 30 + i64::try_from(place % 4).unwrap();
    let tag = |name: usize, entity_kind, entity_ref| AsmHistoricalPersistentSubentityTag {
        discriminator: 0,
        entity_kind,
        entity_ref,
        selector: 1,
        token: NAMES[name].into(),
        token_integer: 0,
        design_references: vec![i64::from(DESIGN_REFERENCE)].into(),
        ordinal: 0,
    };
    let mut stored = edges.to_vec();
    if !stored.contains(&TARGET) {
        stored.push(TARGET);
    }
    stored.sort_unstable();
    AsmHistoricalTopology {
        faces: vec![FACE].into(),
        loops: vec![11].into(),
        edges: stored.into(),
        coedges: (0..4).map(coedge).collect(),
        face_loops: vec![AsmHistoricalRelation {
            owner_ref: FACE,
            member_refs: vec![11],
        }]
        .into(),
        loop_coedges: vec![AsmHistoricalRelation {
            owner_ref: 11,
            member_refs: (0..4).map(coedge).collect(),
        }]
        .into(),
        coedge_topology: edges
            .into_iter()
            .enumerate()
            .map(|(place, edge)| AsmHistoricalCoedge {
                coedge: coedge(place),
                owner_loop: 11,
                edge,
                next: coedge(place + 1),
                previous: coedge(place + 3),
                radial_next: coedge(place),
            })
            .collect::<Vec<_>>()
            .into(),
        persistent_subentity_tags: vec![
            tag(1, AsmHistoricalEntityKind::Face, FACE),
            tag(2, AsmHistoricalEntityKind::Edge, 21),
            tag(0, AsmHistoricalEntityKind::Edge, TARGET),
            tag(3, AsmHistoricalEntityKind::Edge, 23),
        ]
        .into(),
        ..AsmHistoricalTopology::default()
    }
}

fn state_of(
    history: &str,
    state_id: i64,
    next_ref: Option<i64>,
    topology: &AsmHistoricalTopology,
) -> crate::test_support::history::State {
    let id = format!("{history}:state#{state_id}");
    let state = crate::test_support::history::delta_state(id, history, state_id);
    (
        AsmDeltaState { next_ref, ..state },
        Some(topology.clone()),
        Vec::new(),
    )
}

fn bound(kind: DesignFeatureKind, executed: bool, edges: [i64; 4]) -> DesignEdgeOperand {
    let mut records = decoded(kind);
    if !executed {
        let edge = |slot: i64| vec![EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()];
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges = edge(TARGET);
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        references[2].candidate_edges = edge(21);
        references[3].candidate_edges = edge(23);
    }
    bound_records(records, executed, &topology(edges))
}

fn bound_records(
    records: Decoded,
    executed: bool,
    topology: &AsmHistoricalTopology,
) -> DesignEdgeOperand {
    bound_with_notes(records, executed, topology).0
}

fn bound_with_notes(
    mut records: Decoded,
    executed: bool,
    topology: &AsmHistoricalTopology,
) -> (DesignEdgeOperand, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let states = if executed {
        vec![
            state_of("f3d:history", 2, Some(1), topology),
            state_of("f3d:history", 1, None, topology),
        ]
    } else {
        vec![state_of("f3d:history", 1, None, topology)]
    };
    let history =
        crate::test_support::history::history("f3d:history".into(), 0, None, false, states);
    if executed {
        records
            .scope
            .try_edit(|draft| {
                draft.history_state_id = Some(2);
                draft.previous_history_state_id = Some(1);
                draft.layout_fixture_tail();
            })
            .unwrap();
    }
    let scope_histories = HashMap::from([(records.scope.id.clone(), history.id.clone())]);
    let (_, notes) = bind_edge_operand_history_candidates_with_notes(
        std::slice::from_mut(&mut records.operand),
        std::slice::from_ref(&records.scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(std::slice::from_ref(&history)),
        &scope_histories,
    )
    .unwrap();
    (records.operand, notes)
}

#[test]
fn a_two_clause_recipe_binds_its_common_edge_in_the_entering_state() {
    for kind in KINDS {
        let operand = bound(kind.clone(), true, [21, TARGET, 23, 24]);
        assert_eq!(operand.recipe_state_id, Some(1), "{kind:?}");
        assert_eq!(operand.resolved_edge_slot, Some(TARGET), "{kind:?}");
        if kind == DesignFeatureKind::SurfaceExtend {
            assert_eq!(operand.two_clause_edge_slot.0, Some(TARGET));
        }
    }
}

#[test]
fn an_extension_binds_an_edge_that_the_standard_grammar_does_not_read() {
    for executed in [true, false] {
        let mut records = decoded_with_the_tail_alone(DesignFeatureKind::SurfaceExtend);
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges =
            vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        let (operand, notes) = bound_with_notes(records, executed, &topology([21, TARGET, 23, 24]));
        assert_eq!(operand.resolved_edge_slot, Some(TARGET), "{executed}");
        assert_eq!(operand.two_clause_edge_slot.0, Some(TARGET), "{executed}");
        assert_eq!(notes, [two_clause_tail_note(&operand.id, 1, TARGET, false)]);
    }
}

#[test]
fn a_two_clause_recipe_binds_its_common_edge_in_the_terminal_state() {
    for kind in KINDS {
        let operand = bound(kind.clone(), false, [21, TARGET, 23, 24]);
        assert_eq!(operand.recipe_state_id, Some(1), "{kind:?}");
        assert_eq!(operand.resolved_edge_slot, Some(TARGET), "{kind:?}");
    }
}

#[test]
fn a_common_edge_off_the_common_face_binds_nothing() {
    for kind in KINDS {
        for executed in [true, false] {
            let operand = bound(kind.clone(), executed, [21, 25, 23, 24]);
            assert_eq!(operand.resolved_edge_slot, None, "{kind:?} {executed}");
            assert_eq!(
                crate::design::edge_resolve::resolved_edge_operand(&operand),
                None,
                "{kind:?} {executed}"
            );
        }
    }
}

/// `topology` with a second face whose loop also uses the target edge. The
/// first name has the first face and the second name has the second face.
fn two_face_topology() -> AsmHistoricalTopology {
    let mut topology = topology([21, TARGET, 23, 24]);
    topology.faces.push(12);
    topology.loops.push(13);
    topology.edges.extend([25, 26, 27]);
    topology.coedges.extend(34..38);
    topology.face_loops.push(AsmHistoricalRelation {
        owner_ref: 12,
        member_refs: vec![13],
    });
    topology.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 13,
        member_refs: (34..38).collect(),
    });
    for (coedge, edge) in (34..38).zip([TARGET, 25, 26, 27]) {
        topology.coedge_topology.push(AsmHistoricalCoedge {
            coedge,
            owner_loop: 13,
            edge,
            next: 34 + (coedge - 33) % 4,
            previous: 34 + (coedge - 31) % 4,
            radial_next: if edge == TARGET { 31 } else { coedge },
        });
    }
    topology.coedge_topology[1].radial_next = 34;
    topology.persistent_subentity_tags = [("8", FACE), ("6", 12)]
        .map(|(token, entity_ref)| AsmHistoricalPersistentSubentityTag {
            discriminator: 0,
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref,
            selector: 1,
            token: token.into(),
            token_integer: 0,
            design_references: vec![i64::from(DESIGN_REFERENCE)].into(),
            ordinal: 0,
        })
        .to_vec()
        .into();
    topology
}

#[test]
fn an_extension_without_a_common_edge_takes_the_standard_reading() {
    for executed in [true, false] {
        for (kind, expected) in [
            (DesignFeatureKind::SurfaceExtend, Some(TARGET)),
            (DesignFeatureKind::SurfacePatch, None),
        ] {
            let names = ["8", "6", "-3", "3", "4", "5"].map(|name| (name, &[DESIGN_REFERENCE][..]));
            let mut records = decoded_with(kind.clone(), &names, &TWO_FACE_PROGRAM);
            assert!(records.operand.surface_patch_recipe_structure.is_some());
            assert!(records.operand.recipe_structure.is_some());
            let face = |slot: i64| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
            records.operand.candidate_faces = vec![face(FACE)];
            records.operand.recipe_references[0].candidate_faces = vec![face(FACE)];
            records.operand.recipe_references[1].candidate_faces = vec![face(12)];
            let operand = bound_records(records, executed, &two_face_topology());
            assert_eq!(operand.resolved_edge_slot, expected, "{kind:?} {executed}");
        }
    }
}

/// The two-clause and the standard reading of one program select edge 25 and
/// the target edge, or both select the target edge. A `SurfaceExtend` operand
/// keeps what the standard rules give.
#[test]
fn an_extension_keeps_the_standard_edge_and_its_losses() {
    let mut program = TWO_FACE_PROGRAM.to_vec();
    // The second clause names faces 1 and 3, so face 1 alone is common.
    program[28] = 3;
    // One topology entry in the first clause.
    program.splice(23..24, [1, 0, 4, 2, 1, 2, 3, 2, 3]);
    let names = ["8", "6", "-3", "3", "4", "5"].map(|name| (name, &[DESIGN_REFERENCE][..]));
    for (tail_edge, executed) in [(25, true), (25, false), (TARGET, true), (TARGET, false)] {
        let mut topology = two_face_topology();
        topology
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                discriminator: 0,
                entity_kind: AsmHistoricalEntityKind::Edge,
                entity_ref: tail_edge,
                selector: 1,
                token: "3".into(),
                token_integer: 0,
                design_references: vec![i64::from(DESIGN_REFERENCE)].into(),
                ordinal: 0,
            });
        let bind = |kind: &DesignFeatureKind, tail: bool| {
            let mut records = decoded_with(kind.clone(), &names, &program);
            assert!(records.operand.recipe_structure.is_some());
            let face = |slot: i64| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
            records.operand.candidate_faces = vec![face(FACE)];
            let references = &mut records.operand.recipe_references;
            references[0].candidate_faces = vec![face(FACE)];
            references[1].candidate_faces = vec![face(12)];
            references[3].candidate_edges =
                vec![EdgeId::mint(format!("f3d:brep:entity#{tail_edge}")).unwrap()];
            // The prologue names the shared edge reference of the clauses.
            records.operand.recipe_program[0] = 3;
            let structure = records.operand.surface_patch_recipe_structure.take();
            assert!(structure.is_some());
            if tail {
                records.operand.surface_patch_recipe_structure = structure;
            }
            bound_with_notes(records, executed, &topology)
        };
        let (patch, _) = bind(&DesignFeatureKind::SurfacePatch, true);
        assert_eq!(patch.resolved_edge_slot, Some(tail_edge), "{executed}");
        let (standard, standard_notes) = bind(&DesignFeatureKind::SurfaceExtend, false);
        assert_eq!(standard.resolved_edge_slot, Some(TARGET), "{executed}");
        assert!(!standard.recipe_selectors.is_empty(), "{executed}");
        let (mut extend, notes) = bind(&DesignFeatureKind::SurfaceExtend, true);
        assert_eq!(notes, standard_notes, "{tail_edge} {executed}");
        assert_eq!(extend.two_clause_edge_slot.0, None, "{executed}");
        extend.surface_patch_recipe_structure = None;
        assert_eq!(extend, standard, "{tail_edge} {executed}");
    }
}

/// The edge name has two Design references that list different edges of the
/// face, or edges that share only the target. A `SurfaceExtend` operand with
/// such a name takes no edge from the tail.
#[test]
fn a_patch_keeps_the_edge_of_the_first_design_reference() {
    let topology = topology([21, TARGET, 23, 24]);
    for (kind, first, second, expected) in [
        (
            DesignFeatureKind::SurfacePatch,
            vec![TARGET],
            vec![24],
            Some(TARGET),
        ),
        (
            DesignFeatureKind::SurfaceExtend,
            vec![TARGET],
            vec![24],
            None,
        ),
        (
            DesignFeatureKind::SurfacePatch,
            vec![TARGET, 24],
            vec![TARGET],
            None,
        ),
        (
            DesignFeatureKind::SurfaceExtend,
            vec![TARGET, 24],
            vec![TARGET],
            None,
        ),
    ] {
        let mut records = decoded(kind.clone());
        let edges = |slots: &[i64]| {
            slots
                .iter()
                .map(|slot| EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
                .collect::<Vec<_>>()
        };
        // The face name comes first, so ordinal one names the edge.
        let structure = records
            .operand
            .surface_patch_recipe_structure
            .as_mut()
            .unwrap();
        for clause in &mut structure.clauses {
            for ordinal in clause
                .face_reference_ordinals
                .iter_mut()
                .chain(&mut clause.edge_reference_ordinals)
            {
                *ordinal = match *ordinal {
                    0 => 1,
                    1 => 0,
                    other => other,
                };
            }
        }
        let references = &mut records.operand.recipe_references;
        references[0].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        references[1].operand_offset = Some(1);
        references[1].candidate_edges = edges(&first);
        let mut other = references[1].clone();
        other.candidate_edges = edges(&second);
        references.insert(2, other);
        let operand = bound_records(records, false, &topology);
        assert_eq!(
            operand.resolved_edge_slot, expected,
            "{kind:?} {first:?} {second:?}"
        );
    }
}

/// The face name is first. The second name has two Design references, so
/// ordinal two names its second reference by one count and the third name by
/// the other.
#[test]
fn a_patch_keeps_the_edge_that_counting_design_references_selects() {
    let topology = topology([21, TARGET, 23, 24]);
    for (kind, expected) in [
        (DesignFeatureKind::SurfacePatch, Some(TARGET)),
        (DesignFeatureKind::SurfaceExtend, None),
    ] {
        let mut records = decoded(kind.clone());
        let edge = |slot: i64| vec![EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()];
        let structure = records
            .operand
            .surface_patch_recipe_structure
            .as_mut()
            .unwrap();
        for (clause, edges) in structure.clauses.iter_mut().zip([[1, 2], [2, 3]]) {
            clause.face_reference_ordinals = vec![0];
            clause.edge_reference_ordinals = edges;
        }
        let references = &mut records.operand.recipe_references;
        references[0].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        references[1].operand_offset = Some(1);
        references[1].candidate_edges = edge(21);
        references[2].candidate_edges = edge(23);
        let mut other = references[1].clone();
        other.candidate_edges = edge(TARGET);
        references.insert(2, other);
        let operand = bound_records(records, false, &topology);
        assert_eq!(operand.resolved_edge_slot, expected, "{kind:?}");
    }
}

/// The names of `a_patch_keeps_the_edge_that_counting_design_references_selects`
/// with their entities bound in the entering state.
#[test]
fn an_executed_patch_keeps_the_edge_that_counting_design_references_selects() {
    const OTHER_REFERENCE: u32 = DESIGN_REFERENCE + 1;
    let mut topology = topology([21, TARGET, 23, 24]);
    topology.persistent_subentity_tags = [
        ("8", DESIGN_REFERENCE, AsmHistoricalEntityKind::Face, FACE),
        ("6", DESIGN_REFERENCE, AsmHistoricalEntityKind::Edge, 21),
        ("6", OTHER_REFERENCE, AsmHistoricalEntityKind::Edge, TARGET),
        ("-3", DESIGN_REFERENCE, AsmHistoricalEntityKind::Edge, 23),
    ]
    .map(
        |(token, reference, entity_kind, entity_ref)| AsmHistoricalPersistentSubentityTag {
            discriminator: 0,
            entity_kind,
            entity_ref,
            selector: 1,
            token: token.into(),
            token_integer: 0,
            design_references: vec![i64::from(reference)].into(),
            ordinal: 0,
        },
    )
    .to_vec()
    .into();
    let one = &[DESIGN_REFERENCE][..];
    let names = [
        ("8", one),
        ("6", &[DESIGN_REFERENCE, OTHER_REFERENCE][..]),
        ("-3", one),
        ("3", one),
    ];
    for (kind, expected) in [
        (DesignFeatureKind::SurfacePatch, Some(TARGET)),
        (DesignFeatureKind::SurfaceExtend, None),
    ] {
        let mut records = decoded_with(
            kind.clone(),
            &names,
            &crate::test_support::two_clause_edge_recipe::PROGRAM,
        );
        assert_eq!(records.operand.recipe_references.len(), 5);
        let structure = records
            .operand
            .surface_patch_recipe_structure
            .as_mut()
            .unwrap();
        for (clause, edges) in structure.clauses.iter_mut().zip([[1, 2], [2, 3]]) {
            clause.face_reference_ordinals = vec![0];
            clause.edge_reference_ordinals = edges;
        }
        let operand = bound_records(records, true, &topology);
        assert_eq!(operand.resolved_edge_slot, expected, "{kind:?}");
    }
}

#[test]
fn an_edge_in_each_of_two_terminal_states_binds_nothing() {
    let topology = topology([21, TARGET, 23, 24]);
    for kind in KINDS {
        let bind = |states: &[(i64, &AsmHistoricalTopology)]| {
            let mut records = decoded(kind.clone());
            let references = &mut records.operand.recipe_references;
            references[0].candidate_edges =
                vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
            references[1].candidate_faces =
                vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
            bind_active_edge_operand_for_scope(
                &mut records.operand,
                &records.scope,
                states,
                &mut crate::history::topology_cache::TopologyQueryCache::default(),
            )
            .unwrap();
            (
                records.operand.recipe_state_id,
                records.operand.resolved_edge_slot,
            )
        };
        assert_eq!(bind(&[(1, &topology)]), (Some(1), Some(TARGET)), "{kind:?}");
        assert_eq!(bind(&[(1, &topology), (4, &topology)]).1, None, "{kind:?}");
    }
}

#[test]
fn an_extension_takes_no_edge_from_a_face_name_of_two_faces() {
    let mut records = decoded(DesignFeatureKind::SurfaceExtend);
    let references = &mut records.operand.recipe_references;
    references[0].candidate_edges =
        vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
    references[1].candidate_faces = [FACE, 12]
        .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
        .to_vec();
    let operand = bound_records(records, false, &topology([21, TARGET, 23, 24]));
    assert_eq!(operand.resolved_edge_slot, None);
}

/// Both states have the face of the operand, so the standard rules take no
/// state. The first state has the face without its target edge, so the tail
/// selects the edge in the second state alone.
#[test]
fn the_terminal_fields_of_an_extension_and_its_edge_describe_one_state() {
    let first = topology([21, 25, 23, 24]);
    let second = topology([21, TARGET, 23, 24]);
    let mut other_face = two_face_topology();
    other_face.faces.retain(|face| *face == 12);
    let face = |slot: i64| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
    let bind = |candidate: i64, states: &[(i64, &AsmHistoricalTopology)]| {
        let mut records = decoded(DesignFeatureKind::SurfaceExtend);
        records.operand.candidate_faces = vec![face(candidate)];
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges =
            vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
        references[1].candidate_faces = vec![face(FACE)];
        let reading = bind_active_edge_operand_for_scope(
            &mut records.operand,
            &records.scope,
            states,
            &mut crate::history::topology_cache::TopologyQueryCache::default(),
        )
        .unwrap();
        (records.operand, reading)
    };
    let (bound, reading) = bind(FACE, &[(1, &first), (4, &second)]);
    assert_eq!(reading, EdgeReading::TwoClauseTailOfOneHistory);
    assert_eq!(bound.recipe_state_id, Some(4));
    assert_eq!(bound.resolved_edge_slot, Some(TARGET));
    assert_eq!(bound.terminal_candidate_faces, [face(FACE)]);
    assert_eq!(bound.terminal_boundary_edge_slots, [21, TARGET, 23, 24]);

    // State numbers are local to a history, so two histories can share one.
    let (shared, reading) = bind(FACE, &[(1, &first), (1, &second)]);
    assert_eq!(reading, EdgeReading::Plain);
    assert_eq!(shared.recipe_state_id, None);
    assert_eq!(shared.resolved_edge_slot, None);
    let (alone, _) = bind(12, &[(1, &other_face)]);
    assert_eq!(alone.recipe_state_id, Some(1));
    assert_eq!(alone.terminal_candidate_faces, [face(12)]);
    for other_state in [4, 1] {
        let (kept, reading) = bind(12, &[(1, &other_face), (other_state, &second)]);
        assert_eq!(kept, alone);
        assert_eq!(reading, EdgeReading::Plain);
        assert_eq!(kept.two_clause_edge_slot.0, None);
    }
}

#[test]
fn an_extension_takes_a_tail_edge_only_with_the_names_of_the_prologue() {
    let topology = topology([21, TARGET, 23, 24]);
    let bind = |kind: &DesignFeatureKind, word: usize, value: i32| {
        let mut records = decoded(kind.clone());
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges =
            vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        records.operand.recipe_program[word] = value;
        bound_records(records, false, &topology).resolved_edge_slot
    };
    for (word, value, expected) in [
        (0, 0, Some(TARGET)),
        (0, 2, None),
        (0, -1, None),
        (2, 2, None),
        (3, 2, None),
    ] {
        let extend = bind(&DesignFeatureKind::SurfaceExtend, word, value);
        assert_eq!(extend, expected, "{word} {value}");
        let patch = bind(&DesignFeatureKind::SurfacePatch, word, value);
        assert_eq!(patch, Some(TARGET), "{word} {value}");
    }
}

#[test]
fn an_extension_takes_a_tail_edge_only_from_a_standard_prefix_of_single_references() {
    let topology = topology([21, TARGET, 23, 24]);
    let bind = |change: &dyn Fn(&mut DesignEdgeOperand)| {
        let mut records = decoded(DesignFeatureKind::SurfaceExtend);
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges =
            vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        change(&mut records.operand);
        bound_records(records, false, &topology).resolved_edge_slot
    };
    assert_eq!(bind(&|_| {}), Some(TARGET));
    let grouped = |operand: &mut DesignEdgeOperand| {
        let mut prefix = operand.recipe_prefix_bytes.to_vec();
        prefix[14..18].copy_from_slice(&4u32.to_le_bytes());
        operand.recipe_prefix_bytes = prefix.into();
    };
    assert_eq!(bind(&grouped), None);
    let two_references = |operand: &mut DesignEdgeOperand| {
        let references = &mut operand.recipe_references;
        references[3].selector_offset = references[2].selector_offset;
    };
    assert_eq!(bind(&two_references), None);
    let two_names = |operand: &mut DesignEdgeOperand| {
        for reference in &mut operand.recipe_references[2..] {
            reference.operand_offset = Some(1);
        }
    };
    assert_eq!(bind(&two_names), None);
}

#[test]
fn a_second_bind_drops_an_edge_of_the_tail() {
    let mut records = decoded(DesignFeatureKind::SurfaceExtend);
    records.operand.two_clause_edge_slot.0 = Some(TARGET);
    records.operand.resolved_edge_slot = Some(TARGET);
    let operand = bound_records(records, true, &topology([21, 25, 23, 24]));
    assert_eq!(operand.resolved_edge_slot, None);
    assert_eq!(operand.two_clause_edge_slot.0, None);
}

/// `count` operands of one design with two histories. The tail selects its
/// edge in the terminal state of the second history alone.
#[test]
fn an_edge_of_one_of_several_histories_charges_the_history_assumption() {
    let histories = [
        ("f3d:history#1", 1, topology([21, 25, 23, 24])),
        ("f3d:history#2", 4, topology([21, TARGET, 23, 24])),
    ]
    .map(|(id, state_id, topology)| {
        let state = state_of(id, state_id, None, &topology);
        crate::test_support::history::history(id.into(), 0, None, false, vec![state])
    });
    for count in [1_u32, 20] {
        let mut records = decoded_with_the_tail_alone(DesignFeatureKind::SurfaceExtend);
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges =
            vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        let mut operands = vec![records.operand; usize::try_from(count).unwrap()];
        let (_, notes) = bind_edge_operand_history_candidates_with_notes(
            &mut operands,
            std::slice::from_ref(&records.scope),
            &[],
            crate::history::binding_histories::BindingHistories::Shared(&histories),
            &HashMap::new(),
        )
        .unwrap();
        let expected = operands
            .iter()
            .map(|operand| {
                assert_eq!(operand.recipe_state_id, Some(4));
                assert_eq!(operand.resolved_edge_slot, Some(TARGET));
                two_clause_tail_note(&operand.id, 4, TARGET, true)
            })
            .collect::<Vec<_>>();
        assert_eq!(notes, expected, "{count}");
        assert_eq!(
            notes[0].code,
            crate::loss::F3dLossCode::HistoricalEdgeSelectionTwoClauseTailAssumed.kind()
        );
    }
}

/// Two terminal states hold the candidate face, so the standard rules select
/// no edge in the design. In the one state in which the tail selects an edge,
/// they select the same edge or another one.
#[test]
fn a_history_that_the_tail_selects_charges_its_assumption_beside_the_standard_rules() {
    let mut program = TWO_FACE_PROGRAM.to_vec();
    program[28] = 3;
    program.splice(23..24, [1, 0, 4, 2, 1, 2, 3, 2, 3]);
    let names = ["8", "6", "-3", "3", "4", "5"].map(|name| (name, &[DESIGN_REFERENCE][..]));
    let first = topology([21, 28, 23, 24]);
    let second = two_face_topology();
    for (tail_edge, expected) in [(TARGET, Some(TARGET)), (25, None)] {
        let bind = |states: &[(i64, &AsmHistoricalTopology)]| {
            let mut records = decoded_with(DesignFeatureKind::SurfaceExtend, &names, &program);
            assert!(records.operand.recipe_structure.is_some());
            // The prologue names the shared edge reference of the clauses.
            records.operand.recipe_program[0] = 3;
            let face = |slot: i64| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
            records.operand.candidate_faces = vec![face(FACE)];
            let references = &mut records.operand.recipe_references;
            references[0].candidate_faces = vec![face(FACE)];
            references[1].candidate_faces = vec![face(12)];
            references[3].candidate_edges =
                vec![EdgeId::mint(format!("f3d:brep:entity#{tail_edge}")).unwrap()];
            let reading = bind_active_edge_operand_for_scope(
                &mut records.operand,
                &records.scope,
                states,
                &mut crate::history::topology_cache::TopologyQueryCache::default(),
            )
            .unwrap();
            (records.operand, reading)
        };
        let (alone, reading) = bind(&[(4, &second)]);
        assert_eq!(alone.resolved_edge_slot, Some(TARGET), "{tail_edge}");
        assert_eq!(reading, EdgeReading::Plain, "{tail_edge}");
        let (chosen, reading) = bind(&[(1, &first), (4, &second)]);
        assert_eq!(chosen.resolved_edge_slot, expected, "{tail_edge}");
        assert_eq!(chosen.two_clause_edge_slot.0, expected, "{tail_edge}");
        let assumed = expected.map_or(EdgeReading::Plain, |_| {
            EdgeReading::TwoClauseTailOfOneHistory
        });
        assert_eq!(reading, assumed, "{tail_edge}");
    }
}
