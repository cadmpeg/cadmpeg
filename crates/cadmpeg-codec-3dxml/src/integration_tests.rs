// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for [`ThreeDxmlCodec`].

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::container::ContainerRole;
use cadmpeg_core::decode::{
    DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions, WholeInput,
};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions};
use cadmpeg_ir::products::{ProductDefinitionKind, Storage};
use cadmpeg_ir::ContainerKind;
use cadmpeg_test_support::detection::confidence;
use cadmpeg_test_support::zip_fixture::{archive, stored_archive, RawEntry};

use crate::loss::ThreeDxmlLossCode;
use crate::test_support::{
    authored_3dxml_archive, corrupt_central_directory_archive, standard_archive,
    AUTHORED_MODEL_XML, CYCLIC_AND_MALFORMED_XML, MINIMAL_IMAGE_XML, MINIMAL_MANIFEST,
    MINIMAL_MATERIAL_XML, MINIMAL_MODEL_XML, MINIMAL_REP_XML,
};
use crate::ThreeDxmlCodec;

fn decode_with_depth(bytes: &[u8], depth: DecodeDepth) -> cadmpeg_ir::codec::DecodeResult {
    let options = DecodeOptions {
        demand: depth.into(),
        ..DecodeOptions::default()
    };
    ThreeDxmlCodec
        .decode(&mut Cursor::new(bytes), &options)
        .expect("decode succeeds")
}

fn detect_whole(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let whole = WholeInput::of_source(root, &mut Cursor::new(bytes))
        .expect("length")
        .expect("whole input");
    let result = ThreeDxmlCodec
        .detect_whole(&ctx, whole)
        .expect("detect_whole");
    ctx.finish_session().expect("session");
    result
}

fn assert_valid_product_graph(ir: &cadmpeg_ir::CadIr) {
    let defs = &ir.model.product_definitions;
    let occs = &ir.model.occurrences;
    if defs.is_empty() && occs.is_empty() {
        return;
    }
    let roots: Vec<_> = defs.iter().filter(|def| def.is_root()).collect();
    assert_eq!(roots.len(), 1, "exactly one root ProductDefinition");
    let root_id = &roots[0].id;

    let def_ids: BTreeSet<&str> = defs.iter().map(|def| def.id.as_str()).collect();
    assert_eq!(def_ids.len(), defs.len(), "unique ProductDefinition ids");

    let occ_ids: BTreeSet<&str> = occs.iter().map(|occ| occ.id.as_str()).collect();
    assert_eq!(occ_ids.len(), occs.len(), "unique Occurrence ids");

    let mut owned = BTreeSet::new();
    for def in defs {
        for occ_id in &def.occurrences {
            assert!(occ_ids.contains(occ_id.as_str()), "known occurrence id");
            assert!(owned.insert(occ_id.as_str()), "single owner per occurrence");
        }
    }
    for occ in occs {
        assert!(def_ids.contains(occ.prototype.as_str()), "known prototype");
        assert_ne!(&occ.prototype, root_id, "no occurrence places root");
        assert!(owned.contains(occ.id.as_str()), "every occurrence is owned");
    }
}

#[test]
fn detects_archive_confidence_tiers() {
    let signed = standard_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &signed), Confidence::High);
    assert_eq!(detect_whole(&signed), Confidence::High);

    // Manifest.xml as second member yields Medium on prefix, High on whole input.
    let second_member = stored_archive(&[
        ("Assembly.3dxml", MINIMAL_MODEL_XML),
        ("Manifest.xml", MINIMAL_MANIFEST),
    ]);
    assert_eq!(
        confidence(&ThreeDxmlCodec, &second_member),
        Confidence::Medium
    );
    assert_eq!(detect_whole(&second_member), Confidence::High);

    // Manifest.xml with unrecognized body yields Medium on prefix, No on whole input.
    let unsigned_manifest = stored_archive(&[("Manifest.xml", b"<Other/>")]);
    assert_eq!(
        confidence(&ThreeDxmlCodec, &unsigned_manifest),
        Confidence::Medium
    );
    assert_eq!(detect_whole(&unsigned_manifest), Confidence::No);

    // Markerless ZIP yields Low on prefix, No on whole input.
    let generic_zip = stored_archive(&[("readme.txt", b"hello")]);
    assert_eq!(confidence(&ThreeDxmlCodec, &generic_zip), Confidence::Low);
    assert_eq!(detect_whole(&generic_zip), Confidence::No);

    // Unrelated non-ZIP bytes yield No.
    assert_eq!(confidence(&ThreeDxmlCodec, b"not a 3dxml"), Confidence::No);
    assert_eq!(detect_whole(b"not a 3dxml"), Confidence::No);
}

