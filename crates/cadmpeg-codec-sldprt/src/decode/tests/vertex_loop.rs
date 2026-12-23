// SPDX-License-Identifier: Apache-2.0
//! Vertex loops: a FACE whose loop chain holds a ring loop and a vertex loop.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::LoopBoundary;
use cadmpeg_ir::CadIr;

use crate::test_support::container::{make_block, outer_header, sldprt_with_body};
use crate::test_support::parasolid::{triangle_sheet, Triangle};
use crate::SldprtCodec;
use cadmpeg_parasolid::test_support::sequence::{sequence_of, F, NULL_REAL};

pub(super) fn decode_file(file: Vec<u8>) -> (CadIr, Vec<LossNote>) {
    let result = SldprtCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .unwrap();
    (result.ir().clone(), result.report().losses.clone())
}

fn decode_stream(payload: &[u8]) -> (CadIr, Vec<LossNote>) {
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0-Partition", payload));
    decode_file(file)
}

pub(super) type Node = (u16, u16, Vec<F>);

/// A partition node sequence: FACE 5 on PLANE 20 with ring LOOP 6 (FIN 7 on
/// EDGE 8, a CIRCLE 21 closed at VERTEX 9) followed by vertex LOOP 11 (FIN 12
/// at VERTEX 13 on the circle centre). `point` includes POINT 14 of VERTEX 13.
pub(super) fn two_loop_face_nodes(point: bool) -> Vec<Node> {
    use F::{B, C, I, P, R, V};
    #[rustfmt::skip]
    let mut nodes = vec![
        (12, 2, vec![
            I(10), P(1), P(1), P(1), P(1), P(1), P(1), R(1000.0), R(1.0e-8), P(1), P(1), P(1),
            B(1), P(1), B(1), B(0), P(4), P(1), P(1), P(1), P(3), P(1), P(1),
        ]),
        (19, 3, vec![I(2), P(1), P(2), P(1), P(1), P(4), C(b'S')]),
        (13, 4, vec![I(3), P(1), P(2), P(1), P(5), P(1), P(1), P(3), P(1)]),
        (14, 5, cadmpeg_parasolid::test_support::sequence::face_fields()),
        (15, 6, vec![I(5), P(1), P(7), P(5), P(11)]),
        (15, 11, vec![I(11), P(1), P(12), P(5), P(1)]),
        (17, 7, vec![P(1), P(6), P(7), P(7), P(9), P(1), P(8), P(1), P(1), C(b'+')]),
        (17, 12, vec![P(1), P(11), P(12), P(12), P(13), P(1), P(1), P(1), P(1), C(b'?')]),
        (16, 8, vec![
            I(6), P(1), R(NULL_REAL), P(7), P(1), P(1), P(21), P(1), P(1), P(2),
        ]),
        (18, 9, vec![I(7), P(1), P(7), P(1), P(1), P(10), R(2.0e-8), P(2)]),
        (18, 13, vec![I(12), P(1), P(12), P(1), P(1), P(14), R(2.0e-8), P(2)]),
        (29, 10, vec![I(8), P(1), P(9), P(1), P(1), V([0.002, 0.0, 0.0])]),
        (50, 20, vec![
            I(14), P(1), P(1), P(1), P(1), P(1), C(b'+'),
            V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0]),
        ]),
        (31, 21, vec![
            I(15), P(1), P(1), P(1), P(1), P(1), C(b'+'),
            V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0]), R(0.002),
        ]),
    ];
    if point {
        nodes.push((29, 14, vec![I(13), P(1), P(13), P(1), P(1), V([0.0; 3])]));
    }
    nodes
}

fn assert_vertex_loop_beside_ring(ir: &CadIr, vertex_suffix: &str) {
    let geometry = &ir.geometry;
    assert_eq!(geometry.faces.len(), 1);
    let face_loops: Vec<_> = geometry.faces[0].loops.stated().collect();
    assert_eq!(face_loops.len(), 2);
    let boundaries: Vec<_> = face_loops
        .iter()
        .map(|id| {
            &geometry
                .loops
                .iter()
                .find(|lp| lp.id == **id)
                .expect("face loop")
                .boundary
        })
        .collect();
    assert_eq!(
        boundaries
            .iter()
            .filter(|boundary| matches!(boundary, LoopBoundary::Ring(_)))
            .count(),
        1
    );
    let vertex = boundaries
        .iter()
        .find_map(|boundary| match boundary {
            LoopBoundary::Vertex { vertex, .. } => Some(vertex),
            LoopBoundary::Ring(_) => None,
        })
        .expect("vertex loop");
    assert!(vertex.as_str().ends_with(vertex_suffix), "{vertex:?}");
    assert!(geometry
        .vertices
        .iter()
        .any(|candidate| candidate.id == *vertex));
}

