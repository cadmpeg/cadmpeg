// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic Wave 1 tests covering W2D Whip! ASCII/ZLIB lowering,
//! `DWFx` XPS `FixedPage` lowering, `objectDefinition.xml`/`content.xml` and
//! thumbnail embedding, uncompressed HSF W3D lowering, and honest pending-loss
//! fallbacks.

use std::io::Cursor;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, EntityForm, PlanarCurve};
use cadmpeg_ir::tessellation::TessellationMesh;
use cadmpeg_test_support::zip_fixture::{archive, deflate_stored_block, RawEntry};

use crate::loss::DwfLossCode;
use crate::planar::{MM_PER_INCH, XPS_PX_TO_MM};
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

fn adler32(bytes: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

fn zlib_stored(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    out.extend_from_slice(&deflate_stored_block(payload));
    out.extend_from_slice(&adler32(payload).to_be_bytes());
    out
}

fn approx_eq(actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "expected {expected}, got {actual} (tol {tol})"
    );
}

#[test]
fn decodes_legacy_ascii_w2d_primitives_layers_colors_and_text() {
    let stream = b"(DWF V00.55)\
        (Title 'Wave1 Sheet')\
        (Units 'millimeters' ((1 0 0 0)(0 1 0 0)(0 0 1 0)(0 0 0 1)))\
        (Layer 1 \"Outline\")\
        (Color 255,0,0)\
        (LineWeight 0.5)\
        (Line 0,0 100,0)\
        (Polyline 3 0,10 50,20 100,10)\
        (Polygon 4 0,0 20,0 20,10 0,10)\
        (Circle 50,50 15)\
        (Circle 50,50 10,0,16384)\
        (Ellipse 80,40 12,6)\
        (Ellipse 80,40 12,6,0,1.5707963267948966,0.5)\
        (Text 10,20 \"Hello DWF\")\
        (EndOfDWF)";

    let decoded = decode_design(stream);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert_eq!(decoded.ir().model.presentation_layers.len(), 1);
    assert_eq!(decoded.ir().model.presentation_layers[0].name, "Outline");
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_eq!(
        decoded.ir().model.appearances[0].name.as_deref(),
        Some("#ff0000")
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().design.sketches.len(), 1);
    assert_eq!(decoded.ir().design.sketches[0].loops.len(), 1);

    let text_count = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .filter(|e| matches!(&e.definition, EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Text(_))))
        .count();
    assert_eq!(text_count, 1);

    let has_circle = decoded.ir().design.sketch_entities.iter().any(|e| {
        matches!(
            &e.definition,
            EntityDefinition::Free(PlanarCurve::Circle { .. })
        )
    });
    let has_arc = decoded.ir().design.sketch_entities.iter().any(|e| {
        matches!(
            &e.definition,
            EntityDefinition::Free(PlanarCurve::Arc { .. })
        )
    });
    let has_ellipse = decoded.ir().design.sketch_entities.iter().any(|e| {
        matches!(
            &e.definition,
            EntityDefinition::Free(PlanarCurve::Ellipse { .. })
        )
    });
    assert!(has_circle);
    assert!(has_arc);
    assert!(has_ellipse);
}

#[test]
fn decodes_w2d_zlib_payload_and_unit_matrix_scaling() {
    let inner = b"(Units 'inches' ((1 0 0 0)(0 1 0 0)(0 0 1 0)(1 2 0 1)))(Line 0,0 2,0)(EndOfDWF)";
    let compressed = zlib_stored(inner);
    let mut stream = b"(DWF V00.55)".to_vec();
    stream.extend_from_slice(format!("(ZLIB {} ", compressed.len()).as_bytes());
    stream.extend_from_slice(&compressed);
    stream.push(b')');

    let decoded = decode_design(&stream);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("dwf.legacy_has_zlib")
            .map(String::as_str),
        Some("true")
    );

    let line = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|e| match &e.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => Some((start, end)),
            _ => None,
        })
        .expect("line present");
    approx_eq(line.0.get().u, 1.0 * MM_PER_INCH, 1e-6);
    approx_eq(line.0.get().v, 2.0 * MM_PER_INCH, 1e-6);
    approx_eq(line.1.get().u, 3.0 * MM_PER_INCH, 1e-6);
    approx_eq(line.1.get().v, 2.0 * MM_PER_INCH, 1e-6);
}

#[test]
fn w2d_keeps_pending_loss_for_binary_unknown_and_corrupt_zlib() {
    let extended_binary = b"(DWF V00.55){binary-payload}";
    let decoded_bin = decode_design(extended_binary);
    assert!(decoded_bin
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));

    let unknown_op = b"(DWF V00.55)(Gouraud 1 0,0 1,0 0,1)(EndOfDWF)";
    let decoded_unk = decode_design(unknown_op);
    assert!(decoded_unk
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));

    let bad_zlib = b"(DWF V00.55)(ZLIB 4 \x78\x9c\xff\xff)";
    let decoded_bad = decode_design(bad_zlib);
    assert!(decoded_bad
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W2dGeometryDecodePending.matches(loss)));
}

