// SPDX-License-Identifier: Apache-2.0
//! The derive record of a single `.f3d`, from its stream and manifest bytes to
//! the feature that links the source document.

use std::io::{Cursor, Read, Write};

use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::names::NativeNameValue;
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::loss::F3dLossCode;
use crate::test_support::manifest_fixture::api_derived_reference_extension;
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::{lp_utf16, occurrence_reference, push_reference_u64};
use crate::F3dCodec;

const RECORD: u32 = 470;
const ROLE: &str = "66666666-7777-4888-8999-aaaaaaaaaaaa";
const ASSET: &str = "1111abcd-2222-4333-8444-555555555555";
const OTHER_ASSET: &str = "2222abcd-2222-4333-8444-555555555555";
const ROOT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const BODY_TYPE: &str = "D3937028-C20C-4E65-B010-94AD418A5C20";
const SKETCH_TYPE: &str = "44A64366-4BD3-4B24-881A-F94C206E8F2D";

fn design(elements: &[(u64, &str)], referenced: &str) -> Vec<u8> {
    design_of(elements, referenced, "Bracket.f3d")
}

/// [`design`] with the source document at `path`.
fn design_of(elements: &[(u64, &str)], referenced: &str, path: &str) -> Vec<u8> {
    let mut body = vec![0; 8];
    body.push(1);
    body.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(&mut body, 480);
    body.extend_from_slice(&1_u32.to_le_bytes());
    body.push(0);
    lp_utf16(&mut body, ASSET);
    body.extend_from_slice(&occurrence_reference(3, 77, ROOT_TYPE));
    body.push(0);
    lp_utf16(&mut body, "Bracket");
    lp_utf16(&mut body, "Bracket");
    push_reference_u64(&mut body, 471);
    body.extend_from_slice(&1_u32.to_le_bytes());
    for (record, guid) in elements {
        body.extend_from_slice(&occurrence_reference(*record, 77, guid));
    }
    body.extend_from_slice(&[0xff; 4]);
    lp_utf16(&mut body, "ExternalDerived");
    body.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0]);
    lp_utf16(&mut body, "Derived from Bracket");
    push_reference_u64(&mut body, u64::from(RECORD));

    let mut records = RecordArchive::new();
    records.append_unpaired((EXTERNAL_DERIVE_TYPE, 4), RECORD, &body);
    with_references(
        &records.finish(&super::synthetic_geometry_smbh(), RECORD),
        &api_derived_reference_extension(&[(ROLE, "Source", path, referenced)]),
    )
}

/// A design that derives one body of the document at `path`, whose reference
/// names the version 7 of the cloud file `Source`.
pub(super) fn body_derive(path: &str) -> Vec<u8> {
    design_of(&[(275, BODY_TYPE)], ASSET, path)
}

