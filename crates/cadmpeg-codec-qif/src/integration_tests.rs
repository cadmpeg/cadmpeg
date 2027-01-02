// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for `cadmpeg-codec-qif`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::{CadIr, ContainerKind};

use crate::loss::QifLossCode;
use crate::test_support::{ASSEMBLY_MESH_PMI_QIF_3_0, MINIMAL_QIF_3_0};
use crate::QifCodec;

fn detect_prefix(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let confidence = QifCodec.detect(&ctx, root).expect("detect");
    ctx.finish_session().expect("session");
    confidence
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let mut cursor = Cursor::new(bytes);
    let whole = cadmpeg_core::decode::WholeInput::of_source(root, &mut cursor)
        .expect("whole input")
        .expect("whole input fits");
    let confidence = QifCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    confidence
}

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    QifCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode")
}

fn assert_valid_neutral(ir: &CadIr) {
    let report = cadmpeg_check::validate::validate_neutral(ir).expect("validate_neutral");
    assert!(
        report.findings.is_empty(),
        "unexpected validation findings: {:?}",
        report.findings
    );
}

#[test]
fn detects_qif_documents_across_versions_and_rejects_other_formats() {
    assert_eq!(detect_prefix(MINIMAL_QIF_3_0), Confidence::High);

    let mut with_bom = b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- lead comment -->\n".to_vec();
    with_bom.extend_from_slice(
        b"<qif:QIFDocument xmlns:qif=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\"/>",
    );
    assert_eq!(detect_prefix(&with_bom), Confidence::High);

    assert_eq!(
        detect_prefix(
            b"<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif2\" versionQIF=\"2.1.0\"/>"
        ),
        Confidence::High
    );
    assert_eq!(detect_prefix(b"<QIFDocument/>"), Confidence::Medium);
    assert_eq!(detect_whole(b"<QIFDocument/>"), Confidence::High);
    assert_eq!(detect_whole(b"<QIFDocument><broken"), Confidence::No);

    for non_qif in [
        b"<?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>".as_slice(),
        b"<?xml version=\"1.0\"?><Model_3dxml xmlns=\"http://www.3ds.com/xsd/3DXML\"/>",
        b"<?xml version=\"1.0\"?><EDMDDataSet/>",
        b"<?xml version=\"1.0\"?><uos xmlns=\"http://www.steptools.com/ns/ap242\"/>",
        b"<?xml version=\"1.0\"?><ifcXML/>",
        b"PK\x03\x04\x14\x00\x00\x00",
        b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n",
    ] {
        assert_eq!(detect_prefix(non_qif), Confidence::No);
        assert_eq!(detect_whole(non_qif), Confidence::No);
    }
}

#[test]
fn inspects_versions_and_classifies_known_and_unknown_dialects() {
    let summary = QifCodec
        .inspect(
            &mut Cursor::new(MINIMAL_QIF_3_0),
            &InspectOptions::default(),
        )
        .expect("inspect");
    assert_eq!(summary.container_kind, ContainerKind::Flat);
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:3.0"
    );
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].name, "document.qif");
    assert!(summary.losses.is_empty());

    let qif21 = b"<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif2\" versionQIF=\"2.1.0\"/>";
    let sum21 = QifCodec
        .inspect(&mut Cursor::new(qif21), &InspectOptions::default())
        .expect("inspect 2.1");
    assert_eq!(
        sum21
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:2.1"
    );

    let qif20 = b"<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif2\" versionQIF=\"2.0.0\"/>";
    let sum20 = QifCodec
        .inspect(&mut Cursor::new(qif20), &InspectOptions::default())
        .expect("inspect 2.0");
    assert_eq!(
        sum20
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:2.0"
    );

    let future = b"<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"4.0.0\"/>";
    let sum_unknown = QifCodec
        .inspect(&mut Cursor::new(future), &InspectOptions::default())
        .expect("inspect unknown");
    assert_eq!(
        sum_unknown
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:unknown"
    );
    assert!(sum_unknown
        .losses
        .iter()
        .any(|note| QifLossCode::DialectUnverified.matches(note)));
}

