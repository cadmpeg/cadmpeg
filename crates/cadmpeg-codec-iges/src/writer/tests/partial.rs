// SPDX-License-Identifier: Apache-2.0
//! A partial face is left out, and its solid is written as a shell in no
//! manifold solid (§3.4, Content the target cannot hold).

use crate::test_support::decode;

use cadmpeg_ir::topology::{FaceLoops, LoopBoundary, LoopRing, RegionUnstated};

use crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file;
use crate::IgesVersion;

/// A tetrahedron solid as a document of another codec states it: with no
/// IGES native records.
pub(super) fn tetrahedron() -> cadmpeg_ir::CadIr {
    let mut ir = decode(explicit_tetrahedron_solid_file()).ir().clone();
    ir.native = cadmpeg_ir::native::Native::default();
    ir
}

fn messages(synthesis: &crate::writer::Synthesis) -> Vec<&str> {
    synthesis
        .losses
        .iter()
        .map(|loss| loss.message.as_str())
        .collect()
}

#[test]
fn a_solid_with_a_partial_face_writes_its_complete_faces_as_a_shell() {
    let mut ir = tetrahedron();
    let face = &mut ir.geometry.faces[0];
    let loops = face.loops.stated().cloned().collect();
    face.loops = FaceLoops::PartialUnspecified { loops };
    let partial = face.id.as_str().to_owned();

    let written = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert_eq!(written.counts.get("186_manifold_solid_brep"), None);
    assert_eq!(written.counts.get("514_shell"), Some(&1));
    assert_eq!(written.counts.get("510_face"), Some(&3));
    let messages = messages(&written);
    assert!(
        messages
            .iter()
            .any(|message| message.starts_with("IGES writes no partial face")
                && message.contains(&partial)),
        "{messages:?}"
    );
    assert!(
        messages
            .iter()
            .any(|message| message.starts_with("IGES writes no solid for")),
        "{messages:?}"
    );
    let round_trip = decode(written.bytes);
    assert_eq!(round_trip.ir().geometry.faces.len(), 3);
}

#[test]
fn a_region_whose_voids_are_unstated_keeps_every_face() {
    let mut ir = tetrahedron();
    ir.geometry.regions[0].unstated = Some(RegionUnstated::Voids);
    let written = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert_eq!(written.counts.get("186_manifold_solid_brep"), None);
    assert_eq!(written.counts.get("510_face"), Some(&4));
}

#[test]
fn a_complete_solid_is_still_a_manifold_solid() {
    let written =
        crate::writer::tests::synthesize(&tetrahedron(), IgesVersion::V5_3).expect("synthesis");
    assert_eq!(written.counts.get("186_manifold_solid_brep"), Some(&1));
    assert!(!messages(&written)
        .iter()
        .any(|message| message.contains("partial") || message.contains("writes no solid")));
}

/// A written loop states no closed boundary where the coedges of the
/// document's loop do not meet.
fn a_loop_whose_coedges_do_not_meet_has_a_loss(
    mut ir: cadmpeg_ir::CadIr,
    version: IgesVersion,
    entity: &str,
) {
    let unchained = |ir: &cadmpeg_ir::CadIr| {
        let written = crate::writer::tests::synthesize(ir, version).expect("synthesis");
        assert_eq!(written.counts.get(entity), Some(&1), "{:?}", written.counts);
        let mut losses = written.losses;
        losses.retain(|loss| loss.code.local_code() == "writer.face-loops-unchained");
        losses
    };
    assert!(unchained(&ir).is_empty());

    let changed = &mut ir.geometry.loops[0];
    let mut coedges = changed.coedges().to_vec();
    coedges.swap(1, 2);
    changed.boundary = LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("a ring"));
    let id = changed.id.as_str().to_owned();
    let losses = unchained(&ir);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    assert!(
        loss.message.starts_with("1 loop(s)") && loss.message.ends_with(&id),
        "{}",
        loss.message
    );
}

#[test]
fn a_solid_loop_whose_coedges_do_not_meet_is_written_with_a_loss() {
    a_loop_whose_coedges_do_not_meet_has_a_loss(
        tetrahedron(),
        IgesVersion::V5_3,
        "186_manifold_solid_brep",
    );
}

#[test]
fn a_sheet_loop_whose_coedges_do_not_meet_is_written_with_a_loss() {
    a_loop_whose_coedges_do_not_meet_has_a_loss(
        super::covered_uses::first_face_sheet(tetrahedron()),
        IgesVersion::V5_1,
        "144_trimmed_surface",
    );
}