fn with_references(bytes: &[u8], extension: &[u8]) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut content = Vec::new();
        entry.read_to_end(&mut content).unwrap();
        if name == "Manifest.dat" {
            let manifest = crate::manifest::parse_top_level(&content).unwrap();
            content.splice(manifest.reference_extension, extension.iter().copied());
        }
        zip.start_file(name, options).unwrap();
        zip.write_all(&content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn decode(bytes: &[u8], demand: DecodeDemand) -> DecodeResult {
    let options = DecodeOptions {
        demand,
        ..DecodeOptions::default()
    };
    let result = F3dCodec.decode(&mut Cursor::new(bytes), &options).unwrap();
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

fn derive_item(result: &DecodeResult) -> &Feature {
    let suffix = format!(":{RECORD}");
    let features = &result.ir().design.features;
    features
        .iter()
        .find(|feature| feature.id.as_str().ends_with(&suffix))
        .expect("the timeline item of the derive")
}

fn charged(result: &DecodeResult, code: F3dLossCode) -> usize {
    let losses = result.report().losses.iter();
    losses.filter(|loss| loss.code == code.kind()).count()
}

#[test]
fn a_derive_of_a_single_design_links_its_source_document_at_the_referenced_version() {
    let everything = DecodeDemand::everything();
    for (record, guid) in [(275, BODY_TYPE), (276, SKETCH_TYPE)] {
        let bytes = design(&[(record, guid)], ASSET);
        for demand in [everything, everything.with_native(NativeDemand::None)] {
            let result = decode(&bytes, demand);
            let item = derive_item(&result);
            assert_eq!(item.name.as_deref(), Some("Derived from Bracket"));
            let FeatureOperation::Stored {
                bodies: None,
                origin: StoredOrigin::Linked(link),
                ..
            } = &item.definition.operation
            else {
                panic!("the derive is a link: {:?}", item.definition.operation);
            };
            assert!(link.state.is_none());
            let Some(Picks::Named(picks)) = link.source.as_ref().map(|source| &source.picks) else {
                panic!("the link names its source element");
            };
            let [pick] = picks.as_slice() else {
                panic!("one source element");
            };
            let native = pick.native.as_ref().unwrap();
            assert_eq!(
                native.value,
                NativeNameValue::Integers(vec![i64::try_from(record).unwrap()])
            );
            let Some(PickContext::Definition(context)) = &pick.context else {
                panic!("the pick is in the source document");
            };
            let definition = result
                .ir()
                .model
                .product_definitions
                .iter()
                .find(|row| row.id == context.definition)
                .unwrap();
            assert_eq!(definition.label.as_deref(), Some("Bracket"));
            let Storage::External(document) = &definition.storage else {
                panic!("the source document is external");
            };
            assert_eq!(document.path.as_ref().unwrap().as_str(), "Bracket.f3d");
            assert_eq!(
                document.document_id.as_ref().unwrap().as_str(),
                "urn:adsk.wipprod:dm.lineage:Source"
            );
            assert_eq!(
                document.version.as_ref().unwrap().as_str(),
                "urn:adsk.wipprod:fs.file:vf.Source?version=7"
            );
            assert_eq!(
                charged(&result, F3dLossCode::FeatureDeriveSourceVersionAssumed),
                1
            );
            let omitted = "does not state the derived bodies";
            let losses = &result.report().losses;
            assert_eq!(
                losses.iter().any(|loss| loss.message.contains(omitted)),
                guid == BODY_TYPE
            );
            assert!(!result
                .report()
                .losses
                .iter()
                .any(crate::test_support::xref_table_given_up));
            assert!(result.ir().model.occurrences.is_empty());
        }
    }
}

#[test]
fn a_derive_stays_native_where_no_reference_has_its_asset_guid() {
    let bytes = design(&[(275, BODY_TYPE)], OTHER_ASSET);
    let result = decode(&bytes, DecodeDemand::everything());
    assert!(matches!(
        derive_item(&result).definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert_eq!(
        charged(&result, F3dLossCode::FeatureDeriveSourceVersionAssumed),
        0
    );
}

#[test]
fn a_derive_without_a_body_or_sketch_source_adds_no_document_and_no_version_loss() {
    let result = decode(&design(&[], ASSET), DecodeDemand::everything());
    let item = derive_item(&result);
    assert_eq!(item.name.as_deref(), Some("Derived from Bracket"));
    assert!(matches!(
        item.definition.operation,
        FeatureOperation::Native { .. }
    ));
    assert_eq!(
        charged(&result, F3dLossCode::FeatureDeriveSourceVersionAssumed),
        0
    );
    let definitions = &result.ir().model.product_definitions;
    assert!(definitions
        .iter()
        .all(|row| !matches!(row.storage, Storage::External(_))));
}

#[test]
fn a_decode_without_the_modeling_history_states_no_derive_source() {
    let bytes = design(&[(275, BODY_TYPE)], ASSET);
    let slice = DecodeDemand::everything().without(Product::ModelingHistory);
    let result = decode(&bytes, slice);
    assert_eq!(
        charged(&result, F3dLossCode::FeatureDeriveSourceVersionAssumed),
        0
    );
    let definitions = &result.ir().model.product_definitions;
    assert!(definitions
        .iter()
        .all(|row| !matches!(row.storage, Storage::External(_))));
}

#[test]
fn a_malformed_registered_derive_record_is_reported() {
    let mut records = RecordArchive::new();
    records.append_unpaired((EXTERNAL_DERIVE_TYPE, 4), RECORD, &[0; 12]);
    let bytes = with_references(
        &records.finish(&super::synthetic_geometry_smbh(), RECORD),
        &api_derived_reference_extension(&[(ROLE, "Source", "Bracket.f3d", ASSET)]),
    );
    let result = decode(&bytes, DecodeDemand::everything());
    assert_eq!(
        charged(&result, F3dLossCode::HistoryExternalDeriveLayoutAssumed),
        1
    );
}

#[test]
fn a_derived_unplaced_member_keeps_its_cam_records_and_links() {
    const CAM_XML: &str = r#"<document><model><docObjects><tool guid="g" id="1" type="flat end mill" unit="millimeters" version="1.5"><Parameters><Parameter name="tool_number" value="1" expression="1"/><Parameter name="tool_diameter" value="6" expression="6."/></Parameters></tool><object id="job" displayName="Setup1" strategy="setup"><Parameters><Parameter name="job_stockMode" value="default" expression="'default'"/></Parameters></object><object id="op1" parent="job" strategy="face" toolId="1" valid="true"/></docObjects></model></document>"#;

    let root = body_derive("Bracket.f3d");
    let mut member =
        crate::test_support::zip_fixture::f3d_with_smbh(&super::synthetic_geometry_smbh());
    {
        let mut source = zip::ZipArchive::new(Cursor::new(&member)).unwrap();
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
        let design_manifest = format!(
            "{}/Manifest.dat",
            crate::manifest::GENERATED_DESIGN_ASSET_FOLDER
        );
        for index in 0..source.len() {
            let mut entry = source.by_index(index).unwrap();
            let name = entry.name().unwrap().into_owned();
            let mut content = Vec::new();
            entry.read_to_end(&mut content).unwrap();
            if name == "Manifest.dat" {
                content = crate::manifest::encode_top_level(ASSET, &["FusionAssetName"]).unwrap();
            } else if name == design_manifest {
                content = crate::manifest::encode_design_asset("FusionAssetName", ASSET).unwrap();
            }
            zip.start_file(name, options).unwrap();
            zip.write_all(&content).unwrap();
        }
        zip.start_file("Toolpath/Iron.Document/doc.irondoc", options)
            .unwrap();
        zip.write_all(CAM_XML.as_bytes()).unwrap();
        member = zip.finish().unwrap().into_inner();
    }
    let archive = crate::test_support::assembly_fixture::f3z_archive(
        "root.f3d",
        &[
            ("root.f3d", root.as_slice()),
            ("Bracket.f3d", member.as_slice()),
        ],
    );
    let result = crate::test_support::native_fixture::decode_full(&archive);
    let namespace = result
        .ir()
        .native
        .namespace_any("f3d")
        .expect("f3d namespace");
    let arena = |name| {
        namespace
            .arenas()
            .get(name)
            .map_or([].as_slice(), Vec::as_slice)
    };
    let setups = arena("cam_setups");
    let tools = arena("cam_tools");
    let operations = arena("cam_operations");
    assert_eq!(setups.len(), 1, "derived member setup missing");
    assert_eq!(tools.len(), 1, "derived member tool missing");
    assert_eq!(operations.len(), 1, "derived member operation missing");
    for (kind, id) in [
        ("setup", setups[0].id()),
        ("tool", tools[0].id()),
        ("operation", operations[0].id()),
    ] {
        assert!(
            id.starts_with(crate::cam::MEMBER_SCOPE),
            "derived member {kind} id was rescoped away from {}: {id}",
            crate::cam::MEMBER_SCOPE
        );
    }
    let operation = &operations[0];
    assert_eq!(
        operation
            .field("setup")
            .as_ref()
            .and_then(serde_json::Value::as_str),
        Some(setups[0].id()),
        "operation setup link does not match setup id"
    );
    assert_eq!(
        operation
            .field("tool")
            .as_ref()
            .and_then(serde_json::Value::as_str),
        Some(tools[0].id()),
        "operation tool link does not match tool id"
    );
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    let cam_findings = validation
        .findings
        .iter()
        .filter(|finding| finding.message.contains("CAM operation"))
        .collect::<Vec<_>>();
    assert!(cam_findings.is_empty(), "{cam_findings:#?}");
    let native_findings = crate::test_support::with_decode_context(|ctx| {
        crate::validate::validate_native(ctx, result.ir()).unwrap()
    });
    let native_cam_findings = native_findings
        .iter()
        .filter(|finding| finding.message.contains("CAM operation"))
        .collect::<Vec<_>>();
    assert!(native_cam_findings.is_empty(), "{native_cam_findings:#?}");
}
