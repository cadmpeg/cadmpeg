// SPDX-License-Identifier: Apache-2.0
//! Metadata-only fallback and retained-source-image decode tests.

use cadmpeg_test_support::bytes::{push_fields, set_fields};
use cadmpeg_test_support::EditableDecodeResult;

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::SldprtLossCode;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::test_support::container::sldprt_with_body;
use crate::test_support::container::sldprt_with_partition_and_deltas;
use crate::test_support::container::synthetic_sldprt;
use crate::test_support::history::resolved_features_payload_with_names;
use crate::test_support::parasolid::owned_triangle;
use crate::test_support::parasolid::parasolid_with_body;
use crate::test_support::parasolid::triangle_body;
use crate::test_support::parasolid::triangle_sheet;
use crate::SldprtCodec;

fn direct_extrusion_operation_payload() -> Vec<u8> {
    let class = b"moExtrusion_c";
    let name = "Boss";
    let class_offset = 12usize;
    let name_offset = class_offset + 6 + class.len();
    let name_end = name_offset + 6 + name.encode_utf16().count() * 2;
    let object_id_offset = name_end + 8;
    let mut payload = vec![0; object_id_offset + 4];
    payload[..4].copy_from_slice(&1u32.to_le_bytes());
    payload[class_offset..class_offset + 4].copy_from_slice(&[0xff, 0xff, 0x01, 0x00]);
    payload[class_offset + 4..class_offset + 6]
        .copy_from_slice(&u16::try_from(class.len()).unwrap().to_le_bytes());
    payload[class_offset + 6..name_offset].copy_from_slice(class);
    payload[name_offset..name_offset + 5].copy_from_slice(&[0x04, 0x80, 0xff, 0xfe, 0xff]);
    payload[name_offset + 5] = u8::try_from(name.encode_utf16().count()).unwrap();
    for (index, unit) in name.encode_utf16().enumerate() {
        let start = name_offset + 6 + index * 2;
        payload[start..start + 2].copy_from_slice(&unit.to_le_bytes());
    }
    payload[object_id_offset..object_id_offset + 4].copy_from_slice(&7u32.to_le_bytes());
    payload
}

#[test]
fn decode_surfaces_preview_and_solidworks_xml_metadata() {
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    push_fields(&mut png, "u32be:640 u32be:480 08 06 00 00 01 u32be:0");

    let mut bmp = vec![0; 28];
    set_fields(
        &mut bmp,
        "@4 u32:40 i32:320 i32:-200 u16:1 u16:8 u32:1 u32:12345",
    );

    let xml = br#"<?xml version="1.0"?><swSolidWorks swVersion="34000" swCreationTime="1700000000" swPath="C:\part.SLDPRT"><swModel id="1" swName="Part" swConfigurationName="Default"/><swConfigurationList><swConfiguration swID="0" swName="Default" swMostRecentConfiguration="NO" swConfigurationNeedsUpdate="YES" swConfigurationFlags="384" swConfigurationAlternateName="Default derived"/></swConfigurationList></swSolidWorks>"#;
    let mut source = outer_header();
    source.extend(make_block(0x10, "PreviewPNG", &png));
    source.extend(make_block(0x11, "PreviewBMP", &bmp));
    source.extend(make_block(0x12, "SolidWorksMetadata", xml));
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body(),
        ),
    ));

    let container = SldprtCodec
        .decode(
            &mut Cursor::new(&source),
            &DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..DecodeOptions::default()
            },
        )
        .expect("decode the container");
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode metadata fixture");
    let attributes = &decoded
        .ir()
        .source
        .as_ref()
        .expect("source metadata")
        .attributes;
    assert_eq!(attributes["png_preview_0_width"], "640");
    assert_eq!(attributes["parasolid_description"], "partition body");
    assert_eq!(
        &container
            .ir()
            .source
            .as_ref()
            .expect("source metadata")
            .attributes,
        attributes
    );
    assert_eq!(attributes["png_preview_0_height"], "480");
    assert_eq!(attributes["png_preview_0_color_type"], "6");
    for key in [
        "png_preview_count",
        "bmp_thumbnail_count",
        "bmp_thumbnail_0_image_size",
        "block_count",
        "compound_stream_count",
    ] {
        assert!(!attributes.keys().any(|name| name.as_str() == key), "{key}");
    }
    assert_eq!(attributes["bmp_thumbnail_0_width"], "320");
    assert_eq!(attributes["bmp_thumbnail_0_height"], "-200");
    assert_eq!(attributes["bmp_thumbnail_0_compression"], "1");
    assert_eq!(
        decoded.report().dialects().unwrap().primary().declared()["sw_version"],
        "34000"
    );
    assert_eq!(attributes["sw_creation_time_unix"], "1700000000");
    assert_eq!(attributes["sw_path"], r"C:\part.SLDPRT");
    assert_eq!(attributes["sw_name"], "Part");
    assert_eq!(attributes["sw_configuration_name"], "Default");
    assert_eq!(attributes["sw_configuration_0_needs_update"], "YES");
    assert_eq!(attributes["sw_configuration_0_most_recent"], "NO");
    assert_eq!(attributes["sw_configuration_0_flags"], "384");
    assert_eq!(
        attributes["sw_configuration_0_alternate_name"],
        "Default derived"
    );
}

