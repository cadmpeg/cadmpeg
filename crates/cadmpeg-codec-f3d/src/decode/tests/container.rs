// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_core::container::ContainerRole;

use std::io::{Cursor, Write};

use cadmpeg_core::decode::ArenaClass;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::report::loss::LossKind;
use zip::CompressionMethod;

use crate::loss::F3dLossCode;
use crate::test_support::assembly_fixture::{
    f3d_with_text_brep, f3d_with_text_brep_stream, f3d_without_brep,
    synthetic_ambiguous_multi_brep_f3d,
};
use crate::test_support::manifest_fixture::write_synthetic_manifests;
use crate::test_support::smbh_header_fixture::synthetic_smbh;
use crate::F3dCodec;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

/// A document with no ASM BREP stream has no selected stream, so the geometry
/// and topology losses must not name a decode failure of one. Stating a cause
/// that was never reached misreports which carrier is missing.
#[test]
fn brep_less_part_reports_an_absent_stream_not_a_failed_decode() {
    let archive = f3d_without_brep("part-design", "part.f3d", &[]);
    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    let message = |code: LossKind| {
        let loss = decoded
            .report()
            .losses
            .iter()
            .find(|loss| loss.code == code)
            .unwrap_or_else(|| panic!("{code:?} not reported: {:?}", decoded.report().losses));
        loss.message.clone()
    };

    let geometry = message(F3dLossCode::GeometryNotTransferred.kind());
    assert!(
        geometry.contains("declares no ASM BREP stream"),
        "geometry loss must state the absent stream: {geometry}"
    );
    assert!(
        !geometry.contains("selected stream"),
        "no stream was selected, so none can have failed to decode: {geometry}"
    );

    let topology = message(F3dLossCode::TopologyNotTransferred.kind());
    assert!(
        topology.contains("declares no ASM BREP stream"),
        "topology loss must state the absent stream: {topology}"
    );

    assert_eq!(
        message(F3dLossCode::MissingGeometryStream.kind()),
        "no ASM BREP stream (.smb/.smbh) was found in the container"
    );

    // The decode ran; advising the reader to run it is container-only advice.
    assert!(
        !decoded
            .report()
            .notes
            .iter()
            .any(|note| note.starts_with("container-level inspection only")),
        "full decode must not carry container-only advice: {:?}",
        decoded.report().notes
    );
}

/// A document whose only geometry carrier uses the text encoding does declare a
/// carrier. Reporting an absent stream names the wrong gap: the geometry is in
/// the archive and its encoding is not read. The two statements send a reader to
/// A geometry-less text carrier is reported as a carrier whose decode
/// produced nothing, not as an absent stream.
#[test]
fn a_text_only_carrier_without_geometry_is_reported_as_empty_not_absent() {
    let archive = f3d_with_text_brep(&[
        "FusionAssetName[Active]/Breps.BlobParts/BREP0.sat",
        "FusionAssetName[Active]/Breps.BlobParts/BREP1.sat",
    ]);
    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive.clone()), &DecodeOptions::default())
        .unwrap();
    assert_eq!(source_image_marks(&decoded), [ArenaClass::Model]);
    let container_only = F3dCodec
        .decode(
            &mut Cursor::new(archive),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    assert_eq!(source_image_marks(&container_only), [ArenaClass::Model]);
    let message = |code: LossKind| {
        let loss = decoded
            .report()
            .losses
            .iter()
            .find(|loss| loss.code == code)
            .unwrap_or_else(|| panic!("{code:?} not reported: {:?}", decoded.report().losses));
        loss.message.clone()
    };

    let geometry = message(F3dLossCode::GeometryNotTransferred.kind());
    assert!(
        geometry.contains("text-encoded ASM stream(s)") && geometry.contains("BREP0.sat"),
        "geometry loss must name the empty text carrier: {geometry}"
    );
    assert!(
        !geometry.contains("declares no ASM BREP stream"),
        "a text carrier is a declared carrier: {geometry}"
    );

    let topology = message(F3dLossCode::TopologyNotTransferred.kind());
    assert!(
        topology.contains("text-encoded"),
        "topology loss must name the encoding: {topology}"
    );

    assert_eq!(
        message(F3dLossCode::MissingGeometryStream.kind()),
        "2 ASM BREP stream(s) are present in the text encoding (.sat/.smt) and produced no \
         geometry; no binary stream (.smb/.smbh) was found"
    );
}

