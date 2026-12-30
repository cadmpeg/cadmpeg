// SPDX-License-Identifier: Apache-2.0

use crate::chunks::FramingError;
use crate::class_wrapper::{
    AttributeUserdata, AttributeUserdataDescriptor, ClassUserdata, UserdataDescriptor,
};
use crate::loss::RhinoLossCode;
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
use crate::presentation::MODEL_ATTRIBUTES;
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

fn model_attributes_status_chunk(statuses: [u8; 5], name: &str, suffix: &[u8]) -> Vec<u8> {
    let mut payload = 1_i32.to_le_bytes().to_vec();
    payload.extend(0_i32.to_le_bytes());
    let values: [Vec<u8>; 5] = [
        [1_u32, 2, 3].map(u32::to_le_bytes).concat(),
        vec![0x22; 16],
        4_u32.to_le_bytes().to_vec(),
        5_i32.to_le_bytes().to_vec(),
        utf16_bytes(name),
    ];
    for (status, value) in statuses.into_iter().zip(values) {
        payload.push(status);
        if status == 1 {
            payload.extend(value);
        }
    }
    payload.extend(suffix);
    crate::test_support::test_dump::crc_chunk(ArchiveVersion::V8, MODEL_ATTRIBUTES, &payload)
}

fn dimension_style_with_attributes(mut body: Vec<u8>, minor: i32, override_bits: &[u8]) -> Vec<u8> {
    let component_len = body.len();
    for value in [1.0_f64, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0] {
        body.extend(value.to_le_bytes());
    }
    body.extend(1_u32.to_le_bytes());
    body.extend(2_u32.to_le_bytes());
    body.extend(3_u32.to_le_bytes());
    body.extend(4_i32.to_le_bytes());
    body.extend(5_i32.to_le_bytes());
    body.extend((-1_i32).to_le_bytes());
    body.extend(1.0_f64.to_le_bytes());
    body.push(1);
    body.extend(1.5_f64.to_le_bytes());
    body.extend(6_u32.to_le_bytes());
    body.extend(7_i32.to_le_bytes());
    for value in ["<", ">", "[", "]"] {
        body.extend(utf16_bytes(value));
    }
    body.extend(8.0_f64.to_le_bytes());
    body.extend([0, 1]);
    body.extend([0x11; 16]);
    body.extend(9_u32.to_le_bytes());
    body.push(u8::from(!override_bits.is_empty()));
    if !override_bits.is_empty() {
        body.extend(
            i32::try_from(override_bits.len())
                .expect("fixture count fits")
                .to_le_bytes(),
        );
        body.extend(override_bits);
    }
    body.extend(10_u32.to_le_bytes());
    body.extend(11_i32.to_le_bytes());
    for value in [12.0_f64, 13.0, 14.0] {
        body.extend(value.to_le_bytes());
    }
    body.extend(15.0_f64.to_le_bytes());
    body.push(1);
    body.extend(16_u32.to_le_bytes());
    body.extend([17, 18, 19, 20]);
    body.extend(21.0_f64.to_le_bytes());
    body.extend(22_i32.to_le_bytes());
    body.extend([0x22; 16]);
    body.extend([23, 24, 25, 26]);
    for color in [
        [27, 28, 29, 30],
        [31, 32, 33, 34],
        [35, 36, 37, 38],
        [39, 40, 41, 42],
    ] {
        body.extend(color);
    }
    body.extend([43, 44, 45, 46]);
    for color in [
        [47, 48, 49, 50],
        [51, 52, 53, 54],
        [55, 56, 57, 58],
        [59, 60, 61, 62],
    ] {
        body.extend(color);
    }
    body.extend([63, 64]);
    for value in [65.0_f64, 66.0, 67.0] {
        body.extend(value.to_le_bytes());
    }
    body.push(1);
    body.extend(68.0_f64.to_le_bytes());
    body.extend(69_i32.to_le_bytes());
    body.extend(70.0_f64.to_le_bytes());
    body.extend([0, 1]);
    body.extend(71_i32.to_le_bytes());
    body.extend(72_i32.to_le_bytes());
    body.extend(73.0_f64.to_le_bytes());
    body.extend(74_u32.to_le_bytes());
    for value in [75.0_f64, 76.0, 77.0] {
        body.extend(value.to_le_bytes());
    }
    body.extend([78_u32, 79, 80, 81].into_iter().flat_map(u32::to_le_bytes));
    body.push(1);
    body.extend([82_u32, 83, 84].into_iter().flat_map(u32::to_le_bytes));
    body.extend([0x66; 16]);
    body.extend([0x77; 16]);
    body.extend([0x88; 16]);

    body.extend(
        [85_u32, 86, 87, 88, 89]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    body.extend(90.0_f64.to_le_bytes());
    body.push(1);
    body.extend(91.0_f64.to_le_bytes());
    body.extend([90_u32, 91].into_iter().flat_map(u32::to_le_bytes));
    body.push(1);
    body.push(0);
    let mut excluded: Vec<_> = std::iter::once(0..component_len).collect();
    let child_a = anonymous(0, &[]);
    let start_a = body.len();
    body.extend(&child_a);
    excluded.push(start_a..body.len());
    body.extend(92_u32.to_le_bytes());
    let child_b = anonymous(0, &[]);
    let start_b = body.len();
    body.extend(&child_b);
    excluded.push(start_b..body.len());
    let child_c = anonymous(0, &[]);
    let start_c = body.len();
    body.extend(&child_c);
    excluded.push(start_c..body.len());
    for value in 93_u32..105 {
        body.extend(value.to_le_bytes());
    }
    body.push(1);
    body.extend(
        [105_u32, 106, 107, 108, 109]
            .into_iter()
            .flat_map(u32::to_le_bytes),
    );
    body.extend(110_u32.to_le_bytes());
    body.extend(111_u32.to_le_bytes());
    body.push(1);
    body.extend(112_u32.to_le_bytes());
    if minor >= 10 {
        body.push(1);
    }
    if minor >= 11 {
        body.extend(1.75_f64.to_le_bytes());
    }
    body.extend([0xaa, 0xbb]);
    crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        minor,
        &body,
        &excluded,
    )
}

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

