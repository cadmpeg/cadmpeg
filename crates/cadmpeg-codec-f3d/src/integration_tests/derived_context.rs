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
    f3d_with_identity_xrefs, f3z_archive, f3z_archive_with_design_description, redirections_json,
    XREF_ROLE,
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

/// The decode of an archive with the members `design` and `sources`. The
/// design is the root of the archive, or a component that the root places
/// where `placed` holds.
fn decode_beside(design: &[u8], placed: bool, sources: &[Source]) -> DecodeResult {
    let targets = sources
        .iter()
        .map(|(path, ..)| (*path, "source-role"))
        .collect::<Vec<_>>();
    let mut table: serde_json::Value =
        serde_json::from_str(&redirections_json("design.f3d", &targets)).unwrap();
    for row in table["references"].as_array_mut().into_iter().flatten() {
        row["type"] = "DERIVED".into();
    }
    let mut zip = zip::ZipWriter::new_append(Cursor::new(design.to_vec())).unwrap();
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    zip.start_file("RedirectionsStream.dat", stored).unwrap();
    zip.write_all(table.to_string().as_bytes()).unwrap();
    let design = zip.finish().unwrap().into_inner();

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
    let assembly =
        f3d_with_identity_xrefs("assembly-design", "root.f3d", &[("design.f3d", XREF_ROLE)]);
    let mut members = vec![("design.f3d", &design[..])];
    if placed {
        members.push(("root.f3d", &assembly[..]));
    }
    members.extend(
        sources
            .iter()
            .filter(|(.., held)| *held)
            .map(|(path, ..)| (*path, &member[..])),
    );
    let archive = f3z_archive_with_design_description(
        if placed { "root.f3d" } else { "design.f3d" },
        &members,
        description.to_string().as_bytes(),
    );
    decode(&archive, DecodeDemand::everything())
}