/// The records the give-up `loss` drops with its charged record.
fn dropped(loss: &LossNote) -> Vec<String> {
    loss.message
        .split("dropped=[")
        .nth(1)
        .and_then(|tail| tail.split(']').next())
        .map(|list| list.split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
}

/// The face `face` is kept with a partial loop list that states only the
/// loop `kept`, and exactly one `record.undecoded` gives up the loop `lost`,
/// which the decode leaves out. No face is given up.
fn assert_loop_given_up(
    (ir, losses): &(CadIr, Vec<LossNote>),
    face: &str,
    kept: Option<&str>,
    lost: &str,
) {
    let found = ir
        .geometry
        .faces
        .iter()
        .find(|candidate| candidate.id.as_str().ends_with(face))
        .unwrap_or_else(|| panic!("the face is kept: {losses:?}"));
    assert!(found.loops.is_partial());
    let stated: Vec<_> = found
        .loops
        .stated()
        .map(|id| id.as_str().to_owned())
        .collect();
    match kept {
        Some(kept) => assert!(
            matches!(&stated[..], [only] if only.ends_with(kept)),
            "{stated:?} {losses:#?}"
        ),
        None => assert!(stated.is_empty(), "{stated:?}"),
    }
    let lost_id = format!("sldprt:brep:loop{lost}");
    assert!(ir.geometry.loops.iter().all(|lp| lp.id.as_str() != lost_id));
    let charges: Vec<_> = losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .collect();
    assert_eq!(
        charges
            .iter()
            .filter(|loss| dropped(loss).contains(&lost_id))
            .count(),
        1,
        "{charges:?}"
    );
    assert!(
        charges.iter().all(|loss| dropped(loss)
            .iter()
            .all(|record| !record.starts_with("sldprt:brep:face#"))),
        "{charges:?}"
    );
}

#[test]
fn a_face_keeps_its_vertex_loop_beside_its_ring_loop_on_the_node_path() {
    let (payload, _) = sequence_of(&two_loop_face_nodes(true));
    let (ir, _) = decode_stream(&payload);
    assert_vertex_loop_beside_ring(&ir, "#13");
}

#[test]
fn a_face_whose_vertex_loop_names_no_resolved_vertex_keeps_its_ring_loop() {
    let (payload, _) = sequence_of(&two_loop_face_nodes(false));
    assert_loop_given_up(&decode_stream(&payload), "#5", Some("#6"), "#11");
}

/// The triangle body whose FACE 10 holds ring LOOP 20 followed by vertex
/// LOOP 21 (FIN 33 at VERTEX 53 on POINT 63), then the records `extra` adds.
fn ring_and_vertex_loop_triangle(
    extra: impl FnOnce(&mut cadmpeg_parasolid::test_support::xt_nodes::XtNodes),
) -> Vec<u8> {
    let mut nodes = triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).with_next_loop(21)]);
    nodes
        .loop_(21, 33, 10, 1)
        .fin(33, 21, 33, 33, 53, 1, 1, true)
        .byte_at(22, b'?')
        .vertex(53, 33, 63)
        .point(63, [0.25, 0.25, 0.0]);
    extra(&mut nodes);
    nodes.stream_body()
}

#[test]
fn a_face_keeps_its_vertex_loop_beside_its_ring_loop_on_the_scanner_path() {
    let (ir, _) = decode_file(sldprt_with_body(&ring_and_vertex_loop_triangle(|_| {})));
    assert_vertex_loop_beside_ring(&ir, "#53");
}

#[test]
fn a_face_with_a_valid_ring_and_an_ambiguous_vertex_loop_fin_keeps_its_ring_loop() {
    let body = ring_and_vertex_loop_triangle(|nodes| {
        nodes.fin(33, 21, 33, 33, 54, 1, 1, true).byte_at(22, b'?');
    });
    let decoded = decode_file(sldprt_with_body(&body));
    assert_loop_given_up(&decoded, "#10", Some("#20"), "#21");
}

#[test]
fn a_face_with_a_vertex_loop_and_an_ambiguous_ring_fin_keeps_its_vertex_loop() {
    let body = ring_and_vertex_loop_triangle(|nodes| {
        nodes.fin(31, 20, 32, 30, 51, 1, 41, false);
    });
    let decoded = decode_file(sldprt_with_body(&body));
    assert_loop_given_up(&decoded, "#10", Some("#21"), "#20");
    let (_, losses) = &decoded;
    let charge = losses
        .iter()
        .find(|loss| {
            dropped(loss)
                .iter()
                .any(|record| record == "sldprt:brep:loop#20")
        })
        .expect("the ring loop is given up");
    assert_dependents_reach(losses, charge, "sldprt:brep:coedge#");
}

