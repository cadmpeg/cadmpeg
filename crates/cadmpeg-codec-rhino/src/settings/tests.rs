// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::disallowed_methods)]

use crate::chunks::{ArchiveVersion, BoundedReader};
use crate::class_wrapper::ClassUserdata;
use crate::loss::Diagnostics;
use crate::settings;
use crate::test_support::object_rendering_with_minors;
use crate::test_support::test_dump::{crc_chunk, metadata_record, utf16_bytes};
use crate::wire::Uuid;

fn parse_test_metadata(
    data: &[u8],
    archive: ArchiveVersion,
    tables: &[crate::records::Table],
    warnings: &mut Diagnostics,
) -> settings::DocumentMetadata {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        data,
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    settings::parse_metadata(&ctx, data, archive, tables, warnings).expect("parse metadata")
}

fn parse_test_extensions(
    payload: &[u8],
    descriptor: &ClassUserdata,
    archive: ArchiveVersion,
    parent_id: Option<Uuid>,
) -> Result<Vec<settings::LayerPerViewportSettings>, crate::chunks::FramingError> {
    let mut warnings = Diagnostics::new();
    settings::parse_layer_extensions(payload, descriptor, archive, parent_id, &mut warnings)
}

const TABLE_FRAMING: usize = 8;

fn metadata_table(
    typecode: u32,
    len: usize,
    records: Vec<crate::records::Record>,
) -> crate::records::Table {
    let record_count = records.len();
    crate::records::Table::new(
        typecode,
        0..len + TABLE_FRAMING,
        0..len,
        records,
        record_count,
        std::collections::BTreeMap::new(),
    )
    .expect("a fixture table body lies inside its framing")
}

#[test]
fn retained_utf16_preserves_surrogates() {
    let bytes = utf16_bytes("é😀");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("bounded UTF-16 reader");
    assert_eq!(
        settings::utf16_retained(&ctx, &mut reader, "Rhino test UTF-16 text")
            .expect("valid UTF-16 text"),
        "é😀"
    );
}

#[test]
fn unit_binding_scales_every_unit_but_an_unset_or_missing_one() {
    let physical = settings::UnitsAndTolerances {
        unit: settings::UnitSystem::Standard(settings::StandardUnit::Inches),
        absolute_tolerance: Some(crate::test_support::positive(0.01)),
        absolute_tolerance_millimeters: cadmpeg_ir::scalar::PositiveLength::new(0.01 * 25.4),
        angular_tolerance: Some(crate::test_support::positive_angle(0.1)),
        relative_tolerance: Some(crate::test_support::positive(0.01)),
        distance_display: None,
    };
    let none = settings::UnitsAndTolerances {
        unit: settings::UnitSystem::None,
        ..physical.clone()
    };
    let unavailable = settings::UnitsAndTolerances {
        unit: settings::UnitSystem::Unset,
        ..physical
    };

    assert_eq!(
        settings::UnitBinding::from_units(Some(&physical)),
        settings::UnitBinding::Millimeters(settings::StandardUnit::Inches.into())
    );
    assert_eq!(
        settings::UnitBinding::from_units(Some(&none)),
        settings::UnitBinding::Millimeters(settings::MillimeterScale::IDENTITY)
    );
    assert_eq!(
        settings::UnitBinding::from_units(Some(&unavailable)),
        settings::UnitBinding::Unavailable
    );
    assert_eq!(
        settings::UnitBinding::from_units(None),
        settings::UnitBinding::Unavailable
    );
    assert_eq!(
        settings::UnitBinding::from_units(Some(&physical)).neutral_scale(),
        Some(settings::MillimeterScale::from(
            settings::StandardUnit::Inches
        ))
    );
    assert_eq!(settings::UnitBinding::Unavailable.neutral_scale(), None);
}

#[test]
pub(crate) fn parses_units_with_single_scale_transfer_and_legacy_order() {
    let mut body = Vec::new();
    body.extend(100_i32.to_le_bytes());
    body.extend(8_i32.to_le_bytes());
    body.extend(0.5_f64.to_le_bytes());
    body.extend(0.01_f64.to_le_bytes());
    body.extend(0.001_f64.to_le_bytes());
    let (data, record) = metadata_record(0x2000_8031, body);
    let units = settings::parse_units(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &record,
        &mut Diagnostics::new(),
    )
    .expect("required invariant");
    assert_eq!(units.millimeters_per_unit(), Some(25.4));
    assert_eq!(
        units.absolute_tolerance,
        Some(crate::test_support::positive(0.5))
    );
    assert_eq!(
        units
            .absolute_tolerance_millimeters()
            .map(cadmpeg_ir::scalar::PositiveLength::get),
        Some(12.7)
    );
    assert_eq!(
        units.angular_tolerance,
        Some(crate::test_support::positive_angle(0.01))
    );
    assert_eq!(
        units.relative_tolerance,
        Some(crate::test_support::positive(0.001))
    );

    let mut legacy = Vec::new();
    legacy.extend(1_i32.to_le_bytes());
    legacy.extend(2_i32.to_le_bytes());
    legacy.extend(0.5_f64.to_le_bytes());
    legacy.extend(0.002_f64.to_le_bytes());
    legacy.extend(0.01_f64.to_le_bytes());
    let (data, record) = metadata_record(0x2000_8031, legacy);
    let units = settings::parse_units(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &record,
        &mut Diagnostics::new(),
    )
    .expect("required invariant");
    assert_eq!(
        units.relative_tolerance,
        Some(crate::test_support::positive(0.002))
    );
    assert_eq!(
        units.angular_tolerance,
        Some(crate::test_support::positive_angle(0.01))
    );
}