#[test]
fn detects_authored_archives() {
    let authored = authored_3dxml_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &authored), Confidence::High);
    assert_eq!(detect_whole(&authored), Confidence::High);
}

#[test]
fn detects_standalone_xml_confidence_tiers() {
    assert_eq!(
        confidence(&ThreeDxmlCodec, MINIMAL_MODEL_XML),
        Confidence::High
    );
    assert_eq!(detect_whole(MINIMAL_MODEL_XML), Confidence::High);

    // UTF-8 BOM + comment prologue before Model_3dxml.
    let mut with_bom = b"\xef\xbb\xbf<?xml version=\"1.0\"?>\n<!-- note -->\n".to_vec();
    with_bom.extend_from_slice(
        br#"<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><Header/></Model_3dxml>"#,
    );
    assert_eq!(confidence(&ThreeDxmlCodec, &with_bom), Confidence::High);

    // Model_3dxml without namespace attribute yields Medium on prefix, High on whole valid XML.
    let no_ns = b"<Model_3dxml><Header><SchemaVersion>4.2</SchemaVersion></Header></Model_3dxml>";
    assert_eq!(confidence(&ThreeDxmlCodec, no_ns), Confidence::Medium);
    assert_eq!(detect_whole(no_ns), Confidence::High);

    // Unrelated XML yields No.
    assert_eq!(
        confidence(&ThreeDxmlCodec, b"<?xml version=\"1.0\"?><Document/>"),
        Confidence::No
    );
}

#[test]
fn package_member_hooks_recognize_3dxml_and_avoid_rival_zips() {
    assert!(ThreeDxmlCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(ThreeDxmlCodec.is_package(&["manifest.xml"]));
    assert!(!ThreeDxmlCodec.is_package(&["nested/Manifest.xml"]));

    // Disambiguation against DWF, DWFx, PVZ, SCDOC, F3D, FCStd, and generic ZIPs.
    assert!(
        !ThreeDxmlCodec.is_package(&["manifest.xml", "com.autodesk.dwf.ePlot_01/descriptor.xml",])
    );
    assert!(!ThreeDxmlCodec.is_package(&["manifest.xml", "section1/descriptor.xml"]));
    assert!(!ThreeDxmlCodec.is_package(&[
        "[Content_Types].xml",
        "_rels/.rels",
        "dwf/documents/1/manifest.xml",
    ]));
    assert!(!ThreeDxmlCodec.is_package(&["model.pvs", "model.ol"]));
    assert!(!ThreeDxmlCodec.is_package(&["SpaceClaim/document.xml"]));
    assert!(!ThreeDxmlCodec.is_package(&["FusionAssetName[Active]/Breps.BlobParts/body.smbh"]));
    assert!(!ThreeDxmlCodec.is_package(&["Document.xml", "GuiDocument.xml"]));
    assert!(!ThreeDxmlCodec.is_package(&["readme.txt"]));

    assert!(ThreeDxmlCodec.is_package_member("Manifest.xml", Some(MINIMAL_MANIFEST)));
    assert!(ThreeDxmlCodec.is_package_member("Part.3dxml", Some(MINIMAL_MODEL_XML)));
    assert!(!ThreeDxmlCodec.is_package_member("Manifest.xml", Some(b"<Other/>")));
    assert!(!ThreeDxmlCodec.is_package_member("Part.3dxml", Some(MINIMAL_MANIFEST)));

    // Autodesk DWF manifest must NOT match 3DXML.
    let dwf_manifest = br#"<?xml version="1.0"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"><dwf:Sections/></dwf:Manifest>"#;
    assert!(!ThreeDxmlCodec.is_package_member("manifest.xml", Some(dwf_manifest)));
    let dwf_archive = stored_archive(&[
        ("manifest.xml", dwf_manifest),
        ("com.autodesk.dwf.eModel_01/model.w3d", b";; HSF V10.00 \n"),
    ]);
    assert_eq!(detect_whole(&dwf_archive), Confidence::No);
}

#[test]
fn inspects_archive_roles_and_manifest_declarations() {
    let bytes = standard_archive();
    let summary = ThreeDxmlCodec
        .inspect(&mut Cursor::new(&bytes), &InspectOptions::default())
        .expect("inspect archive");

    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:archive");
    assert_eq!(
        primary.declared().get("root_member").map(String::as_str),
        Some("Assembly.3dxml")
    );
    assert_eq!(
        primary.declared().get("manifest_date").map(String::as_str),
        Some("2026-01-15")
    );
    assert_eq!(
        primary
            .declared()
            .get("with_authoring_data")
            .map(String::as_str),
        Some("false")
    );

    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.role)
    };
    assert_eq!(role_of("Manifest.xml"), Some(ContainerRole::Manifest));
    assert_eq!(role_of("Assembly.3dxml"), Some(ContainerRole::Document));
    assert_eq!(role_of("Block.3DRep"), Some(ContainerRole::ModelData));
    assert_eq!(
        role_of("CATMaterialRef.3dxml"),
        Some(ContainerRole::Auxiliary)
    );
    assert_eq!(role_of("Preview2D.png"), Some(ContainerRole::PreviewImage));
    assert_eq!(role_of("texture.jpg"), Some(ContainerRole::Image));
    assert_eq!(
        role_of(".IntegrityCertificat"),
        Some(ContainerRole::Signature)
    );
    assert_eq!(role_of("Manifest.xsd"), Some(ContainerRole::Metadata));
    assert_eq!(role_of("subdir/"), Some(ContainerRole::Directory));
    assert_eq!(role_of("notes.txt"), Some(ContainerRole::Other));
    assert!(summary.losses.is_empty());
}

