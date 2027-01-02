// SPDX-License-Identifier: Apache-2.0
//! Decode and transfer tests for text and binary ASM streams.

use cadmpeg_test_support::intersection::unbound_support;
use cadmpeg_test_support::wire;

use cadmpeg_asm::dialect::DECLARED_SAVE_FORMAT_MAJOR;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeResult};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use std::io::Cursor;

use crate::loss::SatLossCode;
use crate::test_support::test_streams::{
    acis_text_sphere_stream, binary_sphere_stream, text_sphere_stream, BinaryFixtureKind,
    UNVERIFIED_SAVE_FORMAT,
};
use crate::SatCodec;

fn decode_bytes(bytes: &[u8]) -> DecodeResult {
    SatCodec
        .decode(
            &mut Cursor::new(bytes.to_vec()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap()
}

fn sphere_radius(result: &DecodeResult) -> f64 {
    let surface = &result.ir().geometry.surfaces[0];
    let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) = surface.geometry.solved() else {
        panic!("sphere carrier expected, got {:?}", surface.geometry);
    };

    sphere_surface.radius().get()
}

#[track_caller]
fn recover_keeping_header(
    bytes: &[u8],
    expected: &DecodeResult,
    header_end: usize,
) -> cadmpeg_test_support::EditableDecodeResult {
    let recovered = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(bytes));
    assert_eq!(recovered.ir().geometry, expected.ir().geometry);
    assert_eq!(recovered.ir().model, expected.ir().model);
    assert_eq!(
        recovered
            .source_fidelity()
            .retained_record("sat:source:header#0")
            .unwrap()
            .data(),
        Some(&bytes[..header_end])
    );
    recovered
}

#[test]
fn binary_product_encoding_recovery_keeps_geometry_and_exact_header() {
    for (kind, first_string) in [(BinaryFixtureKind::Asm, 47), (BinaryFixtureKind::Acis, 31)] {
        let original = binary_sphere_stream(kind);
        let expected = decode_bytes(&original);
        let mut cursor = first_string;
        let mut positions = Vec::new();
        for _ in 0..3 {
            positions.push(cursor + 2);
            cursor += 2 + usize::from(original[cursor + 1]);
        }
        let header_end = cursor + 3 * 9;
        for position in positions {
            let mut bytes = original.clone();
            bytes[position] = 0xff;
            let recovered = recover_keeping_header(&bytes, &expected, header_end);
            assert_eq!(recovered.ir().tolerances, expected.ir().tolerances);
            assert!(recovered
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == SatLossCode::HeaderMetadataNoncanonical.kind()));
            assert!(cadmpeg_check::validate::validate_neutral(recovered.ir())
                .unwrap()
                .is_ok());
        }
    }
}

#[test]
fn text_record_count_metadata_recovery_keeps_geometry_and_exact_header() {
    for original in [text_sphere_stream(1.0), acis_text_sphere_stream(21_800)] {
        let original = String::from_utf8(original).unwrap();
        let expected = decode_bytes(original.as_bytes());
        for value in [
            "-1",
            "4294967296",
            "999999999999999999999999999999999",
            "invalid",
        ] {
            let source = original.replacen(" 0 2 2", &format!(" {value} 2 2"), 1);
            let header_end = source.match_indices('\n').nth(2).unwrap().0 + 1;
            let recovered = recover_keeping_header(source.as_bytes(), &expected, header_end);
            assert!(recovered
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == SatLossCode::HeaderMetadataNoncanonical.kind()));
            assert!(cadmpeg_check::validate::validate_neutral(recovered.ir())
                .unwrap()
                .is_ok());
        }
    }
}

#[test]
fn text_header_metadata_recovery_preserves_geometry_and_exact_header() {
    for original in [text_sphere_stream(1.0), acis_text_sphere_stream(23_200)] {
        let original = String::from_utf8(original).unwrap();
        let expected = decode_bytes(original.as_bytes());
        for source in [
            original.replace("9 Synthetic", ""),
            original.replace(
                "16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic",
                "bad producer metadata",
            ),
            original.replace("9.999999999999999547e-07", "invalid"),
            original.replace("1.000000000000000036e-10", "NaN"),
            original.replace("1.000000000000000036e-10", ""),
        ] {
            let header_end = source.match_indices('\n').nth(2).unwrap().0 + 1;
            let recovered = recover_keeping_header(source.as_bytes(), &expected, header_end);
            assert!(!recovered.report().losses.is_empty());
            assert!(cadmpeg_check::validate::validate_neutral(recovered.ir())
                .unwrap()
                .findings
                .iter()
                .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error));
        }
    }
}

#[test]
fn both_encodings_decode_the_same_solid() {
    let text = decode_bytes(&text_sphere_stream(1.0));
    let asm_binary = decode_bytes(&binary_sphere_stream(BinaryFixtureKind::Asm));
    let acis_binary = decode_bytes(&binary_sphere_stream(BinaryFixtureKind::Acis));
    for result in [&text, &asm_binary, &acis_binary] {
        assert_eq!(result.ir().geometry.bodies.len(), 1);
        assert_eq!(result.ir().geometry.shells.len(), 1);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert_eq!(result.ir().geometry.surfaces.len(), 1);
        assert!(result.report().geometry_transferred());
    }
    assert!((sphere_radius(&text) - 25.0).abs() < 1.0e-9);
    assert!((sphere_radius(&asm_binary) - 25.0).abs() < 1.0e-9);
    assert!((sphere_radius(&acis_binary) - 25.0).abs() < 1.0e-9);
    let text_resabs_mm = 0.000_001;
    let binary_resabs_mm = 0.000_01;
    assert!((text.ir().tolerances.linear.get() - text_resabs_mm).abs() < f64::EPSILON);
    for result in [&asm_binary, &acis_binary] {
        assert!((result.ir().tolerances.linear.get() - binary_resabs_mm).abs() < f64::EPSILON);
    }
}