fn custom_units_body() -> Vec<u8> {
    let mut body = 102_i32.to_le_bytes().to_vec();
    body.extend(11_i32.to_le_bytes());
    body.extend(0.5_f64.to_le_bytes());
    body.extend(0.01_f64.to_le_bytes());
    body.extend(0.001_f64.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(3_i32.to_le_bytes());
    body.extend(0.001_f64.to_le_bytes());
    body.extend(utf16_bytes("custom"));
    body
}

#[test]
fn discarded_page_units_keep_the_standard_scale() {
    let data = custom_units_body();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut reader = BoundedReader::new(&data, 0, data.len()).expect("unit bounds");
    let units = settings::parse_units_reader(&ctx, &mut reader, false, None)
        .expect("discarded custom name");
    assert_eq!(units.millimeters_per_unit(), Some(1.0));
}

#[test]
fn rejects_custom_scale_and_tolerance_products_that_overflow() {
    let mut scale_overflow = Vec::new();
    scale_overflow.extend(102_i32.to_le_bytes());
    scale_overflow.extend(11_i32.to_le_bytes());
    scale_overflow.extend(1.0_f64.to_le_bytes());
    scale_overflow.extend(0.01_f64.to_le_bytes());
    scale_overflow.extend(0.1_f64.to_le_bytes());
    scale_overflow.extend(0_i32.to_le_bytes());
    scale_overflow.extend(2_i32.to_le_bytes());
    scale_overflow.extend(1.0e308_f64.to_le_bytes());
    scale_overflow.extend(1_u32.to_le_bytes());
    scale_overflow.extend([0_u8, 0]);
    let (data, record) = metadata_record(0x2000_8031, scale_overflow);
    let error = settings::parse_units(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &record,
        &mut Diagnostics::new(),
    )
    .expect_err("overflowing custom unit scale");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { ref message, .. }
                if message.contains("custom unit scale")
        ),
        "{error:?}"
    );

    let mut tolerance_overflow = Vec::new();
    tolerance_overflow.extend(102_i32.to_le_bytes());
    tolerance_overflow.extend(11_i32.to_le_bytes());
    tolerance_overflow.extend(1.0e308_f64.to_le_bytes());
    tolerance_overflow.extend(0.01_f64.to_le_bytes());
    tolerance_overflow.extend(0.1_f64.to_le_bytes());
    tolerance_overflow.extend(0_i32.to_le_bytes());
    tolerance_overflow.extend(2_i32.to_le_bytes());
    tolerance_overflow.extend(1.0e100_f64.to_le_bytes());
    tolerance_overflow.extend(1_u32.to_le_bytes());
    tolerance_overflow.extend([0_u8, 0]);
    let (data, record) = metadata_record(0x2000_8031, tolerance_overflow);
    let error = settings::parse_units(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &record,
        &mut Diagnostics::new(),
    )
    .expect_err("overflowing scaled absolute tolerance");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { ref message, .. }
                if message.contains("scaled absolute tolerance")
        ),
        "{error:?}"
    );
}

const LAYER_PARENT_DIALECT: &str = "layer parent link and expanded state were read without";

fn layer_metadata_with_extension(extension: &[u8]) -> settings::DocumentMetadata {
    let (metadata, warnings) = layer_metadata(extension, None);
    assert!(
        warnings
            .iter()
            .all(|warning| warning.contains(LAYER_PARENT_DIALECT)),
        "{warnings:?}"
    );
    metadata
}

fn layer_metadata(
    extension: &[u8],
    writer_version: Option<i64>,
) -> (settings::DocumentMetadata, Diagnostics) {
    layer_metadata_with_record_count(extension, writer_version, 1)
}

fn layer_metadata_with_record_count(
    extension: &[u8],
    writer_version: Option<i64>,
    record_count: usize,
) -> (settings::DocumentMetadata, Diagnostics) {
    layer_metadata_with_record_count_and_id(extension, writer_version, record_count, [0; 16])
}

fn layer_metadata_with_record_count_and_id(
    extension: &[u8],
    writer_version: Option<i64>,
    record_count: usize,
    id: [u8; 16],
) -> (settings::DocumentMetadata, Diagnostics) {
    let (data, tables) = layer_fixture(extension, writer_version, record_count, id, &[]);
    let mut warnings = Diagnostics::new();
    let metadata = parse_test_metadata(&data, ArchiveVersion::V8, &tables, &mut warnings);
    (metadata, warnings)
}

