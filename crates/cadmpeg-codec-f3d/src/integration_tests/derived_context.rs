// SPDX-License-Identifier: Apache-2.0
//! A derive record as a timeline item, from its stream bytes to the
//! linked feature.

use std::io::{Cursor, Read, Write};

use cadmpeg_core::decode::{DecodeDemand, NativeDemand, Product};
use cadmpeg_ir::annotations::AnnotationKey;
use cadmpeg_ir::design::feature::{FeatureOperation, StoredOrigin};
use cadmpeg_ir::design::selection::{PickContext, Picks};
use cadmpeg_ir::products::Storage;
use cadmpeg_ir::{Codec, DecodeOptions, DecodeResult};

use crate::design::decode::derived_context::tests::{
    component_operation_body, older_component_operation_body, OLDER_COMPONENT_URN,
};
use crate::design::decode::derived_context::CONTEXT_TYPE;
use crate::design::decode::external_derive::EXTERNAL_DERIVE_TYPE;
use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{f3z_archive, redirections_json};
use crate::test_support::record_archive::RecordArchive;
use crate::test_support::{lp_ascii, lp_utf16, push_reference_u64};
use crate::F3dCodec;
use cadmpeg_f3d_native::records::feature::derived_base::{FAMILY, TYPE_GUID};
use cadmpeg_f3d_native::records::feature::derived_context::ZERO_GUID;

const RECORD: u32 = 470;
const GUID: &str = "1111abcd-2222-4333-8444-555555555555";
const NAME: &str = "Source v17";

const ROOT_TYPE: &str = "E03784ED-5E19-4E14-B9F2-3B07017018CD";

/// The frame of a derive record without a scope of the document `name` with
/// the asset GUID `asset`. It has the form for version 1 where it states the
/// version URN `version`, and the form for version 3 where it does not.
fn record(name: &str, asset: &str, version: Option<&str>) -> Vec<u8> {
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
    lp_utf16(&mut body, name);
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
    body
}

/// A design whose timeline items are one derive record for each document of
/// `names`, all with the asset GUID `asset` and the version URN `version`. The
/// base type has the version of their form.
fn design_of_names(names: &[&str], asset: &str, version: Option<&str>) -> Vec<u8> {
    let mut records = RecordArchive::new();
    records.derive(CONTEXT_TYPE, EXTERNAL_DERIVE_TYPE);
    let base = if version.is_some() { 1 } else { 3 };
    records.class(EXTERNAL_DERIVE_TYPE, base, &[]);
    let mut items = Vec::new();
    for (index, name) in (RECORD..).zip(names) {
        records.append_unpaired((CONTEXT_TYPE, 2), index, &record(name, asset, version));
        items.push(index);
    }
    records.finish_items(&super::synthetic_geometry_smbh(), &items)
}

fn design_of(asset: &str, version: Option<&str>) -> Vec<u8> {
    design_of_names(&[NAME], asset, version)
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
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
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
            definition.label.as_deref().unwrap()
        })
        .collect()
}

/// The assumed losses of the derive sources of `result`: of the features, and
/// the others.
fn assumed(result: &DecodeResult) -> (usize, Vec<&str>) {
    let code = F3dLossCode::FeatureDerivedSourceAssumed.kind();
    let losses = result.report().losses.iter();
    let (features, others) = losses
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .partition::<Vec<_>, _>(|message| message.starts_with("feature "));
    (features.len(), others)
}

/// Whether each other loss of `result` names the derive source that keeps its
/// own definition, and whether it names an archive.
fn apart(result: &DecodeResult) -> Vec<bool> {
    let start =
        format!("no other definition is read as the derive source \"{NAME}\", which stays ");
    let (_, others) = assumed(result);
    others
        .iter()
        .map(|loss| {
            assert!(loss.starts_with(&start), "{loss}");
            loss.contains("although a member of the archive can hold it")
        })
        .collect()
}

#[test]
fn a_derive_record_in_the_timeline_links_its_document_alone_and_in_an_archive() {
    let design = design();
    let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
    let everything = DecodeDemand::everything();
    for (bytes, others) in [(&design, vec![false]), (&archive, vec![true])] {
        for demand in [everything, everything.with_native(NativeDemand::None)] {
            let result = decode(bytes, demand);
            assert_eq!(linked(&result), [NAME]);
            assert_eq!(assumed(&result).0, 1);
            assert_eq!(apart(&result), others);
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
            assert_eq!(assumed(&result), (0, Vec::new()));
            let definitions = &result.ir().model.product_definitions;
            assert!(definitions
                .iter()
                .all(|row| !matches!(row.storage, Storage::External(_))));
        }
    }
}