#[test]
fn text_scale_selects_the_length_unit() {
    let inch = decode_bytes(&text_sphere_stream(25.4));
    assert!((sphere_radius(&inch) - 635.0).abs() < 1.0e-9);
    let expected_resabs_mm = 0.000_025_4;
    assert!((inch.ir().tolerances.linear.get() - expected_resabs_mm).abs() < f64::EPSILON);
}

const EPS_VERTEX_MM: f64 = 1.0e-9;

fn text_plane_triangle_stream(scale: f64, [du, dv]: [f64; 2]) -> Vec<u8> {
    use std::fmt::Write as _;
    let mut text = format!(
        "23200 0 2 2 \n16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n\
         {scale} 9.999999999999999547e-07 1.000000000000000036e-10 \n"
    );
    text.push_str(
        "asmheader $-1 -1 @13 232.4.0.65535 #\n\
         body $-1 -1 $-1 $2 $-1 $-1 #\n\
         lump $-1 -1 $-1 $-1 $3 $1 #\n\
         shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n\
         face $-1 -1 $-1 $-1 $5 $3 $-1 $6 forward single #\n\
         loop $-1 -1 $-1 $-1 $7 $4 #\n\
         plane-surface $-1 -1 $-1 1 2 0 0 0 1 1 0 0 reverse_v I I I I #\n\
         coedge $-1 -1 $-1 $8 $9 $-1 $10 forward $5 0 $16 #\n\
         coedge $-1 -1 $-1 $9 $7 $-1 $11 forward $5 0 $17 #\n\
         coedge $-1 -1 $-1 $7 $8 $-1 $12 forward $5 0 $18 #\n\
         edge $-1 -1 $-1 $13 0 $14 2 $7 $19 forward @7 unknown #\n\
         edge $-1 -1 $-1 $14 0 $15 1 $8 $20 forward @7 unknown #\n\
         edge $-1 -1 $-1 $15 0 $13 1 $9 $21 forward @7 unknown #\n\
         vertex $-1 -1 $-1 $10 0 $22 #\n\
         vertex $-1 -1 $-1 $11 0 $23 #\n\
         vertex $-1 -1 $-1 $12 0 $24 #\n",
    );
    for (end, [u0, v0, u1, v1]) in [
        (2, [0.0, 0.0, 2.0, 0.0]),
        (1, [2.0, 0.0, 0.0, 1.0]),
        (1, [0.0, 1.0, 0.0, 0.0]),
    ] {
        let poles = format!("{} {} {} {}", u0 - du, v0 - dv, u1 - du, v1 - dv);
        writeln!(
            text,
            "pcurve $-1 -1 $-1 0 forward {{ exp_par_cur nubs 1 open 2 0 1 {end} 1 {poles} 0 \
             spline forward {{ ref 99 }} I I I I }} {du} {dv} #"
        )
        .expect("writing to a String does not fail");
    }
    text.push_str(
        "straight-curve $-1 -1 $-1 1 2 0 1 0 0 I I #\n\
         straight-curve $-1 -1 $-1 3 2 0 -2 -1 0 I I #\n\
         straight-curve $-1 -1 $-1 1 1 0 0 1 0 I I #\n\
         point $-1 -1 $-1 1 2 0 #\n\
         point $-1 -1 $-1 3 2 0 #\n\
         point $-1 -1 $-1 1 1 0 #\n\
         End-of-ASM-data\n",
    );
    text.into_bytes()
}

#[test]
fn text_plane_pcurves_reach_their_vertices_in_the_stream_unit() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    for (scale, offset) in [1.0, 25.4, 10.0]
        .into_iter()
        .flat_map(|scale| [[0.0, 0.0], [3.0, -2.0]].map(|offset| (scale, offset)))
    {
        let result = decode_bytes(&text_plane_triangle_stream(scale, offset));
        let geometry = &result.ir().geometry;
        let plane = geometry.surfaces[0]
            .geometry
            .solved()
            .expect("plane carrier");
        let vertices: Vec<_> = geometry
            .points
            .iter()
            .map(|point| point.position().get())
            .collect();
        assert_eq!(vertices.len(), 3);
        assert_eq!(geometry.pcurves.len(), 3, "scale {scale}");
        for pcurve in &geometry.pcurves {
            let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry
            else {
                panic!("NURBS pcurve expected");
            };
            for uv in nurbs.control_points() {
                let uv = uv.get();
                let point = cadmpeg_ir::eval::decode::surface_point(&ctx, plane, uv.u, uv.v)
                    .expect("finite plane point")
                    .get();
                let miss = vertices
                    .iter()
                    .map(|vertex| point.distance(*vertex))
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    miss <= EPS_VERTEX_MM,
                    "scale {scale}: endpoint {point:?} misses every vertex by {miss}"
                );
            }
        }
    }
}

#[test]
fn unrepresentable_text_length_is_not_implemented() {
    let source = String::from_utf8(text_sphere_stream(1.0))
        .expect("ASCII sphere stream")
        .replacen(
            "1 9.999999999999999547e-07 1.000000000000000036e-10",
            "5e-324 0 0",
            1,
        )
        .replacen("0 0 0 25 1 0 0", "0 0 0 1 1 0 0", 1);
    let error = SatCodec
        .decode(
            &mut Cursor::new(source.into_bytes()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect_err("nonzero radius cannot collapse to zero");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::NotImplemented(_))
    ));
}

#[test]
fn text_decode_counts_actual_records() {
    use cadmpeg_core::decode::ResourceDimension;

    let bytes = text_sphere_stream(1.0);
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.policy.limits.max_entities = 5;
    let error = SatCodec
        .decode(&mut Cursor::new(&bytes), &options)
        .expect_err("six native records exceed five");
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::ResourceLimit(limit))
            if limit.dimension == ResourceDimension::Entities
                && limit.operation == "admit SAT native records"
    ));
    assert_eq!(decode_bytes(&bytes).ir().geometry.bodies.len(), 1);
}