fn layer_fixture(
    extension: &[u8],
    writer_version: Option<i64>,
    record_count: usize,
    id: [u8; 16],
    userdata: &[u8],
) -> (Vec<u8>, Vec<crate::records::Table>) {
    let archive = ArchiveVersion::V8;
    let mut payload = vec![0x1f];
    payload.extend(0_i32.to_le_bytes());
    payload.extend(7_i32.to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend((-1_i32).to_le_bytes());
    payload.extend(0_i32.to_le_bytes());
    payload.extend([0, 0, 0, 255]);
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0_i16.to_le_bytes());
    payload.extend(0.0_f64.to_le_bytes());
    payload.extend(1.0_f64.to_le_bytes());
    payload.extend(utf16_bytes("L"));
    payload.push(1);
    payload.extend((-1_i32).to_le_bytes());
    payload.extend([0, 0, 0, 255]);
    payload.extend(0.0_f64.to_le_bytes());
    payload.push(0);
    payload.extend(id);
    payload.extend(if writer_version.is_some() {
        [0x44; 16]
    } else {
        [0; 16]
    });
    payload.push(1);
    payload.extend(crc_chunk(
        archive,
        0x4000_8000,
        &[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    ));
    payload.extend([0; 16]);
    payload.extend_from_slice(extension);

    let class_uuid = [
        0x13, 0x98, 0x80, 0x95, 0x85, 0xe9, 0xd3, 0x11, 0xbf, 0xe5, 0x00, 0x10, 0x83, 0x01, 0x22,
        0xf0,
    ];
    let class = crate::test_support::test_dump::class_wrapper_with_userdata(
        archive, class_uuid, &payload, userdata,
    );
    let (data, record) = metadata_record(0x2000_8050, class);
    let table = metadata_table(0x1000_0011, data.len(), vec![record; record_count]);
    let mut tables = Vec::new();
    if let Some(value) = writer_version {
        tables.push(metadata_table(
            0x1000_0014,
            0,
            vec![crate::records::Record::short(0xa000_0026, 0..0, value)],
        ));
    }
    tables.push(table);
    (data, tables)
}

#[test]
fn unstamped_layer_charges_the_parent_link_stamp_loss() {
    let (unstamped_metadata, unstamped) = layer_metadata(&[0], None);
    assert_eq!(unstamped_metadata.layers.len(), 1, "{unstamped:?}");
    assert_eq!(
        unstamped_metadata.layers[0]
            .hierarchy
            .map(|hierarchy| hierarchy.parent_id),
        Some(Uuid::nil())
    );
    assert_eq!(
        unstamped_metadata.layers[0]
            .hierarchy
            .map(|hierarchy| hierarchy.expanded),
        Some(true)
    );
    assert!(
        unstamped_metadata
            .losses
            .iter()
            .any(|loss| loss.message.contains(LAYER_PARENT_DIALECT)),
        "{:?}",
        unstamped_metadata.losses
    );

    let (stamped_metadata, stamped) = layer_metadata(&[0], Some(200_912_010));
    assert_eq!(stamped_metadata.layers.len(), 1, "{stamped:?}");
    assert_eq!(
        stamped_metadata.layers[0]
            .hierarchy
            .map(|hierarchy| hierarchy.parent_id),
        Some(Uuid::from_canonical([0x44; 16]))
    );
    assert_eq!(
        stamped_metadata.layers[0]
            .hierarchy
            .map(|hierarchy| hierarchy.expanded),
        Some(true)
    );
    assert!(
        !stamped
            .iter()
            .any(|warning| warning.contains(LAYER_PARENT_DIALECT)),
        "{stamped:?}"
    );
}

#[test]
fn duplicate_layer_indexes_are_preserved_and_reported() {
    let (metadata, warnings) = layer_metadata_with_record_count(&[0], None, 2);

    assert_eq!(metadata.layers.len(), 2, "{warnings:?}");
    assert!(metadata.layers.iter().all(|layer| layer.index == 7));
    assert!(
        warnings.iter().any(|warning| {
            warning.contains(
                "duplicate layer index 7 occurs 2 times; raw indexes preserved and references resolve to the first record",
            )
        }),
        "{warnings:?}"
    );
}

#[test]
fn nil_layer_uuid_is_source_absence_and_is_retained_per_record() {
    let (metadata, warnings) = layer_metadata_with_record_count_and_id(&[0], None, 2, [0; 16]);

    assert_eq!(metadata.layers.len(), 2, "{warnings:?}");
    assert!(metadata.layers.iter().all(|layer| layer.id.is_none()));
    assert_eq!(metadata.opaque_records.len(), 2);
    assert!(!warnings
        .iter()
        .any(|warning| warning.contains("duplicate layer UUID")));
}

#[test]
fn duplicate_non_nil_layer_uuids_remain_ambiguous() {
    let id = [0x44; 16];
    let (metadata, warnings) = layer_metadata_with_record_count_and_id(&[0], None, 2, id);

    assert_eq!(metadata.layers.len(), 2, "{warnings:?}");
    assert!(metadata
        .layers
        .iter()
        .all(|layer| layer.id == Some(Uuid::from_canonical(id))));
    assert!(warnings.iter().any(|warning| {
        warning.code == Some(crate::loss::RhinoLossCode::DuplicateRecordResolved)
            && warning.contains("duplicate layer UUID")
    }));
    assert!(metadata.opaque_records.is_empty());
}

#[test]
fn duplicate_layer_parent_uuid_is_reported_as_ambiguous() {
    let (mut metadata, _) = layer_metadata(&[0], Some(200_912_010));
    let parent = Uuid::from_canonical([0x44; 16]);
    metadata.layers[0].id = Some(parent);
    let mut duplicate = metadata.layers[0].clone();
    duplicate.index = 8;
    metadata.layers.push(duplicate);

    let mut warnings = Diagnostics::new();
    super::report_layer_parent_references(&metadata.layers, &mut warnings)
        .expect("valid layer parent references");

    assert!(
        warnings.iter().any(|warning| {
            warning.code == Some(crate::loss::RhinoLossCode::DuplicateRecordResolved)
                && warning.contains("repeated parent UUID")
                && warning.contains("2 layer records")
                && warning.contains("first record")
        }),
        "{warnings:?}"
    );
}

fn layer_metadata_with_description(description: &str) -> settings::DocumentMetadata {
    let mut extension = vec![37];
    extension.extend(utf16_bytes(description));
    extension.push(0);
    layer_metadata_with_extension(&extension)
}

#[test]
fn layer_description_uses_opennurbs_trim_set() {
    for (description, expected) in [
        ("\u{1680}description\u{1680}", "\u{1680}description\u{1680}"),
        ("\u{205f}description\u{205f}", "\u{205f}description\u{205f}"),
        ("\u{3000}description\u{3000}", "\u{3000}description\u{3000}"),
        (" description ", "description"),
    ] {
        let metadata = layer_metadata_with_description(description);
        assert_eq!(metadata.layers.len(), 1);
        assert_eq!(metadata.layers[0].description.as_deref(), Some(expected));
        assert_eq!(metadata.layers[0].extension_items, vec![37]);
    }
}

#[test]
fn rendering_attributes_reject_negative_version_minors_at_each_nested_gate() {
    for (label, bytes) in [
        ("outer", object_rendering_with_minors(-1, 0, None, None)),
        ("material", object_rendering_with_minors(1, -1, None, None)),
        (
            "mapping",
            object_rendering_with_minors(1, 0, Some(-1), None),
        ),
        (
            "channel",
            object_rendering_with_minors(1, 0, Some(0), Some(-1)),
        ),
    ] {
        let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("rendering chunk");
        let mut warnings = Diagnostics::new();
        let result = settings::parse_rendering_attributes(
            &bytes,
            &mut reader,
            ArchiveVersion::V8,
            settings::RenderingAttributesKind::Object,
            &mut warnings,
        );
        assert!(
            matches!(
                result,
                Err(crate::chunks::FramingError::Unsupported { ref message, .. })
                    if message.starts_with("unsupported rendering")
            ),
            "negative {label} minor was admitted or wrong error: {result:?}"
        );
    }
}

#[test]
fn scaled_coordinate_refuses_nonfinite_inputs_and_overflowing_products() {
    use super::Unscaled;
    let scale = crate::test_support::millimeter_scale(25.4);
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            super::scaled_coordinate(value, scale),
            Err(Unscaled::NonFinite),
            "{value}"
        );
    }
    assert_eq!(
        super::scaled_coordinate(2.0, scale),
        Ok(crate::test_support::finite(50.8))
    );

    let huge = crate::test_support::millimeter_scale(f64::MAX);
    assert_eq!(
        super::scaled_coordinate(f64::MAX, huge),
        Err(Unscaled::Overflow)
    );
    assert_eq!(
        super::scaled_point([1.0, f64::MAX, 0.0], huge),
        Err(Unscaled::Overflow)
    );
    assert_eq!(
        super::scaled_point([1.0, f64::MAX, f64::NAN], huge),
        Err(Unscaled::NonFinite)
    );

    let mut bytes = vec![0xaa; 3];
    let offset = bytes.len();
    bytes.extend(f64::MAX.to_le_bytes());
    let mut reader = BoundedReader::new(&bytes, offset, bytes.len()).expect("reader");
    let err = super::read_scaled_length(&mut reader, huge, "span").expect_err("overflow");
    assert!(
        matches!(err, crate::chunks::FramingError::Unsupported { offset: reported, .. } if reported == offset),
        "expected offset {offset}, got {err:?}"
    );
}

