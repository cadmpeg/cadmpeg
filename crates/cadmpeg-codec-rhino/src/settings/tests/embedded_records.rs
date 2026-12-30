// SPDX-License-Identifier: Apache-2.0

use super::{metadata_table, parse_test_extensions, parse_test_metadata};
use crate::chunks::ArchiveVersion;
use crate::class_wrapper::ClassUserdata;
use crate::loss::Diagnostics;
use crate::settings;
use crate::test_support::test_dump::anonymous_chunk;
use crate::wire::Uuid;
use cadmpeg_core::serde_erase::json;

#[test]
fn layer_extensions_read_effective_fields_sort_entries_and_apply_root_rule() {
    let archive = ArchiveVersion::V8;
    let first_viewport = Uuid::from_canonical([
        0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e,
        0x1f,
    ]);
    let second_viewport = Uuid::from_canonical([
        0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x29, 0x2a, 0x2b, 0x2c, 0x2d, 0x2e,
        0x2f,
    ]);
    let mut full_entry = 63_u32.to_le_bytes().to_vec();
    full_entry.extend(second_viewport.to_wire());
    full_entry.extend([10, 20, 30, 40]);
    full_entry.extend([50, 60, 70, 80]);
    full_entry.extend(1.25_f64.to_le_bytes());
    full_entry.extend([2, 2, 2]);
    full_entry.extend([0xde, 0xad]);
    let mut color_entry = 3_u32.to_le_bytes().to_vec();
    color_entry.extend(first_viewport.to_wire());
    color_entry.extend([90, 100, 110, 120]);
    let entries = [
        anonymous_chunk(archive, 2, &full_entry),
        anonymous_chunk(archive, 2, &color_entry),
    ]
    .concat();
    let mut outer_body = 2_i32.to_le_bytes().to_vec();
    outer_body.extend(entries);
    outer_body.extend([0xbe, 0xef]);
    let payload = anonymous_chunk(archive, 0, &outer_body);
    let descriptor = ClassUserdata {
        range: 0..payload.len(),
        version: (2, 2),
        class_uuid: settings::LAYER_EXTENSIONS,
        item_uuid: settings::LAYER_EXTENSIONS,
        copy_count: 1,
        transform_range: 0..0,
        application_uuid: None,
        save_context: None,
        payload_range: 0..payload.len(),
    };
    let values = parse_test_extensions(
        &payload,
        &descriptor,
        archive,
        Some(Uuid::from_canonical([1; 16])),
    )
    .expect("layer extensions payload");
    assert_eq!(values.len(), 2);
    assert_eq!(values[0].viewport_id, first_viewport);
    assert_eq!(values[0].settings_mask(), 3);
    assert_eq!(values[0].color, Some([90, 100, 110, 120]));
    assert_eq!(values[1].viewport_id, second_viewport);
    assert_eq!(values[1].settings_mask(), 63);
    assert_eq!(
        values[1].plot_weight_mm.map(settings::LayerPlotWeight::get),
        Some(1.25)
    );
    assert_eq!(
        values[1].visible.map(settings::LayerVisibility::as_u8),
        Some(2)
    );
    assert_eq!(
        values[1]
            .persistent_visibility
            .map(settings::LayerVisibility::as_u8),
        Some(2)
    );

    let root_values = parse_test_extensions(&payload, &descriptor, archive, None)
        .expect("root layer extensions payload");
    assert_eq!(root_values[1].settings_mask(), 31);
    assert_eq!(root_values[1].persistent_visibility, None);
}

fn single_viewport_extension(bits: u32, field_bytes: &[u8]) -> (Vec<u8>, ClassUserdata) {
    let archive = ArchiveVersion::V8;
    let mut entry = bits.to_le_bytes().to_vec();
    entry.extend(Uuid::from_canonical([1; 16]).to_wire());
    entry.extend(field_bytes);
    let mut outer_body = 1_i32.to_le_bytes().to_vec();
    outer_body.extend(anonymous_chunk(archive, 2, &entry));
    let payload = anonymous_chunk(archive, 0, &outer_body);
    let descriptor = ClassUserdata {
        range: 0..payload.len(),
        version: (2, 2),
        class_uuid: settings::LAYER_EXTENSIONS,
        item_uuid: settings::LAYER_EXTENSIONS,
        copy_count: 1,
        transform_range: 0..0,
        application_uuid: None,
        save_context: None,
        payload_range: 0..payload.len(),
    };
    (payload, descriptor)
}

fn assert_malformed_viewport_visibility(bits: u32, field_bytes: &[u8]) {
    let (payload, descriptor) = single_viewport_extension(bits, field_bytes);
    let error = parse_test_extensions(
        &payload,
        &descriptor,
        ArchiveVersion::V8,
        Some(Uuid::from_canonical([2; 16])),
    )
    .expect_err("malformed visibility-only entry");
    assert!(error.to_string().contains("visibility"), "{error}");
}

#[test]
fn malformed_present_viewport_visibility_is_reported() {
    assert_malformed_viewport_visibility(
        super::super::LAYER_PER_VIEWPORT_ID | super::super::LAYER_PER_VIEWPORT_VISIBLE,
        &[3, 1],
    );
}

fn assert_malformed_viewport_plot_weight(weight: f64) {
    let (payload, descriptor) = single_viewport_extension(
        super::super::LAYER_PER_VIEWPORT_ID | super::super::LAYER_PER_VIEWPORT_PLOT_WEIGHT,
        &weight.to_le_bytes(),
    );
    let error = parse_test_extensions(&payload, &descriptor, ArchiveVersion::V8, None)
        .expect_err("malformed weight-only entry");
    assert!(error.to_string().contains("plot weight"), "{error}");
}

#[test]
fn negative_viewport_plot_weight_is_reported() {
    assert_malformed_viewport_plot_weight(-2.0);
}

#[test]
fn viewport_plot_weight_keeps_the_exact_unset_sentinel() {
    let (payload, descriptor) = single_viewport_extension(
        super::super::LAYER_PER_VIEWPORT_ID | super::super::LAYER_PER_VIEWPORT_PLOT_WEIGHT,
        &(-1.0_f64).to_le_bytes(),
    );
    let values = parse_test_extensions(&payload, &descriptor, ArchiveVersion::V8, None)
        .expect("unset plot weight");
    assert_eq!(
        values[0].plot_weight_mm,
        Some(settings::LayerPlotWeight::Unset)
    );
    assert_eq!(
        json::to_value(values[0].plot_weight_mm).expect("serialized plot weight"),
        cadmpeg_core::json!(-1.0)
    );
}

#[test]
fn duplicate_singleton_settings_use_the_later_valid_record_and_report_it() {
    let table = metadata_table(
        0x1000_0015,
        0,
        vec![
            crate::records::Record::short(0xa000_0038, 0..0, 3),
            crate::records::Record::short(0xa000_0038, 0..0, 7),
        ],
    );
    let mut warnings = Diagnostics::new();
    let metadata = parse_test_metadata(&[], ArchiveVersion::V5, &[table], &mut warnings);
    assert_eq!(metadata.settings.current_layer, Some(7));
    assert_eq!(
        warnings.messages().collect::<Vec<_>>(),
        ["duplicate singleton metadata record 0xa0000038; later record wins"]
    );
}