#[test]
fn known_sphere_record_retains_source_offset_tag_and_derived_fields() {
    let bytes = text_sphere_stream(1.0);
    let result = decode_bytes(&bytes);
    let surface_id = result.ir().geometry.surfaces[0].id.to_string();
    let (_, _, fidelity) = result.into_parts();
    let provenance = fidelity
        .annotations
        .provenance
        .get(surface_id.as_str())
        .expect("sphere source record");
    let expected_offset = bytes
        .windows(b"sphere-surface".len())
        .position(|window| window == b"sphere-surface")
        .expect("sphere record in source");
    assert_eq!(provenance.stream(), "sat:stream");
    assert_eq!(
        provenance.offset,
        Some(cadmpeg_core::decode::u64_from_index(expected_offset))
    );
    assert_eq!(provenance.tag.as_deref(), Some("sphere-surface"));
    let fields = fidelity.annotations.exactness()[surface_id.as_str()].fields();
    assert_eq!(
        fields.get("geometry.value.axis"),
        Some(&cadmpeg_ir::Exactness::Derived)
    );
    assert_eq!(
        fields.get("geometry.value.ref_direction"),
        Some(&cadmpeg_ir::Exactness::Derived)
    );
}

#[test]
fn an_unverified_acis_binary_band_is_decoded_and_marked() {
    let result = decode_bytes(&binary_sphere_stream(BinaryFixtureKind::AcisUnverifiedBand));
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!((sphere_radius(&result) - 25.0).abs() < 1.0e-9);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::SourceDialectUnverified.kind()));
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["kernel_family"], "acis");
    assert_eq!(
        source.attributes["acis_save_format_version"],
        UNVERIFIED_SAVE_FORMAT.to_string()
    );
}

#[test]
fn binary_base_extension_integers_are_dropped_and_charged() {
    let extensions = |result: &DecodeResult| {
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == SatLossCode::SourceRecordExtensionsUnprojected.kind())
            .count()
    };
    let plain = decode_bytes(&binary_sphere_stream(BinaryFixtureKind::Acis));
    assert_eq!(extensions(&plain), 0);
    let source = binary_sphere_stream(BinaryFixtureKind::AcisExtendedBase);
    let result = decode_bytes(&source);
    assert!((sphere_radius(&result) - 25.0).abs() < 1.0e-9);
    assert_eq!(extensions(&result), 1);
    let result = cadmpeg_test_support::EditableDecodeResult::from(result);
    assert_eq!(result.ir().geometry, plain.ir().geometry);
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:record-extensions#0")
            .unwrap()
            .data(),
        Some(source.as_slice())
    );
}

#[test]
fn an_unverified_acis_text_band_is_decoded_and_marked() {
    let result = decode_bytes(&acis_text_sphere_stream(UNVERIFIED_SAVE_FORMAT));
    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!((sphere_radius(&result) - 25.0).abs() < 1.0e-9);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::SourceDialectUnverified.kind()));
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["kernel_family"], "acis");
    assert_eq!(source.dialect().unwrap().declared()["encoding"], "text");
    assert!(!source.attributes.contains_key("encoding"));
    assert!(!source.attributes.contains_key("terminator"));
}

#[test]
fn an_unverified_band_that_decodes_nothing_reports_honest_coverage() {
    let mut text = String::new();
    text.push_str("70000 0 1 0 \n");
    text.push_str("16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n");
    text.push_str("1 1e-06 1.0e-10 \n");
    text.push_str("mystery_record $-1 -1 42 #\n");
    text.push_str("End-of-ACIS-data \n");
    let result = decode_bytes(text.as_bytes());
    assert!(!result.report().geometry_transferred());
    assert!(wire::coverage(result.report()).contains_key("unknown_records"));
    let codes = result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert!(codes.contains(&SatLossCode::SourceDialectUnverified.kind()));
    assert!(codes.contains(&SatLossCode::GeometryFramedWithoutCarriers.kind()));
}