#[test]
fn layer_extensions_checks_nested_anonymous_checksums() {
    let archive = ArchiveVersion::V5;
    let mut entry_body = 1_i32.to_le_bytes().to_vec();
    entry_body.extend(2_i32.to_le_bytes());
    entry_body.extend(0_u32.to_le_bytes());
    let mut entry = crc_chunk(archive, 0x4000_8000, &entry_body);
    let mut outer_body = 1_i32.to_le_bytes().to_vec();
    outer_body.extend(0_i32.to_le_bytes());
    outer_body.extend(1_i32.to_le_bytes());
    let entry_start = outer_body.len();
    outer_body.extend(&entry);
    let entry_end = outer_body.len();
    let valid = crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &outer_body,
        std::slice::from_ref(&(entry_start..entry_end)),
    );
    let make_descriptor = |len: usize| ClassUserdata {
        range: 0..len,
        version: (2, 2),
        class_uuid: settings::LAYER_EXTENSIONS,
        item_uuid: settings::LAYER_EXTENSIONS,
        copy_count: 1,
        transform_range: 0..0,
        application_uuid: None,
        save_context: None,
        payload_range: 0..len,
    };
    let mut warnings = Diagnostics::new();
    settings::parse_layer_extensions(
        &valid,
        &make_descriptor(valid.len()),
        archive,
        None,
        &mut warnings,
    )
    .expect("valid layer extensions");
    assert!(warnings.is_empty(), "{warnings:?}");

    let entry_crc = entry.len() - 1;
    entry[entry_crc] ^= 1;
    let mut bad_entry_body = 1_i32.to_le_bytes().to_vec();
    bad_entry_body.extend(0_i32.to_le_bytes());
    bad_entry_body.extend(1_i32.to_le_bytes());
    bad_entry_body.extend(&entry);
    let bad_entry = crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x4000_8000,
        &bad_entry_body,
        std::slice::from_ref(&(entry_start..entry_end)),
    );
    let mut warnings = Diagnostics::new();
    settings::parse_layer_extensions(
        &bad_entry,
        &make_descriptor(bad_entry.len()),
        archive,
        None,
        &mut warnings,
    )
    .expect("bad entry CRC still parses");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );

    let mut bad_outer = valid;
    let last = bad_outer.len() - 1;
    bad_outer[last] ^= 1;
    let mut warnings = Diagnostics::new();
    settings::parse_layer_extensions(
        &bad_outer,
        &make_descriptor(bad_outer.len()),
        archive,
        None,
        &mut warnings,
    )
    .expect("bad outer CRC still parses");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );
}

