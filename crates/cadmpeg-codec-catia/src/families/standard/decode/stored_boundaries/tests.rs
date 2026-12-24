// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::work_charged;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::units::FinitePoint3;

use super::{chain_cycles, split_shared_positions, ChainRows, RowChain, RowUses, StoredBoundaries};
use crate::families::standard::decode::point_table::{BoundTable, SpineRows, StoredPositions};
use crate::visualization_table::VisualizationTable;

/// Handle `h` holds the coordinate `[h, 0, 0]`, and vertex `v` is handle `v`.
fn read(vertices: u8, rows: &[(&[u32], [usize; 2])], faces: &[&[&[u32]]]) -> StoredBoundaries {
    let handles = rows
        .iter()
        .flat_map(|(handles, _)| handles.iter())
        .chain(faces.iter().copied().flatten().copied().flatten())
        .max()
        .map_or(0, |handle| u8::try_from(*handle).expect("small handle") + 1);
    let point = |handle: u8| [f32::from(handle).to_bits(), 0, 0];
    let points = (0..vertices).map(point).collect::<Vec<_>>();
    let spine = SpineRows {
        edge_rows: rows.iter().map(|(handles, _)| handles.to_vec()).collect(),
        vertex_points: (0..vertices)
            .map(|v| FinitePoint3::new(Point3::new(f64::from(v), 0.0, 0.0)).expect("finite point"))
            .collect(),
        points,
        cycles: faces
            .iter()
            .map(|cycles| cycles.iter().map(|cycle| cycle.to_vec()).collect())
            .collect(),
        empty_trims: 0,
    };
    let owners = rows.iter().map(|(_, owners)| *owners).collect::<Vec<_>>();
    let positions = StoredPositions::new(&spine.points);
    let table = VisualizationTable::of_row_bits(&(0..handles).map(point).collect::<Vec<_>>());
    let table = BoundTable::bind(&table, &spine, &positions).expect("bound table");
    let uses = RowUses::read(&spine, &table, &owners);
    uses.into_boundaries(spine, &positions, &table)
        .expect("bounded boundaries")
        .expect("closed boundaries")
}

/// The number of uses of each row along and against it.
fn uses(read: &StoredBoundaries) -> Vec<[usize; 2]> {
    let mut uses = vec![[0; 2]; read.owners.len()];
    for face in read.topology.faces() {
        for boundary in face.boundaries() {
            for coedge in boundary.coedges() {
                uses[coedge.edge_row][usize::from(coedge.reversed)] += 1;
            }
        }
    }
    uses
}

const TETRAHEDRON: [(&[u32], [usize; 2]); 6] = [
    (&[0, 1], [0, 1]),
    (&[1, 2], [0, 2]),
    (&[2, 0], [0, 3]),
    (&[0, 3], [1, 3]),
    (&[1, 3], [1, 2]),
    (&[2, 3], [2, 3]),
];
const TETRAHEDRON_FACES: [&[&[u32]]; 4] =
    [&[&[0, 1, 2]], &[&[1, 0, 3]], &[&[2, 1, 3]], &[&[0, 2, 3]]];

#[test]
fn display_runs_close_a_solid_on_its_rows() {
    let read = read(4, &TETRAHEDRON, &TETRAHEDRON_FACES);
    assert_eq!(read.body_kind, BodyKind::Solid);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(read.assumptions.inferred_runs, 0);
    assert_eq!(uses(&read), [[1, 1]; 6]);
}

/// Two tetrahedra share the edge between vertices 0 and 1. Its row names two
/// faces of the first one.
#[test]
fn a_run_that_no_row_names_is_a_further_use_of_the_row_it_follows() {
    let mut rows = TETRAHEDRON.to_vec();
    rows.extend([
        (&[1, 4][..], [4, 6]),
        (&[4, 0][..], [4, 7]),
        (&[0, 5][..], [5, 7]),
        (&[1, 5][..], [5, 6]),
        (&[4, 5][..], [6, 7]),
    ]);
    let mut faces = TETRAHEDRON_FACES.to_vec();
    let second: [&[&[u32]]; 4] = [&[&[0, 1, 4]], &[&[1, 0, 5]], &[&[4, 1, 5]], &[&[0, 4, 5]]];
    faces.extend(second);
    let read = read(6, &rows, &faces);
    assert_eq!(read.body_kind, BodyKind::Solid);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(read.owners[0], [0, 1]);
    let mut expected = vec![[1, 1]; 11];
    expected[0] = [2, 2];
    assert_eq!(uses(&read), expected);
}