#[test]
fn unframed_binary_header_has_the_same_refused_match_at_inspect_and_decode() {
    let mut bytes = b"ACIS BinaryFile".to_vec();
    bytes.extend_from_slice(&UNVERIFIED_SAVE_FORMAT.to_le_bytes());
    bytes.extend_from_slice(&[0u8; 4]);
    let summary = SatCodec
        .inspect(
            &mut Cursor::new(&bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("the recognized stream kind inspects at refusal depth");
    let layers = summary
        .dialects()
        .expect("inspection classifies the host and kernel layers");
    let inspected = layers.primary();
    assert_eq!(inspected.dialect().as_str(), "sat:acis-binary");
    assert_eq!(
        inspected.admission(),
        &cadmpeg_core::dialect::Admission::Refused
    );
    assert_eq!(layers.iter().count(), 2, "inspect retains both layers");
    assert_eq!(inspected.declared()["encoding"], "binary");
    assert!(!inspected
        .declared()
        .contains_key(DECLARED_SAVE_FORMAT_MAJOR));
    let kernel = layers
        .iter()
        .nth(1)
        .expect("inspect retains the kernel layer");
    assert_eq!(kernel.dialect().as_str(), "acis:save-format-binary-other");
    assert_eq!(
        kernel.declared()[DECLARED_SAVE_FORMAT_MAJOR],
        (UNVERIFIED_SAVE_FORMAT / 100).to_string()
    );

    let error = SatCodec
        .decode(
            &mut Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap_err();
    let cadmpeg_ir::DecodeFailure::Codec(CodecError::UnsupportedDialect {
        dialects: refused_layers,
        ..
    }) = error
    else {
        panic!("expected identified dialect refusal, got {error:?}");
    };
    assert_eq!(refused_layers.as_ref(), layers);
}

#[test]
fn unframed_discriminant_has_the_same_refused_match_at_inspect_and_decode() {
    let bytes = b"21800 0 1 0 \n1";
    let summary = SatCodec
        .inspect(
            &mut Cursor::new(bytes),
            &cadmpeg_core::decode::InspectOptions::default(),
        )
        .expect("the recognized stream kind inspects at refusal depth");
    let layers = summary
        .dialects()
        .expect("inspection classifies the host and kernel layers");
    let inspected = layers.primary();
    assert_eq!(inspected.dialect().as_str(), "sat:text");
    assert_eq!(
        inspected.admission(),
        &cadmpeg_core::dialect::Admission::Refused
    );
    assert_eq!(
        layers.iter().count(),
        2,
        "the full inspect layer list is retained"
    );

    let error = SatCodec
        .decode(
            &mut Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect_err("the unframed identified stream is refused");
    let cadmpeg_ir::DecodeFailure::Codec(CodecError::UnsupportedDialect {
        dialects: refused_layers,
        ..
    }) = error
    else {
        panic!("expected identified dialect refusal, got {error:?}");
    };
    assert_eq!(refused_layers.as_ref(), layers);
}

#[test]
fn a_non_stream_input_is_refused() {
    let error = SatCodec
        .decode(
            &mut Cursor::new(b"not a stream at all".to_vec()),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        cadmpeg_ir::DecodeFailure::Codec(CodecError::WrongFormat(_))
    ));
}

#[test]
fn sat_encodings_admit_actual_entities_once() {
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.policy.limits.max_entities = 12;
    for bytes in [
        text_sphere_stream(1.0),
        binary_sphere_stream(BinaryFixtureKind::Asm),
        binary_sphere_stream(BinaryFixtureKind::Acis),
    ] {
        let decoded = SatCodec
            .decode(&mut Cursor::new(bytes), &options)
            .expect("the records and their entities fit the limit");
        assert_eq!(decoded.ir().geometry.bodies.len(), 1);
        assert_eq!(decoded.ir().geometry.surfaces.len(), 1);
    }
}

/// The entity count of a header is a statement of the file: the session charges
/// the records that the decode builds.
#[test]
fn a_false_entity_count_in_a_header_does_not_refuse_the_stream() {
    const FALSE_COUNT: u32 = 0x7fff_ffff;
    let text = String::from_utf8(text_sphere_stream(1.0)).expect("ASCII sphere stream");
    let mut streams = vec![text
        .replacen(" 0 2 2 ", &format!(" 0 {FALSE_COUNT} 2 "), 1)
        .into_bytes()];
    for (kind, count_at) in [(BinaryFixtureKind::Asm, 31), (BinaryFixtureKind::Acis, 23)] {
        let mut bytes = binary_sphere_stream(kind);
        assert_eq!(bytes[count_at..count_at + 4], 2_u32.to_le_bytes());
        bytes[count_at..count_at + 4].copy_from_slice(&FALSE_COUNT.to_le_bytes());
        streams.push(bytes);
    }
    for bytes in streams {
        let decoded = decode_bytes(&bytes);
        assert_eq!(decoded.ir().geometry.bodies.len(), 1);
        assert!((sphere_radius(&decoded) - 25.0).abs() < 1.0e-9);
    }
}

#[test]
fn sat_container_only_stops_before_entity_decode_for_all_encodings() {
    let mut options = cadmpeg_ir::codec::DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..Default::default()
    };
    options.policy.limits.max_entities = 0;
    for bytes in [
        text_sphere_stream(1.0),
        binary_sphere_stream(BinaryFixtureKind::Asm),
        binary_sphere_stream(BinaryFixtureKind::Acis),
        acis_text_sphere_stream(21_800),
    ] {
        let result = SatCodec
            .decode(&mut Cursor::new(bytes), &options)
            .expect("container facts require no entity admission");
        assert!(result.report().container_only());
        assert!(!result.report().geometry_transferred());
        assert!(result.ir().geometry.surfaces.is_empty());
        assert!(result.ir().geometry.faces.is_empty());
        assert!(result.ir().geometry.shells.is_empty());
        assert!(result.ir().geometry.bodies.is_empty());
        assert!(result.ir().geometry.points.is_empty());
        assert!(result.report().losses.is_empty());
    }
}

#[test]
fn sat_container_only_ignores_malformed_entity_payload() {
    let source = String::from_utf8(text_sphere_stream(1.0)).expect("text fixture");
    let source = source.replacen(
        "asmheader $-1 -1 @13 232.4.0.65535 #",
        "asmheader @broken #",
        1,
    );
    let mut options = cadmpeg_ir::codec::DecodeOptions {
        demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
        ..Default::default()
    };
    let result = SatCodec
        .decode(&mut Cursor::new(source.as_bytes()), &options)
        .expect("container scope does not parse entities");
    assert!(result.ir().geometry.surfaces.is_empty());
    options.demand = cadmpeg_core::decode::DecodeDepth::Design.into();
    assert!(SatCodec
        .decode(&mut Cursor::new(source.as_bytes()), &options)
        .is_err());
}

#[test]
fn sat_header_conversion_keeps_geometry_with_default_tolerance() {
    for line in ["20 1.7976931348623157e308 0", "1 5e-324 0"] {
        let source = String::from_utf8(text_sphere_stream(1.0)).expect("text fixture");
        let bytes = source.replacen(
            "1 9.999999999999999547e-07 1.000000000000000036e-10",
            line,
            1,
        );
        for depth in [
            cadmpeg_core::decode::DecodeDepth::Design,
            cadmpeg_core::decode::DecodeDepth::Container,
        ] {
            let container_only = depth == cadmpeg_core::decode::DecodeDepth::Container;
            let options = cadmpeg_ir::codec::DecodeOptions {
                demand: depth.into(),
                ..Default::default()
            };
            let result = SatCodec
                .decode(&mut Cursor::new(bytes.as_bytes()), &options)
                .expect("unrepresentable tolerance does not control record decode");
            assert_eq!(
                result.ir().tolerances.linear,
                cadmpeg_ir::CadIr::empty().tolerances.linear
            );
            assert!(result
                .report()
                .losses
                .iter()
                .any(|loss| loss.code == SatLossCode::HeaderToleranceUnresolved.kind()));
            assert_eq!(
                result.ir().geometry.faces.len(),
                usize::from(!container_only)
            );
        }
    }
}

#[test]
fn sat_unusable_header_values_keep_independent_records() {
    for line in [
        "0 1 0", "-1 1 0", "NaN 1 0", "inf 1 0", "bad 1 0", "1 -1 0", "1 NaN 0", "1 inf 0",
        "1 bad 0", "1 1 -1", "1 1 NaN", "1 1 inf", "1 1 bad",
    ] {
        let source = String::from_utf8(text_sphere_stream(1.0)).expect("text fixture");
        let bytes = source.replacen(
            "1 9.999999999999999547e-07 1.000000000000000036e-10",
            line,
            1,
        );
        let expected = if line.starts_with("1 ") {
            SatLossCode::HeaderToleranceUnresolved
        } else {
            SatLossCode::HeaderLengthUnitUnresolved
        };
        for depth in [
            cadmpeg_core::decode::DecodeDepth::Design,
            cadmpeg_core::decode::DecodeDepth::Container,
        ] {
            let container_only = depth == cadmpeg_core::decode::DecodeDepth::Container;
            let options = cadmpeg_ir::codec::DecodeOptions {
                demand: depth.into(),
                ..Default::default()
            };
            let recovered = SatCodec
                .decode(&mut Cursor::new(bytes.as_bytes()), &options)
                .expect("an unusable header value does not control record framing");
            assert!(
                recovered
                    .report()
                    .losses
                    .iter()
                    .any(|loss| loss.code == expected.kind()),
                "{line}"
            );
            assert_eq!(
                recovered.ir().geometry.faces.len(),
                usize::from(!container_only)
            );
        }
    }
}

#[test]
fn zero_vertex_tolerance_keeps_topology_and_retains_its_source_record() {
    let source = b"700 0 1 0\n1 T 4 ACIS 1 D\n1 0.01 0.001\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $3 $-1 $1 #\n\
face $-1 -1 $-1 $-1 $4 $2 $-1 $5 forward single #\n\
loop $-1 -1 $-1 $-1 $6 $3 #\n\
plane-surface $-1 -1 $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\n\
coedge $-1 -1 $-1 $6 $6 $-1 $7 forward $4 $-1 #\n\
edge $-1 -1 $-1 $8 0 $8 6.283185307179586 $6 $9 forward @7 unknown #\n\
tvertex $-1 -1 $-1 $7 $10 0 #\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 10 0 0 1 I I #\n\
point $-1 -1 $-1 10 0 0 #\nEnd-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert_eq!(result.ir().geometry.vertices.len(), 1);
    assert!(result.ir().geometry.vertices[0].tolerance.is_none());
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::VertexToleranceUnresolved.kind()));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:brep:tvertex#8")
            .unwrap()
            .data(),
        Some(b"tvertex $-1 -1 $-1 $7 $10 0 #".as_slice())
    );
    assert!(result
        .source_fidelity()
        .retained_record("sat:brep:tvertex#8")
        .unwrap()
        .untyped()
        .is_empty());
}

