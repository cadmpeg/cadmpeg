// SPDX-License-Identifier: Apache-2.0
//! Edges that the two endpoint clauses of a `Fillet`, `Chamfer`, `EdgeFlange`,
//! `Hem`, `Sweep`, `Pipe` or `Loft` recipe bind.

use super::one_side_recipes::{bind_recipe, bind_recipe_updating, Names};
use cadmpeg_f3d_native::history_records::{
    AsmHistoricalCoedge, AsmHistoricalEdge, AsmHistoricalPersistentSubentityTag,
    AsmHistoricalPickTags, AsmHistoricalRelation, AsmHistoricalTopology,
};
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::AsmHistoricalEntityKind;

const TOP: i64 = 21;
const FRONT: i64 = 22;
const ENDS: [i64; 2] = [23, 24];
const WALLS: [i64; 2] = [27, 28];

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
const LEFT: i64 = edge(1, 5);
const RIGHT: i64 = edge(6, 4);
const TOP_END: i64 = edge(1, 2);

const fn edge(start: i64, end: i64) -> i64 {
    if start < end {
        100 * start + end
    } else {
        100 * end + start
    }
}

fn sides(vertices: &[i64]) -> impl Iterator<Item = (i64, i64)> + '_ {
    let ends = vertices.iter().cycle().skip(1);
    vertices.iter().copied().zip(ends.copied())
}

fn block(names: &[(i64, &str, &[i64])], deleted: &[i64]) -> AsmHistoricalTopology {
    solid(&BLOCK, names, deleted)
}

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

const PLAIN: [i32; 7] = [-1, -1, 2, 0, -1, 1, -1];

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
        assert_eq!(operand.resolution.transition_deleted_edge_slots, deleted);
        (
            operand.resolution.clause_edge_slots,
            operand.resolution.resolved_edge_slot,
            notes,
        )
    };
    let fillet = read(DesignFeatureKind::Fillet);
    assert_eq!(read(DesignFeatureKind::Chamfer), fillet);
    fillet
}

fn selects(edge: i64) -> (Vec<i64>, Option<i64>, Vec<String>) {
    (vec![edge], Some(edge), Vec::new())
}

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
fn one_clause_that_fits_an_end_tells_mirrored_edges_apart() {
    let read_ends = |clauses: [&[i32]; 2], names: &[(i64, &str, &[i64])]| {
        read(
            &program(&PLAIN, clauses),
            &REFERENCES,
            names,
            &[LEFT, RIGHT],
        )
    };
    // The faces around the other end of the edge changed after the pick.
    let changed = &[0, 3, 0, 1][..];
    for (clause, edge) in [([0, 2, 1], LEFT), ([1, 2, 0], RIGHT)] {
        for clauses in [[&clause[..], changed], [changed, &clause[..]]] {
            let (clause_edges, selected, notes) = read_ends(clauses, &NAMES);
            assert_eq!((clause_edges, selected), (vec![], Some(edge)));
            assert_eq!(notes.len(), 1, "{notes:?}");
        }
    }
    // The clauses fit the ends of different edges, or no end.
    for clauses in [[&[0, 2, 1][..], &[0, 3, 1]], [changed, changed]] {
        assert_eq!(read_ends(clauses, &NAMES).1, None, "{clauses:?}");
    }
    // The right edge has no end like the one of the clause.
    let mut other_end = NAMES;
    other_end[3].1 = "other";
    assert_eq!(read_ends([&[0, 2, 1], changed], &other_end).1, None);
}

#[test]
fn one_clause_selects_no_edge_that_the_tags_of_the_picks_exclude() {
    // The first clause fits the left edge. The operand has the record index 20,
    // and 30 is another member of its scope.
    let read = |left: &[u32], right: &[u32]| {
        let mut before = block(&NAMES, &[]);
        before.pick_tags = [(LEFT, left), (RIGHT, right)]
            .into_iter()
            .map(|(entity_ref, picks)| AsmHistoricalPickTags {
                entity_ref,
                entity_kind: AsmHistoricalEntityKind::Edge,
                picks: picks.to_vec(),
            })
            .collect();
        let (operand, notes) = bind_recipe(
            DesignFeatureKind::Fillet,
            &program(&PLAIN, [&[0, 2, 1], &[0, 3, 0, 1]]),
            &REFERENCES,
            before,
            block(&NAMES, &[LEFT, RIGHT]),
        );
        (operand.resolved_edge_slot, notes.len())
    };
    assert_eq!(read(&[], &[]), (Some(LEFT), 1));
    assert_eq!(read(&[20], &[20]), (Some(LEFT), 1));
    assert_eq!(read(&[20], &[20, 30]), (Some(LEFT), 1));
    // The left edge is the one tagged edge of the other member.
    assert_eq!(read(&[20, 30], &[20]), (None, 0));
    // The one tagged edge of the operand is the other edge.
    assert_eq!(read(&[30], &[20]), (Some(RIGHT), 0));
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

const PLATE_TOP: i64 = 41;
const PLATE_SIDE: i64 = 42;
const PLATE_END: i64 = 43;
const PLATE_BOTTOM: i64 = 44;
const BEND_INSIDE: i64 = 45;
const BEND_OUTSIDE: i64 = 46;
const BEND_END: i64 = 47;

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
const TOP_SIDE: i64 = edge(5, 6);
const TOP_BEND: i64 = edge(5, 15);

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
    assert_eq!(
        operand.resolution.transition_deleted_edge_slots,
        Vec::<i64>::new()
    );
    (
        operand.resolution.clause_edge_slots,
        operand.resolution.resolved_edge_slot,
        notes,
    )
}

#[test]
fn a_flange_or_hem_beside_a_flange_takes_the_updated_edge_that_its_clauses_bind() {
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

const PATHS: [DesignFeatureKind; 4] = [
    DesignFeatureKind::Sweep,
    DesignFeatureKind::Pipe,
    DesignFeatureKind::Loft,
    DesignFeatureKind::PathPattern,
];

fn read_path(
    kind: &DesignFeatureKind,
    clauses: [&[i32]; 2],
    references: &[Names<'_>],
    names: &[(i64, &str, &[i64])],
) -> (Option<i64>, Vec<String>) {
    let (operand, notes) = bind_recipe(
        kind.clone(),
        &program(&PLAIN, clauses),
        references,
        block(names, &[]),
        block(names, &[]),
    );
    (operand.resolved_edge_slot, notes)
}

#[test]
fn a_path_recipe_takes_the_kept_edge_that_its_clauses_bind() {
    for kind in &PATHS {
        for (clauses, edge) in [
            ([[0, 2, 1], [1, 3, 0]], LEFT),
            ([[1, 2, 0], [0, 3, 1]], RIGHT),
        ] {
            assert_eq!(
                read_path(kind, [&clauses[0], &clauses[1]], &REFERENCES, &NAMES),
                (Some(edge), Vec::new()),
                "{kind:?}"
            );
        }
    }
}

#[test]
fn a_path_recipe_whose_clauses_bind_two_edges_takes_none_of_them() {
    let names = NAMES.map(|(face, token, references)| match token {
        "end" | "wall" => (face, "side", references),
        _ => (face, token, references),
    });
    let references: [Names<'_>; 3] = [&[("top", &[50])], &[("front", &[50])], &[("side", &[50])]];
    for kind in &PATHS {
        assert_eq!(
            read_path(kind, [&[0, 2, 1], &[1, 2, 0]], &references, &names),
            (None, Vec::new()),
            "{kind:?}"
        );
    }
}
