// SPDX-License-Identifier: Apache-2.0
//! Optional ZIP assets do not own BREP admission or native source replay.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::CodecBackend;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::test_support::zip_fixture::f3d_with_configuration;
use crate::F3dCodec;

fn assert_same_model_and_design(actual: &cadmpeg_ir::CadIr, expected: &cadmpeg_ir::CadIr) {
    let actual = cadmpeg_core::serde_erase::json::to_value(actual).unwrap();
    let expected = cadmpeg_core::serde_erase::json::to_value(expected).unwrap();
    assert_eq!(actual["model"], expected["model"]);
    assert_eq!(actual["design"], expected["design"]);
}

#[test]
fn damaged_first_optional_frame_keeps_detection_and_required_brep_admission() {
    use std::io::{Read as _, Write as _};
    let optional = "FusionAssetName[Active]/Previews/thumbnail.png";
    let original = f3d_with_configuration(&synthetic_geometry_smbh(), optional, b"preview");
    let baseline = super::decode(original.clone());
    let mut source = zip::ZipArchive::new(Cursor::new(original)).unwrap();
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let names = std::iter::once(optional.to_owned())
        .chain(
            source
                .file_names()
                .map(|name| name.expect("entry name"))
                .filter(|name| *name != optional)
                .map(std::borrow::Cow::into_owned),
        )
        .collect::<Vec<_>>();
    for name in names {
        let mut payload = Vec::new();
        source
            .by_name(&name)
            .unwrap()
            .read_to_end(&mut payload)
            .unwrap();
        writer.start_file(name, options).unwrap();
        writer.write_all(&payload).unwrap();
    }
    let mut changed = writer.finish().unwrap().into_inner();
    changed[0] ^= 1;
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&F3dCodec, &changed),
        cadmpeg_ir::Confidence::Medium
    );
    let decoded = super::decode(changed);
    assert_eq!(decoded.ir().geometry, baseline.ir().geometry);
    assert_same_model_and_design(decoded.ir(), baseline.ir());
    super::assert_valid(&decoded);
    assert!(!decoded.report().losses.is_empty());
    assert!(<F3dCodec as CodecBackend>::validate_native(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        decoded.ir(),
        None,
    )
    .unwrap()
    .is_empty());

    let mut unrelated = zip::ZipWriter::new(Cursor::new(Vec::new()));
    unrelated.start_file("notes.txt", options).unwrap();
    unrelated
        .write_all(b"FusionDocType Breps.BlobParts .smbh")
        .unwrap();
    let mut unrelated = unrelated.finish().unwrap().into_inner();
    unrelated[0] ^= 1;
    assert_eq!(
        cadmpeg_test_support::detection::confidence(&F3dCodec, &unrelated),
        cadmpeg_ir::Confidence::No
    );
}

#[derive(Clone, Copy)]
enum Defect {
    Crc,
    Encryption,
    UnsupportedCompression,
    InvalidDeflate,
}

fn damage_entry(bytes: &mut [u8], name: &str, defect: Defect) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let archive = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
    let entry = archive.entry(name).unwrap();
    let central = usize::try_from(entry.central_start).unwrap();
    let local = usize::try_from(entry.header_start).unwrap();
    let payload = usize::try_from(entry.data_start.expect("readable frame")).unwrap();
    match defect {
        Defect::Crc => bytes[payload] ^= 1,
        Defect::Encryption => {
            for offset in [central + 8, local + 6] {
                let flags = View::u16_le_at(bytes, offset).unwrap() | 1;
                bytes[offset..offset + 2].copy_from_slice(&flags.to_le_bytes());
            }
        }
        Defect::UnsupportedCompression | Defect::InvalidDeflate => {
            let method = if matches!(defect, Defect::InvalidDeflate) {
                8_u16
            } else {
                12
            };
            for offset in [central + 10, local + 8] {
                bytes[offset..offset + 2].copy_from_slice(&method.to_le_bytes());
            }
            if matches!(defect, Defect::InvalidDeflate) {
                bytes[payload] = 7;
            }
        }
    }
}

