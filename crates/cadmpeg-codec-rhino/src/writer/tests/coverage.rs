// SPDX-License-Identifier: Apache-2.0
//! Model arenas the 3DM write does not represent are reported, not dropped.

use cadmpeg_test_support::design::with_design_content;
use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::Point3;

use crate::{RhinoArchiveVersion, RhinoCodec};

fn write_v8(ir: &CadIr) -> (Vec<u8>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let plan = RhinoCodec
        .plan(
            EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("the document is writable");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write");
    let losses = report
        .losses
        .into_iter()
        .filter(|loss| loss.code.namespace() == "export")
        .collect();
    (bytes, losses)
}

#[test]
fn a_body_with_design_content_is_written_and_the_content_reported() {
    let mut ir = super::planar_tetrahedron();
    with_design_content(&mut ir);

    let (bytes, omitted) = write_v8(&ir);
    assert_eq!(omitted.len(), 2, "{omitted:?}");
    for arena in ["attributes", "design.parameters"] {
        assert!(
            omitted.iter().any(|loss| {
                loss.code.local_code() == "arena.omitted" && loss.message.contains(arena)
            }),
            "{arena}: {omitted:?}"
        );
    }
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written archive decodes");
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}

#[test]
fn design_content_alone_writes_an_empty_archive_and_says_so() {
    let mut ir = super::planar_tetrahedron();
    with_design_content(&mut ir);
    ir.model.attributes.clear();
    ir.geometry = cadmpeg_ir::brep::Topology::default();

    let (_, omitted) = write_v8(&ir);
    assert_eq!(omitted.len(), 2, "{omitted:?}");
    assert!(
        omitted
            .iter()
            .any(|loss| loss.code.local_code() == "output.empty"),
        "{omitted:?}"
    );
    assert!(
        omitted.iter().any(|loss| {
            loss.code.local_code() == "arena.omitted" && loss.message.contains("design.parameters")
        }),
        "{omitted:?}"
    );
}

#[test]
fn the_display_mesh_of_a_brep_body_is_withheld_and_named() {
    let mut ir = super::planar_tetrahedron();
    let mut mesh = cadmpeg_ir::tessellation::Tessellation::new(
        cadmpeg_ir::ids::TessellationId::mint("cadir:model:tessellation#display")
            .expect("identity"),
        cadmpeg_ir::tessellation::TessellationMesh::List {
            vertices: vec![
                cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(1.0, 0.0, 0.0),
                cadmpeg_ir::math::Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .expect("mesh");
    mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
        body: ir.geometry.bodies[0].id.clone(),
        faces: Vec::new(),
    };
    ir.model.tessellations.push(mesh);

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("the body is written without its display mesh");
    let withheld = crate::loss::RhinoLossCode::WriterBodyMeshWithheld.kind();
    assert!(
        plan.report().losses.iter().any(|loss| loss.code == withheld
            && loss.message.contains("cadir:model:tessellation#display")),
        "{:?}",
        plan.report().losses
    );
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written archive decodes");
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
    assert!(decoded.ir().model.tessellations.is_empty());
}

#[test]
fn a_carrier_from_another_format_is_written_without_its_source_identity() {
    let mut ir = super::planar_tetrahedron();
    ir.geometry.surfaces[0].source_object = Some(cadmpeg_ir::SourceObjectAssociation {
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Independent),
        ..cadmpeg_ir::SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("iges"),
            cadmpeg_core::nonblank_literal!("D7"),
        )
    });

    let plan = RhinoCodec
        .plan(
            EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                RhinoArchiveVersion::V8.descriptor().id.as_str(),
            )),
        )
        .expect("the surface is written without its source identity");
    let omitted = crate::loss::RhinoLossCode::WriterSourceAssociationOmitted.kind();
    assert!(
        plan.report().losses.iter().any(|loss| loss.code == omitted
            && loss
                .message
                .starts_with("1 source-object association(s) were not written")),
        "{:?}",
        plan.report().losses
    );
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write");
    let decoded = RhinoCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written archive decodes");
    assert_eq!(decoded.ir().geometry.faces.len(), 4);
}

#[test]
fn display_and_unresolved_meshes_keep_their_role_on_write() {
    use cadmpeg_ir::ids::TessellationId;
    use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};
    let mut ir = super::planar_tetrahedron();
    let mesh = Tessellation::new(
        TessellationId::mint("cadir:model:tessellation#role").expect("id"),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .expect("mesh");
    ir.model.tessellations.push(mesh);
    for (role, unresolved) in [
        (
            Meshed::Display {
                definition: "cadir:model:product#part".try_into().expect("id"),
            },
            false,
        ),
        (
            Meshed::Presentation {
                presentation: "cadir:model:pmi#marker".try_into().expect("id"),
            },
            false,
        ),
        (Meshed::Unresolved, true),
    ] {
        ir.model.tessellations[0].of = role;
        let plan = RhinoCodec
            .plan(
                EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit(
                    RhinoArchiveVersion::V8.descriptor().id.as_str(),
                )),
            )
            .expect("plan");
        let code = if unresolved {
            crate::loss::RhinoLossCode::WriterUnresolvedMesh
        } else {
            crate::loss::RhinoLossCode::WriterDisplayMeshWithheld
        };
        assert!(plan
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == code.kind()
                && loss.message.contains("cadir:model:tessellation#role")));
        let mut bytes = Vec::new();
        plan.write_to(&mut bytes).expect("write");
        let decoded = RhinoCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode");
        assert_eq!(
            decoded.ir().model.tessellations.len(),
            usize::from(unresolved)
        );
        if unresolved {
            assert_eq!(
                decoded.ir().model.tessellations[0].vertices(),
                ir.model.tessellations[0].vertices()
            );
        }
    }
}
