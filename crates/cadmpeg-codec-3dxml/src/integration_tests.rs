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
    threedxc_descriptor_archive, threedxc_package_archive, AUTHORED_MODEL_XML,
    CYCLIC_AND_MALFORMED_XML, MINIMAL_IMAGE_XML, MINIMAL_MANIFEST, MINIMAL_MATERIAL_XML,
    MINIMAL_MODEL_XML, MINIMAL_REP_XML, THREEDXC_INLINE_DESCRIPTOR, THREEDXC_MANIFEST,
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
fn detects_3dxc_and_authored_archives() {
    let pkg = threedxc_package_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &pkg), Confidence::High);
    assert_eq!(detect_whole(&pkg), Confidence::High);

    let desc_pkg = threedxc_descriptor_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &desc_pkg), Confidence::High);
    assert_eq!(detect_whole(&desc_pkg), Confidence::High);

    let authored = authored_3dxml_archive();
    assert_eq!(confidence(&ThreeDxmlCodec, &authored), Confidence::High);
    assert_eq!(detect_whole(&authored), Confidence::High);

    // Standalone 3DXC XML document.
    assert_eq!(
        confidence(&ThreeDxmlCodec, THREEDXC_INLINE_DESCRIPTOR),
        Confidence::High
    );
    assert_eq!(detect_whole(THREEDXC_INLINE_DESCRIPTOR), Confidence::High);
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
fn package_member_hooks_recognize_3dxml_3dxc_and_avoid_rival_zips() {
    assert!(ThreeDxmlCodec.is_package(&["Manifest.xml", "Part.3dxml"]));
    assert!(ThreeDxmlCodec.is_package(&["manifest.xml"]));
    assert!(ThreeDxmlCodec.is_package(&["Manifest.xml", "Product.3dxc"]));
    assert!(ThreeDxmlCodec.is_package(&["3dxc.xml", "Bracket.CATPart"]));
    assert!(ThreeDxmlCodec.is_package(&["3DXCManifest.xml", "Assembly.3dxml"]));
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
    assert!(ThreeDxmlCodec.is_package_member("Manifest.xml", Some(THREEDXC_MANIFEST)));
    assert!(ThreeDxmlCodec.is_package_member("3dxc.xml", Some(THREEDXC_INLINE_DESCRIPTOR)));
    assert!(ThreeDxmlCodec.is_package_member("Part.3dxml", Some(MINIMAL_MODEL_XML)));
    assert!(!ThreeDxmlCodec.is_package_member("Manifest.xml", Some(b"<Other/>")));
    assert!(!ThreeDxmlCodec.is_package_member("Part.3dxml", Some(MINIMAL_MANIFEST)));

    // Autodesk DWF manifest must NOT match 3DXML/3DXC.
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
fn inspects_3dxc_and_authored_archives() {
    let pkg = threedxc_package_archive();
    let summary = ThreeDxmlCodec
        .inspect(&mut Cursor::new(&pkg), &InspectOptions::default())
        .expect("inspect 3dxc package");
    assert_eq!(summary.container_kind, ContainerKind::Zip);
    let primary = summary.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:3dxc");
    assert_eq!(
        primary.declared().get("package_format").map(String::as_str),
        Some("3DXC")
    );
    assert_eq!(
        primary.declared().get("platform").map(String::as_str),
        Some("3DEXPERIENCE")
    );

    let role_of = |name: &str| {
        summary
            .entries
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.role)
    };
    assert_eq!(role_of("Manifest.xml"), Some(ContainerRole::Manifest));
    assert_eq!(role_of("Product.3dxml"), Some(ContainerRole::Document));
    assert_eq!(role_of("Housing.CATPart"), Some(ContainerRole::ModelData));
    assert_eq!(role_of("Housing.CATShape"), Some(ContainerRole::ModelData));
    assert_eq!(role_of("Housing.cgr"), Some(ContainerRole::ModelData));
    assert_eq!(role_of("Shaft.3DRep"), Some(ContainerRole::ModelData));
    assert_eq!(
        role_of("Authoring/Housing_Brep.stream"),
        Some(ContainerRole::ModelData)
    );
    assert_eq!(role_of("Thumbnail.png"), Some(ContainerRole::PreviewImage));
    assert_eq!(role_of("metadata.plmxml"), Some(ContainerRole::Metadata));

    let authored = authored_3dxml_archive();
    let authored_summary = ThreeDxmlCodec
        .inspect(&mut Cursor::new(&authored), &InspectOptions::default())
        .expect("inspect authored archive");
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
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AssemblyDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
    assert!(!losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));
}

