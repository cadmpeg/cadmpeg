// SPDX-License-Identifier: Apache-2.0
//! Binding of an edge operand through the two-clause recipe tail.

use crate::history::edge_operand_history::bind_edge_operand_history_candidates;
use crate::history_records::{
    AsmDeltaState, AsmHistoricalCoedge, AsmHistoricalPersistentSubentityTag, AsmHistoricalRelation,
    AsmHistoricalTopology,
};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
use crate::records::topology::edge_identity::DesignEdgeOperand;
use crate::test_support::two_clause_edge_recipe::{
    decoded, decoded_with, Decoded, DESIGN_REFERENCE, NAMES, TWO_FACE_PROGRAM,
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
        entity_kind,
        entity_ref,
        selector: 1,
        token: NAMES[name].into(),
        token_integer: 0,
        design_references: vec![i64::from(DESIGN_REFERENCE)],
        ordinal: 0,
    };
    let mut stored = edges.to_vec();
    if !stored.contains(&TARGET) {
        stored.push(TARGET);
    }
    stored.sort_unstable();
    AsmHistoricalTopology {
        faces: vec![FACE],
        loops: vec![11],
        edges: stored,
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
    mut records: Decoded,
    executed: bool,
    topology: &AsmHistoricalTopology,
) -> DesignEdgeOperand {
    let state = |state_id, next_ref| {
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
            Some(topology.clone()),
            Vec::new(),
        )
    };
    let states = if executed {
        vec![state(2, Some(1)), state(1, None)]
    } else {
        vec![state(1, None)]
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
    bind_edge_operand_history_candidates(
        std::slice::from_mut(&mut records.operand),
        std::slice::from_ref(&records.scope),
        &[],
        crate::history::binding_histories::BindingHistories::Shared(std::slice::from_ref(&history)),
        &scope_histories,
    )
    .unwrap();
    records.operand
}

