// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic Wave 2 tests covering Whip! binary and extended binary
//! W2D opcodes, expanded HSF W3D primitives/quantization/cameras/includes,
//! object-definition node bindings, and `DWFx` XPS property-element brushes,
//! transforms, and `<PathGeometry>`.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::tessellation::{ColorAddressing, Meshed, TessellationMesh};
use cadmpeg_ir::topology::{BodyKind, FaceLoops};
use cadmpeg_ir::views::ViewProjection;
use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

use crate::loss::DwfLossCode;
use crate::planar::MM_PER_INCH;
use crate::DwfCodec;

fn decode_design(bytes: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    DwfCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn push_exbo(out: &mut Vec<u8>, opcode: u16, payload: &[u8]) {
    let size = u32::try_from(2 + payload.len() + 1).expect("exbo size");
    out.push(b'{');
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&opcode.to_le_bytes());
    out.extend_from_slice(payload);
    out.push(b'}');
}

fn push_vec3(out: &mut Vec<u8>, v: [f32; 3]) {
    for c in v {
        out.extend_from_slice(&c.to_le_bytes());
    }
}

fn approx_eq(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "expected {expected}, got {actual} (tol {tol})"
    );
}

#[test]
fn decodes_w2d_single_byte_binary_opcodes_and_relative_origin() {
    let mut stream = b"(DWF V00.55)".to_vec();
    // 0x4F: Set origin (10, 20)
    stream.push(0x4F);
    stream.extend_from_slice(&10_i32.to_le_bytes());
    stream.extend_from_slice(&20_i32.to_le_bytes());
    // 0x0B: Layer 7
    stream.push(0x0B);
    stream.extend_from_slice(&7_u32.to_le_bytes());
    // 0x43: RGBA color
    stream.extend_from_slice(&[0x43, 255, 16, 32, 200]);
    // 0x63: Indexed color (index 1 = red)
    stream.extend_from_slice(&[0x63, 1]);
    // 0x17: Line weight
    stream.push(0x17);
    stream.extend_from_slice(&2_i32.to_le_bytes());
    // 0x0C: Relative 16-bit line: (0,0)->(5,0) from origin (10,20) => (10,20)->(15,20)
    stream.push(0x0C);
    for d in [0_i16, 0, 5, 0] {
        stream.extend_from_slice(&d.to_le_bytes());
    }
    // 0x4C: Absolute 32-bit line: (0,0)->(10,10)
    stream.push(0x4C);
    for v in [0_i32, 0, 10, 10] {
        stream.extend_from_slice(&v.to_le_bytes());
    }
    // 0x10: Relative 16-bit polyline using extended u16 count (first byte 0)
    stream.push(0x10);
    stream.push(0);
    stream.extend_from_slice(&3_u16.to_le_bytes());
    for [dx, dy] in [[0_i16, 0], [5, 0], [0, 5]] {
        stream.extend_from_slice(&dx.to_le_bytes());
        stream.extend_from_slice(&dy.to_le_bytes());
    }
    // 0x90: Relative 16-bit polygon (3 points)
    stream.push(0x90);
    stream.push(3);
    for [dx, dy] in [[10_i16, 0], [10, 0], [0, 10]] {
        stream.extend_from_slice(&dx.to_le_bytes());
        stream.extend_from_slice(&dy.to_le_bytes());
    }
    // 0x50: Absolute 32-bit polyline (2 points)
    stream.push(0x50);
    stream.push(2);
    for [x, y] in [[0_i32, 0], [25, 0]] {
        stream.extend_from_slice(&x.to_le_bytes());
        stream.extend_from_slice(&y.to_le_bytes());
    }
    // 0xD0: Absolute 32-bit polygon (4 points)
    stream.push(0xD0);
    stream.push(4);
    for [x, y] in [[0_i32, 0], [20, 0], [20, 20], [0, 20]] {
        stream.extend_from_slice(&x.to_le_bytes());
        stream.extend_from_slice(&y.to_le_bytes());
    }
    // 0x12: Binary circle/ellipse (full ellipse)
    stream.push(0x12);
    stream.extend_from_slice(&50_i32.to_le_bytes());
    stream.extend_from_slice(&50_i32.to_le_bytes());
    stream.extend_from_slice(&12_u32.to_le_bytes());
    stream.extend_from_slice(&6_u32.to_le_bytes());
    stream.extend_from_slice(&0_u16.to_le_bytes());
    stream.extend_from_slice(&0_u16.to_le_bytes());
    stream.extend_from_slice(&0_u16.to_le_bytes());
    // 0x0E: Binary text
    stream.push(0x0E);
    stream.extend_from_slice(&5_i32.to_le_bytes());
    stream.extend_from_slice(&5_i32.to_le_bytes());
    let text = b"BIN-TXT";
    stream.extend_from_slice(&u16::try_from(text.len()).expect("len").to_le_bytes());
    stream.extend_from_slice(text);
    // 0x18: Binary contour set with 1 outer + 1 hole
    stream.push(0x18);
    stream.push(2);
    stream.push(4);
    for [x, y] in [[0_i32, 0], [100, 0], [100, 100], [0, 100]] {
        stream.extend_from_slice(&x.to_le_bytes());
        stream.extend_from_slice(&y.to_le_bytes());
    }
    stream.push(4);
    for [x, y] in [[20_i32, 20], [80, 20], [80, 80], [20, 80]] {
        stream.extend_from_slice(&x.to_le_bytes());
        stream.extend_from_slice(&y.to_le_bytes());
    }

    let decoded = decode_design(&stream);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    let sheet_body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|b| b.kind == BodyKind::Sheet)
        .expect("contour sheet body");
    let _ = sheet_body;
    let face = &decoded.ir().geometry.faces[0];
    match &face.loops {
        FaceLoops::Classified { inner, .. } => assert_eq!(inner.len(), 1),
        other => panic!("expected classified outer+inner loops, got {other:?}"),
    }
    assert_eq!(decoded.ir().model.presentation_layers.len(), 1);
    assert_eq!(decoded.ir().model.presentation_layers[0].name, "7");
}