#[test]
fn decodes_3dxc_package_product_structure_payloads_and_opaque_losses() {
    let bytes = threedxc_package_archive();
    let result = decode_with_depth(&bytes, DecodeDepth::Design);

    let source = result.ir().source.as_ref().expect("source meta");
    let primary = source.dialects().expect("dialects").primary();
    assert_eq!(primary.dialect().as_str(), "3dxml:3dxc");
    assert_eq!(
        source
            .attributes
            .get("3dxml.package_format")
            .map(String::as_str),
        Some("3DXC")
    );
    assert_eq!(
        source.attributes.get("3dxml.platform").map(String::as_str),
        Some("3DEXPERIENCE")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.vpm_reference_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.product_3d_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.vpm_instance_count")
            .map(String::as_str),
        Some("2")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.cat_3d_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.vpm_rep_reference_count")
            .map(String::as_str),
        Some("3")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.catpart_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.catshape_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.cgr_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.binary_3drep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get("3dxml.authoring_stream_member_count")
            .map(String::as_str),
        Some("1")
    );

    assert_valid_product_graph(result.ir());
    assert_eq!(result.ir().model.product_definitions.len(), 3);
    assert_eq!(result.ir().model.occurrences.len(), 2);

    let root_def = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .expect("root def");
    assert_eq!(root_def.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(root_def.source_name.as_deref(), Some("Gearbox_Asm"));
    assert_eq!(root_def.label.as_deref(), Some("Gearbox Assembly"));
    assert_eq!(root_def.part_number.as_deref(), Some("GBX-001"));
    assert_eq!(
        root_def.description.as_deref(),
        Some("Synthetic V6 gearbox")
    );
    assert_eq!(root_def.title.as_deref(), Some("V6 Gearbox"));
    assert_eq!(
        root_def.bom_properties.get("V_version").map(String::as_str),
        Some("A.1")
    );
    assert_eq!(
        root_def
            .bom_properties
            .get("V_maturity")
            .map(String::as_str),
        Some("IN_WORK")
    );

    let housing_def = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|def| def.part_number.as_deref() == Some("HSG-002"))
        .expect("housing def");
    assert_eq!(housing_def.storage, Storage::Embedded);
    assert_eq!(housing_def.kind, Some(ProductDefinitionKind::Part));
    assert_eq!(
        housing_def
            .bom_properties
            .get("3dxml.representations")
            .map(String::as_str),
        Some("Housing.CATShape(CATShape),Housing.CATPart(CATPart)")
    );

    let housing_occ = result
        .ir()
        .model
        .occurrences
        .iter()
        .find(|occ| occ.name.as_deref() == Some("Housing.1"))
        .expect("housing occurrence");
    let rows = housing_occ.transform.expect("transform").affine_rows();
    // Column vectors [0,1,0], [-1,0,0], [0,0,1] + translation [15,25,35].
    assert_eq!(rows[0], [0.0, -1.0, 0.0, 15.0]);
    assert_eq!(rows[1], [1.0, 0.0, 0.0, 25.0]);
    assert_eq!(rows[2], [0.0, 0.0, 1.0, 35.0]);

    let losses = &result.report().losses;
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredTessellationOpaque.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::BodyDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AssemblyDecodePending.matches(loss)));
    assert!(losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::MaterialDecodePending.matches(loss)));
}