/// A dimension that names style `named` in a document that stores style
/// `[0x22; 16]`.
fn losses_of_a_dimension_naming(named: [u8; 16]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let style = support::nested_crc_chunk(
        archive,
        0x2000_8075,
        &support::class_wrapper(
            archive,
            crate::presentation::DIMSTYLE.to_wire(),
            &dimension_style_with_attributes(
                model_attributes_status_chunk([0, 1, 0, 1, 1], "stored", &[]),
                11,
                &[],
            ),
        ),
    );
    let family = [3.0_f64, 4.0, 8.0, 9.0].map(f64::to_le_bytes).concat();
    let plane = crate::dimensions::tests::plane_bytes(
        [0.0; 3],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    );
    let dimension = support::object_record_with_payload(
        archive,
        0x200,
        crate::dimensions::LINEAR.to_wire(),
        &crate::dimensions::tests::dimension_payload(1, &family, named, &plane, None),
    );
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            support::table(archive, 0x1000_0015, &[support::units_record(archive, 2)]),
            support::table(archive, crate::presentation::DIMSTYLE_TABLE, &[style]),
            support::table(archive, 0x1000_0013, &[dimension]),
        ],
    );
    let decoded = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("a dimension document decodes");
    let styles = &decoded.ir().native.namespace_any("rhino").unwrap().arenas()["dimension_styles"];
    assert_eq!(styles.len(), 1);
    assert_eq!(decoded.ir().model.pmi.len(), 2);
    let losses = &decoded.report().losses;
    losses.iter().map(|loss| loss.code.clone()).collect()
}

#[test]
fn a_dimension_resolves_the_style_the_document_stores() {
    let unresolved = RhinoLossCode::DimensionStyleUnresolved.kind();
    assert!(!losses_of_a_dimension_naming([0x22; 16]).contains(&unresolved));
    assert!(!losses_of_a_dimension_naming([0; 16]).contains(&unresolved));
    assert!(losses_of_a_dimension_naming([0x33; 16]).contains(&unresolved));
}

fn dimension_payload_with_override(
    annotation_type: i32,
    family: &[u8],
    dimstyle_wire: [u8; 16],
    plane: &[u8],
    allow_text_scaling: bool,
    override_wrapper: &[u8],
) -> Vec<u8> {
    let mut text = utf16_bytes("<>\n");
    text.extend(plane);
    text.extend(0.0_f64.to_le_bytes());
    text.extend(0.0_f64.to_le_bytes());
    text.extend(0_i32.to_le_bytes());
    text.extend(0_i32.to_le_bytes());
    text.extend(1.0_f64.to_le_bytes());
    text.push(0);

    let mut annotation = anonymous(0, &text);
    annotation.extend(dimstyle_wire);
    annotation.extend(plane);
    annotation.extend(annotation_type.to_le_bytes());
    let mut override_body = vec![1];
    override_body.extend(override_wrapper);
    annotation.extend(anonymous(1, &override_body));
    annotation.extend(1.0_f64.to_le_bytes());
    annotation.extend(0.0_f64.to_le_bytes());
    annotation.push(u8::from(allow_text_scaling));

    let mut common = anonymous(4, &annotation);
    common.extend(utf16_bytes(""));
    common.extend(0.0_f64.to_le_bytes());
    common.push(1);
    common.extend([0.0_f64; 2].into_iter().flat_map(f64::to_le_bytes));
    common.extend([0, 0]);
    common.extend(0_i32.to_le_bytes());
    common.extend([0; 16]);
    common.extend(1.0_f64.to_le_bytes());
    common.extend(0_i32.to_le_bytes());

    let mut outer = anonymous(1, &common);
    outer.extend(family);
    anonymous(0, &outer)
}

fn override_dimstyle_wrapper(override_bits: &[u8]) -> Vec<u8> {
    crate::test_support::test_dump::class_wrapper(
        ArchiveVersion::V8,
        crate::presentation::DIMSTYLE.to_wire(),
        &dimension_style_with_attributes(
            model_attributes_status_chunk([0, 1, 0, 1, 1], "override", &[]),
            11,
            override_bits,
        ),
    )
}

fn decode_dimension_pair_with_override(
    class: crate::wire::Uuid,
    annotation_type: i32,
    family: &[u8],
    dimstyle_wire: [u8; 16],
    allow_text_scaling: bool,
    override_wrapper: &[u8],
) -> cadmpeg_ir::codec::DecodeResult {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let style = support::nested_crc_chunk(
        archive,
        0x2000_8075,
        &support::class_wrapper(
            archive,
            crate::presentation::DIMSTYLE.to_wire(),
            &dimension_style_with_attributes(
                model_attributes_status_chunk([0, 1, 0, 1, 1], "stored", &[]),
                11,
                &[],
            ),
        ),
    );
    let plane = crate::dimensions::tests::plane_bytes(
        [0.0; 3],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    );
    let plain = support::object_record_with_payload(
        archive,
        0x200,
        class.to_wire(),
        &crate::dimensions::tests::dimension_payload(
            annotation_type,
            family,
            dimstyle_wire,
            &plane,
            None,
        ),
    );
    let overridden = support::object_record_with_payload(
        archive,
        0x200,
        class.to_wire(),
        &dimension_payload_with_override(
            annotation_type,
            family,
            dimstyle_wire,
            &plane,
            allow_text_scaling,
            override_wrapper,
        ),
    );
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            support::table(archive, 0x1000_0015, &[support::units_record(archive, 2)]),
            support::table(archive, crate::presentation::DIMSTYLE_TABLE, &[style]),
            support::table(archive, 0x1000_0013, &[plain, overridden]),
        ],
    );
    crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("dimension pair document decodes")
}

fn presentations_of(
    decoded: &cadmpeg_ir::codec::DecodeResult,
) -> Vec<&cadmpeg_ir::pmi::Presentation> {
    decoded
        .ir()
        .model
        .pmi
        .iter()
        .filter_map(|item| match &item.definition {
            cadmpeg_ir::pmi::PmiDefinition::Presentation(shown) => Some(shown),
            _ => None,
        })
        .collect()
}

fn override_bits_for(fields: &[usize]) -> Vec<u8> {
    let mut bits = vec![0_u8; 77];
    for &field in fields {
        bits[field] = 1;
    }
    bits
}