/// `design` with the reference table `table`.
fn with_references(design: Vec<u8>, table: &str) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new_append(Cursor::new(design)).unwrap();
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    zip.start_file("RedirectionsStream.dat", stored).unwrap();
    zip.write_all(table.as_bytes()).unwrap();
    zip.finish().unwrap().into_inner()
}

/// `design` with the Design stream of `other`, and its blob under another name,
/// as the second ones.
fn with_design_stream(design: Vec<u8>, other: &[u8]) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(other)).unwrap();
    let mut zip = zip::ZipWriter::new_append(Cursor::new(design)).unwrap();
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let utf16 = |text: &str| {
        text.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>()
    };
    let (first, second) = (utf16("synthetic"), utf16("secondary"));
    for (from, to) in [
        (
            "Design1/BulkStream.dat",
            "FusionDesignSegmentType2/BulkStream.dat",
        ),
        (
            "Design1/MetaStream.dat",
            "FusionDesignSegmentType2/MetaStream.dat",
        ),
        (
            "Breps.BlobParts/BREP.synthetic.smbh",
            "Breps.BlobParts/BREP.secondary.smbh",
        ),
    ] {
        let mut content = Vec::new();
        let mut entry = source
            .by_name(&format!("FusionAssetName[Active]/{from}"))
            .unwrap();
        entry.read_to_end(&mut content).unwrap();
        while let Some(at) = content.windows(first.len()).position(|text| text == first) {
            content[at..at + second.len()].copy_from_slice(&second);
        }
        zip.start_file(format!("FusionAssetName[Active]/{to}"), stored)
            .unwrap();
        zip.write_all(&content).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// One Design stream stores an `ExternalDerived` record and the other one two
/// `DerivedContext` records with the version URN of the reference of the first
/// one, or with another version.
#[test]
fn the_two_derive_records_of_one_source_version_link_one_external_document() {
    let path = "D:/stored-folder/Bracket.f3d";
    let everything = DecodeDemand::everything();
    for (version, shared) in [(7, true), (8, false)] {
        let version = format!("urn:adsk.wipprod:fs.file:vf.Source?version={version}");
        let older = design_of_names(&[NAME, "Renamed v17"], GUID, Some(&version));
        let bytes = with_design_stream(super::external_derive::body_derive(path), &older);
        for demand in [everything, everything.with_native(NativeDemand::None)] {
            let result = decode(&bytes, demand);
            let ir = result.ir();
            let external = ir
                .model
                .product_definitions
                .iter()
                .filter(|row| matches!(row.storage, Storage::External(_)))
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>();
            let bracket = crate::xref::document_definition_id(path);
            assert!(external.contains(&bracket.as_str()));
            assert_eq!(external.len(), if shared { 1 } else { 2 });
            let linked = ir
                .design
                .features
                .iter()
                .filter_map(|feature| match &feature.definition.operation {
                    FeatureOperation::Stored {
                        origin: StoredOrigin::Linked(link),
                        ..
                    } => Some(link),
                    _ => None,
                })
                .map(
                    |link| match link.source.as_ref().map(|source| &source.picks) {
                        Some(Picks::Named(picks)) => match &picks.as_slice()[0].context {
                            Some(PickContext::Definition(document)) => document,
                            context => panic!("a pick in a document: {context:?}"),
                        },
                        _ => link.document.as_ref().expect("a document"),
                    },
                )
                .filter(|document| document.definition == bracket)
                .count();
            assert_eq!(linked, if shared { 3 } else { 1 });
            let (_, others) = assumed(&result);
            let united = format!(
                "the derive links the external document \"Bracket.f3d\" as the source \"{NAME}\" by its stored version URN alone (DR-4509)."
            );
            let losses = &result.report().losses;
            assert!(losses
                .iter()
                .all(|loss| !loss.message.contains("stored-folder")));
            assert_eq!(others.contains(&united.as_str()), shared);
            assert_eq!(
                others.iter().any(|loss| loss.starts_with("no other")),
                !shared
            );
            let annotations = &result.source_fidelity().annotations;
            let marked = annotations.exactness().keys().map(AnnotationKey::owner);
            let marked = marked.filter(|id| id.contains("derive:document#"));
            assert_eq!(marked.count(), usize::from(!shared));
        }
    }
}

/// The definition that a design references at the version keeps its own name.
#[test]
fn one_of_several_names_of_a_derive_source_is_marked_as_inferred() {
    let version = "urn:adsk.wipprod:fs.file:vf.Key0?version=1";
    let table = redirections_json("root.f3d", &[("child.f3d", "child-role")]);
    let several = design_of_names(&[NAME, "Renamed v17"], GUID, Some(version));
    let equal = design_of_names(&[NAME, NAME], GUID, Some(version));
    let referenced = with_references(several.clone(), &table);
    for (design, expected) in [(several, 1), (equal, 0), (referenced, 0)] {
        let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
        for bytes in [&design, &archive] {
            let result = decode(bytes, DecodeDemand::everything());
            assert_eq!(assumed(&result).0, 2);
            let annotations = &result.source_fidelity().annotations;
            let marked = annotations
                .exactness()
                .iter()
                .filter(|(_, note)| note.fields().contains_key("label"))
                .map(|(key, note)| (key.owner(), note.fields()["label"]))
                .collect::<Vec<_>>();
            assert_eq!(marked.len(), expected);
            for (id, exactness) in marked {
                assert_eq!(exactness, cadmpeg_ir::Exactness::Inferred);
                let mut definitions = result.ir().model.product_definitions.iter();
                let definition = definitions.find(|row| row.id.as_str() == id);
                let name = &definition.expect("the marked definition").label;
                assert_eq!(name.as_deref(), Some(NAME));
            }
        }
    }
}

#[test]
fn a_derive_links_the_external_document_that_its_design_references_at_its_version() {
    // The table states version 1 of the document.
    let table = redirections_json("root.f3d", &[("child.f3d", "child-role")]);
    for (version, referenced) in [(1, true), (2, false)] {
        let version = format!("urn:adsk.wipprod:fs.file:vf.Key0?version={version}");
        let design = with_references(design_of(GUID, Some(&version)), &table);
        let archive = f3z_archive("root.f3d", &[("root.f3d", &design)]);
        for (bytes, in_archive) in [(&design, false), (&archive, true)] {
            let result = decode(bytes, DecodeDemand::everything());
            let ir = result.ir();
            let document =
                ir.design
                    .features
                    .iter()
                    .find_map(|feature| match &feature.definition.operation {
                        FeatureOperation::Stored {
                            origin: StoredOrigin::Linked(link),
                            ..
                        } => link.document.as_ref(),
                        _ => None,
                    });
            let document = document.expect("a link");
            let external = ir
                .model
                .product_definitions
                .iter()
                .filter_map(|definition| match &definition.storage {
                    Storage::External(external) => Some((&definition.id, external)),
                    _ => None,
                })
                .collect::<Vec<_>>();
            assert_eq!(external.len(), if referenced { 1 } else { 2 });
            let (_, linked) = external
                .iter()
                .find(|(id, _)| **id == document.definition)
                .expect("an external document");
            assert_eq!(linked.version.as_ref().unwrap().as_str(), version);
            assert_eq!(linked.path.is_some(), referenced);
            assert_eq!(assumed(&result).0, 1);
            if referenced {
                assert_eq!(
                    assumed(&result).1,
                    [format!(
                        "the derive links the external document \"child.f3d\" as the source \"{NAME}\" by its stored version URN alone (DR-4509)."
                    )]
                );
            } else {
                assert_eq!(apart(&result), [in_archive]);
            }
        }
    }
}

#[test]
fn a_derive_of_components_of_version_3_links_its_document_and_names_what_it_leaves_out() {
    let mut records = RecordArchive::new();
    records.append_unpaired(
        (EXTERNAL_DERIVE_TYPE, 3),
        RECORD,
        &component_operation_body(),
    );
    let design = records.finish(&super::synthetic_geometry_smbh(), RECORD);
    let result = decode(&design, DecodeDemand::everything());
    assert_eq!(linked(&result), [NAME]);
    assert_eq!(assumed(&result).0, 1);
    let messages = |code: F3dLossCode| {
        let losses = result.report().losses.iter();
        losses
            .filter(|loss| loss.code == code.kind())
            .map(|loss| loss.message.as_str())
            .collect::<Vec<_>>()
    };
    let [layout] = messages(F3dLossCode::HistoryExternalDeriveLayoutAssumed)[..] else {
        panic!("one layout loss");
    };
    assert!(layout.contains("design-derived-context#"), "{layout}");
    assert!(layout.contains("DR-4548"), "{layout}");
    let sources = messages(F3dLossCode::FeatureDerivedSourceAssumed);
    assert!(
        sources
            .iter()
            .any(|loss| loss.contains("history.external-derive-layout-assumed")),
        "{sources:?}"
    );
    let omitted = messages(F3dLossCode::FeatureDesignOperandOmitted);
    for named in [
        "the source occurrences and the scopes that insert them",
        "the source components and joints that the derive record lists",
    ] {
        assert!(
            omitted.iter().any(|loss| loss.contains(named)),
            "{omitted:?}"
        );
    }
}

#[test]
fn a_derive_of_components_of_version_1_links_its_document_at_the_stored_version() {
    let mut records = RecordArchive::new();
    records.class("A2052F46-21B4-4AAA-9AF1-C371F0AB6CAB", 4, &[]);
    records.append_unpaired(
        (EXTERNAL_DERIVE_TYPE, 1),
        RECORD,
        &older_component_operation_body(),
    );
    let design = records.finish(&super::synthetic_geometry_smbh(), RECORD);
    let result = decode(&design, DecodeDemand::everything());
    assert_eq!(linked(&result), [NAME]);
    let definitions = result.ir().model.product_definitions.iter();
    let versions = definitions
        .filter_map(|definition| match &definition.storage {
            Storage::External(external) => external.version.as_ref(),
            _ => None,
        })
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .collect::<Vec<_>>();
    assert_eq!(versions, [OLDER_COMPONENT_URN]);
    let losses = result.report().losses.iter();
    let layout = losses
        .filter(|loss| loss.code == F3dLossCode::HistoryExternalDeriveLayoutAssumed.kind())
        .collect::<Vec<_>>();
    assert_eq!(layout.len(), 1);
    assert!(layout[0].message.contains("DR-4764"), "{layout:?}");
    assert_eq!(assumed(&result).0, 1);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(
                feature.definition.operation,
                FeatureOperation::Stored { .. }
            )
        })
        .expect("a stored feature");
    let inferred = result
        .source_fidelity()
        .annotations
        .exactness()
        .iter()
        .find(|(key, _)| key.owner() == feature.id.as_str())
        .is_some_and(|(_, note)| {
            note.fields()
                .iter()
                .any(|(_, exactness)| *exactness == cadmpeg_ir::Exactness::Inferred)
        });
    assert!(inferred);
}