/// The display boundary of face 0 passes by vertex 2 at handle 4.
#[test]
fn rows_close_a_face_whose_display_boundary_passes_by_a_vertex() {
    for cycle in [&[0, 1, 4][..], &[4, 5, 6][..]] {
        let cycles = [cycle];
        let mut faces = TETRAHEDRON_FACES;
        faces[0] = &cycles;
        let read = read(4, &TETRAHEDRON, &faces);
        assert_eq!(read.assumptions.open_faces, 0);
        assert_eq!(read.body_kind, BodyKind::Solid);
        assert_eq!(uses(&read), [[1, 1]; 6]);
        let [boundary] = read.topology.faces()[0].boundaries() else {
            panic!("one boundary on the completed face");
        };
        assert_eq!(boundary.coedges().len(), 3);
    }
    let mut faces = TETRAHEDRON_FACES;
    faces[0] = &[];
    let read = read(4, &TETRAHEDRON, &faces);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(uses(&read), [[1, 1]; 6]);
}

/// No row joins vertices 0 and 1, so faces 0 and 1 stay open.
#[test]
fn a_face_that_does_not_close_leaves_the_other_faces() {
    let read = read(4, &TETRAHEDRON[1..], &TETRAHEDRON_FACES);
    assert_eq!(read.assumptions.open_faces, 2);
    assert!(read.topology.faces()[0].boundaries().is_empty());
    assert!(read.topology.faces()[1].boundaries().is_empty());
    assert_eq!(read.topology.faces()[2].boundaries().len(), 1);
    assert_eq!(read.body_kind, BodyKind::Solid);
}

#[test]
fn a_repeated_owner_slot_takes_the_run_against_its_first_use() {
    let mut rows = TETRAHEDRON;
    rows[0].1 = [0, 0];
    let read = read(4, &rows, &TETRAHEDRON_FACES);
    assert_eq!(read.owners[0], [0, 1]);
    assert_eq!(read.assumptions.inferred_owners, 0);
    assert_eq!(uses(&read), [[1, 1]; 6]);
}

/// Handle 4 is a point of row 0 that the boundary of face 1 does not pass.
#[test]
fn a_repeated_owner_slot_takes_a_run_with_other_points_as_an_assumption() {
    let mut rows = TETRAHEDRON;
    rows[0] = (&[0, 4, 1], [0, 0]);
    let mut faces = TETRAHEDRON_FACES;
    faces[0] = &[&[0, 4, 1, 2]];
    let read = read(4, &rows, &faces);
    assert_eq!(read.owners[0], [0, 1]);
    assert_eq!(read.assumptions.inferred_owners, 1);
    assert_eq!(uses(&read), [[1, 1]; 6]);
}

/// Each of the two rows repeats another face. Each face has one open run, and
/// it runs against the row that the other face repeats.
#[test]
fn two_rows_that_repeat_different_owners_exchange_their_faces() {
    let rows: [(&[u32], [usize; 2]); 2] = [(&[0, 2, 1], [0, 0]), (&[0, 3, 1], [1, 1])];
    let read = read(2, &rows, &[&[&[0, 2, 1, 3]], &[&[0, 3, 1, 2]]]);
    assert_eq!(read.owners, [[0, 1], [1, 0]]);
    assert_eq!(read.assumptions.inferred_owners, 0);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(uses(&read), [[1, 1]; 2]);
}

/// Rows 0 and 1 bound face 0 between the same vertices, without points between
/// them. Their uses on faces 1 and 2 direct their uses on face 0.
#[test]
fn other_uses_direct_rows_with_equal_ends() {
    let rows: [(&[u32], [usize; 2]); 4] = [
        (&[0, 1], [0, 1]),
        (&[0, 1], [0, 2]),
        (&[1, 2, 0], [1, 3]),
        (&[0, 3, 1], [2, 3]),
    ];
    let read = read(
        2,
        &rows,
        &[&[&[0, 1]], &[&[0, 1, 2]], &[&[1, 0, 3]], &[&[0, 2, 1, 3]]],
    );
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(uses(&read), [[1, 1]; 4]);
}

/// Handle 3 is not a point of the only row between vertices 0 and 1.
#[test]
fn a_run_takes_the_only_row_between_its_ends_as_an_assumption() {
    let rows: [(&[u32], [usize; 2]); 1] = [(&[0, 2, 1], [0, 1])];
    let read = read(2, &rows, &[&[&[0, 2, 1, 3]], &[&[1, 2, 0, 3]]]);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(read.assumptions.inferred_runs, 2);
    assert_eq!(uses(&read), [[2, 2]]);
}

#[test]
fn chains_join_only_through_positions_with_one_way_on() {
    let lengths = |ends: &[[usize; 2]]| {
        let chains = ends.iter().enumerate().map(|(row, ends)| RowChain {
            ends: *ends,
            rows: ChainRows::Unplaced(row),
            forward: None,
        });
        chain_cycles(chains.collect())
            .map(|cycles| cycles.iter().map(|cycle| cycle.links.len()).collect())
    };
    assert_eq!(lengths(&[[0, 1], [2, 1], [2, 0]]), Some(vec![3]));
    assert_eq!(lengths(&[[0, 1], [1, 0], [2, 2]]), Some(vec![2, 1]));
    assert_eq!(lengths(&[[0, 1], [1, 2]]), None);
    assert_eq!(lengths(&[[0, 1], [1, 0], [0, 2], [2, 0]]), None);
}

