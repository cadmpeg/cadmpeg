// SPDX-License-Identifier: Apache-2.0
//! Edges that the two endpoint clauses of a `Fillet`, `Chamfer`, `EdgeFlange` or
//! `Hem` recipe bind.

use super::one_side_recipes::{bind_recipe, bind_recipe_updating, Names};
use crate::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalRelation, AsmHistoricalTopology,
};
use crate::records::feature::scope::DesignFeatureKind;
use crate::records::topology::body_recipe::AsmHistoricalEntityKind;

/// The top face and the front face of a block. A notch cuts their common edge
/// into two.
const TOP: i64 = 21;
const FRONT: i64 = 22;
/// The end faces of the block.
const ENDS: [i64; 2] = [23, 24];
/// The walls of the notch that meet the front face.
const WALLS: [i64; 2] = [27, 28];

/// The loops of the notched block: the vertices of each face, counterclockwise
/// as seen from outside.
const BLOCK: [(i64, &[i64]); 10] = [
    (TOP, &[1, 5, 7, 8, 6, 4, 3, 2]),
    (FRONT, &[11, 14, 4, 6, 16, 15, 5, 1]),
    (ENDS[0], &[11, 1, 2, 12]),
    (ENDS[1], &[14, 13, 3, 4]),
    (25, &[13, 12, 2, 3]),
    (26, &[11, 12, 13, 14]),
    (WALLS[0], &[5, 15, 17, 7]),
    (WALLS[1], &[6, 8, 18, 16]),
    (29, &[7, 17, 18, 8]),
    (30, &[15, 16, 18, 17]),
];
/// The two parts of the edge between the top face and the front face.
const LEFT: i64 = edge(1, 5);
const RIGHT: i64 = edge(6, 4);
/// The edge between the top face and the first end face.
const TOP_END: i64 = edge(1, 2);

/// The edge between two vertices of the block.
const fn edge(start: i64, end: i64) -> i64 {
    if start < end {
        100 * start + end
    } else {
        100 * end + start
    }
}

/// The start vertex and the end vertex of each side of a loop.
fn sides(vertices: &[i64]) -> impl Iterator<Item = (i64, i64)> + '_ {
    let ends = vertices.iter().cycle().skip(1);
    vertices.iter().copied().zip(ends.copied())
}

/// The block without the edges `deleted`. `names` gives the token and the
/// Design references of each named face.
fn block(names: &[(i64, &str, &[i64])], deleted: &[i64]) -> AsmHistoricalTopology {
    solid(&BLOCK, names, deleted)
}

/// The solid of the face loops `faces` without the edges `deleted`.
fn solid(
    faces: &[(i64, &[i64])],
    names: &[(i64, &str, &[i64])],
    deleted: &[i64],
) -> AsmHistoricalTopology {
    let mut topology = AsmHistoricalTopology::default();
    for &(face, vertices) in faces {
        topology.faces.push(face);
        let loop_ = 30 + face;
        topology.loops.push(loop_);
        topology.face_loops.push(AsmHistoricalRelation {
            owner_ref: face,
            member_refs: vec![loop_],
        });
        let edges = sides(vertices)
            .map(|(start, end)| (edge(start, end), start, end))
            .filter(|(edge, ..)| !deleted.contains(edge))
            .collect::<Vec<_>>();
        let coedge = |face: i64, edge: i64| 10_000 * face + edge;
        for (ordinal, &(slot, start, end)) in edges.iter().enumerate() {
            let next = edges[(ordinal + 1) % edges.len()].0;
            let previous = edges[(ordinal + edges.len() - 1) % edges.len()].0;
            let other = faces
                .iter()
                .find(|(_, vertices)| sides(vertices).any(|side| side == (end, start)))
                .unwrap()
                .0;
            topology.coedges.push(coedge(face, slot));
            topology.coedge_topology.push(AsmHistoricalCoedge {
                coedge: coedge(face, slot),
                owner_loop: loop_,
                edge: slot,
                next: coedge(face, next),
                previous: coedge(face, previous),
                radial_next: coedge(other, slot),
            });
            if start < end {
                topology.edges.push(slot);
                topology.edge_vertices.push(AsmHistoricalEdge {
                    edge: slot,
                    start_vertex: start,
                    end_vertex: end,
                });
                topology.vertices.extend([start, end]);
            }
        }
        topology.loop_coedges.push(AsmHistoricalRelation {
            owner_ref: loop_,
            member_refs: edges.iter().map(|(slot, ..)| coedge(face, *slot)).collect(),
        });
    }
    topology.vertices.sort_unstable();
    topology.vertices.dedup();
    topology.edges.sort_unstable();
    topology.edge_vertices.sort_unstable_by_key(|row| row.edge);
    topology.coedges.sort_unstable();
    topology
        .coedge_topology
        .sort_unstable_by_key(|row| row.coedge);
    topology.persistent_subentity_tags = names
        .iter()
        .map(
            |&(entity_ref, token, design_references)| AsmHistoricalPersistentSubentityTag {
                entity_kind: AsmHistoricalEntityKind::Face,
                entity_ref,
                selector: 1,
                token: token.into(),
                token_integer: 0,
                discriminator: 0,
                design_references: design_references.to_vec().into(),
                ordinal: 0,
            },
        )
        .collect();
    topology
}