#[test]
fn unreadable_assets_preserve_the_complete_model_and_exact_archive() {
    for name in [
        "FusionAssetName[Active]/Previews/thumbnail.png",
        "FusionAssetName[Active]/Images.BlobParts/image.png",
        "FusionAssetName[Active]/OGS.BlobFolder/cache.dat",
        "Properties.dat",
    ] {
        let original = f3d_with_configuration(&synthetic_geometry_smbh(), name, b"preview");
        let expected = super::decode(original.clone());
        assert_eq!(expected.ir().geometry.bodies.len(), 1);
        for defect in [
            Defect::Crc,
            Defect::Encryption,
            Defect::UnsupportedCompression,
            Defect::InvalidDeflate,
        ] {
            let mut changed = original.clone();
            damage_entry(&mut changed, name, defect);
            let decoded = super::decode(changed.clone());
            assert_eq!(decoded.ir().geometry, expected.ir().geometry);
            assert_same_model_and_design(decoded.ir(), expected.ir());
            super::assert_valid(&decoded);
            assert!(<F3dCodec as CodecBackend>::validate_native(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                decoded.ir(),
                None,
            )
            .unwrap()
            .is_empty());
            // §4: a payload that breaks the ZIP or DEFLATE grammar is
            // unreadable; a payload the decoder has no reading for is
            // undecoded.
            let cause = match defect {
                Defect::Crc | Defect::InvalidDeflate => "decode/record.unreadable",
                Defect::Encryption | Defect::UnsupportedCompression => "decode/record.undecoded",
            };
            let losses: Vec<_> = decoded
                .report()
                .losses
                .iter()
                .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
                .collect();
            assert_eq!(losses.len(), 1, "{losses:?}");
            assert_eq!(losses[0].code.to_string(), cause);
            assert!(losses[0].message.contains(name));
            let stubs = decoded.ir().native_unknowns("f3d").unwrap();
            let stub = stubs
                .iter()
                .find(|stub| losses[0].message.contains(&format!("record={}", stub.id)))
                .expect("the loss names the stub");
            assert!(cadmpeg_ir::products::stated_definitions(
                &decoded.ir().model.product_definitions
            )
            .next()
            .is_none());
            assert!(stub.links.is_empty());
            let retained = decoded
                .source_fidelity()
                .retained_record(stub.id.as_str())
                .expect("the entry's stored bytes are named");
            let start = usize::try_from(retained.offset()).unwrap();
            let end = usize::try_from(retained.end_offset()).unwrap();
            assert_eq!(retained.data(), None);
            assert_eq!(
                retained.sha256(),
                cadmpeg_ir::hash::digest::Sha256Digest::digest(&changed[start..end]).as_str()
            );
            assert!(decoded
                .source_fidelity()
                .retained_records()
                .values()
                .any(|record| record.data() == Some(changed.as_slice())));
            let mut replayed = Vec::new();
            crate::test_support::plan_inherited_write(
                decoded.ir(),
                decoded.source_fidelity(),
                &mut replayed,
            )
            .unwrap();
            assert_eq!(replayed, changed);
        }
    }
}

/// f3d.md §1.2: without a B-rep stream, the document type separates an
/// assembly from a part. An entry that does not open states neither, so the
/// document opens and its missing geometry stays an error.
#[test]
fn an_unopened_document_type_keeps_the_references_and_the_geometry_errors() {
    use crate::loss::F3dLossCode;
    use crate::test_support::assembly_fixture::{
        properties_payload, referencing_f3d_with_properties,
    };
    let original = referencing_f3d_with_properties(Some(&properties_payload(
        br#"{"docstruct":{"type":"assembly-design"}}"#,
    )));
    let expected = super::decode(original.clone());
    for defect in [
        Defect::Crc,
        Defect::Encryption,
        Defect::UnsupportedCompression,
        Defect::InvalidDeflate,
    ] {
        let mut changed = original.clone();
        damage_entry(&mut changed, "Properties.dat", defect);
        let decoded = super::decode(changed);
        assert_same_model_and_design(decoded.ir(), expected.ir());
        let count = |code: F3dLossCode| {
            let losses = &decoded.report().losses;
            losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count()
        };
        assert_eq!(count(F3dLossCode::GeometryNotTransferred), 1);
        assert_eq!(count(F3dLossCode::TopologyNotTransferred), 1);
        assert_eq!(count(F3dLossCode::DocumentTypeAssumed), 1);
        let given_up = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect::<Vec<_>>();
        assert_eq!(given_up.len(), 1, "{given_up:?}");
        assert!(given_up[0].message.contains("Properties.dat"));
    }
}

fn alias_entry(bytes: &mut Vec<u8>, name: &str, alias: &str) {
    assert_eq!(name.len(), alias.len());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let archive = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
    let central = usize::try_from(archive.entry(name).unwrap().central_start).unwrap();
    let field = |offset: usize| usize::from(View::u16_le_at(bytes, central + offset).unwrap());
    let length = 46 + field(28) + field(30) + field(32);
    let mut record = bytes[central..central + length].to_vec();
    record[46..46 + alias.len()].copy_from_slice(alias.as_bytes());
    let eocd = bytes
        .windows(4)
        .rposition(|window| window == b"PK\x05\x06")
        .unwrap();
    let directory_size = View::u32_le_at(bytes, eocd + 12).unwrap();
    let directory_end =
        usize::try_from(View::u32_le_at(bytes, eocd + 16).unwrap() + directory_size).unwrap();
    assert_eq!(directory_end, eocd);
    for offset in [eocd + 8, eocd + 10] {
        let count = View::u16_le_at(bytes, offset).unwrap() + 1;
        bytes[offset..offset + 2].copy_from_slice(&count.to_le_bytes());
    }
    let directory_size = directory_size + u32::try_from(length).unwrap();
    bytes[eocd + 12..eocd + 16].copy_from_slice(&directory_size.to_le_bytes());
    bytes.splice(eocd..eocd, record);
}