#[test]
fn anonymous_settings_payload_checksum_mismatch_warns() {
    let archive = ArchiveVersion::V5;
    let mut body = 1_i32.to_le_bytes().to_vec();
    body.extend(0_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    body.extend(0_i32.to_le_bytes());
    let mut bytes = crc_chunk(archive, 0x4000_8000, &body);
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    let mut reader = BoundedReader::new(&bytes, 0, bytes.len()).expect("reader");
    let mut warnings = Diagnostics::new();
    settings::parse_subd_display_parameters(&bytes, &mut reader, archive, &mut warnings)
        .expect("bad CRC still parses");
    assert_eq!(
        warnings
            .iter()
            .filter(|w| w.code == Some(crate::loss::RhinoLossCode::IntegrityFailure))
            .count(),
        1
    );
}

mod embedded_records;
mod rendering_checksums;

#[test]
fn units_with_zero_tolerance_preserves_valid_unit_scale() {
    let mut bytes = Vec::new();
    bytes.extend(102_i32.to_le_bytes());
    bytes.extend(2_i32.to_le_bytes()); // millimeters
    bytes.extend(0.0_f64.to_le_bytes()); // invalid zero absolute tolerance
    bytes.extend(0.01_f64.to_le_bytes());
    bytes.extend(0.1_f64.to_le_bytes());
    bytes.extend(0_i32.to_le_bytes());
    bytes.extend(2_i32.to_le_bytes());
    bytes.extend(0.001_f64.to_le_bytes());
    bytes.extend(utf16_bytes(""));
    let (data, record) = metadata_record(0x2000_8031, bytes);
    let mut warnings = Diagnostics::new();
    let parsed = settings::parse_units(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &data,
        &record,
        &mut warnings,
    );
    let units = parsed.expect("valid unit millimeters must survive zero tolerance");
    assert_eq!(units.millimeters_per_unit(), Some(1.0));
    assert_eq!(units.absolute_tolerance, None);
    assert!(
        warnings
            .iter()
            .any(|w| w.code == Some(crate::loss::RhinoLossCode::RedundantFieldRepaired)),
        "zero tolerance repair must warn: {warnings:?}"
    );
}

#[test]
fn duplicate_layer_uuid_diagnostic_matches_first_holder_ownership() {
    let id = [0x44; 16];
    let (metadata, warnings) = layer_metadata_with_record_count_and_id(&[0], None, 2, id);
    let msg = warnings
        .messages()
        .find(|message| message.contains("duplicate layer UUID"))
        .expect("duplicate layer UUID warning");
    assert!(
        msg.contains("first record owns archive identity"),
        "diagnostic should match openNURBS first-holder ownership: {msg}"
    );
    let keys = crate::presentation::layer_keys(&metadata.layers);
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0].uuid, Some(Uuid::from_canonical(id)));
    assert_eq!(keys[1].uuid, None);
    assert!(keys[1].key.starts_with("index-7-offset-"));
}

#[test]
fn earth_anchor_applies_legacy_zero_reset_unset_and_finiteness_checks() {
    use crate::test_support::test_dump as support;

    let chunk_for = |minor: i32, coords: [f64; 3]| {
        let mut body = Vec::new();
        for val in coords {
            body.extend(val.to_le_bytes());
        }
        for val in [0.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0] {
            body.extend(val.to_le_bytes());
        }
        if minor >= 1 {
            body.extend(0_i32.to_le_bytes());
            body.extend([0_u8; 16]);
            for _ in 0..4 {
                body.extend(utf16_bytes(""));
            }
        }
        if minor >= 2 {
            body.extend(0_i32.to_le_bytes());
        }
        support::anonymous_chunk(ArchiveVersion::V8, minor, &body)
    };
    let run = |bytes: &[u8], writer_version: Option<i64>| {
        let mut reader = BoundedReader::new(bytes, 0, bytes.len()).expect("reader");
        let mut warnings = Diagnostics::new();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let result = super::parse_earth_anchor(
            &ctx,
            bytes,
            &mut reader,
            ArchiveVersion::V8,
            writer_version,
            &mut warnings,
        );
        (result, warnings)
    };

    let zero_v1 = chunk_for(1, [0.0, 0.0, 0.0]);
    let (res, warn) = run(&zero_v1, Some(2_348_834_428));
    assert_eq!(res.expect("old writer zero"), (None, false));
    assert!(warn.is_empty(), "{warn:?}");

    let (res, warn) = run(&zero_v1, Some(2_348_834_429));
    assert_eq!(
        res.expect("new writer zero"),
        (
            Some(super::EarthAnchor {
                version: (1, 1),
                latitude: 0.0,
                longitude: 0.0,
                elevation: 0.0,
                model_point: [0.0, 0.0, 0.0],
                model_north: [0.0, 1.0, 0.0],
                model_east: [1.0, 0.0, 0.0],
                legacy_elevation_reference: Some(0),
                anchor_uuid: None,
                name: Some(String::new()),
                description: Some(String::new()),
                url: Some(String::new()),
                url_tag: Some(String::new()),
                earth_coordinate_system: None,
            }),
            false,
        )
    );
    assert!(warn.is_empty(), "{warn:?}");

    let (res, warn) = run(&zero_v1, None);
    assert_eq!(res.expect("unstamped zero"), (None, false));
    assert!(warn
        .iter()
        .any(|w| { w.code == Some(crate::loss::RhinoLossCode::SourceWriterStampUnverified) }));

    let zero_v2 = chunk_for(2, [0.0, 0.0, 0.0]);
    let (res, _) = run(&zero_v2, Some(2_348_834_428));
    assert!(res.expect("minor 2 zero").0.is_some());

    let unset = chunk_for(2, [-1.234_321_012_343_21e308, 0.0, 0.0]);
    assert_eq!(
        run(&unset, Some(2_348_834_429)).0.expect("unset"),
        (None, false)
    );

    for coords in [[f64::NAN, 0.0, 0.0], [0.0, f64::INFINITY, 0.0]] {
        let (result, warnings) = run(&chunk_for(2, coords), Some(2_348_834_429));
        assert_eq!(
            result.expect("the settings record stays readable"),
            (None, false)
        );
        assert_eq!(warnings.iter().count(), 1, "{warnings:?}");
    }
}