/// A text carrier with a complete solid decodes through the shared B-rep
/// path: the loopless closed sphere face reaches the model arenas with its
/// radius in millimetres per the stream's unit rule.
#[test]
fn a_text_carrier_with_geometry_decodes_through_the_shared_brep_path() {
    let mut text = String::new();
    text.push_str("23200 0 2 2 \n");
    text.push_str("16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n");
    text.push_str("1 9.999999999999999547e-07 1.000000000000000036e-10 \n");
    text.push_str("asmheader $-1 -1 @13 232.4.0.65535 #\n");
    text.push_str("body $-1 -1 $-1 $2 $-1 $-1 #\n");
    text.push_str("lump $-1 -1 $-1 $-1 $3 $1 #\n");
    text.push_str("shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n");
    text.push_str("face $-1 -1 $-1 $-1 $-1 $3 $-1 $5 forward single #\n");
    text.push_str("sphere-surface $-1 -1 $-1 0 0 0 25 1 0 0 0 0 1 forward_v I I I I #\n");
    text.push_str("End-of-ASM-data\n");

    let base = f3d_without_brep("part-design", "part.f3d", &[]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut source = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    for i in 0..source.len() {
        let mut entry = source.by_index(i).unwrap();
        let name = entry.name().expect("entry name").into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.start_file("FusionAssetName[Active]/Breps.BlobParts/BREP0.sat", stored)
        .unwrap();
    zip.write_all(text.as_bytes()).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    let kernel = decoded
        .report()
        .dialects()
        .as_ref()
        .expect("the report is classified")
        .iter()
        .find(|matched| matched.format() == "acis")
        .expect("text carrier has a shared kernel identity");
    assert_eq!(kernel.dialect().as_str(), "acis:text-asm");
    assert_eq!(
        kernel.declared()["carrier"],
        "FusionAssetName[Active]/Breps.BlobParts/BREP0.sat"
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
    assert_eq!(decoded.ir().geometry.surfaces.len(), 1);
    let surface = &decoded.ir().geometry.surfaces[0];
    let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface.geometry.solved() else {
        panic!("sphere carrier expected, got {:?}", surface.geometry);
    };
    let radius = sphere_surface.radius().get();
    // 25 stream units at scale 1 (millimetres per unit) are 25 mm.
    assert!((radius - 25.0).abs() < 1.0e-9);
}

/// Several BREP streams with no Design body map leave the selection ambiguous.
/// The streams are present, so a note claiming none was found is false; the
/// finding is that none of them is identified as the document's geometry.
#[test]
fn ambiguous_brep_selection_reports_the_streams_that_are_present() {
    let archive = synthetic_ambiguous_multi_brep_f3d();
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(archive),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let message = |code: LossKind| {
        let loss = decoded
            .report()
            .losses
            .iter()
            .find(|loss| loss.code == code)
            .unwrap_or_else(|| panic!("{code:?} not reported: {:?}", decoded.report().losses));
        loss.message.clone()
    };

    assert_eq!(
        message(F3dLossCode::MissingGeometryStream.kind()),
        "2 ASM BREP stream(s) are present, but none of them was selected as the document's \
         geometry stream"
    );
    let geometry = message(F3dLossCode::GeometryNotTransferred.kind());
    assert!(
        geometry.contains("2 BREP stream(s) were located") && geometry.contains("ambiguous"),
        "geometry loss must state the ambiguous selection: {geometry}"
    );
    assert!(
        !geometry.contains("selected stream"),
        "no stream was selected: {geometry}"
    );
}

#[test]
fn corrupt_kernel_carrier_is_reported_beside_valid_kernel_layer() {
    let base = f3d_without_brep("part-design", "part.f3d", &[]);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut source = zip::ZipArchive::new(Cursor::new(base)).unwrap();
    for index in 0..source.len() {
        let mut entry = source.by_index(index).unwrap();
        let name = entry.name().expect("entry name").into_owned();
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes).unwrap();
        zip.start_file(name, stored).unwrap();
        zip.write_all(&bytes).unwrap();
    }
    let valid_path = "FusionAssetName[Active]/Breps.BlobParts/BREP.valid.smb";
    zip.start_file(valid_path, stored).unwrap();
    zip.write_all(&synthetic_smbh()).unwrap();
    let corrupt_path = "FusionAssetName[Active]/Breps.BlobParts/BREP.corrupt.smb";
    zip.start_file(corrupt_path, stored).unwrap();
    zip.write_all(b"not an ACIS kernel stream").unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let inspected = F3dCodec
        .inspect(
            &mut Cursor::new(archive.clone()),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .unwrap();
    assert!(inspected.losses.iter().any(|loss| {
        loss.code == crate::loss::F3dLossCode::KernelCarrierUnparseable.kind()
            && loss.message.contains(corrupt_path)
    }));

    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(archive),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();

    let kernel_layers = decoded
        .report()
        .dialects()
        .as_ref()
        .expect("the report is classified")
        .iter()
        .filter(|matched| matched.format() == "acis")
        .collect::<Vec<_>>();
    assert_eq!(kernel_layers.len(), 2);
    assert_eq!(kernel_layers[0].declared()["carrier"], valid_path);
    assert_eq!(kernel_layers[0].instance(), Some(valid_path));
    assert_eq!(kernel_layers[1].dialect().as_str(), "acis:unknown");
    assert_eq!(kernel_layers[1].declared()["carrier"], corrupt_path);
    assert_eq!(kernel_layers[1].instance(), Some(corrupt_path));
    let loss = decoded
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == F3dLossCode::KernelCarrierUnparseable.kind())
        .expect("the corrupt carrier is visible as a loss");
    assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
    assert!(loss.message.contains(corrupt_path), "{}", loss.message);
}

/// The text encoding of an ASM stream carries the same entity model as the
/// binary one, so its archive members are geometry carriers and must classify as
/// such. Leaving them unclassified is what let the report state that a document
/// holding one declares no carrier at all.
#[test]
fn text_encoded_asm_members_classify_as_geometry_carriers() {
    for name in [
        "Fusion[Active]/Breps.BlobParts/BREP0.sat",
        "Fusion[Active]/Breps.BlobParts/BREP1.SAT",
        "probe/body.smt",
    ] {
        assert_eq!(
            crate::container::classify(name),
            ContainerRole::BrepText,
            "{name} must classify as a text-encoded BREP carrier"
        );
    }
    assert_eq!(
        crate::container::classify("a/b.smb"),
        ContainerRole::BrepSmb
    );
    assert_eq!(
        crate::container::classify("a/b.smbh"),
        ContainerRole::BrepSmbh
    );
}

#[test]
fn docstruct_metadata_distinguishes_absent_and_empty_subtype() {
    for (properties, expected_subtype) in [
        (
            r#"{"docstruct":{"version":"1.0.0","type":"part-design","attributes":{}}}"#,
            None,
        ),
        (
            r#"{"docstruct":{"version":"1.0.0","type":"part-design","subtype":"","attributes":{}}}"#,
            Some(""),
        ),
        (
            r#"{"docstruct":{"version":"1.0.0","type":"part-design","subtype":"part-standard","attributes":{}}}"#,
            Some("part-standard"),
        ),
    ] {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
        write_synthetic_manifests(&mut zip, stored);
        zip.start_file("Properties.dat", stored).unwrap();
        zip.write_all(&u32::try_from(properties.len()).unwrap().to_le_bytes())
            .unwrap();
        zip.write_all(properties.as_bytes()).unwrap();
        let archive = zip.finish().unwrap().into_inner();
        for depth in [
            cadmpeg_core::decode::DecodeDepth::Design,
            cadmpeg_core::decode::DecodeDepth::Container,
        ] {
            let decoded = F3dCodec
                .decode(
                    &mut Cursor::new(&archive),
                    &DecodeOptions {
                        demand: depth.into(),
                        ..DecodeOptions::default()
                    },
                )
                .unwrap();
            let attributes = &decoded.ir().source.as_ref().unwrap().attributes;
            assert_eq!(
                attributes.get("docstruct_type").map(String::as_str),
                Some("part-design")
            );
            assert_eq!(
                attributes.get("docstruct_subtype").map(String::as_str),
                expected_subtype
            );
        }
    }
}

#[test]
fn decoded_text_brep_facts_keep_text_dialects_and_exclude_binary_routes() {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let prefix = concat!(
        "21800 0 2 3\n",
        "16 Autodesk Neutron 23 ASM 218.0.1.400 Unknown 9 Synthetic\n",
        "1 0.000001 0.0000000001\n",
        "asmheader $-1 -1 @11 218.0.1.400 #\n",
        "body $-1 -1 $-1 $2 $-1 $-1 #\n",
        "lump $-1 -1 $-1 $-1 $3 $1 #\n",
        "shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n",
        "face $-1 -1 $-1 $-1 $-1 $3 $-1 $5 forward single #\n",
        "sphere-surface $-1 -1 $-1 0 0 0 25 1 0 0 0 0 1 forward_v I I I I #\n",
    );
    for (terminator, expected) in [
        ("End-of-ASM-data", "acis:text-asm"),
        ("End-of-ACIS-data", "acis:text-acis"),
    ] {
        let text = format!("{prefix}{terminator}\n");
        let bytes = f3d_with_text_brep_stream(
            &["FusionAssetName[Active]/Breps.BlobParts/BREP0.sat"],
            text.as_bytes(),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let mut scan = crate::container::scan(&ctx, root).unwrap();
        assert_eq!(scan.text_breps.len(), 1);
        let expected_terminator = if terminator == "End-of-ASM-data" {
            cadmpeg_asm::kernel_header::KernelFamily::Asm
        } else {
            cadmpeg_asm::kernel_header::KernelFamily::Acis
        };
        assert!(matches!(
            scan.text_breps.get("FusionAssetName[Active]/Breps.BlobParts/BREP0.sat"),
            Some(crate::container::TextBrepFraming::Parsed(stream))
                if stream.terminator == expected_terminator
        ));
        let mut given_up = Vec::new();
        let (facts, brep, _) = crate::decode::try_decode_text_model(&ctx, &scan, &mut given_up)
            .unwrap()
            .expect("text sphere supplies model geometry");
        assert!(given_up.is_empty());
        assert_eq!(brep.asm.faces.len(), 1);
        let framing = facts.kernel.as_ref().unwrap();
        let crate::container::KernelFraming::Text { header, .. } = framing else {
            panic!("text model facts must not fabricate binary framing")
        };
        assert!(header.has_history_partition());
        let matched = cadmpeg_asm::dialect::classify(framing.as_header_ref());
        assert_eq!(matched.dialect().as_str(), expected);
        assert!(!matched
            .declared()
            .contains_key(cadmpeg_asm::dialect::DECLARED_REFERENCE_WIDTH));
        assert!(crate::decode::try_decode_brep(&ctx, &scan, &facts, None)
            .unwrap()
            .0
            .is_err_and(|failure| matches!(failure, crate::decode::BrepFailure::Text)));
        scan.breps.push(facts);
        assert_eq!(crate::container::history_breps(&scan).count(), 0);
    }
}

#[test]
fn a_malformed_text_brep_entry_is_given_up_alone() {
    use cadmpeg_ir::unknown::part::Cause;

    let folder = "FusionAssetName[Active]/Breps.BlobParts";
    let damaged = format!("{folder}/BREP0.sat");
    let head = format!("part archive-entry \"{damaged}\" ");
    let only = f3d_with_text_brep_stream(&[&damaged], b"invalid SAT stream");
    let decoded = crate::test_support::native_fixture::decode_full(&only);
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (Cause::Unreadable, &head),
        "",
    );
    assert!(decoded.ir().geometry.bodies.is_empty());

    let sphere = concat!(
        "21800 0 2 3\n",
        "16 Autodesk Neutron 23 ASM 218.0.1.400 Unknown 9 Synthetic\n",
        "1 0.000001 0.0000000001\n",
        "asmheader $-1 -1 @11 218.0.1.400 #\n",
        "body $-1 -1 $-1 $2 $-1 $-1 #\n",
        "lump $-1 -1 $-1 $-1 $3 $1 #\n",
        "shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n",
        "face $-1 -1 $-1 $-1 $-1 $3 $-1 $5 forward single #\n",
        "sphere-surface $-1 -1 $-1 0 0 0 25 1 0 0 0 0 1 forward_v I I I I #\n",
        "End-of-ASM-data\n",
    );
    let stored = cadmpeg_container::member_options(CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    for (name, bytes) in [
        (damaged.clone(), &b"invalid SAT stream"[..]),
        (format!("{folder}/BREP1.sat"), sphere.as_bytes()),
    ] {
        zip.start_file(name, stored).unwrap();
        zip.write_all(bytes).unwrap();
    }
    let beside = zip.finish().unwrap().into_inner();
    let decoded = crate::test_support::native_fixture::decode_full(&beside);
    crate::test_support::charged_part(
        decoded.ir(),
        &decoded.report().losses,
        (Cause::Unreadable, &head),
        "",
    );
    assert_eq!(decoded.ir().geometry.faces.len(), 1);
}

#[test]
fn a_zero_pair_body_map_classifies_the_blob_it_names_and_selects_no_body() {
    use crate::test_support::body_map_fixture::{
        f3d_with_model_breps_and_zero_pair_carrier, ModelBlob,
    };
    let model = synthetic_smbh();
    let blobs = [ModelBlob {
        basename: "BREP.model.smbh",
        smbh: &model,
        selector: 0,
    }];
    let selected = |blobs: &[ModelBlob<'_>], basename: &str, extra: &[(&str, &[u8])]| {
        let archive = f3d_with_model_breps_and_zero_pair_carrier(blobs, basename, extra);
        crate::test_support::zip_fixture::with_scan(&archive, |scan| {
            crate::design::decode::body::design_model_selection(scan)
                .map(|selection| (selection.blob_names, selection.explicitly_empty))
                .map_err(|error| error.to_string())
        })
    };
    let model_only = Ok((vec!["BREP.model.smbh".to_string()], false));
    let unclassified = "do not classify every binary BREP entry exactly once";
    let other: &[u8] = &[0; 16];

    // The archive holds the named blob: the carrier classifies it.
    assert_eq!(
        selected(&blobs, "BREP.other.smbh", &[("BREP.other.smbh", other)]),
        model_only
    );
    // The archive holds no blob of that basename.
    assert_eq!(selected(&blobs, "BREP.other.smbh", &[]), model_only);
    // The carrier names the blob a populated map names.
    assert_eq!(selected(&blobs, "BREP.model.smbh", &[]), model_only);
    // A blob no carrier names stays unclassified.
    assert!(
        selected(&blobs, "BREP.other.smbh", &[("BREP.third.smbh", other)])
            .unwrap_err()
            .contains(unclassified)
    );
    // A zero-pair carrier names a `.smbh` basename: a `.smb` name is no carrier.
    assert!(
        selected(&blobs, "BREP.other.smb", &[("BREP.other.smb", other)])
            .unwrap_err()
            .contains(unclassified)
    );
    // Zero-pair carriers alone state no map: every archive blob is a model blob.
    assert_eq!(
        selected(&[], "BREP.other.smbh", &[("BREP.other.smbh", other)]),
        Ok((vec!["BREP.other.smbh".to_string()], false))
    );
}

#[test]
fn empty_model_maps_do_not_decode_or_blame_a_sketch_snapshot() {
    let snapshot = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let archive = crate::test_support::body_map_fixture::f3d_with_empty_model_maps(&snapshot, &[]);
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        let selection = crate::design::decode::body::design_model_selection(scan).unwrap();
        assert!(selection.explicitly_empty);
        assert!(selection.blob_names.is_empty());
    });
    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::EmptyDesign.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != F3dLossCode::GeometryNotTransferred.kind()));
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| !loss.message.contains("not a decodable BinaryFile")
            && loss.code != F3dLossCode::MissingGeometryStream.kind()));
}