#[test]
fn dimension_style_overrides_project_only_onto_overridden_dimension() {
    use cadmpeg_ir::pmi::PresentationForm;

    let dropped = RhinoLossCode::DimensionOverrideDropped.kind();
    let linear_family = [3.0_f64, 4.0, 8.0, 9.0].map(f64::to_le_bytes).concat();
    let linear = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0x22; 16],
        true,
        &override_dimstyle_wrapper(&override_bits_for(&[9, 12, 21, 22, 59, 71])),
    );
    assert!(
        !linear
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == dropped),
        "{:?}",
        linear.report().losses
    );
    let linear_shown = presentations_of(&linear);
    assert_eq!(linear_shown.len(), 2);
    assert_eq!(linear_shown[0].text_style, None);
    let Some(PresentationForm::Dimension(plain_display)) = &linear_shown[0].form else {
        panic!("plain linear dimension display");
    };
    assert_eq!(plain_display.number_format, None);
    // In dimension_style_with_attributes: text_height=7.0, dimension_scale=21.0,
    // length_resolution=5, prefix="<", suffix=">", rounding=76.0.
    assert_eq!(
        linear_shown[1].text_style.as_ref().and_then(|s| s.height),
        cadmpeg_ir::scalar::PositiveLength::new(147.0)
    );
    let Some(PresentationForm::Dimension(overridden_display)) = &linear_shown[1].form else {
        panic!("overridden linear dimension display");
    };
    let format = overridden_display
        .number_format
        .as_ref()
        .expect("override number format");
    assert_eq!(format.prefix.as_deref(), Some("<"));
    assert_eq!(format.suffix.as_deref(), Some(">"));
    assert_eq!(format.decimals, Some(5));
    assert_eq!(format.round_to, cadmpeg_ir::scalar::FiniteReal::new(76.0));
}

#[test]
fn dimension_style_override_respects_cleared_bits_and_reports_unapplied_or_invalid_wrappers() {
    use cadmpeg_ir::pmi::PresentationForm;

    let dropped = RhinoLossCode::DimensionOverrideDropped.kind();
    let linear_family = [3.0_f64, 4.0, 8.0, 9.0].map(f64::to_le_bytes).concat();

    // Cleared bits apply nothing and emit no loss.
    let cleared = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0x22; 16],
        true,
        &override_dimstyle_wrapper(&[0_u8; 77]),
    );
    assert!(!cleared
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == dropped));
    let shown = presentations_of(&cleared);
    assert_eq!(shown[1].text_style, None);
    let Some(PresentationForm::Dimension(display)) = &shown[1].form else {
        panic!("linear dimension display");
    };
    assert_eq!(display.number_format, None);

    // Unprojected field (Arrowsize = 5) alongside Prefix (21) still projects Prefix and emits loss.
    let partial = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0x22; 16],
        true,
        &override_dimstyle_wrapper(&override_bits_for(&[5, 21])),
    );
    assert!(partial
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == dropped));
    let shown = presentations_of(&partial);
    let Some(PresentationForm::Dimension(display)) = &shown[1].form else {
        panic!("linear dimension display");
    };
    assert_eq!(
        display
            .number_format
            .as_ref()
            .and_then(|f| f.prefix.as_deref()),
        Some("<")
    );

    // TextHeight (9) + DimensionScale (59) with allow_text_scaling = false leaves height unscaled and charges loss.
    let unscaled = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0x22; 16],
        false,
        &override_dimstyle_wrapper(&override_bits_for(&[9, 59])),
    );
    assert!(unscaled
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == dropped));
    let shown = presentations_of(&unscaled);
    assert_eq!(
        shown[1].text_style.as_ref().and_then(|s| s.height),
        cadmpeg_ir::scalar::PositiveLength::new(7.0)
    );

    // Wrong class UUID inside override wrapper keeps base dimension and emits loss.
    let wrong_class = crate::test_support::test_dump::class_wrapper(
        ArchiveVersion::V8,
        [0x99; 16],
        &anonymous(0, &[1, 2, 3]),
    );
    let bad = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0x22; 16],
        true,
        &wrong_class,
    );
    assert_eq!(presentations_of(&bad).len(), 2);
    assert!(bad.report().losses.iter().any(|loss| loss.code == dropped));

    // Nil base style UUID refuses the override and emits loss.
    let nil_parent = decode_dimension_pair_with_override(
        crate::dimensions::LINEAR,
        1,
        &linear_family,
        [0; 16],
        true,
        &override_dimstyle_wrapper(&override_bits_for(&[21])),
    );
    assert_eq!(presentations_of(&nil_parent).len(), 2);
    assert!(nil_parent
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == dropped));
}

#[test]
fn angular_dimension_override_uses_angular_fields() {
    use cadmpeg_ir::pmi::PresentationForm;

    let dropped = RhinoLossCode::DimensionOverrideDropped.kind();
    let mut angular_family = [1.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0, 2.0, 2.0]
        .map(f64::to_le_bytes)
        .concat();
    angular_family.truncate(8 * 8);
    let angular = decode_dimension_pair_with_override(
        crate::dimensions::ANGULAR,
        2,
        &angular_family,
        [0x22; 16],
        true,
        &override_dimstyle_wrapper(&override_bits_for(&[14, 72])),
    );
    assert!(
        !angular
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == dropped),
        "{:?}",
        angular.report().losses
    );
    let shown = presentations_of(&angular);
    let Some(PresentationForm::Dimension(display)) = &shown[1].form else {
        panic!("angular dimension display");
    };
    let format = display
        .number_format
        .as_ref()
        .expect("angular override number format");
    // In dimension_style_with_attributes: angle_resolution=4, angular_rounding=77.0.
    assert_eq!(format.decimals, Some(4));
    assert_eq!(format.round_to, cadmpeg_ir::scalar::FiniteReal::new(77.0));
}

