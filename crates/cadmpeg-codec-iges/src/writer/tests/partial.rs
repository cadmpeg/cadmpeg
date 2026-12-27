// SPDX-License-Identifier: Apache-2.0
//! A partial face is left out, and its solid is written as a shell in no
//! manifold solid (§3.4, Content the target cannot hold).

use crate::test_support::{beside, decode};

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::topology::{BodyKind, FaceLoops, LoopBoundary, LoopRing, RegionUnstated, Shell};
use cadmpeg_test_support::losses::charged;

use crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file;
use crate::IgesVersion;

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
fn a_shell_that_its_region_does_not_list_leaves_the_solid_written() {
    let mut ir = tetrahedron();
    let region = ir.geometry.regions[0].id.clone();
    let unlisted = "test:brep:shell#unlisted".try_into().expect("a shell id");
    ir.geometry.shells.push(Shell::new(unlisted, region));
    let written = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).expect("synthesis");
    assert_eq!(written.counts.get("186_manifold_solid_brep"), Some(&1));
    assert_eq!(written.counts.get("510_face"), Some(&4));
}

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

/// The solid with a partial face loses its volume and that face only, at each
/// target, and the complete solid beside it keeps its form.
#[test]
fn a_partial_solid_beside_a_solid_keeps_its_complete_faces_at_every_target() {
    let mut partial = tetrahedron();
    let face = &mut partial.geometry.faces[0];
    let loops = face.loops.stated().cloned().collect();
    face.loops = FaceLoops::PartialUnspecified { loops };
    let ir = beside(partial, unit_cube().expect("the cube"));
    for version in IgesVersion::ALL {
        let (written, _) =
            crate::writer::tests::synthesis_and_dispositions(&ir, version).expect("synthesis");
        let losses = &written.losses;
        assert_eq!(
            charged(losses, "export/face.partial").len(),
            1,
            "{version:?}"
        );
        assert_eq!(
            charged(losses, "export/solid.partial").len(),
            1,
            "{version:?}"
        );
        for omitted in ["iges/writer.face-omitted", "iges/writer.body-omitted"] {
            assert!(
                charged(losses, omitted).is_empty(),
                "{version:?}: {losses:#?}"
            );
        }
        let solids = usize::from(!matches!(version, IgesVersion::V4_0 | IgesVersion::V5_0));
        assert_eq!(
            written.counts.get("186_manifold_solid_brep").copied(),
            (solids != 0).then_some(solids),
            "{version:?}"
        );
        let read = decode(written.bytes);
        let geometry = &read.ir().geometry;
        assert_eq!(geometry.faces.len(), 3 + 6, "{version:?}: {losses:#?}");
        assert_eq!(geometry.bodies.len(), 2, "{version:?}: {losses:#?}");
        if solids != 0 {
            let read_solids = geometry
                .bodies
                .iter()
                .filter(|body| body.kind == BodyKind::Solid);
            assert_eq!(read_solids.count(), solids, "{version:?}");
        }
    }
}

#[test]
fn a_region_with_unstated_voids_keeps_its_faces_at_every_target() {
    let mut ir = tetrahedron();
    ir.geometry.regions[0].unstated = Some(RegionUnstated::Voids);
    for version in IgesVersion::ALL {
        let (written, _) =
            crate::writer::tests::synthesis_and_dispositions(&ir, version).expect("synthesis");
        assert_eq!(charged(&written.losses, "export/solid.partial").len(), 1);
        assert!(charged(&written.losses, "iges/writer.face-omitted").is_empty());
        let read = decode(written.bytes);
        assert_eq!(read.ir().geometry.faces.len(), 4, "{version:?}");
        assert_eq!(read.ir().geometry.bodies.len(), 1, "{version:?}");
    }
}
