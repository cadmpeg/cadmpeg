// SPDX-License-Identifier: Apache-2.0
//! A FACE keeps the loops before a LOOP that is missing, that names no FACE, or
//! that another FACE owns.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Face, Sense};
use cadmpeg_ir::CadIr;

use crate::loss::SldprtLossCode;
use crate::test_support::container::{make_block, outer_header, sldprt_with_body};
use crate::test_support::parasolid::sequence::{sequence_of, F};
use crate::test_support::parasolid::{triangle_sheet, Triangle};
use crate::SldprtCodec;

use super::vertex_loop::{two_loop_face_nodes, Node};

fn decode_file(file: Vec<u8>) -> (CadIr, Vec<LossNote>) {
    let result = SldprtCodec
        .decode(&mut Cursor::new(file), &DecodeOptions::default())
        .unwrap();
    (result.ir().clone(), result.report().losses.clone())
}

fn decode_nodes(nodes: &[Node]) -> (CadIr, Vec<LossNote>) {
    let (payload, _) = sequence_of(nodes);
    let mut file = outer_header();
    file.extend_from_slice(&make_block(0x20, "Contents/Config-0-Partition", &payload));
    decode_file(file)
}

fn loss_count(losses: &[LossNote], code: SldprtLossCode) -> usize {
    losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

fn face<'a>(ir: &'a CadIr, suffix: &str) -> &'a Face {
    ir.geometry
        .faces
        .iter()
        .find(|face| face.id.as_str().ends_with(suffix))
        .unwrap_or_else(|| panic!("face {suffix}"))
}

fn loop_ids(face: &Face) -> Vec<String> {
    face.loops
        .stated()
        .map(|id| id.as_str().to_owned())
        .collect()
}

fn has_loop(ir: &CadIr, suffix: &str) -> bool {
    ir.geometry
        .loops
        .iter()
        .any(|loop_| loop_.id.as_str().ends_with(suffix))
}

/// The coedges of `loop_suffix` meet end to start, and the last meets the first.
fn assert_ring_closes(ir: &CadIr, loop_suffix: &str) {
    let loop_ = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str().ends_with(loop_suffix))
        .unwrap_or_else(|| panic!("loop {loop_suffix}"));
    let coedges = loop_.coedges();
    assert!(!coedges.is_empty(), "{loop_suffix}");
    let directed = |id: &cadmpeg_ir::ids::CoedgeId| {
        let coedge = ir
            .geometry
            .coedges
            .iter()
            .find(|coedge| &coedge.id == id)
            .unwrap_or_else(|| panic!("coedge {id}"));
        let edge = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == coedge.edge)
            .unwrap_or_else(|| panic!("edge {}", coedge.edge));
        let ends = edge
            .ends
            .as_ref()
            .unwrap_or_else(|| panic!("edge {}", edge.id));
        match coedge.sense {
            Sense::Forward => (ends.start.clone(), ends.end.clone()),
            Sense::Reversed => (ends.end.clone(), ends.start.clone()),
        }
    };
    let (start, mut arrival) = directed(&coedges[0]);
    for id in coedges.iter().skip(1) {
        let (next, end) = directed(id);
        assert_eq!(arrival, next, "{loop_suffix}");
        arrival = end;
    }
    assert_eq!(arrival, start, "{loop_suffix}");
}

fn set_field(nodes: &mut [Node], kind: u16, index: u16, field: usize, value: F) {
    let node = nodes
        .iter_mut()
        .find(|(node_kind, node_index, _)| *node_kind == kind && *node_index == index)
        .unwrap_or_else(|| panic!("node {kind} {index}"));
    node.2[field] = value;
}

/// FACE 5 with its closed ring LOOP 6, followed by LOOP 11 with field `field`
/// set to `value`: LOOP 11's attributes, FIN, FACE, and next LOOP in order.
fn ring_then_loop(field: usize, value: F) -> Vec<Node> {
    let mut nodes = two_loop_face_nodes(true);
    set_field(&mut nodes, 15, 11, field, value);
    nodes
}