#[test]
fn decodes_dwf_v6_eplot_with_object_data_and_thumbnails_cleanly() {
    let manifest = br#"<?xml version="1.0" encoding="utf-8"?>
<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Properties>
    <dwf:Property name="title" value="EPlot Complete"/>
  </dwf:Properties>
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.ePlot" name="com.autodesk.dwf.ePlot_01" title="Plan">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.ePlot_01/descriptor.xml"/>
        <dwf:Resource role="2d graphics" mime="application/x-w2d" href="com.autodesk.dwf.ePlot_01/sheet.w2d"/>
        <dwf:Resource role="object definition" mime="text/xml" href="com.autodesk.dwf.ePlot_01/objectDefinition.xml"/>
        <dwf:Resource role="content definition" mime="text/xml" href="com.autodesk.dwf.ePlot_01/content.xml"/>
        <dwf:Resource role="thumbnail" mime="image/png" href="com.autodesk.dwf.ePlot_01/thumbnail.png"/>
        <dwf:Resource role="thumbnail" mime="image/jpeg" href="com.autodesk.dwf.ePlot_01/preview.jpg"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>"#;

    let descriptor = br#"<?xml version="1.0" encoding="utf-8"?>
<ePlot:Section version="1.2" name="com.autodesk.dwf.ePlot_01" title="Plan" xmlns:ePlot="http://schemas.autodesk.com/dwf/ePlot">
  <ePlot:Paper units="inches" width="11.0" height="8.5"/>
  <ePlot:Resources>
    <ePlot:GraphicResource role="2d graphics" mime="application/x-w2d" href="com.autodesk.dwf.ePlot_01/sheet.w2d"/>
  </ePlot:Resources>
</ePlot:Section>"#;

    let w2d = b"(W2D V06.00)(Layer 0 \"Geometry\")(Color 0,0,255)(Line 0,0 4,0)(EndOfDWF)";

    let obj_def = br#"<?xml version="1.0" encoding="utf-8"?>
<ObjectDefinition>
  <Properties>
    <Property id="p1" name="Material" value="Aluminum" category="Physical"/>
  </Properties>
  <Objects>
    <Object id="asm1" label="BracketAssembly" children="part1"/>
    <Object id="part1" label="Plate" properties="p1"/>
  </Objects>
  <Instances>
    <Instance id="inst1" object="part1" node="node-1" label="Plate Instance"/>
  </Instances>
</ObjectDefinition>"#;

    let content_xml = br#"<?xml version="1.0" encoding="utf-8"?>
<Content>
  <PropertySets>
    <PropertySet id="ps1" name="Design">
      <Property name="Finish" value="Anodized"/>
    </PropertySet>
  </PropertySets>
  <Objects>
    <Object id="part2" name="Bushing" properties="ps1"/>
  </Objects>
</Content>"#;

    let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01";
    let jpg = b"\xff\xd8\xff\xe0\x00\x10JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00\xff\xd9";

    let bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/descriptor.xml", descriptor),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/sheet.w2d", w2d),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/objectDefinition.xml", obj_def),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/content.xml", content_xml),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/thumbnail.png", png),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/preview.jpg", jpg),
    ]);

    let decoded = decode_design(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );

    // Line falls back to `<ePlot:Paper units="inches"/>`.
    let line = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|e| match &e.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => Some((start, end)),
            _ => None,
        })
        .expect("line present");
    approx_eq(line.1.get().u - line.0.get().u, 4.0 * MM_PER_INCH, 1e-6);

    assert_eq!(decoded.ir().model.assets.len(), 2);
    assert!(decoded.ir().model.product_definitions.len() >= 4);
    assert!(decoded.ir().model.occurrences.len() >= 3);
    assert!(decoded
        .ir()
        .model
        .attributes
        .iter()
        .any(|a| a.name == "Physical.Material"));
    assert!(decoded
        .ir()
        .model
        .attributes
        .iter()
        .any(|a| a.name == "Finish"));
    assert!(decoded
        .ir()
        .model
        .attributes
        .iter()
        .any(|a| a.name == "dwf.node"));
}

#[test]
fn decodes_dwfx_xps_fixed_page_paths_glyphs_and_transforms_cleanly() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="fdseq" ContentType="application/vnd.ms-package.xps-fixeddocumentsequence+xml"/>
  <Default Extension="fdoc" ContentType="application/vnd.ms-package.xps-fixeddocument+xml"/>
  <Default Extension="fpage" ContentType="application/vnd.ms-package.xps-fixedpage+xml"/>