#[test]
fn a_path_with_a_control_character_is_an_attribute_without_it_and_a_loss() {
    let mut source = synthetic_sldprt();
    source.extend(make_block(
        0x12,
        "SolidWorksMetadata",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="34000" swPath="C:\pa&#9;rt.SLDPRT"/>"#,
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode metadata fixture");
    let source = decoded.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.attributes["sw_path"], r"C:\part.SLDPRT");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::HeaderControlsOmitted.kind()));
}

#[test]
fn decode_without_geometry_falls_back_to_metadata() {
    let f = synthetic_sldprt();
    let mut cur = Cursor::new(f);
    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap(),
    );
    assert!(!result.report().geometry_transferred());
    assert_eq!(result.ir().native_unknowns("sldprt").unwrap().len(), 1);
    assert_eq!(result.source_fidelity().retained_records().len(), 2);
    assert!(result
        .source_fidelity()
        .retained_record("sldprt:file:source-image#0")
        .is_some_and(|record| record.data().is_some()));
    assert!(result
        .source_fidelity()
        .retained_records()
        .iter()
        .any(|(id, record)| {
            id.as_str() != "sldprt:file:source-image#0" && record.sha256().len() == 64
        }));
    let source = result.ir().source.as_ref().expect("source metadata");
    assert_eq!(source.format(), "sldprt");
    assert_eq!(
        source
            .attributes
            .get("parasolid_schema")
            .map(String::as_str),
        Some(crate::test_support::parasolid::BODY_SCHEMA)
    );
}

#[test]
fn capped_parasolid_probe_reports_the_section() {
    let mut source = outer_header();
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &crate::test_support::parasolid::legacy_quadratic_probe_payload(),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    let capped = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == "container.parasolid-probe-capped")
        .collect::<Vec<_>>();
    assert_eq!(capped.len(), 1);
    assert_eq!(
        capped[0].message,
        "1 section(s) stopped the legacy Parasolid zlib probe at PROBE_WORK_PER_PAYLOAD_BYTE \
         (16) times the payload length; later zlib members in those sections were not tried: \
         Contents/Config-0-Partition."
    );
}

#[test]
fn decode_explicit_empty_partition_and_deltas_as_an_empty_model() {
    let source = sldprt_with_partition_and_deltas(&[], &[]);
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();

    assert!(decoded.report().geometry_transferred());
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.message.contains("geometry was not transferred")
            || loss.message.contains("topology graph")
    }));
}

/// A partition of its WORLD record alone states that the part has no body.
#[test]
fn a_partition_that_reads_to_its_end_without_a_body_is_an_empty_model() {
    use crate::test_support::parasolid::sequence::direct_sequence_of;
    use cadmpeg_parasolid::test_support::sequence::F::{I, L, P};

    let mut world = vec![P(1); 7];
    world.extend([L(true), P(1), I(1), I(1)]);
    let (stream, _) = direct_sequence_of("SCH_999_13006", &[(101, 2, world)]);
    let losses = |payload: &[u8]| {
        let mut source = outer_header();
        source.extend(make_block(0x41, "Contents/Config-0-Partition", payload));
        let decoded = SldprtCodec
            .decode(&mut Cursor::new(source), &DecodeOptions::default())
            .unwrap();
        assert!(decoded.ir().geometry.bodies.is_empty());
        let code = SldprtLossCode::GeometryParasolidNotTransferred.kind();
        decoded.report().losses.iter().any(|loss| loss.code == code)
    };
    assert!(!losses(&stream));
    assert!(
        losses(&stream[..stream.len() - 6]),
        "a stream that ends early"
    );
}