#[test]
fn model_brep_reports_distinguish_failed_and_successful_empty_decodes() {
    use crate::test_support::smbh_header_fixture::smbh_header_prefix;
    use crate::test_support::tokens_fixture::{push_u8_string, t_end, t_ident};

    let mut empty = smbh_header_prefix();
    t_ident(&mut empty, "asmheader");
    push_u8_string(&mut empty, "231.6.3.65535");
    t_end(&mut empty);
    t_ident(&mut empty, "delta_state");
    empty.extend_from_slice(&[0; 16]);
    for (stream, expected) in [
        (b"invalid header".to_vec(), "not a decodable BinaryFile"),
        (empty, "decoded successfully"),
    ] {
        let archive = crate::test_support::zip_fixture::f3d_with_smbh(&stream);
        let decoded = F3dCodec
            .decode(&mut Cursor::new(archive), &DecodeOptions::default())
            .unwrap();
        let losses = &decoded.report().losses;
        let geometry = losses
            .iter()
            .find(|loss| loss.code == F3dLossCode::GeometryNotTransferred.kind())
            .unwrap();
        assert!(geometry.message.contains(expected), "{}", geometry.message);
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::TopologyNotTransferred.kind()));
        assert!(losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::MissingGeometryStream.kind()));
    }
}

