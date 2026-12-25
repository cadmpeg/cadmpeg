// SPDX-License-Identifier: Apache-2.0

use crate::chunks::FramingError;
use crate::loss::RhinoLossCode;
use crate::objects::AttributeUserdataDescriptor;
use crate::objects::ClassUserdata;
use crate::objects::UserdataDescriptor;
use crate::objects::USER_STRING_LIST;
use crate::presentation::first_user_string_records;
use crate::presentation::legacy_rdk_material_instance_id;
use crate::presentation::parse_group;
use crate::presentation::parse_legacy_rdk_material_instance_id;
use crate::presentation::parse_light;
use crate::presentation::parse_text_style;
use crate::presentation::parse_texture;
use crate::presentation::separate_repeated_ids;
use crate::presentation::DimensionControlEntries;
use crate::presentation::DimensionStyleDetails;
use crate::presentation::TextStyleParseInput;
use crate::presentation::RDK_APPLICATION;
use crate::presentation::RDK_CLASS;
use crate::presentation::RDK_USERDATA;
use crate::settings;
use crate::test_support::class_userdata;
use crate::test_support::test_dump::crc_chunk;
use crate::test_support::test_dump::utf16_bytes;
use crate::wire::Uuid;
use std::ops::Range;

use crate::chunks::ArchiveVersion;
use crate::objects::AttributeUserdata;

fn assert_presentation_native_limit<T: serde::Serialize>(
    payload: &T,
    expected: &serde_json::Value,
) {
    #[derive(serde::Serialize)]
    struct Record<'a, T> {
        id: &'static str,
        payload: &'a T,
    }

    let record = Record {
        id: "rhino:presentation:record#1",
        payload,
    };
    cadmpeg_test_support::native_serialization::assert_native_limit(
        &record,
        cadmpeg_core::json!({"id": record.id, "payload": expected}),
    );
}

#[test]
fn dimension_style_controls_stream_under_native_retained_limit() {
    let mut controls = DimensionControlEntries::default();
    controls
        .insert_with("v5_dimension_scale", || Ok(cadmpeg_core::json!(2.0)))
        .expect("dimension control admitted");
    controls
        .insert_with("text_height", || Ok(cadmpeg_core::json!(4.0)))
        .expect("text control admitted");
    let details = DimensionStyleDetails::Modern {
        parent_style_uuid: Some("11111111-1111-1111-1111-111111111111".to_owned()),
        controls,
    };
    assert_presentation_native_limit(
        &details,
        &cadmpeg_core::json!({
            "parent_style_uuid": "11111111-1111-1111-1111-111111111111",
            "controls": {"text_height": 4.0, "v5_dimension_scale": 2.0},
        }),
    );
}

#[test]
fn per_viewport_uuid_streams_under_native_retained_limit() {
    let viewport_id = Uuid::from_canonical([0x11; 16]);
    let settings = settings::LayerPerViewportSettings {
        viewport_id,
        color: None,
        plot_color: None,
        plot_weight_mm: None,
        visible: None,
        persistent_visibility: None,
    };
    assert_presentation_native_limit(
        &settings,
        &cadmpeg_core::json!({
            "viewport_uuid": viewport_id.to_string(),
            "settings_mask": settings.settings_mask(),
            "color": null,
            "plot_color": null,
            "plot_weight_mm": null,
            "visible": null,
            "persistent_visibility": null,
        }),
    );
}

fn anonymous(minor: i32, body: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V8, minor, body)
}

fn anonymous_body(body: &[u8]) -> Vec<u8> {
    crc_chunk(ArchiveVersion::V8, 0x4000_8000, body)
}

/// The PostScript name only comes from the description when the stamp says
/// the writer is newer than 2018-02-23. An unstamped archive drops it.
#[test]
fn unstamped_legacy_text_style_charges_the_font_name_stamp_loss() {
    let bytes = legacy_text_style_bytes();
    let mut losses = Vec::new();
    let value = parse_text_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        TextStyleParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V8,
            writer_version: None,
            apple_runtime: false,
            source_offset: 42,
        },
        &mut losses,
    )
    .expect("legacy text style without a writer stamp");
    assert_eq!(value.font.postscript_name, "");
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code.local_code(),
        RhinoLossCode::SourceWriterStampUnverified.code()
    );

    let mut stamped_losses = Vec::new();
    let stamped = parse_text_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        TextStyleParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V8,
            writer_version: Some(201_802_231),
            apple_runtime: false,
            source_offset: 42,
        },
        &mut stamped_losses,
    )
    .expect("legacy text style with a modern writer stamp");
    assert_eq!(stamped.font.postscript_name, "Helvetica Neue");
    assert!(stamped_losses.is_empty(), "{stamped_losses:?}");
}