/// The frame body of a derived base scope whose two body references precede a
/// reference to `owner`.
fn derived_base_body(owner: u32) -> Vec<u8> {
    let mut body = vec![0; 8];
    body.push(1);
    body.extend_from_slice(&2u32.to_le_bytes());
    for record in [31, 41] {
        push_reference_u64(&mut body, record);
        body.extend_from_slice(&[0; 4]);
    }
    body.extend_from_slice(&[1, 0, 0, 0, 0]);
    push_reference_u64(&mut body, u64::from(owner));
    body.extend_from_slice(&[0; 4]);
    body
}

/// The decode of a design whose derive record is an `ExternalDerived` or a
/// `DerivedContext` record, with a derived base scope of the type version
/// `version` that names `owner`.
fn owned_derive(context: bool, version: u32, owner: u32) -> DecodeResult {
    let mut records = RecordArchive::new();
    if context {
        records.derive(CONTEXT_TYPE, EXTERNAL_DERIVE_TYPE);
        records.class(EXTERNAL_DERIVE_TYPE, 3, &[]);
        records.append_unpaired((CONTEXT_TYPE, 2), RECORD, &record(NAME, GUID, None));
    } else {
        let body = component_operation_body();
        records.append_unpaired((EXTERNAL_DERIVE_TYPE, 3), RECORD, &body);
    }
    let body = derived_base_body(owner);
    records.append_scope((TYPE_GUID, version), 460, &body, &[31, 41], FAMILY);
    let design = records.finish(&super::synthetic_geometry_smbh(), RECORD);
    decode(&design, DecodeDemand::everything())
}

