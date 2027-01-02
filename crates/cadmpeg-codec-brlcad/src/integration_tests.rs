// SPDX-License-Identifier: Apache-2.0
//! Boundary integration tests for `cadmpeg-codec-brlcad`.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy, InspectOptions};
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, Confidence, DecodeFailure, DecodeOptions, DecodeResult};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::tessellation::{Meshed, TessellationMesh};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::{CadIr, ContainerKind};

use crate::loss::BrlcadLossCode;
use crate::test_support::{
    sample_v4_database, sample_v5_scene, v4_ident_granule, v5_comb_body, v5_compressed_record,
    v5_global_record, v5_header_object, v5_object_record,
};
use crate::v5::{COMB_TOKEN_LEAF, COMB_TOKEN_UNION, DB5_MAGIC1, DB5_MAGIC2};
use crate::BrlcadCodec;

fn detect_prefix(bytes: &[u8]) -> Confidence {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("root");
    let confidence = BrlcadCodec.detect(&ctx, root).expect("detect");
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
    let confidence = BrlcadCodec.detect_whole(&ctx, whole).expect("detect_whole");
    ctx.finish_session().expect("session");
    confidence
}

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    BrlcadCodec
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
fn detects_v5_and_v4_databases_and_rejects_unrelated_formats() {
    let v5 = sample_v5_scene();
    assert_eq!(detect_prefix(&v5), Confidence::High);
    assert_eq!(detect_whole(&v5), Confidence::High);
    assert_eq!(detect_prefix(&v5_header_object()), Confidence::High);

    let v4 = sample_v4_database();
    assert_eq!(detect_prefix(&v4), Confidence::High);
    assert_eq!(detect_whole(&v4), Confidence::High);

    // Reject bad magic2 on v5 header.
    let mut bad_v5 = v5_header_object();
    bad_v5[7] = 0x00;
    assert_eq!(detect_prefix(&bad_v5), Confidence::No);

    // Reject v5 header followed by non-0x76 trailing byte.
    let mut bad_next = v5_header_object();
    bad_next.push(0x41);
    assert_eq!(detect_prefix(&bad_next), Confidence::No);

    // Reject v4 header with wrong version string or invalid unit code.
    let mut bad_v4_ver = v4_ident_granule(1, "Bad");
    bad_v4_ver[3] = b'3';
    assert_eq!(detect_prefix(&bad_v4_ver), Confidence::No);

    let bad_v4_unit = v4_ident_granule(25, "Bad unit");
    assert_eq!(detect_prefix(&bad_v4_unit), Confidence::No);

    // Reject unrelated text and binary formats.
    for other in [
        b"".as_slice(),
        b"v\x01\x00\x00",
        b"ISO-10303-21;\nHEADER;\nENDSEC;\n",
        b"<?xml version=\"1.0\"?><QIFDocument/>",
        b"%PDF-1.7\n%....\n",
        b"PK\x03\x04\x14\x00\x00\x00",
        b"solid cube\nendsolid cube\n",
        b"cube([10, 10, 10]);\n",
        &[0x00; 256],
    ] {
        assert_eq!(detect_prefix(other), Confidence::No);
        assert_eq!(detect_whole(other), Confidence::No);
    }

    // Forced open on unrecognized data refuses with WrongFormat.
    let err = BrlcadCodec
        .inspect(
            &mut Cursor::new(b"not a brlcad file"),
            &InspectOptions::default(),
        )
        .expect_err("must refuse non-brlcad");
    assert!(matches!(err, CodecError::WrongFormat(_)));

    let decode_err = BrlcadCodec
        .decode(
            &mut Cursor::new(b"not a brlcad file"),
            &DecodeOptions::default(),
        )
        .expect_err("decode must refuse non-brlcad");
    assert!(matches!(
        decode_err,
        DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn inspects_v5_and_v4_containers_with_dialects_and_entries() {
    let v5 = sample_v5_scene();
    let sum5 = BrlcadCodec
        .inspect(&mut Cursor::new(&v5), &InspectOptions::default())
        .expect("inspect v5");
    assert_eq!(sum5.container_kind, ContainerKind::Binary);
    assert_eq!(
        sum5.dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "brlcad:v5"
    );
    assert!(sum5.entries.iter().any(|e| e.name == "_GLOBAL"));
    assert!(sum5.entries.iter().any(|e| e.name == "tetra.bot"));
    assert!(sum5.entries.iter().any(|e| e.name == "mesh_asm.g"));
    assert!(sum5.entries.iter().any(|e| e.name == "shell.brep"));

    let v4 = sample_v4_database();
    let sum4 = BrlcadCodec
        .inspect(&mut Cursor::new(&v4), &InspectOptions::default())
        .expect("inspect v4");
    assert_eq!(sum4.container_kind, ContainerKind::Binary);
    assert_eq!(
        sum4.dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "brlcad:v4"
    );
    assert!(sum4.entries.iter().any(|e| e.name == "ID_IDENT"));
    assert!(sum4.entries.iter().any(|e| e.name == "ID_SOLID"));
    assert!(sum4.entries.iter().any(|e| e.name == "ID_COMB"));
}

#[test]
fn decodes_v5_global_bots_combinations_and_typed_losses_into_valid_cadir() {
    let v5 = sample_v5_scene();
    let decoded = decode_bytes(&v5);
    let ir = decoded.ir();
    assert_valid_neutral(ir);

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "brlcad:v5"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.title"))
            .map(String::as_str),
        Some("Synthetic BRL-CAD v5 Assembly")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.local_unit"))
            .map(String::as_str),
        Some("in")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.free_object_count"))
            .map(String::as_str),
        Some("1")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!(
                "brlcad.regionid_colortable_entries"
            ))
            .map(String::as_str),
        Some("2")
    );

    // Root + 7 v5 objects = 8 ProductDefinitions.
    assert_eq!(ir.model.product_definitions.len(), 8);
    let root_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.is_root())
        .expect("root definition");
    assert_eq!(
        root_def.units.as_ref().map(|u| u.length),
        Some(UnitSymbol::In)
    );

    // Check mesh_asm.g lowered two occurrences, one with translation (100, 200, 300).
    let asm_def = ir
        .model
        .product_definitions
        .iter()
        .find(|d| d.source_name.as_deref() == Some("mesh_asm.g"))
        .expect("mesh_asm.g");
    assert_eq!(asm_def.kind, Some(ProductDefinitionKind::Assembly));
    assert_eq!(asm_def.occurrences.len(), 2);

    let translated_occ = ir
        .model
        .occurrences
        .iter()
        .find(|o| asm_def.occurrences.contains(&o.id) && o.name.as_deref() == Some("tetra.bot"))
        .expect("tetra.bot occurrence");
    let rows = translated_occ
        .transform
        .expect("translation transform")
        .affine_rows();
    assert!((rows[0][3] - 100.0).abs() < 1.0e-9);
    assert!((rows[1][3] - 200.0).abs() < 1.0e-9);
    assert!((rows[2][3] - 300.0).abs() < 1.0e-9);

    // Both ID_BOT primitives lowered to CADIR Tessellations.
    assert_eq!(ir.model.tessellations.len(), 2);
    let tetra = ir
        .model
        .tessellations
        .iter()
        .find(|t| matches!(&t.of, Meshed::Definition { name: Some(n), .. } if n.as_str() == "tetra.bot"))
        .expect("tetra.bot tessellation");
    match &tetra.of {
        Meshed::Definition { color, .. } => {
            assert_eq!(*color, Some(Color::from_rgba8(255, 128, 0, 255)));
        }
        other => panic!("unexpected Meshed binding: {other:?}"),
    }
    match tetra.mesh() {
        TessellationMesh::List {
            vertices,
            triangles,
        } => {
            assert_eq!(vertices.len(), 4);
            assert_eq!(triangles.len(), 4);
        }
        other => panic!("expected unshaded List mesh for tetra.bot, got {other:?}"),
    }

    // CW plate-mode f32 BoT with surface normals lowered as CornerShadedList with flipped winding.
    let plate = ir
        .model
        .tessellations
        .iter()
        .find(|t| matches!(&t.of, Meshed::Definition { name: Some(n), .. } if n.as_str() == "plate.bot"))
        .expect("plate.bot tessellation");
    match plate.mesh() {
        TessellationMesh::CornerShadedList {
            vertices,
            triangles,
        } => {
            assert_eq!(vertices.len(), 3);
            assert_eq!(triangles.len(), 1);
            assert_eq!(triangles[0].corners, [0, 2, 1]);
        }
        other => panic!("expected CornerShadedList for plate.bot, got {other:?}"),
    }

    // Typed losses emitted for CSG primitives, subtraction comb, BREP, plate thickness, opaque attrs.
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::CsgPrimitivePending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::CsgBooleanUnlowered.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::BrepPending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::BotPlateThicknessUnlowered.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::AttributesOpaque.matches(n)));

    // Deterministic decode and JSON round-trip.
    let again = decode_bytes(&v5);
    assert_eq!(
        json::to_string(ir).expect("json 1"),
        json::to_string(again.ir()).expect("json 2")
    );
}