#[test]
fn inspects_authored_archives() {
    let authored = authored_3dxml_archive();
    let summary = ThreeDxmlCodec
        .inspect(&mut Cursor::new(&authored), &InspectOptions::default())
        .expect("inspect authored archive");
    assert_eq!(
        summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:authored"
    );
    assert!(summary
        .entries
        .iter()
        .any(|entry| entry.name == "BasePlate.CATPart" && entry.role == ContainerRole::ModelData));
}

#[test]
fn inspects_standalone_xml_document() {
    let summary = ThreeDxmlCodec
        .inspect(
            &mut Cursor::new(MINIMAL_MODEL_XML),
            &InspectOptions::default(),
        )
        .expect("inspect standalone xml");

    assert_eq!(summary.container_kind, ContainerKind::Flat);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:xml");
    assert_eq!(
        primary.declared().get("schema_version").map(String::as_str),
        Some("4.3")
    );
    assert_eq!(
        primary.declared().get("generator").map(String::as_str),
        Some("Synthetic Exporter")
    );
    assert_eq!(summary.entries.len(), 1);
    assert_eq!(summary.entries[0].role, ContainerRole::Document);
    assert!(summary.losses.is_empty());

    // Standalone authored Model_3dxml classifies as 3dxml:authored.
    let authored_summary = ThreeDxmlCodec
        .inspect(
            &mut Cursor::new(AUTHORED_MODEL_XML),
            &InspectOptions::default(),
        )
        .expect("inspect authored standalone xml");
    assert_eq!(
        authored_summary
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:authored"
    );
}

#[test]
fn container_only_decode_skips_body_assembly_and_material_losses() {
    let bytes = standard_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Container);

    assert!(result.report().losses.is_empty());
    assert!(result.ir().model.product_definitions.is_empty());
    assert!(result.ir().model.occurrences.is_empty());
    let source = result.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source
            .attributes
            .get("3dxml.root_member")
            .map(String::as_str),
        Some("Assembly.3dxml")
    );
    assert!(!source.attributes.contains_key("3dxml.schema_version"));

    let xml_result = decode_with_depth(MINIMAL_MODEL_XML, DecodeDepth::Container);
    assert!(xml_result.report().losses.is_empty());
    assert_eq!(
        xml_result
            .ir()
            .source
            .as_ref()
            .expect("source meta")
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:xml"
    );
}

