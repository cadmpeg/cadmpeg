// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::mesh::{
    decoded_mesh_tetrahedron_stream, mesh_body_sequence, received_mesh_tetrahedron_pair,
};
use crate::test_support::parasolid::sequence::topology_sequence;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::tessellation::Meshed;

/// The losses that state an unusable MESH body or carrier.
fn mesh_body_losses(result: &cadmpeg_test_support::EditableDecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "geometry.mesh-body-not-transferred")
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
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { .. })
    )));
    assert!(mesh_body_losses(&result) > 0);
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
fn embedded_parasolid_mesh_body_decodes_polygonal_geometry_and_tessellation() {
    let mut source = outer_header();
    source.extend(make_block(
        0x41,
        "Contents/Config-0-Partition",
        &decoded_mesh_tetrahedron_stream(),
    ));
    let result = decode(source);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
        &surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(poly))
            if poly.vertices().len() == 4 && poly.triangles().len() == 4
    )));
    assert!(result
        .ir()
        .model
        .tessellations
        .iter()
        .any(|mesh| matches!(mesh.of, Meshed::Body { .. }) && mesh.triangle_count() == 4));
    assert_eq!(mesh_body_losses(&result), 0);
    assert_valid(&result);
}

#[test]
fn received_parasolid_mesh_file_pairs_with_partition_and_decodes() {
    let (transmit, mesh_file) = received_mesh_tetrahedron_pair();
    let mut combined = transmit.clone();
    combined.extend_from_slice(&mesh_file);

    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &combined));
    let result = decode(source);
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.surfaces.iter().any(|surface| matches!(
        &surface.geometry,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(poly))
            if poly.vertices().len() == 4 && poly.triangles().len() == 4
    )));
    assert!(result
        .ir()
        .model
        .tessellations
        .iter()
        .any(|mesh| matches!(mesh.of, Meshed::Body { .. }) && mesh.triangle_count() == 4));
    assert_eq!(mesh_body_losses(&result), 0);
    assert_valid(&result);

    // Without the following `: MESH FILE`, the received MESH reports
    // `geometry.mesh-body-not-transferred`.
    let mut without_mesh_file = outer_header();
    without_mesh_file.extend(make_block(0x41, "Contents/Config-0-Partition", &transmit));
    let missing_result = decode(without_mesh_file);
    assert!(mesh_body_losses(&missing_result) > 0);
}

#[test]
fn analytic_topology_has_no_mesh_body_loss() {
    let (payload, _) = topology_sequence();
    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &payload));
    let result = decode(source);
    assert_eq!(mesh_body_losses(&result), 0);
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
    assert!(mesh_body_losses(&result) > 0);
}

#[test]
fn graphics_body_feature_without_brep_retains_display_meshes_and_reports_mesh_loss() {
    use crate::test_support::history::resolved_feature_classes_with_ids;
    use crate::test_support::tessellation::display_list_payload;

    let mut source = outer_header();
    source.extend(make_block(
        0x41,
        "Contents/DisplayLists",
        &display_list_payload(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moFeatGraphicsBodyFolder_c", "Graphics1", 7)]),
    ));
    source.extend(make_block(
        0x43,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Configuration Name="Default"/></Keywords>"#,
    ));

    let result = decode(source);
    assert!(!result.report().geometry_transferred());
    assert!(!result.ir().model.tessellations.is_empty());
    let mesh_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "geometry.mesh-body-not-transferred")
        .collect::<Vec<_>>();
    assert_eq!(mesh_losses.len(), 1);
    assert!(
        mesh_losses[0].message.contains("graphics body"),
        "{}",
        mesh_losses[0].message
    );
    assert_valid(&result);
}

#[test]
fn native_mesh_body_feature_without_parasolid_mesh_reports_mesh_loss() {
    use crate::test_support::history::resolved_feature_classes_with_ids;

    let mut source = outer_header();
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moMeshBodyFeature_c", "Mesh1", 7)]),
    ));
    source.extend(make_block(
        0x43,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Configuration Name="Default"/></Keywords>"#,
    ));

    let result = decode(source);
    assert!(!result.report().geometry_transferred());
    let mesh_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "geometry.mesh-body-not-transferred")
        .collect::<Vec<_>>();
    assert_eq!(mesh_losses.len(), 1);
    assert!(
        mesh_losses[0].message.contains("SolidWorks mesh body"),
        "{}",
        mesh_losses[0].message
    );
    assert_valid(&result);
}

#[test]
fn native_mesh_body_feature_with_decoded_parasolid_mesh_has_no_mesh_loss() {
    use crate::test_support::history::resolved_feature_classes_with_ids;

    let mut source = outer_header();
    source.extend(make_block(
        0x41,
        "Contents/Config-0-Partition",
        &decoded_mesh_tetrahedron_stream(),
    ));
    source.extend(make_block(
        0x42,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_feature_classes_with_ids(&[("moMeshBodyFeature_c", "Mesh1", 7)]),
    ));
    source.extend(make_block(
        0x43,
        "swXmlContents/KeyWords",
        br#"<Keywords Name="Part"><Configuration Name="Default"/></Keywords>"#,
    ));

    let result = decode(source);
    assert!(result.report().geometry_transferred());
    assert_eq!(mesh_body_losses(&result), 0);
    assert_valid(&result);
}