#[test]
fn decodes_w2d_extended_binary_opcodes_and_contour_sheet_with_hole() {
    let mut stream = b"(DWF V00.55)".to_vec();

    // SetUnits ("mm")
    let mut units_payload = Vec::new();
    units_payload.extend_from_slice(&2_u16.to_le_bytes());
    units_payload.extend_from_slice(b"mm");
    push_exbo(&mut stream, 0x0024, &units_payload);

    // SetLayer (3, "Plate")
    let mut layer_payload = Vec::new();
    layer_payload.extend_from_slice(&3_u32.to_le_bytes());
    layer_payload.extend_from_slice(&5_u16.to_le_bytes());
    layer_payload.extend_from_slice(b"Plate");
    push_exbo(&mut stream, 0x0018, &layer_payload);

    // SetColorRGBA
    push_exbo(&mut stream, 0x0013, &[0, 128, 255, 255]);
    // SetOrigin
    let mut origin_payload = Vec::new();
    origin_payload.extend_from_slice(&0_i32.to_le_bytes());
    origin_payload.extend_from_slice(&0_i32.to_le_bytes());
    push_exbo(&mut stream, 0x001A, &origin_payload);
    // SetObjectNode (42)
    push_exbo(&mut stream, 0x0022, &42_u32.to_le_bytes());

    // DrawLine32R
    let mut line_p = Vec::new();
    for v in [0_i32, 0, 50, 0] {
        line_p.extend_from_slice(&v.to_le_bytes());
    }
    push_exbo(&mut stream, 0x0005, &line_p);

    // DrawPolyline32R
    let mut poly_p = Vec::new();
    poly_p.extend_from_slice(&3_u32.to_le_bytes());
    for [x, y] in [[0_i32, 10], [20, 20], [40, 10]] {
        poly_p.extend_from_slice(&x.to_le_bytes());
        poly_p.extend_from_slice(&y.to_le_bytes());
    }
    push_exbo(&mut stream, 0x0006, &poly_p);

    // DrawPolygon32R
    push_exbo(&mut stream, 0x0007, &poly_p);

    // DrawCircle32R
    let mut circ_p = Vec::new();
    circ_p.extend_from_slice(&10_i32.to_le_bytes());
    circ_p.extend_from_slice(&10_i32.to_le_bytes());
    circ_p.extend_from_slice(&5_u32.to_le_bytes());
    push_exbo(&mut stream, 0x0008, &circ_p);

    // DrawEllipse32R
    let mut ell_p = Vec::new();
    ell_p.extend_from_slice(&20_i32.to_le_bytes());
    ell_p.extend_from_slice(&20_i32.to_le_bytes());
    ell_p.extend_from_slice(&10_u32.to_le_bytes());
    ell_p.extend_from_slice(&4_u32.to_le_bytes());
    push_exbo(&mut stream, 0x0009, &ell_p);

    // DrawContourSet32R (outer + 1 hole)
    let mut cs_p = Vec::new();
    cs_p.extend_from_slice(&2_u32.to_le_bytes());
    cs_p.extend_from_slice(&4_u32.to_le_bytes());
    for [x, y] in [[0_i32, 0], [100, 0], [100, 50], [0, 50]] {
        cs_p.extend_from_slice(&x.to_le_bytes());
        cs_p.extend_from_slice(&y.to_le_bytes());
    }
    cs_p.extend_from_slice(&4_u32.to_le_bytes());
    for [x, y] in [[10_i32, 10], [30, 10], [30, 40], [10, 40]] {
        cs_p.extend_from_slice(&x.to_le_bytes());
        cs_p.extend_from_slice(&y.to_le_bytes());
    }
    push_exbo(&mut stream, 0x000A, &cs_p);

    // DrawText
    let mut txt_p = Vec::new();
    txt_p.extend_from_slice(&5_i32.to_le_bytes());
    txt_p.extend_from_slice(&5_i32.to_le_bytes());
    let label = b"EXBO";
    txt_p.extend_from_slice(&u16::try_from(label.len()).expect("len").to_le_bytes());
    txt_p.extend_from_slice(label);
    push_exbo(&mut stream, 0x001D, &txt_p);

    // DrawPolytriangle32R (4 points -> 2 triangles)
    let mut pt_p = Vec::new();
    pt_p.extend_from_slice(&4_u32.to_le_bytes());
    for [x, y] in [[0_i32, 0], [10, 0], [0, 10], [10, 10]] {
        pt_p.extend_from_slice(&x.to_le_bytes());
        pt_p.extend_from_slice(&y.to_le_bytes());
    }
    push_exbo(&mut stream, 0x000B, &pt_p);

    let decoded = decode_design(&stream);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert!(decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .any(|b| b.kind == BodyKind::Sheet));
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert_eq!(decoded.ir().model.tessellations[0].triangle_count(), 2);

    // Unknown extended binary opcode still triggers pending loss honestly.
    let mut unknown = b"(DWF V00.55)".to_vec();
    push_exbo(&mut unknown, 0x7FFF, &[1, 2, 3]);
    let decoded_unk = decode_design(&unknown);
    assert!(decoded_unk
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));

    // Unknown single-byte binary opcode triggers pending loss honestly.
    let decoded_unk_byte = decode_design(b"(DWF V00.55)\xFE");
    assert!(decoded_unk_byte
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));
}