#[test]
fn user_string_owner_mapping_preserves_order_and_source_cleanup() {
    let list_chunk = |entries: &[Vec<u8>]| {
        let mut body = i32::try_from(entries.len())
            .expect("entry count")
            .to_le_bytes()
            .to_vec();
        let mut children = Vec::with_capacity(entries.len());
        for entry in entries {
            let start = body.len();
            body.extend_from_slice(entry);
            children.push(start..body.len());
        }
        crate::test_support::test_dump::anonymous_chunk_excluding(
            ArchiveVersion::V8,
            0,
            &body,
            &children,
        )
    };
    let geometry = list_chunk(&[anonymous(
        0,
        &[utf16_bytes("GeometryKey"), utf16_bytes("geometry value")].concat(),
    )]);
    let attributes = list_chunk(&[
        anonymous(
            0,
            &[utf16_bytes("$TEMP_OBJECT$"), utf16_bytes("temporary")].concat(),
        ),
        anonymous(
            0,
            &[utf16_bytes("AttributeKey"), utf16_bytes("attribute value")].concat(),
        ),
        anonymous(
            0,
            &[utf16_bytes("MixedCase"), utf16_bytes("mixed value")].concat(),
        ),
    ]);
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
    assert!(
        losses[0]
            .message
            .starts_with("1 repeated group source identities"),
        "{}",
        losses[0].message
    );
    assert_ne!(groups[0].id, groups[1].id);
    assert_eq!(groups[0].archive_index, 7);
    assert_eq!(groups[1].archive_index, 7);
    assert_eq!(groups[0].source_uuid, groups[1].source_uuid);
    assert!(
        !groups[0].id.contains("source-offset-"),
        "first holder should keep the identity key: {}",
        groups[0].id
    );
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
    let mut file_ref_range = None;
    if minor >= 1 {
        let start = body.len();
        body.extend(crate::test_support::test_dump::file_reference(
            ArchiveVersion::V8,
            "/full/source.3dm",
            "source.3dm",
        ));
        file_ref_range = Some(start..body.len());
    }
    if minor >= 2 {
        body.push(1);
    }
    body.extend(suffix);
    crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        minor,
        &body,
        file_ref_range.as_slice(),
    )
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
        save_context: Some(crate::class_wrapper::UserdataSaveContext {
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

#[test]
fn dimension_style_and_pbr_and_v5_extra_check_anonymous_crcs() {
    use crate::presentation::{
        parse_dimension_style, parse_physically_based_material, parse_v5_dimension_style_extra,
        DimensionStyleStamp,
    };

    // 1. Physically based material (leaf anonymous chunk).
    let mut pbr_body = Vec::new();
    for _ in 0..4 {
        pbr_body.extend(0.5_f32.to_le_bytes());
    }
    pbr_body.extend(1_i32.to_le_bytes());
    pbr_body.extend(0.1_f64.to_le_bytes());
    for _ in 0..4 {
        pbr_body.extend(0.2_f32.to_le_bytes());
    }
    for _ in 0..14 {
        pbr_body.extend(0.3_f64.to_le_bytes());
    }
    for _ in 0..4 {
        pbr_body.extend(0.4_f32.to_le_bytes());
    }
    let valid_pbr = anonymous(1, &pbr_body);
    let mut warnings = crate::loss::Diagnostics::new();
    parse_physically_based_material(
        &valid_pbr,
        0..valid_pbr.len(),
        ArchiveVersion::V8,
        &mut warnings,
    )
    .expect("valid PBR material");
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut bad_pbr = valid_pbr.clone();
    *bad_pbr.last_mut().expect("nonempty PBR chunk") ^= 0xff;
    let mut bad_warnings = crate::loss::Diagnostics::new();
    parse_physically_based_material(
        &bad_pbr,
        0..bad_pbr.len(),
        ArchiveVersion::V8,
        &mut bad_warnings,
    )
    .expect("corrupted PBR CRC still decodes");
    assert_eq!(bad_warnings.len(), 1, "{bad_warnings:?}");
    assert_eq!(
        bad_warnings[0].code,
        Some(RhinoLossCode::IntegrityFailure),
        "{bad_warnings:?}"
    );

    // 2. V5 dimension-style extra (leaf anonymous chunk).
    let mut extra_body = vec![0x11; 16];
    extra_body.extend(0_i32.to_le_bytes());
    extra_body.extend(0_i32.to_le_bytes());
    extra_body.extend(0_i32.to_le_bytes());
    for _ in 0..4 {
        extra_body.extend(1.0_f64.to_le_bytes());
    }
    let valid_extra =
        crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V5, 0, &extra_body);
    let extra_desc = class_userdata(
        0..valid_extra.len(),
        crate::presentation::DIMSTYLE_EXTRA,
        crate::presentation::DIMSTYLE_EXTRA,
        None,
    );
    let mut warnings = crate::loss::Diagnostics::new();
    parse_v5_dimension_style_extra(
        &valid_extra,
        &extra_desc,
        ArchiveVersion::V5,
        crate::settings::MillimeterScale::IDENTITY,
        &mut warnings,
    )
    .expect("valid V5 dimstyle extra");
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut bad_extra = valid_extra.clone();
    *bad_extra.last_mut().expect("nonempty V5 extra chunk") ^= 0xff;
    let mut bad_warnings = crate::loss::Diagnostics::new();
    parse_v5_dimension_style_extra(
        &bad_extra,
        &extra_desc,
        ArchiveVersion::V5,
        crate::settings::MillimeterScale::IDENTITY,
        &mut bad_warnings,
    )
    .expect("corrupted V5 dimstyle extra still decodes");
    assert!(
        bad_warnings.iter().any(|w| {
            w.code == Some(RhinoLossCode::IntegrityFailure)
                && w.message.contains("V5 dimension-style extra CRC mismatch")
        }),
        "{bad_warnings:?}"
    );

    // 3. Modern dimension style (outer excluding component and named_child chunks).
    let attr = model_attributes_status_chunk([1, 1, 1, 1, 1], "dim", &[]);
    let attr_len = attr.len();
    let mut excluded: Vec<_> = std::iter::once(0..attr_len).collect();
    let raw = dimension_style_with_attributes(attr, 11, &[]);
    let outer_raw = crate::chunks::chunk_at(&raw, 0, raw.len(), ArchiveVersion::V8, false)
        .expect("outer dimstyle");
    let body = raw[outer_raw.body().start + 8..outer_raw.body().end].to_vec();
    let mut cursor = attr_len;
    for marker in [anonymous(0, &[]), anonymous(0, &[]), anonymous(0, &[])] {
        let pos = body[cursor..]
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("named child chunk");
        let start = cursor + pos;
        let end = start + marker.len();
        excluded.push(start..end);
        cursor = end;
    }
    let valid_dimstyle = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        11,
        &body,
        &excluded,
    );
    let mut warnings = crate::loss::Diagnostics::new();
    parse_dimension_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &valid_dimstyle,
        0..valid_dimstyle.len(),
        DimensionStyleStamp {
            archive: ArchiveVersion::V8,
            writer_version: None,
        },
        crate::settings::MillimeterScale::IDENTITY,
        0,
        &mut warnings,
    )
    .expect("valid dimension style");
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut bad_dimstyle = valid_dimstyle.clone();
    *bad_dimstyle.last_mut().expect("nonempty dimstyle chunk") ^= 0xff;
    let mut bad_warnings = crate::loss::Diagnostics::new();
    parse_dimension_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bad_dimstyle,
        0..bad_dimstyle.len(),
        DimensionStyleStamp {
            archive: ArchiveVersion::V8,
            writer_version: None,
        },
        crate::settings::MillimeterScale::IDENTITY,
        0,
        &mut bad_warnings,
    )
    .expect("corrupted dimension style CRC still decodes");
    assert!(
        bad_warnings.iter().any(|w| {
            w.code == Some(RhinoLossCode::IntegrityFailure)
                && w.message.contains("dimension style CRC mismatch")
        }),
        "{bad_warnings:?}"
    );
}

