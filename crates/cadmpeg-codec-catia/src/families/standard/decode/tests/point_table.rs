// SPDX-License-Identifier: Apache-2.0
//! Face boundaries of the generated four-face body through its point table.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_test_support::{wire, EditableDecodeResult};

use crate::families::standard::decode::stored_boundaries::StoredBoundaries;
use crate::test_support::test_container::{
    standard_catpart_from_streams, tetrahedron_point_table, tetrahedron_topology_streams,
};
use crate::visualization_table::VisualizationTables;
use crate::CatiaCodec;

const TETRAHEDRON_PAIRS: [[usize; 2]; 6] = [[0, 1], [1, 2], [2, 0], [0, 3], [1, 3], [2, 3]];
const TETRAHEDRON_FACES: [[usize; 2]; 6] = [[0, 1], [0, 2], [0, 3], [1, 3], [1, 2], [2, 3]];

/// The boundaries of the spine `main`, with the table entry of one terminal
/// handle `offset` away from its stored vertex.
fn read(main: &[u8], offset: f32) -> Option<StoredBoundaries> {
    let tables = VisualizationTables::read(&tetrahedron_point_table(offset));
    crate::test_support::with_service_context(|ctx| {
        StoredBoundaries::read(ctx, &tables, main, &TETRAHEDRON_FACES)
    })
    .expect("bounded boundary read")
}

/// The trim packet of the first face is one fan: a nine-byte header, a pivot,
/// and ten rim handles.
#[test]
fn a_face_with_an_empty_trim_packet_closes_and_is_counted() {
    let (main, _) = tetrahedron_topology_streams();
    let packet = 9 + 2 * 11;
    let mut emptied = vec![0x01, 0x40, 0xff, 0, 0, 0, 0];
    emptied.extend_from_slice(&main[packet..]);
    let full = read(&main, 0.0).expect("closed boundaries");
    assert_eq!(full.assumptions.empty_trims, 0);
    let read = read(&emptied, 0.0).expect("closed boundaries");
    assert_eq!(read.assumptions.empty_trims, 1);
    assert_eq!(read.assumptions.open_faces, 0);
    let [boundary] = read.topology.faces()[0].boundaries() else {
        panic!("one boundary on the face of the empty packet");
    };
    assert_eq!(boundary.coedges().len(), 3);
}

/// The coedge senses of the first edge row on its two faces.
fn first_row_senses(main: &[u8]) -> [bool; 2] {
    let read = read(main, 0.0).expect("closed boundaries");
    [0, 1].map(|face: usize| {
        read.topology.faces()[face].boundaries()[0]
            .coedges()
            .iter()
            .find(|coedge| coedge.edge_row == 0)
            .expect("use of the first edge row")
            .reversed
    })
}

#[test]
fn closed_boundaries_run_in_the_direction_of_their_trim_cycles() {
    let (mut main, _) = tetrahedron_topology_streams();
    assert_eq!(first_row_senses(&main), [false, true]);

    let header = [0x01, 0x44, 0x01, 0xff, 11, 0, 0, 0, 11];
    let packets = main
        .windows(header.len())
        .enumerate()
        .filter_map(|(at, bytes)| (bytes == header).then_some(at))
        .collect::<Vec<_>>();
    assert_eq!(packets.len(), 4);
    for at in packets {
        let rim = at + header.len() + 2;
        let handles = main[rim..rim + 20]
            .chunks_exact(2)
            .rev()
            .flatten()
            .copied()
            .collect::<Vec<_>>();
        main[rim..rim + 20].copy_from_slice(&handles);
    }
    assert_eq!(first_row_senses(&main), [true, false]);
}

/// The four-face body with stored row interiors that match no trim boundary,
/// so only the entries of the terminal handles place the rows.
fn unmatched_interior_catpart(with_point_table: bool, repeat_last_owner: bool) -> Vec<u8> {
    let (mut main, surf) = unmatched_interior_streams(repeat_last_owner);
    if with_point_table {
        main.extend_from_slice(&tetrahedron_point_table(0.0));
    }
    standard_catpart_from_streams(&main, &surf)
}

fn unmatched_interior_streams(repeat_last_owner: bool) -> (Vec<u8>, Vec<u8>) {
    let (mut main, surf) = tetrahedron_topology_streams();
    for (edge, row) in [
        [100u16, 10, 20, 101],
        [101, 11, 21, 102],
        [102, 12, 22, 100],
        [100, 13, 23, 103],
        [101, 14, 24, 103],
        [102, 15, 25, 103],
    ]
    .into_iter()
    .enumerate()
    {
        let stored = row.map(u16::to_be_bytes).concat();
        let at = main
            .windows(stored.len())
            .position(|bytes| bytes == stored)
            .expect("edge row handles");
        let interior = 0x0700 + 2 * u16::try_from(edge).expect("fixture value fits u16");
        main[at + 2..at + 4].copy_from_slice(&interior.to_be_bytes());
        main[at + 4..at + 6].copy_from_slice(&(interior + 1).to_be_bytes());
    }
    if repeat_last_owner {
        let support = [0x60, 6, 0, 0, 0x00, 0x02, 0x00, 0x33, 0x36, 2, 3];
        let at = main
            .windows(support.len())
            .position(|bytes| bytes == support)
            .expect("last curve support row");
        main[at + support.len() - 1] = 2;
    }
    (main, surf)
}

