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
use crate::test_support::two_clause_edge_recipe::{decoded, DESIGN_REFERENCE, NAMES};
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
            Some(topology(edges)),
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
    } else {
        let edge = |slot: i64| vec![EdgeId::mint(format!("f3d:brep:entity#{slot}")).unwrap()];
        let references = &mut records.operand.recipe_references;
        references[0].candidate_edges = edge(TARGET);
        references[1].candidate_faces =
            vec![FaceId::mint(format!("f3d:brep:entity#{FACE}")).unwrap()];
        references[2].candidate_edges = edge(21);
        references[3].candidate_edges = edge(23);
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