#[test]
fn members_recovered_from_local_headers_are_charged() {
    let name = "FusionAssetName[Active]/Previews/thumbnail.png";
    let bytes = f3d_with_configuration(&synthetic_geometry_smbh(), name, b"preview");
    let cut = cadmpeg_test_support::zip_fixture::local_members(&bytes).to_vec();
    let recovered = super::decode(cut);
    assert_same_model_and_design(recovered.ir(), super::decode(bytes).ir());
    assert!(recovered
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == crate::loss::F3dLossCode::ContainerDirectoryRecovered.kind() }));
}

/// §3.3: a part is given up once. Two directory entries that name one stored
/// span that does not open make one stub and one `record.unreadable`.
#[test]
fn two_entries_that_name_one_unreadable_span_are_given_up_once() {
    let name = "FusionAssetName[Active]/Previews/thumbnail.png";
    let alias = "FusionAssetName[Active]/Previews/thumbnail.pnG";
    let mut changed = f3d_with_configuration(&synthetic_geometry_smbh(), name, b"preview");
    damage_entry(&mut changed, name, Defect::Crc);
    alias_entry(&mut changed, name, alias);
    let decoded = super::decode(changed);
    let losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "decode/record.unreadable")
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one record.unreadable loss: {losses:?}");
    };
    let stubs = decoded.ir().native_unknowns("f3d").unwrap();
    let named = stubs
        .iter()
        .filter(|stub| loss.message.contains(&format!("record={}", stub.id)))
        .collect::<Vec<_>>();
    let [stub] = named.as_slice() else {
        panic!("one stub named by the loss: {named:?}");
    };
    assert!(decoded
        .source_fidelity()
        .retained_record(stub.id.as_str())
        .is_some());
    super::assert_valid(&decoded);
}

#[test]
fn an_unreadable_asset_beside_a_stored_frame_root_links_to_the_source_root_definition() {
    let name = "FusionAssetName[Active]/Previews/thumbnail.png";
    let (bulk, meta) = crate::test_support::component_design::nested_local_component_design(&[]);
    let original = crate::test_support::body_map_fixture::f3d_with_breps_design_and_assets(
        &[("BREP.module.smbh", &synthetic_geometry_smbh())],
        &bulk,
        &meta,
        &[(name, b"preview")],
    );
    let expected = super::decode(original.clone());
    // §8.1: the root component is the root definition, and the stored-frame
    // occurrence of the other body-owning definition sits in it.
    let model = &expected.ir().model;
    let root = model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("a root definition");
    let source_root = root.id.as_str().to_owned();
    let stored = root
        .occurrences
        .iter()
        .filter_map(|id| {
            model
                .occurrences
                .iter()
                .find(|occurrence| &occurrence.id == id)
        })
        .filter(|occurrence| crate::design::components::is_stored_frame_occurrence(occurrence))
        .map(|occurrence| occurrence.prototype.as_str().to_owned())
        .collect::<Vec<_>>();
    let Ok([stored_root]) = <[String; 1]>::try_from(stored) else {
        panic!("one stored-frame occurrence: {:?}", model.occurrences);
    };
    assert_ne!(source_root, stored_root, "two root definitions");

    let mut changed = original;
    damage_entry(&mut changed, name, Defect::Crc);
    let decoded = super::decode(changed);
    assert_same_model_and_design(decoded.ir(), expected.ir());
    let losses = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "decode/record.unreadable")
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one record.unreadable loss: {losses:?}");
    };
    let stubs = decoded.ir().native_unknowns("f3d").unwrap();
    let stub = stubs
        .iter()
        .find(|stub| loss.message.contains(&format!("record={}", stub.id)))
        .expect("the loss names the stub");
    let links = stub
        .links
        .iter()
        .map(cadmpeg_ir::ids::Identity::as_str)
        .collect::<Vec<_>>();
    assert_eq!(links, [source_root.as_str()]);
    super::assert_valid(&decoded);
}

