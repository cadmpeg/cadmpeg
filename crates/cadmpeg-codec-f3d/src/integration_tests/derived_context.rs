// SPDX-License-Identifier: Apache-2.0
//! A `DerivedContext` record as a timeline item, from its stream bytes to the
//! linked feature.

use std::io::{Cursor, Write};

use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::design::decode::derived_context::CONTEXT_TYPE;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::loss::F3dLossCode;
use crate::records::feature::derived_context::ZERO_GUID;
use crate::test_support::assembly_fixture::{
    f3z_archive, f3z_archive_with_design_description, redirections_json,
};
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};
use crate::F3dCodec;

const RECORD: u32 = 470;
const GUID: &str = "1111abcd-2222-4333-8444-555555555555";
const NAME: &str = "Source v17";

const ROOT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";
const VERSION: &str = "urn:adsk.wipprod:fs.file:vf.SourceKey?version=17";
const OTHER_VERSION: &str = "urn:adsk.wipprod:fs.file:vf.SourceKey?version=18";

/// A design whose one timeline item is a derive record without a scope of the
/// document with the asset GUID `asset`. The base type has version 1 where
/// the record states the version URN `version`, and version 3 where it does
/// not.
fn design_of(asset: &str, version: Option<&str>) -> Vec<u8> {
    let mut body = vec![0; 10];
    lp_utf16(&mut body, GUID);
    push_reference_u64(&mut body, 482);
    push_reference_u64(&mut body, 472);
    lp_utf16(&mut body, GUID);
    body.extend_from_slice(&9u64.to_le_bytes());
    if let Some(version) = version {
        body.extend_from_slice(&[0; 4]);
        lp_utf16(&mut body, asset);
        body.push(1);
        body.extend_from_slice(&3u64.to_le_bytes());
        body.extend_from_slice(&[1, 0, 0, 0, 0]);
        lp_utf16(&mut body, asset);
        body.push(0);
        lp_ascii(&mut body, ROOT_TYPE);
        lp_utf16(&mut body, GUID);
        body.push(1);
        lp_utf16(&mut body, GUID);
        lp_utf16(&mut body, version);
    } else {
        lp_utf16(&mut body, asset);
        body.push(0);
    }
    lp_utf16(&mut body, NAME);
    if version.is_none() {
        body.push(0);
    }
    body.extend_from_slice(&[0, 1, 0, 0, 0, 0]);
    body.extend_from_slice(&[0; 4]);
    push_reference_u64(&mut body, 479);
    body.extend_from_slice(&[0; 8 + 4 + 20]);
    body.extend_from_slice(&3u32.to_le_bytes());
    lp_utf16(&mut body, ZERO_GUID);
    body.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0xFF, 0xFF, 0xFF, 0xFF]);
    lp_utf16(&mut body, "DerivedContext");
    body.extend_from_slice(&1u32.to_le_bytes());
    body.extend_from_slice(&[0; 8 + 4 + 3]);
    push_reference_u64(&mut body, 478);
    body.extend_from_slice(&[0, 0xFF, 0xFF, 0xFF, 0xFF]);
    body.extend_from_slice(&177u32.to_le_bytes());
    body.extend_from_slice(&0.5f64.to_le_bytes());
    body.extend_from_slice(&177u32.to_le_bytes());
    push_reference_u64(&mut body, 477);
    body.extend_from_slice(&[0; 2]);
    push_reference_u64(&mut body, 476);
    body.extend_from_slice(&[0; 2]);

    let mut records = RecordArchive::new();
    records.derive(CONTEXT_TYPE, EXTERNAL_DERIVE_TYPE);
    let base = if version.is_some() { 1 } else { 3 };
    records.class(EXTERNAL_DERIVE_TYPE, base, &[]);
    records.append_unpaired((CONTEXT_TYPE, 2), RECORD, &body);
    records.finish(&super::synthetic_geometry_smbh(), RECORD)
}

fn design() -> Vec<u8> {
    design_of(GUID, None)
}