/// The path of the document that the derive of `design` links in the archive
/// of `decode_beside`, whether the decode read it, and the losses that name an
/// archive member or several definitions.
fn source_in_an_archive(
    design: &[u8],
    placed: bool,
    sources: &[Source],
) -> (Option<String>, bool, Vec<String>, DecodeResult) {
    let result = decode_beside(design, placed, sources);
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

/// The loss of the archive member `path` that is read as the document of the
/// derive record because of `reason`.
fn read_as(path: &str, reason: &str) -> String {
    format!("the archive member {path} is read as the document `{NAME}` that a derive record names: {reason} (DR-4509).")
}

/// The loss of the archive member `path` of another version.
fn passed(path: &str) -> String {
    format!("the archive member {path} is not read as the document `{NAME}` that a derive record names: it has the stored asset GUID and another version (DR-4509).")
}

#[test]
fn a_derive_links_the_archive_member_with_its_version_or_its_asset() {
    // The asset GUID of each member.
    let asset = crate::manifest::GENERATED_ASSET_FOLDER_GUID;
    let of = |path, version| (path, version, true);
    let [exact, unversioned, newer] =
        [Some(VERSION), None, Some(OTHER_VERSION)].map(|version| of("source.f3d", version));
    let absent = ("source.f3d", Some(VERSION), false);
    let by_asset = || vec![read_as("source.f3d", "it has the stored asset GUID")];
    let found = Some(("source.f3d", true));
    for (asset, version, sources, member, losses) in [
        (asset, Some(VERSION), vec![exact], found, Vec::new()),
        (ZERO_GUID, Some(VERSION), vec![exact], found, Vec::new()),
        (
            GUID,
            Some(VERSION),
            vec![exact],
            found,
            vec![read_as(
                "source.f3d",
                "it has the stored version and another asset GUID",
            )],
        ),
        (
            asset,
            Some(VERSION),
            vec![of("another.f3d", Some(OTHER_VERSION)), exact],
            found,
            Vec::new(),
        ),
        (
            GUID,
            Some(VERSION),
            vec![absent],
            Some(("source.f3d", false)),
            Vec::new(),
        ),
        (
            asset,
            Some(VERSION),
            vec![
                of("second.f3d", Some(VERSION)),
                of("first.f3d", Some(VERSION)),
            ],
            Some(("first.f3d", true)),
            vec![read_as("first.f3d", "2 members have the stored version")],
        ),
        (
            asset,
            Some(VERSION),
            vec![("another.f3d", Some(VERSION), false), exact],
            found,
            vec![read_as("source.f3d", "2 members have the stored version")],
        ),
        (asset, Some(VERSION), vec![unversioned], found, by_asset()),
        (
            asset,
            Some(VERSION),
            vec![newer],
            None,
            vec![passed("source.f3d")],
        ),
        (GUID, Some(VERSION), vec![newer], None, Vec::new()),
        (GUID, Some(VERSION), vec![unversioned], None, Vec::new()),
        (asset, None, vec![exact], found, by_asset()),
        (asset, None, vec![unversioned], found, by_asset()),
        (asset, None, vec![newer], None, vec![passed("source.f3d")]),
        (
            asset,
            None,
            vec![
                of("another.f3d", Some(OTHER_VERSION)),
                exact,
                of("third.f3d", None),
            ],
            found,
            vec![
                read_as("source.f3d", "2 members have the stored asset GUID"),
                passed("another.f3d"),
            ],
        ),
        (GUID, None, vec![exact], None, Vec::new()),
        (GUID, None, vec![unversioned], None, Vec::new()),
        (ZERO_GUID, None, vec![unversioned], None, Vec::new()),
    ] {
        for placed in [false, true] {
            let case = format!("{asset} {version:?} {sources:?} {placed}");
            let (path, read, found_losses, result) =
                source_in_an_archive(&design_of(asset, version), placed, &sources);
            assert_eq!(path.as_deref().map(|path| (path, read)), member, "{case}");
            assert_eq!(found_losses, losses, "{case}");
            let definitions = &result.ir().model.product_definitions;
            let named = definitions
                .iter()
                .filter(|row| row.source_name.as_deref() == Some(NAME))
                .count();
            assert_eq!(named, usize::from(member.is_none()), "{case}");
        }
    }
}

/// A design whose one timeline item is an `ExternalDerived` record of one body
/// of the document with the asset GUID `asset`.
fn external_derive_of(asset: &str) -> Vec<u8> {
    let element = |body: &mut Vec<u8>, record: u64, type_guid: &str| {
        body.push(1);
        body.extend_from_slice(&record.to_le_bytes());
        body.push(1);
        body.extend_from_slice(&77u64.to_le_bytes());
        body.push(0);
        lp_ascii(body, type_guid);
    };
    let mut body = vec![0; 8];
    body.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
    lp_utf16(&mut body, asset);
    element(&mut body, 3, ROOT_TYPE);
    body.push(0);
    lp_utf16(&mut body, NAME);
    lp_utf16(&mut body, NAME);
    push_reference_u64(&mut body, 479);
    element(&mut body, 275, "D3937028-C20C-4E65-B010-94AD418A5C20");
    body.extend_from_slice(&[0xFF; 4]);
    lp_utf16(&mut body, "ExternalDerived");
    body.extend_from_slice(&[0; 8]);
    lp_utf16(&mut body, "Derived from Source");
    let mut records = RecordArchive::new();
    records.append_unpaired((EXTERNAL_DERIVE_TYPE, 4), RECORD, &body);
    records.finish(&super::synthetic_geometry_smbh(), RECORD)
}

#[test]
fn an_archive_follows_the_external_derive_of_its_root_and_not_of_a_placed_member() {
    let design = external_derive_of(crate::manifest::GENERATED_ASSET_FOLDER_GUID);
    for placed in [false, true] {
        let result = decode_beside(&design, placed, &[("source.f3d", None, true)]);
        let ir = result.ir();
        let links = ir.design.features.iter().filter(|feature| {
            matches!(
                &feature.definition.operation,
                FeatureOperation::Stored {
                    origin: StoredOrigin::Linked(_),
                    ..
                }
            )
        });
        assert_eq!(links.count(), usize::from(!placed));
        let sources = ir.model.product_definitions.iter().filter(|definition| {
            matches!(&definition.storage, Storage::File { document, .. }
                if document.path.as_ref().is_some_and(|path| path.as_str() == "source.f3d"))
        });
        assert_eq!(sources.count(), usize::from(!placed));
    }
}
