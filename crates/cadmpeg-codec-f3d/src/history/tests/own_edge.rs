// SPDX-License-Identifier: Apache-2.0
//! Edges that edge recipes name by a reference of their own.

use super::one_side_recipes::{bind_recipe, Names};
use crate::history::own_edge::own_edge;
use crate::history::selection::EdgeContextIndex;
use crate::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalRelation, AsmHistoricalTopology,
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
        faces: FACES.to_vec().into(),
        edges: vec![FREE[0], COMMON, FREE[1]].into(),
        ..AsmHistoricalTopology::default()
    };
    let tag = |entity_kind, entity_ref, token: &str| AsmHistoricalPersistentSubentityTag {
        entity_kind,
        entity_ref,
        selector: 1,
        token: token.into(),
        token_integer: 0,
        discriminator: 0,
        design_references: vec![50].into(),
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
        .filter(|tag| tag.token.as_ref() != "second")
        .cloned()
        .map(|mut tag| {
            tag.entity_ref = match tag.entity_kind {
                AsmHistoricalEntityKind::Face => FACES[1],
                _ => FREE[1],
            };
            tag.design_references = vec![reference].into();
            tag
        })
        .collect::<Vec<_>>();
    topology.persistent_subentity_tags.extend(second);
    topology
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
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
fn two_edges_with_the_names_are_no_own_edge() {
    let references: [Names<'_>; 3] = [
        &[("edge", &[50, 60])],
        &[("first", &[50, 60])],
        &[("second", &[50])],
    ];
    let own = |topology: &AsmHistoricalTopology| {
        let (operand, _) = bind_recipe(
            DesignFeatureKind::Loft,
            &FREE_EDGE,
            &references,
            topology.clone(),
            sheet(&[]),
        );
        own_edge(&operand, topology, &EdgeContextIndex::new(topology))
    };
    assert_eq!(own(&sheet(&[FREE[0]])), Some(FREE[0]));
    assert_eq!(own(&sheet_with_second_names(60)), None);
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
fn a_sweep_path_and_a_loft_section_take_the_edge_of_their_own_reference() {
    // The faces of the recipe admit both free edges, and the counted face one.
    for kind in [DesignFeatureKind::Sweep, DesignFeatureKind::Loft] {
        let selected = selected_in(kind, &FREE_EDGE, &REFERENCES, sheet(&FREE));
        assert_eq!(selected, (Some(FREE[0]), Vec::new()));
    }
}

#[test]
fn a_recipe_that_counts_two_faces_names_their_common_edge() {
    assert_eq!(selected(&TWO_FACES, &[COMMON]), Some(COMMON));
    assert_eq!(selected(&TWO_FACES, &[FREE[0], COMMON]), Some(COMMON));
}

const FIRST_NAME: &str = "history.edge-first-name-assumed";

/// The prefix references whose edge and first face have the names of both
/// Design references of [`sheet_with_second_names`]`(60)`.
const TWO_NAMES: [Names<'static>; 3] = [
    &[("edge", &[50, 60])],
    &[("first", &[50, 60])],
    &[("second", &[50])],
];

#[test]
fn the_first_design_reference_selects_among_equal_evidence() {
    for kind in [DesignFeatureKind::Sweep, DesignFeatureKind::Loft] {
        let selected = selected_in(kind, &FREE_EDGE, &TWO_NAMES, sheet_with_second_names(60));
        assert_eq!(selected, (Some(FREE[0]), vec![FIRST_NAME.to_owned()]));
    }
}

#[test]
fn two_edges_of_the_first_design_reference_select_nothing() {
    let selected = selected_in(
        DesignFeatureKind::Loft,
        &FREE_EDGE,
        &REFERENCES,
        sheet_with_second_names(50),
    );
    assert_eq!(selected, (None, Vec::new()));
}

#[test]
fn an_edge_that_only_a_negative_design_reference_marks_is_assumed() {
    let mut before = sheet(&[FREE[0]]);
    for tag in &mut before.persistent_subentity_tags {
        if tag.entity_kind == AsmHistoricalEntityKind::Edge {
            tag.design_references = vec![-60].into();
        }
    }
    let references: [Names<'_>; 3] = [
        &[("edge", &[-60])],
        &[("first", &[50])],
        &[("second", &[50])],
    ];
    let selected = selected_in(DesignFeatureKind::Loft, &FREE_EDGE, &references, before);
    assert_eq!(selected, (Some(FREE[0]), vec![FIRST_NAME.to_owned()]));
}

#[test]
fn the_tag_with_the_complete_reference_list_of_the_name_selects_the_edge() {
    // The tag of the second free edge holds `list`, that of the first `[50]`.
    let selected = |name: &'static [i64], list: &[i64]| {
        let mut before = sheet_with_second_names(50);
        for tag in &mut before.persistent_subentity_tags {
            if tag.entity_ref == FREE[1] {
                tag.design_references = list.into();
            }
        }
        let own = [("edge", name)];
        let references: [Names<'_>; 3] = [&own, &[("first", &[50])], &[("second", &[50])]];
        selected_in(DesignFeatureKind::Loft, &FREE_EDGE, &references, before)
    };
    assert_eq!(selected(&[50, 60], &[50, 60]), (Some(FREE[1]), Vec::new()));
    assert_eq!(
        selected(&[50, -60], &[50, -60]),
        (Some(FREE[1]), Vec::new())
    );
    // Both tags hold the complete name, and the first one holds nothing else.
    assert_eq!(
        selected(&[50], &[50, -60]),
        (Some(FREE[0]), vec![FIRST_NAME.to_owned()])
    );
}

#[test]
fn the_edges_that_the_clauses_name_at_the_ends_select_the_edge() {
    // Each clause names the prefix reference to the edge at its end.
    const ENDS: [i32; 39] = [
        0, -1, 1, 1, -1, 2, -1, 1, 1, -1, 2, 2, -1, 0, 0, -1, 0, -1, 0, 0, -1, 0, -1, 1, 1, -1, 2,
        3, -1, 0, 0, -1, 0, -1, 0, 0, -1, 0, -1,
    ];
    const NEIGHBORS: [i64; 2] = [40, 41];
    // The tag of the first free edge holds `list`, that of the second `[50]`.
    let bound = |name: &'static [i64], list: &[i64], met: [i64; 2]| {
        let own = [("edge", name)];
        let references: [Names<'_>; 4] = [
            &own,
            &[("first", &[50])],
            &[("left", &[50])],
            &[("right", &[50])],
        ];
        let mut before = sheet_with_second_names(50);
        for tag in &mut before.persistent_subentity_tags {
            if tag.entity_ref == FREE[0] {
                tag.design_references = list.into();
            }
        }
        before.edges.extend(NEIGHBORS);
        before.vertices.extend(1..=8);
        let ends = [
            (FREE[0], 1, 2),
            (FREE[1], 3, 4),
            (NEIGHBORS[0], met[0], 7),
            (NEIGHBORS[1], 8, met[1]),
        ];
        for (edge, start_vertex, end_vertex) in ends {
            before.edge_vertices.push(AsmHistoricalEdge {
                edge,
                start_vertex,
                end_vertex,
            });
        }
        for (entity_ref, token) in NEIGHBORS.into_iter().zip(["left", "right"]) {
            before
                .persistent_subentity_tags
                .push(AsmHistoricalPersistentSubentityTag {
                    entity_kind: AsmHistoricalEntityKind::Edge,
                    entity_ref,
                    selector: 1,
                    token: token.into(),
                    token_integer: 0,
                    discriminator: 0,
                    design_references: vec![50].into(),
                    ordinal: 0,
                });
        }
        selected_in(DesignFeatureKind::Loft, &ENDS, &references, before)
    };
    let selected = |met| bound(&[50], &[50], met);
    assert_eq!(selected([1, 2]), (Some(FREE[0]), Vec::new()));
    assert_eq!(selected([4, 3]), (Some(FREE[1]), Vec::new()));
    // Each edge meets one of the two neighbors.
    assert_eq!(selected([1, 3]), (None, Vec::new()));

    // The complete list and the clauses name the first edge, then disagree.
    let listed = |met| bound(&[50, 60], &[50, 60], met);
    assert_eq!(listed([1, 2]), (Some(FREE[0]), Vec::new()));
    assert_eq!(listed([4, 3]), (Some(FREE[0]), vec![FIRST_NAME.to_owned()]));
    // No edge lies between the two neighbors.
    assert_eq!(listed([1, 3]), (Some(FREE[0]), vec![FIRST_NAME.to_owned()]));
}

#[test]
fn an_edge_of_a_face_that_the_recipe_does_not_count_is_not_selected() {
    // Both edges of the counted faces carry the first Design reference. The
    // free edge of a third face has a tag with the exact list of the name.
    const FACE: i64 = 40;
    const EDGE: i64 = 33;
    let mut before = sheet_with_second_names(50);
    for tag in &mut before.persistent_subentity_tags {
        if tag.entity_kind == AsmHistoricalEntityKind::Edge {
            tag.design_references = vec![50, 70].into();
        }
    }
    before.faces.push(FACE);
    before.edges.push(EDGE);
    before.loops.push(400);
    before.coedges.push(401);
    before.face_loops.push(AsmHistoricalRelation {
        owner_ref: FACE,
        member_refs: vec![400],
    });
    before.loop_coedges.push(AsmHistoricalRelation {
        owner_ref: 400,
        member_refs: vec![401],
    });
    before.coedge_topology.push(AsmHistoricalCoedge {
        coedge: 401,
        owner_loop: 400,
        edge: EDGE,
        next: 401,
        previous: 401,
        radial_next: 401,
    });
    for (entity_kind, entity_ref, token) in [
        (AsmHistoricalEntityKind::Edge, EDGE, "edge"),
        (AsmHistoricalEntityKind::Face, FACE, "third"),
    ] {
        before
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind,
                entity_ref,
                selector: 1,
                token: token.into(),
                token_integer: 0,
                discriminator: 0,
                design_references: vec![50].into(),
                ordinal: 0,
            });
    }
    let references: [Names<'_>; 3] = [&[("edge", &[50])], &[("first", &[50])], &[("third", &[50])]];
    let selected = selected_in(DesignFeatureKind::Loft, &FREE_EDGE, &references, before);
    assert_eq!(selected, (None, Vec::new()));
}

