// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::trivially_copy_pass_by_ref,
    clippy::uninlined_format_args
)]

mod assembly;
mod carrier_records;
mod chamfer_lists;
mod coil_extents;
mod combine_list_prologue;
mod compact_tapered_extrude;
mod copy_paste_component;
mod derived_instance;
mod draft_flags;
mod early_extrude;
mod extrude_refusals;
mod extrude_slots;
mod face_target_payload;
mod fillet_set_versions;
mod fillet_without_sets;
mod fixed_lanes;
mod flange;
mod full_rounds;
mod history_admission;
mod joint_origin_frames;
mod labeled_tail;
mod marked_symmetric_revolve;
mod move_scope_matrix;
mod one_sided_solid_flag;
mod path_pattern_settings;
mod point_direction_work_axes;
mod surfaces;
mod two_sided_shifted_extrude;
mod typed_boolean_revolve;
mod zero_body_frames;

fn parse_revolve_scope(
    bytes: &[u8],
    records: &crate::metastream::IndexedRecordOffsets,
    record_index: u32,
    stream: &str,
) -> cadmpeg_f3d_native::records::feature::scope::DesignParameterScope {
    let class_tag =
        cadmpeg_f3d_native::records::references::DesignClassTag::try_from("331".to_owned())
            .unwrap();
    let mut scope = super::parameter_scope::parse_parameter_scope_with_type_guid(
        bytes,
        records,
        record_index,
        &class_tag,
        0,
        Some("E3849A15-2FC6-42A0-AF3A-2F1D7273B406"),
    )
    .unwrap()
    .expect("Revolve scope");
    scope.id = format!("{stream}:design-parameter-scope#0");
    scope
}

/// Appends the fixed scalar `record` of `scope` and the header that pairs with
/// it, and gives the offset of its value.
pub(super) fn push_fixed_scalar(
    bytes: &mut Vec<u8>,
    record: u32,
    scope: u32,
    ordinal: u8,
    value: f64,
) -> u64 {
    let start = bytes.len();
    crate::test_support::indexed_header(bytes, *b"311", record);
    bytes.resize(start + 100, 0);
    bytes[start + 19..start + 25].copy_from_slice(&[1, 1, 0, 0, 0, 1]);
    bytes[start + 25..start + 29].copy_from_slice(&scope.to_le_bytes());
    bytes[start + 35] = ordinal;
    bytes[start + 40..start + 48].copy_from_slice(&value.to_le_bytes());
    crate::test_support::indexed_header(bytes, *b"263", record);
    cadmpeg_core::decode::u64_from_index(start + 40)
}