#[test]
fn attachment_headers_keep_record_offsets_and_source_bytes() {
    let prefix = b"X-Sun-Data-Type: default\nX-Sun-Charset: us-ascii\n\n";
    let mut source = prefix.to_vec();
    source.extend(text_sphere_stream(1.0));
    let expected = decode_bytes(&text_sphere_stream(1.0));
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(&source));
    assert_eq!(result.ir().geometry, expected.ir().geometry);
    assert_eq!(result.ir().model, expected.ir().model);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::HeaderMetadataNoncanonical.kind()));
    let retained = result
        .source_fidelity()
        .retained_record("sat:source:header#0")
        .unwrap()
        .data()
        .unwrap();
    assert!(retained.starts_with(prefix));
    assert!(result
        .source_fidelity()
        .retained_record("sat:source:header#0")
        .unwrap()
        .untyped()
        .is_empty());
}

#[test]
fn empty_leading_record_name_uses_its_table_index_and_keeps_the_source() {
    let source = String::from_utf8(text_sphere_stream(1.0))
        .unwrap()
        .replace("End-of-ASM-data", "-opaque $-1 #\nEnd-of-ASM-data");
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source.as_bytes()));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::SourceRecordNameUnresolved.kind()));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:brep:untyped-record#6")
            .unwrap()
            .data(),
        Some(b"-opaque $-1 #".as_slice())
    );
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:brep:untyped-record#6")
            .unwrap()
            .untyped()
            .iter()
            .copied()
            .collect::<Vec<_>>(),
        [cadmpeg_core::decode::ArenaClass::Model]
    );
}

#[test]
fn acis_base_extensions_do_not_shift_shared_entity_fields() {
    let source = String::from_utf8(text_sphere_stream(1.0))
        .unwrap()
        .replacen("23200", "2200", 1)
        .replace(" $-1 -1 $-1 ", " $-1 -1 -1 $-1 ")
        .replace("forward single #", "forward single F T 0 0 0 0 #")
        .replace("End-of-ASM-data", "End-of-ACIS-data");
    let expected = decode_bytes(&text_sphere_stream(1.0));
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source.as_bytes()));
    assert_eq!(result.ir().geometry, expected.ir().geometry);
    assert_eq!(result.ir().model, expected.ir().model);
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::SourceRecordExtensionsUnprojected.kind()));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:record-extensions#0")
            .unwrap()
            .data(),
        Some(source.as_bytes())
    );
    assert_eq!(
        result
            .source_fidelity()
            .unrepresented()
            .into_iter()
            .collect::<Vec<_>>(),
        [cadmpeg_core::decode::ArenaClass::Model]
    );
}