#[test]
fn decodes_v4_ident_metadata_granule_counts_and_truncation() {
    let mut v4 = sample_v4_database();
    // Append 17 trailing bytes to exercise truncated granule reporting.
    v4.extend_from_slice(&[b'S'; 17]);

    let decoded = decode_bytes(&v4);
    let ir = decoded.ir();
    assert_valid_neutral(ir);

    let source = ir.source.as_ref().expect("source meta");
    assert_eq!(
        source
            .dialects()
            .expect("dialects")
            .primary()
            .dialect()
            .as_str(),
        "brlcad:v4"
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.title"))
            .map(String::as_str),
        Some("Legacy V4 Gearbox")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.local_unit"))
            .map(String::as_str),
        Some("in")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.granule_count"))
            .map(String::as_str),
        Some("5")
    );
    assert_eq!(
        source
            .attributes
            .get(&cadmpeg_core::nonblank_const!("brlcad.body_granule_count"))
            .map(String::as_str),
        Some("3")
    );

    // Root document definition plus the empty `ID_COMB` granule in `sample_v4_database`.
    assert_eq!(ir.model.product_definitions.len(), 2);
    assert_eq!(
        ir.model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::In)
    );
    let losses = &decoded.report().losses;
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::V4BodyPending.matches(n)));
    assert!(losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerTruncated.matches(n)));
}