/// A Design stream whose only records are a parameter scope of a native
/// feature name, an owned parameter, its owner and its companion, under
/// explicitly empty model-body maps, is an empty design.
#[test]
fn a_parameter_only_design_stream_decodes_as_an_empty_design() {
    let snapshot = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let archive = crate::test_support::body_map_fixture::f3d_with_empty_model_maps_and_parameters(
        &snapshot,
        &[],
    );
    let decoded = F3dCodec
        .decode(&mut Cursor::new(archive), &DecodeOptions::default())
        .unwrap();
    let native = crate::test_support::native_fixture::f3d_native(decoded.ir());
    assert_eq!(native.design_parameter_scopes.len(), 1);
    assert_eq!(native.design_parameters.len(), 1);
    assert_eq!(native.design_parameter_owners.len(), 1);
    assert_eq!(native.design_parameter_companions.len(), 1);
    assert!(native.design_feature_timelines.is_empty());
    assert_eq!(native.geometry_record_count(), 0);
    let codes: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect();
    assert!(
        codes.contains(&F3dLossCode::EmptyDesign.kind()),
        "{codes:?}"
    );
    for absent in [
        F3dLossCode::GeometryNotTransferred.kind(),
        F3dLossCode::TopologyNotTransferred.kind(),
        F3dLossCode::DesignRecordsUntransferred.kind(),
        cadmpeg_ir::unknown::part::record_unreadable_kind(),
    ] {
        assert!(!codes.contains(&absent), "{absent:?}: {codes:?}");
    }
    assert!(decoded.report().geometry_transferred());
}