#[test]
fn typed_acis_105_exactsur_decodes_without_legacy_extension_loss() {
    let source = b"105 0 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 0 0 #\n\
spline-surface $-1 0 { exactsur nubs 1 1 open open none none 2 2 0 1 1 1 0 1 1 1 0 0 0 10 0 0 0 10 0 10 10 0 0 } #\n\
End-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry.solved(),
        Some(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == SatLossCode::SourceRecordExtensionsUnprojected.kind()),
        "fully typed ACIS 1.5 exactsur should not emit legacy extension loss: {:?}",
        result.report().losses
    );
    assert!(
        !result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == SatLossCode::GeometryProceduralSurfaceUntyped.kind()),
        "fully typed ACIS 1.5 exactsur should not be untyped: {:?}",
        result.report().losses
    );
}

#[test]
fn legacy_spline_context_is_reported_and_retained_with_its_solved_surface() {
    let source = b"105 0 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $-1 $-1 $3 $1 #\n\
face $-1 $-1 $-1 $2 $-1 $4 0 0 #\n\
spline-surface $-1 0 { exactsur nubs 1 1 open open none none 2 2 0 1 1 1 0 1 1 1 0 0 0 10 0 0 0 10 0 10 10 0 0 unmodeled_tail } #\n\
End-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry.solved(),
        Some(SolvedSurfaceGeometry::Nurbs(_))
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::SourceRecordExtensionsUnprojected.kind()));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:legacy-context#0")
            .unwrap()
            .data(),
        Some(source.as_slice())
    );
}

fn given_up_part(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    source: &[u8],
    kind: &str,
    record: &[u8],
    why: &str,
) -> Option<String> {
    let offset = source
        .windows(record.len())
        .position(|window| window == record)
        .unwrap();
    let head = format!(
        "part {kind} stream=\"\" offset={offset} length={} record=",
        record.len()
    );
    let named = losses
        .iter()
        .filter(|loss| loss.message.starts_with(&head))
        .collect::<Vec<_>>();
    let [loss] = named.as_slice() else {
        return None;
    };
    if loss.code != cadmpeg_ir::unknown::part::record_undecoded_kind() {
        return None;
    }
    let (stub, error) = loss.message.strip_prefix(&head)?.split_once(": ")?;
    error.contains(why).then(|| stub.to_owned())
}

#[test]
fn standalone_face_is_retained_when_the_ir_requires_a_shell_owner() {
    let source = b"201 0 1 0\n1 T 4 ACIS 1 D\n1 0.01 0.001\n\
face $-1 $-1 $-1 $-1 $-1 $1 forward single #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 forward_v I I I I #\nEnd-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert!(result.ir().geometry.faces.is_empty());
    assert!(result.ir().geometry.surfaces.is_empty());
    let record = b"face $-1 $-1 $-1 $-1 $-1 $1 forward single #";
    let stub = given_up_part(
        &result.report().losses,
        source,
        "face",
        record,
        "standalone source face has no shell owner",
    )
    .expect("the face is given up as a part");
    let retained = result.source_fidelity().retained_record(&stub).unwrap();
    assert_eq!(retained.data(), None);
    assert_eq!(
        retained.byte_len(),
        cadmpeg_core::decode::u64_from_index(record.len())
    );
    assert!(result
        .source_fidelity()
        .retained_record("sat:brep:face#0")
        .is_none());
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:standalone-faces#0")
            .unwrap()
            .data(),
        Some(source.as_slice())
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn loopless_plane_face_is_stated_partial_with_a_boundary_loss() {
    let source = b"23200 0 2 2 \n16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n\
1 9.999999999999999547e-07 1.000000000000000036e-10 \n\
asmheader $-1 -1 @13 232.4.0.65535 #\n\
body $-1 -1 $-1 $2 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $3 $1 #\n\
shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n\
face $-1 -1 $-1 $-1 $-1 $3 $-1 $5 forward single #\n\
plane-surface $-1 -1 $-1 1 2 0 0 0 1 1 0 0 forward_v I I I I #\n\
End-of-ASM-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    let [face] = result.ir().geometry.faces.as_slice() else {
        panic!("one face")
    };
    assert_eq!(
        face.loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops: Vec::new() }
    );
    let boundary_losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SatLossCode::TopologyFaceBoundaryUnstated.kind())
        .collect::<Vec<_>>();
    let [loss] = boundary_losses.as_slice() else {
        panic!("one boundary loss: {boundary_losses:?}")
    };
    assert!(loss.message.contains(face.id.as_str()), "{}", loss.message);
    assert!(loss.message.contains("plane"), "{}", loss.message);
}

#[test]
fn a_face_without_a_surface_record_is_reported() {
    let source = b"23200 0 2 2 \n16 Autodesk Neutron 21 ASM 232.4.0.65535 OSX 9 Synthetic \n\
1 9.999999999999999547e-07 1.000000000000000036e-10 \n\
asmheader $-1 -1 @13 232.4.0.65535 #\n\
body $-1 -1 $-1 $2 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $3 $1 #\n\
shell $-1 -1 $-1 $-1 $-1 $4 $-1 $2 #\n\
face $-1 -1 $-1 $5 $-1 $3 $-1 $7 forward single #\n\
face $-1 -1 $-1 $6 $-1 $3 $-1 $-1 forward single #\n\
face $-1 -1 $-1 $-1 $-1 $3 $-1 $90 forward single #\n\
sphere-surface $-1 -1 $-1 0 0 0 5 1 0 0 0 0 1 forward_v I I I I #\n\
End-of-ASM-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == SatLossCode::TopologyFacesNotEmitted.kind())
        .collect::<Vec<_>>();
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert!(
        loss.message.starts_with("2 face record(s) "),
        "{}",
        loss.message
    );
}