#[test]
fn decodes_w3d_expanded_opcodes_quantized_shell_camera_and_node_binding() {
    let mut hsf = b";; HSF V10.00 \n".to_vec();
    // Camera K (perspective)
    hsf.push(b'K');
    push_vec3(&mut hsf, [10.0, 10.0, 10.0]);
    push_vec3(&mut hsf, [0.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [0.0, 0.0, 1.0]);
    hsf.extend_from_slice(&4.0_f32.to_le_bytes());
    hsf.extend_from_slice(&4.0_f32.to_le_bytes());
    hsf.push(1); // perspective

    // Segment "BoundPart" with User Index 101 and transform
    hsf.push(b'(');
    hsf.push(9);
    hsf.extend_from_slice(b"BoundPart");
    hsf.push(b'U');
    hsf.push(0); // u32 user index
    hsf.extend_from_slice(&101_u32.to_le_bytes());
    hsf.push(b'V');
    hsf.push(1); // visible
    hsf.push(b'%');
    for v in [
        1.0_f32, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0,
    ] {
        hsf.extend_from_slice(&v.to_le_bytes());
    }
    // Quantized Shell S with normals and vertex colors
    hsf.push(b'S');
    hsf.push(0x10 | 0x01 | 0x02 | 0x04); // no refine, quantized, normals, vertex colors
    hsf.push(0x00);
    hsf.extend_from_slice(&4_u32.to_le_bytes());
    hsf.push(1); // compression == 1 (bbox uniform)
    hsf.push(16); // 16-bit
    push_vec3(&mut hsf, [0.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [10.0, 10.0, 0.0]);
    for [qx, qy, qz] in [
        [0_u16, 0, 0],
        [65535, 0, 0],
        [0, 65535, 0],
        [65535, 65535, 0],
    ] {
        hsf.extend_from_slice(&qx.to_le_bytes());
        hsf.extend_from_slice(&qy.to_le_bytes());
        hsf.extend_from_slice(&qz.to_le_bytes());
    }
    hsf.push(1); // face list
    let faces = [8_u8, 4, 0, 1, 2, 3];
    hsf.extend_from_slice(&u32::try_from(faces.len()).expect("len").to_le_bytes());
    hsf.extend_from_slice(&faces);
    for _ in 0..4 {
        push_vec3(&mut hsf, [0.0, 0.0, 2.0]); // unnormalized -> unit +Z
    }
    hsf.push(3); // RGB
    hsf.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 0]);
    hsf.push(b')');

    // Include segment Y referencing BoundPart
    hsf.push(b'Y');
    hsf.push(9);
    hsf.extend_from_slice(b"BoundPart");

    // Wire primitives: Line, Polyline, Circle, Arc, Ellipse
    hsf.push(b'L');
    push_vec3(&mut hsf, [0.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [1.0, 0.0, 0.0]);
    hsf.push(b'P');
    hsf.extend_from_slice(&3_u32.to_le_bytes());
    for p in [[0.0_f32, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 0.0, 0.0]] {
        push_vec3(&mut hsf, p);
    }
    hsf.push(b'C');
    for p in [[1.0_f32, 0.0, 0.0], [0.0, 1.0, 0.0], [-1.0, 0.0, 0.0]] {
        push_vec3(&mut hsf, p);
    }
    hsf.push(b'A');
    for p in [[2.0_f32, 0.0, 0.0], [0.0, 2.0, 0.0], [-2.0, 0.0, 0.0]] {
        push_vec3(&mut hsf, p);
    }
    hsf.push(b'E');
    push_vec3(&mut hsf, [0.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [5.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [0.0, 2.0, 0.0]);

    // Polygon G
    hsf.push(b'G');
    hsf.extend_from_slice(&3_u32.to_le_bytes());
    for p in [[0.0_f32, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 4.0, 0.0]] {
        push_vec3(&mut hsf, p);
    }

    // Marker M
    hsf.push(b'M');
    hsf.extend_from_slice(&2_u32.to_le_bytes());
    push_vec3(&mut hsf, [1.0, 2.0, 3.0]);
    push_vec3(&mut hsf, [4.0, 5.0, 6.0]);

    // Cylinder c (capped solid)
    hsf.push(b'c');
    push_vec3(&mut hsf, [0.0, 0.0, 0.0]);
    push_vec3(&mut hsf, [0.0, 0.0, 10.0]);
    hsf.extend_from_slice(&3.0_f32.to_le_bytes());
    hsf.push(3); // both caps

    // Sphere s
    hsf.push(b's');
    push_vec3(&mut hsf, [5.0, 0.0, 0.0]);
    hsf.extend_from_slice(&2.5_f32.to_le_bytes());

    // Mesh grid m (2x2 -> 2 triangles)
    hsf.push(b'm');
    hsf.extend_from_slice(&2_u32.to_le_bytes());
    hsf.extend_from_slice(&2_u32.to_le_bytes());
    for p in [
        [0.0_f32, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [0.0, 1.0, 1.0],
        [1.0, 1.0, 1.0],
    ] {
        push_vec3(&mut hsf, p);
    }
    hsf.push(b'Z');

    let manifest = br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.eModel" name="com.autodesk.dwf.eModel_01" title="3D">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.eModel_01/descriptor.xml"/>
        <dwf:Resource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01/model.w3d"/>
        <dwf:Resource role="object definition" mime="text/xml" href="com.autodesk.dwf.eModel_01/objectDefinition.xml"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>"#;
    let desc = br#"<eModel:Section version="1.0" name="com.autodesk.dwf.eModel_01" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel">
  <eModel:Units type="inches"/>
</eModel:Section>"#;
    let obj_def = br#"<ObjectDefinition>
  <Properties>
    <Property id="p1" name="Material" value="Steel"/>
  </Properties>
  <Objects>
    <Object id="obj1" label="Housing" properties="p1"/>
  </Objects>
  <Instances>
    <Instance id="inst1" object="obj1" node="101" label="Housing-1"/>
  </Instances>
</ObjectDefinition>"#;

    let bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.eModel_01/descriptor.xml", desc),
        RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", &hsf),
        RawEntry::stored("com.autodesk.dwf.eModel_01/objectDefinition.xml", obj_def),
    ]);

    let decoded = decode_design(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );

    // Camera saved view
    assert_eq!(decoded.ir().model.saved_views.len(), 1);
    let cam = decoded.ir().model.saved_views[0]
        .camera
        .as_ref()
        .expect("camera");
    assert!(matches!(cam.projection, ViewProjection::Perspective { .. }));

    // Quantized shell has ShadedList + Vertex colors + bound directly to obj1
    let q_shell = &decoded.ir().model.tessellations[0];
    assert!(matches!(
        q_shell.mesh(),
        TessellationMesh::ShadedList { .. }
    ));
    assert_eq!(
        q_shell.colors().expect("colors").addressing,
        ColorAddressing::Vertex
    );
    match &q_shell.of {
        Meshed::Definition { definition, .. } => {
            assert_eq!(definition.as_str(), "dwf:model:product#obj-0");
        }
        other => panic!("expected bound product def, got {other:?}"),
    }

    // Bound instance got W3D modelling matrix transform without duplicating occurrences
    let housing_occ = decoded
        .ir()
        .model
        .occurrences
        .iter()
        .find(|o| o.name.as_deref() == Some("Housing-1"))
        .expect("Housing-1 occurrence");
    let tf = housing_occ.transform.expect("bound transform");
    approx_eq(tf.rows()[0][3], 2.0 * MM_PER_INCH, 1e-5);
    approx_eq(tf.rows()[1][3], 3.0 * MM_PER_INCH, 1e-5);
    approx_eq(tf.rows()[2][3], 4.0 * MM_PER_INCH, 1e-5);

    // Analytic Cylinder & Sphere bodies
    assert!(decoded.ir().geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
    )));
    assert!(decoded.ir().geometry.surfaces.iter().any(|s| matches!(
        s.geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(_))
    )));
    assert_eq!(decoded.ir().model.point_clouds.len(), 1);
    assert_eq!(decoded.ir().model.point_clouds[0].positions.len(), 2);

    // Edgebreaker shell keeps pending loss honestly
    let mut eb = b";; HSF V10.00 \n".to_vec();
    eb.push(b'S');
    eb.push(0x40);
    let eb_bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.eModel_01/descriptor.xml", desc),
        RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", &eb),
    ]);
    let decoded_eb = decode_design(&eb_bytes);
    assert!(decoded_eb
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W3dGeometryDecodePending.matches(loss)));
}