#[test]
fn settings_mesh_plugin_attributes_and_earth_anchor_transfer_typed_native_records() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let render_mesh_rec =
        support::crc_chunk(archive, 0x2000_8032, &support::mesh_parameters(archive));
    let analysis_mesh_rec =
        support::crc_chunk(archive, 0x2000_8033, &support::mesh_parameters(archive));
    let mut plugin_body = vec![0x10];
    plugin_body.extend(1_i32.to_le_bytes());
    let mut pref = [0x55; 16].to_vec();
    pref.extend(1_i32.to_le_bytes());
    for text in ["PluginA", "1.2.3", "plugin_a.rhp"] {
        pref.extend(utf16_bytes(text));
    }
    for text in [
        "Org",
        "Addr",
        "US",
        "555-0100",
        "dev@example.invalid",
        "https://example.invalid",
        "https://example.invalid/update",
        "555-0101",
    ] {
        pref.extend(utf16_bytes(text));
    }
    for value in [2_i32, 700, 12] {
        pref.extend(value.to_le_bytes());
    }
    plugin_body.extend(support::anonymous_chunk(archive, 2, &pref));
    let plugin_rec = support::crc_chunk(archive, 0x2000_8135, &plugin_body);

    let mut attrs_body = vec![0x17];
    attrs_body.extend(2.5_f64.to_le_bytes());
    attrs_body.extend([10, 20, 30, 40]);
    attrs_body.extend([1_i32, 3, 2].into_iter().flat_map(i32::to_le_bytes));
    let mut page_units = 100_i32.to_le_bytes().to_vec();
    page_units.extend(2_i32.to_le_bytes());
    page_units.extend(0.01_f64.to_le_bytes());
    page_units.extend(0.01_f64.to_le_bytes());
    page_units.extend(0.1_f64.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 0, &page_units));
    attrs_body.extend([0x66; 16]);
    for coord in [1.0_f64, 2.0, 3.0] {
        attrs_body.extend(coord.to_le_bytes());
    }
    let mut anchor = Vec::new();
    for val in [47.6_f64, -122.3, 12.0] {
        anchor.extend(val.to_le_bytes());
    }
    for val in [4.0_f64, 5.0, 6.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0] {
        anchor.extend(val.to_le_bytes());
    }
    anchor.extend(1_i32.to_le_bytes());
    anchor.extend([0x77; 16]);
    for text in ["Anchor", "Desc", "https://example.invalid/a", "Tag"] {
        anchor.extend(utf16_bytes(text));
    }
    anchor.extend(5_i32.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 2, &anchor));
    attrs_body.push(1);
    let mut io = vec![1_u8];
    io.extend(2_i32.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 0, &io));
    attrs_body.extend(support::mesh_parameters(archive));
    for byte in [0x11_u8, 0x22, 0x33, 0x44, 0x55, 0x66] {
        attrs_body.extend([byte; 16]);
    }
    let attrs_rec = support::crc_chunk(archive, 0x2000_8134, &attrs_body);

    let settings_table = support::table(
        archive,
        0x1000_0015,
        &[render_mesh_rec, analysis_mesh_rec, plugin_rec, attrs_rec],
    );
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            settings_table,
            support::table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode settings document");
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == crate::loss::RhinoLossCode::SettingsRecordNotTyped.kind()),
        "fully typed settings emitted SettingsRecordNotTyped: {losses:?}"
    );
    let rhino = result
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino native namespace");
    assert_eq!(rhino.arenas()["render_mesh_settings"].len(), 1);
    assert_eq!(rhino.arenas()["analysis_mesh_settings"].len(), 1);
    assert_eq!(rhino.arenas()["plugin_references"].len(), 1);
    assert_eq!(rhino.arenas()["settings_attributes"].len(), 1);

    let plugin = rhino.arenas()["plugin_references"][0]
        .fields()
        .expect("plugin fields");
    assert_eq!(plugin["name"], "PluginA");
    assert_eq!(plugin["plugin_version"], "1.2.3");
    assert_eq!(plugin["filename"], "plugin_a.rhp");
    assert_eq!(plugin["developer"]["organization"], "Org");
    assert_eq!(plugin["sdk"]["platform"], 2);
    assert_eq!(plugin["sdk"]["version"], 700);
    assert_eq!(plugin["sdk"]["service_release"], 12);

    let attrs = rhino.arenas()["settings_attributes"][0]
        .fields()
        .expect("attrs fields");
    assert_eq!(attrs["linetype_display_scale"], 2.5);
    assert_eq!(attrs["current_plot_color_source"], 1);
    assert_eq!(attrs["current_linetype_index"], 3);
    assert_eq!(attrs["current_linetype_source"], 2);
    assert_eq!(attrs["page_units"]["unit_value"], 2);
    assert_eq!(
        attrs["model_basepoint"],
        cadmpeg_core::json!([1.0, 2.0, 3.0])
    );
    assert_eq!(attrs["earth_anchor"]["latitude"], 47.6);
    assert_eq!(attrs["earth_anchor"]["longitude"], -122.3);
    assert_eq!(attrs["earth_anchor"]["elevation"], 12.0);
    assert_eq!(attrs["earth_anchor"]["name"], "Anchor");
    assert_eq!(attrs["earth_anchor"]["earth_coordinate_system"], 5);
    assert_eq!(attrs["save_texture_bitmaps"], true);
    assert_eq!(attrs["io_settings"]["save_texture_bitmaps"], true);
    assert_eq!(attrs["io_settings"]["linked_idef_update_policy"], 2);
    assert!(attrs["custom_render_mesh"].is_object());
    assert!(attrs["current_uuids"]["layer"].is_string());
    assert!(attrs["current_uuids"]["hatch_pattern"].is_string());
}