#[test]
fn handles_v5_truncation_bad_magic_compression_cycles_and_missing_refs() {
    // Truncated second record.
    let mut truncated = v5_header_object();
    let rec = v5_global_record(&[("title", "Truncated")]);
    truncated.extend_from_slice(&rec[..rec.len() - 3]);
    let res_trunc = decode_bytes(&truncated);
    assert_valid_neutral(res_trunc.ir());
    assert!(res_trunc
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerTruncated.matches(n)));

    // Bad Magic2 on second record.
    let mut bad_magic2 = v5_header_object();
    let mut rec2 = v5_global_record(&[("title", "BadEnd")]);
    let last = rec2.len() - 1;
    assert_eq!(rec2[last], DB5_MAGIC2);
    rec2[last] = 0xAA;
    bad_magic2.extend_from_slice(&rec2);
    let res_bad = decode_bytes(&bad_magic2);
    assert_valid_neutral(res_bad.ir());
    assert!(res_bad
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerMalformed.matches(n)));

    // Unsupported compression on body (code 2 = bzip2).
    let mut compressed = v5_header_object();
    compressed.extend_from_slice(&v5_compressed_record(1, 30, "bzip2.bot", b"BZh9", 2));
    let res_comp = decode_bytes(&compressed);
    assert_valid_neutral(res_comp.ir());
    assert!(res_comp
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CompressionUnsupported.matches(n)));

    // Combination cycle (a -> b -> a) + missing ref.
    let mut cyc = v5_header_object();
    let body_a = v5_comb_body(
        &[],
        &[("b", None), ("missing.s", None)],
        &[COMB_TOKEN_LEAF, COMB_TOKEN_LEAF, COMB_TOKEN_UNION],
    );
    let body_b = v5_comb_body(&[], &[("a", None)], &[COMB_TOKEN_LEAF]);
    cyc.extend_from_slice(&v5_object_record(0, 1, 31, Some("a"), None, Some(&body_a)));
    cyc.extend_from_slice(&v5_object_record(0, 1, 31, Some("b"), None, Some(&body_b)));
    let res_cyc = decode_bytes(&cyc);
    assert_valid_neutral(res_cyc.ir());
    assert!(res_cyc
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CombinationCycleBroken.matches(n)));
    assert!(res_cyc
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::CombinationReferenceUnresolved.matches(n)));

    // Bad start magic on third record (after valid header + _GLOBAL).
    let mut bad_m1 = v5_header_object();
    bad_m1.extend_from_slice(&v5_global_record(&[("title", "GoodGlobal")]));
    bad_m1.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, DB5_MAGIC2]);
    assert_eq!(bad_m1[0], DB5_MAGIC1);
    let res_m1 = decode_bytes(&bad_m1);
    assert_valid_neutral(res_m1.ir());
    assert!(res_m1
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerMalformed.matches(n)));
}

