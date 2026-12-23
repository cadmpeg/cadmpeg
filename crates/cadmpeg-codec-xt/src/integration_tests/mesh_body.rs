// SPDX-License-Identifier: Apache-2.0
//! Mesh-only bodies the writer states, read back through the codec.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::products::Occurrence;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::tessellation::{Meshed, TessellationTriangleGroup};
use cadmpeg_ir::topology::BodyKind;
use cadmpeg_ir::transform::Transform;
use cadmpeg_parasolid::test_support::mesh::mesh_only_body;
use cadmpeg_test_support::assembly::part_definition;

use super::POSITION_TOLERANCE;
use crate::dialect::registry_ids::XT_TRANSMIT_BINARY;
use crate::loss::XtLossCode;
use crate::test_support::place;
use crate::XtCodec;

fn write(ir: &CadIr) -> (Vec<u8>, ExportReport) {
    let plan = XtCodec
        .plan(
            EncodeInput::new(ir, None)
                .with_target(TargetRequest::Explicit(XT_TRANSMIT_BINARY.as_str())),
        )
        .expect("the model has a transmit plan");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("the transmit file writes");
    (bytes, report)
}

fn read(bytes: &[u8]) -> DecodeResult {
    XtCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the written transmit file decodes")
}

/// The mesh-only model with one root occurrence that places its body.
fn placed_mesh_body(transform: Transform) -> CadIr {
    let mut ir = mesh_only_body(BodyKind::General).expect("the mesh fixture");
    let definition = part_definition(
        "test:model:product#mesh",
        vec![ir.geometry.bodies[0].id.clone()],
    );
    let occurrence = Occurrence::new(
        OccurrenceId::mint("test:model:occurrence#root").unwrap(),
        definition.id.clone(),
        Some(transform),
    );
    ir.model.product_definitions.push(definition);
    place(&mut ir, None, occurrence);
    ir
}

#[test]
fn a_closed_mesh_only_body_reads_back_as_a_solid_with_its_triangles_normals_and_placement() {
    let placement = Transform::affine([
        [0.0, -1.0, 0.0, 4.0],
        [1.0, 0.0, 0.0, -2.0],
        [0.0, 0.0, 1.0, 7.5],
    ])
    .unwrap();
    let source = placed_mesh_body(placement);
    let (bytes, report) = write(&source);
    assert!(report.losses.iter().all(|loss| {
        loss.code != XtLossCode::WriterBodyOmitted.kind()
            && loss.code != XtLossCode::WriterTessellationOmitted.kind()
            && loss.code != XtLossCode::WriterMeshDetailOmitted.kind()
    }));
    let restated: Vec<_> = report
        .losses
        .iter()
        .filter(|loss| loss.code == XtLossCode::WriterBodyKindRestated.kind())
        .collect();
    assert_eq!(restated.len(), 1);
    assert!(restated[0].message.contains("1 general as solid"));
    let decoded = read(&bytes);
    let model = &decoded.ir().geometry;
    let [body] = model.bodies.as_slice() else {
        panic!("one body");
    };
    assert_eq!(body.kind, BodyKind::Solid);
    let [face] = model.faces.as_slice() else {
        panic!("one mesh face");
    };
    let [tessellation] = decoded.ir().model.tessellations.as_slice() else {
        panic!("one tessellation");
    };
    assert_eq!(
        tessellation.of,
        Meshed::Body {
            body: body.id.clone(),
            faces: vec![face.id.clone()],
        }
    );
    let written = &source.model.tessellations[0];
    assert_eq!(tessellation.triangles(), written.triangles());
    assert_eq!(tessellation.vertex_normals(), written.vertex_normals());
    let read_vertices = tessellation.vertices();
    assert_eq!(read_vertices.len(), written.vertex_count());
    for (read, written) in read_vertices.iter().zip(written.vertices()) {
        assert!(
            cadmpeg_ir::math::Point3::distance(read.get(), written.get()) <= POSITION_TOLERANCE
        );
    }
    let [root] = decoded.ir().model.occurrences.as_slice() else {
        panic!("one root occurrence");
    };
    for (read, written) in root
        .transform
        .unwrap()
        .affine_rows()
        .iter()
        .flatten()
        .zip(placement.affine_rows().iter().flatten())
    {
        assert!((read - written).abs() <= POSITION_TOLERANCE);
    }
}

#[test]
fn an_unstated_tessellation_detail_and_a_b_rep_tessellation_are_charged() {
    let mut source = cadmpeg_ir::examples::unit_cube().unwrap();
    let mesh = mesh_only_body(BodyKind::General).expect("the mesh fixture");
    source
        .geometry
        .bodies
        .extend(mesh.geometry.bodies.iter().cloned());
    let grouped = mesh.model.tessellations[0]
        .clone()
        .with_triangle_groups(vec![TessellationTriangleGroup {
            source_id: None,
            face: None,
            triangles: vec![0, 1, 2, 3],
        }])
        .unwrap();
    let cube_body = source.geometry.bodies[0].id.clone();
    let mut shading = mesh.model.tessellations[0].clone().with_of(Meshed::Body {
        body: cube_body,
        faces: Vec::new(),
    });
    shading.id =
        cadmpeg_ir::tessellation::TessellationId::mint("test:model:tessellation#cube").unwrap();
    source.model.tessellations.push(grouped);
    source.model.tessellations.push(shading);
    let (bytes, report) = write(&source);
    let charged = |code: XtLossCode| {
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(charged(XtLossCode::WriterMeshDetailOmitted), 1);
    assert_eq!(charged(XtLossCode::WriterTessellationOmitted), 1);
    assert_eq!(charged(XtLossCode::WriterBodyOmitted), 0);
    let decoded = read(&bytes);
    assert_eq!(decoded.ir().geometry.bodies.len(), 2);
    assert_eq!(decoded.ir().geometry.faces.len(), 7);
}

#[test]
fn an_open_mesh_is_charged_and_reads_back_as_a_sheet() {
    let source = cadmpeg_parasolid::test_support::mesh::open_mesh_only_body(BodyKind::Sheet)
        .expect("the mesh fixture");
    let (bytes, report) = write(&source);
    let charged = |code: XtLossCode| {
        report
            .losses
            .iter()
            .filter(|loss| loss.code == code.kind())
            .count()
    };
    assert_eq!(charged(XtLossCode::WriterOpenMeshAssumed), 1);
    assert_eq!(charged(XtLossCode::WriterBodyKindRestated), 0);
    let decoded = read(&bytes);
    let model = &decoded.ir().geometry;
    assert_eq!(model.bodies[0].kind, BodyKind::Sheet);
    let [tessellation] = decoded.ir().model.tessellations.as_slice() else {
        panic!("one tessellation");
    };
    assert_eq!(
        tessellation.triangles(),
        source.model.tessellations[0].triangles()
    );
}