#[test]
fn design_decode_extracts_inventory_product_structure_and_pending_losses() {
    let bytes = standard_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Design);

    let source = result.ir().source.as_ref().expect("source meta");
    let primary = source.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:archive");
    assert_eq!(
        source
            .attributes
            .get("3dxml.schema_version")
            .map(String::as_str),
        Some("4.3")
    );
    assert_eq!(
        source.attributes.get("3dxml.title").map(String::as_str),
        Some("Test Assembly")
    );
    assert_eq!(
        source.attributes.get("3dxml.author").map(String::as_str),
        Some("fixture")
    );
    assert_eq!(
        source.attributes.get("3dxml.generator").map(String::as_str),
        Some("Synthetic Exporter")
    );
    assert_eq!(
        source.attributes.get("3dxml.created").map(String::as_str),
        Some("2026-01-15")
    );
    assert_eq!(
        source.attributes.get("3dxml.root_id").map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.reference_3d_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.instance_3d_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.reference_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.instance_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.rep_formats")
            .map(String::as_str),
        Some("TESSELLATED=1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.xml_3drep_count")
            .map(String::as_str),
        Some("1")
    );

    // Structured CADIR product structure emitted for Reference3D/Instance3D.
    assert_valid_product_graph(result.ir());
    assert_eq!(result.ir().model.product_definitions.len(), 2);
    assert_eq!(result.ir().model.occurrences.len(), 1);
    let occ = &result.ir().model.occurrences[0];
    assert_eq!(occ.name.as_deref(), Some("Block.1"));
    let rows = occ.transform.expect("relative matrix").affine_rows();
    assert_eq!(rows[0], [1.0, 0.0, 0.0, 10.0]);
    assert_eq!(rows[1], [0.0, 1.0, 0.0, 20.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 30.0]);

    let losses = &result.report().losses;
    assert!(!losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::BodyDecodePending.matches(loss)));
    assert!(!losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
    assert!(!losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));
}

#[test]
fn decodes_authored_archive_structure_attributes_and_opaque_brep() {
    let result = decode_with_depth(&authored_3dxml_archive(), DecodeDepth::Design);
    let source = result.ir().source.as_ref().expect("source");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:authored"
    );
    let attribute = |name: &str| source.attributes.get(name).map(String::as_str);
    assert_eq!(attribute("3dxml.with_authoring_data"), Some("true"));
    assert_eq!(attribute("3dxml.catpart_member_count"), Some("1"));
    assert_valid_product_graph(result.ir());

    let definitions = &result.ir().model.product_definitions;
    let root = definitions.iter().find(|def| def.is_root()).expect("root");
    assert_eq!(root.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root.source_name.as_deref(), Some("PlateAsm"));
    assert_eq!(root.label.as_deref(), Some("Plate Assembly"));
    assert_eq!(root.part_number.as_deref(), Some("PLT-001"));
    assert_eq!(root.description.as_deref(), Some("Synthetic plate"));
    assert_eq!(root.title.as_deref(), Some("Authored Plate Assembly"));
    assert_eq!(
        root.bom_properties.get("V_version").map(String::as_str),
        Some("A.1")
    );
    let part = definitions
        .iter()
        .find(|def| !def.is_root())
        .expect("part definition");
    assert_eq!(part.storage, Storage::Embedded);
    assert_eq!(part.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(
        part.bom_properties
            .get("3dxml.representations")
            .map(String::as_str),
        Some("BasePlate.CATPart")
    );

    // The matrix holds the images of the axes, then the translation.
    let rows = result.ir().model.occurrences[0]
        .transform
        .expect("transform")
        .affine_rows();
    assert_eq!(rows[0], [0.0, -1.0, 0.0, 15.0]);
    assert_eq!(rows[1], [1.0, 0.0, 0.0, 25.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 35.0]);

    assert!(has_loss(&result, ThreeDxmlLossCode::AuthoredBrepOpaque));
}

fn has_loss(result: &cadmpeg_ir::codec::DecodeResult, code: ThreeDxmlLossCode) -> bool {
    result.report().losses.iter().any(|loss| code.matches(loss))
}

