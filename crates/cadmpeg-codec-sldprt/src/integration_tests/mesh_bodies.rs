// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::container::{make_block, outer_header};
use crate::test_support::parasolid::mesh::{
    decoded_mesh_tetrahedron_stream, mesh_body_sequence, received_mesh_tetrahedron_pair,
};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_parasolid::test_support::sequence::topology_sequence;

fn mesh_body_losses(result: &cadmpeg_test_support::EditableDecodeResult) -> usize {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "geometry.mesh-body-not-transferred")
        .count()
}

#[track_caller]
fn assert_decodes_the_tetrahedron(result: &cadmpeg_test_support::EditableDecodeResult) {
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
    assert_eq!(mesh_body_losses(result), 0);
    assert_valid(result);
}

#[track_caller]
fn assert_one_mesh_body_loss(result: &cadmpeg_test_support::EditableDecodeResult, source: &str) {
    let mesh_losses = cadmpeg_test_support::losses::charged_local(
        &result.report().losses,
        "geometry.mesh-body-not-transferred",
    );
    assert_eq!(mesh_losses.len(), 1);
    assert!(mesh_losses[0].contains(source), "{}", mesh_losses[0]);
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
    assert_decodes_the_tetrahedron(&result);
}

#[test]
fn received_parasolid_mesh_file_pairs_with_partition_and_decodes() {
    let (transmit, mesh_file) = received_mesh_tetrahedron_pair();
    let mut combined = transmit.clone();
    combined.extend_from_slice(&mesh_file);

    let mut source = outer_header();
    source.extend(make_block(0x41, "Contents/Config-0-Partition", &combined));
    let result = decode(source);
    assert_decodes_the_tetrahedron(&result);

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
    assert_one_mesh_body_loss(&result, "graphics body");
    assert_valid(&result);
}

/// `docs/formats/sldprt.md` §2.3: the end tag of a graphics body folder that no other node
/// comes before closes a folder that holds no body.
#[test]
fn an_empty_graphics_body_folder_reports_no_mesh_loss() {
    use crate::test_support::history::resolved_feature_classes_with_ids;

    let losses = |entries: &[(&str, &str, u32)]| {
        let mut source = outer_header();
        source.extend(make_block(
            0x42,
            "Contents/Config-0-ResolvedFeatures",
            &resolved_feature_classes_with_ids(entries),
        ));
        source.extend(make_block(
            0x43,
            "swXmlContents/KeyWords",
            br#"<Keywords Name="Part"><Configuration Name="Default"/></Keywords>"#,
        ));
        mesh_body_losses(&decode(source))
    };
    let opening = ("moFeatGraphicsBodyFolder_c", "Graphics1", 7);
    let closing = ("moFtrFolder_c", "Graphics1___EndTag___", 8);
    assert_eq!(losses(&[opening, closing]), 0);
    let held = ("moFeature_c", "Graphics2", 9);
    assert_eq!(losses(&[opening, held, closing]), 1);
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
    assert_one_mesh_body_loss(&result, "SolidWorks mesh body");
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