#[test]
fn metadata_fallback_binds_resolved_feature_scalars() {
    let mut source = synthetic_sldprt();
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Fillet Name="Round1" Type="Fillet"/></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &resolved_features_payload_with_names(&[0], &["Round1", "D1"]),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.report().geometry_transferred());
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Round1"))
        .expect("metadata fillet feature");
    let parameter = decoded
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter.owner.as_ref()
                == Some(&cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    feature.id.clone(),
                ))
                && parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "D1")
        })
        .expect("metadata D1 parameter");
    assert_eq!(
        parameter.value,
        Some(cadmpeg_ir::design::parameter::ParameterValue::Number(
            cadmpeg_ir::scalar::FiniteReal::new(25.0).unwrap()
        ))
    );
    assert!(parameter.native_ref.is_some());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::SldprtLossCode::DesignOperandUnread.kind()));
}

#[test]
fn metadata_fallback_binds_resolved_extrusion_operation() {
    let mut source = synthetic_sldprt();
    source.extend(make_block(
        0x12,
        "SolidWorksMetadata",
        br#"<?xml version="1.0"?><swSolidWorks swVersion="12000"/>"#,
    ));
    source.extend(make_block(
        0x42,
        "swXmlContents/KeyWords",
        br#"<Keywords><Extrusion Name="Boss" Type="Localized" id="7"><Dimension Name="Depth">10mm</Dimension></Extrusion></Keywords>"#,
    ));
    source.extend(make_block(
        0x45,
        "Contents/Config-0-ResolvedFeatures",
        &direct_extrusion_operation_payload(),
    ));

    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.report().geometry_transferred());
    let feature = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some("Boss"))
        .expect("metadata extrusion feature");
    let cadmpeg_ir::design::feature::FeatureOperation::Extrude(extrude) =
        &feature.definition.operation
    else {
        panic!("extrude")
    };
    assert_eq!(
        extrude.output.boolean,
        Some(cadmpeg_ir::design::options::Boolean::NewBody)
    );
    let native = crate::test_support::native::sldprt_native(decoded.ir());
    let source_feature = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|source| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(source.id.as_str())
        })
        .unwrap();
    assert_eq!(source_feature.input_class.as_deref(), Some("moExtrusion_c"));
}

#[test]
fn retained_source_image_round_trips_byte_exactly() {
    let source = sldprt_with_body(&triangle_body());
    let mut cur = Cursor::new(source.clone());
    let result = EditableDecodeResult::from(
        SldprtCodec
            .decode(&mut cur, &DecodeOptions::default())
            .unwrap(),
    );
    assert!(!result.source_fidelity().annotations.provenance.is_empty());
    for coedge in &result.ir().geometry.coedges {
        assert!(result
            .ir()
            .geometry
            .coedges
            .iter()
            .any(|candidate| candidate.id == coedge.radial_next));
    }
    cadmpeg_test_support::roundtrip::verbatim_replay_holds(
        &SldprtCodec,
        "retained_source_image_round_trips_byte_exactly",
        &source,
    );
}

#[test]
fn a_body_stream_in_the_carrier_form_is_read() {
    use crate::loss::SldprtLossCode;

    let description = crate::test_support::parasolid::PARTITION_DESCRIPTION.as_bytes();
    let schema = b"SCH_SW_33103_11000";
    let mut stream = b"PS".to_vec();
    stream.extend(u32::try_from(description.len()).unwrap().to_be_bytes());
    stream.extend(description);
    stream.extend([0, 0, u8::try_from(schema.len()).unwrap()]);
    stream.extend(schema);
    stream.extend(triangle_body());
    let mut source = outer_header();
    source.extend(make_block(0x20, "Contents/Config-0-Partition", &stream));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .unwrap();
    assert!(!decoded.ir().geometry.bodies.is_empty());
    assert!(!decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::GeometryParasolidNotTransferred.kind()));
}

#[test]
fn a_preview_whose_header_does_not_read_is_reported() {
    let mut source = outer_header();
    source.extend(make_block(0x10, "PreviewPNG", b"\x89PNG\r\n\x1a\n\0\0"));
    source.extend(make_block(
        0x20,
        "Contents/Config-0-Partition",
        &parasolid_with_body(
            "partition body",
            "SCH_SW_33103_11000",
            &triangle_sheet(&[owned_triangle(0, 700, 0.0)]).stream_body(),
        ),
    ));
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(source), &DecodeOptions::default())
        .expect("decode the preview fixture");
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "metadata.preview-unreadable"));
}