/// One legacy text style whose description carries a real font name.
fn legacy_text_style_bytes() -> Vec<u8> {
    let mut bytes = vec![0x12];
    bytes.extend(7_i32.to_le_bytes());
    bytes.extend(utf16_bytes("Helvetica Neue"));
    let mut face = [0_u16; 64];
    for (target, source) in face.iter_mut().zip("Helvetica Neue".encode_utf16()) {
        *target = source;
    }
    for unit in face {
        bytes.extend(unit.to_le_bytes());
    }
    bytes.extend(700_i32.to_le_bytes());
    bytes.extend(1_i32.to_le_bytes());
    bytes.extend(1.6_f64.to_le_bytes());
    bytes.extend([0x11; 16]);
    bytes
}

#[test]
fn user_string_owner_mapping_preserves_order_and_source_cleanup() {
    let geometry = anonymous(
        0,
        &[
            1_i32.to_le_bytes().as_slice(),
            anonymous(
                0,
                &[utf16_bytes("GeometryKey"), utf16_bytes("geometry value")].concat(),
            )
            .as_slice(),
        ]
        .concat(),
    );
    let attributes = anonymous(
        0,
        &[
            3_i32.to_le_bytes().as_slice(),
            anonymous(
                0,
                &[utf16_bytes("$TEMP_OBJECT$"), utf16_bytes("temporary")].concat(),
            )
            .as_slice(),
            anonymous(
                0,
                &[utf16_bytes("AttributeKey"), utf16_bytes("attribute value")].concat(),
            )
            .as_slice(),
            anonymous(
                0,
                &[utf16_bytes("MixedCase"), utf16_bytes("mixed value")].concat(),
            )
            .as_slice(),
        ]
        .concat(),
    );
    let geometry_start = 0;
    let attributes_start = geometry.len();
    let data = [geometry, attributes].concat();
    let descriptor = |range: Range<usize>| {
        UserdataDescriptor::Known(ClassUserdata {
            range: range.clone(),
            version: (2, 2),
            class_uuid: USER_STRING_LIST,
            item_uuid: USER_STRING_LIST,
            copy_count: 1,
            transform_range: 0..0,
            application_uuid: None,
            save_context: None,
            payload_range: range,
        })
    };
    let attribute_descriptor = |range: Range<usize>| {
        AttributeUserdataDescriptor::Known(AttributeUserdata {
            range,
            class_uuid: USER_STRING_LIST,
            item_uuid: USER_STRING_LIST,
            application_uuid: None,
            writer_version: None,
            payload_range: attributes_start..data.len(),
        })
    };
    let mut losses = Vec::new();
    let (geometry_values, attribute_values) = first_user_string_records(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        ArchiveVersion::V8,
        &[descriptor(geometry_start..attributes_start)],
        &[attribute_descriptor(attributes_start..data.len())],
        42,
        &mut losses,
    )
    .expect("parse the first user string records");
    assert!(losses.is_empty());
    assert_eq!(geometry_values.len(), 1);
    assert_eq!(geometry_values[0].key, "GeometryKey");
    assert_eq!(geometry_values[0].value, "geometry value");
    assert_eq!(
        attribute_values
            .iter()
            .map(|value| (value.key.as_str(), value.value.as_str()))
            .collect::<Vec<_>>(),
        [
            ("AttributeKey", "attribute value"),
            ("MixedCase", "mixed value")
        ]
    );
}