#[test]
fn empty_shell_is_retained_without_dangling_region_references() {
    let source = b"105 0 1 0\n\
body $-1 $1 $-1 $-1 #\n\
lump $-1 $-1 $2 $0 #\n\
shell $-1 $3 $-1 $-1 $1 #\n\
shell $-1 $-1 $-1 $4 $1 #\n\
face $-1 $-1 $-1 $3 $-1 $5 0 0 #\n\
plane-surface $-1 0 0 0 0 0 1 1 0 0 0 #\nEnd-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.faces.len(), 1);
    assert_eq!(geometry.shells.len(), 1);
    assert_eq!(geometry.shells[0].id.as_str(), "sat:brep:entity#3");
    assert_eq!(
        geometry.regions[0]
            .stated_shells()
            .cloned()
            .collect::<Vec<_>>(),
        [geometry.shells[0].id.clone()]
    );
    let stub = given_up_part(
        &result.report().losses,
        source,
        "shell",
        b"shell $-1 $3 $-1 $-1 $1 #",
        "shell has no admissible members or owner",
    )
    .expect("the shell is given up as a part");
    assert_eq!(
        result
            .source_fidelity()
            .retained_record(&stub)
            .unwrap()
            .data(),
        Some(b"shell $-1 $3 $-1 $-1 $1 #".as_slice())
    );
    assert!(result
        .source_fidelity()
        .retained_record("sat:brep:shell#2")
        .is_none());
}

#[test]
fn body_owned_wire_reports_the_missing_ir_ownership_and_retains_its_source() {
    let source = b"105 0 1 0\n\
body $-1 $-1 $1 $-1#\n\
wire $-1 $-1 $2 $0 $-1 0#\n\
coedge $-1 $2 $2 $-1 $3 0 $1 $-1#\n\
edge $-1 $4 $5 $2 $6 0#\n\
vertex $-1 $3 $7#\nvertex $-1 $3 $8#\n\
straight-curve $-1 0 0 0 1 0 0#\n\
point $-1 0 0 0#\npoint $-1 5 0 0#\nEnd-of-ACIS-data\n";
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source));
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::TopologyWireOwnerUnprojected.kind()));
    assert_eq!(
        result
            .source_fidelity()
            .retained_record("sat:source:body-wire#0")
            .unwrap()
            .data(),
        Some(source.as_slice())
    );
}

#[test]
fn a_stream_that_is_kept_for_several_reasons_is_kept_once() {
    let wire = "105 0 1 0\n\
body $-1 $-1 $1 $-1#\n\
wire $-1 $-1 $2 $0 $-1 0#\n\
coedge $-1 $2 $2 $-1 $3 0 $1 $-1#\n\
edge $-1 $4 $5 $2 $6 0#\n\
vertex $-1 $3 $7#\nvertex $-1 $3 $8#\n\
straight-curve $-1 0 0 0 1 0 0#\n\
point $-1 0 0 0#\npoint $-1 5 0 0#\nEnd-of-ACIS-data\n";
    let source = wire.repeat(2);
    let result = cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source.as_bytes()));
    for code in [
        SatLossCode::SourceConcatenatedStreamsRecovered,
        SatLossCode::TopologyWireOwnerUnprojected,
    ] {
        let losses = &result.report().losses;
        assert!(losses.iter().any(|loss| loss.code == code.kind()));
    }
    let fidelity = result.source_fidelity();
    let kept = fidelity.retained_record("sat:source:body-wire#0").unwrap();
    assert_eq!(kept.data(), Some(source.as_bytes()));
    assert!(fidelity
        .retained_record("sat:source:concatenated-streams#0")
        .is_none());
}

#[test]
fn invalid_edge_tolerance_has_a_loss_and_retains_its_source_record() {
    for tolerance in [0, -1] {
        let record = format!(
            "tedge-edge $-1 -1 $-1 $-1 0 $-1 1 $-1 $-1 forward @7 unknown {tolerance} 0 0 #"
        );
        let source = String::from_utf8(text_sphere_stream(1.0))
            .unwrap()
            .replace("End-of-ASM-data", &format!("{record}\nEnd-of-ASM-data"));
        let result =
            cadmpeg_test_support::EditableDecodeResult::from(decode_bytes(source.as_bytes()));
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert!(
            matches!(result.ir().geometry.surfaces[0].geometry.solved(), Some(SolvedSurfaceGeometry::Sphere(sphere)) if sphere.radius().get() == 25.0)
        );
        assert!(result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == SatLossCode::EdgeToleranceUnresolved.kind()));
        assert_eq!(
            result
                .source_fidelity()
                .retained_record("sat:brep:tedge#6")
                .unwrap()
                .data(),
            Some(record.as_bytes())
        );
    }
}

#[test]
fn constructions_with_native_fields_have_sat_loss_codes() {
    let mut graph = cadmpeg_asm::brep::AsmBrep::default();
    graph
        .stats
        .other_record_kinds
        .insert("procedural-surface-fields-unprojected".into(), 2);
    graph
        .stats
        .other_record_kinds
        .insert("procedural-surface-support-pcurve-dropped".into(), 3);
    for curve in unbound_support(false, true).geometry.procedural_curves {
        let owner = cadmpeg_ir::ids::CurveId::try_from("sat:brep:curve#7").unwrap();
        graph.curves.push(cadmpeg_ir::geometry::Curve::new(
            owner.clone(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Unknown { record: None },
            ),
        ));
        graph.procedural_curves.push((owner, curve));
    }
    let losses = sphere_losses_with(graph);
    for (code, start) in [
        (
            SatLossCode::GeometryProceduralSurfaceFieldsUnprojected,
            "2 ",
        ),
        (SatLossCode::GeometrySupportChartUnresolved, "3 "),
        (
            SatLossCode::GeometrySupportChartUnresolved,
            "Curve test:model:construction#0 support side 0 ",
        ),
    ] {
        assert!(losses
            .iter()
            .any(|loss| loss.code == code.kind() && loss.message.starts_with(start)));
    }
}