#[test]
fn settings_future_minor_suffixes_still_report_not_typed_while_preserving_known_fields() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let mut mesh_body = support::mesh_parameters(archive);
    mesh_body[0] = 0x16;
    let mesh_rec = support::crc_chunk(archive, 0x2000_8032, &mesh_body);

    let mut plugin_body = vec![0x11];
    plugin_body.extend(1_i32.to_le_bytes());
    let mut pref = [0x55; 16].to_vec();
    pref.extend(1_i32.to_le_bytes());
    for text in ["PluginB", "2.0", "plugin_b.rhp"] {
        pref.extend(utf16_bytes(text));
    }
    plugin_body.extend(support::anonymous_chunk(archive, 0, &pref));
    plugin_body.extend([0xaa, 0xbb]);
    let plugin_rec = support::crc_chunk(archive, 0x2000_8135, &plugin_body);

    let mut attrs_body = vec![0x18];
    attrs_body.extend(1.0_f64.to_le_bytes());
    attrs_body.extend([0, 0, 0, 0]);
    attrs_body.extend([0_i32; 3].into_iter().flat_map(i32::to_le_bytes));
    let mut page_units = 100_i32.to_le_bytes().to_vec();
    page_units.extend(2_i32.to_le_bytes());
    page_units.extend(0.01_f64.to_le_bytes());
    page_units.extend(0.01_f64.to_le_bytes());
    page_units.extend(0.1_f64.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 0, &page_units));
    attrs_body.extend([0x66; 16]);
    for coord in [0.0_f64; 3] {
        attrs_body.extend(coord.to_le_bytes());
    }
    let mut anchor = vec![0_u8; 24 + 72];
    anchor.extend(0_i32.to_le_bytes());
    anchor.extend([0_u8; 16]);
    for _ in 0..4 {
        anchor.extend(utf16_bytes(""));
    }
    anchor.extend(0_i32.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 2, &anchor));
    attrs_body.push(0);
    let mut io = vec![0_u8];
    io.extend(1_i32.to_le_bytes());
    attrs_body.extend(support::anonymous_chunk(archive, 0, &io));
    attrs_body.extend(support::mesh_parameters(archive));
    for _ in 0..6 {
        attrs_body.extend([0_u8; 16]);
    }
    attrs_body.push(0x99);
    let attrs_rec = support::crc_chunk(archive, 0x2000_8134, &attrs_body);

    let settings_table = support::table(archive, 0x1000_0015, &[mesh_rec, plugin_rec, attrs_rec]);
    let bytes = support::minimal_document(
        "80",
        &[
            support::table(archive, 0x1000_0014, &[]),
            settings_table,
            support::table(archive, 0x1000_0013, &[]),
        ],
    );
    let result = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode future minor settings");
    let losses = &result.report().losses;
    assert!(losses.iter().any(|l| l.message.contains("0x20008032")));
    assert!(losses.iter().any(|l| l.message.contains("0x20008135")));
    assert!(losses.iter().any(|l| l.message.contains("0x20008134")));
    let rhino = result
        .ir()
        .native
        .namespace_any("rhino")
        .expect("rhino native namespace");
    assert_eq!(rhino.arenas()["render_mesh_settings"].len(), 1);
    assert_eq!(rhino.arenas()["plugin_references"].len(), 1);
    assert_eq!(rhino.arenas()["settings_attributes"].len(), 1);
}