/// Each `record.dropped-with` note of `losses` needs, through other notes,
/// a record that `given_up` names or drops, and one record that `given_up`
/// drops or a note drops has an id that starts with `dependent`.
fn assert_dependents_reach(losses: &[LossNote], given_up: &LossNote, dependent: &str) {
    let notes = losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::needs(loss).is_some())
        .map(|loss| {
            let words = loss.message.split_whitespace().collect::<Vec<_>>();
            let [_, record, _, needs] = words[..] else {
                panic!("a dropped-with note: {}", loss.message);
            };
            (record, needs)
        })
        .collect::<Vec<_>>();
    let given_up_records = dropped(given_up);
    let mut reached = given_up_records
        .iter()
        .map(String::as_str)
        .collect::<std::collections::BTreeSet<_>>();
    reached.insert(
        given_up
            .message
            .split_whitespace()
            .nth(1)
            .expect("the given-up record"),
    );
    loop {
        let grown = notes
            .iter()
            .filter(|(_, needs)| reached.contains(needs))
            .map(|(record, _)| *record)
            .filter(|record| !reached.contains(record))
            .collect::<Vec<_>>();
        if grown.is_empty() {
            break;
        }
        reached.extend(grown);
    }
    assert!(
        notes.iter().all(|(record, _)| reached.contains(record)),
        "{notes:?}"
    );
    assert!(
        reached.iter().any(|record| record.starts_with(dependent)),
        "{reached:?}"
    );
}

/// FACE 30 on `OFFSET_SURF` 40 over PLANE 20, the carrier of FACE 5 that
/// names no loop, with ring LOOP 31 (FIN 32 on EDGE 33, a CIRCLE 41 closed
/// at VERTEX 34).
#[test]
fn a_retained_face_on_a_withheld_face_carrier_emits_a_hidden_support() {
    use F::{C, I, L, P, R, V};
    let mut nodes = two_loop_face_nodes(false);
    let face = nodes
        .iter_mut()
        .find(|(kind, index, _)| (*kind, *index) == (14, 5))
        .expect("face 5");
    face.2[3] = P(30);
    face.2[5] = P(1);
    #[rustfmt::skip]
    nodes.extend([
        (14, 30, vec![
            I(20), P(1), R(NULL_REAL), P(1), P(5), P(31), P(4), P(40), C(b'+'),
            P(1), P(1), P(1), P(1), P(1),
        ]),
        (15, 31, vec![I(21), P(1), P(32), P(30), P(1)]),
        (17, 32, vec![P(1), P(31), P(32), P(32), P(34), P(1), P(33), P(1), P(1), C(b'+')]),
        (16, 33, vec![
            I(22), P(1), R(NULL_REAL), P(32), P(1), P(1), P(41), P(1), P(1), P(2),
        ]),
        (18, 34, vec![I(23), P(1), P(32), P(1), P(1), P(35), R(2.0e-8), P(2)]),
        (29, 35, vec![I(24), P(1), P(34), P(1), P(1), V([0.002, 0.0, 0.002])]),
        (60, 40, vec![
            I(25), P(1), P(1), P(1), P(1), P(1), C(b'+'), C(b'V'), L(false), P(20),
            R(0.002), R(1.0),
        ]),
        (31, 41, vec![
            I(26), P(1), P(1), P(1), P(1), P(1), C(b'+'),
            V([0.0, 0.0, 0.002]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0]), R(0.002),
        ]),
    ]);
    let (payload, _) = sequence_of(&nodes);
    let (ir, losses) = decode_stream(&payload);
    let geometry = &ir.geometry;
    assert!(
        geometry
            .faces
            .iter()
            .all(|face| face.id.as_str() != "sldprt:brep:face#5"),
        "{:?}",
        geometry.faces
    );
    assert_eq!(geometry.faces.len(), 1, "{losses:?}");
    let face = &geometry.faces[0];
    assert!(geometry
        .surfaces
        .iter()
        .all(|surface| surface.id.as_str() != "sldprt:brep:surf#5"));
    let hidden: Vec<_> = geometry
        .surfaces
        .iter()
        .filter(|surface| surface.id != face.surface)
        .collect();
    assert!(
        matches!(
            &hidden[..],
            [surface] if matches!(
                surface.geometry,
                cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                    cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(_)
                )
            )
        ),
        "{:?}",
        geometry.surfaces
    );
}