fn model(body: &str) -> Vec<u8> {
    format!(
        r#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<Header><SchemaVersion>3.0</SchemaVersion></Header>{body}</Model_3dxml>"#
    )
    .into_bytes()
}

#[test]
fn follows_references_into_other_documents_of_the_archive() {
    let root = model(
        r#"<ProductStructure root="1">
        <Reference3D id="1" name="Asm"/>
        <Instance3D id="2" name="Part.1">
          <IsAggregatedBy>urn:3DXML:Reference:loc:1</IsAggregatedBy>
          <IsInstanceOf>urn:3DXML:Reference:ext:Part$%20a.3dxml#1</IsInstanceOf>
          <RelativeMatrix>1 0 0 0 1 0 0 0 1 0 0 5</RelativeMatrix>
        </Instance3D>
        <Instance3D id="3" name="Part.2">
          <IsAggregatedBy>1</IsAggregatedBy>
          <IsInstanceOf>urn:3DXML:part$ a.3dxml#1</IsInstanceOf>
        </Instance3D>
        <Instance3D id="4" name="Lost.1">
          <IsAggregatedBy>1</IsAggregatedBy>
          <IsInstanceOf>urn:3DXML:Reference:ext:Absent.3dxml#1</IsInstanceOf>
        </Instance3D>
      </ProductStructure>"#,
    );
    // The other document uses the same ids as the root document.
    let part = model(
        r#"<ProductStructure root="1">
        <Reference3D id="1" name="Part"/>
        <Reference3D id="2" name="Screw"/>
        <Instance3D id="3" name="Screw.1">
          <IsAggregatedBy>1</IsAggregatedBy>
          <IsInstanceOf>2</IsInstanceOf>
        </Instance3D>
      </ProductStructure>"#,
    );
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", &root),
        RawEntry::stored("Part$ a.3dxml", &part),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_product_graph(result.ir());
    let model = &result.ir().model;
    assert_eq!(model.product_definitions.len(), 3);
    let names: Vec<_> = model
        .occurrences
        .iter()
        .filter_map(|occ| occ.name.as_deref())
        .collect();
    assert_eq!(names, ["Part.1", "Part.2", "Screw.1"]);
    assert!(has_loss(
        &result,
        ThreeDxmlLossCode::DocumentReferenceUnresolved
    ));
    assert!(has_loss(
        &result,
        ThreeDxmlLossCode::ProductStructureIncomplete
    ));
    assert!(!has_loss(
        &result,
        ThreeDxmlLossCode::DocumentMemberUnreadable
    ));
}

#[test]
fn names_a_referenced_document_that_cannot_be_read() {
    let root = model(
        r#"<ProductStructure root="1">
        <Reference3D id="1" name="Asm"/>
        <Instance3D id="2">
          <IsAggregatedBy>1</IsAggregatedBy>
          <IsInstanceOf>urn:3DXML:Reference:ext:Broken.3dxml#1</IsInstanceOf>
        </Instance3D>
      </ProductStructure>"#,
    );
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", &root),
        RawEntry::stored("Broken.3dxml", b"<Model_3dxml><Header>"),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_valid_product_graph(result.ir());
    assert!(has_loss(
        &result,
        ThreeDxmlLossCode::DocumentMemberUnreadable
    ));
}

#[test]
fn rep_format_record_gives_a_reference_rep_its_representation() {
    let bytes = model(
        r#"<ProductStructure root="1">
        <Reference3D id="1" name="Part"/>
        <ReferenceRep id="2"/>
        <InstanceRep id="3">
          <IsAggregatedBy>urn:3DXML:Reference:loc:1</IsAggregatedBy>
          <IsInstanceOf>urn:3DXML:Reference:loc:2</IsInstanceOf>
        </InstanceRep>
        <RepFormat xsi:type="RepFormatType" format="TESSELLATED" owner="2" associatedFile="urn:3DXML:Representation:loc:7"/>
      </ProductStructure>
      <GeometricRepresentationSet>
        <Representation id="7">
          <AssociatedXML xsi:type="BagRepType">
            <Rep xsi:type="PolygonalRepType">
              <VertexBuffer><Positions>0 0 0  10 0 0  0 10 0</Positions></VertexBuffer>
              <Faces><Face triangles="0 1 2"/></Faces>
            </Rep>
          </AssociatedXML>
        </Representation>
      </GeometricRepresentationSet>"#,
    );
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert!(!has_loss(
        &result,
        ThreeDxmlLossCode::ProductStructureIncomplete
    ));
}