#[test]
fn kernel_stats_report_all_asm_losses_without_silent_drops() {
    let mut graph = cadmpeg_asm::brep::AsmBrep::default();
    graph.stats.partial_procedural_supports = 2;
    for (kind, count) in [
        ("tcoedge-extension-unsettled", 3),
        ("tcoedge-extension-tail-unread", 4),
        ("mesh_data", 5),
    ] {
        graph.stats.other_record_kinds.insert(kind.into(), count);
    }
    let losses = sphere_losses_with(graph);
    for needle in [
        "2 rolling-ball blend definition(s) ",
        "3 tolerant coedge record(s) ",
        "4 tolerant coedge record(s) ",
        "5 record(s) ",
    ] {
        assert!(
            losses.iter().any(|loss| loss.message.starts_with(needle)),
            "missing loss starting with {needle:?}: {:?}",
            losses
                .iter()
                .map(|loss| (&loss.code, &loss.message))
                .collect::<Vec<_>>()
        );
    }
}

fn sphere_losses_with(
    graph: cadmpeg_asm::brep::AsmBrep,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    use cadmpeg_asm::kernel_header::KernelHeader;
    use std::collections::BTreeMap;
    let bytes = text_sphere_stream(1.0);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &bytes,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let stream = cadmpeg_asm::sat::parse(&ctx, &bytes).unwrap();
    let header: KernelHeader = stream.header.as_kernel_header();
    let evidence = super::StreamEvidence::Text(Some(super::TextEvidence {
        branch: stream.terminator,
        header: &header,
    }));
    super::build_result(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::SatCodec),
        cadmpeg_ir::hash::digest::Sha256Digest::digest(&bytes),
        (Some((graph, false)), false),
        (&header, BTreeMap::new()),
        Some(stream.terminator),
        super::layers(&evidence),
    )
    .unwrap()
    .body
    .losses
}

fn strip_acis_end_record(source: &mut Vec<u8>) {
    const END: &[u8] = b"\x0d\x10End-of-ACIS-data";
    assert!(
        source.ends_with(END),
        "fixture must end with End-of-ACIS-data"
    );
    source.truncate(source.len() - END.len());
}

#[test]
fn binary_truncated_tail_keeps_records_and_reports_unread_loss() {
    let mut source = binary_sphere_stream(BinaryFixtureKind::Acis);
    strip_acis_end_record(&mut source);
    source.extend_from_slice(b"\x0d\x05point\x06\x00\x01\x02");
    let result = decode_bytes(&source);
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == SatLossCode::FramingRecordsUnread.kind())
        .expect("unread tail loss must be reported");
    assert!(loss.message.contains("truncated"), "{}", loss.message);
}

#[test]
fn binary_missing_terminator_keeps_records_and_reports_terminator_missing() {
    let mut source = binary_sphere_stream(BinaryFixtureKind::Acis);
    strip_acis_end_record(&mut source);
    let result = decode_bytes(&source);
    assert!(
        !result.ir().geometry.faces.is_empty(),
        "expected earlier sphere face to remain decoded"
    );
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SatLossCode::FramingTerminatorMissing.kind()));
}

#[test]
fn wire_only_closed_circle_reports_geometry_transferred() {
    let source = b"700 0 1 0\n1 T 4 ACIS 1 D\n1 0.01 0.001\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
lump $-1 -1 $-1 $-1 $2 $0 #\n\
shell $-1 -1 $-1 $-1 $-1 $-1 $3 $1 #\n\
wire $-1 -1 $-1 $-1 $4 $2 $-1 #\n\
coedge $-1 -1 $-1 $4 $4 $-1 $5 forward $3 $-1 #\n\
edge $-1 -1 $-1 $-1 0 $-1 6.283185307179586 $4 $6 forward @7 unknown #\n\
ellipse-curve $-1 -1 $-1 0 0 0 0 0 1 10 0 0 1 I I #\n\
End-of-ACIS-data\n";
    let result = decode_bytes(source);
    assert!(
        result.ir().geometry.faces.is_empty()
            && result.ir().geometry.surfaces.is_empty()
            && result.ir().geometry.points.is_empty(),
        "expected wire-only fixture with no faces, surfaces, or points"
    );
    assert!(
        !result.ir().geometry.curves.is_empty(),
        "expected decoded circle curve"
    );
    assert!(result.report().geometry_transferred());
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != SatLossCode::GeometryFramedWithoutCarriers.kind()));
}

#[test]
fn damaged_binary_record_stream_preserves_header_and_gives_up_records() {
    let mut bytes = Vec::from(cadmpeg_asm::acis_header::MAGIC.as_slice());
    for value in [21_800_u32, 0, 2, 0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    for value in ["ACIS", "218.0 synthetic", "Synthetic"] {
        bytes.push(0x07);
        bytes.push(u8::try_from(value.len()).expect("short string"));
        bytes.extend_from_slice(value.as_bytes());
    }
    for value in [10.0_f64, 1.0e-6, 1.0e-10] {
        bytes.push(0x06);
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&[0xff; 32]);
    let result = decode_bytes(&bytes);
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().source.is_some());
    assert!(result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == cadmpeg_ir::unknown::part::Cause::Unreadable.kind()));
}

#[test]
fn part_scoped_recursion_limit_on_text_stream_recovers_with_header() {
    let source = b"700 0 1 0\n1 T 4 ACIS 1 D\n1 0.01 0.001\n\
body $-1 -1 $-1 $1 $-1 $-1 #\n\
End-of-ACIS-data\n";
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.policy.limits.max_recursion_depth = 0;
    let result = SatCodec
        .decode(&mut Cursor::new(source.as_slice()), &options)
        .expect("part-scoped recursion limit must recover");
    assert!(!result.report().geometry_transferred());
    assert!(result.ir().source.is_some());
}