/// [`ring_then_loop`] with LOOP 11 last in the stream, so that the records the
/// ring of LOOP 6 needs precede it.
fn ring_then_loop_last(field: usize, value: F) -> Vec<Node> {
    let mut nodes = ring_then_loop(field, value);
    let at = nodes
        .iter()
        .position(|(kind, index, _)| *kind == 15 && *index == 11)
        .expect("LOOP 11");
    let last = nodes.remove(at);
    nodes.push(last);
    nodes
}

/// FACE 5 keeps the ring `kept` as a loop of coedges.
fn assert_ring_stated(ir: &CadIr, kept: &str) {
    let loop_ = ir
        .geometry
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str().ends_with(kept))
        .unwrap_or_else(|| panic!("loop {kept}"));
    assert!(!loop_.coedges().is_empty(), "{kept}");
}

/// FACE 5 keeps no loop, and its chain carries `topology.not-transferred`
/// rather than the cut loss.
fn assert_chain_unresolved(ir: &CadIr, losses: &[LossNote]) {
    let face = face(ir, "face#5");
    assert!(face.loops.is_partial());
    assert!(
        loop_ids(face).is_empty(),
        "{:?} {losses:#?}",
        loop_ids(face)
    );
    assert_eq!(loss_count(losses, SldprtLossCode::TopologyLoopChainCut), 0);
    assert!(losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::TopologyNotTransferred.kind()));
}

/// The one `topology.loop-chain-cut` note.
fn cut_note(losses: &[LossNote]) -> &LossNote {
    losses
        .iter()
        .find(|loss| loss.code == SldprtLossCode::TopologyLoopChainCut.kind())
        .expect("cut note")
}

#[test]
fn a_face_keeps_the_loops_before_a_missing_loop() {
    let body = triangle_sheet(&[Triangle::at(10, [0.0, 0.0, 0.0]).with_next_loop(99)]);
    let (ir, losses) = decode_file(sldprt_with_body(&body.stream_body()));
    let face = face(&ir, "face#10");
    assert!(face.loops.is_partial());
    let stated = loop_ids(face);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#20")),
        "{stated:?} {losses:#?}"
    );
    assert!(!has_loop(&ir, "loop#99"));
    assert_ring_closes(&ir, "loop#20");
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
    assert!(losses.iter().all(|loss| {
        loss.code != SldprtLossCode::TopologyNotTransferred.kind()
            || !loss.message.contains("unresolved boundary")
    }));
}

#[test]
fn a_face_keeps_the_loops_before_a_loop_another_face_owns() {
    let body = triangle_sheet(&[
        Triangle::at(10, [0.0, 0.0, 0.0]).with_next_loop(120),
        Triangle::at(110, [2.0, 0.0, 0.0]),
    ]);
    let (ir, losses) = decode_file(sldprt_with_body(&body.stream_body()));
    let cut = face(&ir, "face#10");
    assert!(cut.loops.is_partial());
    let stated = loop_ids(cut);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#20")),
        "{stated:?} {losses:#?}"
    );
    assert_ring_closes(&ir, "loop#20");
    let owner = face(&ir, "face#110");
    assert!(!owner.loops.is_partial(), "{losses:#?}");
    let owner_loops = loop_ids(owner);
    assert!(
        matches!(owner_loops.as_slice(), [only] if only.ends_with("loop#120")),
        "{owner_loops:?}"
    );
    assert_ring_closes(&ir, "loop#120");
    assert_eq!(
        cut.loops
            .stated()
            .filter(|id| id.as_str().ends_with("loop#120"))
            .count(),
        0
    );
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
}

#[test]
fn a_face_whose_first_loop_is_missing_states_no_loop() {
    let mut nodes = two_loop_face_nodes(true);
    set_field(&mut nodes, 14, 5, 5, F::P(99));
    let (ir, losses) = decode_nodes(&nodes);
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    assert!(loop_ids(face).is_empty(), "{:?}", loop_ids(face));
    assert!(!has_loop(&ir, "loop#99"));
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
    assert!(
        !cut_note(&losses).message.contains("after LOOP"),
        "{}",
        cut_note(&losses).message
    );
}