/// A recipe program of two endpoint clauses after `prelude`.
fn program(prelude: &[i32], clauses: [&[i32]; 2]) -> Vec<i32> {
    let mut program = prelude.to_vec();
    program.extend([2, -1]);
    for clause in clauses {
        program.push(i32::try_from(clause.len()).unwrap());
        for ordinal in clause {
            program.extend([*ordinal, -1]);
        }
        program.extend([0, 0, -1]);
    }
    program
}

/// The prelude of a recipe without a reference to the edge itself.
const PLAIN: [i32; 7] = [-1, -1, 2, 0, -1, 1, -1];

/// The edges that the clauses bind, the selected edge, and the notes, for a
/// recipe over `references` across a transition that deletes `deleted`.
fn read(
    program: &[i32],
    references: &[Names<'_>],
    names: &[(i64, &str, &[i64])],
    deleted: &[i64],
) -> (Vec<i64>, Option<i64>, Vec<String>) {
    let read = |kind| {
        let (operand, notes) = bind_recipe(
            kind,
            program,
            references,
            block(names, &[]),
            block(names, deleted),
        );
        assert_eq!(operand.recipe_structure.unwrap().sides.len(), 2);
        assert_eq!(operand.transition_deleted_edge_slots, deleted);
        (operand.clause_edge_slots, operand.resolved_edge_slot, notes)
    };
    let fillet = read(DesignFeatureKind::Fillet);
    assert_eq!(read(DesignFeatureKind::Chamfer), fillet);
    fillet
}

fn selects(edge: i64) -> (Vec<i64>, Option<i64>, Vec<String>) {
    (vec![edge], Some(edge), Vec::new())
}

/// The top face, the front face, the end faces and the notch walls, each with
/// a prefix reference of its own.
const REFERENCES: [Names<'static>; 4] = [
    &[("top", &[50])],
    &[("front", &[50])],
    &[("end", &[50])],
    &[("wall", &[50])],
];
const NAMES: [(i64, &str, &[i64]); 6] = [
    (TOP, "top", &[50]),
    (FRONT, "front", &[50]),
    (ENDS[0], "end", &[50]),
    (ENDS[1], "end", &[50]),
    (WALLS[0], "wall", &[50]),
    (WALLS[1], "wall", &[50]),
];

#[test]
fn a_clause_names_the_faces_around_an_end_by_zero_based_ordinals() {
    // The first clause holds the values 1 and 3. As one-based ordinals they
    // would name the top face and the end face, which share `TOP_END`.
    assert_eq!(
        read(
            &program(&PLAIN, [&[1, 3, 0], &[0, 2, 1]]),
            &REFERENCES,
            &NAMES,
            &[TOP_END, LEFT],
        ),
        selects(LEFT)
    );
}

#[test]
fn a_clause_runs_against_the_loops_of_its_faces() {
    // The two edges have the same faces and mirrored ends.
    for (clauses, edge) in [
        ([[0, 2, 1], [1, 3, 0]], LEFT),
        ([[1, 2, 0], [0, 3, 1]], RIGHT),
    ] {
        assert_eq!(
            read(
                &program(&PLAIN, [&clauses[0], &clauses[1]]),
                &REFERENCES,
                &NAMES,
                &[LEFT, RIGHT],
            ),
            selects(edge)
        );
    }
    let mixed = program(&PLAIN, [&[0, 2, 1], &[0, 3, 1]]);
    let (clause_edges, edge, notes) = read(&mixed, &REFERENCES, &NAMES, &[LEFT, RIGHT]);
    assert_eq!((clause_edges, edge, notes), (vec![], None, vec![]));
}

#[test]
fn clauses_that_two_edges_match_leave_the_operand_unresolved() {
    let side = |(face, token, references): (i64, &'static str, &'static [i64])| match token {
        "end" | "wall" => (face, "side", references),
        _ => (face, token, references),
    };
    let references: [Names<'_>; 3] = [&[("top", &[50])], &[("front", &[50])], &[("side", &[50])]];
    assert_eq!(
        read(
            &program(&PLAIN, [&[0, 2, 1], &[1, 2, 0]]),
            &references,
            &NAMES.map(side),
            &[LEFT, RIGHT],
        ),
        (vec![LEFT, RIGHT], None, Vec::new())
    );
}

#[test]
fn faces_that_carry_every_design_reference_of_a_name_take_precedence() {
    let references: [Names<'_>; 3] = [
        &[("top", &[50])],
        &[("front", &[50])],
        &[("side", &[50, 60])],
    ];
    let program = program(&PLAIN, [&[0, 2, 1], &[1, 2, 0]]);
    let names = |walls: [&'static [i64]; 2]| -> [(i64, &'static str, &'static [i64]); 6] {
        [
            (TOP, "top", &[50]),
            (FRONT, "front", &[50]),
            (ENDS[0], "side", &[50, 60]),
            (ENDS[1], "side", &[50]),
            (WALLS[0], "side", walls[0]),
            (WALLS[1], "side", walls[1]),
        ]
    };
    assert_eq!(
        read(
            &program,
            &references,
            &names([&[50, 60], &[50]]),
            &[LEFT, RIGHT]
        ),
        selects(LEFT)
    );
    // No edge has only faces that carry both references. The faces that carry
    // one of them apply, and only the first edge has two.
    let mut names = names([&[60], &[50]]);
    names[5].1 = "other";
    assert_eq!(
        read(&program, &references, &names, &[LEFT, RIGHT]),
        selects(LEFT)
    );
}

#[test]
fn a_recipe_with_a_reference_to_the_edge_counts_its_faces_after_it() {
    let mut references: Vec<Names<'_>> = vec![&[("edge", &[50])]];
    references.extend(REFERENCES);
    assert_eq!(
        read(
            &program(&[0, -1, 2, 1, -1, 2, -1], [&[1, 3, 2], &[2, 4, 1]]),
            &references,
            &NAMES,
            &[LEFT, RIGHT],
        ),
        selects(LEFT)
    );
}

#[test]
fn clauses_bind_no_edge_whose_end_has_a_face_without_the_name() {
    let (clause_edges, ..) = read(
        &program(&PLAIN, [&[0, 2, 1], &[1, 3, 0]]),
        &REFERENCES,
        &NAMES[..4],
        &[LEFT, RIGHT],
    );
    assert_eq!(clause_edges, Vec::<i64>::new());
}

#[test]
fn the_faces_of_any_name_of_a_reference_apply_last() {
    // Another face carries both names of the third reference. No clause names
    // that face, and each end of the edge has a face that carries one name.
    let references: [Names<'_>; 3] = [
        &[("top", &[50])],
        &[("front", &[50])],
        &[("end", &[50]), ("wall", &[50])],
    ];
    let mut names = NAMES.to_vec();
    names.extend([(29, "end", &[50][..]), (29, "wall", &[50][..])]);
    assert_eq!(
        read(
            &program(&PLAIN, [&[0, 2, 1], &[1, 2, 0]]),
            &references,
            &names,
            &[TOP_END, LEFT],
        ),
        selects(LEFT)
    );
}

/// The faces of a plate with one bend along its side.
const PLATE_TOP: i64 = 41;
const PLATE_SIDE: i64 = 42;
const PLATE_END: i64 = 43;
const PLATE_BOTTOM: i64 = 44;
const BEND_INSIDE: i64 = 45;
const BEND_OUTSIDE: i64 = 46;
const BEND_END: i64 = 47;

/// The loops of the bent plate. The end face of the bend continues the side
/// face of the plate, so four faces meet at vertex 5.
const BENT_PLATE: [(i64, &[i64]); 9] = [
    (PLATE_TOP, &[16, 15, 5, 6]),
    (PLATE_SIDE, &[1, 6, 5, 2]),
    (PLATE_END, &[6, 1, 11, 16]),
    (PLATE_BOTTOM, &[1, 2, 12, 11]),
    (BEND_INSIDE, &[4, 5, 15, 14]),
    (BEND_OUTSIDE, &[2, 3, 13, 12]),
    (BEND_END, &[2, 5, 4, 3]),
    (48, &[3, 4, 14, 13]),
    (49, &[11, 12, 13, 14, 15, 16]),
];
const BENT_PLATE_NAMES: [(i64, &str, &[i64]); 7] = [
    (PLATE_TOP, "2", &[301]),
    (PLATE_SIDE, "6", &[301]),
    (PLATE_END, "3", &[301]),
    (PLATE_BOTTOM, "1", &[301]),
    (BEND_INSIDE, "1", &[304, 306]),
    (BEND_OUTSIDE, "2", &[304, 306]),
    (BEND_END, "11", &[304, 306]),
];
/// The edge between the top face and the side face of the plate.
const TOP_SIDE: i64 = edge(5, 6);
/// The edge between the top face of the plate and the bend.
const TOP_BEND: i64 = edge(5, 15);

/// The clause edges, the selected edge and the notes of an `EdgeFlange` or `Hem`
/// recipe across a transition that keeps every edge and updates `updated`.
fn read_sheet_metal(
    kind: DesignFeatureKind,
    program: &[i32],
    references: &[Names<'_>],
    topology: &AsmHistoricalTopology,
    updated: &[i64],
) -> (Vec<i64>, Option<i64>, Vec<String>) {
    let (operand, notes) = bind_recipe_updating(
        kind,
        program,
        references,
        topology.clone(),
        topology.clone(),
        updated,
    );
    assert_eq!(operand.recipe_structure.unwrap().sides.len(), 2);
    assert_eq!(operand.transition_deleted_edge_slots, Vec::<i64>::new());
    (operand.clause_edge_slots, operand.resolved_edge_slot, notes)
}

#[test]
fn a_flange_or_hem_beside_a_flange_takes_the_updated_edge_that_its_clauses_bind() {
    // The first clause names four faces around one end, and one topology entry
    // follows it.
    let program = [
        -1, -1, 2, 0, -1, 1, -1, 2, -1, 4, 3, -1, 0, -1, 1, -1, 2, -1, 0, 1, 3, 4, 2, 1, 2, 1, 0,
        1, -1, 3, 0, -1, 4, -1, 1, -1, 0, 0, -1,
    ];
    let references: [Names<'_>; 5] = [
        &[("6", &[301])],
        &[("2", &[301])],
        &[("1", &[304, 306])],
        &[("11", &[304, 306])],
        &[("3", &[301])],
    ];
    let plate = solid(&BENT_PLATE, &BENT_PLATE_NAMES, &[]);
    for kind in [DesignFeatureKind::EdgeFlange, DesignFeatureKind::Hem] {
        let read = |updated: &[i64]| {
            read_sheet_metal(kind.clone(), &program, &references, &plate, updated)
        };
        let plate_edges = plate.edges.to_vec();
        assert_eq!(read(&plate_edges), selects(TOP_SIDE), "{kind:?}");
        assert_eq!(
            read(&[TOP_BEND]),
            (Vec::new(), None, Vec::new()),
            "{kind:?}"
        );
    }
}

#[test]
fn a_flange_or_hem_whose_clauses_bind_two_edges_takes_none_of_them() {
    let names = NAMES.map(|(face, token, references)| match token {
        "end" | "wall" => (face, "side", references),
        _ => (face, token, references),
    });
    let references: [Names<'_>; 3] = [&[("top", &[50])], &[("front", &[50])], &[("side", &[50])]];
    for kind in [DesignFeatureKind::EdgeFlange, DesignFeatureKind::Hem] {
        assert_eq!(
            read_sheet_metal(
                kind.clone(),
                &program(&PLAIN, [&[0, 2, 1], &[1, 2, 0]]),
                &references,
                &block(&names, &[]),
                &[LEFT, RIGHT],
            ),
            (Vec::new(), None, Vec::new()),
            "{kind:?}"
        );
    }
}