#[test]
fn modern_text_style_checks_nested_font_wide_string_and_panose_crcs() {
    let component = model_attributes_status_chunk([1, 1, 1, 1, 1], "body", &[]);
    let wide = crc_chunk(
        ArchiveVersion::V8,
        crate::presentation::UTF8_STRING_CHUNK,
        &[1, b'A', b'r', b'i', b'a', b'l'],
    );
    let panose = crc_chunk(
        ArchiveVersion::V8,
        0x4000_8000,
        &[1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 5, 3, 0, 0, 0, 0, 0, 0],
    );

    let mut font_body = 0_u32.to_le_bytes().to_vec();
    let wide_start = font_body.len();
    font_body.extend(&wide);
    let wide_range = wide_start..font_body.len();
    font_body.extend(utf16_bytes("Arial"));
    font_body.extend(utf16_bytes("Arial desc"));
    font_body.extend(400_i32.to_le_bytes());
    font_body.extend(0.0_f64.to_le_bytes());
    font_body.extend(12.0_f64.to_le_bytes());
    font_body.push(0);
    for _ in 0..10 {
        font_body.extend(utf16_bytes(""));
    }
    let panose_start = font_body.len();
    font_body.extend(&panose);
    let panose_range = panose_start..font_body.len();
    font_body.push(0);
    let font = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        6,
        &font_body,
        &[wide_range, panose_range],
    );

    let mut style_body = component.clone();
    let mut style_excluded: Vec<_> = std::iter::once(0..component.len()).collect();
    style_body.push(0);
    style_body.push(1);
    let font_start = style_body.len();
    style_body.extend(&font);
    style_excluded.push(font_start..style_body.len());
    let valid = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        0,
        &style_body,
        &style_excluded,
    );

    let mut losses = Vec::new();
    let parsed = parse_text_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &valid,
        TextStyleParseInput {
            range: 0..valid.len(),
            archive: ArchiveVersion::V8,
            writer_version: Some(201_802_231),
            apple_runtime: false,
            source_offset: 10,
        },
        &mut losses,
    )
    .expect("valid modern text style");
    assert_eq!(parsed.font.windows_logfont_name, "Arial");
    assert!(losses.is_empty(), "{losses:?}");

    let wide_offset = valid
        .windows(wide.len())
        .position(|window| window == wide)
        .expect("wide string chunk");
    let panose_offset = valid
        .windows(panose.len())
        .position(|window| window == panose)
        .expect("panose chunk");
    let font_offset = valid
        .windows(font.len())
        .position(|window| window == font)
        .expect("font chunk");
    let component_offset = valid
        .windows(component.len())
        .position(|window| window == component)
        .expect("component chunk");

    for (label, crc_pos) in [
        ("wide string CRC mismatch", wide_offset + wide.len() - 1),
        ("font PANOSE CRC mismatch", panose_offset + panose.len() - 1),
        ("font CRC mismatch", font_offset + font.len() - 1),
        (
            "model-component attributes CRC mismatch",
            component_offset + component.len() - 1,
        ),
        ("text style CRC mismatch", valid.len() - 1),
    ] {
        let mut corrupted = valid.clone();
        corrupted[crc_pos] ^= 0xff;
        let mut bad_losses = Vec::new();
        parse_text_style(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &corrupted,
            TextStyleParseInput {
                range: 0..corrupted.len(),
                archive: ArchiveVersion::V8,
                writer_version: Some(201_802_231),
                apple_runtime: false,
                source_offset: 10,
            },
            &mut bad_losses,
        )
        .expect("corrupted CRC retains typed text style");
        assert!(
            bad_losses.iter().any(|loss| {
                loss.code == RhinoLossCode::IntegrityFailure.kind() && loss.message.contains(label)
            }),
            "expected {label}, got {bad_losses:?}"
        );
    }
}

#[test]
fn texture_mapping_checks_outer_crc_excluding_short_object_chunk() {
    use crate::presentation::parse_texture_mapping;

    let mut body = vec![0x33; 16];
    body.extend(1_u32.to_le_bytes());
    body.extend(2_u32.to_le_bytes());
    for _ in 0..2 {
        for index in 0..16 {
            body.extend((if index % 5 == 0 { 1.0_f64 } else { 0.0 }).to_le_bytes());
        }
    }
    body.extend(utf16_bytes("planar"));
    let object_start = body.len();
    body.extend(crate::test_support::test_dump::short_chunk(
        ArchiveVersion::V8,
        0x8002_7fff,
        0,
    ));
    let object_range = object_start..body.len();
    body.extend(0_u32.to_le_bytes());
    body.push(1);
    let valid = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        1,
        &body,
        &[object_range],
    );

    let mut warnings = crate::loss::Diagnostics::new();
    let parsed = parse_texture_mapping(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &valid,
        0..valid.len(),
        ArchiveVersion::V8,
        None,
        12,
        &mut warnings,
    )
    .expect("valid texture mapping");
    assert_eq!(parsed.value.name, "planar");
    assert!(warnings.is_empty(), "{warnings:?}");

    let mut corrupted = valid;
    let last = corrupted.len() - 1;
    corrupted[last] ^= 0xff;
    let mut bad_warnings = crate::loss::Diagnostics::new();
    parse_texture_mapping(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &corrupted,
        0..corrupted.len(),
        ArchiveVersion::V8,
        None,
        12,
        &mut bad_warnings,
    )
    .expect("corrupted CRC retains typed texture mapping");
    assert_eq!(bad_warnings.len(), 1, "{bad_warnings:?}");
    assert_eq!(
        bad_warnings[0].code,
        Some(RhinoLossCode::IntegrityFailure),
        "{bad_warnings:?}"
    );
}