#[test]
fn decodes_assembly_units_mesh_point_cloud_and_pmi_inventory_into_valid_cadir() {
    let output = decode_bytes(ASSEMBLY_MESH_PMI_QIF_3_0);
    let ir = output.ir();
    assert_valid_neutral(ir);

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:3.0"
    );
    assert_eq!(
        source.attributes.get("qif.application").map(String::as_str),
        Some("MbdAuthor")
    );
    assert_eq!(
        source.attributes.get("qif.linear_unit").map(String::as_str),
        Some("inch")
    );
    assert_eq!(
        source
            .attributes
            .get("qif.datum_labels")
            .map(String::as_str),
        Some("A,B")
    );
    assert_eq!(
        source
            .attributes
            .get("qif.characteristic_item_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("qif.measured_characteristic_count")
            .map(String::as_str),
        Some("1")
    );

    // Product definitions: 1 root Assembly + 2 Parts.
    assert_eq!(ir.model.product_definitions.len(), 3);
    let root_asm = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root definition");
    assert_eq!(root_asm.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root_asm.source_name.as_deref(), Some("TopAssembly"));
    assert_eq!(root_asm.occurrences.len(), 2);
    assert_eq!(
        root_asm.units.as_ref().map(|u| u.length),
        Some(UnitSymbol::In)
    );
    assert_eq!(
        root_asm.units.as_ref().and_then(|u| u.angle),
        Some(UnitSymbol::Deg)
    );

    // Occurrence transforms scaled from inches (2, 3, 4) to millimeters (50.8, 76.2, 101.6).
    let block_occ = ir
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("BlockInstance"))
        .expect("BlockInstance");
    let rows = block_occ.transform.expect("block transform").affine_rows();
    assert!((rows[0][3] - 50.8).abs() < 1e-9);
    assert!((rows[1][3] - 76.2).abs() < 1e-9);
    assert!((rows[2][3] - 101.6).abs() < 1e-9);

    let pin_occ = ir
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("PinInstance"))
        .expect("PinInstance");
    assert_eq!(pin_occ.visible, Some(false));

    // Mesh lowered from FaceMesh + SurfaceMesh and owned by BlockPart, scaled to mm.
    assert_eq!(ir.model.tessellations.len(), 1);
    let tess = &ir.model.tessellations[0];
    let block_part = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.source_name.as_deref() == Some("BlockPart"))
        .expect("BlockPart");
    assert!(matches!(
        &tess.of,
        Meshed::Definition { definition, .. } if definition == &block_part.id
    ));
    let verts = tess.vertices();
    assert_eq!(verts.len(), 3);
    assert!((verts[1].get().x - 25.4).abs() < 1e-9);
    assert!((verts[2].get().y - 25.4).abs() < 1e-9);

    // Point cloud lowered and owned by BlockPart, scaled to mm.
    assert_eq!(ir.model.point_clouds.len(), 1);
    let cloud = &ir.model.point_clouds[0];
    assert_eq!(cloud.definition, block_part.id);
    assert_eq!(cloud.positions.len(), 2);
    assert!((cloud.positions[0].get().z - 25.4).abs() < 1e-9);
    assert!((cloud.positions[1].get().x - 25.4).abs() < 1e-9);
    assert_eq!(cloud.normals.len(), 2);

    // Explicit pending losses for exact B-rep, PMI/GD&T, and Metrology Plan/Results.
    let losses = &output.report().losses;
    assert!(losses
        .iter()
        .any(|note| QifLossCode::BrepDecodePending.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::PmiDecodePending.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::MetrologyDecodePending.matches_kind(&note.code)));
}

#[test]
fn reports_unit_assumption_binary_mesh_external_ref_cycle_and_invalid_mesh_losses() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0">
  <Product>
    <PartSet n="1">
      <Part id="1">
        <Name>ExtPart</Name>
        <DefinitionExternal id="2">
          <ExternalFileReference><URI>other.qif</URI></ExternalFileReference>
        </DefinitionExternal>
      </Part>
    </PartSet>
    <AssemblySet n="2">
      <Assembly id="10">
        <Name>AsmA</Name>
        <DefinitionInternal id="11"><ComponentIds n="2"><Id>20</Id><Id>22</Id></ComponentIds></DefinitionInternal>
      </Assembly>
      <Assembly id="12">
        <Name>AsmB</Name>
        <DefinitionInternal id="13"><ComponentIds n="1"><Id>21</Id></ComponentIds></DefinitionInternal>
      </Assembly>
    </AssemblySet>
    <ComponentSet n="3">
      <Component id="20">
        <Assembly><Id>12</Id></Assembly>
        <Transform><Id>999</Id></Transform>
      </Component>
      <Component id="21">
        <Assembly><Id>10</Id></Assembly>
      </Component>
      <Component id="22">
        <Part><Id>1</Id></Part>
      </Component>
    </ComponentSet>
    <GeometrySet>
      <SurfaceSet n="2">
        <SurfaceMesh id="30">
          <Vertices>0 0 0 1 0 0 0 1 0</Vertices>
          <Triangles>0 1 99</Triangles>
        </SurfaceMesh>
        <SurfaceMesh id="31">
          <VerticesBinary>AAAA</VerticesBinary>
          <TrianglesBinary>AAAA</TrianglesBinary>
        </SurfaceMesh>
      </SurfaceSet>
    </GeometrySet>
  </Product>