#[test]
fn container_only_depth_omits_model_and_signals_model_presence() {
    let v5 = sample_v5_scene();
    let options = DecodeOptions {
        demand: DecodeDepth::Container.into(),
        ..DecodeOptions::default()
    };
    let decoded = BrlcadCodec
        .decode(&mut Cursor::new(&v5), &options)
        .expect("container-only decode");
    let ir = decoded.ir();
    assert_valid_neutral(ir);
    assert!(ir.model.product_definitions.is_empty());
    assert!(ir.model.tessellations.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| n.code.namespace() == "decode" && n.code.local_code() == "depth.not-delivered"));
}

#[test]
fn truncated_prefixes_never_panic_and_part_limit_preserves_valid_objects() {
    use cadmpeg_core::decode::{DecodePolicy, LimitScope};

    let v5 = sample_v5_scene();
    for len in [0usize, 1, 8, 16, v5.len() / 2, v5.len() - 1] {
        let slice = v5.get(..len).unwrap_or(&v5);
        let _ = BrlcadCodec.decode(&mut Cursor::new(slice), &DecodeOptions::default());
        let _ = BrlcadCodec.inspect(&mut Cursor::new(slice), &InspectOptions::default());
    }

    let mut with_bad_gzip = v5_header_object();
    with_bad_gzip.extend_from_slice(&v5_global_record(&[("title", "Survives")]));
    with_bad_gzip.extend_from_slice(&v5_compressed_record(
        1,
        30,
        "bad.bot",
        b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x00\xff\xff\x00\x00\x00\x00\x00\x00\x00\x00",
        1,
    ));
    let decoded = decode_bytes(&with_bad_gzip);
    assert_eq!(
        decoded
            .ir()
            .source
            .as_ref()
            .and_then(|s| s
                .attributes
                .get(&cadmpeg_core::nonblank_const!("brlcad.title")))
            .map(String::as_str),
        Some("Survives")
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|n| BrlcadLossCode::ContainerMalformed.matches(n)));

    let mut part_policy = DecodePolicy::default();
    part_policy.limits.max_decompressed_bytes_per_expand = 8;
    let res = BrlcadCodec
        .decode(
            &mut Cursor::new(&with_bad_gzip),
            &DecodeOptions {
                policy: part_policy,
                ..DecodeOptions::default()
            },
        )
        .expect("per-part expand cap must not fuse BRL-CAD decode");
    assert_eq!(
        res.ir()
            .source
            .as_ref()
            .and_then(|s| s
                .attributes
                .get(&cadmpeg_core::nonblank_const!("brlcad.title")))
            .map(String::as_str),
        Some("Survives")
    );

    let mut session_policy = DecodePolicy::default();
    session_policy.limits.max_input_bytes = 0;
    let err = BrlcadCodec
        .decode(
            &mut Cursor::new(&v5),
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
