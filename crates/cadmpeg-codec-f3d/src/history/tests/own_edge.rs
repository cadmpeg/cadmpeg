// SPDX-License-Identifier: Apache-2.0
//! Edges that edge recipes name by a reference of their own.

use super::one_side_recipes::{bind_recipe, Names};
use crate::history_records::{
    AsmHistoricalCoedge, AsmHistoricalPersistentSubentityTag, AsmHistoricalRelation,
    AsmHistoricalTopology,
};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

/// Two faces of a sheet, each with one free edge, and their common edge.
const FACES: [i64; 2] = [10, 20];
const FREE: [i64; 2] = [30, 32];
const COMMON: i64 = 31;

/// The sheet with a name on each face, and the name `edge` on each of `named`.
fn sheet(named: &[i64]) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology {
        faces: FACES.to_vec(),
        edges: vec![FREE[0], COMMON, FREE[1]],
        ..AsmHistoricalTopology::default()
    };
    let tag = |entity_kind, entity_ref, token: &str| AsmHistoricalPersistentSubentityTag {
        entity_kind,
        entity_ref,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        design_references: vec![50],
        ordinal: 0,
    };
    for ((face, free), token) in FACES.into_iter().zip(FREE).zip(["first", "second"]) {
        let loop_ = 10 * face;
        let [outer, inner] = [loop_ + 1, loop_ + 2];
        topology.loops.push(loop_);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_],
        });
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: vec![outer, inner],
        });
        topology.coedges.extend([outer, inner]);
        let radial = if face == FACES[0] { 202 } else { 102 };
        for (coedge, edge, other, radial_next) in
            [(outer, free, inner, outer), (inner, COMMON, outer, radial)]
        {
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge,
                owner_loop: loop_,
                edge,
                next: other,
                previous: other,
                radial_next,
            });
        }
        topology
            .persistent_subentity_tags
            .push(tag(AsmHistoricalEntityKind::Face, face, token));
    }
    for edge in named {
        topology
            .persistent_subentity_tags
            .push(tag(AsmHistoricalEntityKind::Edge, *edge, "edge"));
    }
    topology
}

const REFERENCES: [Names<'static>; 3] = [
    &[("edge", &[50])],
    &[("first", &[50])],
    &[("second", &[50])],
];

/// The program of a recipe whose prelude counts one face.
const FREE_EDGE: [i32; 19] = [
    0, -1, 1, 1, -1, 2, -1, 1, 1, -1, 0, 0, -1, 1, 1, -1, 0, 0, -1,
];
/// The program of a recipe whose prelude counts two faces.
const TWO_FACES: [i32; 17] = [0, -1, 2, 1, -1, 2, -1, 1, -1, 2, 1, -1, 2, -1, 0, 0, -1];

/// The edge that a `Loft` recipe `program` selects where `named` carry the
/// name of its reference to the edge.
fn selected(program: &[i32], named: &[i64]) -> Option<i64> {
    let (edge, notes) = selected_in(DesignFeatureKind::Loft, program, &REFERENCES, sheet(named));
    assert!(notes.is_empty(), "{notes:?}");
    edge
}

fn selected_in(
    kind: DesignFeatureKind,
    program: &[i32],
    references: &[Names<'_>],
    before: AsmHistoricalTopology,
) -> (Option<i64>, Vec<String>) {
    let (operand, notes) = bind_recipe(kind, program, references, before, sheet(&[]));
    assert!(operand.recipe_structure.is_some());
    (operand.resolved_edge_slot, notes)
}

/// The sheet whose first free edge carries the name `edge`, and whose second
/// face and its free edge carry the names of the first ones under `reference`.
fn sheet_with_second_names(reference: i64) -> AsmHistoricalTopology {
    let mut topology = sheet(&[FREE[0]]);
    let second = topology
        .persistent_subentity_tags
        .iter()
        .filter(|tag| tag.token != "second")
        .cloned()
        .map(|mut tag| {
            tag.entity_ref = match tag.entity_kind {
                AsmHistoricalEntityKind::Face => FACES[1],
                _ => FREE[1],
            };
            tag.design_references = vec![reference];
            tag
        })
        .collect::<Vec<_>>();
    topology.persistent_subentity_tags.extend(second);
    topology
}

#[test]
fn a_negative_design_reference_names_no_edge_and_no_face() {
    let references: [Names<'_>; 3] = [
        &[("edge", &[50, -60])],
        &[("first", &[50, -60])],
        &[("second", &[50])],
    ];
    let (edge, _) = selected_in(
        DesignFeatureKind::Loft,
        &FREE_EDGE,
        &references,
        sheet_with_second_names(-60),
    );
    assert_eq!(edge, Some(FREE[0]));
}

#[test]
fn two_edges_with_the_names_select_none_of_the_two() {
    let references: [Names<'_>; 3] = [
        &[("edge", &[50, 60])],
        &[("first", &[50, 60])],
        &[("second", &[50])],
    ];
    let (edge, _) = selected_in(
        DesignFeatureKind::Loft,
        &FREE_EDGE,
        &references,
        sheet_with_second_names(60),
    );
    assert!(edge.is_none_or(|edge| !FREE.contains(&edge)));
}

#[test]
fn a_recipe_that_counts_one_face_names_a_free_edge() {
    assert_eq!(selected(&FREE_EDGE, &[FREE[0]]), Some(FREE[0]));
    // Of the edges that carry the name, one is free and bounds the face.
    assert_eq!(selected(&FREE_EDGE, &[FREE[0], COMMON]), Some(FREE[0]));
    assert_eq!(selected(&FREE_EDGE, &[COMMON]), None);
    assert_eq!(selected(&FREE_EDGE, &[]), None);
}

#[test]
fn an_edge_away_from_the_counted_face_is_not_selected() {
    let references: [Names<'_>; 3] = [
        &[("edge", &[50])],
        &[("first", &[50])],
        &[("no face", &[50])],
    ];
    let (edge, _) = selected_in(
        DesignFeatureKind::Loft,
        &FREE_EDGE,
        &references,
        sheet(&[FREE[1]]),
    );
    assert_eq!(edge, None);
}

#[test]
fn a_sweep_path_that_its_own_reference_alone_selects_is_assumed() {
    let select = |kind, named: &[i64]| selected_in(kind, &FREE_EDGE, &REFERENCES, sheet(named));
    // The faces of the recipe admit both free edges, and the counted face one.
    let assumed = vec!["history.sweep-own-edge-assumed".to_owned()];
    assert_eq!(
        select(DesignFeatureKind::Sweep, &FREE),
        (Some(FREE[0]), assumed)
    );
    assert_eq!(
        select(DesignFeatureKind::Loft, &FREE),
        (Some(FREE[0]), Vec::new())
    );
    // The faces of the recipe select the same edge.
    assert_eq!(
        select(DesignFeatureKind::Sweep, &[FREE[0]]),
        (Some(FREE[0]), Vec::new())
    );
}

#[test]
fn a_recipe_that_counts_two_faces_names_their_common_edge() {
    assert_eq!(selected(&TWO_FACES, &[COMMON]), Some(COMMON));
    assert_eq!(selected(&TWO_FACES, &[FREE[0], COMMON]), Some(COMMON));
}