#[test]
fn duplicate_group_source_ids_are_disambiguated_without_rewriting_source_fields() {
    let mut bytes = vec![0x1f];
    bytes.extend(7_i32.to_le_bytes());
    bytes.extend(utf16_bytes("fixtures"));
    bytes.extend([0x44; 16]);
    let first = parse_group(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        120,
    )
    .expect("first group");
    let second = parse_group(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        240,
    )
    .expect("second group");
    let mut groups = [first, second];
    let mut losses = Vec::new();
    separate_repeated_ids(
        &mut losses,
        "group",
        groups
            .iter_mut()
            .map(|group| (&mut group.id, group.source_offset))
            .collect(),
    );
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.starts_with("2 group source identities"));
    assert_ne!(groups[0].id, groups[1].id);
    assert_eq!(groups[0].archive_index, 7);
    assert_eq!(groups[1].archive_index, 7);
    assert_eq!(groups[0].source_uuid, groups[1].source_uuid);
    assert!(groups[0].id.contains("source-offset-0000000000000078"));
    assert!(groups[1].id.contains("source-offset-00000000000000f0"));
}

fn light_payload(packed: u8, hotspot: f64) -> Vec<u8> {
    let mut bytes = vec![packed];
    bytes.extend(1_i32.to_le_bytes());
    bytes.extend(4_i32.to_le_bytes());
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.extend(20.0_f64.to_le_bytes());
    bytes.extend([1, 2, 3, 4]);
    bytes.extend([5, 6, 7, 8]);
    bytes.extend([9, 10, 11, 12]);
    for value in [0.0_f64, 0.0, -1.0, 1.0, 2.0, 3.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0.25_f64.to_le_bytes());
    bytes.extend(16.0_f64.to_le_bytes());
    for value in [1.0_f64, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0.75_f64.to_le_bytes());
    bytes.extend(3_i32.to_le_bytes());
    bytes.extend([0x55; 16]);
    bytes.extend(utf16_bytes("key"));
    for value in [4.0_f64, 0.0, 0.0, 0.0, 5.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(hotspot.to_le_bytes());
    bytes.extend([0xaa, 0xbb]);
    bytes
}

fn texture_payload(minor: i32, suffix: &[u8]) -> Vec<u8> {
    let mut body = vec![0x11; 16];
    body.extend(7_u32.to_le_bytes());
    body.extend(utf16_bytes("texture.png"));
    body.push(1);
    for value in 1..=7_u32 {
        body.extend(value.to_le_bytes());
    }
    for index in 0..16 {
        body.extend((if index % 5 == 0 { 1.0_f64 } else { 0.0 }).to_le_bytes());
    }
    body.extend([1, 2, 3, 4]);
    body.extend([5, 6, 7, 8]);
    body.extend([0x22; 16]);
    for value in [0.25_f64, 1.25] {
        body.extend(value.to_le_bytes());
    }
    for value in [0.1_f64, 0.2, 0.3, 0.4, 0.5] {
        body.extend(value.to_le_bytes());
    }
    body.extend([9, 10, 11, 12]);
    for value in [0.6_f64, 0.7, 0.8, 0.9] {
        body.extend(value.to_le_bytes());
    }
    body.extend(4_i32.to_le_bytes());
    if minor >= 1 {
        body.extend(crate::test_support::test_dump::file_reference(
            ArchiveVersion::V8,
            "/full/source.3dm",
            "source.3dm",
        ));
    }
    if minor >= 2 {
        body.push(1);
    }
    body.extend(suffix);
    anonymous(minor, &body)
}

#[test]
fn light_scales_spatial_values_but_not_direction_or_angles() {
    let bytes = light_payload(0x1f, 0.8);
    let light = parse_light(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        crate::test_support::millimeter_scale(10.0),
        0,
        None,
    )
    .expect("required invariant");
    assert_eq!(
        light.location,
        crate::test_support::finite_array([10.0, 20.0, 30.0])
    );
    assert_eq!(
        light.direction,
        crate::test_support::finite_array([0.0, 0.0, -1.0])
    );
    assert_eq!(
        light.length,
        crate::test_support::finite_array([40.0, 0.0, 0.0])
    );
    assert_eq!(light.spot_angle_degrees, crate::test_support::finite(0.25));
    assert_eq!(light.spot_exponent, crate::test_support::finite(16.0));
    assert_eq!(light.hotspot, 0.8);
}

fn legacy_rdk_payload(xml: &str, terminated: bool, suffix: &[u8]) -> Vec<u8> {
    let mut xml = xml.as_bytes().to_vec();
    if terminated {
        xml.push(0);
    }
    let mut bytes = 2_i32.to_le_bytes().to_vec();
    bytes.extend((i32::try_from(xml.len()).expect("fixture value fits i32")).to_le_bytes());
    bytes.extend(xml);
    bytes.extend(suffix);
    bytes
}

fn legacy_rdk_descriptor(payload_range: Range<usize>) -> UserdataDescriptor {
    UserdataDescriptor::Known(ClassUserdata {
        save_context: Some(crate::objects::UserdataSaveContext {
            last_saved_as_goo: false,
            archive_version: 5,
            writer_version: 0,
        }),
        ..class_userdata(
            payload_range,
            RDK_CLASS,
            RDK_USERDATA,
            Some(RDK_APPLICATION),
        )
    })
}

#[test]
fn legacy_rdk_material_userdata_transfers_uuid_from_unterminated_xml() {
    let xml = "<xml><render-content-manager-data><material instance-id=\"AABBCCDD-EEFF-0011-2233-445566778899\" /></render-content-manager-data></xml>";
    let bytes = legacy_rdk_payload(xml, false, &[0xaa, 0xbb]);
    let userdata = [legacy_rdk_descriptor(0..bytes.len())];
    assert_eq!(
        legacy_rdk_material_instance_id(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &bytes,
            &userdata
        )
        .expect("admitted XML"),
        Some(Uuid::from_canonical([
            0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0xff, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
            0x88, 0x99,
        ]))
    );
}

#[test]
fn legacy_rdk_material_userdata_ignores_terminated_callback_xml() {
    let xml = "<xml><render-content-manager-data><material instance-id=\"AABBCCDD-EEFF-0011-2233-445566778899\" /></render-content-manager-data></xml>";
    let bytes = legacy_rdk_payload(xml, true, &[]);
    let userdata = [legacy_rdk_descriptor(0..bytes.len())];
    assert_eq!(
        legacy_rdk_material_instance_id(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &bytes,
            &userdata
        )
        .expect("admitted XML"),
        None
    );
}

#[test]
fn legacy_rdk_material_userdata_rejects_malformed_xml() {
    let bytes = legacy_rdk_payload("<xml><render-content-manager-data><material>", false, &[]);
    let error = parse_legacy_rdk_material_instance_id(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
    )
    .expect_err("malformed legacy XML");
    assert!(matches!(error, FramingError::Structural { .. }));
}

#[test]
fn texture_file_reference_checksum_warning_is_located() {
    let mut bytes = texture_payload(2, &[]);
    let reference = crate::test_support::test_dump::file_reference(
        ArchiveVersion::V8,
        "/full/source.3dm",
        "source.3dm",
    );
    let reference_start = bytes
        .windows(reference.len())
        .position(|window| window == reference)
        .expect("texture contains the expected file-reference child");
    bytes[reference_start + reference.len() - 1] ^= 1;

    let mut losses = Vec::new();
    let value = parse_texture(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        ArchiveVersion::V8,
        42,
        &mut losses,
    )
    .expect("a nested checksum mismatch does not prevent texture admission");
    assert!(value.file_reference.is_some());
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert_eq!(
        losses[0].code,
        crate::loss::RhinoLossCode::IntegrityFailure.kind()
    );
    let provenance = losses[0]
        .provenance
        .as_ref()
        .expect("texture checksum loss is located");
    assert_eq!(
        provenance.offset,
        cadmpeg_core::decode::u64_from_index(reference_start)
    );
    assert_eq!(
        provenance.tag.as_deref(),
        Some("PRESENTATION/TEXTURE/FILE_REFERENCE")
    );
}

mod patterns;

mod materials;

mod utf16;

/// A major-1 mapping channel with a negative minor has no typed reading
/// (`rhino_3dm.md` §4: major-1 readers accept every nonnegative minor).
#[test]
fn a_negative_minor_mapping_channel_is_undecoded() {
    let archive = crate::chunks::ArchiveVersion::V5;
    let chunk = crate::test_support::test_dump::anonymous_chunk(archive, -1, &[0; 24]);
    let mut reader = crate::chunks::BoundedReader::new(&chunk, 0, chunk.len()).expect("channel");
    let error = settings::read_rendering_channel(
        &chunk,
        &mut reader,
        archive,
        &mut crate::loss::Diagnostics::new(),
    )
    .expect_err("negative minor");
    assert_eq!(error.cause(), cadmpeg_ir::unknown::part::Cause::Undecoded);
}