#[test]
fn texture_outer_crc_mismatch_emits_integrity_failure_and_keeps_texture() {
    let mut bytes = texture_payload(2, &[]);
    let chunk = crate::chunks::chunk_at(&bytes, 0, bytes.len(), ArchiveVersion::V8, false)
        .expect("texture chunk");
    bytes[chunk.body().end] ^= 0xff;

    let mut losses = Vec::new();
    let value = parse_texture(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        ArchiveVersion::V8,
        42,
        &mut losses,
    )
    .expect("texture with stale outer CRC still decodes");
    assert!(value.file_reference.is_some());
    assert!(
        losses.iter().any(|loss| {
            loss.code == crate::loss::RhinoLossCode::IntegrityFailure.kind()
                && loss.message.contains("texture CRC mismatch")
        }),
        "{losses:?}"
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

#[test]
fn archive_60_minor_0_dimstyle_omits_arrow_block_uuids_at_or_below_cutoff() {
    // Build a minor-0 dimension style body truncated right after arrow_types
    // (dropping the three 16-byte arrow-block UUIDs and everything after minor 0).
    let attr = model_attributes_status_chunk([1, 1, 1, 1, 1], "dim60", &[]);
    let attr_len = attr.len();
    let full = dimension_style_with_attributes(attr, 0, &[]);
    let outer = crate::chunks::chunk_at(&full, 0, full.len(), ArchiveVersion::V6, false)
        .expect("outer dimstyle");
    let raw_body = &full[outer.body().start + 8..outer.body().end];
    let arrow_marker: Vec<u8> = [82_u32, 83, 84]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let end = raw_body
        .windows(arrow_marker.len())
        .position(|window| window == arrow_marker)
        .expect("arrow_types marker")
        + arrow_marker.len();
    let truncated = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V6,
        0,
        &raw_body[..end],
        std::slice::from_ref(&(0..attr_len)),
    );
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();

    let mut warnings = crate::loss::Diagnostics::new();
    let parsed = crate::presentation::parse_dimension_style(
        &ctx,
        &truncated,
        0..truncated.len(),
        crate::presentation::DimensionStyleStamp {
            archive: ArchiveVersion::V6,
            writer_version: Some(2_348_833_437),
        },
        crate::settings::MillimeterScale::IDENTITY,
        0,
        &mut warnings,
    )
    .expect("archive-60 minor-0 dimstyle at cutoff omits arrow block UUIDs");
    let value = cadmpeg_core::serde_erase::json::to_value(&parsed).expect("json record");
    assert!(
        value["controls"].get("arrow_block_uuids").is_none(),
        "{value:?}"
    );
    assert!(warnings.is_empty(), "{warnings:?}");

    for (label, archive, writer_version) in [
        (
            "post-cutoff archive 60",
            ArchiveVersion::V6,
            Some(2_348_833_438),
        ),
        ("unstamped archive 60", ArchiveVersion::V6, None),
        (
            "archive 70 at cutoff",
            ArchiveVersion::V7,
            Some(2_348_833_437),
        ),
    ] {
        assert!(
            crate::presentation::parse_dimension_style(
                &ctx,
                &truncated,
                0..truncated.len(),
                crate::presentation::DimensionStyleStamp {
                    archive,
                    writer_version,
                },
                crate::settings::MillimeterScale::IDENTITY,
                0,
                &mut crate::loss::Diagnostics::new(),
            )
            .is_err(),
            "{label} must require arrow block UUIDs"
        );
    }
}

#[test]
fn undefined_group_index_member_emits_loss() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let mut group_bytes = 1_i32.to_le_bytes().to_vec();
    group_bytes.extend(99_i32.to_le_bytes());
    let attrs = support::tagged_attributes(&[(18, group_bytes)], 0);
    let mut obj_body = support::short_chunk(archive, 0x0200_0071, 1);
    obj_body.extend(support::class_wrapper(
        archive,
        support::POINT_CLASS,
        &support::point_payload([1.0, 2.0, 3.0]),
    ));
    obj_body.extend(support::crc_chunk(archive, 0x0200_8072, &attrs));
    obj_body.extend(support::short_chunk(archive, 0x8200_007f, 0));
    let obj_rec = support::crc_chunk(archive, 0x2000_8070, &obj_body);
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            support::table(archive, 0x1000_0015, &[support::units_record(archive, 2)]),
            support::table(archive, 0x1000_0013, &[obj_rec]),
        ],
    );
    let result = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| { loss.message.contains("99") && loss.message.contains("group") }),
        "undefined group index 99 silently dropped: {:?}",
        result.report().losses
    );
}

#[test]
fn light_attenuation_converts_to_millimeter_basis() {
    let mut bytes = vec![0x1f];
    bytes.extend(1_i32.to_le_bytes());
    bytes.extend(4_i32.to_le_bytes());
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.extend(20.0_f64.to_le_bytes());
    bytes.extend([1, 2, 3, 4]);
    bytes.extend([5, 6, 7, 8]);
    bytes.extend([9, 10, 11, 12]);
    for value in [0.0_f64, 0.0, -1.0, 1.0, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0.25_f64.to_le_bytes());
    bytes.extend(16.0_f64.to_le_bytes());
    for value in [1.0_f64, 0.5, 0.25] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0.75_f64.to_le_bytes());
    bytes.extend(3_i32.to_le_bytes());
    bytes.extend([0x11; 16]);
    bytes.extend(utf16_bytes("meter light"));
    for value in [0.0_f64; 6] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(0.8_f64.to_le_bytes());
    let light = parse_light(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        0..bytes.len(),
        crate::test_support::millimeter_scale(1000.0),
        0,
        None,
    )
    .expect("light");
    assert_eq!(
        light.location,
        crate::test_support::finite_array([1000.0, 0.0, 0.0])
    );
    assert_eq!(
        light.attenuation,
        crate::test_support::finite_array([1.0, 5e-4, 2.5e-7])
    );
}