#[test]
fn a_derive_item_names_the_bodies_of_the_scopes_that_name_its_record() {
    let unread = "the bodies of the derived base scopes that name the derive record";
    let cases = [2, 3, 6, 7, 8, 10].map(|version| (version, RECORD, true));
    let others = [(5, RECORD, false), (9, RECORD, false), (8, 471, false)];
    for context in [false, true] {
        for (version, owner, read) in cases.into_iter().chain(others) {
            let result = owned_derive(context, version, owner);
            let case = format!("{context} {version} {owner}");
            assert_eq!(linked(&result), [NAME], "{case}");
            let losses = &result.report().losses;
            let code = F3dLossCode::FeatureDerivedBaseOwnerAssumed.kind();
            let assumed = losses
                .iter()
                .filter(|loss| loss.code == code)
                .map(|loss| loss.message.as_str())
                .collect::<Vec<_>>();
            assert_eq!(assumed.len(), usize::from(read), "{case}");
            let stated = format!("scopes 460 of type version {version} are read");
            for part in [&stated, "record 470", "second half", "(DR-122)"] {
                assert!(
                    assumed.iter().all(|loss| loss.contains(part)),
                    "{assumed:?}"
                );
            }
            let omitted = losses.iter().any(|loss| loss.message.contains(unread));
            assert_eq!(omitted, read, "{case}");
            let mut features = result.ir().design.features.iter();
            let bodies = features.find_map(|feature| match &feature.definition.operation {
                FeatureOperation::Stored {
                    bodies,
                    origin: StoredOrigin::Linked(_),
                    ..
                } => Some(bodies.clone()),
                _ => None,
            });
            assert_eq!(bodies, Some(read.then(Vec::new)), "{case}");
        }
    }
}