/// No display boundary and no other use directs the two faces.
#[test]
fn a_boundary_that_closes_in_both_directions_takes_the_direction_of_its_first_row() {
    let ring = (0..12).map(|row| [row, (row + 1) % 12]).collect::<Vec<_>>();
    let rows = ring
        .iter()
        .map(|handles| (&handles[..], [0, 1]))
        .collect::<Vec<_>>();
    let read = read(12, &rows, &[&[], &[]]);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(read.assumptions.undirected_boundaries, 1);
    assert_eq!(read.body_kind, BodyKind::Solid);
    assert_eq!(uses(&read), [[1, 1]; 12]);
    let [boundary] = read.topology.faces()[0].boundaries() else {
        panic!("one boundary on the first face");
    };
    assert!(boundary.coedges().iter().all(|coedge| !coedge.reversed));
}

/// Face 2 directs face 1, and face 1 directs face 0.
#[test]
fn a_face_with_a_stated_direction_closes_before_a_face_without_one() {
    let rows: [(&[u32], [usize; 2]); 5] = [
        (&[0, 1], [0, 1]),
        (&[1, 0], [0, 0]),
        (&[1, 2], [1, 2]),
        (&[2, 0], [1, 2]),
        (&[1, 0], [2, 2]),
    ];
    let read = read(3, &rows, &[&[], &[], &[&[0, 2, 1]]]);
    assert_eq!(read.assumptions.open_faces, 0);
    assert_eq!(read.assumptions.undirected_boundaries, 0);
    assert_eq!(uses(&read), [[1, 1], [0, 1], [1, 1], [1, 1], [1, 0]]);
}

/// Each face shares one row with the next, and only the last face has a
/// display boundary. The face numbers run against the order of closing.
#[test]
fn a_chain_of_faces_closes_in_work_proportional_to_its_length() {
    let work = |faces: usize| {
        let mut rows: Vec<(&[u32], [usize; 2])> = vec![(&[0, 1], [0, 0])];
        rows.extend((1..faces).map(|face| (&[0, 1][..], [face - 1, face])));
        rows.push((&[0, 2, 1], [faces - 1, faces - 1]));
        let mut cycles: Vec<&[&[u32]]> = vec![&[]; faces - 1];
        cycles.push(&[&[0, 1, 2]]);
        let (read, work) = work_charged(|| read(2, &rows, &cycles));
        assert_eq!(read.assumptions.open_faces, 0);
        assert_eq!(read.assumptions.undirected_boundaries, 0);
        work
    };
    let (short, long) = (work(20), work(80));
    assert!(short > 0 && long <= 5 * short, "{short} {long}");
}

/// Every open run of face 0 passes the points of both of its rows.
#[test]
fn a_direction_search_over_shared_points_ends_by_its_budget() {
    let open_faces = |turns: usize| {
        let cycle = [0, 2, 3, 4, 5, 6, 1, 2, 3, 4, 5, 6].repeat(turns);
        let rows: [(&[u32], [usize; 2]); 4] = [
            (&[0, 2, 3, 4, 5, 6, 1], [0, 0]),
            (&[1, 2, 3, 4, 5, 6, 0], [0, 0]),
            (&[0, 7, 1], [1, 1]),
            (&[0, 1], [1, 1]),
        ];
        read(2, &rows, &[&[&cycle], &[&[0, 7, 1]]])
            .assumptions
            .open_faces
    };
    assert_eq!(open_faces(10), 0);
    assert_eq!(open_faces(1_000), 1);
}

/// Two tetrahedra touch at one coordinate that two stored vertices hold.
#[test]
fn stored_vertices_with_one_coordinate_take_one_vertex_fan_each() {
    let ends = [[0, 1], [0, 2], [0, 3], [1, 2], [2, 3], [3, 1]];
    let second = [[0, 4], [0, 5], [0, 6], [4, 5], [5, 6], [6, 4]];
    let faces = [
        [(0, false), (3, false), (1, true)],
        [(1, false), (4, false), (2, true)],
        [(2, false), (5, false), (0, true)],
        [(5, true), (4, true), (3, true)],
    ];
    let faces = [0, 6]
        .into_iter()
        .flat_map(|first| {
            faces.map(|rows| vec![rows.map(|(row, reversed)| (first + row, reversed)).to_vec()])
        })
        .collect::<Vec<_>>();
    let points = [0u8, 1, 2, 3, 4, 5, 6, 0].map(|x| [f32::from(x).to_bits(), 0, 0]);
    let pairs = split_shared_positions(
        &faces,
        &[ends, second].concat(),
        &StoredPositions::new(&points),
    )
    .expect("bounded vertex fans");
    let mut apexes = [pairs[0][0], pairs[6][0]];
    assert_eq!([pairs[1][0], pairs[2][0]], [apexes[0]; 2]);
    assert_eq!([pairs[7][0], pairs[8][0]], [apexes[1]; 2]);
    apexes.sort_unstable();
    assert_eq!(apexes, [0, 7]);
    assert_eq!(pairs[3..6], ends[3..]);
    assert_eq!(pairs[9..], second[3..]);
}