fn decode(bytes: &[u8], demand: DecodeDemand) -> DecodeResult {
    let options = DecodeOptions {
        demand,
        ..DecodeOptions::default()
    };
    let result = F3dCodec.decode(&mut Cursor::new(bytes), &options).unwrap();
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    result
}

/// The names of the external documents that the features of `result` link.
fn linked(result: &DecodeResult) -> Vec<&str> {
    let ir = result.ir();
    ir.design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => Some(&link.document.as_ref()?.definition),
            _ => None,
        })
        .map(|id| {
            let definitions = &ir.model.product_definitions;
            let definition = definitions.iter().find(|row| row.id == *id).unwrap();
            assert!(matches!(definition.storage, Storage::External(_)));
            definition.source_name.as_deref().unwrap()
        })
        .collect()
}

fn assumes_a_source(result: &DecodeResult) -> bool {
    let code = F3dLossCode::FeatureDerivedSourceAssumed.kind();
    result.report().losses.iter().any(|loss| loss.code == code)
}

#[test]
fn a_derive_record_in_the_timeline_links_its_document_alone_and_in_an_archive() {
    let design = design();
    let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
    let everything = DecodeDemand::everything();
    for bytes in [&design, &archive] {
        for demand in [everything, everything.with_native(NativeDemand::None)] {
            let result = decode(bytes, demand);
            assert_eq!(linked(&result), [NAME]);
            assert!(assumes_a_source(&result));
        }
    }
}

#[test]
fn a_decode_without_the_modeling_history_reports_no_derive_source() {
    let design = design();
    let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
    let slice = DecodeDemand::everything().without(Product::ModelingHistory);
    for bytes in [&design, &archive] {
        for demand in [slice, slice.with_native(NativeDemand::None)] {
            let result = decode(bytes, demand);
            assert!(linked(&result).is_empty());
            assert!(!assumes_a_source(&result));
            let definitions = &result.ir().model.product_definitions;
            assert!(definitions
                .iter()
                .all(|row| !matches!(row.storage, Storage::External(_))));
        }
    }
}

/// A member of an archive that the root lists as a derived source: its path,
/// the version that the archive states for it, and whether the archive has it.
type Source = (&'static str, Option<&'static str>, bool);

/// The path of the document that the derive of `root` links in an archive
/// with the members `sources`, whether the decode read it, and the losses that
/// name an archive member or several definitions.
fn source_in_an_archive(
    root: &[u8],
    sources: &[Source],
) -> (Option<String>, bool, Vec<String>, DecodeResult) {
    let targets = sources
        .iter()
        .map(|(path, ..)| (*path, "source-role"))
        .collect::<Vec<_>>();
    let mut table: serde_json::Value =
        serde_json::from_str(&redirections_json("root.f3d", &targets)).unwrap();
    for row in table["references"].as_array_mut().into_iter().flatten() {
        row["type"] = "DERIVED".into();
    }
    let mut zip = zip::ZipWriter::new_append(Cursor::new(root.to_vec())).unwrap();
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    zip.start_file("RedirectionsStream.dat", stored).unwrap();
    zip.write_all(table.to_string().as_bytes()).unwrap();
    let root = zip.finish().unwrap().into_inner();

    let objects = sources
        .iter()
        .enumerate()
        .map(|(id, (path, version, _))| {
            let mut object = cadmpeg_core::json!({
                "id": id, "relativePath": path, "contentType": "f3d", "references": [],
                "lineage": "urn:adsk.wipprod:dm.lineage:SourceKey"
            });
            if let Some(version) = version {
                object["about"] = (*version).into();
            }
            object
        })
        .collect::<Vec<_>>();
    let description = cadmpeg_core::json!({
        "designDescription": { "designGraphs": [{ "rootIds": [], "designObjects": objects }] }
    });
    let member = f3d_with_smbh(&super::synthetic_geometry_smbh());
    let mut members = vec![("root.f3d", &root[..])];
    members.extend(
        sources
            .iter()
            .filter(|(.., held)| *held)
            .map(|(path, ..)| (*path, &member[..])),
    );
    let archive = f3z_archive_with_design_description(
        "root.f3d",
        &members,
        description.to_string().as_bytes(),
    );
    let result = decode(&archive, DecodeDemand::everything());
    let ir = result.ir();
    let [document] = ir
        .design
        .features
        .iter()
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored {
                origin: StoredOrigin::Linked(link),
                ..
            } => link.document.as_ref(),
            _ => None,
        })
        .collect::<Vec<_>>()[..]
    else {
        panic!("one link: {:#?}", ir.design.features);
    };
    let definitions = &ir.model.product_definitions;
    let definition = definitions
        .iter()
        .find(|row| row.id == document.definition)
        .unwrap();
    let (path, read) = match &definition.storage {
        Storage::File { document, .. } => (&document.path, true),
        Storage::External(document) => (&document.path, false),
        Storage::Embedded => panic!("a document: {definition:#?}"),
    };
    let path = path.as_ref().map(|path| path.as_str().to_owned());
    let assumed = F3dLossCode::FeatureDerivedSourceAssumed.kind();
    let named = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == assumed && !loss.message.starts_with("feature "))
        .map(|loss| loss.message.clone())
        .collect();
    (path, read, named, result)
}

