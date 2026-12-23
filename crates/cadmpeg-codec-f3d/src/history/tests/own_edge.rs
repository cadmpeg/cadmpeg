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
    let (operand, notes) = bind_recipe(
        DesignFeatureKind::Loft,
        program,
        &REFERENCES,
        sheet(named),
        sheet(&[]),
    );
    assert!(operand.recipe_structure.is_some());
    assert!(notes.is_empty(), "{notes:?}");
    operand.resolved_edge_slot
}

#[test]
fn a_recipe_that_counts_one_face_names_a_free_edge() {
    assert_eq!(selected(&FREE_EDGE, &[FREE[0]]), Some(FREE[0]));
    // Of the edges that carry the name, one is free and bounds the face.
    assert_eq!(selected(&FREE_EDGE, &[FREE[0], COMMON]), Some(FREE[0]));
    assert_eq!(selected(&FREE_EDGE, &[COMMON]), None);
    assert_eq!(selected(&FREE_EDGE, &[FREE[1]]), None);
    assert_eq!(selected(&FREE_EDGE, &[]), None);
}

#[test]
fn a_recipe_that_counts_two_faces_names_their_common_edge() {
    assert_eq!(selected(&TWO_FACES, &[COMMON]), Some(COMMON));
    assert_eq!(selected(&TWO_FACES, &[FREE[0], COMMON]), Some(COMMON));
}
