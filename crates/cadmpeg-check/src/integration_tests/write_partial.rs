// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::test_support::service_decode_context as context;
use cadmpeg_ir::codec::write::partial::{without_faces_and_bodies, without_partial_topology};
use cadmpeg_ir::topology::{BodyKind, FaceLoops, RegionUnstated};
use std::collections::BTreeSet;

fn cube_with_partial_face() -> (cadmpeg_ir::CadIr, String) {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let face = &mut ir.geometry.faces[0];
    let loops = face.loops.stated().cloned().collect();
    face.loops = FaceLoops::PartialUnspecified { loops };
    let id = face.id.as_str().to_owned();
    (ir, id)
}

fn messages(losses: &[cadmpeg_ir::report::loss::LossNote]) -> Vec<&str> {
    losses.iter().map(|loss| loss.message.as_str()).collect()
}

#[test]
fn a_partial_face_is_left_out_and_its_solid_is_written_as_a_valid_sheet() {
    let (ir, partial) = cube_with_partial_face();
    let (written, losses) = without_partial_topology(&context(), &ir, "TEST", "shells")
        .unwrap()
        .unwrap();
    let geometry = &written.geometry;
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len() - 1);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != partial && !face.loops.is_partial()));
    assert_eq!(geometry.loops.len(), ir.geometry.loops.len() - 1);
    assert_eq!(geometry.coedges.len(), ir.geometry.coedges.len() - 4);
    assert_eq!(geometry.edges.len(), ir.geometry.edges.len());
    assert_eq!(geometry.surfaces.len(), ir.geometry.surfaces.len() - 1);
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    let messages = messages(&losses);
    assert_eq!(messages.len(), 2, "{messages:?}");
    assert!(
        messages[0].starts_with("TEST writes no partial face") && messages[0].contains(&partial)
    );
    assert!(messages[1].starts_with("TEST writes no solid for"));
}

#[test]
fn a_marked_region_lists_its_shells_and_keeps_every_face() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    ir.geometry.regions[0].unstated = Some(RegionUnstated::Voids);
    let (written, losses) = without_partial_topology(&context(), &ir, "TEST", "shells")
        .unwrap()
        .unwrap();
    let geometry = &written.geometry;
    assert!(geometry.regions[0].unstated.is_none());
    assert_eq!(
        geometry.regions[0].stated_shells().collect::<Vec<_>>(),
        ir.geometry.regions[0].stated_shells().collect::<Vec<_>>()
    );
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len());
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
    assert_eq!(messages(&losses).len(), 1);
}

#[test]
fn a_dropped_face_opens_its_solid_into_a_valid_sheet() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let dropped = ir.geometry.faces[0].id.as_str().to_owned();
    let written = without_faces_and_bodies(
        &context(),
        &ir,
        &BTreeSet::from([dropped.as_str()]),
        &BTreeSet::new(),
        &mut None,
    )
    .unwrap();
    let geometry = &written.geometry;
    assert_eq!(geometry.faces.len(), ir.geometry.faces.len() - 1);
    assert!(geometry
        .faces
        .iter()
        .all(|face| face.id.as_str() != dropped));
    assert_eq!(geometry.loops.len(), ir.geometry.loops.len() - 1);
    assert_eq!(geometry.coedges.len(), ir.geometry.coedges.len() - 4);
    assert_eq!(geometry.edges.len(), ir.geometry.edges.len());
    assert_eq!(geometry.surfaces.len(), ir.geometry.surfaces.len() - 1);
    assert_eq!(geometry.shells.len(), ir.geometry.shells.len());
    assert_eq!(geometry.bodies[0].kind, BodyKind::Sheet);
    let report = crate::validate::validate_neutral(&written).unwrap();
    assert!(report.is_ok(), "{:?}", report.findings);
}