</Types>"#;

    let rels = br#"<?xml version="1.0" encoding="utf-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="r1" Type="http://schemas.microsoft.com/xps/2005/06/fixedrepresentation" Target="/FixedDocumentSequence.fdseq"/>
  <Relationship Id="r2" Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/d1/documentSequence.ds"/>
</Relationships>"#;

    let fdseq = br#"<FixedDocumentSequence><DocumentReference Source="/Documents/1/FixedDocument.fdoc"/></FixedDocumentSequence>"#;
    let fdoc = br#"<FixedDocument><PageContent Source="Pages/1.fpage"/></FixedDocument>"#;
    let fpage = br##"<FixedPage Width="816" Height="1056" xmlns="http://schemas.microsoft.com/xps/2005/06">
  <Canvas RenderTransform="1,0,0,1,96,96">
    <Path Data="F1 M 0,0 L 96,0 H 192 V 96 C 192,144 144,192 96,192 Q 48,192 0,144 A 48,48 0 0 1 0,48 Z" Stroke="#FF0000" StrokeThickness="2"/>
    <Path Data="F0 m 0,0 l 48,0 h 48 v 48 c 0,24 -24,48 -48,48 q -24,0 -48,-24 a 24,24 0 0 0 0,-48 z" Fill="Blue"/>
    <Glyphs UnicodeString="SHEET-1" OriginX="10" OriginY="20" FontRenderingEmSize="12" Fill="#008000"/>
  </Canvas>
</FixedPage>"##;

    let bytes = archive(&[
        RawEntry::stored("[Content_Types].xml", ct),
        RawEntry::stored("_rels/.rels", rels),
        RawEntry::stored("FixedDocumentSequence.fdseq", fdseq),
        RawEntry::stored("Documents/1/FixedDocument.fdoc", fdoc),
        RawEntry::stored("Documents/1/Pages/1.fpage", fpage),
        RawEntry::stored(
            "dwf/documents/d1/documentSequence.ds",
            b"<DocumentSequence/>",
        ),
    ]);

    let decoded = decode_design(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "expected 0 losses, got {:?}",
        decoded.report().losses
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().design.sketches.len(), 1);
    assert_eq!(decoded.ir().design.sketches[0].loops.len(), 2);

    // First path starts at (96 px, 96 px) on a 1056 px tall page -> (25.4 mm, 960 * 25.4 / 96 mm).
    let first_line = decoded
        .ir()
        .design
        .sketch_entities
        .iter()
        .find_map(|e| match &e.definition {
            EntityDefinition::Free(PlanarCurve::Line { start, end }) => Some((start, end)),
            _ => None,
        })
        .expect("first line");
    approx_eq(first_line.0.get().u, 96.0 * XPS_PX_TO_MM, 1e-6);
    approx_eq(first_line.0.get().v, (1056.0 - 96.0) * XPS_PX_TO_MM, 1e-6);
    approx_eq(first_line.1.get().u, 192.0 * XPS_PX_TO_MM, 1e-6);
    approx_eq(first_line.1.get().v, (1056.0 - 96.0) * XPS_PX_TO_MM, 1e-6);

    let has_text = decoded.ir().design.sketch_entities.iter().any(|e| {
        matches!(
            &e.definition,
            EntityDefinition::Defined { form, .. } if matches!(form.as_ref(), EntityForm::Text(_))
        )
    });
    assert!(has_text);
    assert_eq!(decoded.ir().model.appearances.len(), 2);
}

#[test]
fn xps_keeps_pending_loss_for_unsupported_brushes_and_opacity_mask() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="fpage" ContentType="application/vnd.ms-package.xps-fixedpage+xml"/></Types>"#;
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="http://schemas.autodesk.com/dwfx/2007/relationships/documentsequence" Target="/dwf/documents/d1/documentSequence.ds"/></Relationships>"#;
    let fpage = br#"<FixedPage Width="100" Height="100"><Path Data="M 0,0 L 10,10" OpacityMask="x"/><ImageBrush/></FixedPage>"#;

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
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::XpsGeometryDecodePending.matches(loss)));
}