fn decode(bytes: Vec<u8>) -> EditableDecodeResult {
    EditableDecodeResult::from(
        CatiaCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode generated topology part"),
    )
}

#[test]
fn a_body_closes_through_its_point_table() {
    let attached = |result: &EditableDecodeResult| {
        wire::coverage_count(
            result.report(),
            crate::coverage::ATTACHED_STANDARD_TOPOLOGY_COUNT.as_str(),
        )
    };
    let open = decode(unmatched_interior_catpart(false, false));
    assert_eq!(attached(&open), 0);
    assert!(open.ir().geometry.faces.is_empty());

    let closed = decode(unmatched_interior_catpart(true, false));
    assert_eq!(attached(&closed), 1);
    let geometry = &closed.ir().geometry;
    assert_eq!(
        [
            geometry.faces.len(),
            geometry.loops.len(),
            geometry.edges.len(),
            geometry.coedges.len(),
            geometry.vertices.len()
        ],
        [4, 4, 6, 12, 4]
    );
    assert!(geometry
        .coedges
        .iter()
        .all(|coedge| coedge.radial_next != coedge.id));
    assert_eq!(repeated_owner_losses(&closed), 0);
}

fn repeated_owner_losses(result: &EditableDecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::CatiaLossCode::TopologyRepeatedOwnerSlotInferred.kind()
        })
        .count()
}

#[test]
fn a_repeated_owner_slot_that_endpoint_closure_fills_charges_a_loss() {
    let closed = decode(unmatched_interior_catpart(true, true));
    let geometry = &closed.ir().geometry;
    assert_eq!(
        [
            geometry.faces.len(),
            geometry.edges.len(),
            geometry.coedges.len()
        ],
        [4, 6, 12]
    );
    assert_eq!(repeated_owner_losses(&closed), 1);
}

#[test]
fn a_table_entry_near_its_stored_vertex_closes_the_boundaries() {
    let (main, _) = tetrahedron_topology_streams();
    let ends = |offset| {
        read(&main, offset).map(|read| {
            (
                read.topology.edge_vertices().to_vec(),
                read.assumptions.relaxed_positions,
            )
        })
    };
    let pairs = TETRAHEDRON_PAIRS.to_vec();
    assert_eq!(ends(0.0), Some((pairs.clone(), 0)));
    assert_eq!(ends(0.0005), Some((pairs.clone(), 0)));
    assert_eq!(ends(0.01), Some((pairs, 1)));
    assert_eq!(ends(0.02), None);
}

#[test]
fn a_point_table_across_an_extent_boundary_closes_the_body() {
    let (mut main, surf) = unmatched_interior_streams(false);
    let cut = main.len() + tetrahedron_point_table(0.0).len() / 2;
    main.extend_from_slice(&tetrahedron_point_table(0.0));
    let closed = decode(crate::test_support::test_container::split_main_catpart(
        &main, cut, &surf,
    ));
    assert_eq!(closed.ir().geometry.faces.len(), 4);
    assert_eq!(closed.ir().geometry.edges.len(), 6);
}

#[test]
fn a_circle_edge_without_an_arc_witness_charges_the_unresolved_branch() {
    let (mut main, surf) = tetrahedron_topology_streams();
    main.extend(tetrahedron_point_table(0.0));
    // The first edge lies on the spheres of faces 0 and 1.
    let line = [0x60, 1, 0, 0, 0x00, 0x02, 0x00, 0x33, 0x36, 0, 1];
    let at = main
        .windows(line.len())
        .position(|bytes| bytes == line)
        .expect("first curve support row");
    let mut circle = vec![0x60, 1, 0, 0, 0x00, 0x12, 0x00, 0x33, 0x37];
    for value in [1.0f32 / 3.0, 0.0, 0.0, (22.0f32 / 9.0).sqrt()] {
        circle.extend_from_slice(&value.to_be_bytes());
    }
    circle.extend_from_slice(&[0, 1]);
    main.splice(at..at + line.len(), circle);
    let result = EditableDecodeResult::from(
        CatiaCodec
            .decode(
                &mut Cursor::new(standard_catpart_from_streams(&main, &surf)),
                &DecodeOptions::default(),
            )
            .expect("decode the four-face body"),
    );
    assert_eq!(result.ir().geometry.faces.len(), 4);
    let unresolved = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == crate::loss::CatiaLossCode::GeometryConicBranchUnresolved.kind())
        .expect("the branch loss");
    assert_eq!(unresolved.count, Some(1));
}