/// The final byte of the compact owner trailer has no known meaning. The owner
/// still binds its parameter, companion and scope.
#[test]
fn a_flagged_parameter_owner_binds_its_parameter_with_a_loss() {
    let snapshot = crate::test_support::smbh_geometry_fixture::synthetic_wire_body_smbh();
    let decode = |archive| {
        F3dCodec
            .decode(&mut Cursor::new(archive), &DecodeOptions::default())
            .unwrap()
    };
    let flagged = decode(
        crate::test_support::body_map_fixture::f3d_with_a_flagged_parameter_owner(&snapshot),
    );
    let plain = decode(
        crate::test_support::body_map_fixture::f3d_with_empty_model_maps_and_parameters(
            &snapshot,
            &[],
        ),
    );
    let charged = |decoded: &cadmpeg_ir::codec::DecodeResult| {
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::ParameterOwnerTrailerFlagUninterpreted.kind())
            .map(|loss| loss.message.clone())
            .collect::<Vec<_>>()
    };
    assert!(charged(&plain).is_empty());
    let [message] = charged(&flagged)
        .try_into()
        .expect("one flagged-owner loss");
    assert!(message.starts_with("1 decoded parameter owner(s) in "));
    let native = crate::test_support::native_fixture::f3d_native(flagged.ir());
    let [owner] = native.design_parameter_owners.as_slice() else {
        panic!("the flagged owner is read");
    };
    assert_eq!(owner.record_index(), 1200);
    assert_eq!(owner.scope_record_index(), 1100);
    assert_eq!(owner.parameter_record_index(), 1201);
    assert_eq!(owner.companion_record_index(), 1202);
    assert_eq!(native.design_parameters.len(), 1);
    assert_eq!(native.design_parameter_companions.len(), 1);
}