#[test]
fn a_derive_links_the_archive_member_with_its_version_or_its_asset() {
    let asset = crate::manifest::GENERATED_ASSET_FOLDER_GUID;
    let by_asset = |path: &str| {
        vec![format!(
            "the archive member {path} is read as the document `{NAME}` that a derive record names (DR-4509)."
        )]
    };
    let one: &[Source] = &[("source.f3d", Some(VERSION), true)];
    let unversioned: &[Source] = &[("source.f3d", None, true)];
    let newer: &[Source] = &[("source.f3d", Some(OTHER_VERSION), true)];
    let absent: &[Source] = &[("source.f3d", Some(VERSION), false)];
    let two: &[Source] = &[
        ("first.f3d", Some(VERSION), true),
        ("second.f3d", Some(VERSION), true),
    ];
    let after_another: &[Source] = &[
        ("another.f3d", Some(OTHER_VERSION), true),
        ("source.f3d", Some(VERSION), true),
    ];
    for (asset, version, sources, path, read, losses) in [
        (
            GUID,
            Some(VERSION),
            one,
            Some("source.f3d"),
            true,
            Vec::new(),
        ),
        (
            GUID,
            Some(VERSION),
            after_another,
            Some("source.f3d"),
            true,
            Vec::new(),
        ),
        (
            GUID,
            Some(VERSION),
            absent,
            Some("source.f3d"),
            false,
            Vec::new(),
        ),
        (
            GUID,
            Some(VERSION),
            two,
            Some("first.f3d"),
            true,
            by_asset("first.f3d"),
        ),
        (
            asset,
            Some(VERSION),
            unversioned,
            Some("source.f3d"),
            true,
            by_asset("source.f3d"),
        ),
        // The member has the asset GUID of the record and another version.
        (asset, Some(VERSION), newer, None, false, Vec::new()),
        (GUID, Some(VERSION), unversioned, None, false, Vec::new()),
        (
            asset,
            None,
            one,
            Some("source.f3d"),
            true,
            by_asset("source.f3d"),
        ),
        (GUID, None, one, None, false, Vec::new()),
        (ZERO_GUID, None, one, None, false, Vec::new()),
    ] {
        let case = format!("{asset} {version:?} {sources:?}");
        let (found, found_read, found_losses, result) =
            source_in_an_archive(&design_of(asset, version), sources);
        assert_eq!(found.as_deref(), path, "{case}");
        assert_eq!(found_read, read, "{case}");
        assert_eq!(found_losses, losses, "{case}");
        let definitions = &result.ir().model.product_definitions;
        let named = definitions
            .iter()
            .filter(|row| row.source_name.as_deref() == Some(NAME))
            .count();
        assert_eq!(named, usize::from(path.is_none()), "{case}");
    }
}