#[test]
fn earth_anchor_unset_zero_cutoff_applies_at_writer_version_boundary() {
    use crate::test_support::test_dump as support;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let archive = ArchiveVersion::V8;
    let decode_with_writer = |writer_version: u32| {
        let mut attrs_body = vec![0x13];
        attrs_body.extend(1.0_f64.to_le_bytes());
        attrs_body.extend([0, 0, 0, 0]);
        attrs_body.extend([0_i32; 3].into_iter().flat_map(i32::to_le_bytes));
        let mut page_units = 100_i32.to_le_bytes().to_vec();
        page_units.extend(2_i32.to_le_bytes());
        page_units.extend(0.01_f64.to_le_bytes());
        page_units.extend(0.01_f64.to_le_bytes());
        page_units.extend(0.1_f64.to_le_bytes());
        attrs_body.extend(support::anonymous_chunk(archive, 0, &page_units));
        attrs_body.extend([0_u8; 16]);
        for coord in [0.0_f64; 3] {
            attrs_body.extend(coord.to_le_bytes());
        }
        let mut anchor = vec![0_u8; 24];
        for val in [0.0_f64, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 0.0, 0.0] {
            anchor.extend(val.to_le_bytes());
        }
        anchor.extend(0_i32.to_le_bytes());
        anchor.extend([0_u8; 16]);
        for _ in 0..4 {
            anchor.extend(utf16_bytes(""));
        }
        attrs_body.extend(support::anonymous_chunk(archive, 1, &anchor));
        let attrs_rec = support::crc_chunk(archive, 0x2000_8134, &attrs_body);
        let props_table = support::table(
            archive,
            0x1000_0014,
            &[support::short_chunk(
                archive,
                0xa000_0026,
                i64::from(writer_version),
            )],
        );
        let settings_table = support::table(archive, 0x1000_0015, &[attrs_rec]);
        let bytes = support::minimal_document(
            "80",
            &[
                props_table,
                settings_table,
                support::table(archive, 0x1000_0013, &[]),
            ],
        );
        crate::RhinoCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode earth anchor witness")
    };

    let old = decode_with_writer(2_348_834_428);
    let old_attrs = old.ir().native.namespace_any("rhino").unwrap().arenas()["settings_attributes"]
        [0]
    .fields()
    .expect("old attrs fields");
    assert!(old_attrs["earth_anchor"].is_null());

    let new = decode_with_writer(2_348_834_429);
    let new_attrs = new.ir().native.namespace_any("rhino").unwrap().arenas()["settings_attributes"]
        [0]
    .fields()
    .expect("new attrs fields");
    assert_eq!(new_attrs["earth_anchor"]["latitude"], 0.0);
    assert_eq!(new_attrs["earth_anchor"]["longitude"], 0.0);
    assert_eq!(new_attrs["earth_anchor"]["elevation"], 0.0);
}

#[test]
fn embedded_section_style_rejects_negative_minor_version() {
    let body = [1_i32.to_le_bytes(), (-1_i32).to_le_bytes()].concat();
    let chunk = crate::test_support::test_dump::crc_chunk(ArchiveVersion::V8, 0x4000_8000, &body);
    let mut reader = crate::chunks::BoundedReader::new(&chunk, 0, chunk.len()).expect("reader");
    let mut warnings = crate::loss::Diagnostics::new();
    let error = crate::settings::parse_direct_section_style(
        &chunk,
        &mut reader,
        ArchiveVersion::V8,
        &mut warnings,
    )
    .expect_err("minor -1 must be refused");
    assert!(
        matches!(error, crate::chunks::FramingError::Unsupported { .. }),
        "expected Unsupported error, got {error:?}"
    );
}

#[test]
fn rendering_channel_nan_transform_anchors_error_at_transform_field() {
    let mut channel_body = Vec::new();
    channel_body.extend_from_slice(&1_i32.to_le_bytes());
    channel_body.extend_from_slice(&1_i32.to_le_bytes());
    channel_body.extend_from_slice(&1_i32.to_le_bytes()); // mapping_channel_id
    channel_body.extend_from_slice(&[0_u8; 16]); // mapping uuid
    let transform_in_channel_body = channel_body.len();
    for i in 0..16 {
        let value = if i == 15 { f64::NAN } else { 0.0 };
        channel_body.extend_from_slice(&value.to_le_bytes());
    }
    let channel =
        crate::test_support::test_dump::crc_chunk(ArchiveVersion::V8, 0x4000_8000, &channel_body);

    let mut mapping_body = Vec::new();
    mapping_body.extend_from_slice(&1_i32.to_le_bytes());
    mapping_body.extend_from_slice(&0_i32.to_le_bytes());
    mapping_body.extend_from_slice(&[0_u8; 16]); // plugin uuid
    mapping_body.extend_from_slice(&1_i32.to_le_bytes()); // channel count
    let channel_in_mapping = mapping_body.len();
    mapping_body.extend_from_slice(&channel);
    let mapping =
        crate::test_support::test_dump::crc_chunk(ArchiveVersion::V8, 0x4000_8000, &mapping_body);

    let mut attrs_body = Vec::new();
    attrs_body.extend_from_slice(&1_i32.to_le_bytes());
    attrs_body.extend_from_slice(&1_i32.to_le_bytes());
    attrs_body.extend_from_slice(&0_i32.to_le_bytes()); // material count
    attrs_body.extend_from_slice(&1_i32.to_le_bytes()); // mapping count
    let mapping_in_attrs = attrs_body.len();
    attrs_body.extend_from_slice(&mapping);
    let attrs_chunk =
        crate::test_support::test_dump::crc_chunk(ArchiveVersion::V8, 0x4000_8000, &attrs_body);

    let expected_offset =
        12 + mapping_in_attrs + 12 + channel_in_mapping + 12 + transform_in_channel_body;
    let mut reader =
        crate::chunks::BoundedReader::new(&attrs_chunk, 0, attrs_chunk.len()).expect("reader");
    let mut warnings = crate::loss::Diagnostics::new();
    let attrs = crate::settings::parse_rendering_attributes(
        &attrs_chunk,
        &mut reader,
        ArchiveVersion::V8,
        crate::settings::RenderingAttributesKind::Object,
        &mut warnings,
    )
    .expect("NaN mapping transform must keep object attributes");
    let error = attrs.values.expect_err("NaN transform must fail values");
    assert!(
        matches!(
            error,
            crate::chunks::FramingError::Structural { offset, ref message }
                if offset == expected_offset && message == "texture transform is not finite"
        ),
        "expected offset {expected_offset}, got {error:?}"
    );
}