fn source_image_marks(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<ArenaClass> {
    let decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded.clone());
    let fidelity = decoded.source_fidelity();
    let marks = fidelity
        .retained_record(crate::ids::FILE_SOURCE_IMAGE_ID)
        .expect("the source image is retained")
        .untyped()
        .iter()
        .copied()
        .collect::<Vec<_>>();
    assert_eq!(
        fidelity.unrepresented().into_iter().collect::<Vec<_>>(),
        marks
    );
    marks
}

#[test]
fn the_file_definition_is_the_root_occurrence_prototype_or_the_one_unplaced_definition() {
    use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind};
    let definition = |id: &str| ProductDefinition {
        id: ProductDefinitionId::mint(id).unwrap(),
        kind: Some(ProductDefinitionKind::Part),
        source_name: None,
        label: None,
        description: None,
        part_number: None,
        title: None,
        bom_properties: std::collections::BTreeMap::new(),
        generated_from: None,
        bodies: Vec::new(),
        native_ref: None,
        storage: cadmpeg_ir::products::Storage::Embedded,
        occurrences: Vec::new(),
        instance_bodies: Vec::new(),
        representations: None,
        default_representation: None,
        units: None,
        general_tolerance: None,
        unstated: None,
        active: None,
    };
    let occurrence = |id: &str, definition: &str| Occurrence {
        id: OccurrenceId::mint(id).unwrap(),
        prototype: ProductDefinitionId::mint(definition).unwrap(),
        transform: Some(cadmpeg_ir::transform::Transform::identity()),
        suppressed: None,
        visible: None,
        excluded_from_bom: None,
        representation: None,
        overrides: Vec::new(),
        name: None,
        native_ref: None,
    };
    let root = "f3d:model:component#root";
    let child = "f3d:model:component#child";
    let member = "f3d:xref:product-definition#role-a/reference-0/occurrence-0";
    let file_definition = |model: &cadmpeg_ir::document::Model| {
        super::super::file_definition(model).map(|id| id.as_str().to_owned())
    };

    // The decoder's expanded tree: the file root lists the top level, and a
    // definition the occurrences its placement holds.
    let place = |model: &mut cadmpeg_ir::document::Model, parents: &[(&str, Option<&str>)]| {
        model
            .product_definitions
            .retain(|definition| !definition.is_root());
        for definition in &mut model.product_definitions {
            definition.occurrences.clear();
        }
        for (id, parent) in parents {
            let parent = parent.map(|parent| OccurrenceId::mint(parent).unwrap());
            crate::tree::place_under(model, parent.as_ref(), OccurrenceId::mint(*id).unwrap());
        }
    };

    let mut model = cadmpeg_ir::document::Model::default();
    model.product_definitions = vec![definition(root), definition(child), definition(member)];
    model.occurrences = vec![
        occurrence("f3d:model:occurrence#root-a", root),
        occurrence("f3d:model:occurrence#a", child),
        occurrence("f3d:model:occurrence#xref", member),
    ];
    place(
        &mut model,
        &[
            ("f3d:model:occurrence#root-a", None),
            (
                "f3d:model:occurrence#a",
                Some("f3d:model:occurrence#root-a"),
            ),
            ("f3d:model:occurrence#xref", None),
        ],
    );
    assert_eq!(file_definition(&model).as_deref(), Some(root));

    let stored = "f3d:model:component#stored";
    let stored_frame = format!("{stored}/stored-frame-occurrence");
    model.product_definitions.push(definition(stored));
    model.occurrences.push(occurrence(&stored_frame, stored));
    place(
        &mut model,
        &[
            ("f3d:model:occurrence#root-a", None),
            (
                "f3d:model:occurrence#a",
                Some("f3d:model:occurrence#root-a"),
            ),
            ("f3d:model:occurrence#xref", None),
            (&stored_frame, None),
        ],
    );
    assert_eq!(
        file_definition(&model).as_deref(),
        Some(root),
        "a stored-frame root beside a source root"
    );
    model.occurrences.retain(|occurrence| {
        occurrence.id.as_str() == stored_frame || occurrence.id.as_str().ends_with("#xref")
    });
    place(
        &mut model,
        &[(&stored_frame, None), ("f3d:model:occurrence#xref", None)],
    );
    assert_eq!(
        file_definition(&model).as_deref(),
        Some(stored),
        "one stored-frame root alone"
    );
    model
        .occurrences
        .push(occurrence("f3d:model:occurrence#root-b", child));
    model
        .occurrences
        .push(occurrence("f3d:model:occurrence#root-a", root));
    place(
        &mut model,
        &[
            (&stored_frame, None),
            ("f3d:model:occurrence#xref", None),
            ("f3d:model:occurrence#root-b", None),
            ("f3d:model:occurrence#root-a", None),
        ],
    );
    assert_eq!(file_definition(&model), None, "two source roots");

    model.occurrences.clear();
    model.product_definitions = vec![definition(root), definition(member)];
    assert_eq!(file_definition(&model).as_deref(), Some(root));

    model.product_definitions.push(definition(child));
    assert_eq!(file_definition(&model), None, "two unplaced definitions");

    model.product_definitions.clear();
    assert_eq!(file_definition(&model), None, "no definition");
}