#[test]
fn binds_w2d_node_id_to_object_definition() {
    let manifest = br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.ePlot" name="com.autodesk.dwf.ePlot_01">
      <dwf:Toc>
        <dwf:Resource role="2d graphics" mime="application/x-w2d" href="com.autodesk.dwf.ePlot_01/sheet.w2d"/>
        <dwf:Resource role="object definition" mime="text/xml" href="com.autodesk.dwf.ePlot_01/objectDefinition.xml"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>"#;
    let w2d = b"(W2D V06.00)(Node 77)(Line 0,0 10,0)(EndOfDWF)";
    let obj_def = br#"<ObjectDefinition>
  <Objects>
    <Object id="o1" label="Wall"/>
  </Objects>
  <Instances>
    <Instance id="i1" object="o1" node="77" label="Wall-77"/>
  </Instances>
</ObjectDefinition>"#;
    let bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/sheet.w2d", w2d),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/objectDefinition.xml", obj_def),
    ]);
    let decoded = decode_design(&bytes);
    assert!(decoded.report().losses.is_empty());
    let wall_def = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("Wall"))
        .expect("Wall def");
    assert_eq!(wall_def.bodies.len(), 1);
}

#[test]
fn decodes_xps_property_element_brushes_transforms_and_path_geometry() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="fpage" ContentType="application/vnd.ms-package.xps-fixedpage+xml"/></Types>"#;
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/d1/documentSequence.ds"/></Relationships>"#;
    let fpage =
        br##"<FixedPage Width="816" Height="1056" xmlns="http://schemas.microsoft.com/xps/2005/06">
  <Canvas>
    <Canvas.RenderTransform>
      <MatrixTransform Matrix="1,0,0,1,48,48"/>
    </Canvas.RenderTransform>
    <Path StrokeThickness="2">
      <Path.RenderTransform>
        <MatrixTransform Matrix="1,0,0,1,48,48"/>
      </Path.RenderTransform>
      <Path.Fill>
        <SolidColorBrush Color="#FF0000" Opacity="0.5"/>
      </Path.Fill>
      <Path.Stroke>
        <SolidColorBrush Color="#0000FF" Opacity="1.0"/>
      </Path.Stroke>
      <Path.Data>
        <PathGeometry Figures="M 0,0 L 96,0 L 96,96 Z" FillRule="EvenOdd"/>
      </Path.Data>
    </Path>
  </Canvas>