#[test]
fn names_attributes_and_elements_that_are_not_transferred() {
    let bytes = model(
        r#"<ProductStructure root="1">
        <Reference3D id="1" name="Asm"/>
        <Reference3D id="2" name="Part"/>
        <Instance3D id="3">
          <IsAggregatedBy>1</IsAggregatedBy>
          <IsInstanceOf>2</IsInstanceOf>
          <V_Name>Renamed</V_Name>
        </Instance3D>
        <Connection id="4"/>
      </ProductStructure>"#,
    );
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert_eq!(
        result.ir().model.occurrences[0].name.as_deref(),
        Some("Renamed")
    );
    assert!(has_loss(
        &result,
        ThreeDxmlLossCode::AttributesNotTransferred
    ));
    assert!(has_loss(&result, ThreeDxmlLossCode::StructureElementUnread));
}

#[test]
fn recovers_from_cyclic_dangling_and_malformed_product_structure() {
    let result = decode_with_depth(CYCLIC_AND_MALFORMED_XML, DecodeDepth::Design);
    assert_valid_product_graph(result.ir());
    assert_eq!(result.ir().model.product_definitions.len(), 3);
    // Only Root->SubA and SubA->SubB survive; cycle, root-target, and dangling are skipped.
    assert_eq!(result.ir().model.occurrences.len(), 2);
    let root_to_a = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("RootToA"))
        .expect("RootToA");
    assert!(root_to_a.transform.is_none());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)));
}

#[test]
fn resolves_root_member_case_insensitively() {
    let manifest = br#"<?xml version="1.0" encoding="utf-8"?><Manifest><Root>Assembly.3dxml</Root></Manifest>"#;
    let bytes = stored_archive(&[
        ("manifest.xml", manifest),
        ("assembly.3dxml", MINIMAL_MODEL_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    let source = result.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("3dxml.title").map(String::as_str),
        Some("Test Assembly")
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentMissing.matches(loss)));
}

#[test]
fn decodes_standalone_material_and_image_documents() {
    let mat_result = decode_with_depth(MINIMAL_MATERIAL_XML, DecodeDepth::Design);
    let mat_attrs = &mat_result.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        mat_attrs
            .get("3dxml.material_ref_count")
            .map(String::as_str),
        Some("1")
    );
    assert!(mat_result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));

    let img_result = decode_with_depth(MINIMAL_IMAGE_XML, DecodeDepth::Design);
    let img_attrs = &img_result.ir().source.as_ref().expect("source").attributes;
    assert_eq!(
        img_attrs.get("3dxml.rep_image_count").map(String::as_str),
        Some("1")
    );
    assert!(img_result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
}

#[test]
fn emits_container_noncanonical_on_recovered_zip_directory() {
    let bytes = corrupt_central_directory_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ContainerNoncanonical.matches(loss)));
}

#[test]
fn emits_manifest_unreadable_when_manifest_xml_is_malformed() {
    let bytes = stored_archive(&[
        ("Manifest.xml", b"<Manifest><Root>"),
        ("Assembly.3dxml", MINIMAL_MODEL_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::ManifestUnreadable.matches(loss)));
}

#[test]
fn emits_root_document_missing_when_manifest_target_is_absent() {
    let bytes = stored_archive(&[("Manifest.xml", MINIMAL_MANIFEST)]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentMissing.matches(loss)));
}

#[test]
fn emits_root_document_unreadable_when_root_xml_is_malformed() {
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", b"<Model_3dxml><Header>"),
        RawEntry::stored("Block.3DRep", MINIMAL_REP_XML),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::RootDocumentUnreadable.matches(loss)));
}