#[test]
fn decodes_inline_3dxc_descriptor_and_authored_3dxml() {
    let desc_bytes = threedxc_descriptor_archive();
    let desc_res = decode_with_depth(&desc_bytes, DecodeDepth::Design);
    let desc_source = desc_res.ir().source.as_ref().expect("source");
    assert_eq!(
        desc_source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:3dxc"
    );
    assert_eq!(
        desc_source
            .attributes
            .get("3dxml.manifest_member")
            .map(String::as_str),
        Some("3dxc.xml")
    );
    assert_eq!(
        desc_source
            .attributes
            .get("3dxml.cat_part_rep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_valid_product_graph(desc_res.ir());
    assert_eq!(desc_res.ir().model.product_definitions.len(), 1);
    assert!(desc_res
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));

    let authored_bytes = authored_3dxml_archive();
    let authored_res = decode_with_depth(&authored_bytes, DecodeDepth::Design);
    let authored_source = authored_res.ir().source.as_ref().expect("source");
    assert_eq!(
        authored_source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "3dxml:authored"
    );
    assert_eq!(
        authored_source
            .attributes
            .get("3dxml.with_authoring_data")
            .map(String::as_str),
        Some("true")
    );
    assert_eq!(
        authored_source
            .attributes
            .get("3dxml.xml_3drep_count")
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        authored_source
            .attributes
            .get("3dxml.catpart_member_count")
            .map(String::as_str),
        Some("1")
    );
    assert_valid_product_graph(authored_res.ir());
    assert_eq!(authored_res.ir().model.product_definitions.len(), 2);
    assert_eq!(authored_res.ir().model.occurrences.len(), 1);
    assert!(authored_res
        .report()
        .losses
        .iter()
        .any(|loss| ThreeDxmlLossCode::AuthoredBrepOpaque.matches(loss)));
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
fn duplicate_product_reference_id_is_reported() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="Root"/>
		<Reference3D xsi:type="Reference3DType" id="2" name="First"/>
		<Reference3D xsi:type="Reference3DType" id="2" name="Second"/>
	</ProductStructure>
</Model_3dxml>"#;
    let bytes = stored_archive(&[
        ("Manifest.xml", MINIMAL_MANIFEST),
        ("Assembly.3dxml", model),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(result.report().losses.iter().any(|loss| {
        ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)
            && loss.message.contains("product reference `2`")
            && loss.message.contains("index 2")
    }));
}

#[test]
fn missing_refs_duplicate_instance_and_bad_techrep_field_are_reported() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="Root"/>
		<Instance3D xsi:type="Instance3DType" id="10" name="I1">
			<IsAggregatedBy>999</IsAggregatedBy>
			<IsInstanceOf>888</IsInstanceOf>
		</Instance3D>
		<Instance3D xsi:type="Instance3DType" id="10" name="I2">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>1</IsInstanceOf>
		</Instance3D>
	</ProductStructure>
</Model_3dxml>"#;
    let bytes = stored_archive(&[
        ("Manifest.xml", MINIMAL_MANIFEST),
        ("Assembly.3dxml", model),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    let msgs: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss))
        .map(|loss| loss.message.as_str())
        .collect();
    assert!(msgs.iter().any(|m| m.contains("999")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("888")), "{msgs:?}");
    assert!(msgs.iter().any(|m| m.contains("instance `10`")), "{msgs:?}");

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let bad = crate::material_xml::parse_techrep_xml(
        &ctx,
        br#"<?xml version="1.0"?><Material><Transparency>not-a-num</Transparency></Material>"#,
    )
    .unwrap()
    .expect_err("invalid Transparency must report field");
    assert!(bad.iter().any(|f| f == "Transparency"), "{bad:?}");
    ctx.finish_session().unwrap();
}

#[test]
fn empty_techrep_scalars_and_valid_unique_product_structure_stay_silent() {
    let model = br#"<?xml version="1.0" encoding="utf-8" ?>
<Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
	<ProductStructure root="1">
		<Reference3D xsi:type="Reference3DType" id="1" name="Root"/>
		<Reference3D xsi:type="Reference3DType" id="2" name="Child"/>
		<Instance3D xsi:type="Instance3DType" id="10" name="I1">
			<IsAggregatedBy>1</IsAggregatedBy>
			<IsInstanceOf>2</IsInstanceOf>
		</Instance3D>
	</ProductStructure>
</Model_3dxml>"#;
    let bytes = stored_archive(&[
        ("Manifest.xml", MINIMAL_MANIFEST),
        ("Assembly.3dxml", model),
    ]);
    let result = decode_with_depth(&bytes, DecodeDepth::Design);
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| ThreeDxmlLossCode::ProductStructureIncomplete.matches(loss)),
        "{:?}",
        result.report().losses
    );

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::default(),
    )
    .unwrap();
    let parsed = crate::material_xml::parse_techrep_xml(
        &ctx,
        br#"<?xml version="1.0"?><Material><Transparency/><Opacity>   </Opacity><Parameter name="roughness" value=""/><Parameter name="metallic" value="0.5"/></Material>"#,
    )
    .unwrap()
    .expect("empty optional scalars must stay silent");
    assert_eq!(parsed.metallic, Some(0.5));
    assert!(parsed.unreadable_fields.is_empty());
    ctx.finish_session().unwrap();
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