</FixedPage>"##;

    let bytes = archive(&[
        RawEntry::stored("[Content_Types].xml", ct),
        RawEntry::stored("_rels/.rels", rels),
        RawEntry::stored("Documents/1/Pages/1.fpage", fpage),
        RawEntry::stored(
            "dwf/documents/d1/documentSequence.ds",
            b"<DocumentSequence/>",
        ),
    ]);
    let decoded = decode_design(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().design.sketches[0].loops.len(), 1);
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_eq!(
        decoded.ir().model.appearances[0].name.as_deref(),
        Some("#0000ff")
    );

    // Unsupported gradient brush and Clip path keep pending loss honestly.
    let bad_page = br#"<FixedPage Width="100" Height="100">
  <Path Data="M 0,0 L 10,10" Clip="M 0,0 L 5,0 L 5,5 Z">
    <Path.Fill>
      <LinearGradientBrush/>
    </Path.Fill>
  </Path>
</FixedPage>"#;
    let bad_bytes = archive(&[
        RawEntry::stored("[Content_Types].xml", ct),
        RawEntry::stored("_rels/.rels", rels),
        RawEntry::stored("Documents/1/Pages/1.fpage", bad_page),
        RawEntry::stored(
            "dwf/documents/d1/documentSequence.ds",
            b"<DocumentSequence/>",
        ),
    ]);
    let decoded_bad = decode_design(&bad_bytes);
    assert!(decoded_bad
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::XpsGeometryDecodePending.matches(loss)));
}