#[test]
fn a_two_clause_recipe_binds_its_common_edge_in_the_entering_state() {
    for kind in KINDS {
        let operand = bound(kind.clone(), true, [21, TARGET, 23, 24]);
        assert_eq!(operand.recipe_state_id, Some(1), "{kind:?}");
        assert_eq!(operand.resolved_edge_slot, Some(TARGET), "{kind:?}");
        assert_eq!(
            crate::design::edge_resolve::resolved_edge_operand(&operand),
            Some(TARGET),
            "{kind:?}"
        );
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

#[test]
fn clause_ordinals_count_names_and_not_their_design_references() {
    let mut operand = decoded(DesignFeatureKind::SurfaceExtend).operand;
    let references = &mut operand.recipe_references;
    references[0].operand_offset = Some(1);
    references[0].candidate_edges = Vec::new();
    references[1].candidate_faces = vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
    let mut second = references[0].clone();
    second.candidate_edges = vec![EdgeId::mint(format!("f3d:brep:entity#{TARGET}")).unwrap()];
    references.insert(1, second);
    let topology = topology([21, TARGET, 23, 24]);
    let slot = |references: &[crate::records::dimensions::DesignRecipeReference]| {
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            operand.surface_patch_recipe_structure.as_ref(),
            references,
            &topology,
            &mut crate::history::topology_cache::TopologyQueryCache::default(),
        )
    };
    assert_eq!(slot(&operand.recipe_references), Some(TARGET));

    let mut repeated = operand.recipe_references.clone();
    let face = repeated[2].candidate_faces[0].clone();
    repeated[2].candidate_faces.push(face);
    assert_eq!(slot(&repeated), None);

    let mut unnamed = operand.recipe_references.clone();
    unnamed[2].candidate_faces.clear();
    assert_eq!(slot(&unnamed), None);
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
            entity_kind: AsmHistoricalEntityKind::Face,
            entity_ref,
            selector: 1,
            token: token.into(),
            token_integer: 0,
            design_references: vec![i64::from(DESIGN_REFERENCE)],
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

#[test]
fn the_common_edge_precedes_the_edge_of_the_standard_reading() {
    let mut program = TWO_FACE_PROGRAM;
    // The second clause names faces 1 and 3, so face 1 alone is common.
    program[28] = 3;
    let mut topology = two_face_topology();
    topology
        .persistent_subentity_tags
        .push(AsmHistoricalPersistentSubentityTag {
            entity_kind: AsmHistoricalEntityKind::Edge,
            entity_ref: 25,
            selector: 1,
            token: "3".into(),
            token_integer: 0,
            design_references: vec![i64::from(DESIGN_REFERENCE)],
            ordinal: 0,
        });
    let names = ["8", "6", "-3", "3", "4", "5"].map(|name| (name, &[DESIGN_REFERENCE][..]));
    for executed in [true, false] {
        for kind in KINDS {
            let mut records = decoded_with(kind.clone(), &names, &program);
            let face = |slot: i64| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
            records.operand.candidate_faces = vec![face(FACE)];
            let references = &mut records.operand.recipe_references;
            references[0].candidate_faces = vec![face(FACE)];
            references[1].candidate_faces = vec![face(12)];
            references[3].candidate_edges = vec![EdgeId::mint("f3d:brep:entity#25").unwrap()];
            let mut standard = records.operand.clone();
            let operand = bound_records(records, executed, &topology);
            assert_eq!(operand.resolved_edge_slot, Some(25), "{kind:?} {executed}");
            if kind == DesignFeatureKind::SurfaceExtend {
                standard.surface_patch_recipe_structure = None;
                let mut records = decoded_with(kind.clone(), &names, &program);
                records.operand = standard;
                let operand = bound_records(records, executed, &topology);
                assert_eq!(operand.resolved_edge_slot, Some(TARGET), "{executed}");
            }
        }
    }
}

#[test]
fn the_edge_that_every_design_reference_lists_precedes_the_others() {
    let mut operand = decoded(DesignFeatureKind::SurfaceExtend).operand;
    let edges = |slots: &[i64]| {
        slots
            .iter()
            .map(|slot| EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .collect::<Vec<_>>()
    };
    let topology = topology([21, TARGET, 23, 24]);
    let references = &mut operand.recipe_references;
    references[0].operand_offset = Some(1);
    references[1].candidate_faces = vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
    references.insert(1, references[0].clone());
    let mut slot = |first: &[i64], second: &[i64]| {
        operand.recipe_references[0].candidate_edges = edges(first);
        operand.recipe_references[1].candidate_edges = edges(second);
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            operand.surface_patch_recipe_structure.as_ref(),
            &operand.recipe_references,
            &topology,
            &mut crate::history::topology_cache::TopologyQueryCache::default(),
        )
    };
    assert_eq!(slot(&[TARGET], &[TARGET, 24]), Some(TARGET));
    assert_eq!(slot(&[TARGET], &[]), Some(TARGET));
    assert_eq!(slot(&[TARGET], &[24]), None);
}

#[test]
fn the_face_that_every_design_reference_lists_precedes_the_others() {
    let mut operand = decoded(DesignFeatureKind::SurfaceExtend).operand;
    let faces = |slots: &[i64]| {
        slots
            .iter()
            .map(|slot| FaceId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
            .collect::<Vec<_>>()
    };
    let references = &mut operand.recipe_references;
    references[0].candidate_edges = [21, 25]
        .map(|slot| EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap())
        .to_vec();
    references[1].operand_offset = Some(1);
    references[1].candidate_faces = faces(&[FACE]);
    references.insert(2, references[1].clone());
    references[2].candidate_faces = faces(&[FACE, 12]);
    let slot = |references: &[crate::records::dimensions::DesignRecipeReference]| {
        crate::history::edge_operand_history::surface_patch_edge_operand_slot(
            operand.surface_patch_recipe_structure.as_ref(),
            references,
            &two_face_topology(),
            &mut crate::history::topology_cache::TopologyQueryCache::default(),
        )
    };
    assert_eq!(slot(&operand.recipe_references), Some(21));
    let mut disjoint = operand.recipe_references.clone();
    disjoint[2].candidate_faces = faces(&[12]);
    assert_eq!(slot(&disjoint), None);
}

/// The edge name has two Design references that list different edges of the
/// face, or edges that share only the target.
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
            Some(TARGET),
        ),
        (
            DesignFeatureKind::SurfaceExtend,
            vec![TARGET, 24],
            vec![TARGET],
            Some(TARGET),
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
        (DesignFeatureKind::SurfacePatch, TARGET),
        (DesignFeatureKind::SurfaceExtend, 23),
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
        assert_eq!(operand.resolved_edge_slot, Some(expected), "{kind:?}");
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
            entity_kind,
            entity_ref,
            selector: 1,
            token: token.into(),
            token_integer: 0,
            design_references: vec![i64::from(reference)],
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
        (DesignFeatureKind::SurfacePatch, TARGET),
        (DesignFeatureKind::SurfaceExtend, 23),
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
        assert_eq!(operand.resolved_edge_slot, Some(expected), "{kind:?}");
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
            crate::history::edge_operand_history::bind_active_edge_operand_for_scope(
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