#[test]
fn a_loop_that_names_no_fin_does_not_cut_the_chain() {
    let mut nodes = two_loop_face_nodes(false);
    set_field(&mut nodes, 15, 6, 2, F::P(1));
    set_field(&mut nodes, 15, 6, 4, F::P(1));
    nodes.retain(|(_, index, _)| !matches!(*index, 11..=13));
    let (ir, losses) = decode_nodes(&nodes);
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    assert!(
        loop_ids(face).is_empty(),
        "{:?} {losses:#?}",
        loop_ids(face)
    );
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 0);
    assert!(losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::TopologyNotTransferred.kind()));
}

#[test]
fn a_cycle_in_a_loop_chain_does_not_cut_it() {
    let mut nodes = two_loop_face_nodes(true);
    set_field(&mut nodes, 15, 6, 4, F::P(6));
    nodes.retain(|(_, index, _)| !matches!(*index, 11..=14));
    let (ir, losses) = decode_nodes(&nodes);
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    assert!(
        loop_ids(face).is_empty(),
        "{:?} {losses:#?}",
        loop_ids(face)
    );
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 0);
    assert!(losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::TopologyNotTransferred.kind()));
}

#[test]
fn a_vertex_loop_give_up_does_not_cut_the_chain() {
    let (ir, losses) = decode_nodes(&two_loop_face_nodes(false));
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    let stated = loop_ids(face);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#6")),
        "{stated:?} {losses:#?}"
    );
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 0);
}

#[test]
fn a_loop_another_give_up_already_holds_cuts_the_chain_too() {
    let mut nodes = two_loop_face_nodes(true);
    set_field(&mut nodes, 15, 6, 4, F::P(40));
    nodes.retain(|(_, index, _)| !matches!(*index, 11..=14));
    nodes.push((15, 40, vec![F::I(40), F::P(1), F::P(1), F::P(5), F::P(1)]));
    nodes.push((15, 40, vec![F::I(41), F::P(1), F::P(1), F::P(5), F::P(1)]));
    let (ir, losses) = decode_nodes(&nodes);
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    let stated = loop_ids(face);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#6")),
        "{stated:?} {losses:#?}"
    );
    assert!(!has_loop(&ir, "loop#40"));
    // The FACE loses the loops after the cut LOOP although another give-up
    // already holds that LOOP, so the cut stays charged beside it.
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
}

#[test]
fn a_following_loop_with_a_null_face_pointer_cuts_the_chain() {
    let (ir, losses) = decode_nodes(&ring_then_loop(3, F::P(1)));
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    let stated = loop_ids(face);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#6")),
        "{stated:?} {losses:#?}"
    );
    assert_ring_stated(&ir, "loop#6");
    assert!(!has_loop(&ir, "loop#11"));
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
    assert!(
        cut_note(&losses).message.contains("after LOOP 6"),
        "{}",
        cut_note(&losses).message
    );
}

#[test]
fn a_following_loop_with_a_zero_face_pointer_cuts_the_chain() {
    let (ir, losses) = decode_nodes(&ring_then_loop_last(3, F::P(0)));
    let face = face(&ir, "face#5");
    assert!(face.loops.is_partial());
    let stated = loop_ids(face);
    assert!(
        matches!(stated.as_slice(), [only] if only.ends_with("loop#6")),
        "{stated:?} {losses:#?}"
    );
    assert_ring_stated(&ir, "loop#6");
    assert!(!has_loop(&ir, "loop#11"));
    assert_eq!(loss_count(&losses, SldprtLossCode::TopologyLoopChainCut), 1);
}

#[test]
fn a_following_loop_whose_face_pointer_names_an_edge_leaves_the_chain_unresolved() {
    let (ir, losses) = decode_nodes(&ring_then_loop(3, F::P(8)));
    assert_chain_unresolved(&ir, &losses);
}

#[test]
fn a_following_loop_that_names_no_fin_leaves_the_chain_unresolved() {
    let (ir, losses) = decode_nodes(&ring_then_loop(2, F::P(1)));
    assert_chain_unresolved(&ir, &losses);
}

#[test]
fn a_cycle_after_a_closed_ring_leaves_the_chain_unresolved() {
    let (ir, losses) = decode_nodes(&ring_then_loop(4, F::P(6)));
    assert_chain_unresolved(&ir, &losses);
}