#[test]
fn legacy_text_style_with_non_nil_uuid_uses_uuid_in_id() {
    let bytes = legacy_text_style_bytes();
    let value = parse_text_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &bytes,
        TextStyleParseInput {
            range: 0..bytes.len(),
            archive: ArchiveVersion::V5,
            writer_version: Some(201_802_231),
            apple_runtime: false,
            source_offset: 42,
        },
        &mut Vec::new(),
    )
    .expect("legacy text style");
    let expected = format!(
        "rhino:presentation:text_style#{}",
        Uuid::from_wire([0x11; 16])
    );
    assert_eq!(value.id, expected);
}

#[test]
fn windows_bitmap_corrupted_crc_emits_integrity_failure() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let mut payload = 40_i32.to_le_bytes().to_vec(); // header_size
    payload.extend(1_i32.to_le_bytes()); // width
    payload.extend(1_i32.to_le_bytes()); // height
    payload.extend(1_u16.to_le_bytes()); // planes
    payload.extend(24_u16.to_le_bytes()); // bpp
    payload.extend(0_i32.to_le_bytes()); // compression
    payload.extend(4_i32.to_le_bytes()); // image_byte_len
    payload.extend(0_i32.to_le_bytes()); // ppm x
    payload.extend(0_i32.to_le_bytes()); // ppm y
    payload.extend(0_i32.to_le_bytes()); // colors_used
    payload.extend(0_i32.to_le_bytes()); // important_colors
                                         // Method 0 compressed buffer: len=4, WRONG crc, method=0, 4 bytes
    payload.extend(4_u32.to_le_bytes());
    payload.extend(0xdead_beef_u32.to_le_bytes());
    payload.push(0);
    payload.extend([1, 2, 3, 4]);
    let windows_bitmap_wire = Uuid::from_canonical([
        0x39, 0x04, 0x65, 0xeb, 0x37, 0x21, 0x11, 0xd4, 0x80, 0x0b, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ])
    .to_wire();
    let rec = support::crc_chunk(
        archive,
        0x2000_8090,
        &support::class_wrapper(archive, windows_bitmap_wire, &payload),
    );
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            support::table(archive, 0x1000_0015, &[]),
            support::table(archive, 0x1000_0016, &[rec]),
            support::table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind()),
        "corrupted bitmap buffer CRC produced no IntegrityFailure: {:?}",
        result.report().losses
    );
}

#[test]
fn inch_texture_mapping_scales_primitive_transform_to_millimeters() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let mut body = vec![0x33; 16];
    body.extend(1_u32.to_le_bytes());
    body.extend(2_u32.to_le_bytes());
    // m_Pxyz with 25.4 on the diagonal (maps 1 inch -> 25.4) so dividing input columns by 25.4 gives 1.0
    for index in 0..16 {
        let value = match index {
            0 | 5 | 10 => 25.4_f64,
            15 => 1.0_f64,
            _ => 0.0_f64,
        };
        body.extend(value.to_le_bytes());
    }
    for index in 0..16 {
        body.extend((if index % 5 == 0 { 1.0_f64 } else { 0.0 }).to_le_bytes());
    }
    body.extend(utf16_bytes("inch_planar"));
    let obj_start = body.len();
    body.extend(support::short_chunk(archive, 0x8002_7fff, 0));
    let obj_range = obj_start..body.len();
    body.extend(0_u32.to_le_bytes());
    body.push(1);
    let mapping = support::anonymous_chunk_excluding(archive, 1, &body, &[obj_range]);
    let rec = support::crc_chunk(
        archive,
        0x2000_807a,
        &support::class_wrapper(
            archive,
            crate::presentation::TEXTURE_MAPPING.to_wire(),
            &mapping,
        ),
    );
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            support::table(archive, 0x1000_0015, &[support::units_record(archive, 8)]), // inches
            support::table(archive, 0x1000_0025, &[rec]),
            support::table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode");
    let ns = result.ir().native.namespace_any("rhino").unwrap();
    let fields = ns.arenas()["texture_mappings"][0].fields().unwrap();
    assert_eq!(
        fields["primitive_transform"][0][0],
        cadmpeg_core::json!(1.0)
    );
}

