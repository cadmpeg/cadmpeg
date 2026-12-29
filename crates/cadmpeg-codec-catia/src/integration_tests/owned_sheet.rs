// SPDX-License-Identifier: Apache-2.0

use super::decode;
use crate::test_support::test_b2::planar_two_edge_sheet;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::{admission::EvaluationAdmission, decode::pcurve_uv};
use cadmpeg_ir::topology::Sense;
use cadmpeg_test_support::catia::joined_planar_sheet;
use std::collections::BTreeMap;

const FORWARD_SHEET_ROSTER: u8 = 0x03;
const REVERSED_SHEET_ROSTER: u8 = 0x33;
const CLOSED_LOOP_TAIL: u8 = 0x01;

#[test]
fn native_owned_sheet_decodes_joined_faces() {
    let decoded = decode(joined_planar_sheet(FORWARD_SHEET_ROSTER, CLOSED_LOOP_TAIL));
    assert_joined_faces(decoded.ir(), Sense::Forward);
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code.local_code() != "topology.owned-patch-sense-inferred"));
    let exactness = decoded.source_fidelity().annotations.exactness();
    for face in &decoded.ir().geometry.faces {
        assert_ne!(
            exactness
                .get(face.id.as_str())
                .and_then(|note| note.fields().get("sense").copied()),
            Some(cadmpeg_ir::Exactness::Inferred)
        );
    }
}

#[test]
fn a_set_roster_bit_reverses_the_face_and_its_loops() {
    let forward = decode(joined_planar_sheet(FORWARD_SHEET_ROSTER, CLOSED_LOOP_TAIL));
    let reversed = decode(joined_planar_sheet(REVERSED_SHEET_ROSTER, CLOSED_LOOP_TAIL));
    assert_joined_faces(reversed.ir(), Sense::Reversed);
    let senses = |ir: &CadIr| -> BTreeMap<_, _> {
        ir.geometry
            .coedges
            .iter()
            .map(|side| ((side.owner_loop.clone(), side.edge.clone()), side.sense))
            .collect()
    };
    let (forward, reversed) = (senses(forward.ir()), senses(reversed.ir()));
    assert_eq!(forward.len(), reversed.len());
    assert!(forward.iter().all(|(side, sense)| reversed[side] != *sense));
}

#[test]
fn native_owned_sheet_rejects_an_invalid_roster_or_loop() {
    let invalid_roster = decode(joined_planar_sheet(0x31, CLOSED_LOOP_TAIL));
    assert!(invalid_roster.ir().geometry.faces.is_empty());
    let invalid_loop = decode(joined_planar_sheet(FORWARD_SHEET_ROSTER, 0x05));
    assert_eq!(invalid_loop.ir().geometry.faces.len(), 1);
    assert!(invalid_loop
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|side| side.radial_next == side.id));
}

#[test]
fn planar_two_edge_sheet_reports_inferred_binding_and_face_sense() {
    let decoded = decode(planar_two_edge_sheet(0x1b));
    let [face] = decoded.ir().geometry.faces.as_slice() else {
        panic!("one recovered planar face");
    };
    assert_eq!(decoded.ir().geometry.edges.len(), 2);
    assert_eq!(face.sense, Sense::Reversed);
    let notes = decoded.source_fidelity().annotations.exactness();
    assert_eq!(
        notes[face.id.as_str()].fields()["sense"],
        cadmpeg_ir::Exactness::Inferred
    );
    let inference = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code.local_code() == "topology.two-edge-binding-inferred")
        .expect("two-edge binding loss");
    assert!(inference
        .message
        .contains("pcurve binding from endpoint proximity"));
    assert!(inference
        .message
        .contains("face sense from the class-61 singleton occurrence bit"));
}

#[test]
fn planar_two_edge_sheet_states_its_pcurve_uses_along_the_loop() {
    let decoded = decode(planar_two_edge_sheet(0x1b));
    let arena = &decoded.ir().geometry;
    let ring = arena.loops[0].coedges();
    let ends: Vec<_> = ring
        .iter()
        .map(|id| {
            let coedge = arena.coedges.iter().find(|coedge| &coedge.id == id);
            let [pcurve_use] = coedge.expect("emitted coedge").pcurves.as_slice() else {
                panic!("one pcurve use for each coedge");
            };
            let pcurve = arena
                .pcurves
                .iter()
                .find(|pcurve| pcurve.id == pcurve_use.pcurve)
                .expect("emitted pcurve");
            pcurve_use
                .parameter_range
                .expect("stated interval")
                .endpoints()
                .map(|parameter| {
                    pcurve_uv(EvaluationAdmission::Standard, &pcurve.geometry, parameter)
                        .expect("pcurve point")
                        .get()
                })
        })
        .collect();
    let [first, second] = ends.as_slice() else {
        panic!("two coedges in the loop");
    };
    assert_ne!(first[0], first[1]);
    assert_eq!(first[1], second[0]);
    assert_eq!(second[1], first[0]);
}

#[test]
fn planar_two_edge_sheet_requires_matching_owner_complement() {
    let decoded = decode(planar_two_edge_sheet(0x1f));
    assert!(decoded.ir().geometry.surfaces.is_empty());
    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(decoded.ir().geometry.edges.is_empty());
    assert!(decoded.ir().geometry.faces.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| { loss.code.local_code() != "topology.two-edge-binding-inferred" }));
}

fn assert_joined_faces(ir: &CadIr, sense: Sense) {
    assert_eq!(ir.geometry.faces.len(), 2);
    assert_eq!(ir.geometry.edges.len(), 7);
    assert!(ir.geometry.faces.iter().all(|face| face.sense == sense));
    let shared: Vec<_> = ir
        .geometry
        .coedges
        .iter()
        .filter(|side| side.radial_next != side.id)
        .collect();
    let [first, second] = shared.as_slice() else {
        panic!("one edge shared by two coedges");
    };
    assert_eq!(first.edge, second.edge);
    assert_eq!(first.radial_next, second.id);
    assert_eq!(second.radial_next, first.id);
    assert_ne!(first.sense, second.sense);
}