#[test]
fn refuses_wrong_format_inputs() {
    for bad in [
        b"not a 3dxml file".as_slice(),
        b"<?xml version=\"1.0\"?><OtherRoot/>".as_slice(),
        &stored_archive(&[("readme.txt", b"no manifest")]),
        &stored_archive(&[(
            "manifest.xml",
            br#"<?xml version="1.0"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"/>"#,
        )]),
    ] {
        let inspect_err = ThreeDxmlCodec
            .inspect(&mut Cursor::new(bad), &InspectOptions::default())
            .expect_err("wrong format inspect refused");
        assert!(matches!(inspect_err, CodecError::WrongFormat(_)));

        let decode_err = ThreeDxmlCodec
            .decode(&mut Cursor::new(bad), &DecodeOptions::default())
            .expect_err("wrong format decode refused");
        assert!(matches!(
            decode_err,
            DecodeFailure::Codec(CodecError::WrongFormat(_))
        ));
    }
}

#[test]
fn placed_binary_representation_becomes_the_definitions_mesh() {
    use cadmpeg_cgr::test_support::{packed_container, packed_span, tree, unknown_span};
    use cadmpeg_ir::tessellation::Meshed;
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    use crate::test_support::{MINIMAL_MANIFEST, MINIMAL_MODEL_XML};

    let model = std::str::from_utf8(MINIMAL_MODEL_XML)
        .expect("utf-8")
        .replace(
            r#"format="TESSELLATED" version="1.2""#,
            r#"format="UVR" version="1.0""#,
        );
    let representation = packed_container(&tree(true, &[packed_span(), unknown_span()]));
    let bytes = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", model.as_bytes()),
        RawEntry::stored("Block.3DRep", &representation),
    ]);
    let decoded = decode_with_depth(&bytes, DecodeDepth::Design);
    let ir = decoded.ir();

    let [mesh] = ir.model.tessellations.as_slice() else {
        panic!("one tessellation: {:?}", decoded.report().losses);
    };
    assert_eq!(mesh.triangles(), vec![[0, 1, 2], [2, 1, 3]]);
    assert_eq!(mesh.vertex_count(), 4);
    let Meshed::Definition { definition, .. } = &mesh.of else {
        panic!("owned by a definition");
    };
    assert!(ir
        .model
        .product_definitions
        .iter()
        .any(|def| def.id == *definition && !def.is_root()));
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(ir.model.appearance_bindings.len(), 1);

    let codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code())
        .collect();
    // The unknown representation kind is still reported.
    assert!(codes.contains(&"authored.tessellation-opaque"), "{codes:?}");
    assert!(!codes.contains(&"body.decode-pending"), "{codes:?}");
}

#[test]
fn truncated_prefixes_never_panic_and_part_expand_cap_preserves_root_metadata() {
    use cadmpeg_core::decode::LimitScope;
    use cadmpeg_test_support::zip_fixture::deflate_stored_block;

    let bytes = standard_archive();
    for len in [0usize, 1, 16, 64, bytes.len() / 2, bytes.len() - 1] {
        let slice = bytes.get(..len).unwrap_or(&bytes);
        drop(ThreeDxmlCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default()));
        drop(ThreeDxmlCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default()));
    }

    let deflated_rep = deflate_stored_block(MINIMAL_REP_XML);
    let with_deflated_rep = archive(&[
        RawEntry::stored("Manifest.xml", MINIMAL_MANIFEST),
        RawEntry::stored("Assembly.3dxml", MINIMAL_MODEL_XML),
        RawEntry::compressed("Block.3DRep", 8, &deflated_rep, MINIMAL_REP_XML),
    ]);
    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 16;
    let decoded = ThreeDxmlCodec
        .decode(
            &mut Cursor::new(&with_deflated_rep),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap on .3DRep must not abort 3DXML decode");
    let source = decoded.ir().source.as_ref().expect("source meta");
    assert_eq!(
        source.attributes.get("3dxml.title").map(String::as_str),
        Some("Test Assembly")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::TessellationInvalid.matches(loss)));

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = ThreeDxmlCodec
        .decode(
            &mut Cursor::new(&bytes),
            &DecodeOptions {
                policy: session_policy,
                ..DecodeOptions::default()
            },
        )
        .expect_err("zero max_input_bytes must refuse");
    assert!(matches!(
        err,
        DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.scope == LimitScope::Session
    ));
}