#[test]
fn a_proof_from_the_plain_faces_precedes_an_assumed_name() {
    // The first side names the second reference by its one-based number.
    const PROGRAM: [i32; 19] = [
        0, -1, 1, 1, -1, 2, -1, 1, 2, -1, 0, 0, -1, 1, 2, -1, 0, 0, -1,
    ];
    let mut before = sheet_with_second_names(60);
    for row in &mut before.loop_coedges {
        row.member_refs.truncate(1);
    }
    for row in &mut before.coedge_topology {
        row.next = row.coedge;
        row.previous = row.coedge;
    }
    // Both faces carry the reference of the recipe. The attribute of the first
    // one holds a discriminator, so that only the name of the face adds it.
    for (face, discriminator, ordinal) in [(FACES[0], 5, 1), (FACES[1], 0, 0)] {
        before
            .persistent_subentity_tags
            .push(AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref: face,
                selector: 1,
                token: "recipe".into(),
                token_integer: 0,
                discriminator,
                design_references: vec![23].into(),
                ordinal,
            });
    }
    before
        .persistent_subentity_tags
        .sort_by_key(|tag| tag.entity_ref);
    let selected = selected_in(DesignFeatureKind::Loft, &PROGRAM, &TWO_NAMES, before);
    assert_eq!(selected, (Some(FREE[1]), Vec::new()));
}