</QIFDocument>"#;

    let output = decode_bytes(xml);
    let ir = output.ir();
    assert_valid_neutral(ir);

    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|def| matches!(def.storage, Storage::External(_))));
    let losses = &output.report().losses;
    assert!(losses
        .iter()
        .any(|note| QifLossCode::UnitsAssumed.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::ExternalReferenceUnresolved.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::ProductCycleBroken.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::TransformInvalid.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::MeshInvalid.matches_kind(&note.code)));
    assert!(losses
        .iter()
        .any(|note| QifLossCode::BinaryMeshPending.matches_kind(&note.code)));
}

#[test]
fn handles_unrecognized_units_container_depth_malformed_and_wrong_format() {
    let bad_unit = br#"<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0">
      <FileUnits><PrimaryUnits><LinearUnit><UnitName>cubit</UnitName></LinearUnit></PrimaryUnits></FileUnits>
    </QIFDocument>"#;
    let out_unit = decode_bytes(bad_unit);
    assert!(out_unit
        .report()
        .losses
        .iter()
        .any(|note| QifLossCode::UnitsUnrecognized.matches_kind(&note.code)));

    let container_only = QifCodec
        .decode(
            &mut Cursor::new(ASSEMBLY_MESH_PMI_QIF_3_0),
            &DecodeOptions {
                demand: DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("container decode");
    assert_eq!(
        container_only
            .ir()
            .source
            .as_ref()
            .expect("source")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "qif:3.0"
    );
    assert!(container_only.ir().model.product_definitions.is_empty());
    assert!(container_only.ir().model.tessellations.is_empty());

    let malformed = b"<QIFDocument xmlns=\"http://qifstandards.org/xsd/qif3\" versionQIF=\"3.0.0\"><Header><unclosed>";
    let out_malformed = decode_bytes(malformed);
    assert!(out_malformed
        .report()
        .losses
        .iter()
        .any(|note| QifLossCode::DocumentUnreadable.matches_kind(&note.code)));

    let wrong = QifCodec.decode(
        &mut Cursor::new(b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>"),
        &DecodeOptions::default(),
    );
    assert!(matches!(
        wrong,
        Err(DecodeFailure::Codec(CodecError::WrongFormat(_)))
    ));
}

#[test]
fn decode_is_deterministic_and_roundtrips_through_cadir_json() {
    let first = decode_bytes(ASSEMBLY_MESH_PMI_QIF_3_0);
    let second = decode_bytes(ASSEMBLY_MESH_PMI_QIF_3_0);
    let first_json = json::to_string(first.ir()).expect("serialize first");
    let second_json = json::to_string(second.ir()).expect("serialize second");
    assert_eq!(first_json, second_json);

    let reparsed: CadIr = json::from_slice(first_json.as_bytes()).expect("deserialize CadIr");
    assert_valid_neutral(&reparsed);
    assert_eq!(&reparsed, first.ir());
}

#[test]
fn a_colour_that_does_not_read_is_reported() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0">
  <Product>
    <PartSet n="1">
      <Part id="1"><Name>Tinted</Name><Color>255 0</Color></Part>
    </PartSet>
  </Product>
</QIFDocument>"#;
    let decoded = decode_bytes(xml);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| QifLossCode::AppearanceUnreadable.matches(loss)));
}

#[test]
fn truncations_and_session_limits_behave_safely() {
    use cadmpeg_core::decode::LimitScope;

    let full = ASSEMBLY_MESH_PMI_QIF_3_0;
    for cut in [
        0_usize,
        1,
        8,
        32,
        full.len() / 2,
        full.len().saturating_sub(1),
    ] {
        let slice = full.get(..cut).unwrap_or(full);
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = QifCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
        // discarded-value: truncated inputs may legitimately return WrongFormat or Ok
        let _ = QifCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
    }

    let mut strict = DecodeOptions::default();
    strict.policy.limits.max_input_bytes = 0;
    let err = QifCodec
        .decode(&mut Cursor::new(full), &strict)
        .expect_err("max_input_bytes=0 must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit)) if limit.scope == LimitScope::Session
    ));
}