#[test]
fn a_brep_payload_that_does_not_open_is_given_up_alone() {
    use std::io::Write as _;
    let kept = "FusionAssetName[Active]/Breps.BlobParts/BREP.kept.smbh";
    let name = "FusionAssetName[Active]/Breps.BlobParts/BREP.lost.smbh";
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut writer, stored);
    for entry in [kept, name] {
        writer.start_file(entry, stored).unwrap();
        writer.write_all(&synthetic_geometry_smbh()).unwrap();
    }
    let original = writer.finish().unwrap().into_inner();
    let intact = super::decode(original.clone());
    assert_eq!(intact.ir().geometry.bodies.len(), 2);
    let mut damaged = [
        (Defect::Crc, "decode/record.unreadable"),
        (Defect::Encryption, "decode/record.undecoded"),
        (Defect::UnsupportedCompression, "decode/record.undecoded"),
        (Defect::InvalidDeflate, "decode/record.unreadable"),
    ]
    .map(|(defect, cause)| {
        let mut changed = original.clone();
        damage_entry(&mut changed, name, defect);
        (changed, cause)
    })
    .to_vec();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, root) = DecodeContext::from_root_bytes(&original, &arena, &policy).unwrap();
    let archive = cadmpeg_container::ArchiveSnapshot::new(&ctx, root).unwrap();
    let payload = usize::try_from(archive.entry(name).unwrap().data_start.unwrap()).unwrap();
    damaged.push((original[..=payload].to_vec(), "decode/record.unreadable"));
    for (changed, cause) in damaged {
        let decoded = super::decode(changed.clone());
        let [body] = decoded.ir().geometry.bodies.as_slice() else {
            panic!("one body: {:?}", decoded.ir().geometry.bodies);
        };
        assert!(intact.ir().geometry.bodies.contains(body));
        let losses = decoded
            .report()
            .losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect::<Vec<_>>();
        let [loss] = losses.as_slice() else {
            panic!("one give-up: {losses:?}");
        };
        assert_eq!(loss.code.to_string(), cause);
        assert!(loss.message.contains(name));
        let strict = DecodeOptions {
            strictness: cadmpeg_ir::report::strictness::Strictness {
                pinned: true,
                ..Default::default()
            },
            ..DecodeOptions::default()
        };
        assert_eq!(
            F3dCodec.decode(&mut Cursor::new(changed), &strict).is_err(),
            cause == "decode/record.unreadable"
        );
    }
}

#[test]
fn optional_asset_past_the_per_expansion_allowance_is_given_up_alone() {
    let bytes = optional_deflated_preview();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = 1;
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).unwrap();
    let [given_up] = scan.given_up.as_slice() else {
        panic!("one given-up part");
    };
    let loss = given_up.loss();
    // §4: a decoder bound refuses the entry, so the give-up is undecoded.
    assert_eq!(loss.code.to_string(), "decode/record.undecoded");
    assert!(loss
        .message
        .contains("FusionAssetName[Active]/Previews/thumbnail.png"));
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn a_required_entry_past_the_per_expansion_allowance_is_given_up_alone() {
    let smbh = synthetic_geometry_smbh();
    let bytes = crate::test_support::zip_fixture::f3d_with_deflated_smbh(&smbh);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_per_expand = u64::try_from(smbh.len() - 1).unwrap();
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let scan = crate::container::scan(&ctx, root).expect("a Part refusal refuses no file");
    let [given_up] = scan.given_up.as_slice() else {
        panic!("one given-up part");
    };
    let loss = given_up.loss();
    assert_eq!(loss.code.to_string(), "decode/record.undecoded");
    assert!(loss
        .message
        .contains("FusionAssetName[Active]/Breps.BlobParts/Body1.smbh"));
    assert!(scan.breps.is_empty());
    assert!(ctx.resource_refusal().is_none());
}

#[test]
fn optional_asset_past_the_session_allowance_refuses_the_session() {
    let bytes = optional_deflated_preview();
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_decompressed_bytes_total = 1;
    let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let error = crate::container::scan(&ctx, root)
        .err()
        .expect("the session allowance refuses");
    assert!(matches!(
        error,
        CodecError::ResourceLimit(cadmpeg_core::decode::ResourceLimit {
            scope: cadmpeg_core::decode::LimitScope::Session,
            ..
        })
    ));
}

fn optional_deflated_preview() -> Vec<u8> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut writer, stored);
    writer
        .start_file("FusionAssetName[Active]/Breps.BlobParts/Body1.smbh", stored)
        .unwrap();
    writer.write_all(&synthetic_geometry_smbh()).unwrap();
    writer
        .start_file(
            "FusionAssetName[Active]/Previews/thumbnail.png",
            cadmpeg_container::member_options(zip::CompressionMethod::Deflated),
        )
        .unwrap();
    writer.write_all(b"preview").unwrap();
    writer.finish().unwrap().into_inner()
}