#[test]
fn decodes_uncompressed_w3d_hsf_shell_and_keeps_quantized_pending() {
    let mut hsf = b";; HSF V10.00 \n".to_vec();
    hsf.push(b'I');
    hsf.extend_from_slice(&0_u32.to_le_bytes());
    hsf.push(b'(');
    let seg_name = b"Bracket";
    hsf.push(u8::try_from(seg_name.len()).expect("len"));
    hsf.extend_from_slice(seg_name);
    hsf.push(b'%');
    let mat: [f32; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 3.0];
    for v in mat {
        hsf.extend_from_slice(&v.to_le_bytes());
    }
    hsf.push(b'~');
    hsf.push(0x01); // face color mask
    hsf.extend_from_slice(&[255, 128, 0]);
    hsf.push(b'S');
    hsf.push(0x10); // no refinement index, raw points, no attrs
    hsf.push(0x00); // sub-op
    hsf.extend_from_slice(&4_u32.to_le_bytes());
    for [x, y, z] in [
        [0.0_f32, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ] {
        hsf.extend_from_slice(&x.to_le_bytes());
        hsf.extend_from_slice(&y.to_le_bytes());
        hsf.extend_from_slice(&z.to_le_bytes());
    }
    hsf.push(1); // face_encoding = face list
    let face_list: [u8; 6] = [8, 4, 0, 1, 2, 3];
    hsf.extend_from_slice(&u32::try_from(face_list.len()).expect("len").to_le_bytes());
    hsf.extend_from_slice(&face_list);
    hsf.push(b')');
    hsf.push(b'Z');

    let manifest = br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.eModel" name="com.autodesk.dwf.eModel_01" title="3D">
      <dwf:Toc>
        <dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.eModel_01/descriptor.xml"/>
        <dwf:Resource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01/model.w3d"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>"#;
    let desc = br#"<eModel:Section version="1.0" name="com.autodesk.dwf.eModel_01" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel">
  <eModel:Units type="inches"/>
  <eModel:Resources>
    <eModel:GraphicResource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01/model.w3d"/>
  </eModel:Resources>
</eModel:Section>"#;

    let bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.eModel_01/descriptor.xml", desc),
        RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", &hsf),
    ]);

    let decoded = decode_design(&bytes);
    assert!(
        decoded.report().losses.is_empty(),
        "unexpected losses: {:?}",
        decoded.report().losses
    );
    assert!(decoded.report().geometry_transferred());
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    match decoded.ir().model.tessellations[0].mesh() {
        TessellationMesh::List {
            vertices,
            triangles,
        } => {
            assert_eq!(vertices.len(), 4);
            assert_eq!(triangles.len(), 2);
            approx_eq(vertices[1].get().x, MM_PER_INCH, 1e-6);
        }
        other => panic!("expected triangle list, got {other:?}"),
    }
    assert_eq!(decoded.ir().model.appearances.len(), 1);
    assert_eq!(
        decoded.ir().model.appearances[0].name.as_deref(),
        Some("#ff8000")
    );
    assert_eq!(decoded.ir().model.occurrences.len(), 1);
    let tf = decoded.ir().model.occurrences[0]
        .transform
        .expect("occurrence transform");
    approx_eq(tf.rows()[0][3], 1.0 * MM_PER_INCH, 1e-6);
    approx_eq(tf.rows()[1][3], 2.0 * MM_PER_INCH, 1e-6);
    approx_eq(tf.rows()[2][3], 3.0 * MM_PER_INCH, 1e-6);

    // Quantized HSF shell stays honest with pending loss.
    let mut quantized = b";; HSF V10.00 \n".to_vec();
    quantized.push(b'S');
    quantized.push(0x11); // quantized points flag
    let q_bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.eModel_01/descriptor.xml", desc),
        RawEntry::stored("com.autodesk.dwf.eModel_01/model.w3d", &quantized),
    ]);
    let decoded_q = decode_design(&q_bytes);
    assert!(decoded_q
        .report()
        .losses
        .iter()
        .any(|loss| DwfLossCode::W3dGeometryDecodePending.matches(loss)));
}

#[test]
fn reports_pending_losses_for_corrupt_thumbnails_and_unknown_object_xml() {
    let manifest = br#"<dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest">
  <dwf:Sections>
    <dwf:Section type="com.autodesk.dwf.ePlot" name="com.autodesk.dwf.ePlot_01">
      <dwf:Toc>
        <dwf:Resource role="thumbnail" mime="image/bmp" href="com.autodesk.dwf.ePlot_01/thumbnail.bmp"/>
        <dwf:Resource role="object definition" mime="text/xml" href="com.autodesk.dwf.ePlot_01/objectDefinition.xml"/>
      </dwf:Toc>
    </dwf:Section>
  </dwf:Sections>
</dwf:Manifest>"#;

    let bytes = archive(&[
        RawEntry::stored("manifest.xml", manifest),
        RawEntry::stored("com.autodesk.dwf.ePlot_01/thumbnail.bmp", b"BM\x00\x00"),
        RawEntry::stored(
            "com.autodesk.dwf.ePlot_01/objectDefinition.xml",
            b"<CustomObjects/>",
        ),
    ]);

    let decoded = decode_design(&bytes);
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::ThumbnailDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| DwfLossCode::ObjectDataDecodePending.matches(loss)));
    assert!(decoded.ir().model.assets.is_empty());
}
