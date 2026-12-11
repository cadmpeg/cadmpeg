// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::mesh::mesh_body_sequence;
use crate::test_support::parasolid::sequence::topology_sequence;

/// The losses that state an unusable MESH carrier.
fn mesh_carrier_losses(result: &cadmpeg_test_support::EditableDecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            loss.code.local_code() == "geometry.carrier-not-transferred"
                && loss.message.starts_with("MESH ")
        })
        .count()
}

#[test]
fn mesh_bodies_transfer_their_topology_on_opaque_surfaces() {
    let mut source = outer_header();
    source.extend(make_block(
        0x41,
        "Contents/Config-0-Partition",
        &mesh_body_sequence(2, 2),
    ));
    let result = decode(source);
    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert!(!result.ir().geometry.faces.is_empty());
    assert!(result.ir().geometry.surfaces.iter().all(|surface| matches!(
        surface.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(
            cadmpeg_ir::geometry::SolvedSurfaceGeometry::Unknown { .. }
        )
    )));
    assert!(mesh_carrier_losses(&result) > 0);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "geometry.face-support-surface-untyped")
            .count(),
        1
    );
    assert_valid(&result);
}

#[test]
fn analytic_topology_has_no_mesh_body_loss() {
    let (payload, _) = topology_sequence();
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &payload));
    let result = decode(source);
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.starts_with("MESH ")));
}

#[test]
fn mesh_carrier_loss_survives_geometry_transfer_from_another_site() {
    use crate::test_support::container::sldprt_with_body;
    use crate::test_support::parasolid::owned_triangle;
    use crate::test_support::parasolid::triangle_sheet;

    let mut source =
        sldprt_with_body(&triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body());
    source.extend(make_block(
        0x42,
        "Contents/Config-1-Partition",
        &mesh_body_sequence(1, 1),
    ));
    let result = decode(source);
    assert!(result.report().geometry_transferred());
    assert!(result
        .ir()
        .geometry
        .faces
        .iter()
        .any(|face| face.id.as_str().contains("face#10")));
    assert!(mesh_carrier_losses(&result) > 0);
}