#[test]
fn dimstyle_controls_decode_scale_font_and_mask_children() {
    // 1. Real ON_UnitSystem custom-unit chunk inside scale_value.
    let mut unit_body = 11_u32.to_le_bytes().to_vec(); // CustomUnits
    unit_body.extend(0.5_f64.to_le_bytes()); // meters_per_unit
    unit_body.extend(utf16_bytes("cubit")); // custom_unit_name
    let unit_chunk =
        crate::test_support::test_dump::anonymous_chunk(ArchiveVersion::V8, 0, &unit_body);
    let mut left_body = 1.0_f64.to_le_bytes().to_vec();
    left_body.extend(&unit_chunk);
    left_body.extend(1_i32.to_le_bytes()); // angle unit
    left_body.extend(1033_i32.to_le_bytes()); // locale
    left_body.extend(utf16_bytes("1"));
    left_body.extend(0_i32.to_le_bytes()); // string format
    let length_chunk = anonymous(1, &left_body);
    let mut scale_body = 2.0_f64.to_le_bytes().to_vec();
    scale_body.extend(0.5_f64.to_le_bytes());
    scale_body.extend(1033_i32.to_le_bytes());
    scale_body.extend(2_i32.to_le_bytes());
    scale_body.extend(1_i32.to_le_bytes());
    scale_body.extend(utf16_bytes("2:1"));
    scale_body.extend(&length_chunk);
    scale_body.extend(&length_chunk);
    scale_body.extend(1_i32.to_le_bytes());
    let scale_chunk = anonymous(1, &scale_body);

    // 2. Real font_characteristics chunk (minor 6) decoded via parse_font.
    let wide = crc_chunk(
        ArchiveVersion::V8,
        crate::presentation::UTF8_STRING_CHUNK,
        &[1, b'A', b'r', b'i', b'a', b'l'],
    );
    let panose = crc_chunk(
        ArchiveVersion::V8,
        0x4000_8000,
        &[1, 0, 0, 0, 1, 0, 0, 0, 2, 0, 5, 3, 0, 0, 0, 0, 0, 0],
    );
    let mut font_body = 0_u32.to_le_bytes().to_vec();
    let wide_start = font_body.len();
    font_body.extend(&wide);
    let wide_range = wide_start..font_body.len();
    font_body.extend(utf16_bytes("Arial"));
    font_body.extend(utf16_bytes("Arial desc"));
    font_body.extend(400_i32.to_le_bytes());
    font_body.extend(0.0_f64.to_le_bytes());
    font_body.extend(12.0_f64.to_le_bytes());
    font_body.push(0);
    for _ in 0..10 {
        font_body.extend(utf16_bytes(""));
    }
    let panose_start = font_body.len();
    font_body.extend(&panose);
    let panose_range = panose_start..font_body.len();
    font_body.push(0);
    let font_chunk = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        6,
        &font_body,
        &[wide_range, panose_range],
    );

    // 3. Real text_mask chunk.
    let mut mask_body = vec![1_u8]; // draw_mask = true
    mask_body.extend(1_i32.to_le_bytes()); // mask_type = solid
    mask_body.extend([10, 20, 30, 0]); // mask_color
    mask_body.extend(2.5_f64.to_le_bytes()); // mask_border
    mask_body.extend(1_i32.to_le_bytes()); // mask_frame
    let mask_chunk = anonymous(1, &mask_body);

    // Splice all three chunks into a full dimension style and decode end-to-end.
    let attr = model_attributes_status_chunk([1, 1, 1, 1, 1], "dim", &[]);
    let attr_len = attr.len();
    let raw = dimension_style_with_attributes(attr, 11, &[]);
    let outer_raw = crate::chunks::chunk_at(&raw, 0, raw.len(), ArchiveVersion::V8, false)
        .expect("outer dimstyle");
    let old_body = &raw[outer_raw.body().start + 8..outer_raw.body().end];
    let marker = anonymous(0, &[]);
    let mut positions = Vec::new();
    let mut cursor = attr_len;
    for _ in 0..3 {
        let pos = old_body[cursor..]
            .windows(marker.len())
            .position(|window| window == marker)
            .expect("placeholder child chunk");
        let start = cursor + pos;
        let end = start + marker.len();
        positions.push(start..end);
        cursor = end;
    }
    let mut body = old_body[..positions[0].start].to_vec();
    let mut excluded = std::iter::once(0..attr_len).collect::<Vec<_>>();
    for (index, replacement) in [scale_chunk, font_chunk, mask_chunk]
        .into_iter()
        .enumerate()
    {
        let start = body.len();
        body.extend(&replacement);
        excluded.push(start..body.len());
        let gap_end = positions
            .get(index + 1)
            .map_or(old_body.len(), |next| next.start);
        body.extend(&old_body[positions[index].end..gap_end]);
    }
    let dimstyle = crate::test_support::test_dump::anonymous_chunk_excluding(
        ArchiveVersion::V8,
        11,
        &body,
        &excluded,
    );
    let mut warnings = crate::loss::Diagnostics::new();
    let parsed = crate::presentation::parse_dimension_style(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &dimstyle,
        0..dimstyle.len(),
        crate::presentation::DimensionStyleStamp {
            archive: ArchiveVersion::V8,
            writer_version: Some(202_608_010),
        },
        crate::settings::MillimeterScale::IDENTITY,
        0,
        &mut warnings,
    )
    .expect("parse dimension style end-to-end");
    let json = cadmpeg_core::serde_erase::json::to_value(&parsed).expect("serialize dimstyle");
    let controls = &json["controls"];
    assert_eq!(
        controls["scale_value"]["decoded"]["left_to_right_scale"],
        cadmpeg_core::json!(2.0)
    );
    assert_eq!(
        controls["scale_value"]["decoded"]["text"],
        cadmpeg_core::json!("2:1")
    );
    assert_eq!(
        controls["scale_value"]["decoded"]["left_length"]["length"],
        cadmpeg_core::json!(1.0)
    );
    assert_eq!(
        controls["scale_value"]["decoded"]["left_length"]["unit_system"],
        cadmpeg_core::json!(11)
    );
    assert_eq!(
        controls["scale_value"]["decoded"]["left_length"]["meters_per_unit"],
        cadmpeg_core::json!(0.5)
    );
    assert_eq!(
        controls["scale_value"]["decoded"]["left_length"]["custom_unit_name"],
        cadmpeg_core::json!("cubit")
    );
    assert_eq!(
        controls["font_characteristics"]["decoded"]["windows_logfont_name"],
        cadmpeg_core::json!("Arial")
    );
    assert_eq!(
        controls["text_mask"]["decoded"]["draw_mask"],
        cadmpeg_core::json!(true)
    );
    assert_eq!(
        controls["text_mask"]["decoded"]["mask_type"],
        cadmpeg_core::json!(1)
    );
    assert_eq!(
        controls["text_mask"]["decoded"]["mask_color"],
        cadmpeg_core::json!([10, 20, 30, 0])
    );
    assert_eq!(
        controls["text_mask"]["decoded"]["mask_border"],
        cadmpeg_core::json!(2.5)
    );
    assert_eq!(
        controls["text_mask"]["decoded"]["mask_frame"],
        cadmpeg_core::json!(1)
    );
    assert!(warnings.is_empty(), "{warnings:?}");
}

#[test]
fn light_record_without_attributes_drains_wrapper_crc_warning() {
    let mut wrapper = crate::test_support::test_dump::class_wrapper(
        ArchiveVersion::V8,
        crate::presentation::LIGHT.to_wire(),
        &[0x10],
    );
    // Flip the class-data CRC byte (before the trailing 12-byte TCODE_CLASS_END).
    let crc_byte = wrapper.len() - 12 - 1;
    wrapper[crc_byte] ^= 1;
    wrapper.extend(crate::test_support::test_dump::short_chunk(
        ArchiveVersion::V8,
        crate::presentation::LIGHT_RECORD_END,
        0,
    ));
    let record = crate::records::Record::long(0x2000_8070, 0..wrapper.len(), 0..wrapper.len());
    let mut losses = Vec::new();
    let parsed = crate::presentation::parse_light_record_attributes(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &wrapper,
        &record,
        ArchiveVersion::V8,
        None,
        &mut losses,
    )
    .expect("wrapper CRC mismatch should not abort light attributes scan");
    assert!(parsed.is_none());
    assert!(
        losses
            .iter()
            .any(|loss| loss.code == RhinoLossCode::IntegrityFailure.kind()),
        "expected drained IntegrityFailure warning when attributes are absent: {losses:?}"
    );
}
