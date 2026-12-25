// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/f3d.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `named_parameter_scope_tail` record.
///
/// Spec §3.1. Record length 78 B.
///
/// ```text
/// Offsets use an empty label, no associated references and null middle/closing references. Variable fields shift subsequent offsets by their serialized widths.
/// ```
pub(crate) mod named_parameter_scope_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 78;
    /// Offset of `zero_word` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 4;
    /// Offset of `label_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_LENGTH: usize = 8;
    /// Offset of `associated_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSOCIATED_COUNT: usize = 12;
    /// Offset of `state_bytes` (`bytes[3]`). Spec §3.1.
    pub(crate) const STATE_BYTES: usize = 16;
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 19;
    /// Offset of `middle_reference` (`u8`). Spec §3.1.
    pub(crate) const MIDDLE_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 31;
    /// Offset of `evaluation_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_EPOCH: usize = 35;
    /// Offset of `evaluation_duration` (`f64`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_DURATION: usize = 39;
    /// Offset of `second_evaluation_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_EVALUATION_EPOCH: usize = 47;
    /// Offset of `second_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_REFERENCE: usize = 51;
    /// Offset of `lane_flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const LANE_FLAGS: usize = 62;
    /// Offset of `third_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const THIRD_REFERENCE: usize = 65;
    /// Offset of `closing_reference` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_REFERENCE: usize = 76;
}

/// Byte offsets for the `indexed_design_record_header` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// The 11-byte size is the spec's own "eleven-byte indexed header". §3.1 states the segment's integers are little-endian ("a nonempty contiguous sequence of little-endian i32 values").
/// ```
pub(crate) mod indexed_design_record_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `class_tag` (`bytes[3]`). Spec §3.1.
    pub(crate) const CLASS_TAG: usize = 4;
    /// Offset of `record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 7;
}

/// Byte offsets for the `record_timestamp_table_prefix` record.
///
/// Spec §3.1. Record length 31 B.
///
/// ```text
/// Offsets are relative to the table's indexed header. The entries follow the prefix.
/// ```
pub(crate) mod record_timestamp_table_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 31;
    /// Offset of `zero_run` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 25;
    /// Stated value of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER_VALUE: u8 = 1;
    /// Offset of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER: usize = 26;
    /// Stated value of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER_VALUE: u8 = 1;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_COUNT: usize = 27;
}

/// Byte offsets for the `record_timestamp_entry` record.
///
/// Spec §3.1. Record length 19 B.
///
/// ```text
/// The owner reference after the entries uses this form and is followed by eight zero bytes.
/// ```
pub(crate) mod record_timestamp_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 19;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 1;
    /// Offset of `zero_run` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 5;
    /// Offset of `timestamp` (`u64`, little-endian). Spec §3.1.
    pub(crate) const TIMESTAMP: usize = 11;
}

/// Byte offsets for the `construction_operand_extended_path_prefix` record.
///
/// Spec §3.1. Record length 65 B.
///
/// ```text
/// Offsets are relative to the path record's indexed header. The placement follows the prefix.
/// ```
pub(crate) mod construction_operand_extended_path_prefix {
    /// Offset of `zero_run` (`bytes[28]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `prefix_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_VALUE: usize = 39;
    /// Stated value of `prefix_value` (`u32`). Spec §3.1.
    pub(crate) const PREFIX_VALUE_VALUE: u32 = 0x0000_0003;
    /// Offset of `trailing_zero_run` (`bytes[13]`). Spec §3.1.
    pub(crate) const TRAILING_ZERO_RUN: usize = 43;
    /// Offset of `entity_marker` (`u8`). Spec §3.1.
    pub(crate) const ENTITY_MARKER: usize = 56;
    /// Stated value of `entity_marker` (`u8`). Spec §3.1.
    pub(crate) const ENTITY_MARKER_VALUE: u8 = 1;
    /// Offset of `entity_reference` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ENTITY_REFERENCE: usize = 57;
}

/// Byte offsets for the `sketch_container_visibility_member_prefix` record.
///
/// Spec §3.1. Record length 37 B.
///
/// ```text
/// Offsets are relative to the typed Geometry member's indexed header.
/// ```
pub(crate) mod sketch_container_visibility_member_prefix {
    /// Offset of `entity_suffix` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ENTITY_SUFFIX: usize = 7;
    /// Offset of `zero_run` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 15;
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 19;
    /// Offset of `stream_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const STREAM_ORDINAL: usize = 30;
    /// Offset of `sketch_flag` (`u8`). Spec §3.1.
    pub(crate) const SKETCH_FLAG: usize = 34;
    /// Offset of `visible` (`u8`). Spec §3.1.
    pub(crate) const VISIBLE: usize = 35;
    /// Offset of `tail_marker` (`u8`). Spec §3.1.
    pub(crate) const TAIL_MARKER: usize = 36;
}

/// Byte offsets for the `sketch_geometry_group_prefix` record.
///
/// Spec §3.1. Record length 75 B.
///
/// ```text
/// Offsets are relative to the group's primary indexed header. The member reference run, four zero bytes or none, and the owning sketch container reference follow.
/// ```
pub(crate) mod sketch_geometry_group_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 75;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 21;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 25;
    /// Stated value of `constant_one` (`u32`). Spec §3.1.
    pub(crate) const CONSTANT_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 29;
    /// Stated value of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `nested_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const NESTED_HEADER: usize = 30;
    /// Offset of `nested_zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const NESTED_ZERO_RUN: usize = 41;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 49;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `nested_zero_run_2` (`bytes[12]`). Spec §3.1.
    pub(crate) const NESTED_ZERO_RUN_2: usize = 50;
    /// Offset of `scale_a` (`f32`, little-endian). Spec §3.1.
    pub(crate) const SCALE_A: usize = 62;
    /// Offset of `scale_b` (`f32`, little-endian). Spec §3.1.
    pub(crate) const SCALE_B: usize = 66;
    /// Offset of `zero_byte_2` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_2: usize = 70;
    /// Stated value of `zero_byte_2` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_2_VALUE: u8 = 0;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 71;
}

/// Byte offsets for the `sketch_geometry_group_tail` record.
///
/// Spec §3.1. Record length 15 B.
///
/// ```text
/// Offsets are relative to the end of the member reference run of a 90 + 11N byte sketch geometry group. The tail ends the frame.
/// ```
pub(crate) mod sketch_geometry_group_tail {
    /// Offset of `zero_run` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 4;
}

/// Byte offsets for the `sketch_geometry_group_short_tail` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// Offsets are relative to the end of the member reference run of an 86 + 11N byte sketch geometry group. The tail ends the frame.
/// ```
pub(crate) mod sketch_geometry_group_short_tail {
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `sketch_derivation_prefix` record.
///
/// Spec §Records of a Sketch item. Record length 22 B.
///
/// ```text
/// Offsets are relative to the record's primary indexed header. The result map reference follows the projection flag.
/// ```
pub(crate) mod sketch_derivation_prefix {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 22;
    /// Offset of `zero_run` (`bytes[10]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `projection_flag` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const PROJECTION_FLAG: usize = 21;
}

/// Byte offsets for the `sketch_derivation_prefix_v4` record.
///
/// Spec §Records of a Sketch item. Record length 25 B.
///
/// ```text
/// Offsets are relative to the record's primary indexed header. The result map reference follows the projection flag.
/// ```
pub(crate) mod sketch_derivation_prefix_v4 {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run` (`bytes[10]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `leading_flag` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const LEADING_FLAG: usize = 21;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_PAIR: usize = 22;
    /// Offset of `projection_flag` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const PROJECTION_FLAG: usize = 24;
}

/// Byte offsets for the `sketch_derivation_result_map_prefix` record.
///
/// Spec §Records of a Sketch item. Record length 25 B.
///
/// ```text
/// Offsets are relative to the result map's primary indexed header. The result entries and the eight closing bytes follow the count.
/// ```
pub(crate) mod sketch_derivation_result_map_prefix {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run` (`bytes[10]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `result_count` (`u32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const RESULT_COUNT: usize = 21;
}

/// Byte offsets for the `design_decal_scope_prefix` record.
///
/// Spec §3.1. Record length 44 B.
pub(crate) mod design_decal_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 44;
    /// Offset of `asset_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 21;
    /// Offset of `scope_code` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_CODE: usize = 32;
    /// Offset of `target_group_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const TARGET_GROUP_REFERENCE: usize = 33;
}

/// Byte offsets for the `design_decal_scope_extended_prefix` record.
///
/// Spec §3.1. Record length 48 B.
pub(crate) mod design_decal_scope_extended_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 48;
    /// Offset of `extra_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTRA_CODE: usize = 20;
    /// Stated value of `extra_code` (`u32`). Spec §3.1.
    pub(crate) const EXTRA_CODE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO: usize = 24;
    /// Offset of `asset_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 25;
    /// Offset of `scope_code` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_CODE: usize = 36;
    /// Offset of `target_group_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const TARGET_GROUP_REFERENCE: usize = 37;
}

/// Byte offsets for the `design_decal_scope_typed_prefix` record.
///
/// Spec §3.1. Record length 124 B.
pub(crate) mod design_decal_scope_typed_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 124;
    /// Offset of `asset_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 21;
    /// Offset of `scope_code` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_CODE: usize = 72;
    /// Offset of `target_group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TARGET_GROUP_REFERENCE: usize = 73;
}

/// Byte offsets for the `design_decal_scope_typed_extended_prefix` record.
///
/// Spec §3.1. Record length 128 B.
pub(crate) mod design_decal_scope_typed_extended_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 128;
    /// Offset of `asset_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 25;
    /// Offset of `scope_code` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_CODE: usize = 76;
    /// Offset of `target_group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TARGET_GROUP_REFERENCE: usize = 77;
}

/// Byte offsets for the `design_decal_placement_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Fixed prefix through the vertex count. The counted f32 pairs start at byte 36.
/// ```
pub(crate) mod design_decal_placement_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 36;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `leading_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const LEADING_REFERENCE: usize = 21;
    /// Offset of `vertex_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const VERTEX_COUNT: usize = 32;
}

/// Byte offsets for the `design_decal_placement_typed_prefix` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Assumed prefix through the vertex count of a record with typed references (DR-484). The counted f32 pairs start at byte 76.
/// ```
pub(crate) mod design_decal_placement_typed_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 76;
    /// Offset of `vertex_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const VERTEX_COUNT: usize = 72;
}

/// Byte offsets for the `design_decal_image_asset_record` record.
///
/// Spec §3.1. Record length 30 B.
///
/// ```text
/// Complete primary Decal image-asset record. The image-name record begins at byte 30.
/// ```
pub(crate) mod design_decal_image_asset_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `design_entity_suffix_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const DESIGN_ENTITY_SUFFIX_REFERENCE: usize = 19;
}

/// Byte offsets for the `design_decal_image_typed_asset_record` record.
///
/// Spec §3.1. Record length 70 B.
///
/// ```text
/// Complete typed Decal image-asset record. The image-name record begins at byte 70.
/// ```
pub(crate) mod design_decal_image_typed_asset_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 70;
}

/// Byte offsets for the `design_decal_image_name_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Fixed prefix through the LP-UTF16 code-unit count. The variable UTF-16LE basename starts at byte 25.
/// ```
pub(crate) mod design_decal_image_name_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `asset_name_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_NAME_CODE_UNIT_COUNT: usize = 21;
}

/// Byte offsets for the `design_parameter_legacy_287_prefix` record.
///
/// Spec §3.1. Record length 45 B.
///
/// ```text
/// Offsets are relative to the parameter header through the compact expression length. The variable expression is followed by the exact five-byte trailer 00 00 00 00 00 or 00 00 00 01 00.
/// ```
pub(crate) mod design_parameter_legacy_287_prefix {
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 11;
    /// Offset of `source_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_ORDINAL: usize = 26;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 30;
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD_INDEX: usize = 31;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 35;
    /// Offset of `expression_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXPRESSION_LENGTH: usize = 41;
}

/// Byte offsets for the `design_parameter_compact_null_owner_prefix` record.
///
/// Spec §3.1. Record length 35 B.
///
/// ```text
/// Offsets are relative to the parameter header through the expression length. The variable expression is followed by a five-byte expression trailer and the class-287 remainder.
/// ```
pub(crate) mod design_parameter_compact_null_owner_prefix {
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 11;
    /// Offset of `source_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_ORDINAL: usize = 26;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 30;
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 0;
    /// Offset of `expression_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXPRESSION_LENGTH: usize = 31;
}

/// Byte offsets for the `design_parameter_typed_compact_owned_prefix` record.
///
/// Spec §3.1. Record length 85 B.
///
/// ```text
/// Offsets are relative to the indexed header of an owned typed compact parameter through its expression length. The frame ends with the 52-byte typed parameter tail.
/// ```
pub(crate) mod design_parameter_typed_compact_owned_prefix {
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 11;
    /// Offset of `source_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_ORDINAL: usize = 26;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 30;
    /// Offset of `owner_type_guid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_TYPE_GUID_LENGTH: usize = 39;
    /// Stated value of `owner_type_guid_length` (`u32`). Spec §3.1.
    pub(crate) const OWNER_TYPE_GUID_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `owner_type_guid` (`bytes[36]`). Spec §3.1.
    pub(crate) const OWNER_TYPE_GUID: usize = 43;
    /// Offset of `expression_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXPRESSION_LENGTH: usize = 81;
}

/// Byte offsets for the `design_parameter_typed_legacy_owned_prefix` record.
///
/// Spec §3.1. Record length 84 B.
///
/// ```text
/// Offsets are relative to the indexed header of a typed legacy parameter through its expression length. The frame ends with the 52-byte typed parameter tail.
/// ```
pub(crate) mod design_parameter_typed_legacy_owned_prefix {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `source_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_ORDINAL: usize = 25;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 29;
    /// Offset of `expression_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXPRESSION_LENGTH: usize = 80;
}

/// Byte offsets for the `design_parameter_discriminated_prefix` record.
///
/// Spec §3.1. Record length 31 B.
///
/// ```text
/// Offsets are relative to the indexed header of a discriminated parameter through the comment code-unit count. The comment code units follow, and every later field moves on by their byte length. The wide discriminated form stores four zero bytes after the header flag, and every field from the family discriminator on four bytes later.
/// ```
pub(crate) mod design_parameter_discriminated_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 31;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `header_flag` (`u8`). Spec §3.1.
    pub(crate) const HEADER_FLAG: usize = 21;
    /// Offset of `family_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FAMILY_DISCRIMINATOR: usize = 22;
    /// Offset of `reserved_26` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_26: usize = 26;
    /// Stated value of `reserved_26` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_26_VALUE: u8 = 0;
    /// Offset of `comment_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMMENT_LENGTH: usize = 27;
}

/// Byte offsets for the `design_parameter_comment_discriminated_prefix` record.
///
/// Spec §3.1. Record length 30 B.
///
/// ```text
/// Offsets are relative to the indexed header of a comment discriminated parameter through the comment code-unit count. The comment code units follow, then the source ordinal and the owner form.
/// ```
pub(crate) mod design_parameter_comment_discriminated_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `family_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FAMILY_DISCRIMINATOR: usize = 22;
    /// Offset of `comment_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMMENT_LENGTH: usize = 26;
}

/// Byte offsets for the `design_parameter_comment_expression_trailer` record.
///
/// Spec §3.1. Record length 5 B.
///
/// ```text
/// This trailer is relative to the end of the variable LP-UTF16 expression of a comment discriminated parameter.
/// ```
pub(crate) mod design_parameter_comment_expression_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 5;
    /// Offset of `driven` (`u8`). Spec §3.1.
    pub(crate) const DRIVEN: usize = 0;
    /// Offset of `reserved_1` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_1: usize = 1;
    /// Stated value of `reserved_1` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_1_VALUE: u8 = 0;
    /// Offset of `favorite` (`u8`). Spec §3.1.
    pub(crate) const FAVORITE: usize = 2;
    /// Offset of `reserved_3` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_3: usize = 3;
    /// Stated value of `reserved_3` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_3_VALUE: u8 = 0;
    /// Offset of `document` (`u8`). Spec §3.1.
    pub(crate) const DOCUMENT: usize = 4;
}

/// Byte offsets for the `design_parameter_tail` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// This tail is relative to the end of the variable LP-UTF16 name and evaluated scalar.
/// ```
pub(crate) mod design_parameter_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 0;
    /// Stated value of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR_VALUE: u8 = 0;
    /// Offset of `collection_marker` (`u8`). Spec §3.1.
    pub(crate) const COLLECTION_MARKER: usize = 1;
    /// Stated value of `collection_marker` (`u8`). Spec §3.1.
    pub(crate) const COLLECTION_MARKER_VALUE: u8 = 1;
    /// Offset of `collection_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COLLECTION_RECORD_INDEX: usize = 2;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 6;
}

/// Byte offsets for the `design_parameter_wide_expression_trailer` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// This trailer is relative to the end of the variable LP-UTF16 expression of a wide discriminated parameter with discriminator 0, 2, 4, 5 or 6. DR-144 gives the first flag.
/// ```
pub(crate) mod design_parameter_wide_expression_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `text` (`u8`). Spec §3.1.
    pub(crate) const TEXT: usize = 0;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 1;
    /// Offset of `first_flag` (`u8`). Spec §3.1.
    pub(crate) const FIRST_FLAG: usize = 5;
    /// Offset of `driven` (`u8`). Spec §3.1.
    pub(crate) const DRIVEN: usize = 6;
    /// Offset of `reserved_7` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_7: usize = 7;
    /// Stated value of `reserved_7` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_7_VALUE: u8 = 0;
    /// Offset of `favorite` (`u8`). Spec §3.1.
    pub(crate) const FAVORITE: usize = 8;
    /// Offset of `detached_flag` (`u8`). Spec §3.1.
    pub(crate) const DETACHED_FLAG: usize = 9;
    /// Offset of `document` (`u8`). Spec §3.1.
    pub(crate) const DOCUMENT: usize = 10;
}

/// Byte offsets for the `design_parameter_discriminated_expression_trailer` record.
///
/// Spec §3.1. Record length 9 B.
///
/// ```text
/// This trailer is relative to the end of the variable LP-UTF16 expression of a discriminated parameter. The fourth flag byte is the detached flag. DR-144 gives the three flag bytes before it.
/// ```
pub(crate) mod design_parameter_discriminated_expression_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 9;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 0;
    /// Offset of `flags` (`bytes[4]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 4;
    /// Offset of `document` (`u8`). Spec §3.1.
    pub(crate) const DOCUMENT: usize = 8;
}

/// Byte offsets for the `design_parameter_discriminated_text_expression_trailer` record.
///
/// Spec §3.1. Record length 10 B.
///
/// ```text
/// This trailer is relative to the end of the variable LP-UTF16 expression of a discriminated parameter. The fourth flag byte is the detached flag. DR-144 gives the three flag bytes before it.
/// ```
pub(crate) mod design_parameter_discriminated_text_expression_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 10;
    /// Offset of `text` (`u8`). Spec §3.1.
    pub(crate) const TEXT: usize = 0;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 1;
    /// Offset of `flags` (`bytes[4]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 5;
    /// Offset of `document` (`u8`). Spec §3.1.
    pub(crate) const DOCUMENT: usize = 9;
}

/// Byte offsets for the `design_parameter_compact_owned_expression_trailer` record.
///
/// Spec §3.1. Record length 5 B.
///
/// ```text
/// This trailer is relative to the end of the variable LP-UTF16 expression of an ordinary compact owned parameter.
/// ```
pub(crate) mod design_parameter_compact_owned_expression_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 5;
    /// Offset of `opaque_flag` (`u8`). Spec §3.1.
    pub(crate) const OPAQUE_FLAG: usize = 0;
    /// Offset of `driven` (`u8`). Spec §3.1.
    pub(crate) const DRIVEN: usize = 1;
    /// Offset of `third_flag` (`u8`). Spec §3.1.
    pub(crate) const THIRD_FLAG: usize = 2;
    /// Offset of `detached_flag` (`u8`). Spec §3.1.
    pub(crate) const DETACHED_FLAG: usize = 3;
    /// Offset of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO: usize = 4;
}

/// Byte offsets for the `design_parameter_owner_prefix` record.
///
/// Spec §3.1. Record length 39 B.
///
/// ```text
/// Offsets are relative to the parameter-owner primary header. The selected scalar envelope starts at offset 39.
/// ```
pub(crate) mod design_parameter_owner_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 39;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `one_marker` (`u8`). Spec §3.1.
    pub(crate) const ONE_MARKER: usize = 19;
    /// Offset of `scope_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_MARKER: usize = 24;
    /// Offset of `scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SCOPE_RECORD_INDEX: usize = 25;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 29;
    /// Offset of `local_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LOCAL_ORDINAL: usize = 35;
}

/// Byte offsets for the `design_parameter_owner_legacy_68` record.
///
/// Spec §3.1. Record length 68 B.
///
/// ```text
/// Offsets are relative to the legacy parameter-owner primary header. The scope and local-ordinal lanes are absent; the scalar lane at offset 24 is nine zero bytes or 00 + f64.
/// ```
pub(crate) mod design_parameter_owner_legacy_68 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 68;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 19;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 20;
    /// Offset of `scalar_marker` (`u8`). Spec §3.1.
    pub(crate) const SCALAR_MARKER: usize = 24;
    /// Stated value of `scalar_marker` (`u8`). Spec §3.1.
    pub(crate) const SCALAR_MARKER_VALUE: u8 = 0;
    /// Offset of `scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SCALAR: usize = 25;
    /// Offset of `parameter_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_MARKER: usize = 33;
    /// Offset of `parameter_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_RECORD_INDEX: usize = 34;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 38;
    /// Offset of `owned_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNED_ORDINAL: usize = 44;
    /// Offset of `zero_run_5` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_5: usize = 48;
    /// Offset of `first_flag` (`u8`). Spec §3.1.
    pub(crate) const FIRST_FLAG: usize = 53;
    /// Offset of `second_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_FLAG: usize = 54;
    /// Offset of `companion_marker` (`u8`). Spec §3.1.
    pub(crate) const COMPANION_MARKER: usize = 55;
    /// Offset of `companion_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPANION_RECORD_INDEX: usize = 56;
    /// Offset of `zero_run_8_tail` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8_TAIL: usize = 60;
}

/// Byte offsets for the `design_parameter_owner_legacy_88` record.
///
/// Spec §3.1. Record length 88 B.
///
/// ```text
/// Offsets are relative to the legacy parameter-owner primary header. The scalar and local-ordinal lanes are absent.
/// ```
pub(crate) mod design_parameter_owner_legacy_88 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 88;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 19;
    /// Offset of `zero_run_13` (`bytes[13]`). Spec §3.1.
    pub(crate) const ZERO_RUN_13: usize = 20;
    /// Offset of `parameter_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_MARKER: usize = 33;
    /// Offset of `parameter_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_RECORD_INDEX: usize = 34;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 38;
    /// Offset of `owned_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNED_ORDINAL: usize = 44;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 48;
    /// Offset of `scope_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_MARKER: usize = 52;
    /// Offset of `scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SCOPE_RECORD_INDEX: usize = 53;
    /// Offset of `zero_run_8_between_scopes` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8_BETWEEN_SCOPES: usize = 57;
    /// Offset of `companion_marker` (`u8`). Spec §3.1.
    pub(crate) const COMPANION_MARKER: usize = 65;
    /// Offset of `companion_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPANION_RECORD_INDEX: usize = 66;
    /// Offset of `zero_run_7` (`bytes[7]`). Spec §3.1.
    pub(crate) const ZERO_RUN_7: usize = 70;
    /// Offset of `repeated_scope_marker` (`u8`). Spec §3.1.
    pub(crate) const REPEATED_SCOPE_MARKER: usize = 77;
    /// Offset of `repeated_scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_SCOPE_RECORD_INDEX: usize = 78;
    /// Offset of `zero_run_6_tail` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6_TAIL: usize = 82;
}

/// Byte offsets for the `draft_parting_prefix` record.
///
/// Spec §3.1. Record length 75 B.
pub(crate) mod draft_parting_prefix {
    /// Offset of `first_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SCALAR: usize = 57;
    /// Offset of `second_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SCALAR: usize = 65;
    /// Offset of `boundary_flag` (`bool8`). Spec §3.1.
    pub(crate) const BOUNDARY_FLAG: usize = 73;
    /// Offset of `fixed_edges_present` (`bool8`). Spec §3.1.
    pub(crate) const FIXED_EDGES_PRESENT: usize = 74;
}

/// Byte offsets for the `draft_parting_group_suffix` record.
///
/// Spec §3.1. Record length 37 B.
pub(crate) mod draft_parting_group_suffix {
    /// Offset of `pull_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PULL_REFERENCE: usize = 0;
    /// Offset of `tool_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TOOL_REFERENCE: usize = 11;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 22;
    /// Offset of `faces_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FACES_REFERENCE: usize = 26;
}

/// Byte offsets for the `draft_operation_prefix` record.
///
/// Spec §3.1. Record length 57 B.
pub(crate) mod draft_operation_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
    /// Offset of `form` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 21;
    /// Stated value of `form` (`u32`). Spec §3.1.
    pub(crate) const FORM_VALUE: u32 = 0x0000_0003;
    /// Offset of `anchor_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ANCHOR_KIND: usize = 25;
    /// Offset of `flipped` (`u8`). Spec §3.1.
    pub(crate) const FLIPPED: usize = 29;
    /// Offset of `tangent_chain` (`u8`). Spec §3.1.
    pub(crate) const TANGENT_CHAIN: usize = 30;
    /// Offset of `mode` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MODE: usize = 31;
    /// Offset of `angle_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE: usize = 35;
    /// Offset of `opposite_angle_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OPPOSITE_ANGLE_REFERENCE: usize = 46;
}

/// Byte offsets for the `shell_scope_prefix` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. An empty property block can follow the presence byte.
/// ```
pub(crate) mod shell_scope_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
}

/// Byte offsets for the `shell_scope_options` record.
///
/// Spec §3.1. Record length 2 B.
///
/// ```text
/// Offsets are relative to the first option of a version-3 Shell scope. The optional wall slots follow. A version-2 scope stores only the first option.
/// ```
pub(crate) mod shell_scope_options {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 2;
    /// Offset of `rounded_corners` (`u8`). Spec §3.1.
    pub(crate) const ROUNDED_CORNERS: usize = 1;
}

/// Byte offsets for the `copy_paste_bodies_scope_prefix` record.
///
/// Spec §3.1. Record length 47 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of a CopyPasteBodies scope with the marker word at offset 21.
/// ```
pub(crate) mod copy_paste_bodies_scope_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prologue_byte` (`u8`). Spec §3.1.
    pub(crate) const PROLOGUE_BYTE: usize = 20;
    /// Offset of `marker_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MARKER_WORD: usize = 21;
    /// Stated value of `marker_word` (`u32`). Spec §3.1.
    pub(crate) const MARKER_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_GROUP_REFERENCE: usize = 25;
    /// Offset of `relation_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 36;
}

/// Byte offsets for the `chamfer_scope_prologue` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. Prologue byte 0 ends the prologue at offset 21; prologue byte 1 is followed by u32 0 and ends it at offset 25. Each referenced set stores its own specification-kind word.
/// ```
pub(crate) mod chamfer_scope_prologue {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prologue_byte` (`u8`). Spec §3.1.
    pub(crate) const PROLOGUE_BYTE: usize = 20;
}

/// Byte offsets for the `chamfer_set_head` record.
///
/// Spec §3.1. Record length 22 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The parts after the tangent-chain byte have no fixed offset.
/// ```
pub(crate) mod chamfer_set_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 22;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `tangent_chain` (`u8`). Spec §3.1.
    pub(crate) const TANGENT_CHAIN: usize = 21;
}

/// Byte offsets for the `fillet_scope_prologue` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. Prologue byte 0 ends the prologue at offset 21; prologue byte 1 is followed by u32 0 and ends it at offset 25. The counted set and edge-group lists follow.
/// ```
pub(crate) mod fillet_scope_prologue {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prologue_byte` (`u8`). Spec §3.1.
    pub(crate) const PROLOGUE_BYTE: usize = 20;
}

/// Byte offsets for the `fillet_set_current_flags` record.
///
/// Spec §3.1. Record length 28 B.
///
/// ```text
/// Offsets are relative to the set record indexed header. Nullable references and counted runs of variable length follow.
/// ```
pub(crate) mod fillet_set_current_flags {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 28;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `two_offsets` (`u8`). Spec §3.1.
    pub(crate) const TWO_OFFSETS: usize = 21;
    /// Offset of `chordal` (`u8`). Spec §3.1.
    pub(crate) const CHORDAL: usize = 22;
    /// Offset of `constant` (`u8`). Spec §3.1.
    pub(crate) const CONSTANT: usize = 23;
    /// Offset of `offset_reversal` (`u8`). Spec §3.1.
    pub(crate) const OFFSET_REVERSAL: usize = 24;
    /// Offset of `curvature_continuity` (`u8`). Spec §3.1.
    pub(crate) const CURVATURE_CONTINUITY: usize = 25;
    /// Offset of `tangent_chain` (`u8`). Spec §3.1.
    pub(crate) const TANGENT_CHAIN: usize = 26;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 27;
}

/// Byte offsets for the `fillet_set_compact_constant` record.
///
/// Spec §3.1. Record length 93 B.
pub(crate) mod fillet_set_compact_constant {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 93;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 22;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 24;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 27;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 59;
    /// Offset of `radius_owner_padding` (`bytes[4]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_PADDING: usize = 70;
    /// Offset of `set_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SET_ORDINAL: usize = 74;
    /// Offset of `tangency_weight_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TANGENCY_WEIGHT_OWNER_REFERENCE: usize = 78;
    /// Offset of `tangency_weight_owner_padding` (`bytes[4]`). Spec §3.1.
    pub(crate) const TANGENCY_WEIGHT_OWNER_PADDING: usize = 89;
}

/// Byte offsets for the `fillet_set_short_constant` record.
///
/// Spec §3.1. Record length 80 B.
pub(crate) mod fillet_set_short_constant {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 80;
    /// Offset of `zero_run_at_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_AT_11: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 22;
    /// Stated value of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run_at_23` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_AT_23: usize = 23;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 26;
    /// Offset of `zero_run_at_37` (`bytes[20]`). Spec §3.1.
    pub(crate) const ZERO_RUN_AT_37: usize = 37;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 57;
    /// Offset of `zero_run_at_68` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_RUN_AT_68: usize = 68;
}

/// Byte offsets for the `fillet_set_full_round` record.
///
/// Spec §3.1. Record length 77 B.
///
/// ```text
/// Offsets are relative to the set record indexed header; the frame ends at the indexed header of the group.
/// ```
pub(crate) mod fillet_set_full_round {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 77;
    /// Offset of `zero_run_40` (`bytes[40]`). Spec §3.1.
    pub(crate) const ZERO_RUN_40: usize = 11;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 51;
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 62;
}

/// Byte offsets for the `full_round_group_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of the record.
/// ```
pub(crate) mod full_round_group_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 36;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 21;
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `member_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const MEMBER_REFERENCE: usize = 25;
}

/// Byte offsets for the `full_round_selection_prefix` record.
///
/// Spec §3.1. Record length 200 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of the record.
/// ```
pub(crate) mod full_round_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 200;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `face_list_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FACE_LIST_REFERENCE: usize = 21;
    /// Offset of `first_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_WORD: usize = 32;
    /// Stated value of `first_word` (`u32`). Spec §3.1.
    pub(crate) const FIRST_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `asset_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_LENGTH: usize = 36;
    /// Offset of `context_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONTEXT_LENGTH: usize = 112;
    /// Offset of `second_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_WORD: usize = 188;
    /// Stated value of `second_word` (`u32`). Spec §3.1.
    pub(crate) const SECOND_WORD_VALUE: u32 = 0x0000_0002;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 192;
    /// Stated value of `zero_word` (`u32`). Spec §3.1.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `identity_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_COUNT: usize = 196;
}

/// Byte offsets for the `full_round_selection_tail` record.
///
/// Spec §3.1. Record length 82 B.
///
/// ```text
/// Offsets are relative to the end of the counted references of the selection. The paired indexed header follows this tail.
/// ```
pub(crate) mod full_round_selection_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 82;
    /// Offset of `first_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_WORD: usize = 0;
    /// Stated value of `first_word` (`u32`). Spec §3.1.
    pub(crate) const FIRST_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `open_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OPEN_REFERENCE: usize = 4;
    /// Offset of `role_word` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ROLE_WORD: usize = 15;
    /// Stated value of `role_word` (`u64`). Spec §3.1.
    pub(crate) const ROLE_WORD_VALUE: u64 = 0x0000_0000_0000_0008;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 23;
    /// Offset of `word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const WORD: usize = 29;
    /// Offset of `scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SCALAR: usize = 33;
    /// Offset of `word_repeat` (`u32`, little-endian). Spec §3.1.
    pub(crate) const WORD_REPEAT: usize = 41;
    /// Offset of `second_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_RECORD_REFERENCE: usize = 45;
    /// Offset of `flag_run` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAG_RUN: usize = 56;
    /// Stated value of `flag_run` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAG_RUN_VALUE: [u8; 3] = [0x01, 0x00, 0x00];
    /// Offset of `first_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_RECORD_REFERENCE: usize = 59;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 70;
    /// Stated value of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 71;
}

/// Byte offsets for the `full_round_face_pick` record.
///
/// Spec §3.1. Record length 72 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of the record.
/// ```
pub(crate) mod full_round_face_pick {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 72;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `parameters` (`f64[2]`, little-endian). Spec §3.1.
    pub(crate) const PARAMETERS: usize = 21;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const POINT: usize = 37;
    /// Offset of `recipe_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RECIPE_REFERENCE: usize = 61;
}

/// Byte offsets for the `full_round_face_list` record.
///
/// Spec §3.1. Record length 67 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of the record.
/// ```
pub(crate) mod full_round_face_list {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 67;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 21;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `first_side_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_COUNT: usize = 22;
    /// Stated value of `first_side_count` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `first_side_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_REFERENCE: usize = 26;
    /// Offset of `second_side_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_COUNT: usize = 37;
    /// Stated value of `second_side_count` (`u32`). Spec §3.1.
    pub(crate) const SECOND_SIDE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_side_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_REFERENCE: usize = 41;
    /// Offset of `center_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CENTER_COUNT: usize = 52;
    /// Stated value of `center_count` (`u32`). Spec §3.1.
    pub(crate) const CENTER_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `center_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CENTER_REFERENCE: usize = 56;
}

/// Byte offsets for the `fillet_set_asymmetric` record.
///
/// Spec §3.1. Record length 97 B.
///
/// ```text
/// Offsets are relative to the set record indexed header; the frame ends at the next indexed header.
/// ```
pub(crate) mod fillet_set_asymmetric {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 97;
    /// Offset of `zero_run_10_at_11` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10_AT_11: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 21;
    /// Stated value of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run_5_at_22` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_5_AT_22: usize = 22;
    /// Offset of `compatibility_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPATIBILITY_WORD: usize = 27;
    /// Stated value of `compatibility_word` (`u32`). Spec §3.1.
    pub(crate) const COMPATIBILITY_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `offset_one_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OFFSET_ONE_OWNER_REFERENCE: usize = 31;
    /// Offset of `offset_two_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OFFSET_TWO_OWNER_REFERENCE: usize = 42;
    /// Offset of `zero_run_19_at_53` (`bytes[19]`). Spec §3.1.
    pub(crate) const ZERO_RUN_19_AT_53: usize = 53;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 72;
    /// Offset of `zero_run_1_at_83` (`bytes[1]`). Spec §3.1.
    pub(crate) const ZERO_RUN_1_AT_83: usize = 83;
    /// Offset of `first_control_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_CONTROL_WORD: usize = 84;
    /// Stated value of `first_control_word` (`u32`). Spec §3.1.
    pub(crate) const FIRST_CONTROL_WORD_VALUE: u32 = 0x0000_0002;
    /// Offset of `zero_run_5_at_88` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_5_AT_88: usize = 88;
    /// Offset of `second_control_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_CONTROL_WORD: usize = 93;
    /// Stated value of `second_control_word` (`u32`). Spec §3.1.
    pub(crate) const SECOND_CONTROL_WORD_VALUE: u32 = 0x0000_0003;
}

/// Byte offsets for the `thicken_scope_prologue` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The prologue marker and the optional corner byte place the result operation at offset 21, 22, 25, or 26.
/// ```
pub(crate) mod thicken_scope_prologue {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prologue_marker` (`u8`). Spec §3.1.
    pub(crate) const PROLOGUE_MARKER: usize = 20;
}

/// Byte offsets for the `mirror_settings_prefix` record.
///
/// Spec §Assembly operands. Record length 44 B.
///
/// ```text
/// Offsets are relative to the record's indexed header. Further fields follow the prefix.
/// ```
pub(crate) mod mirror_settings_prefix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 44;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `combine` (`u8`). Spec §Assembly operands.
    pub(crate) const COMBINE: usize = 21;
    /// Offset of `stitch_tolerance_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const STITCH_TOLERANCE_REFERENCE: usize = 22;
    /// Offset of `plane_group_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PLANE_GROUP_REFERENCE: usize = 33;
}

/// Byte offsets for the `design_mirror_scope_class441_count_owner` record.
///
/// Spec §3.1. Record length 99 B.
///
/// ```text
/// Offsets are relative to the class-426 primary indexed header. The paired class-267 indexed header begins at offset 99.
/// ```
pub(crate) mod design_mirror_scope_class441_count_owner {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 99;
    /// Stated value of `local_ordinal` (`u32`). Spec §3.1.
    pub(crate) const LOCAL_ORDINAL_VALUE: u32 = 0x0000_0000;
    /// Offset of `count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COUNT: usize = 40;
    /// Stated value of `count` (`u32`). Spec §3.1.
    pub(crate) const COUNT_VALUE: u32 = 0x0000_0002;
    /// Stated value of `owned_ordinal` (`u32`). Spec §3.1.
    pub(crate) const OWNED_ORDINAL_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `design_hole_point_data_v1_prefix` record.
///
/// Spec §3.1. Record length 97 B.
///
/// ```text
/// Offsets are relative to the version-one Hole point-data primary indexed header. The counted non-null reference run follows the fixed prefix.
/// ```
pub(crate) mod design_hole_point_data_v1_prefix {
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const DIRECTION: usize = 49;
    /// Offset of `input_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INPUT_COUNT: usize = 93;
}

/// Byte offsets for the `silhouette_split_scope_header` record.
///
/// Spec §3.1. Record length 21 B.
pub(crate) mod silhouette_split_scope_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `property_flag` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_FLAG: usize = 20;
}

/// Byte offsets for the `silhouette_split_selection_prefix` record.
///
/// Spec §3.1. Record length 31 B.
pub(crate) mod silhouette_split_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 31;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
    /// Offset of `carrier` (`bytes[11]`). Spec §3.1.
    pub(crate) const CARRIER: usize = 8;
    /// Offset of `result_mode` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_MODE: usize = 19;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 23;
    /// Offset of `browser_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BROWSER_COUNT: usize = 27;
}

/// Byte offsets for the `scale_modern_operation_prefix` record.
///
/// Spec §3.1. Record length 79 B.
///
/// ```text
/// Offsets are relative to the modern Scale scope's primary indexed header. The ordered-reference tail continues after this fixed operation prefix.
/// ```
pub(crate) mod scale_modern_operation_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 79;
}

/// Byte offsets for the `scale_legacy_operation_prefix` record.
///
/// Spec §3.1. Record length 75 B.
///
/// ```text
/// Offsets are relative to the legacy Scale scope's primary indexed header. The frame tail carries the ordered-reference members.
/// ```
pub(crate) mod scale_legacy_operation_prefix {
    /// Record length in bytes. Spec §3.1.
    #[cfg(test)]
    pub(crate) const LEN: usize = 75;
    /// Offset of `factor` (`f64`, little-endian). Spec §3.1.
    pub(crate) const FACTOR: usize = 21;
    /// Offset of `center_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CENTER_REFERENCE: usize = 29;
    /// Offset of `factor_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FACTOR_REFERENCE: usize = 40;
}

/// Byte offsets for the `scale_legacy_uniform_head` record.
///
/// Spec §3.1. Record length 221 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The LP-UTF16 kind code units start at offset 221, and `scale_legacy_uniform_tail` gives the offsets after them.
/// ```
pub(crate) mod scale_legacy_uniform_head {
    /// Offset of `null_guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NULL_GUID_CODE_UNIT_COUNT: usize = 75;
    /// Offset of `zero_before_reference_table` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_REFERENCE_TABLE: usize = 151;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 154;
}

/// Byte offsets for the `scale_counted_group_head` record.
///
/// Spec §3.1. Record length 56 B.
pub(crate) mod scale_counted_group_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 56;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 51;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 52;
}

/// Byte offsets for the `scale_counted_group_suffix` record.
///
/// Spec §3.1. Record length 8 B.
pub(crate) mod scale_counted_group_suffix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE: usize = 0;
    /// Stated value of `one` (`u32`). Spec §3.1.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO: usize = 4;
    /// Stated value of `zero` (`u32`). Spec §3.1.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `scale_axis_owner_prefix` record.
///
/// Spec §3.1. Record length 95 B.
pub(crate) mod scale_axis_owner_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 95;
    /// Offset of `zero_run_18` (`bytes[18]`). Spec §3.1.
    pub(crate) const ZERO_RUN_18: usize = 11;
    /// Offset of `center_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CENTER_REFERENCE: usize = 29;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 40;
    /// Stated value of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE: usize = 41;
    /// Stated value of `one` (`u32`). Spec §3.1.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_word` (`u16`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 45;
    /// Stated value of `zero_word` (`u16`). Spec §3.1.
    pub(crate) const ZERO_WORD_VALUE: u16 = 0x0000;
    /// Offset of `x_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const X_OWNER: usize = 47;
    /// Offset of `y_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const Y_OWNER: usize = 58;
    /// Offset of `z_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const Z_OWNER: usize = 69;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 80;
    /// Stated value of `group_count` (`u32`). Spec §3.1.
    pub(crate) const GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 84;
}

/// Byte offsets for the `scale_axis_owner_modern_head` record.
///
/// Spec §3.1. Record length 33 B.
pub(crate) mod scale_axis_owner_modern_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 33;
    /// Offset of `leading_zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const LEADING_ZERO_RUN: usize = 11;
    /// Offset of `factor_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FACTOR_KIND: usize = 20;
    /// Stated value of `factor_kind` (`u32`). Spec §3.1.
    pub(crate) const FACTOR_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `trailing_zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const TRAILING_ZERO_RUN: usize = 24;
}

/// Byte offsets for the `scale_legacy_uniform_tail` record.
///
/// Spec §3.1. Record length 78 B.
///
/// ```text
/// Offsets are relative to the first byte after the LP-UTF16 kind code units of the 299-byte-payload legacy uniform Scale form, for any kind spelling. The paired same-index header follows the tail.
/// ```
pub(crate) mod scale_legacy_uniform_tail {
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 31;
}

/// Byte offsets for the `paramesh_compact_v6_body_prefix` record.
///
/// Spec §3.1. Record length 38 B.
pub(crate) mod paramesh_compact_v6_body_prefix {
    /// Offset of `first_presence` (`u8`). Spec §3.1.
    pub(crate) const FIRST_PRESENCE: usize = 37;
}

/// Byte offsets for the `paramesh_entry_name_prefix` record.
///
/// Spec §3.1. Record length 32 B.
///
/// ```text
/// Offsets are relative to the entry-name record's indexed header. The variable u32-count UTF-16LE entry name starts at offset 32 and ends at the primary-record boundary.
/// ```
pub(crate) mod paramesh_entry_name_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 32;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `guid_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GUID_RECORD_REFERENCE: usize = 21;
}

/// Byte offsets for the `paramesh_operation_member_prefix` record.
///
/// Spec §3.1. Record length 32 B.
///
/// ```text
/// Offsets are relative to the mesh operation member's indexed header.
/// ```
pub(crate) mod paramesh_operation_member_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 32;
    /// Offset of `indexed_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const INDEXED_HEADER: usize = 0;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_REFERENCE: usize = 21;
}

/// Byte offsets for the `inline_mesh_scope` record.
///
/// Spec §3.1. Record length 36 B.
pub(crate) mod inline_mesh_scope {
    /// Offset of `mesh_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MESH_COUNT: usize = 21;
    /// Offset of `mesh_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const MESH_REFERENCE: usize = 25;
}

/// Byte offsets for the `inline_mesh_record` record.
///
/// Spec §3.1. Record length 113 B.
pub(crate) mod inline_mesh_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 113;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 77;
    /// Offset of `coordinate_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COORDINATE_COUNT: usize = 109;
}

/// Byte offsets for the `inline_mesh_topology` record.
///
/// Spec §3.1. Record length 44 B.
pub(crate) mod inline_mesh_topology {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 44;
    /// Offset of `coordinate_count_copy` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COORDINATE_COUNT_COPY: usize = 0;
    /// Offset of `triangle_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TRIANGLE_COUNT: usize = 8;
    /// Offset of `corner_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CORNER_COUNT: usize = 28;
    /// Offset of `corner_count_copy` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CORNER_COUNT_COPY: usize = 40;
}

/// Byte offsets for the `mesh_face_groups_scope_prefix` record.
///
/// Spec §3.1. Record length 21 B.
pub(crate) mod mesh_face_groups_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
}

/// Byte offsets for the `mesh_face_group_uuid` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod mesh_face_group_uuid {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `text` (`bytes[36]`). Spec §3.1.
    pub(crate) const TEXT: usize = 4;
}

/// Byte offsets for the `mesh_operation_scope_prefix` record.
///
/// Spec §3.1. Record length 21 B.
pub(crate) mod mesh_operation_scope_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
}

/// Byte offsets for the `mesh_separate_scope_tail` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Relative origin is the first byte after the complete counted body-reference run. The source reference in this fixed-width form is eleven bytes.
/// ```
pub(crate) mod mesh_separate_scope_tail {
    /// Offset of `multiple_bodies` (`u8`). Spec §3.1.
    pub(crate) const MULTIPLE_BODIES: usize = 0;
    /// Offset of `keep_body` (`u8`). Spec §3.1.
    pub(crate) const KEEP_BODY: usize = 1;
    /// Offset of `separation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SEPARATION: usize = 2;
    /// Offset of `output_geometry` (`u8`). Spec §3.1.
    pub(crate) const OUTPUT_GEOMETRY: usize = 6;
    /// Offset of `input_geometry` (`u8`). Spec §3.1.
    pub(crate) const INPUT_GEOMETRY: usize = 7;
    /// Offset of `zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO: usize = 8;
    /// Offset of `source_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const SOURCE_GROUP: usize = 12;
}

/// Byte offsets for the `mesh_separate_common_envelope` record.
///
/// Spec §3.1. Record length 79 B.
///
/// ```text
/// Relative origin is the first byte after the Separate source-group separator. The common table count follows this envelope.
/// ```
pub(crate) mod mesh_separate_common_envelope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 79;
    /// Offset of `guid_utf16` (`u16[36]`, little-endian). Spec §3.1.
    pub(crate) const GUID_UTF16: usize = 4;
    /// Offset of `zeros` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZEROS: usize = 76;
}

/// Byte offsets for the `mesh_convert_input_prefix` record.
///
/// Spec §3.1. Record length 33 B.
pub(crate) mod mesh_convert_input_prefix {
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 22;
}

/// Byte offsets for the `mesh_convert_output_prefix` record.
///
/// Spec §3.1. Record length 110 B.
pub(crate) mod mesh_convert_output_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `guid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_LENGTH: usize = 21;
}

/// Byte offsets for the `mesh_tessellate_scope_prefix` record.
///
/// Spec §3.1. Record length 69 B.
///
/// ```text
/// The counted operand references, the quad flag, the refinement selector, and four zero bytes follow the count.
/// ```
pub(crate) mod mesh_tessellate_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    #[cfg(test)]
    pub(crate) const LEN: usize = 69;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 0;
    /// Offset of `edge_length_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_LENGTH_OWNER: usize = 21;
    /// Offset of `operand_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERAND_COUNT: usize = 65;
}

/// Byte offsets for the `mesh_tessellate_operand` record.
///
/// Spec §3.1. Record length 49 B.
pub(crate) mod mesh_tessellate_operand {
    /// Record length in bytes. Spec §3.1.
    #[cfg(test)]
    pub(crate) const LEN: usize = 49;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 21;
    /// Offset of `body_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_REFERENCE: usize = 32;
}

/// Byte offsets for the `mesh_operation_group_prefix` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod mesh_operation_group_prefix {
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 21;
}

/// Byte offsets for the `paramesh_guid_join_prefix` record.
///
/// Spec §3.1. Record length 83 B.
///
/// ```text
/// Offsets are relative to the container-GUID record's indexed header. A type-specific tail can follow the fixed join prefix.
/// ```
pub(crate) mod paramesh_guid_join_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 83;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `opaque_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const OPAQUE_RUN_11: usize = 21;
    /// Offset of `fusion_uuid` (`bytes[40]`). Spec §3.1.
    pub(crate) const FUSION_UUID: usize = 32;
    /// Offset of `entry_name_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const ENTRY_NAME_BACKLINK: usize = 72;
}

/// Byte offsets for the `paramesh_flagged_mesh_body_join_prefix` record.
///
/// Spec §3.1. Record length 568 B.
pub(crate) mod paramesh_flagged_mesh_body_join_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 568;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `flagged_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FLAGGED_WORD: usize = 21;
    /// Offset of `body_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_WORD: usize = 25;
    /// Offset of `first_presence` (`u8`). Spec §3.1.
    pub(crate) const FIRST_PRESENCE: usize = 45;
    /// Offset of `first_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_TRANSFORM: usize = 46;
    /// Offset of `second_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_TRANSFORM: usize = 175;
    /// Offset of `feature_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FEATURE_SCOPE_REFERENCE: usize = 512;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const WRAPPER_REFERENCE: usize = 523;
    /// Offset of `body_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_OWNER_REFERENCE: usize = 534;
    /// Offset of `container_guid_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CONTAINER_GUID_REFERENCE: usize = 545;
    /// Offset of `scene_node_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCENE_NODE_REFERENCE: usize = 557;
}

/// Byte offsets for the `paramesh_mesh_body_join_prefix` record.
///
/// Spec §3.1. Record length 564 B.
pub(crate) mod paramesh_mesh_body_join_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 564;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_WORD: usize = 21;
    /// Offset of `first_presence` (`u8`). Spec §3.1.
    pub(crate) const FIRST_PRESENCE: usize = 41;
    /// Offset of `first_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_TRANSFORM: usize = 42;
    /// Offset of `second_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_TRANSFORM: usize = 171;
    /// Offset of `feature_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FEATURE_SCOPE_REFERENCE: usize = 508;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const WRAPPER_REFERENCE: usize = 519;
    /// Offset of `body_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_OWNER_REFERENCE: usize = 530;
    /// Offset of `container_guid_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CONTAINER_GUID_REFERENCE: usize = 541;
    /// Offset of `scene_node_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCENE_NODE_REFERENCE: usize = 553;
}

/// Byte offsets for the `paramesh_mesh_collection_prefix` record.
///
/// Spec §3.1. Record length 38 B.
pub(crate) mod paramesh_mesh_collection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 21;
    /// Offset of `constant_01_01` (`bytes[2]`). Spec §3.1.
    pub(crate) const CONSTANT_01_01: usize = 25;
    /// Offset of `texture_table_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TEXTURE_TABLE_REFERENCE: usize = 27;
}

/// Byte offsets for the `paramesh_mesh_collection_base_prefix` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the nested CommonData indexed header at collection offset 38. The variable body-reference list starts at nested offset 24, which is collection offset 62.
/// ```
pub(crate) mod paramesh_mesh_collection_base_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 20;
}

/// Byte offsets for the `paramesh_texture_table_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the texture-table indexed header. The first variable flags-map entry starts at offset 25.
/// ```
pub(crate) mod paramesh_texture_table_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `flags_map_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FLAGS_MAP_COUNT: usize = 21;
}

/// Byte offsets for the `paramesh_texture_filename_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the filename-record indexed header. UTF-16LE code units start at offset 25 and continue to the primary-record boundary.
/// ```
pub(crate) mod paramesh_texture_filename_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `basename_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BASENAME_CODE_UNIT_COUNT: usize = 21;
}

/// Byte offsets for the `paramesh_body_wrapper` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod paramesh_body_wrapper {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_REFERENCE: usize = 21;
    /// Offset of `zero_tail_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_TAIL_8: usize = 32;
}

/// Byte offsets for the `paramesh_feature_scope_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the `Base Mesh Feature` indexed header. The ordered body-reference list starts at offset 25.
/// ```
pub(crate) mod paramesh_feature_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 21;
}

/// Byte offsets for the `paramesh_flagged_feature_scope_prefix` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod paramesh_flagged_feature_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `flagged_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FLAGGED_WORD: usize = 21;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 25;
}

/// Byte offsets for the `paramesh_feature_scope_base` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod paramesh_feature_scope_base {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `scope_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_OWNER_REFERENCE: usize = 19;
}

/// Byte offsets for the `paramesh_scene_state` record.
///
/// Spec §3.1. Record length 95 B.
pub(crate) mod paramesh_scene_state {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 95;
    /// Offset of `zero_run_34` (`bytes[34]`). Spec §3.1.
    pub(crate) const ZERO_RUN_34: usize = 11;
    /// Offset of `footer_marker` (`u8`). Spec §3.1.
    pub(crate) const FOOTER_MARKER: usize = 45;
    /// Offset of `footer_mask` (`bytes[49]`). Spec §3.1.
    pub(crate) const FOOTER_MASK: usize = 46;
}

/// Byte offsets for the `paramesh_scene_node` record.
///
/// Spec §3.1. Record length 133 B.
pub(crate) mod paramesh_scene_node {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 133;
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `constant_two_a` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_TWO_A: usize = 25;
    /// Offset of `constant_two_b` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_TWO_B: usize = 29;
    /// Offset of `scene_state_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCENE_STATE_REFERENCE: usize = 33;
    /// Offset of `constant_three` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_THREE: usize = 44;
    /// Offset of `auxiliary_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AUXILIARY_RECORD_REFERENCE: usize = 48;
    /// Offset of `zero_run_24` (`bytes[24]`). Spec §3.1.
    pub(crate) const ZERO_RUN_24: usize = 59;
    /// Offset of `footer_marker` (`u8`). Spec §3.1.
    pub(crate) const FOOTER_MARKER: usize = 83;
    /// Offset of `footer_mask` (`bytes[49]`). Spec §3.1.
    pub(crate) const FOOTER_MASK: usize = 84;
}

/// Byte offsets for the `paramesh_scene_node_placed` record.
///
/// Spec §3.1. Record length 261 B.
pub(crate) mod paramesh_scene_node_placed {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 261;
    /// Offset of `zero_run_25` (`bytes[25]`). Spec §3.1.
    pub(crate) const ZERO_RUN_25: usize = 59;
    /// Offset of `transform` (`bytes[128]`). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 84;
    /// Offset of `footer_mask` (`bytes[49]`). Spec §3.1.
    pub(crate) const FOOTER_MASK: usize = 212;
}

/// Byte offsets for the `paramesh_collection_owner_backlink_prefix` record.
///
/// Spec §3.1. Record length 273 B.
pub(crate) mod paramesh_collection_owner_backlink_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 273;
    /// Offset of `collection_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const COLLECTION_BACKLINK: usize = 262;
}

/// Byte offsets for the `paramesh_collection_owner_v21` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// Offsets are relative to the collection-owner indexed header. The name code units follow the count, and the later fields start at the version-22 offsets plus the name length.
/// ```
pub(crate) mod paramesh_collection_owner_v21 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `name_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NAME_COUNT: usize = 25;
}

/// Byte offsets for the `paramesh_collection_owner_v17` record.
///
/// Spec §3.1. Record length 252 B.
pub(crate) mod paramesh_collection_owner_v17 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 252;
    /// Offset of `collection_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const COLLECTION_BACKLINK: usize = 241;
}

/// Byte offsets for the `assembly_class_406_261_scope_671` record.
///
/// Spec §Assembly operands. Record length 671 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The paired class-261 header starts at offset 671; the frame carries two standard operand transforms and a two-locator path run.
/// ```
pub(crate) mod assembly_class_406_261_scope_671 {
    /// Offset of `first_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_REFERENCE: usize = 28;
    /// Offset of `first_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_TRANSFORM: usize = 40;
    /// Offset of `second_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_REFERENCE: usize = 168;
    /// Offset of `second_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_TRANSFORM: usize = 180;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 388;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 399;
}

/// Byte offsets for the `assembly_class_383_258_scope_1011` record.
///
/// Spec §Assembly operands. Record length 1011 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The paired class-258 header starts at offset 1011.
/// ```
pub(crate) mod assembly_class_383_258_scope_1011 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 1011;
    /// Offset of `first_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_REFERENCE: usize = 28;
    /// Offset of `first_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_TRANSFORM: usize = 40;
    /// Offset of `second_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_REFERENCE: usize = 168;
    /// Offset of `second_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_TRANSFORM: usize = 180;
    /// Offset of `standard_tail_marker` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const STANDARD_TAIL_MARKER: usize = 308;
}

/// Byte offsets for the `assembly_class_388_266_scope_968` record.
///
/// Spec §Assembly operands. Record length 968 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The paired class-266 header starts at offset 968. The 35-entry reference table is interleaved with six nested construction records and the final four alignment owners.
/// ```
pub(crate) mod assembly_class_388_266_scope_968 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 968;
    /// Offset of `scope_flags` (`bytes[6]`). Spec §Assembly operands.
    pub(crate) const SCOPE_FLAGS: usize = 20;
    /// Stated value of `scope_flags` (`bytes[6]`). Spec §Assembly operands.
    pub(crate) const SCOPE_FLAGS_VALUE: [u8; 6] = [0x01, 0x00, 0x00, 0x00, 0x00, 0x01];
    /// Offset of `first_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_REFERENCE: usize = 28;
    /// Offset of `first_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_TRANSFORM: usize = 40;
    /// Offset of `second_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_REFERENCE: usize = 168;
    /// Offset of `second_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_TRANSFORM: usize = 180;
    /// Offset of `operand_path_locator_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const OPERAND_PATH_LOCATOR_COUNT: usize = 362;
    /// Stated value of `operand_path_locator_count` (`u32`). Spec §Assembly operands.
    pub(crate) const OPERAND_PATH_LOCATOR_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `operand_path_locator_references` (`bytes[22]`). Spec §Assembly operands.
    pub(crate) const OPERAND_PATH_LOCATOR_REFERENCES: usize = 366;
    /// Offset of `external_component_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const EXTERNAL_COMPONENT_REFERENCE: usize = 388;
    /// Offset of `component_identity` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const COMPONENT_IDENTITY: usize = 399;
    /// Stated value of `reference_count` (`u32`). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0023;
    /// Offset of `reference_entries` (`bytes[385]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_ENTRIES: usize = 482;
    /// Offset of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER: usize = 867;
    /// Stated value of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `kind_code_unit_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const KIND_CODE_UNIT_COUNT: usize = 871;
    /// Stated value of `kind_code_unit_count` (`u32`). Spec §Assembly operands.
    pub(crate) const KIND_CODE_UNIT_COUNT_VALUE: u32 = 0x0000_0008;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const FEATURE_ORDINAL: usize = 891;
}

/// Byte offsets for the `assembly_legacy_class_412_path_425` record.
///
/// Spec §Assembly operands. Record length 425 B.
///
/// ```text
/// Offsets are relative to the class-412 indexed header. Each GUID field is a 36-code-unit LP-UTF16 value.
/// ```
pub(crate) mod assembly_legacy_class_412_path_425 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 425;
    /// Offset of `path_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const PATH_MARKER: usize = 21;
    /// Stated value of `path_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const OCCURRENCE_GUID: usize = 25;
    /// Offset of `first_identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const FIRST_IDENTITY_GUID: usize = 101;
    /// Offset of `second_identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const SECOND_IDENTITY_GUID: usize = 177;
    /// Offset of `identity_separator` (`u64`, little-endian). Spec §Assembly operands.
    pub(crate) const IDENTITY_SEPARATOR: usize = 253;
    /// Stated value of `identity_separator` (`u64`). Spec §Assembly operands.
    pub(crate) const IDENTITY_SEPARATOR_VALUE: u64 = 0x0000_0000_0000_0002;
    /// Offset of `third_identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const THIRD_IDENTITY_GUID: usize = 261;
    /// Offset of `fourth_identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const FOURTH_IDENTITY_GUID: usize = 337;
    /// Offset of `path_tail_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PATH_TAIL_COUNT: usize = 413;
    /// Stated value of `path_tail_count` (`u32`). Spec §Assembly operands.
    pub(crate) const PATH_TAIL_COUNT_VALUE: u32 = 0x0000_0002;
}

/// Byte offsets for the `assembly_legacy_class_369_path_wrapper_one` record.
///
/// Spec §Assembly operands. Record length 37 B.
pub(crate) mod assembly_legacy_class_369_path_wrapper_one {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 37;
    /// Offset of `wrapper_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const WRAPPER_MARKER: usize = 21;
    /// Offset of `path_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PATH_COUNT: usize = 22;
    /// Stated value of `path_count` (`u32`). Spec §Assembly operands.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `path_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATH_REFERENCE: usize = 26;
}

/// Byte offsets for the `assembly_legacy_class_369_path_wrapper_two` record.
///
/// Spec §Assembly operands. Record length 48 B.
pub(crate) mod assembly_legacy_class_369_path_wrapper_two {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 48;
    /// Offset of `wrapper_marker` (`u8`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const WRAPPER_MARKER: usize = 21;
    /// Offset of `path_count` (`u32`, little-endian). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const PATH_COUNT: usize = 22;
    /// Stated value of `path_count` (`u32`). Spec §Assembly operands.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `path_references` (`bytes[22]`). Spec §Assembly operands.
    pub(crate) const PATH_REFERENCES: usize = 26;
}

/// Byte offsets for the `assembly_class_383_258_frame_387_leading` record.
///
/// Spec §Assembly operands. Record length 188 B.
///
/// ```text
/// Offsets are relative to the class-387 primary indexed header; the paired class-258 header starts at offset 188.
/// ```
pub(crate) mod assembly_class_383_258_frame_387_leading {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 188;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_REFERENCE: usize = 70;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 177;
}

/// Byte offsets for the `assembly_class_383_258_frame_387_child` record.
///
/// Spec §Assembly operands. Record length 199 B.
///
/// ```text
/// Offsets are relative to the class-387 primary indexed header; the paired class-258 header starts at offset 199.
/// ```
pub(crate) mod assembly_class_383_258_frame_387_child {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 199;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_REFERENCE: usize = 70;
    /// Offset of `leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const LEADING_REFERENCE: usize = 81;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 188;
}

/// Byte offsets for the `assembly_class_383_258_frame_394` record.
///
/// Spec §Assembly operands. Record length 215 B.
///
/// ```text
/// Offsets are relative to the class-394 primary indexed header; the paired class-258 header starts at offset 215.
/// ```
pub(crate) mod assembly_class_383_258_frame_394 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 215;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_REFERENCE: usize = 97;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 204;
}

/// Byte offsets for the `assembly_class_383_258_frame_359_identity` record.
///
/// Spec §Assembly operands. Record length 282 B.
///
/// ```text
/// Offsets are relative to the class-359 primary indexed header; the paired class-258 header starts at offset 282.
/// ```
pub(crate) mod assembly_class_383_258_frame_359_identity {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 282;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const OCCURRENCE_GUID: usize = 37;
    /// Offset of `identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_GUID: usize = 113;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 271;
}

/// Byte offsets for the `assembly_class_383_258_frame_378_carrier` record.
///
/// Spec §Assembly operands. Record length 410 B.
///
/// ```text
/// Offsets are relative to the class-378 primary indexed header; the paired class-258 header starts at offset 410.
/// ```
pub(crate) mod assembly_class_383_258_frame_378_carrier {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 410;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 49;
    /// Offset of `child_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const CHILD_REFERENCE: usize = 197;
    /// Offset of `second_face_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_FACE_REFERENCE: usize = 212;
    /// Offset of `first_face_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_FACE_REFERENCE: usize = 223;
    /// Offset of `placement_owner_references` (`bytes[44]`). Spec §Assembly operands.
    pub(crate) const PLACEMENT_OWNER_REFERENCES: usize = 242;
    /// Offset of `repeated_child_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REPEATED_CHILD_REFERENCE: usize = 290;
    /// Offset of `repeated_first_face_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REPEATED_FIRST_FACE_REFERENCE: usize = 301;
    /// Offset of `repeated_second_face_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REPEATED_SECOND_FACE_REFERENCE: usize = 312;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 399;
}

/// Byte offsets for the `assembly_class_363_264_frame_360_leading` record.
///
/// Spec §Assembly operands. Record length 188 B.
///
/// ```text
/// Offsets are relative to the class-360 primary indexed header; the paired class-264 header starts at offset 188.
/// ```
pub(crate) mod assembly_class_363_264_frame_360_leading {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 188;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_REFERENCE: usize = 70;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 177;
}

/// Byte offsets for the `assembly_class_363_264_frame_360_child` record.
///
/// Spec §Assembly operands. Record length 199 B.
///
/// ```text
/// Offsets are relative to the class-360 primary indexed header; the paired class-264 header starts at offset 199.
/// ```
pub(crate) mod assembly_class_363_264_frame_360_child {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 199;
    /// Offset of `leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const LEADING_REFERENCE: usize = 81;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 188;
}

/// Byte offsets for the `assembly_class_363_264_frame_386_terminal` record.
///
/// Spec §Assembly operands. Record length 215 B.
///
/// ```text
/// Offsets are relative to the class-386 primary indexed header; the paired class-264 header starts at offset 215.
/// ```
pub(crate) mod assembly_class_363_264_frame_386_terminal {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 215;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_REFERENCE: usize = 97;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 204;
}

/// Byte offsets for the `assembly_class_363_264_frame_388_identity` record.
///
/// Spec §Assembly operands. Record length 614 B.
///
/// ```text
/// Offsets are relative to the class-388 primary indexed header; the paired class-264 header starts at offset 614.
/// ```
pub(crate) mod assembly_class_363_264_frame_388_identity {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 614;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const OCCURRENCE_GUID: usize = 37;
    /// Offset of `component_identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const COMPONENT_IDENTITY_GUID: usize = 113;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 603;
}

/// Byte offsets for the `assembly_class_363_264_frame_388_identity_short` record.
///
/// Spec §Assembly operands. Record length 612 B.
///
/// ```text
/// Offsets are relative to the class-388 primary indexed header; the paired class-264 header starts at offset 612.
/// ```
pub(crate) mod assembly_class_363_264_frame_388_identity_short {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 612;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 601;
}

/// Byte offsets for the `assembly_class_363_264_frame_388_identity_extended` record.
///
/// Spec §Assembly operands. Record length 690 B.
///
/// ```text
/// Offsets are relative to the class-388 primary indexed header; the paired class-264 header starts at offset 690.
/// ```
pub(crate) mod assembly_class_363_264_frame_388_identity_extended {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 690;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 679;
}

/// Byte offsets for the `assembly_class_363_264_frame_388_identity_reduced_490` record.
///
/// Spec §Assembly operands. Record length 490 B.
///
/// ```text
/// Offsets are relative to the class-388 primary indexed header; the paired class-264 header starts at offset 490.
/// ```
pub(crate) mod assembly_class_363_264_frame_388_identity_reduced_490 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 490;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 479;
}

/// Byte offsets for the `assembly_class_363_264_frame_388_identity_reduced_501` record.
///
/// Spec §Assembly operands. Record length 501 B.
///
/// ```text
/// Offsets are relative to the class-388 primary indexed header; the paired class-264 header starts at offset 501.
/// ```
pub(crate) mod assembly_class_363_264_frame_388_identity_reduced_501 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 501;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 490;
}

/// Byte offsets for the `assembly_class_307_264_joint_origin_scope` record.
///
/// Spec §Assembly operands. Record length 366 B.
///
/// ```text
/// Offsets are relative to the class-307 primary indexed header; the paired class-264 header starts at offset 366.
/// ```
pub(crate) mod assembly_class_307_264_joint_origin_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 366;
    /// Offset of `first_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_REFERENCE: usize = 21;
    /// Offset of `second_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_REFERENCE: usize = 33;
    /// Offset of `identity_guid` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_GUID: usize = 44;
    /// Offset of `identity_separator` (`bytes[3]`). Spec §Assembly operands.
    pub(crate) const IDENTITY_SEPARATOR: usize = 120;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 123;
    /// Stated value of `reference_count` (`u32`). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_000c;
    /// Offset of `reference_entries` (`bytes[132]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_ENTRIES: usize = 127;
    /// Offset of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER: usize = 259;
    /// Stated value of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `kind_code_unit_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const KIND_CODE_UNIT_COUNT: usize = 263;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const FEATURE_ORDINAL: usize = 289;
}

/// Byte offsets for the `assembly_class_363_264_frame_363_carrier` record.
///
/// Spec §Assembly operands. Record length 389 B.
///
/// ```text
/// Offsets are relative to the class-363 primary indexed header; the paired class-264 header starts at offset 389.
/// ```
pub(crate) mod assembly_class_363_264_frame_363_carrier {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 389;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 49;
    /// Offset of `leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const LEADING_REFERENCE: usize = 197;
    /// Offset of `terminal_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const TERMINAL_REFERENCE: usize = 213;
    /// Offset of `placement_owner_references` (`bytes[44]`). Spec §Assembly operands.
    pub(crate) const PLACEMENT_OWNER_REFERENCES: usize = 232;
    /// Offset of `repeated_leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REPEATED_LEADING_REFERENCE: usize = 280;
    /// Offset of `repeated_terminal_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REPEATED_TERMINAL_REFERENCE: usize = 291;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 378;
}

/// Byte offsets for the `assembly_variable_reference_operand_path_locator` record.
///
/// Spec §Assembly operands. Record length 180 B.
pub(crate) mod assembly_variable_reference_operand_path_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 180;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 23;
    /// Offset of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR: usize = 151;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 152;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 163;
    /// Offset of `constant_two` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_TWO: usize = 174;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 178;
}

/// Byte offsets for the `assembly_operand_path_locator_reference_run` record.
///
/// Spec §Assembly operands. Record length 26 B.
///
/// ```text
/// Offsets are relative to the count. The run starts at scope offset 47 in the 378- and 399-byte As-built forms, offset 69 in the 422-byte As-built form, offset 80 in the 444-byte As-built form, offset 362 in the 627-, 637-, 692-, and 748-byte forms and the variable-span class-283/264 and class-347/260 forms, offset 358 in the 633-, 732-, and 744-byte forms, offset 537 in the 945-byte form, offset 530 in the 806- and 861-byte forms, and offset 552 in the 850-byte form.
/// ```
pub(crate) mod assembly_operand_path_locator_reference_run {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 26;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 4;
}

/// Byte offsets for the `assembly_as_built_421_scope` record.
///
/// Spec §Assembly operands. Record length 421 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The reference table starts with its marked entry at offset 189; each entry is 11 bytes. All four admitted 421-byte As-built generations use this layout.
/// ```
pub(crate) mod assembly_as_built_421_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 421;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 185;
    /// Stated value of `reference_count` (`u32`). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_000b;
    /// Offset of `reference_entries` (`bytes[121]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_ENTRIES: usize = 189;
    /// Offset of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER: usize = 310;
    /// Stated value of `reference_trailer` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const REFERENCE_TRAILER_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `kind_length` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const KIND_LENGTH: usize = 314;
    /// Stated value of `kind_length` (`u32`). Spec §Assembly operands.
    pub(crate) const KIND_LENGTH_VALUE: u32 = 0x0000_0008;
    /// Offset of `kind` (`bytes[16]`). Spec §Assembly operands.
    pub(crate) const KIND: usize = 318;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const FEATURE_ORDINAL: usize = 334;
}

/// Byte offsets for the `assembly_as_built_421_frame_376` record.
///
/// Spec §Assembly operands. Record length 389 B.
///
/// ```text
/// Offsets are relative to the frame carrier's class-376 primary indexed header. The paired indexed header is class 272 at offset 389 and repeats the frame record index.
/// ```
pub(crate) mod assembly_as_built_421_frame_376 {
    /// Stated value of `matrix_prefix` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const MATRIX_PREFIX_VALUE: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
}

/// Byte offsets for the `assembly_as_built_421_frame_327` record.
///
/// Spec §Assembly operands. Record length 390 B.
///
/// ```text
/// Offsets are relative to the frame carrier's class-327 primary indexed header. The paired indexed header is class 262 at offset 390 and repeats the frame record index.
/// ```
pub(crate) mod assembly_as_built_421_frame_327 {
    /// Stated value of `matrix_prefix` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const MATRIX_PREFIX_VALUE: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
}

/// Byte offsets for the `assembly_as_built_421_frame_448` record.
///
/// Spec §Assembly operands. Record length 390 B.
///
/// ```text
/// Offsets are relative to the frame carrier's class-448 primary indexed header. The paired indexed header is class 263 at offset 390 and repeats the frame record index.
/// ```
pub(crate) mod assembly_as_built_421_frame_448 {
    /// Stated value of `matrix_prefix` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const MATRIX_PREFIX_VALUE: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
}

/// Byte offsets for the `assembly_as_built_421_frame_297` record.
///
/// Spec §Assembly operands. Record length 385 B.
///
/// ```text
/// Offsets are relative to the frame carrier's class-297 primary indexed header. The paired indexed header is class 258 at offset 385 and repeats the frame record index.
/// ```
pub(crate) mod assembly_as_built_421_frame_297 {
    /// Stated value of `matrix_prefix` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const MATRIX_PREFIX_VALUE: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
}

/// Byte offsets for the `assembly_operand_path_locator` record.
///
/// Spec §Assembly operands. Record length 190 B.
///
/// ```text
/// Offsets are relative to the locator's indexed header. The variable-length occurrence-path record starts immediately after this record.
/// ```
pub(crate) mod assembly_operand_path_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 190;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `nonzero_record_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const NONZERO_RECORD_REFERENCE: usize = 21;
    /// Offset of `zero_32` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_32: usize = 32;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 33;
    /// Offset of `zero_161` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_161: usize = 161;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 162;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 173;
    /// Offset of `constant_two` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_TWO: usize = 184;
    /// Offset of `zero_tail_2` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL_2: usize = 188;
}

/// Byte offsets for the `assembly_operand_path_wrapper` record.
///
/// Spec §Assembly operands. Record length 37 B.
///
/// ```text
/// Offsets are relative to the wrapper's indexed header. The next indexed record starts at the end of this fixed record.
/// ```
pub(crate) mod assembly_operand_path_wrapper {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 37;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `constant_one_byte` (`u8`). Spec §Assembly operands.
    pub(crate) const CONSTANT_ONE_BYTE: usize = 21;
    /// Offset of `constant_one_word` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_ONE_WORD: usize = 22;
    /// Offset of `path_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATH_REFERENCE: usize = 26;
}

/// Byte offsets for the `assembly_axial_construction_carrier` record.
///
/// Spec §Assembly operands. Record length 391 B.
///
/// ```text
/// Offsets are relative to the construction carrier's primary indexed header. The uninterpreted gaps retain bytes outside the settled transform and axis-reference fields.
/// ```
pub(crate) mod assembly_axial_construction_carrier {
    /// Offset of `operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const OPERAND_TRANSFORM: usize = 48;
    /// Offset of `first_axis_record_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_AXIS_RECORD_REFERENCE: usize = 192;
    /// Offset of `second_axis_record_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_AXIS_RECORD_REFERENCE: usize = 208;
    /// Offset of `paired_indexed_header` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PAIRED_INDEXED_HEADER: usize = 380;
}

/// Byte offsets for the `assembly_axial_selector_prefix` record.
///
/// Spec §Assembly operands. Record length 37 B.
///
/// ```text
/// Offsets are relative to the selector record's primary indexed header. The two variable LP-UTF16 selector GUIDs follow this prefix.
/// ```
pub(crate) mod assembly_axial_selector_prefix {
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `nested_record_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const NESTED_RECORD_REFERENCE: usize = 22;
}

/// Byte offsets for the `assembly_axial_role_prefix` record.
///
/// Spec §Assembly operands. Record length 29 B.
///
/// ```text
/// Offsets are relative to the role record's indexed header. The 36-code-unit UTF-16 role payload follows this fixed prefix.
/// ```
pub(crate) mod assembly_axial_role_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_ONE: usize = 21;
    /// Offset of `role_code_unit_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ROLE_CODE_UNIT_COUNT: usize = 25;
}

/// Byte offsets for the `grouped_recipe_reference_prefix` record.
///
/// Spec §3.1. Record length 18 B.
///
/// ```text
/// Offsets are relative to the recipe prefix. N variable-length counted operand groups and one final u32 zero follow this fixed header.
/// ```
pub(crate) mod grouped_recipe_reference_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 18;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 14;
}

/// Byte offsets for the `combine_standard_operation_prefix` record.
///
/// Spec §3.1. Record length 33 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The variable scope body follows this fixed prologue.
/// ```
pub(crate) mod combine_standard_operation_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 33;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 20;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Offset of `keep_tools` (`u8`). Spec §3.1.
    pub(crate) const KEEP_TOOLS: usize = 25;
    /// Offset of `zero_run_7` (`bytes[7]`). Spec §3.1.
    pub(crate) const ZERO_RUN_7: usize = 26;
}

/// Byte offsets for the `combine_compact_operation_prefix` record.
///
/// Spec §3.1. Record length 46 B.
///
/// ```text
/// Offsets are relative to the class-387 primary indexed scope header. The variable scope body follows this fixed prologue.
/// ```
pub(crate) mod combine_compact_operation_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 46;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `keep_tools` (`u8`). Spec §3.1.
    pub(crate) const KEEP_TOOLS: usize = 25;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 26;
    /// Offset of `reference_form` (`bytes[2]`). Spec §3.1.
    pub(crate) const REFERENCE_FORM: usize = 29;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 31;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 35;
    /// Offset of `reference_value` (`u64`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_VALUE: usize = 36;
    /// Offset of `reference_tail` (`bytes[2]`). Spec §3.1.
    pub(crate) const REFERENCE_TAIL: usize = 44;
}

/// Byte offsets for the `combine_extended_reference_operation_prefix` record.
///
/// Spec §3.1. Record length 46 B.
///
/// ```text
/// Offsets are relative to the class-329 primary indexed scope header. The variable scope body follows this fixed prologue.
/// ```
pub(crate) mod combine_extended_reference_operation_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 46;
    /// Offset of `zero_run_18` (`bytes[18]`). Spec §3.1.
    pub(crate) const ZERO_RUN_18: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 29;
    /// Offset of `keep_tools` (`u8`). Spec §3.1.
    pub(crate) const KEEP_TOOLS: usize = 30;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 31;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 35;
}

/// Byte offsets for the `combine_operand_list_operation_prefix` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header, without a property block or companion references, and with one operation entry whose ordinary local reference is present. An empty property block moves later fields four bytes on; each companion advances later fields by its complete reference width. The tool list count is the last fixed field; the lists after it have variable length.
/// ```
pub(crate) mod combine_operand_list_operation_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `companion_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPANION_COUNT: usize = 25;
    /// Offset of `keep_tools` (`u8`). Spec §3.1.
    pub(crate) const KEEP_TOOLS: usize = 29;
    /// Offset of `new_component` (`u8`). Spec §3.1.
    pub(crate) const NEW_COMPONENT: usize = 30;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_COUNT: usize = 31;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 35;
    /// Offset of `stamp` (`u64`, little-endian). Spec §3.1.
    pub(crate) const STAMP: usize = 46;
    /// Offset of `tool_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TOOL_COUNT: usize = 54;
}

/// Byte offsets for the `combine_body_selection_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the body-selection record header. The clauses start at offset 25.
/// ```
pub(crate) mod combine_body_selection_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `clause_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CLAUSE_COUNT: usize = 21;
}

/// Byte offsets for the `combine_body_node_prefix` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod combine_body_node_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 21;
}

/// Byte offsets for the `combine_external_selector_prefix` record.
///
/// Spec §3.1. Record length 40 B.
///
/// ```text
/// Offsets are relative to the tool body-selection header. The variable LP-UTF16 selector asset GUID starts at offset 40.
/// ```
pub(crate) mod combine_external_selector_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `nested_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_REFERENCE_MARKER: usize = 25;
}

/// Byte offsets for the `combine_external_selector_tail` record.
///
/// Spec §3.1. Record length 62 B.
///
/// ```text
/// Offsets are relative to the first byte after the cross-document reference. The same-index paired header starts at offset 62.
/// ```
pub(crate) mod combine_external_selector_tail {
    /// Offset of `constant_nine` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_NINE: usize = 0;
    /// Offset of `constant_two` (`u16`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_TWO: usize = 4;
    /// Offset of `selection_payload_stamp` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_PAYLOAD_STAMP: usize = 6;
    /// Offset of `evaluation_epoch` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const EVALUATION_EPOCH: usize = 14;
    /// Offset of `evaluation_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_SCALAR: usize = 18;
    /// Offset of `nested_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NESTED_TWO_REFERENCE: usize = 26;
}

/// Byte offsets for the `combine_legacy_external_body_reference` record.
///
/// Spec §3.1. Record length 60 B.
///
/// ```text
/// Offsets are relative to the first byte after the u32 one that follows the occurrence reference.
/// ```
pub(crate) mod combine_legacy_external_body_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 60;
    /// Stated value of `body_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_MARKER_VALUE: u8 = 1;
    /// Offset of `browser_node_entity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const BROWSER_NODE_ENTITY: usize = 1;
    /// Offset of `occurrence_marker` (`u8`). Spec §3.1.
    pub(crate) const OCCURRENCE_MARKER: usize = 9;
    /// Stated value of `occurrence_marker` (`u8`). Spec §3.1.
    pub(crate) const OCCURRENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `source_occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_OCCURRENCE_IDENTITY: usize = 10;
    /// Offset of `cross_document_flag` (`u8`). Spec §3.1.
    pub(crate) const CROSS_DOCUMENT_FLAG: usize = 18;
    /// Stated value of `cross_document_flag` (`u8`). Spec §3.1.
    pub(crate) const CROSS_DOCUMENT_FLAG_VALUE: u8 = 0;
    /// Offset of `type_guid` (`bytes[40]`). Spec §3.1.
    pub(crate) const TYPE_GUID: usize = 19;
    /// Offset of `closing_zero` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_ZERO: usize = 59;
    /// Stated value of `closing_zero` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_ZERO_VALUE: u8 = 0;
}

/// Byte offsets for the `combine_legacy_external_selector_tail` record.
///
/// Spec §3.1. Record length 41 B.
///
/// ```text
/// Offsets are relative to the first byte after the legacy cross-document body reference. The separator after the reference to `N+2` is two or three bytes long.
/// ```
pub(crate) mod combine_legacy_external_selector_tail {
    /// Stated value of `constant_nine` (`u32`). Spec §3.1.
    pub(crate) const CONSTANT_NINE_VALUE: u32 = 0x0000_0009;
    /// Offset of `constant_two` (`u16`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_TWO: usize = 4;
    /// Stated value of `constant_two` (`u16`). Spec §3.1.
    pub(crate) const CONSTANT_TWO_VALUE: u16 = 0x0002;
    /// Offset of `selection_payload_stamp` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_PAYLOAD_STAMP: usize = 6;
    /// Offset of `evaluation_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_EPOCH: usize = 14;
    /// Offset of `evaluation_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_SCALAR: usize = 18;
    /// Offset of `repeated_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_EPOCH: usize = 26;
    /// Offset of `nested_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NESTED_TWO_REFERENCE: usize = 30;
}

/// Byte offsets for the `indexed_companion_record_prefix` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// The stated field list tiles the stated 58-byte total exactly. The timestamp is a wall-clock value recorded at a parameter authoring event.
/// ```
pub(crate) mod indexed_companion_record_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 58;
    /// Offset of `zero_run_20` (`bytes[20]`). Spec §3.1.
    pub(crate) const ZERO_RUN_20: usize = 11;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 31;
    /// Offset of `owner_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD_INDEX: usize = 32;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 36;
    /// Offset of `timestamp_micros` (`u64`, little-endian). Spec §3.1.
    pub(crate) const TIMESTAMP_MICROS: usize = 42;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 50;
}

/// Byte offsets for the `named_solid_primitive_prologue` record.
///
/// Spec §3.1. Record length 26 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The ordered parameter-owner references and the paired header follow this fixed prologue.
/// ```
pub(crate) mod named_solid_primitive_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 20;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 25;
}

/// Byte offsets for the `prefixed_cylinder_header` record.
///
/// Spec §3.1. Record length 26 B.
pub(crate) mod prefixed_cylinder_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 26;
    /// Offset of `zero_prefix` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `prefix_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_WORD: usize = 20;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 25;
}

/// Byte offsets for the `typed_cylinder_prefix` record.
///
/// Spec §3.1. Record length 506 B.
pub(crate) mod typed_cylinder_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 506;
    /// Offset of `nested_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_MARKER: usize = 26;
    /// Offset of `typed_references` (`bytes[204]`). Spec §3.1.
    pub(crate) const TYPED_REFERENCES: usize = 27;
    /// Offset of `matrix_flag` (`u8`). Spec §3.1.
    pub(crate) const MATRIX_FLAG: usize = 231;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 232;
    /// Offset of `one_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_COUNT: usize = 360;
    /// Offset of `tail_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TAIL_REFERENCE: usize = 364;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 415;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 423;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 499;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 502;
}

/// Byte offsets for the `shifted_cylinder_primitive_352_frame` record.
///
/// Spec §3.1. Record length 352 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The generic scope reference table begins at offset 174; the paired header follows the complete scope frame.
/// ```
pub(crate) mod shifted_cylinder_primitive_352_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 352;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 26;
    /// Offset of `reference_gap` (`bytes[1]`). Spec §3.1.
    pub(crate) const REFERENCE_GAP: usize = 37;
    /// Offset of `second_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_REFERENCE: usize = 38;
    /// Offset of `third_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const THIRD_REFERENCE: usize = 49;
    /// Offset of `fourth_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FOURTH_REFERENCE: usize = 60;
    /// Offset of `compact_tail_marker` (`u8`). Spec §3.1.
    pub(crate) const COMPACT_TAIL_MARKER: usize = 71;
    /// Offset of `compact_tail_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPACT_TAIL_COUNT: usize = 72;
    /// Offset of `compact_tail_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const COMPACT_TAIL_REFERENCE: usize = 76;
    /// Offset of `compact_tail_zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const COMPACT_TAIL_ZERO_RUN_8: usize = 87;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 95;
    /// Offset of `zero_run_3_after_guid` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_GUID: usize = 171;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 174;
    /// Offset of `kind` (`bytes[34]`). Spec §3.1.
    pub(crate) const KIND: usize = 241;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 275;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 306;
}

/// Byte offsets for the `shifted_cylinder_primitive_502_frame` record.
///
/// Spec §3.1. Record length 502 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The generic scope reference table begins at offset 302; the paired header follows the complete scope frame.
/// ```
pub(crate) mod shifted_cylinder_primitive_502_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 502;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 26;
    /// Offset of `reference_gap` (`bytes[1]`). Spec §3.1.
    pub(crate) const REFERENCE_GAP: usize = 37;
    /// Offset of `second_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_REFERENCE: usize = 38;
    /// Offset of `third_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const THIRD_REFERENCE: usize = 49;
    /// Offset of `fourth_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FOURTH_REFERENCE: usize = 60;
    /// Offset of `zero_before_matrix` (`bytes[1]`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_MATRIX: usize = 71;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 72;
    /// Offset of `zero_run_8_after_matrix` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8_AFTER_MATRIX: usize = 200;
    /// Offset of `construction_reference` (`bytes[15]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 208;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 223;
    /// Offset of `zero_run_3_after_guid` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_GUID: usize = 299;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 302;
    /// Offset of `kind` (`bytes[34]`). Spec §3.1.
    pub(crate) const KIND: usize = 391;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 425;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 456;
}

/// Byte offsets for the `typed_reference_box_primitive_1295_frame` record.
///
/// Spec §3.1. Record length 1295 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The generic scope reference table begins at offset 655; the paired header follows the complete scope frame.
/// ```
pub(crate) mod typed_reference_box_primitive_1295_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 1295;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `nested_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_MARKER: usize = 26;
    /// Offset of `typed_references` (`bytes[357]`). Spec §3.1.
    pub(crate) const TYPED_REFERENCES: usize = 27;
    /// Offset of `zero_before_matrix` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_MATRIX: usize = 384;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 385;
    /// Offset of `one_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_COUNT: usize = 513;
    /// Offset of `tail_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TAIL_REFERENCE: usize = 517;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 568;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 576;
    /// Offset of `zero_run_3_after_guid` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_GUID: usize = 652;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 655;
    /// Offset of `references` (`bytes[408]`). Spec §3.1.
    pub(crate) const REFERENCES: usize = 659;
    /// Offset of `kind` (`bytes[24]`). Spec §3.1.
    pub(crate) const KIND: usize = 1075;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 1099;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 1169;
}

/// Byte offsets for the `compact_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The Loft scope body starts at offset 30.
/// ```
pub(crate) mod compact_loft_operation_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 21;
    /// Offset of `merge_tangent_edges` (`u8`). Spec §3.1.
    pub(crate) const MERGE_TANGENT_EDGES: usize = 24;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 29;
    /// Offset of `all_ones` (`bytes[4]`). Spec §3.1.
    pub(crate) const ALL_ONES: usize = 30;
}

/// Byte offsets for the `three_flag_compact_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 33 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The Loft scope body starts at offset 29.
/// ```
pub(crate) mod three_flag_compact_loft_operation_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 24;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 28;
    /// Offset of `all_ones` (`bytes[4]`). Spec §3.1.
    pub(crate) const ALL_ONES: usize = 29;
}

/// Byte offsets for the `standard_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 34 B.
pub(crate) mod standard_loft_operation_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 20;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 21;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 25;
    /// Offset of `merge_tangent_edges` (`u8`). Spec §3.1.
    pub(crate) const MERGE_TANGENT_EDGES: usize = 28;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 29;
    /// Offset of `marked_reference` (`u8`). Spec §3.1.
    pub(crate) const MARKED_REFERENCE: usize = 33;
}

/// Byte offsets for the `loft_rail_list_trailer` record.
///
/// Spec §3.1. Record length 6 B.
///
/// ```text
/// Offsets are relative to the first byte after the rail list of the Loft scope body, in the standard and compact forms.
/// ```
pub(crate) mod loft_rail_list_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 6;
    /// Offset of `closed_flag` (`u8`). Spec §3.1.
    pub(crate) const CLOSED_FLAG: usize = 0;
    /// Offset of `solid_flag` (`u8`). Spec §3.1.
    pub(crate) const SOLID_FLAG: usize = 1;
}

/// Byte offsets for the `loft_scope_body_head` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// Offsets are relative to the first byte of an end condition of the Loft scope body. A reference follows the head at offset 12.
/// ```
pub(crate) mod loft_scope_body_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `third_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const THIRD_WORD: usize = 8;
}

/// Byte offsets for the `three_flag_standard_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 33 B.
pub(crate) mod three_flag_standard_loft_operation_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 20;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 21;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 25;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 28;
    /// Offset of `null_reference` (`u8`). Spec §3.1.
    pub(crate) const NULL_REFERENCE: usize = 32;
}

/// Byte offsets for the `compact_sweep_prologue` record.
///
/// Spec §3.1. Record length 26 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The scope body follows the prologue.
/// ```
pub(crate) mod compact_sweep_prologue {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 25;
}

/// Byte offsets for the `standard_sweep_prologue` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The scope body follows the operation.
/// ```
pub(crate) mod standard_sweep_prologue {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 20;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
}

/// Byte offsets for the `six_lane_sweep_controls` record.
///
/// Spec §3.1. Record length 136 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of the Sweep scope.
/// ```
pub(crate) mod six_lane_sweep_controls {
    /// Offset of `lead_flag` (`u8`). Spec §3.1.
    pub(crate) const LEAD_FLAG: usize = 4;
    /// Offset of `lead_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LEAD_WORD: usize = 5;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 9;
    /// Offset of `solid_flag` (`u8`). Spec §3.1.
    pub(crate) const SOLID_FLAG: usize = 11;
    /// Offset of `rail_scaling_first` (`u8`). Spec §3.1.
    pub(crate) const RAIL_SCALING_FIRST: usize = 12;
    /// Offset of `rail_scaling_second` (`u8`). Spec §3.1.
    pub(crate) const RAIL_SCALING_SECOND: usize = 13;
    /// Offset of `rail_reference` (`u8`). Spec §3.1.
    pub(crate) const RAIL_REFERENCE: usize = 94;
    /// Offset of `orientation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION: usize = 128;
    /// Offset of `orientation_follow` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW: usize = 132;
    /// Stated value of `orientation_follow` (`u32`). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `short_six_lane_sweep_controls` record.
///
/// Spec §3.1. Record length 132 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of the Sweep scope.
/// ```
pub(crate) mod short_six_lane_sweep_controls {
    /// Offset of `lead_flag` (`u8`). Spec §3.1.
    pub(crate) const LEAD_FLAG: usize = 4;
    /// Offset of `guide_flag` (`u8`). Spec §3.1.
    pub(crate) const GUIDE_FLAG: usize = 5;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 6;
    /// Offset of `solid_flag` (`u8`). Spec §3.1.
    pub(crate) const SOLID_FLAG: usize = 7;
    /// Offset of `rail_scaling_first` (`u8`). Spec §3.1.
    pub(crate) const RAIL_SCALING_FIRST: usize = 8;
    /// Offset of `rail_scaling_second` (`u8`). Spec §3.1.
    pub(crate) const RAIL_SCALING_SECOND: usize = 9;
    /// Offset of `guide_face_reference` (`u8`). Spec §3.1.
    pub(crate) const GUIDE_FACE_REFERENCE: usize = 78;
    /// Offset of `rail_reference` (`u8`). Spec §3.1.
    pub(crate) const RAIL_REFERENCE: usize = 90;
    /// Offset of `orientation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION: usize = 124;
    /// Offset of `orientation_follow` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW: usize = 128;
    /// Stated value of `orientation_follow` (`u32`). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `two_lane_sweep_controls` record.
///
/// Spec §3.1. Record length 96 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of the Sweep scope.
/// ```
pub(crate) mod two_lane_sweep_controls {
    /// Offset of `orientation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION: usize = 88;
    /// Offset of `orientation_follow` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW: usize = 92;
    /// Stated value of `orientation_follow` (`u32`). Spec §3.1.
    pub(crate) const ORIENTATION_FOLLOW_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `legacy_loft_body_carrier` record.
///
/// Spec §3.1. Record length 87 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The same-index paired header begins at offset 87.
/// ```
pub(crate) mod legacy_loft_body_carrier {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 87;
    /// Offset of `indexed_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const INDEXED_HEADER: usize = 0;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 21;
    /// Offset of `owner_scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_SCOPE_RECORD_INDEX: usize = 22;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 26;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 32;
    /// Offset of `member_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const MEMBER_REFERENCE: usize = 36;
    /// Offset of `opaque_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_INDEX: usize = 47;
    /// Offset of `opaque_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_SCALAR: usize = 51;
    /// Offset of `repeated_opaque_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_OPAQUE_INDEX: usize = 59;
    /// Offset of `next_next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NEXT_NEXT_REFERENCE: usize = 63;
    /// Offset of `flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 74;
    /// Offset of `next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NEXT_REFERENCE: usize = 76;
}

/// Byte offsets for the `legacy_loft_body_carrier_owner_tail` record.
///
/// Spec §3.1. Record length 99 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The same-index paired header begins at offset 99.
/// ```
pub(crate) mod legacy_loft_body_carrier_owner_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 99;
    /// Offset of `common_prefix` (`bytes[87]`). Spec §3.1.
    pub(crate) const COMMON_PREFIX: usize = 0;
    /// Offset of `tail_zero` (`u8`). Spec §3.1.
    pub(crate) const TAIL_ZERO: usize = 87;
    /// Offset of `trailing_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_SCOPE_REFERENCE: usize = 88;
}

/// Byte offsets for the `legacy_loft_body_carrier_three_flag` record.
///
/// Spec §3.1. Record length 100 B.
pub(crate) mod legacy_loft_body_carrier_three_flag {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 100;
    /// Offset of `common_prefix` (`bytes[74]`). Spec §3.1.
    pub(crate) const COMMON_PREFIX: usize = 0;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 74;
    /// Offset of `next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NEXT_REFERENCE: usize = 77;
    /// Offset of `tail_zero` (`u8`). Spec §3.1.
    pub(crate) const TAIL_ZERO: usize = 88;
    /// Offset of `trailing_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_SCOPE_REFERENCE: usize = 89;
}

/// Byte offsets for the `fixed_pipe_operation_prefix` record.
///
/// Spec §3.1. Record length 28 B.
pub(crate) mod fixed_pipe_operation_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `is_hollow` (`u8`). Spec §3.1.
    pub(crate) const IS_HOLLOW: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `opaque_post_operation` (`bytes[2]`). Spec §3.1.
    pub(crate) const OPAQUE_POST_OPERATION: usize = 26;
}

/// Byte offsets for the `pipe_section_frame` record.
///
/// Spec §3.1. Record length 71 B.
///
/// ```text
/// Offsets are relative to the byte after the two opaque bytes of the compact or legacy Pipe prefix of a Pipe without a point-selection pair.
/// ```
pub(crate) mod pipe_section_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 71;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 55;
    /// Stated value of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `path_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PATH_GROUP_REFERENCE: usize = 56;
    /// Offset of `shape` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SHAPE: usize = 67;
}

/// Byte offsets for the `legacy_pipe_operation_prefix` record.
///
/// Spec §3.1. Record length 32 B.
pub(crate) mod legacy_pipe_operation_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const PREFIX_MARKER: usize = 20;
    /// Stated value of `prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const PREFIX_MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 21;
    /// Offset of `is_hollow` (`u8`). Spec §3.1.
    pub(crate) const IS_HOLLOW: usize = 25;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `opaque_post_operation` (`bytes[2]`). Spec §3.1.
    pub(crate) const OPAQUE_POST_OPERATION: usize = 30;
}

/// Byte offsets for the `legacy_extrude_sketch_profile_tail` record.
///
/// Spec §3.1. Record length 93 B.
pub(crate) mod legacy_extrude_sketch_profile_tail {
    /// Offset of `status_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const STATUS_RECORD_REFERENCE: usize = 57;
}

/// Byte offsets for the `sketch_profile_region_selection_prefix` record.
///
/// Spec §3.1. Record length 40 B.
///
/// ```text
/// Offsets are relative to the N+3 selection header. The first selected region's loop count is at offset 36, and its ordered variable-length loop run starts at offset 40.
/// ```
pub(crate) mod sketch_profile_region_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `profile_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const PROFILE_REFERENCE_MARKER: usize = 21;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 26;
    /// Offset of `region_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REGION_COUNT: usize = 32;
    /// Offset of `loop_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LOOP_COUNT: usize = 36;
}

/// Byte offsets for the `sketch_profile_text_selection` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// Offsets are relative to the N+3 selection header. The next indexed header starts at offset 29.
/// ```
pub(crate) mod sketch_profile_text_selection {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `text_record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const TEXT_RECORD_INDEX: usize = 21;
}

/// Byte offsets for the `sketch_profile_region_member` record.
///
/// Spec §3.1. Record length 40 B.
///
/// ```text
/// The member repeats within each selected region. Region and member counts and the later-region marker are outside this fixed member frame.
/// ```
pub(crate) mod sketch_profile_region_member {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `curve_primary_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_PRIMARY_ID: usize = 4;
    /// Offset of `zero_word_after_primary` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD_AFTER_PRIMARY: usize = 8;
    /// Offset of `curve_secondary_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_SECONDARY_ID: usize = 12;
    /// Offset of `zero_word_after_secondary` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD_AFTER_SECONDARY: usize = 16;
}

/// Byte offsets for the `sketch_profile_short_region_member` record.
///
/// Spec §3.1. Record length 32 B.
///
/// ```text
/// The fields have the offsets of the 40-byte member. The kind is `0`.
/// ```
pub(crate) mod sketch_profile_short_region_member {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 32;
}

/// Byte offsets for the `base_feature_class_377_prefix` record.
///
/// Spec §3.1. Record length 363 B.
///
/// ```text
/// Offsets are relative to the primary indexed header for either admitted class pair; the generic scope suffix and paired header remain part of the fixed frame.
/// ```
pub(crate) mod base_feature_class_377_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 363;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `body_reference_count_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT_MARKER: usize = 19;
    /// Stated value of `body_reference_count_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT_MARKER_VALUE: u8 = 1;
    /// Offset of `body_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT: usize = 20;
    /// Stated value of `body_reference_count` (`u32`). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `parameter_body_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_BODY_REFERENCE_MARKER: usize = 24;
    /// Offset of `parameter_body_record` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_BODY_RECORD: usize = 25;
    /// Offset of `parameter_body_reference_field` (`bytes[10]`). Spec §3.1.
    pub(crate) const PARAMETER_BODY_REFERENCE_FIELD: usize = 29;
    /// Offset of `body_entity_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_ENTITY_REFERENCE_MARKER: usize = 39;
    /// Offset of `body_entity_suffix` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_ENTITY_SUFFIX: usize = 40;
    /// Offset of `body_entity_reference_field` (`bytes[10]`). Spec §3.1.
    pub(crate) const BODY_ENTITY_REFERENCE_FIELD: usize = 44;
    /// Offset of `tag_body_based_on_faces_marker` (`u8`). Spec §3.1.
    pub(crate) const TAG_BODY_BASED_ON_FACES_MARKER: usize = 54;
    /// Stated value of `tag_body_based_on_faces_marker` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_MARKER_VALUE: u8 = 1;
    /// Offset of `tag_body_based_on_faces_count` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_COUNT: usize = 55;
    /// Stated value of `tag_body_based_on_faces_count` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `tag_body_based_on_faces_key_length` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_KEY_LENGTH: usize = 59;
    /// Stated value of `tag_body_based_on_faces_key_length` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_KEY_LENGTH_VALUE: u32 = 0x0000_0013;
    /// Offset of `tag_body_based_on_faces_key` (`bytes[19]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_KEY: usize = 63;
    /// Offset of `tag_body_based_on_faces_type_length` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_TYPE_LENGTH: usize = 82;
    /// Stated value of `tag_body_based_on_faces_type_length` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_TYPE_LENGTH_VALUE: u32 = 0x0000_0015;
    /// Offset of `tag_body_based_on_faces_type` (`bytes[21]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_TYPE: usize = 86;
    /// Offset of `tag_body_based_on_faces_value` (`u16`, little-endian). Spec §3.1.
    pub(crate) const TAG_BODY_BASED_ON_FACES_VALUE: usize = 107;
    /// Stated value of `tag_body_based_on_faces_value` (`u16`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const TAG_BODY_BASED_ON_FACES_VALUE_VALUE: u16 = 0x0001;
    /// Offset of `parameter_reference_group_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_GROUP_MARKER: usize = 109;
    /// Stated value of `parameter_reference_group_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_GROUP_MARKER_VALUE: u8 = 1;
    /// Offset of `parameter_reference_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_GROUP_COUNT: usize = 110;
    /// Stated value of `parameter_reference_group_count` (`u32`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `parameter_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_MARKER: usize = 114;
    /// Stated value of `parameter_reference_marker` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PARAMETER_REFERENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `parameter_reference_record` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PARAMETER_REFERENCE_RECORD: usize = 115;
    /// Offset of `parameter_reference_field` (`bytes[7]`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE_FIELD: usize = 119;
    /// Offset of `scope_reference_member_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MEMBER_MARKER: usize = 126;
    /// Stated value of `scope_reference_member_marker` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SCOPE_REFERENCE_MEMBER_MARKER_VALUE: u8 = 1;
    /// Offset of `scope_reference_member_record` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SCOPE_REFERENCE_MEMBER_RECORD: usize = 127;
    /// Offset of `scope_reference_member_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MEMBER_FIELD: usize = 131;
    /// Offset of `auxiliary_group_marker` (`u8`). Spec §3.1.
    pub(crate) const AUXILIARY_GROUP_MARKER: usize = 137;
    /// Stated value of `auxiliary_group_marker` (`u8`). Spec §3.1.
    pub(crate) const AUXILIARY_GROUP_MARKER_VALUE: u8 = 1;
    /// Offset of `auxiliary_group_zero_run` (`bytes[3]`). Spec §3.1.
    pub(crate) const AUXILIARY_GROUP_ZERO_RUN: usize = 138;
    /// Offset of `auxiliary_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const AUXILIARY_REFERENCE_MARKER: usize = 141;
    /// Stated value of `auxiliary_reference_marker` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const AUXILIARY_REFERENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `auxiliary_record` (`u32`, little-endian). Spec §3.1.
    pub(crate) const AUXILIARY_RECORD: usize = 142;
    /// Offset of `auxiliary_reference_field` (`bytes[14]`). Spec §3.1.
    pub(crate) const AUXILIARY_REFERENCE_FIELD: usize = 146;
    /// Offset of `envelope_guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENVELOPE_GUID_CODE_UNIT_COUNT: usize = 160;
    /// Stated value of `envelope_guid_code_unit_count` (`u32`). Spec §3.1.
    pub(crate) const ENVELOPE_GUID_CODE_UNIT_COUNT_VALUE: u32 = 0x0000_0024;
    /// Offset of `envelope_guid` (`bytes[72]`). Spec §3.1.
    pub(crate) const ENVELOPE_GUID: usize = 164;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 236;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 239;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `generic_scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const GENERIC_SCOPE_REFERENCE_MARKER: usize = 243;
    /// Stated value of `generic_scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const GENERIC_SCOPE_REFERENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `generic_scope_reference_record` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GENERIC_SCOPE_REFERENCE_RECORD: usize = 244;
    /// Offset of `generic_scope_reference_field` (`bytes[6]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GENERIC_SCOPE_REFERENCE_FIELD: usize = 248;
    /// Offset of `history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE_ID: usize = 254;
    /// Offset of `kind_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const KIND_LENGTH: usize = 258;
    /// Stated value of `kind_length` (`u32`). Spec §3.1.
    pub(crate) const KIND_LENGTH_VALUE: u32 = 0x0000_000c;
    /// Offset of `kind` (`bytes[24]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const KIND: usize = 262;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 286;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 317;
}

/// Byte offsets for the `base_feature_class_452_262_compact` record.
///
/// Spec §3.1. Record length 348 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. This exact form has one output body and 64-bit references in its legacy lanes.
/// ```
pub(crate) mod base_feature_class_452_262_compact;

/// Byte offsets for the `base_feature_class_452_262_expanded` record.
///
/// Spec §3.1. Record length 395 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. This exact form has two output bodies and counted 32-bit PM and DM reference runs.
/// ```
pub(crate) mod base_feature_class_452_262_expanded;

/// Byte offsets for the `base_feature_result_body_prefix` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The two parallel 15-byte body-entry runs begin at offset 24. Layout record `base_feature_suffix_result_body` gives the suffix result-body form.
/// ```
pub(crate) mod base_feature_result_body_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `body_count_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_COUNT_MARKER: usize = 19;
    /// Offset of `combined_body_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMBINED_BODY_REFERENCE_COUNT: usize = 20;
}

/// Byte offsets for the `base_feature_legacy_zero_body` record.
///
/// Spec §3.1. Record length 55 B.
///
/// ```text
/// Offsets are relative to the class-409 primary indexed header. The shared metadata record is the only retained body-snapshot reference.
/// ```
pub(crate) mod base_feature_legacy_zero_body {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 20;
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 21;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 32;
    /// Offset of `shared_metadata_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SHARED_METADATA_RECORD: usize = 33;
    /// Offset of `shared_metadata_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SHARED_METADATA_FIELD: usize = 41;
    /// Offset of `zero_padding_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_PADDING_8: usize = 47;
}

/// Byte offsets for the `base_feature_legacy_444_zero_body` record.
///
/// Spec §3.1. Record length 157 B.
///
/// ```text
/// Offsets are relative to the class-444 primary indexed header. The fixed prefix ends at the 12-code-unit kind length; the generic scope tail and paired header follow it.
/// ```
pub(crate) mod base_feature_legacy_444_zero_body {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 20;
    /// Stated value of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 21;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 32;
    /// Stated value of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER_VALUE: u8 = 1;
    /// Offset of `shared_metadata_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SHARED_METADATA_RECORD: usize = 33;
    /// Offset of `shared_metadata_zero_tail` (`bytes[14]`). Spec §3.1.
    pub(crate) const SHARED_METADATA_ZERO_TAIL: usize = 41;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 55;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 131;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 134;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MARKER: usize = 138;
    /// Stated value of `scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `scope_reference_record` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_RECORD: usize = 139;
    /// Offset of `scope_reference_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_FIELD: usize = 143;
    /// Offset of `history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE_ID: usize = 149;
    /// Offset of `kind_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const KIND_LENGTH: usize = 153;
    /// Stated value of `kind_length` (`u32`). Spec §3.1.
    pub(crate) const KIND_LENGTH_VALUE: u32 = 0x0000_000c;
}

/// Byte offsets for the `timeline_body_owner_prefix` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod timeline_body_owner_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 21;
}

/// Byte offsets for the `timeline_body_owner_marked_prefix` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod timeline_body_owner_marked_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_u32` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_U32: usize = 21;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 25;
}

/// Byte offsets for the `timeline_group_prefix` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod timeline_group_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 21;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 25;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 26;
}

/// Byte offsets for the `timeline_group_marked_prefix` record.
///
/// Spec §3.1. Record length 34 B.
pub(crate) mod timeline_group_marked_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_u32` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_U32: usize = 21;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 25;
}

/// Byte offsets for the `timeline_owned_base_feature_typed_body_entry` record.
///
/// Spec §3.1. Record length 55 B.
pub(crate) mod timeline_owned_base_feature_typed_body_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 55;
    /// Offset of `reference_value` (`u64`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_VALUE: usize = 1;
    /// Offset of `reference_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const REFERENCE_FIELD: usize = 49;
}

/// Byte offsets for the `timeline_owned_paste_source_pairs` record.
///
/// Spec §3.1. Record length 9 B.
///
/// ```text
/// Offsets are relative to the byte after the two parallel 15-byte body runs. The GUID pairs start at the end of this prefix.
/// ```
pub(crate) mod timeline_owned_paste_source_pairs {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 9;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 1;
    /// Offset of `pair_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PAIR_COUNT: usize = 5;
}

/// Byte offsets for the `timeline_paste_name_prefix` record.
///
/// Spec §3.1. Record length 7 B.
///
/// ```text
/// Offsets are relative to the byte after the null removal key of a paste object that keeps its sources. The same-segment references start at the end of this prefix.
/// ```
pub(crate) mod timeline_paste_name_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 7;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 0;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 3;
}

/// Byte offsets for the `base_feature_wide_zero_body` record.
///
/// Spec §3.1. Record length 63 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The first GUID follows the code-unit count.
/// ```
pub(crate) mod base_feature_wide_zero_body {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 20;
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 21;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 36;
    /// Offset of `shared_metadata_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SHARED_METADATA_RECORD: usize = 37;
    /// Offset of `shared_metadata_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SHARED_METADATA_FIELD: usize = 45;
    /// Offset of `zero_padding_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_PADDING_8: usize = 51;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 59;
}

/// Byte offsets for the `base_feature_wide_shifted_zero_body` record.
///
/// Spec §3.1. Record length 165 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The first GUID follows the code-unit count; the scope reference count, member, history state, and kind follow the GUID at fixed offsets.
/// ```
pub(crate) mod base_feature_wide_shifted_zero_body {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 20;
    /// Offset of `zero_run_15` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_RUN_15: usize = 21;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 36;
    /// Offset of `shared_metadata_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SHARED_METADATA_RECORD: usize = 37;
    /// Offset of `shared_metadata_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SHARED_METADATA_FIELD: usize = 45;
    /// Offset of `zero_padding_12` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_PADDING_12: usize = 51;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 63;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 139;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 142;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MARKER: usize = 146;
    /// Stated value of `scope_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_MARKER_VALUE: u8 = 1;
    /// Offset of `scope_reference_record` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_RECORD: usize = 147;
    /// Offset of `scope_reference_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE_FIELD: usize = 151;
    /// Offset of `history_state` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE: usize = 157;
    /// Offset of `kind_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const KIND_LENGTH: usize = 161;
}

/// Byte offsets for the `base_feature_property_zero_body` record.
///
/// Spec §3.1. Record length 86 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The fields after the shared-metadata marker are those of base_feature_wide_shifted_zero_body, each 49 bytes later.
/// ```
pub(crate) mod base_feature_property_zero_body {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_block` (`bytes[54]`). Spec §3.1.
    pub(crate) const PROPERTY_BLOCK: usize = 20;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 74;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 78;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 79;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 85;
}

/// Byte offsets for the `base_feature_result_body_entry` record.
///
/// Spec §3.1. Record length 15 B.
///
/// ```text
/// This layout repeats for each body entity suffix and each passive body-reference record, with entry bases at `24 + 15i` and `24 + 15N + 15i`.
/// ```
pub(crate) mod base_feature_result_body_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 15;
    /// Offset of `reference_value` (`u64`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_VALUE: usize = 1;
    /// Offset of `reference_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const REFERENCE_FIELD: usize = 9;
}

/// Byte offsets for the `base_feature_null_reference_count` record.
///
/// Spec §3.1. Record length 15 B.
///
/// ```text
/// Offsets are relative to the byte after the two parallel 15-byte body-entry runs of the ordinary form, or after the body-entry run of the suffix result-body form.
/// ```
pub(crate) mod base_feature_null_reference_count {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 15;
    /// Offset of `null_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const NULL_REFERENCE_MARKER: usize = 0;
    /// Offset of `null_reference` (`bytes[8]`). Spec §3.1.
    pub(crate) const NULL_REFERENCE: usize = 1;
    /// Offset of `null_reference_flag` (`u8`). Spec §3.1.
    pub(crate) const NULL_REFERENCE_FLAG: usize = 9;
    /// Offset of `null_reference_terminal` (`u8`). Spec §3.1.
    pub(crate) const NULL_REFERENCE_TERMINAL: usize = 10;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 11;
}

/// Byte offsets for the `base_feature_suffix_result_body` record.
///
/// Spec §3.1. Record length 104 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The LP-UTF16 scope kind payload begins at offset 206.
/// ```
pub(crate) mod base_feature_suffix_result_body {
    /// Record length in bytes. Spec §3.1.
    #[cfg(test)]
    pub(crate) const LEN: usize = 104;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `body_count_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_COUNT_MARKER: usize = 19;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 20;
    /// Offset of `body_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_MARKER: usize = 24;
    /// Offset of `body_entity_suffix` (`u64`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const BODY_ENTITY_SUFFIX: usize = 25;
    /// Offset of `null_reference_flag` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const NULL_REFERENCE_FLAG: usize = 48;
    /// Offset of `repeated_body_entity_suffix` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REPEATED_BODY_ENTITY_SUFFIX: usize = 55;
    /// Offset of `metadata_record` (`u64`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const METADATA_RECORD: usize = 67;
    /// Offset of `result_record` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_RECORD: usize = 86;
    /// Offset of `zero_tail` (`bytes[8]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const ZERO_TAIL: usize = 96;
}

/// Byte offsets for the `base_feature_compact_result_body_count` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// Offsets are relative to the byte after the two parallel 15-byte body-entry runs. The class-420 and class-452 compact forms use repeat marker 1; the class-444 form uses repeat marker 0.
/// ```
pub(crate) mod base_feature_compact_result_body_count {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `count_marker` (`u8`). Spec §3.1.
    pub(crate) const COUNT_MARKER: usize = 0;
    /// Offset of `zero_run_5` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_5: usize = 1;
    /// Offset of `repeat_marker` (`u8`). Spec §3.1.
    pub(crate) const REPEAT_MARKER: usize = 6;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 7;
}

/// Byte offsets for the `base_feature_compact_repeated_body_entry` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// This layout repeats for `N` entries immediately after the compact result-body count field.
/// ```
pub(crate) mod base_feature_compact_repeated_body_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `body_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_MARKER: usize = 0;
    /// Offset of `body_entity_suffix` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_ENTITY_SUFFIX: usize = 1;
    /// Offset of `body_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const BODY_FIELD: usize = 5;
}

/// Byte offsets for the `base_feature_body_snapshot_prefix` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The repeated body-entry run begins at offset 24 and has 15 bytes per body.
/// ```
pub(crate) mod base_feature_body_snapshot_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `body_count_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_COUNT_MARKER: usize = 19;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 20;
}

/// Byte offsets for the `base_feature_body_snapshot_body_entry` record.
///
/// Spec §3.1. Record length 15 B.
///
/// ```text
/// This layout repeats once for each body, with the entry base at primary-scope offset `24 + 15i`.
/// ```
pub(crate) mod base_feature_body_snapshot_body_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 15;
    /// Offset of `body_entity_suffix` (`u64`, little-endian). Spec §3.1.
    pub(crate) const BODY_ENTITY_SUFFIX: usize = 1;
    /// Offset of `body_entity_field` (`bytes[6]`). Spec §3.1.
    pub(crate) const BODY_ENTITY_FIELD: usize = 9;
}

/// Byte offsets for the `base_feature_body_snapshot_compact_preamble` record.
///
/// Spec §3.1. Record length 8 B.
///
/// ```text
/// The compact body-snapshot preamble occupies the eight bytes immediately after the repeated body-entry run.
/// ```
pub(crate) mod base_feature_body_snapshot_compact_preamble {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `base_feature_body_snapshot_expanded_preamble` record.
///
/// Spec §3.1. Record length 9 B.
///
/// ```text
/// The expanded body-snapshot preamble occupies the nine bytes immediately after the repeated body-entry run. Its final zero byte is also the first byte of the linkage tail.
/// ```
pub(crate) mod base_feature_body_snapshot_expanded_preamble {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 9;
}

/// Byte offsets for the `base_feature_body_snapshot_linkage_tail` record.
///
/// Spec §3.1. Record length 57 B.
///
/// ```text
/// Offsets are relative to the linkage-tail anchor `A = 184 + 15N`. The third GUID starts at offset 57; in the expanded preamble, the second GUID ends at `A + 1` and shares its final zero byte with the tail at `A`.
/// ```
pub(crate) mod base_feature_body_snapshot_linkage_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 57;
    /// Offset of `first_body_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_BODY_MARKER: usize = 7;
    /// Offset of `first_body_entity_suffix` (`u64`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BODY_ENTITY_SUFFIX: usize = 8;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 16;
    /// Offset of `linkage_marker` (`u8`). Spec §3.1.
    pub(crate) const LINKAGE_MARKER: usize = 19;
    /// Offset of `linkage_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const LINKAGE_RECORD: usize = 20;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN_6: usize = 28;
    /// Offset of `relation_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_COUNT: usize = 34;
    /// Offset of `auxiliary_marker` (`u8`). Spec §3.1.
    pub(crate) const AUXILIARY_MARKER: usize = 38;
    /// Offset of `auxiliary_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const AUXILIARY_RECORD: usize = 39;
    /// Offset of `trailing_zero_run_6` (`bytes[6]`). Spec §3.1.
    pub(crate) const TRAILING_ZERO_RUN_6: usize = 47;
    /// Offset of `trailing_zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const TRAILING_ZERO_RUN_4: usize = 53;
}

/// Byte offsets for the `base_feature_body_snapshot_guid` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Each GUID occupies a u32 code-unit count followed by 72 UTF-16LE payload bytes. The layout repeats for the two initial GUIDs and the third GUID after the linkage tail.
/// ```
pub(crate) mod base_feature_body_snapshot_guid {
    /// Offset of `guid_utf16` (`bytes[72]`). Spec §3.1.
    pub(crate) const GUID_UTF16: usize = 4;
}

/// Byte offsets for the `base_feature_body_snapshot_scope_prefix` record.
///
/// Spec §3.1. Record length 26 B.
///
/// ```text
/// Offsets are relative to `T = A + 133`, after the third GUID. The LP-UTF16 kind payload follows this prefix at offset 26.
/// ```
pub(crate) mod base_feature_body_snapshot_scope_prefix {
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 3;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 7;
    /// Offset of `history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE_ID: usize = 18;
    /// Offset of `kind_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const KIND_CODE_UNIT_COUNT: usize = 22;
}

/// Byte offsets for the `form_class_325_cage_table` record.
///
/// Spec §1.1.1. Record length 1850 B.
///
/// ```text
/// Offsets are relative to the class-325 Form primary indexed header. The 32-entry run starts at offset 41; each entry is 30 bytes. The class-325 frame length is 890 plus 30 times its cage count.
/// ```
pub(crate) mod form_class_325_cage_table {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 1850;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `list_marker` (`u8`). Spec §1.1.1.
    pub(crate) const LIST_MARKER: usize = 20;
    /// Offset of `zero_run_5` (`bytes[5]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_5: usize = 21;
    /// Offset of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER: usize = 26;
    /// Offset of `owner_result_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const OWNER_RESULT_RECORD_INDEX: usize = 27;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_2: usize = 35;
    /// Offset of `cage_count` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const CAGE_COUNT: usize = 37;
    /// Offset of `cage_entries` (`bytes[960]`). Spec §1.1.1.
    pub(crate) const CAGE_ENTRIES: usize = 41;
}

/// Byte offsets for the `form_class_325_cage_entry` record.
///
/// Spec §1.1.1. Record length 30 B.
///
/// ```text
/// Offsets are relative to one entry's base; the entry repeats every 30 bytes from class-325 offset 41.
/// ```
pub(crate) mod form_class_325_cage_entry {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `cage_object_marker` (`u8`). Spec §1.1.1.
    pub(crate) const CAGE_OBJECT_MARKER: usize = 0;
    /// Offset of `cage_object_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const CAGE_OBJECT_RECORD_INDEX: usize = 1;
    /// Offset of `cage_object_zero` (`u16`, little-endian). Spec §1.1.1.
    pub(crate) const CAGE_OBJECT_ZERO: usize = 9;
    /// Offset of `type_discriminator` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const TYPE_DISCRIMINATOR: usize = 11;
    /// Offset of `companion_marker` (`u8`). Spec §1.1.1.
    pub(crate) const COMPANION_MARKER: usize = 19;
    /// Offset of `companion_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const COMPANION_RECORD_INDEX: usize = 20;
    /// Offset of `companion_zero` (`u16`, little-endian). Spec §1.1.1.
    pub(crate) const COMPANION_ZERO: usize = 28;
}

/// Byte offsets for the `form_serializer_frame_132` record.
///
/// Spec §1.1.1. Record length 132 B.
///
/// ```text
/// Offsets are relative to the serializer's primary indexed header. Classes 315, 349, 360, 431, and 446 use the ordinary paired-header form. Class 335 uses the same 132-byte primary frame followed by a class-331 header with a different record index; its fixed tail after the marked surface reference is zero.
/// ```
pub(crate) mod form_serializer_frame_132 {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 132;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `entry_name_length` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const ENTRY_NAME_LENGTH: usize = 21;
}

/// Byte offsets for the `compact_selection_envelope_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the group's primary indexed header. The ordered member references start at offset 36.
/// ```
pub(crate) mod compact_selection_envelope_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 21;
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_scope_record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_SCOPE_RECORD_INDEX: usize = 22;
    /// Offset of `owner_zero_tail` (`bytes[2]`). Spec §3.1.
    pub(crate) const OWNER_ZERO_TAIL: usize = 30;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 32;
}

/// Byte offsets for the `form_class_328_scope` record.
///
/// Spec §1.1.1. Record length 940 B.
///
/// ```text
/// The scope reference table has exactly two ordered members: one class-417/267 cage group and one class-341/267 cage metadata group. The feature-scope grammar supplies the table offsets and the feature kind.
/// ```
pub(crate) mod form_class_328_scope {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 940;
}

/// Byte offsets for the `form_class_328_cage_group` record.
///
/// Spec §1.1.1. Record length 136 B.
///
/// ```text
/// Offsets are relative to the class-417 primary indexed header. The four class-350/351 member records are followed by three typed tail references: class 272, class 404, and the owning class-328 scope.
/// ```
pub(crate) mod form_class_328_cage_group {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 136;
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER: usize = 25;
    /// Stated value of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_scope_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const OWNER_SCOPE_RECORD_INDEX: usize = 26;
    /// Offset of `zero_run_14_after_owner` (`bytes[14]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_14_AFTER_OWNER: usize = 34;
    /// Offset of `member_count` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const MEMBER_COUNT: usize = 48;
    /// Stated value of `member_count` (`u32`). Spec §1.1.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0004;
    /// Offset of `member_entries` (`bytes[44]`). Spec §1.1.1.
    pub(crate) const MEMBER_ENTRIES: usize = 52;
    /// Offset of `terminal_u32` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const TERMINAL_U32: usize = 96;
    /// Stated value of `terminal_u32` (`u32`). Spec §1.1.1.
    pub(crate) const TERMINAL_U32_VALUE: u32 = 0x0000_0001;
    /// Offset of `first_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_MARKER: usize = 100;
    /// Stated value of `first_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_MARKER_VALUE: u8 = 1;
    /// Offset of `first_tail_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_RECORD_INDEX: usize = 101;
    /// Offset of `first_tail_zero_run` (`bytes[4]`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_ZERO_RUN: usize = 109;
    /// Offset of `second_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_MARKER: usize = 113;
    /// Stated value of `second_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_MARKER_VALUE: u8 = 1;
    /// Offset of `second_tail_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_RECORD_INDEX: usize = 114;
    /// Offset of `second_tail_zero_run` (`bytes[3]`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_ZERO_RUN: usize = 122;
    /// Offset of `final_scope_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_MARKER: usize = 125;
    /// Stated value of `final_scope_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_MARKER_VALUE: u8 = 1;
    /// Offset of `final_scope_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_RECORD_INDEX: usize = 126;
    /// Offset of `paired_zero_tail` (`bytes[2]`). Spec §1.1.1.
    pub(crate) const PAIRED_ZERO_TAIL: usize = 134;
}

/// Byte offsets for the `form_class_328_reference_entry` record.
///
/// Spec §1.1.1. Record length 11 B.
///
/// ```text
/// The entry is repeated in the class-417 and class-341 ordered reference runs.
/// ```
pub(crate) mod form_class_328_reference_entry {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 11;
    /// Stated value of `marker` (`u8`). Spec §1.1.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const RECORD_INDEX: usize = 1;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §1.1.1.
    pub(crate) const ZERO_TAIL: usize = 9;
}

/// Byte offsets for the `form_class_328_metadata_group` record.
///
/// Spec §1.1.1. Record length 293 B.
///
/// ```text
/// Offsets are relative to the class-341 primary indexed header. The nineteen class-320 member records form the ordered metadata run.
/// ```
pub(crate) mod form_class_328_metadata_group {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 293;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER: usize = 21;
    /// Stated value of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_scope_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const OWNER_SCOPE_RECORD_INDEX: usize = 22;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_2: usize = 30;
    /// Offset of `member_count` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const MEMBER_COUNT: usize = 32;
    /// Stated value of `member_count` (`u32`). Spec §1.1.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0013;
    /// Offset of `member_entries` (`bytes[209]`). Spec §1.1.1.
    pub(crate) const MEMBER_ENTRIES: usize = 36;
    /// Offset of `tail_u32` (`u32`, little-endian). Spec §1.1.1.
    pub(crate) const TAIL_U32: usize = 245;
    /// Stated value of `tail_u32` (`u32`). Spec §1.1.1.
    pub(crate) const TAIL_U32_VALUE: u32 = 0x0000_003d;
    /// Offset of `tail_scalar` (`f64`, little-endian). Spec §1.1.1.
    pub(crate) const TAIL_SCALAR: usize = 249;
    /// Offset of `first_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_MARKER: usize = 257;
    /// Stated value of `first_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_MARKER_VALUE: u8 = 1;
    /// Offset of `first_tail_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_RECORD_INDEX: usize = 258;
    /// Offset of `first_tail_zero_run` (`bytes[4]`). Spec §1.1.1.
    pub(crate) const FIRST_TAIL_ZERO_RUN: usize = 266;
    /// Offset of `second_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_MARKER: usize = 270;
    /// Stated value of `second_tail_marker` (`u8`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_MARKER_VALUE: u8 = 1;
    /// Offset of `second_tail_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_RECORD_INDEX: usize = 271;
    /// Offset of `second_tail_zero_run` (`bytes[3]`). Spec §1.1.1.
    pub(crate) const SECOND_TAIL_ZERO_RUN: usize = 279;
    /// Offset of `final_scope_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_MARKER: usize = 282;
    /// Stated value of `final_scope_marker` (`u8`). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_MARKER_VALUE: u8 = 1;
    /// Offset of `final_scope_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const FINAL_SCOPE_RECORD_INDEX: usize = 283;
    /// Offset of `paired_zero_tail` (`bytes[2]`). Spec §1.1.1.
    pub(crate) const PAIRED_ZERO_TAIL: usize = 291;
}

/// Byte offsets for the `form_class_350_member_owner_tail` record.
///
/// Spec §1.1.1. Record length 13 B.
///
/// ```text
/// Offsets are relative to the class-351 paired header's preceding tail. The backlink names the class-417 cage group.
/// ```
pub(crate) mod form_class_350_member_owner_tail {
    /// Record length in bytes. Spec §1.1.1.
    pub(crate) const LEN: usize = 13;
    /// Offset of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER: usize = 0;
    /// Stated value of `owner_marker` (`u8`). Spec §1.1.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_group_record_index` (`u64`, little-endian). Spec §1.1.1.
    pub(crate) const OWNER_GROUP_RECORD_INDEX: usize = 1;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §1.1.1.
    pub(crate) const ZERO_RUN_3: usize = 9;
    /// Offset of `paired_marker` (`u8`). Spec §1.1.1.
    pub(crate) const PAIRED_MARKER: usize = 12;
    /// Stated value of `paired_marker` (`u8`). Spec §1.1.1.
    pub(crate) const PAIRED_MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `body_recipe_family_name_frame` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the `body_recipe_data` family name. The indexed header that closes the whole-body member starts at the end of this frame.
/// ```
pub(crate) mod body_recipe_family_name_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
}

/// Byte offsets for the `extrude_selection_member_fixed_frame` record.
///
/// Spec §3.1. Record length 190 B.
///
/// ```text
/// Offsets are relative to the member's indexed header. The UUID payloads occupy 36 UTF-16 code units each; the following indexed header is absent only at the stream-end boundary.
/// ```
pub(crate) mod extrude_selection_member_fixed_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 190;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `local_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const LOCAL_IDENTITY: usize = 21;
    /// Offset of `asset_uuid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_UUID_LENGTH: usize = 29;
    /// Offset of `asset_uuid_utf16` (`bytes[72]`). Spec §3.1.
    pub(crate) const ASSET_UUID_UTF16: usize = 33;
}

/// Byte offsets for the `coil_compact_scope_discriminators` record.
///
/// Spec §3.1. Record length 111 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The ordered reference table and scope trailer follow this fixed discriminator block.
/// ```
pub(crate) mod coil_compact_scope_discriminators {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 20;
    /// Offset of `clockwise` (`u8`). Spec §3.1.
    pub(crate) const CLOCKWISE: usize = 24;
    /// Offset of `left_hand` (`u8`). Spec §3.1.
    pub(crate) const LEFT_HAND: usize = 25;
    /// Offset of `structural_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const STRUCTURAL_CONSTANT: usize = 26;
    /// Offset of `extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT: usize = 30;
    /// Offset of `section_placement` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_PLACEMENT: usize = 92;
    /// Offset of `section_shape` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_SHAPE: usize = 107;
}

/// Byte offsets for the `coil_long_scope_fixed_prologue` record.
///
/// Spec §3.1. Record length 52 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The two marked references repeat ordered-reference ordinals four and eight; their target records are dynamic indexed records.
/// ```
pub(crate) mod coil_long_scope_fixed_prologue {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `left_hand` (`u8`). Spec §3.1.
    pub(crate) const LEFT_HAND: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `structural_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const STRUCTURAL_CONSTANT: usize = 26;
    /// Offset of `fifth_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIFTH_REFERENCE: usize = 30;
    /// Offset of `ninth_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NINTH_REFERENCE: usize = 41;
}

/// Byte offsets for the `coil_prefixed_long_scope_prologue` record.
///
/// Spec §3.1. Record length 56 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. Every later field of the 578-byte form is four bytes later.
/// ```
pub(crate) mod coil_prefixed_long_scope_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `one_prefix` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_PREFIX: usize = 20;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Offset of `left_hand` (`u8`). Spec §3.1.
    pub(crate) const LEFT_HAND: usize = 25;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
}

/// Byte offsets for the `coil_ten_reference_compact_prologue` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The section lanes at offsets 92 and 107 are those of coil_compact_scope_discriminators.
/// ```
pub(crate) mod coil_ten_reference_compact_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `form_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM_CONSTANT: usize = 20;
    /// Stated value of `form_constant` (`u32`). Spec §3.1.
    pub(crate) const FORM_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `first_member_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_MEMBER_REFERENCE: usize = 34;
    /// Offset of `second_member_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_MEMBER_REFERENCE: usize = 45;
    /// Offset of `trailing_flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const TRAILING_FLAGS: usize = 56;
}

/// Byte offsets for the `coil_ten_reference_flagged_prologue_tail` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. Offsets 0 through 44 are those of coil_ten_reference_compact_prologue.
/// ```
pub(crate) mod coil_ten_reference_flagged_prologue_tail {
    /// Offset of `leading_flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const LEADING_FLAGS: usize = 45;
    /// Offset of `second_member_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_MEMBER_REFERENCE: usize = 47;
}

/// Byte offsets for the `coil_short_ten_reference_compact_scope` record.
///
/// Spec §3.1. Record length 454 B.
pub(crate) mod coil_short_ten_reference_compact_scope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 454;
    /// Offset of `control_bytes` (`bytes[2]`). Spec §3.1.
    pub(crate) const CONTROL_BYTES: usize = 56;
    /// Stated value of `control_bytes` (`bytes[2]`). Spec §3.1.
    pub(crate) const CONTROL_BYTES_VALUE: [u8; 2] = [0x01, 0x01];
}

/// Byte offsets for the `typed_persistent_selection_prefix` record.
///
/// Spec §Records of a sketch-driven Revolve. Record length 80 B.
///
/// ```text
/// Offsets are relative to the selection primary indexed header; the asset GUID payload follows the length field.
/// ```
pub(crate) mod typed_persistent_selection_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Records of a sketch-driven Revolve.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `nested_reference` (`bytes[51]`). Spec §Records of a sketch-driven Revolve.
    pub(crate) const NESTED_REFERENCE: usize = 21;
    /// Offset of `asset_presence` (`u32`, little-endian). Spec §Records of a sketch-driven Revolve.
    pub(crate) const ASSET_PRESENCE: usize = 72;
    /// Offset of `asset_uuid_length` (`u32`, little-endian). Spec §Records of a sketch-driven Revolve.
    pub(crate) const ASSET_UUID_LENGTH: usize = 76;
}

/// Byte offsets for the `coil_compact_persistent_selection_prefix` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod coil_compact_persistent_selection_prefix {
    /// Offset of `nested_selection_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_SELECTION_MARKER: usize = 21;
    /// Offset of `nested_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NESTED_RECORD_INDEX: usize = 22;
    /// Offset of `asset_presence` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_PRESENCE: usize = 32;
    /// Offset of `asset_uuid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_UUID_LENGTH: usize = 36;
}

/// Byte offsets for the `work_point_sketch_point_identity` record.
///
/// Spec §3.1. Record length 41 B.
///
/// ```text
/// Offsets are relative to the identity record's indexed header. The following indexed record begins at offset 41.
/// ```
pub(crate) mod work_point_sketch_point_identity {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 41;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 20;
    /// Offset of `sketch_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SKETCH_RECORD_INDEX: usize = 25;
    /// Offset of `point_persistent_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const POINT_PERSISTENT_ID: usize = 33;
}

/// Byte offsets for the `work_point_sketch_point_compact_identity` record.
///
/// Spec §3.1. Record length 37 B.
///
/// ```text
/// Offsets are relative to the identity record's indexed header. The following indexed record begins at offset 37.
/// ```
pub(crate) mod work_point_sketch_point_compact_identity {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 37;
    /// Offset of `sketch_record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SKETCH_RECORD_INDEX: usize = 21;
    /// Offset of `point_persistent_id` (`u64`, little-endian). Spec §3.1.
    pub(crate) const POINT_PERSISTENT_ID: usize = 29;
}

/// Byte offsets for the `marked_sketch_curve_identity` record.
///
/// Spec §3.1. Record length 49 B.
///
/// ```text
/// Offsets are relative to the identity record's indexed header. The following indexed record begins at offset 49.
/// ```
pub(crate) mod marked_sketch_curve_identity {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 49;
    /// Offset of `zero_prefix` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `presence` (`u8`). Spec §3.1.
    pub(crate) const PRESENCE: usize = 20;
    /// Offset of `owner_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD_INDEX: usize = 33;
    /// Offset of `owner_high_zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_HIGH_ZERO: usize = 37;
    /// Offset of `curve_persistent_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_PERSISTENT_ID: usize = 41;
    /// Offset of `curve_high_zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_HIGH_ZERO: usize = 45;
}

/// Byte offsets for the `coil_modern_selection_prefix` record.
///
/// Spec §3.1. Record length 41 B.
///
/// ```text
/// Offsets are relative to the class-286 first placement selection header. The asset and context UUID payloads follow the fixed UTF-16 length fields and therefore have variable length.
/// ```
pub(crate) mod coil_modern_selection_prefix {
    /// Offset of `nested_selection_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_SELECTION_MARKER: usize = 22;
    /// Offset of `nested_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NESTED_RECORD_INDEX: usize = 23;
    /// Offset of `asset_presence` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_PRESENCE: usize = 33;
    /// Offset of `asset_uuid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_UUID_LENGTH: usize = 37;
}

/// Byte offsets for the `coil_compact_face_selection_prefix` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod coil_compact_face_selection_prefix {
    /// Offset of `nested_selection_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_SELECTION_MARKER: usize = 23;
    /// Offset of `nested_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NESTED_RECORD_INDEX: usize = 24;
    /// Offset of `asset_presence` (`u8`). Spec §3.1.
    pub(crate) const ASSET_PRESENCE: usize = 34;
    /// Offset of `asset_uuid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSET_UUID_LENGTH: usize = 38;
}

/// Byte offsets for the `coil_legacy_placement_identity_frame` record.
///
/// Spec §3.1. Record length 186 B.
///
/// ```text
/// Offsets are relative to the class-395 second placement carrier's primary indexed header. The carrier is the identity form of the legacy eight-reference Coil scope.
/// ```
pub(crate) mod coil_legacy_placement_identity_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 186;
    /// Offset of `leading_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const LEADING_REFERENCE_MARKER: usize = 48;
    /// Offset of `prologue_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROLOGUE_VALUE: usize = 76;
    /// Offset of `prologue_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROLOGUE_FLAG: usize = 84;
    /// Offset of `selection_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE_MARKER: usize = 88;
    /// Offset of `selection_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_RECORD_INDEX: usize = 89;
    /// Offset of `selection_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_FLAG: usize = 101;
    /// Offset of `auxiliary_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const AUXILIARY_REFERENCE_MARKER: usize = 105;
    /// Offset of `tail_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TAIL_VALUE: usize = 120;
    /// Offset of `intermediate_selector` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INTERMEDIATE_SELECTOR: usize = 134;
    /// Offset of `carrier_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const CARRIER_SCALAR: usize = 138;
    /// Offset of `tail_selector` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TAIL_SELECTOR: usize = 146;
    /// Offset of `successor_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const SUCCESSOR_REFERENCE_MARKER: usize = 150;
    /// Offset of `successor_record_index` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SUCCESSOR_RECORD_INDEX: usize = 151;
    /// Offset of `predecessor_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const PREDECESSOR_REFERENCE_MARKER: usize = 163;
    /// Offset of `owner_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE_MARKER: usize = 175;
}

/// Byte offsets for the `coil_compact_placement_identity_frame` record.
///
/// Spec §3.1. Record length 213 B.
///
/// ```text
/// Offsets are relative to the second ordered placement carrier's indexed header. The identity form omits the matrix block.
/// ```
pub(crate) mod coil_compact_placement_identity_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 213;
    /// Offset of `placement_marker` (`u8`). Spec §3.1.
    pub(crate) const PLACEMENT_MARKER: usize = 55;
    /// Offset of `identity_zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const IDENTITY_ZERO_RUN: usize = 56;
    /// Offset of `identity_marker` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_MARKER: usize = 65;
}

/// Byte offsets for the `coil_modern_placement_matrix_frame` record.
///
/// Spec §3.1. Record length 315 B.
///
/// ```text
/// Offsets are relative to the class-450 second placement carrier's primary indexed header. The matrix is row-major and its translation values are in centimetres.
/// ```
pub(crate) mod coil_modern_placement_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 315;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 50;
    /// Offset of `constant_512` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_512: usize = 204;
    /// Offset of `constant_256` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_256: usize = 212;
    /// Offset of `selection_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE: usize = 217;
    /// Offset of `selection_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_FLAG: usize = 230;
    /// Offset of `auxiliary_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AUXILIARY_REFERENCE: usize = 234;
    /// Offset of `constant_1024` (`u64`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_1024: usize = 248;
    /// Offset of `identity_lane_prefix` (`u64`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_LANE_PREFIX: usize = 256;
    /// Offset of `identity_lane` (`u64`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_LANE: usize = 268;
    /// Offset of `successor_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SUCCESSOR_REFERENCE: usize = 279;
    /// Offset of `predecessor_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PREDECESSOR_REFERENCE: usize = 292;
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 304;
}

/// Byte offsets for the `coil_compact_placement_owner_identity_frame` record.
///
/// Spec §3.1. Record length 233 B.
///
/// ```text
/// Offsets are relative to the second ordered placement carrier's indexed header. The owner reference closes the carrier to its containing Coil scope.
/// ```
pub(crate) mod coil_compact_placement_owner_identity_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 233;
    /// Offset of `owner_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE_MARKER: usize = 222;
    /// Offset of `owner_scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_SCOPE_RECORD_INDEX: usize = 223;
    /// Offset of `owner_reference_tail` (`bytes[6]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE_TAIL: usize = 227;
}

/// Byte offsets for the `work_plane_legacy_class_290_matrix_frame` record.
///
/// Spec §3.1. Record length 325 B.
///
/// ```text
/// Offsets are relative to the class-290 primary indexed placement header paired with class 262. The four-byte marker distinguishes this prefix from the zero-prefix 325-byte placement forms.
/// ```
pub(crate) mod work_plane_legacy_class_290_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 325;
    /// Offset of `prefix_marker` (`bytes[4]`). Spec §3.1.
    pub(crate) const PREFIX_MARKER: usize = 45;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_legacy_325_matrix_frame` record.
///
/// Spec §3.1. Record length 325 B.
///
/// ```text
/// Offsets are relative to any of the class-308, class-320, class-364, class-380, or class-431 primary indexed placement headers. Their paired classes are 257, 258, 263, 262, and 257 respectively.
/// ```
pub(crate) mod work_plane_legacy_325_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 325;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_legacy_class_322_332_matrix_frame` record.
///
/// Spec §3.1. Record length 332 B.
///
/// ```text
/// Offsets are relative to the class-322 primary indexed placement header paired with class 261. The zero prefix and matrix match the compact placement family; the remaining tail is opaque.
/// ```
pub(crate) mod work_plane_legacy_class_322_332_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 332;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_legacy_class_256_matrix_frame` record.
///
/// Spec §3.1. Record length 325 B.
///
/// ```text
/// Offsets are relative to the class-256 primary indexed placement header paired with class 262. The two-byte lane before the final zero pair is opaque.
/// ```
pub(crate) mod work_plane_legacy_class_256_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 325;
    /// Offset of `opaque_u16` (`u16`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_U16: usize = 45;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 47;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_legacy_class_337_325_matrix_frame` record.
///
/// Spec §3.1. Record length 325 B.
///
/// ```text
/// Offsets are relative to the class-337 primary indexed placement header paired with class 266. The two-byte lane before the final zero pair is opaque.
/// ```
pub(crate) mod work_plane_legacy_class_337_325_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 325;
    /// Offset of `opaque_u16` (`u16`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_U16: usize = 45;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 47;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `joint_origin_legacy_class_337_266_frame` record.
///
/// Spec §3.1. Record length 389 B.
///
/// ```text
/// Offsets are relative to the class-337 primary indexed placement header paired with class 266. The 212-byte tail is generation-specific.
/// ```
pub(crate) mod joint_origin_legacy_class_337_266_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 389;
    /// Offset of `matrix_prefix` (`bytes[4]`). Spec §3.1.
    pub(crate) const MATRIX_PREFIX: usize = 45;
    /// Stated value of `matrix_prefix` (`bytes[4]`). Spec §3.1.
    pub(crate) const MATRIX_PREFIX_VALUE: [u8; 4] = [0x01, 0x01, 0x00, 0x00];
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `joint_origin_scope_carrier_separation` record.
///
/// Spec §3.1. Record length 30 B.
///
/// ```text
/// Offsets are relative to the paired JointOrigin scope header.
/// ```
pub(crate) mod joint_origin_scope_carrier_separation {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
}

/// Byte offsets for the `joint_origin_direct_carrier_369` record.
///
/// Spec §3.1. Record length 369 B.
///
/// ```text
/// Offsets are relative to the primary placement-carrier header.
/// ```
pub(crate) mod joint_origin_direct_carrier_369 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 369;
    /// Offset of `zero_prefix` (`bytes[34]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `construction_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 45;
    /// Stated value of `zero_after_reference` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_REFERENCE_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 60;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_BACKLINK: usize = 358;
}

/// Byte offsets for the `joint_origin_direct_carrier_391` record.
///
/// Spec §3.1. Record length 391 B.
///
/// ```text
/// Offsets are relative to the primary placement-carrier header.
/// ```
pub(crate) mod joint_origin_direct_carrier_391 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 391;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 60;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_BACKLINK: usize = 380;
}

/// Byte offsets for the `joint_origin_direct_carrier_412` record.
///
/// Spec §3.1. Record length 412 B.
///
/// ```text
/// Offsets are relative to the primary placement-carrier header.
/// ```
pub(crate) mod joint_origin_direct_carrier_412 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 412;
    /// Offset of `construction_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 46;
    /// Stated value of `reference_suffix` (`bytes[4]`). Spec §3.1.
    pub(crate) const REFERENCE_SUFFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x01, 0x00];
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 61;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_BACKLINK: usize = 401;
}

/// Byte offsets for the `work_plane_legacy_321_opaque_matrix_frame` record.
///
/// Spec §3.1. Record length 321 B.
///
/// ```text
/// Offsets are relative to the class-341 primary indexed placement header paired with class 261, or the class-346 primary indexed placement header paired with class 262. The two-byte lane before the final zero pair is opaque.
/// ```
pub(crate) mod work_plane_legacy_321_opaque_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 321;
    /// Offset of `opaque_u16` (`u16`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_U16: usize = 45;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 47;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_legacy_337_matrix_frame` record.
///
/// Spec §3.1. Record length 337 B.
///
/// ```text
/// Offsets are relative to either the class-350 or class-409 primary indexed placement header paired with class 258. The placement carriers share a 39-byte zero prefix and matrix offset.
/// ```
pub(crate) mod work_plane_legacy_337_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 337;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 50;
}

/// Byte offsets for the `work_plane_legacy_class_400_matrix_frame` record.
///
/// Spec §3.1. Record length 345 B.
///
/// ```text
/// Offsets are relative to the first ordered placement member's class-400 indexed header. The class-400 tail retains the construction references after the solved matrix.
/// ```
pub(crate) mod work_plane_legacy_class_400_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 345;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 49;
}

/// Byte offsets for the `work_plane_direct_352_matrix_frame` record.
///
/// Spec §3.1. Record length 352 B.
pub(crate) mod work_plane_direct_352_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 352;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 55;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 56;
    /// Offset of `opaque_u16` (`u16`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_U16: usize = 62;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 64;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 66;
}

/// Byte offsets for the `work_plane_direct_363_matrix_frame` record.
///
/// Spec §3.1. Record length 363 B.
pub(crate) mod work_plane_direct_363_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 363;
}

/// Byte offsets for the `work_plane_direct_374_matrix_frame` record.
///
/// Spec §3.1. Record length 374 B.
pub(crate) mod work_plane_direct_374_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 374;
}

/// Byte offsets for the `work_axis_direct_carrier_class_297` record.
///
/// Spec §3.1. Record length 215 B.
///
/// ```text
/// Offsets are relative to the class-297 primary indexed axis carrier paired with class 262.
/// ```
pub(crate) mod work_axis_direct_carrier_class_297 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 215;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `value_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const VALUE_COUNT: usize = 21;
}

/// Byte offsets for the `work_axis_direct_carrier_class_335` record.
///
/// Spec §3.1. Record length 195 B.
///
/// ```text
/// Offsets are relative to the class-335 primary indexed axis carrier paired with class 258.
/// ```
pub(crate) mod work_axis_direct_carrier_class_335 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 195;
}

/// Byte offsets for the `work_axis_direct_scope_long` record.
///
/// Spec §3.1. Record length 268 B.
pub(crate) mod work_axis_direct_scope_long {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 268;
}

/// Byte offsets for the `work_axis_direct_scope_short` record.
///
/// Spec §3.1. Record length 254 B.
pub(crate) mod work_axis_direct_scope_short {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 254;
}

/// Byte offsets for the `work_axis_direct_support` record.
///
/// Spec §3.1. Record length 293 B.
pub(crate) mod work_axis_direct_support {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 293;
}

/// Byte offsets for the `coil_compact_placement_matrix_frame` record.
///
/// Spec §3.1. Record length 341 B.
///
/// ```text
/// Offsets are relative to the second ordered placement carrier's indexed header. The matrix is row-major and its translation values are in centimetres.
/// ```
pub(crate) mod coil_compact_placement_matrix_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 341;
    /// Offset of `placement_marker` (`u8`). Spec §3.1.
    pub(crate) const PLACEMENT_MARKER: usize = 55;
    /// Offset of `explicit_zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const EXPLICIT_ZERO_RUN: usize = 56;
    /// Offset of `explicit_form_marker` (`u8`). Spec §3.1.
    pub(crate) const EXPLICIT_FORM_MARKER: usize = 65;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 66;
}

/// Byte offsets for the `unmarked_u32_one_revolve_scope_frame` record.
///
/// Spec §3.1. Record length 45 B.
///
/// ```text
/// Offsets are relative to the primary indexed header through the trailing field of the marked angle-owner reference.
/// ```
pub(crate) mod unmarked_u32_one_revolve_scope_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 45;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Offset of `u32_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const U32_ONE: usize = 30;
    /// Offset of `angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE_MARKER: usize = 34;
    /// Offset of `angle_record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ANGLE_RECORD_INDEX: usize = 35;
    /// Offset of `trailing_zero` (`bytes[2]`). Spec §3.1.
    pub(crate) const TRAILING_ZERO: usize = 43;
}

/// Byte offsets for the `typed_unmarked_u32_one_revolve_scope_frame` record.
///
/// Spec §3.1. Record length 390 B.
///
/// ```text
/// Offsets are relative to the primary indexed header through the ordered-reference count. Every reference is the 51-byte typed local reference.
/// ```
pub(crate) mod typed_unmarked_u32_one_revolve_scope_frame {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Offset of `u32_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const U32_ONE: usize = 30;
    /// Offset of `angle_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE: usize = 34;
}

/// Byte offsets for the `direction_pair_revolve_scope_frame` record.
///
/// Spec §3.1. Record length 387 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The frame has eight ordered references; its fixed operation prefix and angle-owner reference are typed, and the remaining marked references retain their source envelope.
/// ```
pub(crate) mod direction_pair_revolve_scope_frame {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 31;
    /// Offset of `angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE_MARKER: usize = 34;
}

/// Byte offsets for the `marker_one_revolve_prologue` record.
///
/// Spec §3.1. Record length 38 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. Every marker-one frame length uses the same fixed prologue.
/// ```
pub(crate) mod marker_one_revolve_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 29;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 33;
    /// Offset of `structural_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const STRUCTURAL_CONSTANT: usize = 34;
}

/// Byte offsets for the `offset_24_extrude_prologue` record.
///
/// Spec §3.1. Record length 28 B.
pub(crate) mod offset_24_extrude_prologue {
    /// Offset of `zero_run_12` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_RUN_12: usize = 11;
    /// Offset of `prefix_flag` (`u8`). Spec §3.1.
    pub(crate) const PREFIX_FLAG: usize = 23;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 24;
}

/// Byte offsets for the `offset_23_extrude_prologue` record.
///
/// Spec §3.1. Record length 27 B.
pub(crate) mod offset_23_extrude_prologue {
    /// Offset of `zero_run_12` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_RUN_12: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 23;
}

/// Byte offsets for the `current_extrude_operation_fields` record.
///
/// Spec §3.1. Record length 42 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of a current reference-aware Extrude scope. The seven variable-width nullable reference slots follow at offset 42.
/// ```
pub(crate) mod current_extrude_operation_fields {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 42;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 0;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const DIRECTION: usize = 4;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FACE_EXTEND: usize = 8;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_REVERSED: usize = 12;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    pub(crate) const GEOMETRY_KIND: usize = 13;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    pub(crate) const START_SUPPORT: usize = 14;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 15;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 18;
}

/// Byte offsets for the `current_extrude_non_target_extent_pair` record.
///
/// Spec §3.1. Record length 17 B.
///
/// ```text
/// Offsets are relative to the first-side extent u32. This frame applies when the first-side extent is not the to-entity value 2.
/// ```
pub(crate) mod current_extrude_non_target_extent_pair {
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 4;
    /// Offset of `control` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONTROL: usize = 5;
    /// Offset of `target_option` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TARGET_OPTION: usize = 9;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 13;
}

/// Byte offsets for the `current_extrude_shape_target_extent_prefix` record.
///
/// Spec §3.1. Record length 9 B.
///
/// ```text
/// Offsets are relative to the repeated target-group ordinal. The target payload follows the first-side extent; the second-side extent is four bytes before the scope reference-count field.
/// ```
pub(crate) mod current_extrude_shape_target_extent_prefix {
    /// Offset of `zero_separator` (`u8`). Spec §3.1.
    pub(crate) const ZERO_SEPARATOR: usize = 4;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 5;
}

/// Byte offsets for the `current_extrude_wall_block` record.
///
/// Spec §3.1. Record length 9 B.
///
/// ```text
/// Offsets are relative to the u32 measurement word of a current reference-aware Extrude. The first side's nullable wall slot follows at offset 9, then the second side's u32 wall location and nullable wall slot.
/// ```
pub(crate) mod current_extrude_wall_block {
    /// Offset of `measurement` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEASUREMENT: usize = 0;
    /// Offset of `thin` (`u8`). Spec §3.1.
    pub(crate) const THIN: usize = 4;
    /// Offset of `first_location` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_LOCATION: usize = 5;
}

/// Byte offsets for the `sketch_extrude_boolean_scope_frame` record.
///
/// Spec §Records of a design with several sketch-driven Extrudes. Record length 371 B.
///
/// ```text
/// Offsets are relative to the scope's primary indexed header. The feature item tail of 78 + 2L bytes starts at offset 371.
/// ```
pub(crate) mod sketch_extrude_boolean_scope_frame {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `zero_run_6` (`bytes[6]`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const ZERO_RUN_6: usize = 21;
    /// Offset of `prologue_byte` (`u8`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const PROLOGUE_BYTE: usize = 27;
    /// Offset of `operation_fields` (`bytes[42]`). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const OPERATION_FIELDS: usize = 28;
}

/// Byte offsets for the `body_recipe_single_entry` record.
///
/// Spec §Records of a design with several sketch-driven Extrudes. Record length 88 B.
///
/// ```text
/// Offsets are relative to the recipe's indexed header. The record has no paired header; the next indexed header starts at offset 88.
/// ```
pub(crate) mod body_recipe_single_entry {
    /// Offset of `entry_count` (`u32`, little-endian). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const ENTRY_COUNT: usize = 33;
    /// Offset of `identity_text_length` (`u32`, little-endian). Spec §Records of a design with several sketch-driven Extrudes.
    pub(crate) const IDENTITY_TEXT_LENGTH: usize = 37;
}

/// Byte offsets for the `early_distance_extrude_absent_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// Offsets are relative to the early distance-only Extrude primary indexed header. The scope reference-count field is at offset 208.
/// ```
pub(crate) mod early_distance_extrude_absent_prefix {
    /// Offset of `absent_prefix` (`u8`). Spec §3.1.
    pub(crate) const ABSENT_PREFIX: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
}

/// Byte offsets for the `early_distance_extrude_present_prefix` record.
///
/// Spec §3.1. Record length 38 B.
///
/// ```text
/// Offsets are relative to the early distance-only Extrude primary indexed header. The scope reference-count field is at offset 212.
/// ```
pub(crate) mod early_distance_extrude_present_prefix {
    /// Offset of `prefix_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
}

/// Byte offsets for the `shifted_extrude_prologue` record.
///
/// Spec §3.1. Record length 42 B.
///
/// ```text
/// Offsets are relative to the shifted Extrude primary indexed header. The operation fields end at the start-support byte; extent lanes and the ordered reference table follow in the enclosing scope.
/// ```
pub(crate) mod shifted_extrude_prologue {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 24;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
}

/// Byte offsets for the `legacy_class_338_two_sided_distance_extrude_frame` record.
///
/// Spec §3.1. Record length 495 B.
///
/// ```text
/// Offsets are relative to the class-338 primary indexed header. The paired class-262 header begins at offset 495. The class-local envelope contains a ten-byte null scope-and-scalar lane, shifted two-sided extent fields, and ten ordered references beginning at offset 286.
/// ```
pub(crate) mod legacy_class_338_two_sided_distance_extrude_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 495;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0002;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0000;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 45;
    /// Offset of `null_scope_scalar_lane` (`bytes[10]`). Spec §3.1.
    pub(crate) const NULL_SCOPE_SCALAR_LANE: usize = 139;
    /// Offset of `first_side_parameter_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_PARAMETER_REFERENCE: usize = 149;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 165;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 169;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 188;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0001;
    /// Offset of `body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_GROUP_REFERENCE: usize = 192;
    /// Offset of `guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const GUID: usize = 203;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 282;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_000a;
}

/// Byte offsets for the `legacy_class_397_symmetric_extrude_frame` record.
///
/// Spec §3.1. Record length 473 B.
///
/// ```text
/// Offsets are relative to the class-397 primary indexed header. The paired class-262 header begins at offset 473. The class-local parameter/reference envelope is retained between the extent pair and the GUID; the fixed extent and reference-count fields are the admission fields.
/// ```
pub(crate) mod legacy_class_397_symmetric_extrude_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 473;
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Stated value of `prefix_constant` (`u32`). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 31;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0003;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 35;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0002;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 40;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 41;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 45;
    /// Offset of `reference_slots` (`bytes[57]`). Spec §3.1.
    pub(crate) const REFERENCE_SLOTS: usize = 69;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 126;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 139;
    /// Offset of `guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const GUID: usize = 203;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 282;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0008;
}

/// Byte offsets for the `shifted_reference_aware_extrude_scope_prefix` record.
///
/// Spec §3.1. Record length 296 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The fixed prefix ends at the u32 reference count; the ordered reference table has 13 entries for the 538-byte class pairs 357/258, 275/262, 361/262, 349/266, and 397/262, and 11 entries for class pair 323/263, and the scope tail follows it. The final zero high byte of the 36-code-unit GUID is shared with the second-side extent lane.
/// ```
pub(crate) mod shifted_reference_aware_extrude_scope_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 31;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 35;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 39;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 40;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 41;
    /// Offset of `zero_run_3_after_start` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_START: usize = 42;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 45;
    /// Offset of `reference_slots` (`bytes[47]`). Spec §3.1.
    pub(crate) const REFERENCE_SLOTS: usize = 69;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 116;
    /// Offset of `first_side_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_OWNER_REFERENCE: usize = 120;
    /// Offset of `first_side_padding` (`bytes[4]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_PADDING: usize = 131;
    /// Offset of `first_side_discriminant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_DISCRIMINANT: usize = 135;
    /// Offset of `first_side_payload` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_PAYLOAD: usize = 139;
    /// Offset of `first_side_separator` (`u8`). Spec §3.1.
    pub(crate) const FIRST_SIDE_SEPARATOR: usize = 143;
    /// Offset of `second_side_offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_OFFSET_REFERENCE: usize = 144;
    /// Offset of `second_side_offset_padding` (`bytes[4]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_OFFSET_PADDING: usize = 155;
    /// Offset of `second_side_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_TAPER_REFERENCE: usize = 159;
    /// Offset of `second_side_taper_padding` (`bytes[5]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_TAPER_PADDING: usize = 170;
    /// Offset of `profile_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT: usize = 175;
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 179;
    /// Offset of `profile_group_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_PADDING: usize = 190;
    /// Offset of `body_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_GROUP_COUNT: usize = 198;
    /// Offset of `body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_GROUP_REFERENCE: usize = 202;
    /// Offset of `body_group_guid_prefix` (`bytes[75]`). Spec §3.1.
    pub(crate) const BODY_GROUP_GUID_PREFIX: usize = 213;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 288;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 292;
}

/// Byte offsets for the `legacy_class_330_blind_cut_extrude_frame` record.
///
/// Spec §3.1. Record length 438 B.
pub(crate) mod legacy_class_330_blind_cut_extrude_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 438;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 102;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 106;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 248;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0007;
}

/// Byte offsets for the `shifted_reference_aware_extrude_class_323_tail` record.
///
/// Spec §3.1. Record length 288 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The class-specific tail moves the trailing-reference count and marked reference to +190 and +194, leaves zero padding at +205..+212, and keeps the 36-code-unit GUID prefix at +213.
/// ```
pub(crate) mod shifted_reference_aware_extrude_class_323_tail {
    /// Offset of `trailing_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE_COUNT: usize = 190;
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 194;
    /// Offset of `trailing_reference_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE_PADDING: usize = 205;
}

/// Byte offsets for the `shifted_reference_aware_extrude_class_323_symmetric_prefix` record.
///
/// Spec §3.1. Record length 276 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. This class-specific prefix stores both symmetric-through-all extent discriminators before the grouped-reference tail and ends at the u32 reference count.
/// ```
pub(crate) mod shifted_reference_aware_extrude_class_323_symmetric_prefix {
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 116;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `first_side_padding` (`bytes[9]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_PADDING: usize = 120;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 129;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `second_side_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_PADDING: usize = 133;
    /// Offset of `symmetric_extent_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SYMMETRIC_EXTENT_REFERENCE: usize = 139;
    /// Offset of `symmetric_extent_padding` (`bytes[5]`). Spec §3.1.
    pub(crate) const SYMMETRIC_EXTENT_PADDING: usize = 150;
    /// Offset of `profile_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT: usize = 155;
    /// Stated value of `profile_group_count` (`u32`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 159;
    /// Offset of `profile_group_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_PADDING: usize = 170;
    /// Offset of `trailing_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE_COUNT: usize = 178;
    /// Stated value of `trailing_reference_count` (`u32`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 182;
    /// Offset of `guid_prefix` (`bytes[76]`). Spec §3.1.
    pub(crate) const GUID_PREFIX: usize = 193;
    /// Offset of `reference_count_padding` (`bytes[3]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_COUNT_PADDING: usize = 269;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 272;
}

/// Byte offsets for the `compact_shifted_extrude_prologue` record.
///
/// Spec §3.1. Record length 41 B.
///
/// ```text
/// Offsets are relative to the compact legacy Extrude primary indexed header. The operation fields end at the start-support byte; the one-sided extent lane and ordered reference table follow in the enclosing scope.
/// ```
pub(crate) mod compact_shifted_extrude_prologue {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_RUN_2: usize = 24;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const DIRECTION: usize = 30;
}

/// Byte offsets for the `compact_shifted_extrude_extent_and_table_prefix` record.
///
/// Spec §3.1. Record length 255 B.
///
/// ```text
/// Offsets are relative to the compact legacy Extrude primary indexed header. The one-sided distance and symmetric-distance forms use the two extent values shown here; the ordered reference table begins at the final field.
/// ```
pub(crate) mod compact_shifted_extrude_extent_and_table_prefix {
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 105;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 109;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 251;
}

/// Byte offsets for the `compact_shifted_extrude_mixed_extent_and_table_prefix` record.
///
/// Spec §3.1. Record length 285 B.
///
/// ```text
/// Offsets are relative to the compact legacy Extrude primary indexed header. The mixed two-sided form uses the two extent values shown here; the ordered reference table begins at the final field.
/// ```
pub(crate) mod compact_shifted_extrude_mixed_extent_and_table_prefix {
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 124;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 128;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 281;
}

/// Byte offsets for the `class_296_261_one_sided_to_face_extrude_prefix` record.
///
/// Spec §3.1. Record length 265 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The paired header begins at +440, +462, or +473 for ordered reference counts 7, 9, or 10; the reference-count field is fixed at +261.
/// ```
pub(crate) mod class_296_261_one_sided_to_face_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 30;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 34;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 38;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 39;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 40;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 105;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 257;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 261;
}

/// Byte offsets for the `class_296_261_symmetric_distance_extrude_prefix` record.
///
/// Spec §3.1. Record length 275 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The paired header begins at +450 for ordered reference count 7; the reference-count field is fixed at +271.
/// ```
pub(crate) mod class_296_261_symmetric_distance_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 30;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 34;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 38;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 39;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 40;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 128;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 267;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 271;
}

/// Byte offsets for the `class_296_261_two_sided_to_faces_extrude_prefix` record.
///
/// Spec §3.1. Record length 295 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The paired header begins at +536 for ordered reference count 13; the reference-count field is fixed at +291.
/// ```
pub(crate) mod class_296_261_two_sided_to_faces_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 30;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 34;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 38;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 39;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 40;
    /// Offset of `zero_run_3_after_start` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_START: usize = 41;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 44;
    /// Offset of `reference_slots` (`bytes[47]`). Spec §3.1.
    pub(crate) const REFERENCE_SLOTS: usize = 68;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 115;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 287;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 291;
}

/// Byte offsets for the `class_296_261_legacy_extrude_prefix` record.
///
/// Spec §3.1. Record length 129 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The 515-byte one-sided-to-face and 483-byte one-sided-distance legacy envelopes share this prefix.
/// ```
pub(crate) mod class_296_261_legacy_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Offset of `zero_before_reference` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_REFERENCE: usize = 24;
    /// Offset of `reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const REFERENCE: usize = 25;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 36;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 40;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 44;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 48;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 49;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 50;
    /// Offset of `zero_after_start` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_START: usize = 51;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 54;
    /// Offset of `reference_slots` (`bytes[47]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SLOTS: usize = 78;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 125;
}

/// Byte offsets for the `class_296_261_legacy_one_sided_to_face_tail` record.
///
/// Spec §3.1. Record length 285 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The ordered references, history transition, and paired class-261 header follow this fixed tail; the paired header begins at +515.
/// ```
pub(crate) mod class_296_261_legacy_one_sided_to_face_tail {
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 277;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 281;
}

/// Byte offsets for the `class_296_261_legacy_one_sided_distance_tail` record.
///
/// Spec §3.1. Record length 275 B.
///
/// ```text
/// Offsets are relative to the class-296 primary indexed header. The ordered references, history transition, and paired class-261 header follow this fixed tail; the paired header begins at +483.
/// ```
pub(crate) mod class_296_261_legacy_one_sided_distance_tail {
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 267;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 271;
}

/// Byte offsets for the `legacy_class_415_symmetric_extrude_prefix` record.
///
/// Spec §3.1. Record length 292 B.
///
/// ```text
/// Offsets are relative to the class-415 primary indexed header. The primary/paired frame lengths are 447 B with five ordered references and 469 B with seven; the fixed prefix ends at the ordered reference-count field at offset 288.
/// ```
pub(crate) mod legacy_class_415_symmetric_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Stated value of `prefix_constant` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREFIX_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 24;
    /// Offset of `operation_prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const OPERATION_PREFIX_MARKER: usize = 27;
    /// Stated value of `operation_prefix_marker` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const OPERATION_PREFIX_MARKER_VALUE: u8 = 1;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const OPERATION: usize = 28;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 32;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0003;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 36;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0002;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 40;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 41;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const START_SUPPORT: usize = 42;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PROFILE_NORMAL: usize = 46;
    /// Offset of `reference_slots` (`bytes[47]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SLOTS: usize = 70;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 117;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 130;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0001;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 288;
}

/// Byte offsets for the `legacy_class_415_one_sided_to_face_extrude_prefix` record.
///
/// Spec §3.1. Record length 282 B.
///
/// ```text
/// Offsets are relative to the class-415 primary indexed header. The paired frame begins at 481 B, the ordered reference count is at offset 278, and the fixed prefix ends after that count.
/// ```
pub(crate) mod legacy_class_415_one_sided_to_face_extrude_prefix {
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Stated value of `prefix_constant` (`u32`). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 24;
    /// Offset of `operation_prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const OPERATION_PREFIX_MARKER: usize = 27;
    /// Stated value of `operation_prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const OPERATION_PREFIX_MARKER_VALUE: u8 = 1;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 28;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION: usize = 32;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0001;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FACE_EXTEND: usize = 36;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0001;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const DIRECTION_REVERSED: usize = 40;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const GEOMETRY_KIND: usize = 41;
    /// Offset of `zero_run_3_after_start` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_AFTER_START: usize = 43;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 46;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 107;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0002;
    /// Offset of `first_side_offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_OFFSET_REFERENCE: usize = 111;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 278;
}

/// Byte offsets for the `legacy_class_415_one_sided_distance_extrude_prefix` record.
///
/// Spec §3.1. Record length 272 B.
///
/// ```text
/// Offsets are relative to the class-415 primary indexed header. The paired frame begins at 449 B, the ordered reference count is at offset 268, and the fixed prefix ends after that count.
/// ```
pub(crate) mod legacy_class_415_one_sided_distance_extrude_prefix {
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0002;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 107;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 264;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 268;
}

/// Byte offsets for the `shifted_extrude_offset_profile_extent_lane` record.
///
/// Spec §3.1. Record length 134 B.
///
/// ```text
/// Offsets are relative to the shifted Extrude primary indexed header. The lane ends before the remaining scope envelope.
/// ```
pub(crate) mod shifted_extrude_offset_profile_extent_lane {
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 116;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 130;
}

/// Byte offsets for the `shifted_extrude_five_slot_extent_lane` record.
///
/// Spec §3.1. Record length 144 B.
///
/// ```text
/// Offsets are relative to the shifted Extrude primary indexed header. The lane follows seven nullable reference slots of which five are present, and ends before the remaining scope envelope.
/// ```
pub(crate) mod shifted_extrude_five_slot_extent_lane {
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 126;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 140;
}

/// Byte offsets for the `shifted_extrude_offset_283_two_sided_tail` record.
///
/// Spec §3.1. Record length 204 B.
///
/// ```text
/// Offsets are relative to the shifted Extrude primary indexed header. The tail ends immediately before the following LP-UTF16 GUID field.
/// ```
pub(crate) mod shifted_extrude_offset_283_two_sided_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 204;
    /// Offset of `first_parameter_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_PARAMETER_REFERENCE: usize = 139;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 166;
    /// Offset of `second_parameter_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_PARAMETER_REFERENCE: usize = 170;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 181;
    /// Offset of `trailing_entity_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_ENTITY_REFERENCE: usize = 185;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 196;
}

/// Byte offsets for the `thread_compact_hole_owners_prefix` record.
///
/// Spec §3.1. Record length 38 B.
///
/// ```text
/// Relative to the primary Thread indexed header. The LP-UTF16 thread class units start at offset 38, and the designation follows the class.
/// ```
pub(crate) mod thread_compact_hole_owners_prefix {
    /// Offset of `prefix_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_WORD: usize = 29;
    /// Offset of `side` (`u8`). Spec §3.1.
    pub(crate) const SIDE: usize = 33;
}

/// Byte offsets for the `marked_thread_hole_companion_flags` record.
///
/// Spec §3.1. Record length 3 B.
///
/// ```text
/// Offsets are relative to the flags field of the 88-byte Thread companion tail, at tail offset 62.
/// ```
pub(crate) mod marked_thread_hole_companion_flags {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `suppression_flag` (`u8`). Spec §3.1.
    pub(crate) const SUPPRESSION_FLAG: usize = 1;
    /// Stated value of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO_VALUE: u8 = 0;
}

/// Byte offsets for the `thread_hole_companion_tail` record.
///
/// Spec §3.1. Record length 88 B.
///
/// ```text
/// Relative to the end of the LP-UTF16 Thread kind.
/// ```
pub(crate) mod thread_hole_companion_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 88;
    /// Offset of `zero_prefix` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 4;
    /// Offset of `first_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_COMPANION: usize = 19;
    /// Offset of `null_reference` (`u8`). Spec §3.1.
    pub(crate) const NULL_REFERENCE: usize = 30;
    /// Offset of `previous_history_state` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE: usize = 31;
    /// Offset of `evaluation_duration` (`f64`, little-endian). Spec §3.1.
    pub(crate) const EVALUATION_DURATION: usize = 39;
    /// Offset of `second_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION: usize = 51;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 62;
    /// Offset of `third_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const THIRD_COMPANION: usize = 65;
    /// Offset of `hole` (`bytes[11]`). Spec §3.1.
    pub(crate) const HOLE: usize = 76;
    /// Offset of `zero_suffix` (`u8`). Spec §3.1.
    pub(crate) const ZERO_SUFFIX: usize = 87;
}

/// Byte offsets for the `thread_standard_scope_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// Direct-prefix offsets are relative to the primary Thread indexed header. The LP-UTF16 thread class units start at offset 34, and the three LP-UTF16 fields follow the class.
/// ```
pub(crate) mod thread_standard_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 34;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `fixed_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const FIXED_SCALAR: usize = 21;
    /// Offset of `side` (`u8`). Spec §3.1.
    pub(crate) const SIDE: usize = 29;
}

/// Byte offsets for the `thread_owner_marked_scope_prefix` record.
///
/// Spec §3.1. Record length 38 B.
///
/// ```text
/// Offsets are relative to the primary Thread indexed header. The LP-UTF16 thread class units start at offset 38, and the three LP-UTF16 fields follow the class.
/// ```
pub(crate) mod thread_owner_marked_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `owner_marker` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 20;
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 24;
    /// Offset of `fixed_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const FIXED_SCALAR: usize = 25;
    /// Offset of `side` (`u8`). Spec §3.1.
    pub(crate) const SIDE: usize = 33;
}

/// Byte offsets for the `thread_standard_construction_tail` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod thread_standard_construction_tail {
    /// Offset of `major_diameter` (`f64`, little-endian). Spec §3.1.
    pub(crate) const MAJOR_DIAMETER: usize = 5;
    /// Offset of `minor_diameter` (`f64`, little-endian). Spec §3.1.
    pub(crate) const MINOR_DIAMETER: usize = 13;
    /// Offset of `modeled_flag` (`u8`). Spec §3.1.
    pub(crate) const MODELED_FLAG: usize = 21;
    /// Offset of `pitch` (`f64`, little-endian). Spec §3.1.
    pub(crate) const PITCH: usize = 22;
    /// Offset of `pitch_diameter` (`f64`, little-endian). Spec §3.1.
    pub(crate) const PITCH_DIAMETER: usize = 30;
    /// Offset of `standard_trailer` (`bytes[2]`). Spec §3.1.
    pub(crate) const STANDARD_TRAILER: usize = 38;
}

/// Byte offsets for the `thread_compact_construction_tail` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod thread_compact_construction_tail {
    /// Offset of `compact_trailer` (`bytes[4]`). Spec §3.1.
    pub(crate) const COMPACT_TRAILER: usize = 38;
}

/// Byte offsets for the `thread_standard_legacy_construction_tail` record.
///
/// Spec §3.1. Record length 42 B.
///
/// ```text
/// Offsets are relative to the first byte after the third LP-UTF16 string. This tail keeps the standard one-group reference table, the compact scalar lanes, and the counted face-group trailer.
/// ```
pub(crate) mod thread_standard_legacy_construction_tail {
    /// Offset of `counted_trailer` (`bytes[4]`). Spec §3.1.
    pub(crate) const COUNTED_TRAILER: usize = 38;
}

/// Byte offsets for the `thread_compact_legacy_construction_tail` record.
///
/// Spec §3.1. Record length 42 B.
///
/// ```text
/// Offsets are relative to the first byte after the third LP-UTF16 string. This tail keeps the compact paired reference table, the compact scalar lanes, and the counted face-group trailer.
/// ```
pub(crate) mod thread_compact_legacy_construction_tail {
    /// Offset of `counted_trailer` (`bytes[4]`). Spec §3.1.
    pub(crate) const COUNTED_TRAILER: usize = 38;
}

/// Byte offsets for the `edge_flange_fixed_operation_section` record.
///
/// Spec §3.1. Record length 79 B.
///
/// ```text
/// Offsets are relative to the section base `85 + S`, where `S` is the header shift. The section runs from the bend-position discriminator through the sheet-thickness copy; the result-record run and the two closing group references follow it at variable offsets.
/// ```
pub(crate) mod edge_flange_fixed_operation_section {
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 4;
    /// Offset of `edge_wrapper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_REFERENCE: usize = 8;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 19;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 30;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 34;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 45;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 71;
}

/// Byte offsets for the `edge_flange_legacy_single_edge_fixed_operation` record.
///
/// Spec §3.1. Record length 218 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The class-325/class-258 and class-334/class-257 forms have a 494-byte primary frame; the fixed operation fields close at the marked role-0x08 group reference.
/// ```
pub(crate) mod edge_flange_legacy_single_edge_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 76;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 80;
    /// Offset of `edge_wrapper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_REFERENCE: usize = 84;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 95;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 106;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 110;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 121;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 138;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 146;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 150;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 161;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 180;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 184;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 207;
}

/// Byte offsets for the `edge_flange_multi_edge_fixed_operation` record.
///
/// Spec §3.1. Record length 271 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The fixed operation fields close at the second marked role-0x08 group reference; the paired header follows the 591-byte primary frame.
/// ```
pub(crate) mod edge_flange_multi_edge_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 92;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 96;
    /// Offset of `edge_wrapper_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_ONE_REFERENCE: usize = 100;
    /// Offset of `edge_wrapper_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_TWO_REFERENCE: usize = 111;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 122;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 133;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 137;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 148;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SIDE: usize = 159;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 165;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 173;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 177;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 188;
    /// Offset of `result_two_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_TWO_REFERENCE: usize = 192;
    /// Offset of `result_two_trailer` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_TWO_TRAILER: usize = 203;
    /// Offset of `result_three_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_THREE_REFERENCE: usize = 207;
    /// Offset of `result_three_trailer` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_THREE_TRAILER: usize = 218;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 222;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 226;
    /// Offset of `edge_group_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_ONE_REFERENCE: usize = 249;
    /// Offset of `edge_group_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_TWO_REFERENCE: usize = 260;
}

/// Byte offsets for the `edge_flange_class325_334_two_sided_per_edge_fixed_operation` record.
///
/// Spec §3.1. Record length 305 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The fixed operation fields close at the second marked role-0x08 group reference; the paired header follows the 669-byte primary frame.
/// ```
pub(crate) mod edge_flange_class325_334_two_sided_per_edge_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 96;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 100;
    /// Offset of `edge_wrapper_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_ONE_REFERENCE: usize = 104;
    /// Offset of `edge_wrapper_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_TWO_REFERENCE: usize = 115;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 126;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 137;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 141;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 152;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SIDE: usize = 163;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 169;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 177;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 181;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 192;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 256;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 260;
    /// Offset of `edge_group_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_ONE_REFERENCE: usize = 283;
    /// Offset of `edge_group_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_TWO_REFERENCE: usize = 294;
}

/// Byte offsets for the `edge_flange_class286_two_sided_per_edge_fixed_operation` record.
///
/// Spec §3.1. Record length 305 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The fixed operation fields close at the second marked role-0x08 group reference; the paired header follows the 801-byte primary frame.
/// ```
pub(crate) mod edge_flange_class286_two_sided_per_edge_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 96;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 100;
    /// Offset of `edge_wrapper_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_ONE_REFERENCE: usize = 104;
    /// Offset of `edge_wrapper_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_TWO_REFERENCE: usize = 115;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 126;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 137;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 141;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 152;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SIDE: usize = 163;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 169;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 177;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 181;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 192;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 256;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 260;
    /// Offset of `edge_group_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_ONE_REFERENCE: usize = 283;
    /// Offset of `edge_group_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_TWO_REFERENCE: usize = 294;
}

/// Byte offsets for the `edge_flange_class364_per_edge_width_fixed_operation` record.
///
/// Spec §3.1. Record length 301 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The fixed operation fields close at the second marked role-0x08 group reference; the paired header follows the 643-byte primary frame.
/// ```
pub(crate) mod edge_flange_class364_per_edge_width_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 92;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 96;
    /// Offset of `edge_wrapper_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_ONE_REFERENCE: usize = 100;
    /// Offset of `edge_wrapper_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_TWO_REFERENCE: usize = 111;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 122;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 133;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 137;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 148;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SIDE: usize = 159;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 165;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 173;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 177;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 188;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 252;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 256;
    /// Offset of `edge_group_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_ONE_REFERENCE: usize = 279;
    /// Offset of `edge_group_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_TWO_REFERENCE: usize = 290;
}

/// Byte offsets for the `edge_flange_class286_single_edge_fixed_operation` record.
///
/// Spec §3.1. Record length 207 B.
///
/// ```text
/// Offsets are relative to the primary scope header. The fixed operation fields close at the marked role-0x08 group reference; the paired header follows the 483-byte primary frame.
/// ```
pub(crate) mod edge_flange_class286_single_edge_fixed_operation {
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const BEND_POSITION: usize = 80;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const EDGE_COUNT: usize = 84;
    /// Offset of `edge_wrapper_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const EDGE_WRAPPER_REFERENCE: usize = 88;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const SETTINGS_REFERENCE: usize = 99;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const HEIGHT_DATUM: usize = 110;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 114;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 125;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_SIDE: usize = 136;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const THICKNESS_COPY: usize = 142;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_COUNT: usize = 150;
    /// Offset of `result_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_REFERENCE: usize = 154;
    /// Offset of `result_trailer` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_TRAILER: usize = 165;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_SEPARATOR: usize = 169;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 173;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 196;
}

/// Byte offsets for the `edge_flange_to_object_fixed_operation_section` record.
///
/// Spec §3.1. Record length 181 B.
///
/// ```text
/// Offsets are relative to the section base `85 + S`. This single-edge form closes at the marked role-`0x08` group reference; the paired header follows at `576 + S`.
/// ```
pub(crate) mod edge_flange_to_object_fixed_operation_section {
    /// Offset of `target_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TARGET_GROUP_REFERENCE: usize = 94;
    /// Offset of `target_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TARGET_REFERENCE_COUNT: usize = 105;
    /// Offset of `inserted_reference_one` (`bytes[11]`). Spec §3.1.
    pub(crate) const INSERTED_REFERENCE_ONE: usize = 109;
    /// Offset of `inserted_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INSERTED_REFERENCE_COUNT: usize = 120;
    /// Offset of `inserted_reference_two` (`bytes[11]`). Spec §3.1.
    pub(crate) const INSERTED_REFERENCE_TWO: usize = 124;
    /// Offset of `aggregate_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const AGGREGATE_REFERENCE_COUNT: usize = 139;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 143;
    /// Offset of `edge_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_REFERENCE_COUNT: usize = 166;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 170;
}

/// Byte offsets for the `hem_operation_tail` record.
///
/// Spec §3.1. Record length 23 B.
///
/// ```text
/// Offsets are relative to the form word, which follows the five nullable owner references. Version 7 inserts a u32 control code after the thickness copy and shifts the later fields by four bytes.
/// ```
pub(crate) mod hem_operation_tail {
    /// Offset of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO: usize = 4;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 5;
    /// Offset of `extent_zero` (`bytes[6]`). Spec §3.1.
    pub(crate) const EXTENT_ZERO: usize = 13;
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 19;
}

/// Byte offsets for the `move_face_marker_zero_prologue` record.
///
/// Spec §3.1. Record length 131 B.
pub(crate) mod move_face_marker_zero_prologue {
    /// Offset of `prefix_fields` (`bytes[9]`). Spec §3.1.
    pub(crate) const PREFIX_FIELDS: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 0;
    /// Offset of `transform_flag` (`u8`). Spec §3.1.
    pub(crate) const TRANSFORM_FLAG: usize = 21;
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 22;
    /// Offset of `reference_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_FLAG: usize = 33;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 37;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 127;
}

/// Byte offsets for the `move_face_marker_one_prologue` record.
///
/// Spec §3.1. Record length 135 B.
pub(crate) mod move_face_marker_one_prologue {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `transform_flag` (`u8`). Spec §3.1.
    pub(crate) const TRANSFORM_FLAG: usize = 25;
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 26;
    /// Offset of `reference_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_FLAG: usize = 37;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 41;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 131;
}

/// Byte offsets for the `move_face_typed_marker_zero_prologue` record.
///
/// Spec §3.1. Record length 211 B.
pub(crate) mod move_face_typed_marker_zero_prologue {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 0;
    /// Offset of `transform_flag` (`u8`). Spec §3.1.
    pub(crate) const TRANSFORM_FLAG: usize = 21;
    /// Offset of `transform_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 22;
    /// Offset of `reference_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_FLAG: usize = 73;
    /// Offset of `group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 77;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 207;
}

/// Byte offsets for the `move_face_typed_marker_one_prologue` record.
///
/// Spec §3.1. Record length 215 B.
pub(crate) mod move_face_typed_marker_one_prologue {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `transform_flag` (`u8`). Spec §3.1.
    pub(crate) const TRANSFORM_FLAG: usize = 25;
    /// Offset of `transform_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 26;
    /// Offset of `reference_flag` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_FLAG: usize = 77;
    /// Offset of `group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 81;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 211;
}

/// Byte offsets for the `move_marked_transform_prologue` record.
///
/// Spec §3.1. Record length 47 B.
///
/// ```text
/// Offsets are relative to the Move scope's primary indexed header. The marked reference at offset 21 selects the transform record whatever its class tag and frame length.
/// ```
pub(crate) mod move_marked_transform_prologue {
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 21;
}

/// Byte offsets for the `move_transform_frame_253` record.
///
/// Spec §3.1. Record length 253 B.
pub(crate) mod move_transform_frame_253 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 253;
    /// Offset of `form` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 43;
}

/// Byte offsets for the `move_transform_frame_254` record.
///
/// Spec §3.1. Record length 254 B.
pub(crate) mod move_transform_frame_254 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 254;
}

/// Byte offsets for the `move_transform_frame_273` record.
///
/// Spec §3.1. Record length 273 B.
pub(crate) mod move_transform_frame_273 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 273;
}

/// Byte offsets for the `move_transform_frame_274` record.
///
/// Spec §3.1. Record length 274 B.
pub(crate) mod move_transform_frame_274 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 274;
}

/// Byte offsets for the `move_transform_frame_283` record.
///
/// Spec §3.1. Record length 283 B.
pub(crate) mod move_transform_frame_283 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 283;
}

/// Byte offsets for the `move_transform_frame_284` record.
///
/// Spec §3.1. Record length 284 B.
pub(crate) mod move_transform_frame_284 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 284;
}

/// Byte offsets for the `move_transform_frame_293` record.
///
/// Spec §3.1. Record length 293 B.
pub(crate) mod move_transform_frame_293 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 293;
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 31;
    /// Offset of `form` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 83;
}

/// Byte offsets for the `move_transform_v3_frame_256` record.
///
/// Spec §3.1. Record length 256 B.
pub(crate) mod move_transform_v3_frame_256 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 256;
}

/// Byte offsets for the `move_transform_v3_frame_276` record.
///
/// Spec §3.1. Record length 276 B.
pub(crate) mod move_transform_v3_frame_276 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 276;
}

/// Byte offsets for the `move_transform_v3_frame_286` record.
///
/// Spec §3.1. Record length 286 B.
pub(crate) mod move_transform_v3_frame_286 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 286;
}

/// Byte offsets for the `move_transform_v3_frame_296` record.
///
/// Spec §3.1. Record length 296 B.
pub(crate) mod move_transform_v3_frame_296 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 296;
}

/// Byte offsets for the `modify_marker_zero_prologue` record.
///
/// Spec §3.1. Record length 47 B.
pub(crate) mod modify_marker_zero_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 0;
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 21;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 32;
    /// Offset of `first_body_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_BODY_GROUP: usize = 36;
}

/// Byte offsets for the `modify_marker_one_prologue` record.
///
/// Spec §3.1. Record length 51 B.
pub(crate) mod modify_marker_one_prologue {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 25;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 36;
    /// Offset of `first_body_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_BODY_GROUP: usize = 40;
}

/// Byte offsets for the `operand_status_record_prefix` record.
///
/// Spec §3.1. Record length 21 B.
pub(crate) mod operand_status_record_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_block` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_BLOCK: usize = 20;
}

/// Byte offsets for the `component_insert_identity_scope_compact` record.
///
/// Spec §3.1. Record length 261 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The paired indexed header begins at offset 261 for every admitted class pair.
/// ```
pub(crate) mod component_insert_identity_scope_compact {
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 25;
    /// Offset of `relation_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_RECORD_INDEX: usize = 38;
    /// Offset of `identity_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const IDENTITY_MARKERS: usize = 48;
    /// Offset of `opaque_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_CODE_UNIT_COUNT: usize = 50;
    /// Offset of `opaque_utf16_payload` (`bytes[72]`). Spec §3.1.
    pub(crate) const OPAQUE_UTF16_PAYLOAD: usize = 54;
}

/// Byte offsets for the `component_insert_identity_scope_shifted_prefix` record.
///
/// Spec §3.1. Record length 122 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The 256-, 257- and 267-byte identity forms share this prefix. The generation-specific scope tail begins at offset 122.
/// ```
pub(crate) mod component_insert_identity_scope_shifted_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 122;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 21;
    /// Offset of `relation_marker` (`u8`). Spec §3.1.
    pub(crate) const RELATION_MARKER: usize = 33;
    /// Offset of `relation_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_RECORD_INDEX: usize = 34;
    /// Offset of `identity_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const IDENTITY_MARKERS: usize = 44;
    /// Offset of `null_guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NULL_GUID_CODE_UNIT_COUNT: usize = 46;
}

/// Byte offsets for the `component_insert_matrix_scope_414_264_prefix` record.
///
/// Spec §3.1. Record length 254 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The 261-byte identity tail resumes at offset 254 after its 128-byte shift.
/// ```
pub(crate) mod component_insert_matrix_scope_414_264_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 254;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 25;
    /// Offset of `relation_marker` (`u8`). Spec §3.1.
    pub(crate) const RELATION_MARKER: usize = 37;
    /// Offset of `relation_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_RECORD_INDEX: usize = 38;
    /// Offset of `matrix_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const MATRIX_MARKERS: usize = 48;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 50;
    /// Offset of `null_guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NULL_GUID_CODE_UNIT_COUNT: usize = 178;
}

/// Byte offsets for the `component_insert_relation_345_57` record.
///
/// Spec §3.1. Record length 57 B.
///
/// ```text
/// Offsets are relative to the primary class-345 indexed header. The paired class-258 header begins at offset 57.
/// ```
pub(crate) mod component_insert_relation_345_57 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 57;
    /// Offset of `indexed_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const INDEXED_HEADER: usize = 0;
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 21;
    /// Stated value of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER_VALUE: u8 = 1;
    /// Offset of `first_carrier_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_CARRIER_RECORD_INDEX: usize = 22;
    /// Offset of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER: usize = 34;
    /// Stated value of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER_VALUE: u8 = 1;
    /// Offset of `second_child_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_CHILD_RECORD_INDEX: usize = 35;
    /// Offset of `scope_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_MARKER: usize = 46;
    /// Stated value of `scope_marker` (`u8`). Spec §3.1.
    pub(crate) const SCOPE_MARKER_VALUE: u8 = 1;
    /// Offset of `scope_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SCOPE_RECORD_INDEX: usize = 47;
}

/// Byte offsets for the `component_insert_relation_child_393_58` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the primary class-393 indexed header. The paired header begins at offset 58.
/// ```
pub(crate) mod component_insert_relation_child_393_58 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 58;
    /// Offset of `relation_marker` (`u8`). Spec §3.1.
    pub(crate) const RELATION_MARKER: usize = 31;
    /// Stated value of `relation_marker` (`u8`). Spec §3.1.
    pub(crate) const RELATION_MARKER_VALUE: u8 = 1;
    /// Offset of `relation_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_RECORD_INDEX: usize = 32;
    /// Offset of `opaque_token` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_TOKEN: usize = 42;
}

/// Byte offsets for the `component_insert_scope_283_262_257` record.
///
/// Spec §3.1. Record length 257 B.
///
/// ```text
/// Offsets are relative to the primary class-283 indexed header. The paired class-262 indexed header begins at offset 257. The final fixed tail contains generation state bytes between the typed lanes and the paired header.
/// ```
pub(crate) mod component_insert_scope_283_262_257 {
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 125;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 129;
    /// Offset of `reference_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_RECORD_INDEX: usize = 130;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 180;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 211;
}

/// Byte offsets for the `component_insert_scope_283_262_385` record.
///
/// Spec §3.1. Record length 385 B.
///
/// ```text
/// Offsets are relative to the primary class-283 indexed header. The paired class-262 indexed header begins at offset 385. The final fixed tail contains generation state bytes between the typed lanes and the paired header.
/// ```
pub(crate) mod component_insert_scope_283_262_385 {
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 21;
    /// Offset of `relation_marker` (`u8`). Spec §3.1.
    pub(crate) const RELATION_MARKER: usize = 33;
    /// Offset of `relation_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RELATION_RECORD_INDEX: usize = 34;
    /// Offset of `transform_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const TRANSFORM_MARKERS: usize = 44;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 46;
    /// Offset of `null_guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NULL_GUID_CODE_UNIT_COUNT: usize = 174;
    /// Offset of `zero_after_null_guid` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_NULL_GUID: usize = 250;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 253;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 257;
    /// Offset of `reference_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_RECORD_INDEX: usize = 258;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 308;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 339;
}

/// Byte offsets for the `component_insert_carrier_334_prefix` record.
///
/// Spec §3.1.
///
/// ```text
/// This size-less byte record describes the fixed carrier prefix through the first direct role code unit. The direct role, discriminator tail, and following identity are variable-length suffix fields.
/// ```
pub(crate) mod component_insert_carrier_334_prefix {
    /// Offset of `component_identity` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPONENT_IDENTITY: usize = 38;
    /// Offset of `neutron_role` (`u16`, little-endian). Spec §3.1.
    pub(crate) const NEUTRON_ROLE: usize = 159;
}

/// Byte offsets for the `component_insert_grouped_identity_carrier` record.
///
/// Spec §3.1. Record length 695 B.
///
/// ```text
/// Offsets are relative to the primary class-380, class-382, or compact class-369 grouped identity carrier header. The relation header begins at offset 695. Every GUID field has 36 code units or ASCII bytes.
/// ```
pub(crate) mod component_insert_grouped_identity_carrier {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 695;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 25;
    /// Offset of `first_component_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const FIRST_COMPONENT_GUID: usize = 38;
}

/// Byte offsets for the `new_component_group_prefix` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// The prefix ends after the flag; the row list follows.
/// ```
pub(crate) mod new_component_group_prefix {
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
}

/// Byte offsets for the `canvas_geometry_prefix` record.
///
/// Spec §3.1. Record length 217 B.
pub(crate) mod canvas_geometry_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 217;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 26;
    /// Offset of `plane_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 58;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 69;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 146;
    /// Offset of `component_reference` (`bytes[12]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 157;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 169;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 180;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 181;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 213;
}

/// Byte offsets for the `placement_indexed_prefix` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Class members follow this 21-byte prefix. Version 4 admits marked and unmarked matrix forms.
/// ```
pub(crate) mod placement_indexed_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
}

/// Byte offsets for the `surface_ruled_scope_header` record.
///
/// Spec §Assembly operands. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod surface_ruled_scope_header {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run` (`bytes[9]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `property_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_FLAG: usize = 20;
}

/// Byte offsets for the `surface_ruled_controls` record.
///
/// Spec §Assembly operands. Record length 29 B.
///
/// ```text
/// Offsets are relative to the end of the SurfaceRuled scope header.
/// ```
pub(crate) mod surface_ruled_controls {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 29;
    /// Offset of `alternate_face` (`u8`). Spec §Assembly operands.
    pub(crate) const ALTERNATE_FACE: usize = 0;
    /// Offset of `mitered_corner` (`u8`). Spec §Assembly operands.
    pub(crate) const MITERED_CORNER: usize = 1;
    /// Offset of `zero_byte` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_BYTE: usize = 2;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 3;
    /// Offset of `distance_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const DISTANCE_OWNER_REFERENCE: usize = 14;
    /// Offset of `ruled_type` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const RULED_TYPE: usize = 25;
}

/// Byte offsets for the `surface_extend_scope_prologue` record.
///
/// Spec §3.1. Record length 44 B.
pub(crate) mod surface_extend_scope_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `prologue_marker` (`u8`). Spec §3.1.
    pub(crate) const PROLOGUE_MARKER: usize = 20;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 21;
    /// Offset of `extension_method` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENSION_METHOD: usize = 29;
    /// Offset of `distance_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const DISTANCE_REFERENCE: usize = 33;
}

/// Byte offsets for the `surface_extend_short_prologue` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod surface_extend_short_prologue {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `extension_method` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENSION_METHOD: usize = 25;
    /// Offset of `distance_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const DISTANCE_REFERENCE: usize = 29;
}

/// Byte offsets for the `surface_untrim_prologue` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod surface_untrim_prologue {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `loop_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LOOP_GROUP_COUNT: usize = 21;
}

/// Byte offsets for the `surface_patch_boundary_settings_prefix` record.
///
/// Spec §3.1. Record length 38 B.
///
/// ```text
/// Offsets are relative to the settings record's primary header R. The marked model reference begins at 38 and has a variable GUID carrier.
/// ```
pub(crate) mod surface_patch_boundary_settings_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `prologue` (`bytes[2]`). Spec §3.1.
    pub(crate) const PROLOGUE: usize = 19;
    /// Offset of `is_seed_selection` (`u8`). Spec §3.1.
    pub(crate) const IS_SEED_SELECTION: usize = 21;
    /// Offset of `continuity` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONTINUITY: usize = 22;
    /// Offset of `side_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SIDE_ORDINAL: usize = 26;
    /// Offset of `raw_weight` (`f64`, little-endian). Spec §3.1.
    pub(crate) const RAW_WEIGHT: usize = 30;
}

/// Byte offsets for the `surface_patch_v7_normal_flip_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Only type version 7 assigns normal reversal to primary-scope offset 31.
/// ```
pub(crate) mod surface_patch_v7_normal_flip_prefix {
    /// Offset of `normal_flip` (`u8`). Spec §3.1.
    pub(crate) const NORMAL_FLIP: usize = 31;
    /// Offset of `following_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FOLLOWING_WORD: usize = 32;
    /// Stated value of `following_word` (`u32`). Spec §3.1.
    pub(crate) const FOLLOWING_WORD_VALUE: u32 = 0x0000_0004;
}

/// Byte offsets for the `surface_patch_v5_compact_selection_frame` record.
///
/// Spec §3.1. Record length 39 B.
///
/// ```text
/// The compact version-5 form has the same selection, interior-list and tool-reference prefixes as the regular version-5 form.
/// ```
pub(crate) mod surface_patch_v5_compact_selection_frame {
    /// Offset of `selection_prefix` (`bytes[12]`). Spec §3.1.
    pub(crate) const SELECTION_PREFIX: usize = 27;
}

/// Byte offsets for the `surface_patch_v5_selection_frame` record.
///
/// Spec §3.1. Record length 43 B.
///
/// ```text
/// Regular version-5 and version-6 forms start the selection prefix at primary-scope offset 31. Version 7 starts it at the following word of surface_patch_v7_normal_flip_prefix.
/// ```
pub(crate) mod surface_patch_v5_selection_frame {
    /// Offset of `selection_prefix` (`bytes[12]`). Spec §3.1.
    pub(crate) const SELECTION_PREFIX: usize = 31;
}

/// Byte offsets for the `surface_patch_selection_prefix` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// Offsets are relative to P + Q. The settings references follow at offset 12.
/// ```
pub(crate) mod surface_patch_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `leading_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LEADING_WORD: usize = 0;
    /// Stated value of `leading_word` (`u32`). Spec §3.1.
    pub(crate) const LEADING_WORD_VALUE: u32 = 0x0000_0004;
    /// Offset of `selection_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SELECTION_WORD: usize = 4;
    /// Stated value of `selection_word` (`u32`). Spec §3.1.
    pub(crate) const SELECTION_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `settings_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SETTINGS_COUNT: usize = 8;
}

/// Byte offsets for the `surface_patch_v5_interior_list_prefix` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// Offsets are relative to the end of the last settings reference. The interior references follow at offset 12.
/// ```
pub(crate) mod surface_patch_v5_interior_list_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
    /// Offset of `interior_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INTERIOR_COUNT: usize = 8;
}

/// Byte offsets for the `surface_patch_v6_interior_list_prefix` record.
///
/// Spec §3.1. Record length 16 B.
///
/// ```text
/// Type versions 6 and 7. Offsets are relative to the end of the last settings reference. The interior references follow at offset 16.
/// ```
pub(crate) mod surface_patch_v6_interior_list_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 16;
    /// Offset of `zero_run` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
    /// Offset of `interior_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INTERIOR_COUNT: usize = 12;
}

/// Byte offsets for the `surface_patch_v5_tool_reference_prefix` record.
///
/// Spec §3.1. Record length 4 B.
///
/// ```text
/// Offsets are relative to the end of the last interior reference. The tool-body reference follows at offset 4.
/// ```
pub(crate) mod surface_patch_v5_tool_reference_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 4;
    /// Offset of `zero_run` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
}

/// Byte offsets for the `surface_patch_v6_tool_reference_prefix` record.
///
/// Spec §3.1. Record length 8 B.
///
/// ```text
/// Type versions 6 and 7. Offsets are relative to the end of the last interior reference. The tool-body reference follows at offset 8.
/// ```
pub(crate) mod surface_patch_v6_tool_reference_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 0;
}

/// Byte offsets for the `hem_common_controls` record.
///
/// Spec §3.1. Record length 41 B.
///
/// ```text
/// Offsets are relative to C = 85 + S, shared by every Hem form.
/// ```
pub(crate) mod hem_common_controls {
    /// Offset of `legacy_references` (`bytes[2]`). Spec §3.1.
    pub(crate) const LEGACY_REFERENCES: usize = 34;
    /// Offset of `compatibility_four` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COMPATIBILITY_FOUR: usize = 36;
}

/// Byte offsets for the `sheet_metal_settings_prefix` record.
///
/// Spec §3.1. Record length 14 B.
///
/// ```text
/// Offsets are relative to the end of the variable-length primary indexed header. In versions 1 and 2 the optional references follow this prefix. Version 3 stores its optional references between the zero bytes and the mask.
/// ```
pub(crate) mod sheet_metal_settings_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 14;
    /// Offset of `override_mask` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OVERRIDE_MASK: usize = 10;
}

/// Byte offsets for the `component_aggregate_head` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Start of a component aggregate, up to the content of its property block.
/// ```
pub(crate) mod component_aggregate_head {
    /// Offset of `zero` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO: usize = 11;
    /// Stated value of `zero` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_VALUE: [u8; 9] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `property_block` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_BLOCK: usize = 20;
}

/// Byte offsets for the `local_component_occurrence_prefix` record.
///
/// Spec §3.1. Record length 209 B.
///
/// ```text
/// Offsets are relative to the carrier's indexed header. The identity tail or the matrix tail follows at offset 209. This record describes the frame with a 36-code-unit occurrence GUID. A decimal occurrence key of k UTF-16 code units moves every field from offset 196 on by 2(36 - k) bytes toward the frame start.
/// ```
pub(crate) mod local_component_occurrence_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 209;
    /// Offset of `empty_instance_name` (`bytes[8]`). Spec §3.1.
    pub(crate) const EMPTY_INSTANCE_NAME: usize = 11;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 19;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 20;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_reference` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 24;
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_DISCRIMINATOR: usize = 35;
    /// Offset of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR: usize = 39;
    /// Stated value of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR_VALUE: u8 = 0;
    /// Offset of `occurrence_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_ORDINAL: usize = 40;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 44;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 120;
    /// Offset of `component_reference_repeat` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 197;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 208;
}

/// Byte offsets for the `local_component_occurrence_identity_tail` record.
///
/// Spec §3.1. Record length 20 B.
///
/// ```text
/// Offsets are relative to the end of the 209-byte prefix; the identity frame is 229 bytes.
/// ```
pub(crate) mod local_component_occurrence_identity_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 20;
    /// Offset of `instance_name_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INSTANCE_NAME_LENGTH: usize = 0;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 9;
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_entity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_ENTITY: usize = 10;
}

/// Byte offsets for the `local_component_occurrence_matrix_tail` record.
///
/// Spec §3.1. Record length 148 B.
///
/// ```text
/// Offsets are relative to the end of the 209-byte prefix; the matrix frame is 357 bytes.
/// ```
pub(crate) mod local_component_occurrence_matrix_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 148;
    /// Offset of `instance_name_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INSTANCE_NAME_LENGTH: usize = 128;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 137;
    /// Stated value of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER_VALUE: u8 = 1;
    /// Offset of `owner_entity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_ENTITY: usize = 138;
}

/// Byte offsets for the `occurrence_pin_prefix` record.
///
/// Spec §3.1. Record length 33 B.
///
/// ```text
/// Offsets are relative to the pin's indexed header, for extension byte zero. Extension byte one is followed by a zero u32, and each later field then stands four bytes later.
/// ```
pub(crate) mod occurrence_pin_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 21;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `locator_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const LOCATOR_REFERENCE: usize = 22;
}

/// Byte offsets for the `occurrence_pin_locator_tail` record.
///
/// Spec §3.1. Record length 28 B.
///
/// ```text
/// Offsets are relative to 28 bytes before the end of the locator.
/// ```
pub(crate) mod occurrence_pin_locator_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 28;
    /// Offset of `pin_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const PIN_BACKLINK: usize = 0;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const WRAPPER_REFERENCE: usize = 11;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 22;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 26;
}

/// Byte offsets for the `local_component_occurrence_leading_flag_prefix` record.
///
/// Spec §3.1. Record length 51 B.
///
/// ```text
/// Offsets are relative to the carrier's indexed header. A matrix frame stores the matrix at offset 51; the body follows the flag or the matrix.
/// ```
pub(crate) mod local_component_occurrence_leading_flag_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 51;
    /// Offset of `empty_instance_name` (`bytes[8]`). Spec §3.1.
    pub(crate) const EMPTY_INSTANCE_NAME: usize = 11;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 19;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 20;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_reference` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 24;
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_DISCRIMINATOR: usize = 35;
    /// Offset of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER: usize = 39;
    /// Stated value of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER_VALUE: u8 = 1;
    /// Offset of `attribute_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ATTRIBUTE_COUNT: usize = 40;
    /// Stated value of `attribute_count` (`u32`). Spec §3.1.
    pub(crate) const ATTRIBUTE_COUNT_VALUE: u32 = 0x0000_0000;
    /// Offset of `ordinal_prefix` (`u16`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL_PREFIX: usize = 44;
    /// Offset of `occurrence_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_ORDINAL: usize = 46;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 50;
}

/// Byte offsets for the `local_component_occurrence_leading_flag_body` record.
///
/// Spec §3.1. Record length 180 B.
///
/// ```text
/// Offsets are relative to the end of the 51-byte prefix or of the first matrix. The local-placement flag selects the optional matrix after the body; the 20-byte identity tail closes the frame.
/// ```
pub(crate) mod local_component_occurrence_leading_flag_body {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 180;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 0;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 76;
    /// Offset of `record_reference` (`bytes[9]`). Spec §3.1.
    pub(crate) const RECORD_REFERENCE: usize = 152;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 162;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 163;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_reference_repeat` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 168;
    /// Offset of `identity_flag_repeat` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG_REPEAT: usize = 179;
}

/// Byte offsets for the `root_instance_prefix` record.
///
/// Spec §3.1. Record length 45 B.
///
/// ```text
/// Offsets are relative to the root-instance record's indexed header. The record continues after the component-definition reference.
/// ```
pub(crate) mod root_instance_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 45;
    /// Offset of `leading_zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LEADING_ZERO: usize = 11;
    /// Stated value of `leading_zero` (`u32`). Spec §3.1.
    pub(crate) const LEADING_ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `instance_name_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INSTANCE_NAME_LENGTH: usize = 15;
    /// Stated value of `instance_name_length` (`u32`). Spec §3.1.
    pub(crate) const INSTANCE_NAME_LENGTH_VALUE: u32 = 0x0000_000c;
    /// Offset of `instance_name` (`bytes[12]`). Spec §3.1.
    pub(crate) const INSTANCE_NAME: usize = 19;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 31;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 32;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_marker` (`u8`). Spec §3.1.
    pub(crate) const COMPONENT_MARKER: usize = 36;
    /// Stated value of `component_marker` (`u8`). Spec §3.1.
    pub(crate) const COMPONENT_MARKER_VALUE: u8 = 1;
    /// Offset of `component_reference` (`u64`, little-endian). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 37;
}

/// Byte offsets for the `assembly_wide_operand_path_locator` record.
///
/// Spec §Assembly operands.
///
/// ```text
/// This size-less byte record describes the fixed prefix through the optional transform. The scope backlink, wrapper reference, constant 2 and zero tail follow one zero byte after the identity flag or the transform.
/// ```
pub(crate) mod assembly_wide_operand_path_locator {
    /// Offset of `zero_run_28` (`bytes[28]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_28: usize = 11;
    /// Offset of `prefix_word` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREFIX_WORD: usize = 39;
    /// Offset of `zero_run_13` (`bytes[13]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_13: usize = 43;
    /// Offset of `nonzero_record_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const NONZERO_RECORD_REFERENCE: usize = 56;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 67;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 68;
}

/// Byte offsets for the `canvas_scope_tail_98` record.
///
/// Spec §3.1. Record length 98 B.
///
/// ```text
/// Offsets are relative to the end of the LP-UTF16 Canvas kind.
/// ```
pub(crate) mod canvas_scope_tail_98 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 98;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 0;
    /// Offset of `zero_prefix` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 4;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 12;
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `self_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELF_REFERENCE: usize = 16;
    /// Offset of `zero_before_companion` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_COMPANION: usize = 27;
    /// Offset of `first_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_COMPANION: usize = 30;
    /// Offset of `zero_before_history` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_HISTORY: usize = 41;
    /// Stated value of `zero_before_history` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_HISTORY_VALUE: u8 = 0;
    /// Offset of `history_state` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE: usize = 42;
    /// Stated value of `history_state` (`u32`). Spec §3.1.
    pub(crate) const HISTORY_STATE_VALUE: u32 = 0xffff_ffff;
    /// Offset of `epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EPOCH: usize = 46;
    /// Offset of `duration` (`f64`, little-endian). Spec §3.1.
    pub(crate) const DURATION: usize = 50;
    /// Offset of `repeated_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_EPOCH: usize = 58;
    /// Offset of `second_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION: usize = 62;
    /// Offset of `zero_before_third` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_THIRD: usize = 73;
    /// Offset of `third_companion` (`bytes[11]`). Spec §3.1.
    pub(crate) const THIRD_COMPANION: usize = 75;
    /// Offset of `closing_self_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CLOSING_SELF_REFERENCE: usize = 86;
    /// Offset of `zero_tail` (`u8`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 97;
    /// Stated value of `zero_tail` (`u8`). Spec §3.1.
    pub(crate) const ZERO_TAIL_VALUE: u8 = 0;
}

/// Byte offsets for the `canvas_geometry_legacy_prefix` record.
///
/// Spec §3.1. Record length 214 B.
pub(crate) mod canvas_geometry_legacy_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 214;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 24;
    /// Offset of `plane_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 56;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 67;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 144;
    /// Offset of `component_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 155;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 166;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 177;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 178;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 210;
}

/// Byte offsets for the `canvas_geometry_transitional_prefix` record.
///
/// Spec §3.1. Record length 216 B.
pub(crate) mod canvas_geometry_transitional_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 216;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 25;
    /// Offset of `plane_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 57;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 68;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 145;
    /// Offset of `component_reference` (`bytes[12]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 156;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 168;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 179;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 180;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 212;
}

/// Byte offsets for the `canvas_geometry_extra12_prefix` record.
///
/// Spec §3.1. Record length 229 B.
pub(crate) mod canvas_geometry_extra12_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 229;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 26;
    /// Offset of `plane_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 58;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 81;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 158;
    /// Offset of `component_reference` (`bytes[12]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 169;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 181;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 192;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 193;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 225;
}

/// Byte offsets for the `canvas_geometry_typed_legacy_prefix` record.
///
/// Spec §3.1. Record length 374 B.
pub(crate) mod canvas_geometry_typed_legacy_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 374;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 24;
    /// Offset of `plane_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 56;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 107;
    /// Offset of `scope_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 184;
    /// Offset of `component_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 235;
    /// Offset of `asset_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 286;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 337;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 338;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 370;
}

/// Byte offsets for the `canvas_geometry_typed_transitional_prefix` record.
///
/// Spec §3.1. Record length 376 B.
pub(crate) mod canvas_geometry_typed_transitional_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 376;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 25;
    /// Offset of `plane_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 57;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 108;
    /// Offset of `scope_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 185;
    /// Offset of `component_reference` (`bytes[52]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 236;
    /// Offset of `asset_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 288;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 339;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 340;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 372;
}

/// Byte offsets for the `canvas_geometry_expanded_prefix` record.
///
/// Spec §3.1. Record length 221 B.
pub(crate) mod canvas_geometry_expanded_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 221;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 30;
    /// Offset of `plane_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 62;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 73;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 150;
    /// Offset of `component_reference` (`bytes[12]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 161;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 173;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 184;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 185;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 217;
}

/// Byte offsets for the `canvas_geometry_planeless_prefix` record.
///
/// Spec §3.1. Record length 211 B.
pub(crate) mod canvas_geometry_planeless_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 211;
    /// Offset of `first_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_BOUNDARY: usize = 30;
    /// Offset of `plane_reference` (`u8`). Spec §3.1.
    pub(crate) const PLANE_REFERENCE: usize = 62;
    /// Offset of `geometry_payload` (`bytes[77]`). Spec §3.1.
    pub(crate) const GEOMETRY_PAYLOAD: usize = 63;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 140;
    /// Offset of `component_reference` (`bytes[12]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 151;
    /// Offset of `asset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ASSET_REFERENCE: usize = 163;
    /// Offset of `second_boundary_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY_FLAG: usize = 174;
    /// Offset of `second_boundary` (`f64[4]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_BOUNDARY: usize = 175;
    /// Offset of `label_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LABEL_CODE_UNIT_COUNT: usize = 207;
}

/// Byte offsets for the `canvas_scope_typed_tail` record.
///
/// Spec §3.1. Record length 196 B.
pub(crate) mod canvas_scope_typed_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 196;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 0;
    /// Offset of `zero_prefix` (`bytes[15]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 4;
    /// Offset of `first_companion` (`bytes[51]`). Spec §3.1.
    pub(crate) const FIRST_COMPANION: usize = 19;
    /// Offset of `history_state` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HISTORY_STATE: usize = 70;
    /// Offset of `epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EPOCH: usize = 74;
    /// Offset of `duration` (`f64`, little-endian). Spec §3.1.
    pub(crate) const DURATION: usize = 78;
    /// Offset of `repeated_epoch` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_EPOCH: usize = 86;
    /// Offset of `second_companion` (`bytes[51]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION: usize = 90;
    /// Offset of `zero_before_third` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_THIRD: usize = 141;
    /// Offset of `third_companion` (`bytes[51]`). Spec §3.1.
    pub(crate) const THIRD_COMPANION: usize = 143;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 194;
}

/// Byte offsets for the `reciprocal_hole_tail` record.
///
/// Spec §3.1. Record length 27 B.
///
/// ```text
/// Offsets are relative to the end of the LP-UTF16 Hole kind. The record covers the prefix through the self reference; the later fields move with the member count and the optional further reference.
/// ```
pub(crate) mod reciprocal_hole_tail {
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FEATURE_ORDINAL: usize = 0;
    /// Offset of `zero_prefix` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 4;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 12;
    /// Offset of `self_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELF_REFERENCE: usize = 16;
}

/// Byte offsets for the `marked_reciprocal_hole_tail_end` record.
///
/// Spec §3.1. Record length 26 B.
///
/// ```text
/// Offsets are relative to the marker byte of an unnamed two-member reciprocal Hole tail. The marker follows the second companion reference at tail offset 84, or 94 with the further reference.
/// ```
pub(crate) mod marked_reciprocal_hole_tail_end {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 26;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `second_suppression_flag` (`u8`). Spec §3.1.
    pub(crate) const SECOND_SUPPRESSION_FLAG: usize = 1;
}

/// Byte offsets for the `assembly_compact_wide_scope` record.
///
/// Spec §Assembly operands.
///
/// ```text
/// This size-less byte record describes the fixed operand prefix of the 806-, 850- and 861-byte scopes. Offsets are relative to the scope's primary indexed header; an LP-UTF16 GUID follows each transform.
/// ```
pub(crate) mod assembly_compact_wide_scope {
    /// Offset of `zero_run_11` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `operand_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const OPERAND_FLAG: usize = 21;
    /// Offset of `zero_run_22` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_22: usize = 22;
    /// Offset of `first_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_REFERENCE: usize = 32;
    /// Offset of `first_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_OPERAND_TRANSFORM: usize = 50;
    /// Offset of `second_operand_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_REFERENCE: usize = 254;
    /// Offset of `second_operand_transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_OPERAND_TRANSFORM: usize = 272;
}

/// Byte offsets for the `body_reference_tail_prefix` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod body_reference_tail_prefix {
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 21;
}

/// Byte offsets for the `recipe_selection_v2_prefix` record.
///
/// Spec §3.1. Record length 33 B.
///
/// ```text
/// The typed form of the reference is 51 bytes.
/// ```
pub(crate) mod recipe_selection_v2_prefix {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `flag_byte` (`u8`). Spec §3.1.
    pub(crate) const FLAG_BYTE: usize = 21;
    /// Offset of `nested_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NESTED_REFERENCE: usize = 22;
}

/// Byte offsets for the `recipe_selection_v3_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// The typed form of the reference is 51 bytes.
/// ```
pub(crate) mod recipe_selection_v3_prefix {
    /// Offset of `zero_run` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `flag_byte` (`u8`). Spec §3.1.
    pub(crate) const FLAG_BYTE: usize = 22;
    /// Offset of `nested_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NESTED_REFERENCE: usize = 23;
}

/// Byte offsets for the `body_consumer_browser_node_prefix` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod body_consumer_browser_node_prefix {
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 21;
}

/// Byte offsets for the `body_reference_persistent_pair` record.
///
/// Spec §3.1. Record length 12 B.
pub(crate) mod body_reference_persistent_pair {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `base_feature_local_reference_field` record.
///
/// Spec §3.1. Record length 6 B.
pub(crate) mod base_feature_local_reference_field {
    /// Offset of `cross_document` (`u8`). Spec §3.1.
    pub(crate) const CROSS_DOCUMENT: usize = 0;
    /// Stated value of `cross_document` (`u8`). Spec §3.1.
    pub(crate) const CROSS_DOCUMENT_VALUE: u8 = 0;
    /// Offset of `different_segment` (`u8`). Spec §3.1.
    pub(crate) const DIFFERENT_SEGMENT: usize = 1;
    /// Stated value of `different_segment` (`u8`). Spec §3.1.
    pub(crate) const DIFFERENT_SEGMENT_VALUE: u8 = 0;
}

/// Byte offsets for the `construction_operand_affine_transform_frame` record.
///
/// Spec §3.1. Record length 152 B.
///
/// ```text
/// Offsets are relative to the transform's indexed header. The following active indexed record begins at offset 152 and retains an independent record index.
/// ```
pub(crate) mod construction_operand_affine_transform_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 152;
    /// Offset of `matrix` (`bytes[128]`). Spec §3.1.
    pub(crate) const MATRIX: usize = 22;
    /// Offset of `trailer` (`bytes[2]`). Spec §3.1.
    pub(crate) const TRAILER: usize = 150;
}

/// Byte offsets for the `legacy_occurrence_target_reference` record.
///
/// Spec §1.4. Record length 60 B.
///
/// ```text
/// Offsets are relative to the reference presence marker. The repeated references carry the same entity, source occurrence identity and type GUID.
/// ```
pub(crate) mod legacy_occurrence_target_reference {
    /// Record length in bytes. Spec §1.4.
    #[cfg(test)]
    pub(crate) const LEN: usize = 60;
    /// Offset of `target_entity` (`u64`, little-endian). Spec §1.4.
    #[cfg(test)]
    pub(crate) const TARGET_ENTITY: usize = 1;
    /// Offset of `source_occurrence_identity` (`u64`, little-endian). Spec §1.4.
    #[cfg(test)]
    pub(crate) const SOURCE_OCCURRENCE_IDENTITY: usize = 10;
}

/// Byte offsets for the `local_component_occurrence_attributed_prefix` record.
///
/// Spec §3.1. Record length 44 B.
///
/// ```text
/// Offsets are relative to the indexed header. The typed attribute run begins immediately after this prefix. The path discriminator is independent of the later occurrence ordinal.
/// ```
pub(crate) mod local_component_occurrence_attributed_prefix {
    /// Offset of `empty_instance_name` (`bytes[8]`). Spec §3.1.
    pub(crate) const EMPTY_INSTANCE_NAME: usize = 11;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 19;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 20;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_reference` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 24;
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_DISCRIMINATOR: usize = 35;
    /// Offset of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER: usize = 39;
    /// Stated value of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `local_component_occurrence_unmarked_prefix` record.
///
/// Spec §3.1. Record length 121 B.
///
/// ```text
/// Offsets are relative to the indexed header. The path terminator replaces the attribute run, and the one-byte ordinal prefix follows it.
/// ```
pub(crate) mod local_component_occurrence_unmarked_prefix {
    /// Offset of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR: usize = 39;
    /// Stated value of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR_VALUE: u8 = 0;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 45;
}

/// Byte offsets for the `sheet_metal_region_carrier_prefix` record.
///
/// Spec §3.1. Record length 36 B.
pub(crate) mod sheet_metal_region_carrier_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 36;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 21;
    /// Offset of `identity_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_COUNT: usize = 32;
}

/// Byte offsets for the `sheet_metal_region_identity_reference` record.
///
/// Spec §3.1. Record length 11 B.
pub(crate) mod sheet_metal_region_identity_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 1;
    /// Offset of `zero_trailer` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_TRAILER: usize = 5;
}

/// Byte offsets for the `sheet_metal_region_carrier_scalar_lane` record.
///
/// Spec §3.1. Record length 16 B.
pub(crate) mod sheet_metal_region_carrier_scalar_lane {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 16;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const DISCRIMINATOR: usize = 0;
    /// Offset of `scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SCALAR: usize = 4;
    /// Offset of `repeated_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_DISCRIMINATOR: usize = 12;
}

/// Byte offsets for the `compact_owner_body_wrapper` record.
///
/// Spec §3.1. Record length 33 B.
pub(crate) mod compact_owner_body_wrapper {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 33;
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 21;
    /// Offset of `carrier_record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const CARRIER_RECORD_INDEX: usize = 22;
    /// Offset of `zero_suffix` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_SUFFIX: usize = 30;
}

/// Byte offsets for the `compact_owner_body_carrier` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod compact_owner_body_carrier {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `body_suffix` (`u64`, little-endian). Spec §3.1.
    pub(crate) const BODY_SUFFIX: usize = 21;
}

/// Byte offsets for the `paramesh_flagged_mesh_collection_prefix` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod paramesh_flagged_mesh_collection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 42;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `flagged_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FLAGGED_WORD: usize = 25;
    /// Offset of `constant_01_01` (`bytes[2]`). Spec §3.1.
    pub(crate) const CONSTANT_01_01: usize = 29;
    /// Offset of `texture_table_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TEXTURE_TABLE_REFERENCE: usize = 31;
}

/// Byte offsets for the `referenced_angle_revolve_prologue` record.
///
/// Spec §3.1. Record length 50 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The marked angle-owner reference occupies offsets 39 through 49. The 350- and 372-byte token-independent frames use this prefix.
/// ```
pub(crate) mod referenced_angle_revolve_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 29;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 33;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 34;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 35;
    /// Offset of `zero_flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_FLAGS: usize = 36;
    /// Offset of `angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE_MARKER: usize = 39;
}

/// Byte offsets for the `unmarked_referenced_angle_revolve_prologue` record.
///
/// Spec §3.1. Record length 46 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The marked angle-owner reference occupies offsets 35 through 45.
/// ```
pub(crate) mod unmarked_referenced_angle_revolve_prologue {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Stated value of `extent_kind` (`u32`). Spec §3.1.
    pub(crate) const EXTENT_KIND_VALUE: u32 = 0x0000_0002;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Stated value of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND_VALUE: u8 = 0;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 30;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 31;
    /// Offset of `zero_flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_FLAGS: usize = 32;
    /// Offset of `angle_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE: usize = 35;
}

/// Byte offsets for the `marked_to_object_revolve_prologue` record.
///
/// Spec §3.1. Record length 62 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The side-two target slot at offset 61 is one null byte or an eleven-byte marked reference.
/// ```
pub(crate) mod marked_to_object_revolve_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 29;
    /// Stated value of `extent_kind` (`u32`). Spec §3.1.
    pub(crate) const EXTENT_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 33;
    /// Stated value of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND_VALUE: u8 = 0;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 34;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 35;
    /// Offset of `zero_flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_FLAGS: usize = 36;
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 39;
    /// Offset of `axis_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AXIS_GROUP_REFERENCE: usize = 50;
    /// Offset of `side_two_target` (`u8`). Spec §3.1.
    pub(crate) const SIDE_TWO_TARGET: usize = 61;
}

/// Byte offsets for the `unmarked_to_object_revolve_prologue` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The side-two target slot at offset 57 is one null byte or an eleven-byte marked reference.
/// ```
pub(crate) mod unmarked_to_object_revolve_prologue {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Stated value of `extent_kind` (`u32`). Spec §3.1.
    pub(crate) const EXTENT_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Stated value of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND_VALUE: u8 = 0;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 30;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 31;
    /// Offset of `zero_flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_FLAGS: usize = 32;
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 35;
    /// Offset of `axis_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AXIS_GROUP_REFERENCE: usize = 46;
    /// Offset of `side_two_target` (`u8`). Spec §3.1.
    pub(crate) const SIDE_TWO_TARGET: usize = 57;
}

/// Byte offsets for the `two_sided_revolve_prologue` record.
///
/// Spec §3.1. Record length 60 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The marked opposite-angle reference occupies offsets 38 through 48 and the marked angle-owner reference occupies offsets 49 through 59.
/// ```
pub(crate) mod two_sided_revolve_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 29;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 33;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 34;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 35;
    /// Offset of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC: usize = 36;
    /// Offset of `two_sides` (`u8`). Spec §3.1.
    pub(crate) const TWO_SIDES: usize = 37;
    /// Offset of `opposite_angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const OPPOSITE_ANGLE_REFERENCE_MARKER: usize = 38;
    /// Offset of `angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE_MARKER: usize = 49;
}

/// Byte offsets for the `marked_symmetric_revolve_prologue` record.
///
/// Spec §3.1. Record length 59 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header. The marked opposite-angle reference occupies offsets 37 through 47 and the marked angle-owner reference occupies offsets 48 through 58.
/// ```
pub(crate) mod marked_symmetric_revolve_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_value` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_VALUE: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 29;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 33;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 34;
    /// Offset of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC: usize = 35;
    /// Offset of `two_sides` (`u8`). Spec §3.1.
    pub(crate) const TWO_SIDES: usize = 36;
    /// Offset of `opposite_angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const OPPOSITE_ANGLE_REFERENCE_MARKER: usize = 37;
    /// Offset of `angle_reference_marker` (`u8`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE_MARKER: usize = 48;
}

/// Byte offsets for the `unmarked_symmetric_revolve_prologue` record.
///
/// Spec §3.1. Record length 56 B.
///
/// ```text
/// Offsets are relative to the Revolve primary indexed header.
/// ```
pub(crate) mod unmarked_symmetric_revolve_prologue {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT_KIND: usize = 25;
    /// Offset of `direction_kind` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_KIND: usize = 29;
    /// Offset of `project_axis` (`u8`). Spec §3.1.
    pub(crate) const PROJECT_AXIS: usize = 30;
    /// Offset of `solid` (`u8`). Spec §3.1.
    pub(crate) const SOLID: usize = 31;
    /// Offset of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC: usize = 32;
    /// Stated value of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC_VALUE: u8 = 1;
    /// Offset of `two_sides` (`u8`). Spec §3.1.
    pub(crate) const TWO_SIDES: usize = 33;
    /// Offset of `opposite_angle_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OPPOSITE_ANGLE_REFERENCE: usize = 34;
    /// Offset of `angle_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_REFERENCE: usize = 45;
}

/// Byte offsets for the `typed_reference_parameter_scope_tail` record.
///
/// Spec §3.1. Record length 196 B.
///
/// ```text
/// Offsets are relative to the u32 feature ordinal that begins the fixed scope tail after the LP-UTF16 kind. In a `Base Feature` scope that a paste object owns, a 51-byte typed reference to the object stands at offset 194 in place of the null reference slot, and the size is 246.
/// ```
pub(crate) mod typed_reference_parameter_scope_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 196;
    /// Offset of `zero_word` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 4;
    /// Offset of `zero_count` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_COUNT: usize = 12;
    /// Offset of `state_bytes` (`bytes[3]`). Spec §3.1.
    pub(crate) const STATE_BYTES: usize = 16;
    /// Offset of `first_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 19;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 70;
    /// Offset of `second_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SECOND_REFERENCE: usize = 90;
    /// Offset of `no_result_flag` (`u8`). Spec §3.1.
    pub(crate) const NO_RESULT_FLAG: usize = 141;
    /// Offset of `rolled_back_flag` (`u8`). Spec §3.1.
    pub(crate) const ROLLED_BACK_FLAG: usize = 142;
    /// Offset of `third_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const THIRD_REFERENCE: usize = 143;
    /// Offset of `third_zero_run_2` (`bytes[2]`). Spec §3.1.
    pub(crate) const THIRD_ZERO_RUN_2: usize = 194;
}

/// Byte offsets for the `typed_reference_extrude_prologue` record.
///
/// Spec §3.1. Record length 26 B.
pub(crate) mod typed_reference_extrude_prologue {
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
}

/// Byte offsets for the `shifted_typed_reference_extrude_prologue` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod shifted_typed_reference_extrude_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `marker` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_RUN_2: usize = 24;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
}

/// Byte offsets for the `typed_reference_extrude_selection_group_prefix` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Offsets are relative to the selection-group primary indexed header; 51-byte typed member references follow the count.
/// ```
pub(crate) mod typed_reference_extrude_selection_group_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `scope_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 21;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 72;
}

/// Byte offsets for the `compact_reference_profile_selection_prefix` record.
///
/// Spec §3.1. Record length 36 B.
pub(crate) mod compact_reference_profile_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 36;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `identity_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const IDENTITY_REFERENCE: usize = 21;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 32;
}

/// Byte offsets for the `compact_reference_profile_chain_record` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod compact_reference_profile_chain_record {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `chain_marker` (`bytes[6]`). Spec §3.1.
    pub(crate) const CHAIN_MARKER: usize = 25;
    /// Offset of `sketch_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SKETCH_SCOPE_REFERENCE: usize = 31;
}

/// Byte offsets for the `compact_reference_sketchless_profile_chain_record` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod compact_reference_sketchless_profile_chain_record {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `chain_marker` (`bytes[6]`). Spec §3.1.
    pub(crate) const CHAIN_MARKER: usize = 25;
    /// Offset of `selection_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE: usize = 31;
}

/// Byte offsets for the `compact_reference_profile_identity_record` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the identity record indexed header; the counted region groups begin at offset 32.
/// ```
pub(crate) mod compact_reference_profile_identity_record {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `selection_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE: usize = 21;
    /// Offset of `region_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REGION_GROUP_COUNT: usize = 32;
}

/// Byte offsets for the `typed_reference_profile_selection_prefix` record.
///
/// Spec §3.1. Record length 76 B.
pub(crate) mod typed_reference_profile_selection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 76;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `identity_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const IDENTITY_REFERENCE: usize = 21;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 72;
}

/// Byte offsets for the `typed_reference_profile_chain_record` record.
///
/// Spec §3.1. Record length 82 B.
pub(crate) mod typed_reference_profile_chain_record {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `chain_marker` (`bytes[6]`). Spec §3.1.
    pub(crate) const CHAIN_MARKER: usize = 25;
    /// Offset of `sketch_scope_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SKETCH_SCOPE_REFERENCE: usize = 31;
}

/// Byte offsets for the `typed_reference_sketchless_profile_chain_record` record.
///
/// Spec §3.1. Record length 82 B.
pub(crate) mod typed_reference_sketchless_profile_chain_record {
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `chain_marker` (`bytes[6]`). Spec §3.1.
    pub(crate) const CHAIN_MARKER: usize = 25;
    /// Offset of `selection_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE: usize = 31;
}

/// Byte offsets for the `typed_reference_profile_identity_record` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Offsets are relative to the identity record indexed header; the counted region groups begin at offset 72.
/// ```
pub(crate) mod typed_reference_profile_identity_record {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `selection_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SELECTION_REFERENCE: usize = 21;
    /// Offset of `region_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REGION_GROUP_COUNT: usize = 72;
}

/// Byte offsets for the `typed_reference_profile_status_record` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// Offsets are relative to the status record indexed header; the counted typed references begin at offset 29.
/// ```
pub(crate) mod typed_reference_profile_status_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTANT_ONE: usize = 20;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 24;
    /// Offset of `lost_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LOST_REFERENCE_COUNT: usize = 25;
}

/// Byte offsets for the `typed_reference_profile_lost_record` record.
///
/// Spec §3.1. Record length 51 B.
///
/// ```text
/// Offsets are relative to the lost profile-reference record indexed header.
/// ```
pub(crate) mod typed_reference_profile_lost_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 51;
    /// Offset of `zero_run_14` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_RUN_14: usize = 11;
    /// Offset of `marker_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MARKER_LENGTH: usize = 25;
    /// Offset of `marker` (`bytes[22]`). Spec §3.1.
    pub(crate) const MARKER: usize = 29;
}

/// Byte offsets for the `typed_reference_companion_prefix` record.
///
/// Spec §3.1. Record length 98 B.
///
/// ```text
/// Offsets are relative to the companion indexed header; the companion-owned payload follows the prefix.
/// ```
pub(crate) mod typed_reference_companion_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 98;
    /// Offset of `zero_run_20` (`bytes[20]`). Spec §3.1.
    pub(crate) const ZERO_RUN_20: usize = 11;
    /// Offset of `owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 31;
    /// Offset of `timestamp_micros` (`u64`, little-endian). Spec §3.1.
    pub(crate) const TIMESTAMP_MICROS: usize = 82;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN_8: usize = 90;
}

/// Byte offsets for the `base_feature_typed_reference_zero_body` record.
///
/// Spec §3.1. Record length 83 B.
///
/// ```text
/// Offsets are relative to the Base Feature primary indexed header; zero bytes follow the reference up to the null GUID length field.
/// ```
pub(crate) mod base_feature_typed_reference_zero_body {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 83;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `zero_body_marker` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BODY_MARKER: usize = 20;
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 21;
    /// Offset of `shared_metadata_marker` (`u8`). Spec §3.1.
    pub(crate) const SHARED_METADATA_MARKER: usize = 32;
    /// Offset of `shared_metadata_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SHARED_METADATA_RECORD: usize = 33;
    /// Offset of `shared_metadata_field` (`bytes[42]`). Spec §3.1.
    pub(crate) const SHARED_METADATA_FIELD: usize = 41;
}

/// Byte offsets for the `base_flange_scope` record.
///
/// Spec §3.1. Record length 416 B.
pub(crate) mod base_flange_scope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 416;
    /// Offset of `settings_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SETTINGS_RECORD_INDEX: usize = 82;
    /// Offset of `thickness_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_RECORD_INDEX: usize = 113;
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 123;
    /// Offset of `profile_group_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_GROUP_RECORD_INDEX: usize = 146;
}

/// Byte offsets for the `sheet_metal_scope_flange_side` record.
///
/// Spec §3.1.
///
/// ```text
/// This size-less byte record describes a `Face` or `BaseFlange` scope. Offsets are relative to the scope's primary indexed header. The pair `00 00` is Side One, `01 00` is Side Two, and `00 01` is Centered.
/// ```
pub(crate) mod sheet_metal_scope_flange_side {
    /// Offset of `second_side` (`u8`). Spec §3.1.
    pub(crate) const SECOND_SIDE: usize = 45;
    /// Offset of `centered` (`u8`). Spec §3.1.
    pub(crate) const CENTERED: usize = 46;
}

/// Byte offsets for the `sheet_metal_rule_prefix` record.
///
/// Spec §3.1.
///
/// ```text
/// This size-less byte record describes a sheet-metal rule record whose first entry is `Thickness`. Offsets are relative to the rule record's primary indexed header.
/// ```
pub(crate) mod sheet_metal_rule_prefix {
    /// Offset of `zero_run_11` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_11: usize = 11;
    /// Offset of `entry_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_WORD: usize = 21;
    /// Offset of `first_entry_name` (`bytes[22]`). Spec §3.1.
    pub(crate) const FIRST_ENTRY_NAME: usize = 25;
    /// Offset of `thickness` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS: usize = 47;
}

/// Byte offsets for the `sheet_metal_bend_allowance` record.
///
/// Spec §3.1.
///
/// ```text
/// This size-less byte record describes the head of the bend-allowance record of a version-1 sheet-metal rule. Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod sheet_metal_bend_allowance {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `k_factor` (`f64`, little-endian). Spec §3.1.
    pub(crate) const K_FACTOR: usize = 21;
}

/// Byte offsets for the `assembly_compact_wide_limit_owner_run` record.
///
/// Spec §Assembly operands.
///
/// ```text
/// This size-less byte record starts at scope offset 526 in the 806-, 850- and 861-byte compact wide Assemble scopes. Offsets are relative to the count. The count is 0 in the 806- and 861-byte scopes, which store no references; the 850-byte scope stores count 2 and both references.
/// ```
pub(crate) mod assembly_compact_wide_limit_owner_run {
    /// Offset of `limit_owner_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const LIMIT_OWNER_COUNT: usize = 0;
    /// Offset of `first_limit_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LIMIT_OWNER_REFERENCE: usize = 4;
    /// Offset of `second_limit_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LIMIT_OWNER_REFERENCE: usize = 15;
}

/// Byte offsets for the `assembly_wide_scope` record.
///
/// Spec §Assembly operands.
///
/// ```text
/// This size-less byte record describes the frame-sense prefix of the 945-byte scope. Offsets are relative to the scope's primary indexed header.
/// ```
pub(crate) mod assembly_wide_scope {
    /// Offset of `wide_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const WIDE_MARKER: usize = 20;
    /// Offset of `zero_run_21` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_21: usize = 21;
    /// Offset of `frame_sense` (`u8`). Spec §Assembly operands.
    pub(crate) const FRAME_SENSE: usize = 25;
    /// Offset of `zero_run_26` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_26: usize = 26;
}

/// Byte offsets for the `assembly_rigid_as_built_scope` record.
///
/// Spec §Assembly operands. Record length 257 B.
pub(crate) mod assembly_rigid_as_built_scope {
    /// Record length in bytes. Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const LEN: usize = 257;
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `leading_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const LEADING_BLOCK_PRESENCE: usize = 19;
    /// Stated value of `leading_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const LEADING_BLOCK_PRESENCE_VALUE: u8 = 0;
    /// Offset of `property_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_BLOCK_PRESENCE: usize = 20;
    /// Stated value of `property_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_BLOCK_PRESENCE_VALUE: u8 = 0;
    /// Offset of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR: usize = 21;
    /// Stated value of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR_VALUE: u8 = 0;
    /// Offset of `pathless_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATHLESS_LOCATOR_REFERENCE: usize = 22;
    /// Offset of `zero_run_33` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_33: usize = 33;
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const LOCATOR_COUNT: usize = 37;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 41;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 52;
    /// Offset of `joint_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const JOINT_REFERENCE: usize = 63;
    /// Offset of `zero_run_150` (`bytes[3]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_150: usize = 150;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 153;
    /// Offset of `kind` (`bytes[20]`). Spec §Assembly operands.
    pub(crate) const KIND: usize = 161;
    /// Offset of `scope_tail` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const SCOPE_TAIL: usize = 181;
}

/// Byte offsets for the `assembly_typed_rigid_group_scope` record.
///
/// Spec §Assembly operands. Record length 537 B.
pub(crate) mod assembly_typed_rigid_group_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 537;
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const LOCATOR_COUNT: usize = 77;
    /// Offset of `first_locator_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 81;
    /// Offset of `second_locator_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 132;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 313;
    /// Offset of `scope_tail` (`bytes[196]`). Spec §Assembly operands.
    pub(crate) const SCOPE_TAIL: usize = 341;
}

/// Byte offsets for the `assembly_compact_rigid_group_locator` record.
///
/// Spec §Assembly operands. Record length 180 B.
pub(crate) mod assembly_compact_rigid_group_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 180;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 22;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 23;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 152;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 163;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 174;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 178;
}

/// Byte offsets for the `assembly_typed_rigid_group_identity_locator` record.
///
/// Spec §Assembly operands. Record length 181 B.
pub(crate) mod assembly_typed_rigid_group_identity_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 181;
    /// Offset of `construction_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 21;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 72;
    /// Offset of `scope_backlink` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 73;
    /// Offset of `wrapper_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 124;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 175;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 179;
}

/// Byte offsets for the `assembly_typed_rigid_group_matrix_locator` record.
///
/// Spec §Assembly operands. Record length 309 B.
pub(crate) mod assembly_typed_rigid_group_matrix_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 309;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 73;
    /// Offset of `scope_backlink` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 201;
    /// Offset of `wrapper_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 252;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 303;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 307;
}

/// Byte offsets for the `circular_pattern_axis_record` record.
///
/// Spec §Assembly operands. Record length 220 B.
///
/// ```text
/// Offsets are relative to the direction record's primary indexed header. The paired header starts at offset 220.
/// ```
pub(crate) mod circular_pattern_axis_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 220;
    /// Offset of `control` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONTROL: usize = 89;
    /// Stated value of `control` (`u32`). Spec §Assembly operands.
    pub(crate) const CONTROL_VALUE: u32 = 0x0000_0007;
}

/// Byte offsets for the `rectangular_pattern_direction_record` record.
///
/// Spec §Assembly operands. Record length 220 B.
///
/// ```text
/// Offsets are relative to the direction record's primary indexed header. The paired header starts at offset 220.
/// ```
pub(crate) mod rectangular_pattern_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 220;
    /// Offset of `indexed_header` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEXED_HEADER: usize = 0;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `selection_kind` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SELECTION_KIND: usize = 21;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const ORIGIN: usize = 25;
    /// Offset of `displacement` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const DISPLACEMENT: usize = 49;
    /// Offset of `zero_run_16` (`bytes[16]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_16: usize = 73;
    /// Offset of `entity_kind` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ENTITY_KIND: usize = 89;
    /// Offset of `negative_ones` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const NEGATIVE_ONES: usize = 93;
    /// Offset of `selection_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SELECTION_COUNT: usize = 117;
    /// Offset of `selection_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_REFERENCE: usize = 121;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_2: usize = 132;
    /// Offset of `auxiliary_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const AUXILIARY_COUNT: usize = 134;
    /// Offset of `auxiliary_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const AUXILIARY_REFERENCE: usize = 138;
    /// Offset of `role` (`u64`, little-endian). Spec §Assembly operands.
    pub(crate) const ROLE: usize = 149;
    /// Offset of `zero_run_after_role` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_AFTER_ROLE: usize = 157;
    /// Offset of `opaque_index` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const OPAQUE_INDEX: usize = 167;
    /// Offset of `opaque_scalar` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const OPAQUE_SCALAR: usize = 171;
    /// Offset of `opaque_index_repeat` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const OPAQUE_INDEX_REPEAT: usize = 179;
    /// Offset of `index_plus_two_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEX_PLUS_TWO_REFERENCE: usize = 183;
    /// Offset of `separator_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const SEPARATOR_FLAG: usize = 194;
    /// Offset of `separator_zero_run` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const SEPARATOR_ZERO_RUN: usize = 195;
    /// Offset of `index_plus_one_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEX_PLUS_ONE_REFERENCE: usize = 197;
    /// Offset of `scope_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const SCOPE_SEPARATOR: usize = 208;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 209;
}

/// Byte offsets for the `extrude_selection_member_long_tail` record.
///
/// Spec §3.1. Record length 14 B.
pub(crate) mod extrude_selection_member_long_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 14;
    /// Offset of `leading_zero` (`u8`). Spec §3.1.
    pub(crate) const LEADING_ZERO: usize = 0;
    /// Stated value of `leading_zero` (`u8`). Spec §3.1.
    pub(crate) const LEADING_ZERO_VALUE: u8 = 0;
    /// Offset of `kind` (`u32`, little-endian). Spec §3.1.
    pub(crate) const KIND: usize = 1;
    /// Stated value of `kind` (`u32`). Spec §3.1.
    pub(crate) const KIND_VALUE: u32 = 0x0000_0002;
    /// Offset of `value` (`u64`, little-endian). Spec §3.1.
    pub(crate) const VALUE: usize = 5;
    /// Stated value of `value` (`u64`). Spec §3.1.
    pub(crate) const VALUE_VALUE: u64 = 0x0000_0000_0000_0001;
    /// Offset of `trailing_zero` (`u8`). Spec §3.1.
    pub(crate) const TRAILING_ZERO: usize = 13;
    /// Stated value of `trailing_zero` (`u8`). Spec §3.1.
    pub(crate) const TRAILING_ZERO_VALUE: u8 = 0;
}

/// Byte offsets for the `extrude_selection_member_scope_tail` record.
///
/// Spec §3.1. Record length 50 B.
pub(crate) mod extrude_selection_member_scope_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 50;
    /// Offset of `leading_zero` (`u8`). Spec §3.1.
    pub(crate) const LEADING_ZERO: usize = 0;
    /// Stated value of `leading_zero` (`u8`). Spec §3.1.
    pub(crate) const LEADING_ZERO_VALUE: u8 = 0;
    /// Offset of `opaque_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_SCALAR: usize = 1;
    /// Offset of `opaque_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPAQUE_WORD: usize = 9;
    /// Stated value of `opaque_word` (`u32`). Spec §3.1.
    pub(crate) const OPAQUE_WORD_VALUE: u32 = 0x0000_0104;
    /// Offset of `chain_reference_first` (`bytes[11]`). Spec §3.1.
    pub(crate) const CHAIN_REFERENCE_FIRST: usize = 13;
    /// Offset of `separator` (`bytes[3]`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 24;
    /// Offset of `chain_reference_second` (`bytes[11]`). Spec §3.1.
    pub(crate) const CHAIN_REFERENCE_SECOND: usize = 27;
    /// Offset of `second_separator` (`u8`). Spec §3.1.
    pub(crate) const SECOND_SEPARATOR: usize = 38;
    /// Stated value of `second_separator` (`u8`). Spec §3.1.
    pub(crate) const SECOND_SEPARATOR_VALUE: u8 = 0;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 39;
}

/// Byte offsets for the `cut_paste_prefix` record.
///
/// Spec §3.1. Record length 72 B.
pub(crate) mod cut_paste_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 72;
    /// Offset of `removal_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const REMOVAL_REFERENCE: usize = 21;
    /// Offset of `relation_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 59;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 71;
}

/// Byte offsets for the `copy_paste_prefix` record.
///
/// Spec §3.1. Record length 190 B.
pub(crate) mod copy_paste_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 190;
    /// Offset of `source_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_TRANSFORM: usize = 34;
    /// Offset of `second_companion_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION_REFERENCE: usize = 162;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 173;
    /// Offset of `relation_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 177;
    /// Offset of `placement_flag` (`u8`). Spec §3.1.
    pub(crate) const PLACEMENT_FLAG: usize = 188;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 189;
}

/// Byte offsets for the `copy_paste_identity_source_prefix` record.
///
/// Spec §3.1. Record length 62 B.
pub(crate) mod copy_paste_identity_source_prefix {
    /// Offset of `companion_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const COMPANION_REFERENCE: usize = 22;
    /// Offset of `source_identity_flag` (`u8`). Spec §3.1.
    pub(crate) const SOURCE_IDENTITY_FLAG: usize = 33;
    /// Offset of `second_companion_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION_REFERENCE: usize = 34;
    /// Offset of `zero_run_4` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_4: usize = 45;
    /// Offset of `relation_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 49;
    /// Offset of `placement_flag` (`u8`). Spec §3.1.
    pub(crate) const PLACEMENT_FLAG: usize = 60;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 61;
}

/// Byte offsets for the `paste_context_owner_tail` record.
///
/// Spec §3.1. Record length 52 B.
pub(crate) mod paste_context_owner_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 52;
    /// Offset of `paired_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const PAIRED_HEADER: usize = 22;
}

/// Byte offsets for the `component_insert_identity_scope_272_prefix` record.
///
/// Spec §3.1. Record length 126 B.
pub(crate) mod component_insert_identity_scope_272_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 126;
    /// Offset of `zero_prefix` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 25;
    /// Offset of `zero_after_identity` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_IDENTITY: usize = 33;
    /// Offset of `relation_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 37;
    /// Offset of `zero_after_relation` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_RELATION: usize = 42;
    /// Offset of `identity_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const IDENTITY_MARKERS: usize = 48;
    /// Offset of `null_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const NULL_GUID: usize = 50;
}

/// Byte offsets for the `component_insert_matrix_scope_400_prefix` record.
///
/// Spec §3.1. Record length 254 B.
pub(crate) mod component_insert_matrix_scope_400_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 254;
    /// Offset of `zero_prefix` (`bytes[14]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 25;
    /// Offset of `zero_after_identity` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_IDENTITY: usize = 33;
    /// Offset of `relation_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 37;
    /// Offset of `zero_after_relation` (`bytes[6]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_RELATION: usize = 42;
    /// Offset of `matrix_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const MATRIX_MARKERS: usize = 48;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 50;
    /// Offset of `null_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const NULL_GUID: usize = 178;
}

/// Byte offsets for the `component_insert_matrix_scope_404_prefix` record.
///
/// Spec §3.1. Record length 258 B.
pub(crate) mod component_insert_matrix_scope_404_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 258;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 29;
    /// Offset of `zero_after_identity` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_IDENTITY: usize = 37;
    /// Offset of `relation_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 41;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 54;
}

/// Byte offsets for the `component_insert_identity_scope_276_prefix` record.
///
/// Spec §3.1. Record length 130 B.
pub(crate) mod component_insert_identity_scope_276_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 130;
}

/// Byte offsets for the `component_insert_typed_matrix_scope_584_prefix` record.
///
/// Spec §3.1. Record length 290 B.
///
/// ```text
/// The frame is 584 bytes; this record covers the prefix through the null GUID.
/// ```
pub(crate) mod component_insert_typed_matrix_scope_584_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 290;
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `occurrence_identity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_IDENTITY: usize = 21;
    /// Offset of `zero_after_identity` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_IDENTITY: usize = 29;
    /// Offset of `relation_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 33;
    /// Offset of `matrix_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const MATRIX_MARKERS: usize = 84;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 86;
    /// Offset of `null_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const NULL_GUID: usize = 214;
}

/// Byte offsets for the `component_insert_typed_relation_177` record.
///
/// Spec §3.1. Record length 177 B.
///
/// ```text
/// The paired indexed header begins at offset 177.
/// ```
pub(crate) mod component_insert_typed_relation_177 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 177;
    /// Offset of `zero_prefix` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `carrier_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const CARRIER_REFERENCE: usize = 21;
    /// Offset of `zero_after_carrier` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_CARRIER: usize = 72;
    /// Offset of `companion_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPANION_REFERENCE: usize = 74;
    /// Offset of `zero_after_companion` (`u8`). Spec §3.1.
    pub(crate) const ZERO_AFTER_COMPANION: usize = 125;
    /// Stated value of `zero_after_companion` (`u8`). Spec §3.1.
    pub(crate) const ZERO_AFTER_COMPANION_VALUE: u8 = 0;
    /// Offset of `scope_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 126;
}

/// Byte offsets for the `emboss_scope_reference_table_prefix` record.
///
/// Spec §3.1. Record length 239 B.
///
/// ```text
/// The operation prefix, null GUID, and separator precede the common reference count.
/// ```
pub(crate) mod emboss_scope_reference_table_prefix {
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0009;
}

/// Byte offsets for the `rectangular_pattern_spacing_direction_record` record.
///
/// Spec §Assembly operands. Record length 221 B.
///
/// ```text
/// Offsets are relative to the direction record's primary indexed header. The paired header starts at offset 221.
/// ```
pub(crate) mod rectangular_pattern_spacing_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 221;
    /// Offset of `spacing_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const SPACING_FLAG: usize = 93;
}

/// Byte offsets for the `circular_pattern_payload_prefix` record.
///
/// Spec §Assembly operands. Record length 44 B.
pub(crate) mod circular_pattern_payload_prefix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 44;
    /// Offset of `zero_run` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `symmetric` (`u8`). Spec §Assembly operands.
    pub(crate) const SYMMETRIC: usize = 21;
    /// Offset of `angle_owner` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ANGLE_OWNER: usize = 22;
    /// Offset of `axis` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const AXIS: usize = 33;
}

/// Byte offsets for the `circular_pattern_payload_distribution` record.
///
/// Spec §Assembly operands. Record length 25 B.
///
/// ```text
/// Offsets are relative to the byte after the counted reference run.
/// ```
pub(crate) mod circular_pattern_payload_distribution {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 0;
    /// Offset of `compute_option` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COMPUTE_OPTION: usize = 8;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SENTINEL: usize = 16;
    /// Offset of `fixed_one` (`u8`). Spec §Assembly operands.
    pub(crate) const FIXED_ONE: usize = 20;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ENTRY_COUNT: usize = 21;
}

/// Byte offsets for the `circular_pattern_older_payload_distribution` record.
///
/// Spec §Assembly operands. Record length 13 B.
///
/// ```text
/// Offsets are relative to the byte after the counted reference run.
/// ```
pub(crate) mod circular_pattern_older_payload_distribution {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 13;
    /// Offset of `compute_option` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COMPUTE_OPTION: usize = 0;
    /// Offset of `fixed_one` (`u8`). Spec §Assembly operands.
    pub(crate) const FIXED_ONE: usize = 8;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ENTRY_COUNT: usize = 9;
}

/// Byte offsets for the `rectangular_pattern_payload_prefix` record.
///
/// Spec §Assembly operands. Record length 133 B.
pub(crate) mod rectangular_pattern_payload_prefix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 133;
    /// Offset of `zero_head` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_HEAD: usize = 11;
    /// Offset of `flag` (`u8`). Spec §Assembly operands.
    pub(crate) const FLAG: usize = 19;
    /// Offset of `count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COUNT: usize = 20;
    /// Offset of `u_count` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const U_COUNT: usize = 24;
    /// Offset of `zero_middle` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const ZERO_MIDDLE: usize = 35;
    /// Offset of `v_count` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const V_COUNT: usize = 39;
    /// Offset of `zero_tail` (`bytes[9]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 50;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SENTINEL: usize = 59;
    /// Offset of `v_direction` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const V_DIRECTION: usize = 63;
    /// Offset of `u_distance` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const U_DISTANCE: usize = 87;
    /// Offset of `v_distance` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const V_DISTANCE: usize = 98;
    /// Offset of `symmetric` (`u8`). Spec §Assembly operands.
    pub(crate) const SYMMETRIC: usize = 109;
    /// Offset of `symmetric_two` (`u8`). Spec §Assembly operands.
    pub(crate) const SYMMETRIC_TWO: usize = 110;
    /// Offset of `v_count_repeat` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const V_COUNT_REPEAT: usize = 111;
    /// Offset of `u_direction` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const U_DIRECTION: usize = 122;
}

/// Byte offsets for the `rectangular_pattern_payload_distribution` record.
///
/// Spec §Assembly operands. Record length 29 B.
///
/// ```text
/// Offsets are relative to the byte after the leading zero byte or V-direction reference. Each body reference moves every field after `body_count` eleven bytes later.
/// ```
pub(crate) mod rectangular_pattern_payload_distribution {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 29;
    /// Offset of `body_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const BODY_COUNT: usize = 0;
    /// Offset of `zero_run` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 4;
    /// Offset of `compute_option` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COMPUTE_OPTION: usize = 12;
    /// Offset of `seed_kind` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SEED_KIND: usize = 16;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SENTINEL: usize = 20;
    /// Offset of `distance_type` (`u8`). Spec §Assembly operands.
    pub(crate) const DISTANCE_TYPE: usize = 24;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ENTRY_COUNT: usize = 25;
}

/// Byte offsets for the `rectangular_pattern_older_payload_prefix` record.
///
/// Spec §Assembly operands. Record length 125 B.
///
/// ```text
/// Offsets are those of the plain reference spelling. The typed spelling moves every field after a reference 40 bytes later.
/// ```
pub(crate) mod rectangular_pattern_older_payload_prefix {
    /// Offset of `v_direction` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const V_DIRECTION: usize = 55;
}

/// Byte offsets for the `rectangular_pattern_older_payload_distribution` record.
///
/// Spec §Assembly operands. Record length 17 B.
///
/// ```text
/// Offsets are relative to the byte after the leading zero byte or V-direction reference. Each body reference moves every field after `body_count` by its length.
/// ```
pub(crate) mod rectangular_pattern_older_payload_distribution {
    /// Offset of `compute_option` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COMPUTE_OPTION: usize = 4;
    /// Offset of `distance_type` (`u8`). Spec §Assembly operands.
    pub(crate) const DISTANCE_TYPE: usize = 12;
}

/// Byte offsets for the `rectangular_pattern_instance_record` record.
///
/// Spec §Assembly operands. Record length 36 B.
pub(crate) mod rectangular_pattern_instance_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 36;
    /// Offset of `zero_run` (`bytes[10]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `key` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const KEY: usize = 21;
    /// Offset of `payload` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PAYLOAD: usize = 25;
}

/// Byte offsets for the `rectangular_pattern_payload_suffix` record.
///
/// Spec §Assembly operands. Record length 37 B.
pub(crate) mod rectangular_pattern_payload_suffix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 37;
    /// Offset of `u_count` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const U_COUNT: usize = 0;
    /// Offset of `scope` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE: usize = 11;
    /// Offset of `seed_group` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SEED_GROUP: usize = 22;
    /// Offset of `suppressed_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SUPPRESSED_COUNT: usize = 33;
}

/// Byte offsets for the `sketch_geometry_ordinal_collection_reference` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// The reference starts at offset 36 relative to the Geometry-member indexed header.
/// ```
pub(crate) mod sketch_geometry_ordinal_collection_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `target` (`u64`, little-endian). Spec §3.1.
    pub(crate) const TARGET: usize = 1;
}

/// Byte offsets for the `sketch_ordinal_collection_prefix` record.
///
/// Spec §3.1. Record length 20 B.
pub(crate) mod sketch_ordinal_collection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 20;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
}

/// Byte offsets for the `sketch_folder_prefix` record.
///
/// Spec §3.1. Record length 32 B.
pub(crate) mod sketch_folder_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 32;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_run_2` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_2: usize = 21;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 26;
    /// Offset of `zero_run_3` (`bytes[5]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 27;
}

/// Byte offsets for the `assembly_as_built_scope_378` record.
///
/// Spec §Assembly operands. Record length 378 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. K = 0.
/// ```
pub(crate) mod assembly_as_built_scope_378 {
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const LOCATOR_COUNT: usize = 47;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 51;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 62;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 163;
}

/// Byte offsets for the `assembly_as_built_scope_381_403_prefix` record.
///
/// Spec §Assembly operands. Record length 171 B.
pub(crate) mod assembly_as_built_scope_381_403_prefix {
    /// Offset of `property_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
    /// Stated value of `property_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_PRESENCE_VALUE: u8 = 1;
    /// Offset of `property_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PROPERTY_COUNT: usize = 21;
    /// Stated value of `property_count` (`u32`). Spec §Assembly operands.
    pub(crate) const PROPERTY_COUNT_VALUE: u32 = 0x0000_0000;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 167;
}

/// Byte offsets for the `assembly_as_built_scope_422` record.
///
/// Spec §Assembly operands. Record length 422 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. K = 2.
/// ```
pub(crate) mod assembly_as_built_scope_422 {
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 73;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 84;
}

/// Byte offsets for the `assembly_as_built_scope_444` record.
///
/// Spec §Assembly operands. Record length 444 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. K = 3.
/// ```
pub(crate) mod assembly_as_built_scope_444 {
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 84;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 95;
}

/// Byte offsets for the `assembly_as_built_scope_owner_run` record.
///
/// Spec §Assembly operands.
///
/// ```text
/// This size-less byte record gives the common count and owner-run start in the 378-, 422-, and 444-byte As-built scopes. Offsets are relative to the primary indexed header. The count K controls the number of eleven-byte marked references; K = 0 stores no owner reference.
/// ```
pub(crate) mod assembly_as_built_scope_owner_run {
    /// Offset of `additional_owner_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ADDITIONAL_OWNER_COUNT: usize = 43;
    /// Offset of `additional_owner_references` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ADDITIONAL_OWNER_REFERENCES: usize = 47;
}

/// Byte offsets for the `sketch_owner_collection_legacy_list_prefix` record.
///
/// Spec §3.1. Record length 6 B.
pub(crate) mod sketch_owner_collection_legacy_list_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 6;
}

/// Byte offsets for the `sketch_owner_reference` record.
///
/// Spec §3.1. Record length 11 B.
pub(crate) mod sketch_owner_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
}

/// Byte offsets for the `sketch_owner_typed_reference` record.
///
/// Spec §3.1. Record length 51 B.
pub(crate) mod sketch_owner_typed_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 51;
}

/// Byte offsets for the `local_component_occurrence_typed_prefix` record.
///
/// Spec §3.1. Record length 289 B.
///
/// ```text
/// The separated identity and matrix frames have one zero separator before the repeated reference.
/// ```
pub(crate) mod local_component_occurrence_typed_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 289;
    /// Offset of `empty_instance_name` (`bytes[8]`). Spec §3.1.
    pub(crate) const EMPTY_INSTANCE_NAME: usize = 11;
    /// Offset of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER: usize = 19;
    /// Stated value of `path_marker` (`u8`). Spec §3.1.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_COUNT: usize = 20;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `component_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 24;
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_DISCRIMINATOR: usize = 75;
    /// Offset of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR: usize = 79;
    /// Stated value of `path_terminator` (`u8`). Spec §3.1.
    pub(crate) const PATH_TERMINATOR_VALUE: u8 = 0;
    /// Offset of `occurrence_ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OCCURRENCE_ORDINAL: usize = 80;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 84;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 160;
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 236;
    /// Stated value of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR_VALUE: u8 = 0;
    /// Offset of `component_reference_repeat` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 237;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 288;
}

/// Byte offsets for the `local_component_occurrence_typed_compact_prefix` record.
///
/// Spec §3.1. Record length 288 B.
///
/// ```text
/// The 348-byte identity and 476-byte matrix frames have no separator before the repeated reference.
/// ```
pub(crate) mod local_component_occurrence_typed_compact_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 288;
    /// Offset of `component_reference_repeat` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 236;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 287;
}

/// Byte offsets for the `local_component_occurrence_typed_identity_tail` record.
///
/// Spec §3.1. Record length 60 B.
///
/// ```text
/// Relative to the end of the typed identity prefix. This record describes the frame with an empty instance name and an empty role. Each UTF-16 code unit of the name or the role moves the owner reference on by two bytes.
/// ```
pub(crate) mod local_component_occurrence_typed_identity_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 60;
    /// Offset of `owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 9;
}

/// Byte offsets for the `local_component_occurrence_typed_matrix_tail` record.
///
/// Spec §3.1. Record length 188 B.
///
/// ```text
/// Relative to the end of the typed prefix. This record describes the frame with an empty instance name and an empty role. Each UTF-16 code unit of the name or the role moves the owner reference on by two bytes.
/// ```
pub(crate) mod local_component_occurrence_typed_matrix_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 188;
    /// Offset of `owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 137;
}

/// Byte offsets for the `local_component_occurrence_typed_attributed_prefix` record.
///
/// Spec §3.1. Record length 84 B.
///
/// ```text
/// The counted attribute run follows the typed component reference and the path discriminator.
/// ```
pub(crate) mod local_component_occurrence_typed_attributed_prefix {
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PATH_DISCRIMINATOR: usize = 75;
    /// Offset of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER: usize = 79;
    /// Stated value of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `root_instance_empty_path_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// The path has no component-definition reference.
/// ```
pub(crate) mod root_instance_empty_path_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 36;
}

/// Byte offsets for the `root_instance_empty_path_frame` record.
///
/// Spec §3.1. Record length 255 B.
pub(crate) mod root_instance_empty_path_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 255;
    /// Stated value of `path_count` (`u32`). Spec §3.1.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0000;
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 36;
    /// Stated value of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR_VALUE: u8 = 0;
    /// Offset of `word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const WORD: usize = 37;
    /// Stated value of `word` (`u32`). Spec §3.1.
    pub(crate) const WORD_VALUE: u32 = 0x0000_0002;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 41;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 117;
    /// Offset of `component_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 193;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 244;
    /// Stated value of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG_VALUE: u8 = 1;
    /// Offset of `zero_tail` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 245;
}

/// Byte offsets for the `root_instance_empty_path_separated_frame` record.
///
/// Spec §3.1. Record length 256 B.
pub(crate) mod root_instance_empty_path_separated_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 256;
    /// Offset of `reference_separator` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_SEPARATOR: usize = 193;
    /// Stated value of `reference_separator` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_SEPARATOR_VALUE: u8 = 0;
    /// Offset of `component_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE: usize = 194;
    /// Offset of `identity_flag` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_FLAG: usize = 245;
    /// Offset of `zero_tail` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 246;
}

/// Byte offsets for the `assembly_root_operand_path` record.
///
/// Spec §Assembly operands. Record length 277 B.
pub(crate) mod assembly_root_operand_path {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 277;
    /// Offset of `count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COUNT: usize = 21;
    /// Offset of `root_key` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const ROOT_KEY: usize = 25;
    /// Offset of `empty_reference` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const EMPTY_REFERENCE: usize = 101;
    /// Offset of `constant_one` (`u64`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_ONE: usize = 105;
    /// Offset of `first_identity` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const FIRST_IDENTITY: usize = 113;
    /// Offset of `second_identity` (`bytes[76]`). Spec §Assembly operands.
    pub(crate) const SECOND_IDENTITY: usize = 189;
    /// Offset of `constant_two` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONSTANT_TWO: usize = 265;
    /// Offset of `zero_tail` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 269;
}

/// Byte offsets for the `assembly_wide_operand_path_identity_locator` record.
///
/// Spec §Assembly operands. Record length 97 B.
pub(crate) mod assembly_wide_operand_path_identity_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 97;
    /// Offset of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR: usize = 68;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 69;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 80;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 91;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 95;
}

/// Byte offsets for the `assembly_wide_operand_path_matrix_locator` record.
///
/// Spec §Assembly operands. Record length 225 B.
pub(crate) mod assembly_wide_operand_path_matrix_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 225;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 68;
    /// Offset of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR: usize = 196;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 197;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 208;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 219;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 223;
}

/// Byte offsets for the `ordinary_rigid_group_tail_76` record.
///
/// Spec §Assembly operands. Record length 76 B.
pub(crate) mod ordinary_rigid_group_tail_76 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 76;
    /// Offset of `zero_run` (`bytes[12]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 4;
    /// Offset of `state_bytes` (`bytes[3]`). Spec §Assembly operands.
    pub(crate) const STATE_BYTES: usize = 16;
    /// Offset of `first_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_REFERENCE: usize = 19;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 30;
    /// Offset of `second_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_REFERENCE: usize = 50;
    /// Offset of `third_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const THIRD_REFERENCE: usize = 63;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 74;
}

/// Byte offsets for the `ordinary_rigid_group_tail_88` record.
///
/// Spec §Assembly operands. Record length 88 B.
pub(crate) mod ordinary_rigid_group_tail_88 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 88;
    /// Offset of `first_reference` (`bytes[11]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const FIRST_REFERENCE: usize = 19;
    /// Offset of `additional_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ADDITIONAL_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 41;
    /// Offset of `second_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_REFERENCE: usize = 61;
    /// Offset of `reference_prefix_payload` (`bytes[2]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const REFERENCE_PREFIX_PAYLOAD: usize = 73;
    /// Offset of `third_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const THIRD_REFERENCE: usize = 75;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 86;
}

/// Byte offsets for the `ordinary_rigid_group_null_tail_77` record.
///
/// Spec §Assembly operands. Record length 77 B.
///
/// ```text
/// Offsets are relative to the kind end; the optional reference slot stores a null reference and the field has two bytes.
/// ```
pub(crate) mod ordinary_rigid_group_null_tail_77 {
    /// Record length in bytes. Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const LEN: usize = 77;
    /// Offset of `null_reference` (`u8`). Spec §Assembly operands.
    pub(crate) const NULL_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 31;
    /// Offset of `reference_prefix` (`u8`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const REFERENCE_PREFIX: usize = 62;
    /// Offset of `third_reference` (`bytes[11]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const THIRD_REFERENCE: usize = 64;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const ZERO_TAIL: usize = 75;
}

/// Byte offsets for the `assembly_alternate_rigid_group_prefix` record.
///
/// Spec §Assembly operands. Record length 67 B.
///
/// ```text
/// The alternate ordinary prologue through its first two member references. Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod assembly_alternate_rigid_group_prefix {
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `leading_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const LEADING_BLOCK_PRESENCE: usize = 19;
    /// Stated value of `leading_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const LEADING_BLOCK_PRESENCE_VALUE: u8 = 0;
    /// Offset of `property_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_BLOCK_PRESENCE: usize = 20;
    /// Stated value of `property_block_presence` (`u8`). Spec §Assembly operands.
    pub(crate) const PROPERTY_BLOCK_PRESENCE_VALUE: u8 = 1;
    /// Offset of `property_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PROPERTY_COUNT: usize = 21;
    /// Stated value of `property_count` (`u32`). Spec §Assembly operands.
    pub(crate) const PROPERTY_COUNT_VALUE: u32 = 0x0000_0000;
    /// Offset of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR: usize = 25;
    /// Stated value of `zero_separator` (`u8`). Spec §Assembly operands.
    pub(crate) const ZERO_SEPARATOR_VALUE: u8 = 0;
    /// Offset of `pathless_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATHLESS_LOCATOR_REFERENCE: usize = 26;
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const LOCATOR_COUNT: usize = 41;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 45;
}

/// Byte offsets for the `assembly_typed_alternate_rigid_group_prefix` record.
///
/// Spec §Assembly operands. Record length 187 B.
///
/// ```text
/// The typed alternate prologue through its first two member references. Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod assembly_typed_alternate_rigid_group_prefix {
    /// Offset of `zero_run_8` (`bytes[8]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const ZERO_RUN_8: usize = 11;
    /// Offset of `pathless_locator_reference` (`bytes[51]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const PATHLESS_LOCATOR_REFERENCE: usize = 26;
    /// Offset of `zero_run_77` (`bytes[4]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const ZERO_RUN_77: usize = 77;
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const LOCATOR_COUNT: usize = 81;
    /// Offset of `first_locator_reference` (`bytes[51]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 85;
    /// Offset of `second_locator_reference` (`bytes[51]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 136;
}

/// Byte offsets for the `assembly_compact_rigid_group_identity_locator` record.
///
/// Spec §Assembly operands. Record length 52 B.
pub(crate) mod assembly_compact_rigid_group_identity_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 52;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 22;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 24;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 35;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 46;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 50;
}

/// Byte offsets for the `assembly_ordinary_rigid_group_identity_locator` record.
///
/// Spec §Assembly operands. Record length 62 B.
pub(crate) mod assembly_ordinary_rigid_group_identity_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 62;
    /// Offset of `construction_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 21;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 32;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 34;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 45;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 56;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 60;
}

/// Byte offsets for the `assembly_null_typed_rigid_group_matrix_locator` record.
///
/// Spec §Assembly operands. Record length 259 B.
pub(crate) mod assembly_null_typed_rigid_group_matrix_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 259;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 23;
    /// Offset of `scope_backlink` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 151;
    /// Offset of `wrapper_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 202;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 253;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 257;
}

/// Byte offsets for the `assembly_null_typed_rigid_group_identity_locator` record.
///
/// Spec §Assembly operands. Record length 131 B.
pub(crate) mod assembly_null_typed_rigid_group_identity_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 131;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 22;
    /// Offset of `scope_backlink` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 23;
    /// Offset of `wrapper_reference` (`bytes[51]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 74;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 125;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 129;
}

/// Byte offsets for the `legacy_attributed_external_placement_prefix` record.
///
/// Spec §1.4. Record length 88 B.
pub(crate) mod legacy_attributed_external_placement_prefix {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 88;
    /// Offset of `class_tag_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const CLASS_TAG_LENGTH: usize = 0;
    /// Stated value of `class_tag_length` (`u32`). Spec §1.4.
    pub(crate) const CLASS_TAG_LENGTH_VALUE: u32 = 0x0000_0003;
    /// Offset of `entity` (`u64`, little-endian). Spec §1.4.
    pub(crate) const ENTITY: usize = 7;
    /// Offset of `instance_name_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const INSTANCE_NAME_LENGTH: usize = 15;
    /// Stated value of `instance_name_length` (`u32`). Spec §1.4.
    pub(crate) const INSTANCE_NAME_LENGTH_VALUE: u32 = 0x0000_0000;
    /// Offset of `path_marker` (`u8`). Spec §1.4.
    pub(crate) const PATH_MARKER: usize = 19;
    /// Stated value of `path_marker` (`u8`). Spec §1.4.
    pub(crate) const PATH_MARKER_VALUE: u8 = 1;
    /// Offset of `path_count` (`u32`, little-endian). Spec §1.4.
    pub(crate) const PATH_COUNT: usize = 20;
    /// Stated value of `path_count` (`u32`). Spec §1.4.
    pub(crate) const PATH_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `target_reference` (`bytes[60]`). Spec §1.4.
    pub(crate) const TARGET_REFERENCE: usize = 24;
    /// Offset of `path_discriminator` (`u32`, little-endian). Spec §1.4.
    pub(crate) const PATH_DISCRIMINATOR: usize = 84;
}

/// Byte offsets for the `legacy_attributed_external_placement_empty_attributes` record.
///
/// Spec §1.4. Record length 5 B.
///
/// ```text
/// Offsets are relative to the byte after the path discriminator.
/// ```
pub(crate) mod legacy_attributed_external_placement_empty_attributes {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 5;
    /// Stated value of `marker` (`u8`). Spec §1.4.
    pub(crate) const MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `legacy_attributed_external_placement_attributes` record.
///
/// Spec §1.4. Record length 137 B.
///
/// ```text
/// Offsets are relative to the byte after the path discriminator. The resolution value is the zero UTF-16 code-unit count.
/// ```
pub(crate) mod legacy_attributed_external_placement_attributes {
    /// Record length in bytes. Spec §1.4.
    #[cfg(test)]
    pub(crate) const LEN: usize = 137;
    /// Offset of `count` (`u32`, little-endian). Spec §1.4.
    #[cfg(test)]
    pub(crate) const COUNT: usize = 1;
    /// Offset of `parent_value` (`u8`). Spec §1.4.
    #[cfg(test)]
    pub(crate) const PARENT_VALUE: usize = 47;
    /// Offset of `resolution_value` (`u32`, little-endian). Spec §1.4.
    #[cfg(test)]
    pub(crate) const RESOLUTION_VALUE: usize = 94;
    /// Offset of `self_value` (`u8`). Spec §1.4.
    #[cfg(test)]
    pub(crate) const SELF_VALUE: usize = 136;
}

/// Byte offsets for the `legacy_attributed_external_placement_members` record.
///
/// Spec §1.4. Record length 235 B.
///
/// ```text
/// Offsets are relative to the byte after the complete attribute block.
/// ```
pub(crate) mod legacy_attributed_external_placement_members {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 235;
    /// Offset of `control` (`u16`, little-endian). Spec §1.4.
    pub(crate) const CONTROL: usize = 0;
    /// Stated value of `control` (`u16`). Spec §1.4.
    pub(crate) const CONTROL_VALUE: u16 = 0x0000;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §1.4.
    pub(crate) const ORDINAL: usize = 2;
    /// Offset of `metadata_guid_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const METADATA_GUID_LENGTH: usize = 6;
    /// Stated value of `metadata_guid_length` (`u32`). Spec §1.4.
    pub(crate) const METADATA_GUID_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `tracking_guid_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const TRACKING_GUID_LENGTH: usize = 82;
    /// Stated value of `tracking_guid_length` (`u32`). Spec §1.4.
    pub(crate) const TRACKING_GUID_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `metadata_reference` (`bytes[15]`). Spec §1.4.
    pub(crate) const METADATA_REFERENCE: usize = 158;
    /// Offset of `reference_separator` (`u8`). Spec §1.4.
    pub(crate) const REFERENCE_SEPARATOR: usize = 173;
    /// Stated value of `reference_separator` (`u8`). Spec §1.4.
    pub(crate) const REFERENCE_SEPARATOR_VALUE: u8 = 0;
    /// Offset of `repeated_target_reference` (`bytes[60]`). Spec §1.4.
    pub(crate) const REPEATED_TARGET_REFERENCE: usize = 174;
    /// Offset of `identity_flag` (`u8`). Spec §1.4.
    pub(crate) const IDENTITY_FLAG: usize = 234;
}

/// Byte offsets for the `legacy_attributed_external_placement_identity_tail` record.
///
/// Spec §1.4. Record length 92 B.
pub(crate) mod legacy_attributed_external_placement_identity_tail {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 92;
    /// Offset of `zero` (`u32`, little-endian). Spec §1.4.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u32`). Spec §1.4.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `role_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const ROLE_LENGTH: usize = 4;
    /// Stated value of `role_length` (`u32`). Spec §1.4.
    pub(crate) const ROLE_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `separator` (`u8`). Spec §1.4.
    pub(crate) const SEPARATOR: usize = 80;
    /// Stated value of `separator` (`u8`). Spec §1.4.
    pub(crate) const SEPARATOR_VALUE: u8 = 0;
    /// Offset of `owner_marker` (`u8`). Spec §1.4.
    pub(crate) const OWNER_MARKER: usize = 81;
}

/// Byte offsets for the `legacy_attributed_external_placement_matrix_tail` record.
///
/// Spec §1.4. Record length 220 B.
pub(crate) mod legacy_attributed_external_placement_matrix_tail {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 220;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §1.4.
    pub(crate) const MATRIX: usize = 0;
    /// Offset of `zero` (`u32`, little-endian). Spec §1.4.
    pub(crate) const ZERO: usize = 128;
}

/// Byte offsets for the `edge_flange_corner_operation` record.
///
/// Spec §3.1. Record length 620 B.
///
/// ```text
/// Offsets are relative to the primary scope header.
/// ```
pub(crate) mod edge_flange_corner_operation {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 620;
    /// Offset of `bend_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BEND_POSITION: usize = 101;
    /// Stated value of `bend_position` (`u32`). Spec §3.1.
    pub(crate) const BEND_POSITION_VALUE: u32 = 0x0000_0002;
    /// Offset of `edge_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_COUNT: usize = 105;
    /// Stated value of `edge_count` (`u32`). Spec §3.1.
    pub(crate) const EDGE_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `edge_wrapper_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_ONE_REFERENCE: usize = 109;
    /// Offset of `edge_wrapper_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_WRAPPER_TWO_REFERENCE: usize = 120;
    /// Offset of `settings_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SETTINGS_REFERENCE: usize = 131;
    /// Offset of `height_datum` (`u32`, little-endian). Spec §3.1.
    pub(crate) const HEIGHT_DATUM: usize = 142;
    /// Stated value of `height_datum` (`u32`). Spec §3.1.
    pub(crate) const HEIGHT_DATUM_VALUE: u32 = 0x0000_0002;
    /// Offset of `angle_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ANGLE_OWNER_REFERENCE: usize = 146;
    /// Offset of `height_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HEIGHT_OWNER_REFERENCE: usize = 157;
    /// Offset of `reference_side` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_SIDE: usize = 168;
    /// Stated value of `reference_side` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_SIDE_VALUE: u32 = 0x0000_0004;
    /// Offset of `side_padding` (`bytes[11]`). Spec §3.1.
    pub(crate) const SIDE_PADDING: usize = 172;
    /// Stated value of `side_padding` (`bytes[11]`). Spec §3.1.
    pub(crate) const SIDE_PADDING_VALUE: [u8; 11] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `thickness_copy` (`f64`, little-endian). Spec §3.1.
    pub(crate) const THICKNESS_COPY: usize = 183;
    /// Offset of `radius_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const RADIUS_PADDING: usize = 191;
    /// Stated value of `radius_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const RADIUS_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `result_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_COUNT: usize = 197;
    /// Offset of `result_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT_ONE_REFERENCE: usize = 201;
    /// Offset of `result_one_trailer` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER: usize = 212;
    /// Stated value of `result_one_trailer` (`u32`). Spec §3.1.
    pub(crate) const RESULT_ONE_TRAILER_VALUE: u32 = 0x0000_0001;
    /// Offset of `result_two_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_TWO_REFERENCE: usize = 216;
    /// Offset of `result_two_trailer` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_TWO_TRAILER: usize = 227;
    /// Stated value of `result_two_trailer` (`u32`). Spec §3.1.
    pub(crate) const RESULT_TWO_TRAILER_VALUE: u32 = 0x0000_0001;
    /// Offset of `result_three_reference` (`bytes[11]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_THREE_REFERENCE: usize = 231;
    /// Offset of `result_three_trailer` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const RESULT_THREE_TRAILER: usize = 242;
    /// Stated value of `result_three_trailer` (`u32`). Spec §3.1.
    pub(crate) const RESULT_THREE_TRAILER_VALUE: u32 = 0x0000_0000;
    /// Offset of `result_separator` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RESULT_SEPARATOR: usize = 246;
    /// Offset of `aggregate_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_GROUP_REFERENCE: usize = 250;
    /// Offset of `group_padding` (`bytes[12]`). Spec §3.1.
    pub(crate) const GROUP_PADDING: usize = 261;
    /// Stated value of `group_padding` (`bytes[12]`). Spec §3.1.
    pub(crate) const GROUP_PADDING_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `edge_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EDGE_GROUP_COUNT: usize = 273;
    /// Stated value of `edge_group_count` (`u32`). Spec §3.1.
    pub(crate) const EDGE_GROUP_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `edge_group_one_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_ONE_REFERENCE: usize = 277;
    /// Offset of `edge_group_two_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_TWO_REFERENCE: usize = 288;
}

/// Byte offsets for the `body_container_owner` record.
///
/// Spec §3.1. Record length 126 B.
///
/// ```text
/// A Body-container owner record that a Body container names.
/// ```
pub(crate) mod body_container_owner {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 126;
    /// Offset of `body_container` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_CONTAINER: usize = 47;
    /// Offset of `roster` (`bytes[11]`). Spec §3.1.
    pub(crate) const ROSTER: usize = 115;
}

/// Byte offsets for the `body_container_owner_roster_head` record.
///
/// Spec §3.1. Record length 50 B.
///
/// ```text
/// The owner references and the component-definition reference follow.
/// ```
pub(crate) mod body_container_owner_roster_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 50;
    /// Offset of `owner_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_COUNT: usize = 46;
}

/// Byte offsets for the `operation_table_header` record.
///
/// Spec §1.4. Record length 15 B.
pub(crate) mod operation_table_header {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 15;
    /// Offset of `class_tag_length` (`u32`, little-endian). Spec §1.4.
    pub(crate) const CLASS_TAG_LENGTH: usize = 0;
    /// Stated value of `class_tag_length` (`u32`). Spec §1.4.
    pub(crate) const CLASS_TAG_LENGTH_VALUE: u32 = 0x0000_0003;
    /// Offset of `class_tag` (`bytes[3]`). Spec §1.4.
    pub(crate) const CLASS_TAG: usize = 4;
    /// Offset of `record_index` (`u64`, little-endian). Spec §1.4.
    pub(crate) const RECORD_INDEX: usize = 7;
}

/// Byte offsets for the `current_extrude_face_target_payload` record.
///
/// Spec §3.1. Record length 54 B.
pub(crate) mod current_extrude_face_target_payload {
    /// Offset of `first_side_offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_SIDE_OFFSET_REFERENCE: usize = 4;
    /// Offset of `first_side_target_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_TARGET_WORD: usize = 15;
    /// Offset of `target_option` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TARGET_OPTION: usize = 19;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 23;
    /// Offset of `second_side_offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_OFFSET_REFERENCE: usize = 28;
    /// Offset of `second_side_target_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_TARGET_WORD: usize = 39;
    /// Offset of `second_side_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_SIDE_TAPER_REFERENCE: usize = 43;
}

/// Byte offsets for the `emboss_single_control_head` record.
///
/// Spec §3.1. Record length 61 B.
pub(crate) mod emboss_single_control_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 61;
    /// Offset of `depth_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const DEPTH_OWNER_REFERENCE: usize = 24;
    /// Offset of `auxiliary_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AUXILIARY_GROUP_REFERENCE: usize = 35;
    /// Offset of `horizontal_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HORIZONTAL_OWNER_REFERENCE: usize = 46;
}

/// Byte offsets for the `emboss_two_control_head` record.
///
/// Spec §3.1. Record length 65 B.
pub(crate) mod emboss_two_control_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 65;
    /// Stated value of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `depth_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const DEPTH_OWNER_REFERENCE: usize = 28;
    /// Offset of `auxiliary_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AUXILIARY_GROUP_REFERENCE: usize = 39;
    /// Offset of `horizontal_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const HORIZONTAL_OWNER_REFERENCE: usize = 50;
}

/// Byte offsets for the `emboss_native_pair` record.
///
/// Spec §3.1. Record length 16 B.
pub(crate) mod emboss_native_pair {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 16;
}

/// Byte offsets for the `emboss_counted_suffix` record.
///
/// Spec §3.1. Record length 158 B.
pub(crate) mod emboss_counted_suffix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 158;
    /// Offset of `rotation_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const ROTATION_OWNER_REFERENCE: usize = 0;
    /// Offset of `face_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FACE_GROUP_REFERENCE: usize = 11;
    /// Offset of `vertical_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const VERTICAL_OWNER_REFERENCE: usize = 22;
    /// Stated value of `profile_group_count` (`u32`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 37;
    /// Stated value of `zero_tail` (`bytes[12]`). Spec §3.1.
    pub(crate) const ZERO_TAIL_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Stated value of `face_group_count` (`u32`). Spec §3.1.
    pub(crate) const FACE_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Stated value of `null_guid_count` (`u32`). Spec §3.1.
    pub(crate) const NULL_GUID_COUNT_VALUE: u32 = 0x0000_0024;
    /// Stated value of `zero_separator` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_SEPARATOR_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 154;
}

/// Byte offsets for the `align_scope_prefix` record.
///
/// Spec §3.1. Record length 126 B.
pub(crate) mod align_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 126;
    /// Offset of `header_zero` (`bytes[9]`). Spec §3.1.
    pub(crate) const HEADER_ZERO: usize = 11;
    /// Stated value of `header_zero` (`bytes[9]`). Spec §3.1.
    pub(crate) const HEADER_ZERO_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO: usize = 20;
    /// Stated value of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO_VALUE: u8 = 0;
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 21;
    /// Stated value of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER_VALUE: u8 = 1;
    /// Offset of `first_reference` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 22;
    /// Offset of `first_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const FIRST_PADDING: usize = 26;
    /// Stated value of `first_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const FIRST_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `source_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_CODE: usize = 32;
    /// Offset of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER: usize = 36;
    /// Stated value of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER_VALUE: u8 = 1;
    /// Offset of `second_reference` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_REFERENCE: usize = 37;
    /// Offset of `second_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_PADDING: usize = 41;
    /// Stated value of `second_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `identity_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_LENGTH: usize = 47;
    /// Stated value of `identity_length` (`u32`). Spec §3.1.
    pub(crate) const IDENTITY_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `identity` (`bytes[72]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const IDENTITY: usize = 51;
    /// Offset of `tail_zero` (`bytes[3]`). Spec §3.1.
    pub(crate) const TAIL_ZERO: usize = 123;
    /// Stated value of `tail_zero` (`bytes[3]`). Spec §3.1.
    pub(crate) const TAIL_ZERO_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
}

/// Byte offsets for the `align_scope_extended_prefix` record.
///
/// Spec §3.1. Record length 130 B.
pub(crate) mod align_scope_extended_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 130;
    /// Offset of `extra_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTRA_CODE: usize = 20;
    /// Stated value of `extra_code` (`u32`). Spec §3.1.
    pub(crate) const EXTRA_CODE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `align_constructor` record.
///
/// Spec §3.1. Record length 293 B.
pub(crate) mod align_constructor {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 293;
    /// Offset of `header_zero` (`bytes[20]`). Spec §3.1.
    pub(crate) const HEADER_ZERO: usize = 11;
    /// Stated value of `header_zero` (`bytes[20]`). Spec §3.1.
    pub(crate) const HEADER_ZERO_VALUE: [u8; 20] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER: usize = 31;
    /// Stated value of `first_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MARKER_VALUE: u8 = 1;
    /// Offset of `first_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_WORD: usize = 32;
    /// Offset of `first_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const FIRST_PADDING: usize = 36;
    /// Stated value of `first_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const FIRST_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_MARKER: usize = 42;
    /// Offset of `second_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_WORD: usize = 43;
    /// Offset of `second_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_PADDING: usize = 47;
    /// Stated value of `second_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `third_marker` (`u8`). Spec §3.1.
    pub(crate) const THIRD_MARKER: usize = 53;
    /// Offset of `third_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const THIRD_WORD: usize = 54;
    /// Offset of `third_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const THIRD_PADDING: usize = 58;
    /// Stated value of `third_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const THIRD_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `first_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_CODE: usize = 64;
    /// Offset of `fourth_marker` (`u8`). Spec §3.1.
    pub(crate) const FOURTH_MARKER: usize = 68;
    /// Offset of `fourth_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FOURTH_WORD: usize = 69;
    /// Offset of `fourth_padding` (`bytes[10]`). Spec §3.1.
    pub(crate) const FOURTH_PADDING: usize = 73;
    /// Stated value of `fourth_padding` (`bytes[10]`). Spec §3.1.
    pub(crate) const FOURTH_PADDING_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_CODE: usize = 83;
    /// Offset of `matrix_zero` (`bytes[1]`). Spec §3.1.
    pub(crate) const MATRIX_ZERO: usize = 87;
    /// Stated value of `matrix_zero` (`bytes[1]`). Spec §3.1.
    pub(crate) const MATRIX_ZERO_VALUE: [u8; 1] = [0x00];
    /// Offset of `matrix_scalars` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX_SCALARS: usize = 88;
    /// Offset of `matrix_tail_zero` (`bytes[2]`). Spec §3.1.
    pub(crate) const MATRIX_TAIL_ZERO: usize = 216;
    /// Stated value of `matrix_tail_zero` (`bytes[2]`). Spec §3.1.
    pub(crate) const MATRIX_TAIL_ZERO_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `third_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const THIRD_CODE: usize = 218;
    /// Offset of `owner_zero` (`bytes[1]`). Spec §3.1.
    pub(crate) const OWNER_ZERO: usize = 222;
    /// Stated value of `owner_zero` (`bytes[1]`). Spec §3.1.
    pub(crate) const OWNER_ZERO_VALUE: [u8; 1] = [0x00];
    /// Offset of `owner_marker` (`u8`). Spec §3.1.
    pub(crate) const OWNER_MARKER: usize = 223;
    /// Offset of `owner_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_WORD: usize = 224;
    /// Offset of `owner_padding` (`bytes[13]`). Spec §3.1.
    pub(crate) const OWNER_PADDING: usize = 228;
    /// Stated value of `owner_padding` (`bytes[13]`). Spec §3.1.
    pub(crate) const OWNER_PADDING_VALUE: [u8; 13] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `first_scalar_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SCALAR_CODE: usize = 241;
    /// Offset of `scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SCALAR: usize = 245;
    /// Offset of `second_scalar_code` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SCALAR_CODE: usize = 253;
    /// Offset of `first_companion_marker` (`u8`). Spec §3.1.
    pub(crate) const FIRST_COMPANION_MARKER: usize = 257;
    /// Offset of `first_companion_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_COMPANION_WORD: usize = 258;
    /// Offset of `first_companion_padding` (`bytes[7]`). Spec §3.1.
    pub(crate) const FIRST_COMPANION_PADDING: usize = 262;
    /// Stated value of `first_companion_padding` (`bytes[7]`). Spec §3.1.
    pub(crate) const FIRST_COMPANION_PADDING_VALUE: [u8; 7] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_companion_marker` (`u8`). Spec §3.1.
    pub(crate) const SECOND_COMPANION_MARKER: usize = 269;
    /// Offset of `second_companion_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_COMPANION_WORD: usize = 270;
    /// Offset of `second_companion_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION_PADDING: usize = 274;
    /// Stated value of `second_companion_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_COMPANION_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `repeated_owner_marker` (`u8`). Spec §3.1.
    pub(crate) const REPEATED_OWNER_MARKER: usize = 280;
    /// Offset of `repeated_owner_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REPEATED_OWNER_WORD: usize = 281;
    /// Offset of `repeated_owner_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const REPEATED_OWNER_PADDING: usize = 285;
    /// Stated value of `repeated_owner_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const REPEATED_OWNER_PADDING_VALUE: [u8; 8] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `sketch_null_compact_member_head` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_null_compact_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Stated value of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 21;
    /// Stated value of `flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const FLAGS_VALUE: [u8; 2] = [0x01, 0x00];
    /// Offset of `closing_reference` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_REFERENCE: usize = 23;
}

/// Byte offsets for the `sketch_null_explicit_member_head` record.
///
/// Spec §3.1. Record length 152 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_null_explicit_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 152;
    /// Offset of `zero_run` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
    /// Offset of `padding` (`u8`). Spec §3.1.
    pub(crate) const PADDING: usize = 150;
    /// Offset of `closing_reference` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_REFERENCE: usize = 151;
}

/// Byte offsets for the `sketch_explicit_member_head` record.
///
/// Spec §3.1. Record length 162 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_explicit_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 162;
    /// Offset of `zero_run` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
    /// Offset of `padding` (`u8`). Spec §3.1.
    pub(crate) const PADDING: usize = 150;
    /// Offset of `closing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CLOSING_REFERENCE: usize = 151;
}

/// Byte offsets for the `sketch_typed_explicit_member_head` record.
///
/// Spec §3.1. Record length 202 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_typed_explicit_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 202;
    /// Offset of `zero_run` (`bytes[11]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
    /// Offset of `padding` (`u8`). Spec §3.1.
    pub(crate) const PADDING: usize = 150;
    /// Offset of `closing_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const CLOSING_REFERENCE: usize = 151;
}

/// Byte offsets for the `sketch_typed_compact_member_head` record.
///
/// Spec §3.1. Record length 74 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_typed_compact_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 74;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Stated value of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 21;
    /// Stated value of `flags` (`bytes[2]`). Spec §3.1.
    pub(crate) const FLAGS_VALUE: [u8; 2] = [0x01, 0x00];
    /// Offset of `reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const REFERENCE: usize = 23;
}

/// Byte offsets for the `base_feature_component_aggregate_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 892 B.
///
/// ```text
/// Component aggregate of type `E03784ED-5E19-4E14-B9F2-3B07017018CD`, type version `23`, with property-group count `G = 0`, through the code-unit count of the component name. A property group is inserted at offset 122 and moves every later offset by its length.
/// ```
pub(crate) mod base_feature_component_aggregate_prefix {
    /// Offset of `record_8ef00d65` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_8EF00D65: usize = 30;
    /// Offset of `record_878c70a7` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_878C70A7: usize = 41;
    /// Offset of `record_1e650ea7` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_1E650EA7: usize = 52;
    /// Offset of `record_f670456d` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_F670456D: usize = 63;
    /// Offset of `record_b4cde096` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_B4CDE096: usize = 74;
    /// Offset of `origin_container` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN_CONTAINER: usize = 85;
    /// Offset of `record_64435f6e` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_64435F6E: usize = 96;
    /// Offset of `record_bf7a6b8b` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_BF7A6B8B: usize = 107;
    /// Offset of `next_persistent_identity` (`u64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const NEXT_PERSISTENT_IDENTITY: usize = 122;
    /// Offset of `record_ad3f9695` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_AD3F9695: usize = 130;
    /// Offset of `parameter_body_owner` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PARAMETER_BODY_OWNER: usize = 141;
    /// Offset of `record_91461d14` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_91461D14: usize = 152;
    /// Offset of `arrangements_container_code_units` (`bytes[42]`). Spec §Records of a Base Feature design.
    pub(crate) const ARRANGEMENTS_CONTAINER_CODE_UNITS: usize = 171;
    /// Offset of `record_60f93de2` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_60F93DE2: usize = 213;
    /// Offset of `timeline_context` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const TIMELINE_CONTEXT: usize = 224;
    /// Offset of `record_7e84430b` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_7E84430B: usize = 235;
    /// Offset of `record_fa21074e` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_FA21074E: usize = 247;
    /// Offset of `record_3978701c` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_3978701C: usize = 259;
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 276;
    /// Offset of `record_0c5dab90` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0C5DAB90: usize = 295;
    /// Offset of `record_47c245a2` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_47C245A2: usize = 306;
    /// Offset of `minus_one` (`f64[4]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const MINUS_ONE: usize = 317;
    /// Offset of `record_ac202226` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_AC202226: usize = 349;
    /// Offset of `record_596c8b98` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_596C8B98: usize = 360;
    /// Offset of `design_body_owner` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_BODY_OWNER: usize = 371;
    /// Offset of `record_0dbf95ed` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0DBF95ED: usize = 382;
    /// Offset of `record_fcb17d75` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_FCB17D75: usize = 393;
    /// Offset of `record_77ef6384` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_77EF6384: usize = 404;
    /// Offset of `parameter_collection` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PARAMETER_COLLECTION: usize = 415;
    /// Offset of `record_30dcfc57` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_30DCFC57: usize = 427;
    /// Offset of `sketch_collection` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const SKETCH_COLLECTION: usize = 438;
    /// Offset of `record_372234a0` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_372234A0: usize = 449;
    /// Offset of `record_a8635b5f` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_A8635B5F: usize = 460;
    /// Offset of `colour` (`f32[4]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const COLOUR: usize = 476;
    /// Offset of `material_asset_manager` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_ASSET_MANAGER: usize = 492;
    /// Offset of `material_guid_code_units` (`bytes[72]`). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_GUID_CODE_UNITS: usize = 507;
    /// Offset of `material_library_code_units` (`bytes[72]`). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_LIBRARY_CODE_UNITS: usize = 583;
    /// Offset of `material_name_code_units` (`bytes[34]`). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_NAME_CODE_UNITS: usize = 663;
    /// Offset of `record_f9cb8717` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_F9CB8717: usize = 698;
    /// Offset of `first_lowercase_guid_code_units` (`bytes[72]`). Spec §Records of a Base Feature design.
    pub(crate) const FIRST_LOWERCASE_GUID_CODE_UNITS: usize = 713;
    /// Offset of `act_component_record` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ACT_COMPONENT_RECORD: usize = 785;
    /// Offset of `component_naming_space` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_NAMING_SPACE: usize = 800;
    /// Offset of `second_lowercase_guid_code_units` (`bytes[72]`). Spec §Records of a Base Feature design.
    pub(crate) const SECOND_LOWERCASE_GUID_CODE_UNITS: usize = 816;
    /// Offset of `component_name_length` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_NAME_LENGTH: usize = 888;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 892] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x80, 0x3f,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x00, 0x00, 0x15, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x11,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 45] = [
        (0, 11),
        (30, 11),
        (41, 11),
        (52, 11),
        (63, 11),
        (74, 11),
        (85, 11),
        (96, 11),
        (107, 11),
        (122, 8),
        (130, 11),
        (141, 11),
        (152, 11),
        (171, 42),
        (213, 11),
        (224, 11),
        (235, 11),
        (247, 11),
        (259, 11),
        (276, 11),
        (295, 11),
        (306, 11),
        (317, 32),
        (349, 11),
        (360, 11),
        (371, 11),
        (382, 11),
        (393, 11),
        (404, 11),
        (415, 11),
        (427, 11),
        (438, 11),
        (449, 11),
        (460, 11),
        (476, 16),
        (492, 11),
        (507, 72),
        (583, 72),
        (663, 34),
        (698, 11),
        (713, 72),
        (785, 15),
        (800, 11),
        (816, 72),
        (888, 4),
    ];
}

/// Byte offsets for the `base_feature_origin_point` record.
///
/// Spec §Records of a Base Feature design. Record length 165 B.
///
/// ```text
/// Origin record with the shared head and tail of the origin records and its geometry.
/// ```
pub(crate) mod base_feature_origin_point {
    /// Offset of `point` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const POINT: usize = 77;
    /// Offset of `name_code_units` (`bytes[2]`). Spec §Records of a Base Feature design.
    pub(crate) const NAME_CODE_UNITS: usize = 115;
    /// Offset of `asset_settings` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ASSET_SETTINGS: usize = 128;
    /// Offset of `origin_container` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN_CONTAINER: usize = 154;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 165] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x45,
        0x6e, 0x74, 0x69, 0x74, 0x79, 0x47, 0x65, 0x6e, 0x65, 0x73, 0x69, 0x73, 0x17, 0x00, 0x00,
        0x00, 0x49, 0x6e, 0x74, 0x72, 0x69, 0x6e, 0x73, 0x69, 0x63, 0x4d, 0x65, 0x74, 0x61, 0x54,
        0x79, 0x70, 0x65, 0x75, 0x69, 0x6e, 0x74, 0x36, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0xff, 0xff, 0xff, 0xff, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 5] =
        [(0, 11), (77, 24), (115, 2), (128, 11), (154, 11)];
}

/// Byte offsets for the `base_feature_origin_axis` record.
///
/// Spec §Records of a Base Feature design. Record length 205 B.
///
/// ```text
/// Origin record with the shared head and tail of the origin records and its geometry.
/// ```
pub(crate) mod base_feature_origin_axis {
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN: usize = 77;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const DIRECTION: usize = 101;
    /// Offset of `name_code_units` (`bytes[2]`). Spec §Records of a Base Feature design.
    pub(crate) const NAME_CODE_UNITS: usize = 155;
    /// Offset of `asset_settings` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ASSET_SETTINGS: usize = 168;
    /// Offset of `origin_container` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN_CONTAINER: usize = 194;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 205] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x45,
        0x6e, 0x74, 0x69, 0x74, 0x79, 0x47, 0x65, 0x6e, 0x65, 0x73, 0x69, 0x73, 0x17, 0x00, 0x00,
        0x00, 0x49, 0x6e, 0x74, 0x72, 0x69, 0x6e, 0x73, 0x69, 0x63, 0x4d, 0x65, 0x74, 0x61, 0x54,
        0x79, 0x70, 0x65, 0x75, 0x69, 0x6e, 0x74, 0x36, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0xc6, 0x3f, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x02, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
        0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x80, 0x3f, 0x66, 0x66, 0xa6, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 6] =
        [(0, 11), (77, 24), (101, 24), (155, 2), (168, 11), (194, 11)];
}

/// Byte offsets for the `base_feature_origin_plane` record.
///
/// Spec §Records of a Base Feature design. Record length 252 B.
///
/// ```text
/// Origin record with the shared head and tail of the origin records and its geometry.
/// ```
pub(crate) mod base_feature_origin_plane {
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN: usize = 98;
    /// Offset of `u_direction` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const U_DIRECTION: usize = 122;
    /// Offset of `v_direction` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const V_DIRECTION: usize = 146;
    /// Offset of `name_code_units` (`bytes[4]`). Spec §Records of a Base Feature design.
    pub(crate) const NAME_CODE_UNITS: usize = 200;
    /// Offset of `asset_settings` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ASSET_SETTINGS: usize = 215;
    /// Offset of `origin_container` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ORIGIN_CONTAINER: usize = 241;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 252] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x0d, 0x00, 0x00, 0x00, 0x45,
        0x6e, 0x74, 0x69, 0x74, 0x79, 0x47, 0x65, 0x6e, 0x65, 0x73, 0x69, 0x73, 0x17, 0x00, 0x00,
        0x00, 0x49, 0x6e, 0x74, 0x72, 0x69, 0x6e, 0x73, 0x69, 0x63, 0x4d, 0x65, 0x74, 0x61, 0x54,
        0x79, 0x70, 0x65, 0x75, 0x69, 0x6e, 0x74, 0x36, 0x34, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xd0, 0x3f, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0xd0, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff,
        0x01, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 7] = [
        (0, 11),
        (98, 24),
        (122, 24),
        (146, 24),
        (200, 4),
        (215, 11),
        (241, 11),
    ];
}

/// Byte offsets for the `base_feature_act_table_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 33 B.
///
/// ```text
/// ACT table of type `8EF12734-4D22-4F6A-8A80-1462E6B40A13`, through its entry count. The entries and the aspect block follow.
/// ```
pub(crate) mod base_feature_act_table_prefix {
    /// Offset of `entry_count` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_COUNT: usize = 29;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 33] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x08, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54, 0x54, 0x61, 0x62, 0x6c, 0x65, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (29, 4)];
}

/// Byte offsets for the `base_feature_act_components_root` record.
///
/// Spec §Records of a Base Feature design. Record length 75 B.
///
/// ```text
/// ACT components root of type `596618BE-CD74-4BC9-A627-2DA799696C2D`.
/// ```
pub(crate) mod base_feature_act_components_root {
    /// Offset of `component_record` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_RECORD: usize = 63;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 75] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x11, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54, 0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e,
        0x74, 0x73, 0x52, 0x6f, 0x6f, 0x74, 0x00, 0x00, 0x11, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54,
        0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e, 0x74, 0x73, 0x52, 0x6f, 0x6f, 0x74, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (63, 11)];
}

/// Byte offsets for the `base_feature_act_component_record_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 61 B.
///
/// ```text
/// ACT component record of type `D956D02C-2806-4E57-8B2E-EFA323A5C2B8`, through the code-unit count of the component name.
/// ```
pub(crate) mod base_feature_act_component_record_prefix {
    /// Offset of `naming_space_link` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const NAMING_SPACE_LINK: usize = 21;
    /// Offset of `key_code_units` (`bytes[6]`). Spec §Records of a Base Feature design.
    pub(crate) const KEY_CODE_UNITS: usize = 36;
    /// Offset of `design_component_aggregate` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_COMPONENT_AGGREGATE: usize = 42;
    /// Offset of `component_name_length` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_NAME_LENGTH: usize = 57;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 61] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 5] =
        [(0, 11), (21, 11), (36, 6), (42, 15), (57, 4)];
}

/// Byte offsets for the `base_feature_act_naming_space_link` record.
///
/// Spec §Records of a Base Feature design. Record length 56 B.
///
/// ```text
/// ACT naming-space link of type `F01D16CF-95D5-4239-A488-00448AC88023`.
/// ```
pub(crate) mod base_feature_act_naming_space_link {
    /// Offset of `design_naming_space` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_NAMING_SPACE: usize = 21;
    /// Offset of `component_record` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_RECORD: usize = 45;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 56] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (21, 15), (45, 11)];
}

/// Byte offsets for the `base_feature_act_instances_root` record.
///
/// Spec §Records of a Base Feature design. Record length 96 B.
///
/// ```text
/// ACT instances root of type `F3E2665C-F3E1-4BA7-8676-8B90579B56D3`.
/// ```
pub(crate) mod base_feature_act_instances_root {
    /// Offset of `instance_root` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const INSTANCE_ROOT: usize = 45;
    /// Offset of `instance_root_repeat` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const INSTANCE_ROOT_REPEAT: usize = 84;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 96] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x10, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54, 0x49, 0x6e, 0x73, 0x74, 0x61, 0x6e, 0x63, 0x65,
        0x73, 0x52, 0x6f, 0x6f, 0x74, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x10, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54, 0x49, 0x6e, 0x73, 0x74, 0x61, 0x6e, 0x63, 0x65,
        0x73, 0x52, 0x6f, 0x6f, 0x74, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (45, 11), (84, 11)];
}

/// Byte offsets for the `base_feature_act_instance_root` record.
///
/// Spec §Records of a Base Feature design. Record length 200 B.
///
/// ```text
/// ACT instance root of type `96E1B59A-1989-4493-AA92-67E6072135F6`.
/// ```
pub(crate) mod base_feature_act_instance_root {
    /// Offset of `instance_root_self` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const INSTANCE_ROOT_SELF: usize = 134;
    /// Offset of `component_record` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_RECORD: usize = 146;
    /// Offset of `key_code_units` (`bytes[6]`). Spec §Records of a Base Feature design.
    pub(crate) const KEY_CODE_UNITS: usize = 161;
    /// Offset of `design_root_instance` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_ROOT_INSTANCE: usize = 168;
    /// Offset of `component_record_repeat` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_RECORD_REPEAT: usize = 187;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 200] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0f, 0x00, 0x00, 0x00, 0x41, 0x43, 0x54, 0x49, 0x6e, 0x73, 0x74, 0x61, 0x6e, 0x63, 0x65,
        0x52, 0x6f, 0x6f, 0x74, 0x00, 0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x0a, 0x00, 0x00, 0x00,
        0x41, 0x70, 0x70, 0x65, 0x61, 0x72, 0x61, 0x6e, 0x63, 0x65, 0x08, 0x00, 0x00, 0x00, 0x47,
        0x65, 0x6f, 0x6d, 0x65, 0x74, 0x72, 0x79, 0x10, 0x00, 0x00, 0x00, 0x50, 0x68, 0x79, 0x73,
        0x69, 0x63, 0x61, 0x6c, 0x4d, 0x61, 0x74, 0x65, 0x72, 0x69, 0x61, 0x6c, 0x0a, 0x00, 0x00,
        0x00, 0x50, 0x72, 0x6f, 0x70, 0x65, 0x72, 0x74, 0x69, 0x65, 0x73, 0x0f, 0x00, 0x00, 0x00,
        0x53, 0x74, 0x72, 0x75, 0x63, 0x74, 0x75, 0x72, 0x65, 0x43, 0x68, 0x61, 0x6e, 0x67, 0x65,
        0x09, 0x00, 0x00, 0x00, 0x54, 0x72, 0x61, 0x6e, 0x73, 0x66, 0x6f, 0x72, 0x6d, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 6] = [
        (0, 11),
        (134, 11),
        (146, 11),
        (161, 6),
        (168, 15),
        (187, 11),
    ];
}

/// Byte offsets for the `base_feature_act_aspect_entry_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 25 B.
///
/// ```text
/// ACT aspect entry through its aspect count. The aspect pairs and the key follow.
/// ```
pub(crate) mod base_feature_act_aspect_entry_prefix {
    /// Offset of `aspect_count` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const ASPECT_COUNT: usize = 21;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 25] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (21, 4)];
}

/// Byte offsets for the `component_record_with_item` record.
///
/// Spec §3.1. Record length 88 B.
///
/// ```text
/// The typed-reference form and the form with three bytes after the aggregate store the fields after the aggregate reference at other offsets.
/// ```
pub(crate) mod component_record_with_item {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 21;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `aggregate_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AGGREGATE_REFERENCE: usize = 22;
}

/// Byte offsets for the `derived_base_owner_reference` record.
///
/// Spec §3.1. Record length 70 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of a derived base scope whose references use the eleven-byte form and that has two body references; each further body moves the fields by 30 bytes. The 711-, 707-, and 491-byte typed-reference forms store other fields here. The same eleven bytes repeat twelve bytes before the frame end, followed by u8 0.
/// ```
pub(crate) mod derived_base_owner_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 70;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 59;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 60;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_RUN_2: usize = 68;
}

/// Byte offsets for the `derived_base_mirror_scope` record.
///
/// Spec §3.1. Record length 664 B.
pub(crate) mod derived_base_mirror_scope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 664;
    /// Offset of `body_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT: usize = 20;
    /// Stated value of `body_reference_count` (`u32`). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `first_body_reference` (`bytes[15]`). Spec §3.1.
    pub(crate) const FIRST_BODY_REFERENCE: usize = 24;
    /// Offset of `result_body_reference` (`bytes[15]`). Spec §3.1.
    pub(crate) const RESULT_BODY_REFERENCE: usize = 39;
    /// Offset of `companion_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const COMPANION_REFERENCE: usize = 621;
    /// Offset of `closing_zeroes` (`bytes[2]`). Spec §3.1.
    pub(crate) const CLOSING_ZEROES: usize = 632;
    /// Offset of `paired_header` (`bytes[30]`). Spec §3.1.
    pub(crate) const PAIRED_HEADER: usize = 634;
}

/// Byte offsets for the `derived_base_mirror_companion` record.
///
/// Spec §3.1. Record length 115 B.
pub(crate) mod derived_base_mirror_companion {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 115;
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 31;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 69;
    /// Offset of `repeated_scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const REPEATED_SCOPE_REFERENCE: usize = 88;
}

/// Byte offsets for the `local_component_occurrence_empty_attributes_prefix` record.
///
/// Spec §3.1. Record length 213 B.
///
/// ```text
/// Offsets are relative to the indexed header. The identity or matrix tail follows at offset 213.
/// ```
pub(crate) mod local_component_occurrence_empty_attributes_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 213;
    /// Offset of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER: usize = 39;
    /// Stated value of `attributes_marker` (`u8`). Spec §3.1.
    pub(crate) const ATTRIBUTES_MARKER_VALUE: u8 = 1;
    /// Offset of `attribute_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ATTRIBUTE_COUNT: usize = 40;
    /// Stated value of `attribute_count` (`u32`). Spec §3.1.
    pub(crate) const ATTRIBUTE_COUNT_VALUE: u32 = 0x0000_0000;
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 48;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 124;
}

/// Byte offsets for the `thread_extended_scope_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// Offsets are relative to the primary Thread indexed header. The 16-byte entries start at offset 34, and the LP-UTF16 thread class follows them.
/// ```
pub(crate) mod thread_extended_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 34;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `fixed_scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const FIXED_SCALAR: usize = 21;
    /// Offset of `external_flag` (`u8`). Spec §3.1.
    pub(crate) const EXTERNAL_FLAG: usize = 29;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_COUNT: usize = 30;
}

/// Byte offsets for the `thread_extended_standard_trailer` record.
///
/// Spec §3.1. Record length 24 B.
pub(crate) mod thread_extended_standard_trailer {
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 0;
    /// Stated value of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG_VALUE: u8 = 0;
    /// Offset of `length_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const LENGTH_REFERENCE: usize = 1;
    /// Offset of `offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OFFSET_REFERENCE: usize = 12;
    /// Offset of `right_handed` (`u8`). Spec §3.1.
    pub(crate) const RIGHT_HANDED: usize = 23;
}

/// Byte offsets for the `thread_standard_typed_owners_trailer` record.
///
/// Spec §3.1. Record length 108 B.
pub(crate) mod thread_standard_typed_owners_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 108;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 0;
    /// Stated value of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG_VALUE: u8 = 0;
    /// Offset of `length_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const LENGTH_REFERENCE: usize = 1;
    /// Offset of `offset_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OFFSET_REFERENCE: usize = 52;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 103;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 104;
}

/// Byte offsets for the `thread_extended_compact_trailer` record.
///
/// Spec §3.1. Record length 34 B.
pub(crate) mod thread_extended_compact_trailer {
    /// Offset of `length_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const LENGTH_REFERENCE: usize = 11;
    /// Offset of `offset_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OFFSET_REFERENCE: usize = 22;
    /// Offset of `right_handed` (`u8`). Spec §3.1.
    pub(crate) const RIGHT_HANDED: usize = 33;
}

/// Byte offsets for the `configuration_root_prefix` record.
///
/// Spec §1.2. Record length 57 B.
///
/// ```text
/// Offsets are relative to the record's indexed header. The LP-UTF16 table id begins at the end of the prefix.
/// ```
pub(crate) mod configuration_root_prefix {
    /// Record length in bytes. Spec §1.2.
    pub(crate) const LEN: usize = 57;
    /// Offset of `zero_u32` (`u32`, little-endian). Spec §1.2.
    pub(crate) const ZERO_U32: usize = 11;
    /// Stated value of `zero_u32` (`u32`). Spec §1.2.
    pub(crate) const ZERO_U32_VALUE: u32 = 0x0000_0000;
    /// Offset of `key_length` (`u32`, little-endian). Spec §1.2.
    pub(crate) const KEY_LENGTH: usize = 15;
    /// Stated value of `key_length` (`u32`). Spec §1.2.
    pub(crate) const KEY_LENGTH_VALUE: u32 = 0x0000_0017;
    /// Offset of `key` (`bytes[23]`). Spec §1.2.
    pub(crate) const KEY: usize = 19;
    /// Offset of `zero_run_11` (`bytes[11]`). Spec §1.2.
    pub(crate) const ZERO_RUN_11: usize = 42;
    /// Offset of `constant_one` (`u32`, little-endian). Spec §1.2.
    pub(crate) const CONSTANT_ONE: usize = 53;
    /// Stated value of `constant_one` (`u32`). Spec §1.2.
    pub(crate) const CONSTANT_ONE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `snapshot_body_map_plain_prefix` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the snapshot map's bare entity header. The companion reference has two trailing zeros.
/// ```
pub(crate) mod snapshot_body_map_plain_prefix {
    /// Stated value of `tag_length` (`u32`). Spec §3.1.
    pub(crate) const TAG_LENGTH_VALUE: u32 = 0x0000_0003;
    /// Offset of `class_tag` (`bytes[3]`). Spec §3.1.
    pub(crate) const CLASS_TAG: usize = 4;
    /// Offset of `entity_id` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ENTITY_ID: usize = 7;
    /// Offset of `reserved_zero_run` (`bytes[6]`). Spec §3.1.
    pub(crate) const RESERVED_ZERO_RUN: usize = 15;
    /// Stated value of `reserved_zero_run` (`bytes[6]`). Spec §3.1.
    pub(crate) const RESERVED_ZERO_RUN_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `companion_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const COMPANION_REFERENCE: usize = 21;
}

/// Byte offsets for the `snapshot_body_map_plain_tail` record.
///
/// Spec §3.1. Record length 16 B.
///
/// ```text
/// Offsets are relative to the end of the counted pair run. UTF-16LE basename code units follow the character count.
/// ```
pub(crate) mod snapshot_body_map_plain_tail {
    /// Stated value of `reserved_zero` (`u8`). Spec §3.1.
    pub(crate) const RESERVED_ZERO_VALUE: u8 = 0;
}

/// Byte offsets for the `dimension_annotation_metadata_header` record.
///
/// Spec §3.1. Record length 5 B.
///
/// ```text
/// Starts immediately after the annotation operand run. Count zero ends the metadata block.
/// ```
pub(crate) mod dimension_annotation_metadata_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 5;
}

/// Byte offsets for the `dimension_annotation_payload_points` record.
///
/// Spec §3.1. Record length 48 B.
///
/// ```text
/// Offsets are relative to the start of the annotation byte payload of a two-point Linear Dimension frame whose payload holds at least 48 bytes. The rest of the payload follows the two points.
/// ```
pub(crate) mod dimension_annotation_payload_points {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 48;
    /// Offset of `first_point` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const FIRST_POINT: usize = 0;
    /// Offset of `second_point` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const SECOND_POINT: usize = 24;
}

/// Byte offsets for the `dimension_annotation_absent_metadata` record.
///
/// Spec §3.1. Record length 1 B.
///
/// ```text
/// Starts immediately after the annotation operand run. The annotation byte payload follows it.
/// ```
pub(crate) mod dimension_annotation_absent_metadata {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 1;
    /// Stated value of `present` (`u8`). Spec §3.1.
    pub(crate) const PRESENT_VALUE: u8 = 0;
}

/// Byte offsets for the `dimension_annotation_genesis_metadata` record.
///
/// Spec §3.1. Record length 57 B.
///
/// ```text
/// Starts immediately after the annotation operand run. The two LP-ASCII fields include their u32 lengths.
/// ```
pub(crate) mod dimension_annotation_genesis_metadata {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 57;
}

/// Byte offsets for the `pathless_external_placement_prefix` record.
///
/// Spec §1.4. Record length 25 B.
///
/// ```text
/// Prefix through the control word; the metadata UUIDs follow.
/// ```
pub(crate) mod pathless_external_placement_prefix {
    /// Offset of `empty_name` (`u32`, little-endian). Spec §1.4.
    pub(crate) const EMPTY_NAME: usize = 15;
    /// Offset of `control` (`u32`, little-endian). Spec §1.4.
    pub(crate) const CONTROL: usize = 21;
    /// Stated value of `control` (`u32`). Spec §1.4.
    pub(crate) const CONTROL_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `manifest_lineage_suffix` record.
///
/// Spec §1.3. Record length 10 B.
///
/// ```text
/// Offsets are relative to the end of the terminal lineage URN payload.
/// ```
pub(crate) mod manifest_lineage_suffix {
    /// Stated value of `bytes` (`bytes[10]`). Spec §1.3.
    pub(crate) const BYTES_VALUE: [u8; 10] = *b"H\0A\0A\0H\0A\0";
}

/// Byte offsets for the `assembly_version_three_prefix` record.
///
/// Spec §Assembly operands. Record length 21 B.
pub(crate) mod assembly_version_three_prefix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 21;
    /// Stated value of `zero_run` (`bytes[9]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `assembly_version_four_prologue` record.
///
/// Spec §Assembly operands. Record length 32 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header of a compact version-4 Assemble scope. The first connector reference follows the prologue.
/// ```
pub(crate) mod assembly_version_four_prologue {
    /// Stated value of `prologue_zeros` (`bytes[8]`). Spec §Assembly operands.
    pub(crate) const PROLOGUE_ZEROS_VALUE: [u8; 8] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `assembly_version_five_scope` record.
///
/// Spec §Assembly operands. Record length 945 B.
///
/// ```text
/// Expanded prologue, two explicit matrices, and sixteen plain reference-table entries.
/// ```
pub(crate) mod assembly_version_five_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 945;
    /// Stated value of `zero_run_26` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_26_VALUE: [u8; 11] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `first_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_REFERENCE: usize = 37;
    /// Stated value of `first_frame_zeros` (`bytes[6]`). Spec §Assembly operands.
    pub(crate) const FIRST_FRAME_ZEROS_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `first_matrix` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_MATRIX: usize = 55;
    /// Offset of `second_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_REFERENCE: usize = 259;
    /// Offset of `second_matrix` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_MATRIX: usize = 277;
    /// Stated value of `angle_zeros` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ANGLE_ZEROS_VALUE: [u8; 2] = [0x00, 0x00];
}

/// Byte offsets for the `assembly_wide_null_matrix_locator` record.
///
/// Spec §Assembly operands. Record length 215 B.
///
/// ```text
/// Registered locator versions 4 and 5 share the suffix. Version-four admission leaves bytes 22 through 55 unconstrained.
/// ```
pub(crate) mod assembly_wide_null_matrix_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 215;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 57;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §Assembly operands.
    pub(crate) const TRANSFORM: usize = 58;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 187;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 198;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 209;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 213;
}

/// Byte offsets for the `assembly_locator_prefix_two` record.
///
/// Spec §Assembly operands.
pub(crate) mod assembly_locator_prefix_two {
    /// Stated value of `word` (`u32`). Spec §Assembly operands.
    pub(crate) const WORD_VALUE: u32 = 0x0000_0002;
}

/// Byte offsets for the `assembly_locator_prefix_three` record.
///
/// Spec §Assembly operands.
pub(crate) mod assembly_locator_prefix_three {
    /// Stated value of `word` (`u32`). Spec §Assembly operands.
    pub(crate) const WORD_VALUE: u32 = 0x0000_0003;
}

/// Byte offsets for the `assembly_wide_null_identity_87` record.
///
/// Spec §Assembly operands. Record length 87 B.
pub(crate) mod assembly_wide_null_identity_87 {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 87;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 57;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 59;
    /// Offset of `wrapper_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const WRAPPER_REFERENCE: usize = 70;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const DISCRIMINATOR: usize = 81;
    /// Offset of `zero_tail` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const ZERO_TAIL: usize = 85;
}

/// Byte offsets for the `legacy_attributed_external_placement_identity_control` record.
///
/// Spec §1.4. Record length 2 B.
///
/// ```text
/// Offsets are relative to the byte after the complete three-property attribute block. The identity selector is 1.
/// ```
pub(crate) mod legacy_attributed_external_placement_identity_control {
    /// Stated value of `control` (`u16`). Spec §1.4.
    pub(crate) const CONTROL_VALUE: u16 = 0x0001;
}

/// Byte offsets for the `scene_override_prefix` record.
///
/// Spec §1.1.4. Record length 181 B.
pub(crate) mod scene_override_prefix {
    /// Record length in bytes. Spec §1.1.4.
    pub(crate) const LEN: usize = 181;
    /// Stated value of `prologue` (`bytes[5]`). Spec §1.1.4.
    pub(crate) const PROLOGUE_VALUE: [u8; 5] = [0x00, 0x00, 0x00, 0x00, 0x01];
    /// Stated value of `path_markers` (`bytes[2]`). Spec §1.1.4.
    pub(crate) const PATH_MARKERS_VALUE: [u8; 2] = [0x01, 0x01];
}

/// Byte offsets for the `scene_record_index` record.
///
/// Spec §1.1.4. Record length 12 B.
pub(crate) mod scene_record_index {
    /// Record length in bytes. Spec §1.1.4.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `class_349_two_sided_through_all_extrude_frame` record.
///
/// Spec §3.1. Record length 496 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The paired class-262 header follows this complete frame.
/// ```
pub(crate) mod class_349_two_sided_through_all_extrude_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 496;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Stated value of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Stated value of `prefix_constant` (`u32`). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 24;
    /// Stated value of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
    /// Stated value of `operation` (`u32`). Spec §3.1.
    pub(crate) const OPERATION_VALUE: u32 = 0x0000_0002;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const DIRECTION: usize = 31;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0002;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FACE_EXTEND: usize = 35;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0000;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_REVERSED: usize = 39;
    /// Stated value of `direction_reversed` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_REVERSED_VALUE: u8 = 0;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    pub(crate) const GEOMETRY_KIND: usize = 40;
    /// Stated value of `geometry_kind` (`u8`). Spec §3.1.
    pub(crate) const GEOMETRY_KIND_VALUE: u8 = 1;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    pub(crate) const START_SUPPORT: usize = 41;
    /// Stated value of `start_support` (`u8`). Spec §3.1.
    pub(crate) const START_SUPPORT_VALUE: u8 = 0;
    /// Offset of `normal_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const NORMAL_PADDING: usize = 42;
    /// Stated value of `normal_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const NORMAL_PADDING_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 45;
    /// Offset of `absent_slots` (`bytes[3]`). Spec §3.1.
    pub(crate) const ABSENT_SLOTS: usize = 69;
    /// Stated value of `absent_slots` (`bytes[3]`). Spec §3.1.
    pub(crate) const ABSENT_SLOTS_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 72;
    /// Offset of `second_body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_BODY_GROUP_REFERENCE: usize = 83;
    /// Offset of `first_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_TAPER_REFERENCE: usize = 94;
    /// Offset of `first_body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_BODY_GROUP_REFERENCE: usize = 105;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 116;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `extent_separator` (`bytes[9]`). Spec §3.1.
    pub(crate) const EXTENT_SEPARATOR: usize = 120;
    /// Stated value of `extent_separator` (`bytes[9]`). Spec §3.1.
    pub(crate) const EXTENT_SEPARATOR_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 129;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `second_taper_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_PADDING: usize = 133;
    /// Stated value of `second_taper_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_REFERENCE: usize = 139;
    /// Offset of `profile_group_padding` (`bytes[5]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_PADDING: usize = 150;
    /// Stated value of `profile_group_padding` (`bytes[5]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_PADDING_VALUE: [u8; 5] = [0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `profile_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT: usize = 155;
    /// Stated value of `profile_group_count` (`u32`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 159;
    /// Offset of `body_group_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const BODY_GROUP_PADDING: usize = 170;
    /// Stated value of `body_group_padding` (`bytes[8]`). Spec §3.1.
    pub(crate) const BODY_GROUP_PADDING_VALUE: [u8; 8] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `body_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_GROUP_COUNT: usize = 178;
    /// Stated value of `body_group_count` (`u32`). Spec §3.1.
    pub(crate) const BODY_GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_GROUP_REFERENCE: usize = 182;
    /// Offset of `null_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const NULL_GUID: usize = 193;
    /// Offset of `reference_count_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_PADDING: usize = 269;
    /// Stated value of `reference_count_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_PADDING_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 272;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_000b;
    /// Offset of `reference_table` (`bytes[121]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const REFERENCE_TABLE: usize = 276;
    /// Offset of `history_state` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const HISTORY_STATE: usize = 397;
    /// Offset of `feature_kind` (`bytes[18]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FEATURE_KIND: usize = 401;
    /// Offset of `feature_ordinal` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const FEATURE_ORDINAL: usize = 419;
    /// Offset of `previous_history_state` (`u32`, little-endian). Spec §3.1.
    #[cfg(test)]
    pub(crate) const PREVIOUS_HISTORY_STATE: usize = 450;
}

/// Byte offsets for the `surface_boundary_group_tail_88` record.
///
/// Spec §3.1. Record length 88 B.
///
/// ```text
/// Offsets are relative to the end of the boundary-carrier member run. The same-index paired header begins at offset 88.
/// ```
pub(crate) mod surface_boundary_group_tail_88 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 88;
    /// Offset of `absent_optional_references` (`bytes[2]`). Spec §3.1.
    pub(crate) const ABSENT_OPTIONAL_REFERENCES: usize = 0;
    /// Offset of `trailing_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TRAILING_COUNT: usize = 2;
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 6;
    /// Offset of `role` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ROLE: usize = 17;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 25;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 35;
    /// Offset of `tolerance` (`f64`, little-endian). Spec §3.1.
    pub(crate) const TOLERANCE: usize = 39;
    /// Offset of `ordinal_copy` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL_COPY: usize = 47;
    /// Offset of `second_next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_NEXT_REFERENCE: usize = 51;
    /// Offset of `flag_prefix` (`u8`). Spec §3.1.
    pub(crate) const FLAG_PREFIX: usize = 62;
    /// Offset of `variant` (`u8`). Spec §3.1.
    pub(crate) const VARIANT: usize = 63;
    /// Offset of `closing_flag` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_FLAG: usize = 64;
    /// Offset of `next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NEXT_REFERENCE: usize = 65;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 76;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 77;
}

/// Byte offsets for the `surface_boundary_group_tail_87` record.
///
/// Spec §3.1. Record length 87 B.
///
/// ```text
/// Offsets are relative to the end of the boundary-carrier member run. The same-index paired header begins at offset 87.
/// ```
pub(crate) mod surface_boundary_group_tail_87 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 87;
    /// Offset of `absent_optional_references` (`bytes[2]`). Spec §3.1.
    pub(crate) const ABSENT_OPTIONAL_REFERENCES: usize = 0;
    /// Offset of `trailing_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TRAILING_COUNT: usize = 2;
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 6;
    /// Offset of `role` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ROLE: usize = 17;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 25;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 35;
    /// Offset of `tolerance` (`f64`, little-endian). Spec §3.1.
    pub(crate) const TOLERANCE: usize = 39;
    /// Offset of `ordinal_copy` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL_COPY: usize = 47;
    /// Offset of `second_next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_NEXT_REFERENCE: usize = 51;
    /// Offset of `variant` (`u8`). Spec §3.1.
    pub(crate) const VARIANT: usize = 62;
    /// Offset of `closing_flag` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_FLAG: usize = 63;
    /// Offset of `next_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const NEXT_REFERENCE: usize = 64;
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 75;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_REFERENCE: usize = 76;
}

/// Byte offsets for the `compact_flag_record` record.
///
/// Spec §3.1. Record length 24 B.
///
/// ```text
/// Offsets are relative to the record's indexed header.
/// ```
pub(crate) mod compact_flag_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 21;
    /// Offset of `value` (`u8`). Spec §3.1.
    pub(crate) const VALUE: usize = 22;
    /// Offset of `terminator` (`u8`). Spec §3.1.
    pub(crate) const TERMINATOR: usize = 23;
}

/// Byte offsets for the `reverse_normal_prefix` record.
///
/// Spec §3.1. Record length 115 B.
pub(crate) mod reverse_normal_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 115;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 21;
    /// Stated value of `group_count` (`u32`). Spec §3.1.
    pub(crate) const GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 25;
    /// Offset of `link_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const LINK_GUID: usize = 36;
    /// Offset of `zero_tail` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 112;
}

/// Byte offsets for the `shifted_reverse_normal_prefix` record.
///
/// Spec §3.1. Record length 119 B.
pub(crate) mod shifted_reverse_normal_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 119;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `shift_marker` (`u8`). Spec §3.1.
    pub(crate) const SHIFT_MARKER: usize = 20;
    /// Stated value of `shift_marker` (`u8`). Spec §3.1.
    pub(crate) const SHIFT_MARKER_VALUE: u8 = 1;
    /// Offset of `zero_run_after_marker` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN_AFTER_MARKER: usize = 21;
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 25;
    /// Stated value of `group_count` (`u32`). Spec §3.1.
    pub(crate) const GROUP_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GROUP_REFERENCE: usize = 29;
    /// Offset of `link_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const LINK_GUID: usize = 40;
    /// Offset of `zero_tail` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 116;
}

/// Byte offsets for the `rib_scope_head` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod rib_scope_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
    /// Stated value of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Stated value of `zero_word` (`u32`). Spec §3.1.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `curve_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_COUNT: usize = 25;
}

/// Byte offsets for the `rib_scope_head_no_block` record.
///
/// Spec §3.1. Record length 25 B.
pub(crate) mod rib_scope_head_no_block {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Stated value of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE_VALUE: u8 = 0;
    /// Offset of `curve_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_COUNT: usize = 21;
}

/// Byte offsets for the `web_scope_head` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod web_scope_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
    /// Stated value of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `extended` (`u8`). Spec §3.1.
    pub(crate) const EXTENDED: usize = 25;
    /// Offset of `curve_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_COUNT: usize = 26;
}

/// Byte offsets for the `web_scope_head_no_block` record.
///
/// Spec §3.1. Record length 26 B.
pub(crate) mod web_scope_head_no_block {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 26;
    /// Stated value of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE_VALUE: u8 = 0;
    /// Offset of `extended` (`u8`). Spec §3.1.
    pub(crate) const EXTENDED: usize = 21;
    /// Offset of `curve_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_COUNT: usize = 22;
}

/// Byte offsets for the `rib_curve_entry` record.
///
/// Spec §3.1. Record length 9 B.
pub(crate) mod rib_curve_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 9;
    /// Offset of `curve` (`u64`, little-endian). Spec §3.1.
    pub(crate) const CURVE: usize = 0;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 8;
}

/// Byte offsets for the `rib_wall_controls` record.
///
/// Spec §3.1. Record length 5 B.
pub(crate) mod rib_wall_controls {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 5;
    /// Offset of `control_0` (`u8`). Spec §3.1.
    pub(crate) const CONTROL_0: usize = 0;
    /// Offset of `flipped` (`u8`). Spec §3.1.
    pub(crate) const FLIPPED: usize = 1;
    /// Offset of `control_2` (`u8`). Spec §3.1.
    pub(crate) const CONTROL_2: usize = 2;
    /// Offset of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC: usize = 3;
    /// Offset of `control_4` (`u8`). Spec §3.1.
    pub(crate) const CONTROL_4: usize = 4;
}

/// Byte offsets for the `rib_scope_tail` record.
///
/// Spec §3.1. Record length 98 B.
pub(crate) mod rib_scope_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 98;
    /// Offset of `extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const EXTENT: usize = 0;
    /// Offset of `one_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_WORD: usize = 4;
    /// Stated value of `one_word` (`u32`). Spec §3.1.
    pub(crate) const ONE_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `body_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_GROUP: usize = 8;
    /// Offset of `link_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const LINK_GUID: usize = 19;
    /// Offset of `zero_tail` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 95;
}

/// Byte offsets for the `path_pattern_settings` record.
///
/// Spec §Assembly operands. Record length 136 B.
///
/// ```text
/// Offsets are relative to the record's indexed header. The counted references follow the prefix, and path_pattern_controls follows them.
/// ```
pub(crate) mod path_pattern_settings {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 136;
    /// Offset of `count_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const COUNT_OWNER_REFERENCE: usize = 24;
    /// Offset of `distance_owner_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const DISTANCE_OWNER_REFERENCE: usize = 39;
    /// Offset of `settings_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const SETTINGS_MARKER: usize = 79;
    /// Stated value of `settings_marker` (`u8`). Spec §Assembly operands.
    pub(crate) const SETTINGS_MARKER_VALUE: u8 = 1;
    /// Offset of `flipped` (`u8`). Spec §Assembly operands.
    pub(crate) const FLIPPED: usize = 80;
    /// Offset of `path_oriented` (`u8`). Spec §Assembly operands.
    pub(crate) const PATH_ORIENTED: usize = 81;
    /// Offset of `symmetric` (`u8`). Spec §Assembly operands.
    pub(crate) const SYMMETRIC: usize = 82;
    /// Offset of `path_group_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATH_GROUP_REFERENCE: usize = 83;
    /// Offset of `first_distance` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_DISTANCE: usize = 94;
    /// Offset of `start_fraction` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const START_FRACTION: usize = 124;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 132;
}

/// Byte offsets for the `path_pattern_controls` record.
///
/// Spec §Assembly operands. Record length 25 B.
///
/// ```text
/// Offsets are relative to the end of the counted references of path_pattern_settings. The instance entries follow at offset 25.
/// ```
pub(crate) mod path_pattern_controls {
    /// Offset of `compute_option` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COMPUTE_OPTION: usize = 8;
    /// Offset of `distance_type_marker` (`bytes[4]`). Spec §Assembly operands.
    pub(crate) const DISTANCE_TYPE_MARKER: usize = 16;
    /// Offset of `distance_type` (`u8`). Spec §Assembly operands.
    pub(crate) const DISTANCE_TYPE: usize = 20;
    /// Offset of `instance_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const INSTANCE_COUNT: usize = 21;
}

/// Byte offsets for the `path_pattern_start` record.
///
/// Spec §Assembly operands. Record length 197 B.
///
/// ```text
/// Offsets are relative to the record's indexed header; the next indexed header follows at offset 197.
/// ```
pub(crate) mod path_pattern_start {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 197;
    /// Offset of `start_parameter` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const START_PARAMETER: usize = 25;
}

/// Byte offsets for the `surface_trim_scope_header` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod surface_trim_scope_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `property_flag` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_FLAG: usize = 20;
}

/// Byte offsets for the `surface_trim_piece_list_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The marked recipe references follow the prefix.
/// ```
pub(crate) mod surface_trim_piece_list_prefix {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `piece_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PIECE_COUNT: usize = 21;
}

/// Byte offsets for the `surface_trim_cell_table_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the cell table's primary indexed header. The entries follow the prefix.
/// ```
pub(crate) mod surface_trim_cell_table_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `cell_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CELL_COUNT: usize = 21;
}

/// Byte offsets for the `surface_trim_cell_entry` record.
///
/// Spec §3.1. Record length 19 B.
pub(crate) mod surface_trim_cell_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 19;
    /// Offset of `record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RECORD_REFERENCE: usize = 0;
    /// Offset of `value` (`u64`, little-endian). Spec §3.1.
    pub(crate) const VALUE: usize = 11;
}

/// Byte offsets for the `legacy_reference_extrude_profile_normal` record.
///
/// Spec §3.1. Record length 78 B.
pub(crate) mod legacy_reference_extrude_profile_normal {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 78;
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 54;
}

/// Byte offsets for the `compact_typed_reference_extrude_anchor_prefix` record.
///
/// Spec §3.1. Record length 72 B.
pub(crate) mod compact_typed_reference_extrude_anchor_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 72;
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `construction_group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_GROUP_REFERENCE: usize = 21;
}

/// Byte offsets for the `extrude_specified_color_property_block` record.
///
/// Spec §3.1. Record length 199 B.
///
/// ```text
/// Offsets are relative to the property-block presence byte of an Extrude scope.
/// ```
pub(crate) mod extrude_specified_color_property_block {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 199;
    /// Offset of `present` (`u8`). Spec §3.1.
    pub(crate) const PRESENT: usize = 0;
    /// Stated value of `present` (`u8`). Spec §3.1.
    pub(crate) const PRESENT_VALUE: u8 = 1;
    /// Offset of `property_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PROPERTY_COUNT: usize = 1;
    /// Stated value of `property_count` (`u32`). Spec §3.1.
    pub(crate) const PROPERTY_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `name_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NAME_LENGTH: usize = 5;
    /// Stated value of `name_length` (`u32`). Spec §3.1.
    pub(crate) const NAME_LENGTH_VALUE: u32 = 0x0000_000e;
    /// Offset of `name` (`bytes[14]`). Spec §3.1.
    pub(crate) const NAME: usize = 9;
    /// Stated value of `name` (`bytes[14]`). Spec §3.1.
    pub(crate) const NAME_VALUE: [u8; 14] = *b"SpecifiedColor";
    /// Offset of `type_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TYPE_LENGTH: usize = 23;
    /// Stated value of `type_length` (`u32`). Spec §3.1.
    pub(crate) const TYPE_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `type_guid` (`bytes[36]`). Spec §3.1.
    pub(crate) const TYPE_GUID: usize = 27;
    /// Stated value of `type_guid` (`bytes[36]`). Spec §3.1.
    pub(crate) const TYPE_GUID_VALUE: [u8; 36] = *b"EA46307F-1FD6-4B11-9C97-353B74F5E413";
    /// Offset of `color` (`f32[4]`, little-endian). Spec §3.1.
    pub(crate) const COLOR: usize = 63;
    /// Offset of `asset_manager` (`u8`). Spec §3.1.
    pub(crate) const ASSET_MANAGER: usize = 79;
    /// Stated value of `asset_manager` (`u8`). Spec §3.1.
    pub(crate) const ASSET_MANAGER_VALUE: u8 = 0;
    /// Offset of `appearance_flag` (`u8`). Spec §3.1.
    pub(crate) const APPEARANCE_FLAG: usize = 80;
    /// Stated value of `appearance_flag` (`u8`). Spec §3.1.
    pub(crate) const APPEARANCE_FLAG_VALUE: u8 = 1;
    /// Offset of `instance_guid_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INSTANCE_GUID_LENGTH: usize = 81;
    /// Stated value of `instance_guid_length` (`u32`). Spec §3.1.
    pub(crate) const INSTANCE_GUID_LENGTH_VALUE: u32 = 0x0000_0000;
    /// Offset of `library_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LIBRARY_LENGTH: usize = 85;
    /// Offset of `library` (`bytes[72]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const LIBRARY: usize = 89;
    /// Offset of `appearance_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const APPEARANCE_WORD: usize = 161;
    /// Stated value of `appearance_word` (`u32`). Spec §3.1.
    pub(crate) const APPEARANCE_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `appearance_name_length` (`u32`, little-endian). Spec §3.1.
    pub(crate) const APPEARANCE_NAME_LENGTH: usize = 165;
    /// Offset of `appearance_name` (`bytes[22]`). Spec §3.1.
    #[cfg(test)]
    pub(crate) const APPEARANCE_NAME: usize = 169;
    /// Offset of `tail_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TAIL_WORD: usize = 191;
    /// Stated value of `tail_word` (`u32`). Spec §3.1.
    pub(crate) const TAIL_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `tail_scale` (`f32`, little-endian). Spec §3.1.
    pub(crate) const TAIL_SCALE: usize = 195;
}

/// Byte offsets for the `typed_reference_extrude_anchor_prefix` record.
///
/// Spec §3.1. Record length 76 B.
pub(crate) mod typed_reference_extrude_anchor_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 76;
    /// Offset of `construction_group_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_GROUP_REFERENCE: usize = 25;
}

/// Byte offsets for the `typed_fixed_extrude_scalar_frame` record.
///
/// Spec §3.1. Record length 303 B.
pub(crate) mod typed_fixed_extrude_scalar_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 303;
    /// Offset of `owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 24;
    /// Offset of `ordinal` (`u8`). Spec §3.1.
    pub(crate) const ORDINAL: usize = 75;
    /// Offset of `zero_run` (`bytes[4]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 76;
    /// Offset of `value` (`f64`, little-endian). Spec §3.1.
    pub(crate) const VALUE: usize = 80;
    /// Offset of `parameter_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const PARAMETER_REFERENCE: usize = 88;
    /// Offset of `repeated_owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const REPEATED_OWNER_REFERENCE: usize = 147;
    /// Offset of `presentation_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const PRESENTATION_REFERENCE: usize = 200;
    /// Offset of `trailing_owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const TRAILING_OWNER_REFERENCE: usize = 252;
}

/// Byte offsets for the `rectangular_pattern_compact_spacing_direction_record` record.
///
/// Spec §Assembly operands. Record length 195 B.
pub(crate) mod rectangular_pattern_compact_spacing_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 195;
    /// Offset of `selection_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SELECTION_COUNT: usize = 93;
    /// Offset of `selection_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_REFERENCE: usize = 97;
    /// Offset of `auxiliary_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const AUXILIARY_REFERENCE: usize = 114;
    /// Offset of `index_plus_two_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEX_PLUS_TWO_REFERENCE: usize = 159;
    /// Offset of `separator_zero_run` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const SEPARATOR_ZERO_RUN: usize = 170;
    /// Offset of `index_plus_one_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEX_PLUS_ONE_REFERENCE: usize = 172;
    /// Offset of `scope_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_REFERENCE: usize = 184;
}

/// Byte offsets for the `rectangular_pattern_typed_compact_spacing_direction_record` record.
///
/// Spec §Assembly operands. Record length 395 B.
pub(crate) mod rectangular_pattern_typed_compact_spacing_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 395;
}

/// Byte offsets for the `rectangular_pattern_compact_extent_direction_record` record.
///
/// Spec §Assembly operands. Record length 196 B.
///
/// ```text
/// Offsets are relative to the direction record's primary indexed header. The paired header starts at offset 196.
/// ```
pub(crate) mod rectangular_pattern_compact_extent_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 196;
    /// Offset of `selection_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SELECTION_COUNT: usize = 93;
}

/// Byte offsets for the `thread_compact_owned_scope_prefix` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod thread_compact_owned_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 42;
    /// Offset of `prefix_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_WORD: usize = 33;
    /// Offset of `side` (`u8`). Spec §3.1.
    pub(crate) const SIDE: usize = 37;
}

/// Byte offsets for the `thread_owner_extended_scope_prefix` record.
///
/// Spec §3.1. Record length 38 B.
pub(crate) mod thread_owner_extended_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `external_flag` (`u8`). Spec §3.1.
    pub(crate) const EXTERNAL_FLAG: usize = 33;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_COUNT: usize = 34;
}

/// Byte offsets for the `constructed_plane_entity_prefix` record.
///
/// Spec §3.1. Record length 21 B.
///
/// ```text
/// Offsets are relative to the plane entity's primary indexed header. The property block follows the presence byte, then `constructed_plane_entity_body`.
/// ```
pub(crate) mod constructed_plane_entity_prefix {
    /// Offset of `property_presence` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_PRESENCE: usize = 20;
}

/// Byte offsets for the `constructed_plane_entity_body` record.
///
/// Spec §3.1. Record length 113 B.
///
/// ```text
/// Offsets are relative to the end of the property block: offset 21 when the presence byte is `0`, 25 for an empty block, and 77 for the one property `EntityGenesis`. The LP-UTF16 code units of the Design entity ID follow.
/// ```
pub(crate) mod constructed_plane_entity_body {
    /// Offset of `entity_id_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTITY_ID_CODE_UNIT_COUNT: usize = 109;
}

/// Byte offsets for the `constructed_plane_entity_without_id` record.
///
/// Spec §3.1. Record length 114 B.
///
/// ```text
/// Offsets are relative to the end of the property block that follows `constructed_plane_entity_prefix`: offset 21 when the presence byte is `0`, and 25 for an empty block. The `WorkPlane` scope reference follows.
/// ```
pub(crate) mod constructed_plane_entity_without_id {
    /// Offset of `zero_byte` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BYTE: usize = 16;
    /// Offset of `ordinal` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORDINAL: usize = 105;
}

/// Byte offsets for the `derived_instance_prefix` record.
///
/// Spec §3.1. Record length 36 B.
pub(crate) mod derived_instance_prefix {
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 21;
}

/// Byte offsets for the `derived_instance_prefix_flagged` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod derived_instance_prefix_flagged {
    /// Offset of `extension_flag` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION_FLAG: usize = 20;
    /// Offset of `reference_marker` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_MARKER: usize = 25;
}

/// Byte offsets for the `component_pattern_prefix` record.
///
/// Spec §Assembly operands. Record length 26 B.
pub(crate) mod component_pattern_prefix {
    /// Offset of `step_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const STEP_COUNT: usize = 22;
}

/// Byte offsets for the `component_pattern_prefix_flagged` record.
///
/// Spec §Assembly operands. Record length 30 B.
pub(crate) mod component_pattern_prefix_flagged {
    /// Offset of `extension_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const EXTENSION_FLAG: usize = 20;
    /// Offset of `step_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const STEP_COUNT: usize = 26;
}

/// Byte offsets for the `component_pattern_copy_entry` record.
///
/// Spec §Assembly operands. Record length 12 B.
pub(crate) mod component_pattern_copy_entry {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 12;
    /// Offset of `pair_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PAIR_COUNT: usize = 8;
}

/// Byte offsets for the `derived_instance_source_entry_prefix` record.
///
/// Spec §3.1. Record length 12 B.
pub(crate) mod derived_instance_source_entry_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `derived_instance_reference_pair` record.
///
/// Spec §3.1. Record length 22 B.
pub(crate) mod derived_instance_reference_pair {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 22;
}

/// Byte offsets for the `derived_instance_count_prefix` record.
///
/// Spec §3.1. Record length 4 B.
pub(crate) mod derived_instance_count_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 4;
}

/// Byte offsets for the `derived_instance_suffix_prefix` record.
///
/// Spec §3.1. Record length 17 B.
pub(crate) mod derived_instance_suffix_prefix {
    /// Offset of `primary_relation_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PRIMARY_RELATION_REFERENCE: usize = 4;
    /// Stated value of `context_marker` (`u8`). Spec §3.1.
    pub(crate) const CONTEXT_MARKER_VALUE: u8 = 1;
}

/// Byte offsets for the `derived_instance_guid_trailer` record.
///
/// Spec §3.1. Record length 79 B.
pub(crate) mod derived_instance_guid_trailer {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 79;
    /// Offset of `guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const GUID: usize = 0;
}

/// Byte offsets for the `derived_instance_matrix` record.
///
/// Spec §3.1. Record length 128 B.
pub(crate) mod derived_instance_matrix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 128;
}

/// Byte offsets for the `derived_instance_reference` record.
///
/// Spec §3.1. Record length 11 B.
pub(crate) mod derived_instance_reference {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
}

/// Byte offsets for the `scale_matrix_marker_zero_prologue` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod scale_matrix_marker_zero_prologue {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 0;
    /// Offset of `word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const WORD: usize = 21;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 25;
    /// Offset of `first_body_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_BODY_GROUP: usize = 29;
}

/// Byte offsets for the `scale_matrix_marker_one_prologue` record.
///
/// Spec §3.1. Record length 44 B.
pub(crate) mod scale_matrix_marker_one_prologue {
    /// Stated value of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const WORD: usize = 25;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 29;
    /// Offset of `first_body_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_BODY_GROUP: usize = 33;
}

/// Byte offsets for the `move_marker_one_transform_prologue` record.
///
/// Spec §3.1. Record length 51 B.
pub(crate) mod move_marker_one_transform_prologue {
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Offset of `transform_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRANSFORM_REFERENCE: usize = 25;
}

/// Byte offsets for the `move_transform_omitted_matrix_frame_126` record.
///
/// Spec §3.1. Record length 126 B.
pub(crate) mod move_transform_omitted_matrix_frame_126 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 126;
}

/// Byte offsets for the `move_transform_omitted_matrix_frame_128` record.
///
/// Spec §3.1. Record length 128 B.
pub(crate) mod move_transform_omitted_matrix_frame_128 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 128;
}

/// Byte offsets for the `rigid_transform_leading_prefix` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod rigid_transform_leading_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `scalar` (`f64`, little-endian). Spec §3.1.
    pub(crate) const SCALAR: usize = 21;
}

/// Byte offsets for the `move_transform_omitted_matrix_frame_125` record.
///
/// Spec §3.1. Record length 125 B.
pub(crate) mod move_transform_omitted_matrix_frame_125 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 125;
}

/// Byte offsets for the `unstitch_prologue_compact` record.
///
/// Spec §3.1. Record length 26 B.
pub(crate) mod unstitch_prologue_compact {
    /// Offset of `identity_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_COUNT: usize = 22;
}

/// Byte offsets for the `unstitch_prologue_marked` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod unstitch_prologue_marked {
    /// Offset of `identity_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_COUNT: usize = 26;
}

/// Byte offsets for the `unstitch_prologue_extended` record.
///
/// Spec §3.1. Record length 34 B.
pub(crate) mod unstitch_prologue_extended {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `marker` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`u32`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Stated value of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG_VALUE: u8 = 0;
    /// Offset of `selection_flag` (`u8`). Spec §3.1.
    pub(crate) const SELECTION_FLAG: usize = 25;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ZERO_WORD: usize = 26;
    /// Stated value of `zero_word` (`u32`). Spec §3.1.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `identity_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const IDENTITY_COUNT: usize = 30;
}

/// Byte offsets for the `unstitch_group_tail` record.
///
/// Spec §3.1. Record length 94 B.
pub(crate) mod unstitch_group_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 94;
    /// Offset of `one_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_WORD: usize = 0;
    /// Stated value of `one_word` (`u32`). Spec §3.1.
    pub(crate) const ONE_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `face_group` (`bytes[11]`). Spec §3.1.
    pub(crate) const FACE_GROUP: usize = 4;
    /// Offset of `link_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const LINK_GUID: usize = 15;
    /// Offset of `zero_tail` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_TAIL: usize = 91;
}

/// Byte offsets for the `surface_delete_face_wide_prologue` record.
///
/// Spec §3.1. Record length 132 B.
pub(crate) mod surface_delete_face_wide_prologue {
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 128;
}

/// Byte offsets for the `assembly_version_four_connector_prefix` record.
///
/// Spec §Assembly operands. Record length 18 B.
///
/// ```text
/// Offsets are relative to each version-four connector. Identity byte zero is followed by a rigid matrix; identity byte one supplies identity.
/// ```
pub(crate) mod assembly_version_four_connector_prefix {
    /// Stated value of `zeros` (`bytes[6]`). Spec §Assembly operands.
    pub(crate) const ZEROS_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `marked_reference_box_prefix` record.
///
/// Spec §3.1. Record length 339 B.
pub(crate) mod marked_reference_box_prefix {
    /// Offset of `zero_run_10` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN_10: usize = 11;
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 21;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
    /// Offset of `nested_marker` (`u8`). Spec §3.1.
    pub(crate) const NESTED_MARKER: usize = 26;
    /// Offset of `references` (`bytes[77]`). Spec §3.1.
    pub(crate) const REFERENCES: usize = 27;
    /// Offset of `zero_before_matrix` (`u8`). Spec §3.1.
    pub(crate) const ZERO_BEFORE_MATRIX: usize = 104;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 105;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 256;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 332;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 335;
}

/// Byte offsets for the `widened_marked_reference_box_prefix` record.
///
/// Spec §3.1. Record length 343 B.
pub(crate) mod widened_marked_reference_box_prefix {
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 260;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 336;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 339;
}

/// Byte offsets for the `prefixed_marked_reference_box_prefix` record.
///
/// Spec §3.1. Record length 343 B.
pub(crate) mod prefixed_marked_reference_box_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `one_prefix` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ONE_PREFIX: usize = 20;
    /// Offset of `zero_flag` (`u8`). Spec §3.1.
    pub(crate) const ZERO_FLAG: usize = 24;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 109;
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 260;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 336;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 339;
}

/// Byte offsets for the `extended_prefixed_marked_reference_box_prefix` record.
///
/// Spec §3.1. Record length 347 B.
pub(crate) mod extended_prefixed_marked_reference_box_prefix {
    /// Offset of `guid_code_unit_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GUID_CODE_UNIT_COUNT: usize = 264;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 340;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 343;
}

/// Byte offsets for the `sphere_compact_prefix` record.
///
/// Spec §3.1. Record length 63 B.
pub(crate) mod sphere_compact_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `placement` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLACEMENT: usize = 30;
}

/// Byte offsets for the `sphere_shifted_prefix` record.
///
/// Spec §3.1. Record length 59 B.
pub(crate) mod sphere_shifted_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `placement` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLACEMENT: usize = 26;
}

/// Byte offsets for the `sphere_typed_prefix` record.
///
/// Spec §3.1. Record length 179 B.
pub(crate) mod sphere_typed_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `placement` (`bytes[51]`). Spec §3.1.
    pub(crate) const PLACEMENT: usize = 26;
}

/// Byte offsets for the `torus_compact_prefix` record.
///
/// Spec §3.1. Record length 74 B.
pub(crate) mod torus_compact_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 74;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 29;
    /// Offset of `major_diameter_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const MAJOR_DIAMETER_OWNER: usize = 30;
    /// Offset of `placement` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLACEMENT: usize = 41;
    /// Offset of `minor_diameter_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const MINOR_DIAMETER_OWNER: usize = 52;
    /// Offset of `result` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT: usize = 63;
}

/// Byte offsets for the `torus_shifted_prefix` record.
///
/// Spec §3.1. Record length 70 B.
pub(crate) mod torus_shifted_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 70;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
    /// Offset of `marker` (`u8`). Spec §3.1.
    pub(crate) const MARKER: usize = 25;
    /// Offset of `major_diameter_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const MAJOR_DIAMETER_OWNER: usize = 26;
    /// Offset of `placement` (`bytes[11]`). Spec §3.1.
    pub(crate) const PLACEMENT: usize = 37;
    /// Offset of `minor_diameter_owner` (`bytes[11]`). Spec §3.1.
    pub(crate) const MINOR_DIAMETER_OWNER: usize = 48;
    /// Offset of `result` (`bytes[11]`). Spec §3.1.
    pub(crate) const RESULT: usize = 59;
}

/// Byte offsets for the `captured_position_prefix` record.
///
/// Spec §Captured component positions. Record length 33 B.
///
/// ```text
/// Offsets are relative to the scope primary indexed header. The form without joints that has one zero word.
/// ```
pub(crate) mod captured_position_prefix {
    /// Record length in bytes. Spec §Captured component positions.
    pub(crate) const LEN: usize = 33;
    /// Offset of `zero_run` (`bytes[9]`). Spec §Captured component positions.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Stated value of `zero_run` (`bytes[9]`). Spec §Captured component positions.
    pub(crate) const ZERO_RUN_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `zero_word` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const ZERO_WORD: usize = 21;
    /// Stated value of `zero_word` (`u32`). Spec §Captured component positions.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `joint_count` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const JOINT_COUNT: usize = 25;
}

/// Byte offsets for the `captured_position_row` record.
///
/// Spec §Captured component positions. Record length 13 B.
///
/// ```text
/// Offsets are relative to the start of each ordered row whose reference has no inline type GUID.
/// ```
pub(crate) mod captured_position_row {
    /// Record length in bytes. Spec §Captured component positions.
    pub(crate) const LEN: usize = 13;
    /// Offset of `target` (`u64`, little-endian). Spec §Captured component positions.
    pub(crate) const TARGET: usize = 2;
}

/// Byte offsets for the `captured_position_matrix` record.
///
/// Spec §Captured component positions. Record length 128 B.
///
/// ```text
/// Offsets are relative to the first coefficient after matrix marker 0.
/// ```
pub(crate) mod captured_position_matrix {
    /// Record length in bytes. Spec §Captured component positions.
    pub(crate) const LEN: usize = 128;
}

/// Byte offsets for the `captured_position_suffix` record.
///
/// Spec §Captured component positions. Record length 83 B.
///
/// ```text
/// Offsets are relative to the suffix immediately after the ordered rows.
/// ```
pub(crate) mod captured_position_suffix {
    /// Record length in bytes. Spec §Captured component positions.
    #[cfg(test)]
    pub(crate) const LEN: usize = 83;
    /// Stated value of `zero_word` (`u32`). Spec §Captured component positions.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `identity_length` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const IDENTITY_LENGTH: usize = 4;
    /// Stated value of `identity_length` (`u32`). Spec §Captured component positions.
    pub(crate) const IDENTITY_LENGTH_VALUE: u32 = 0x0000_0024;
    /// Offset of `zero_tail` (`bytes[3]`). Spec §Captured component positions.
    pub(crate) const ZERO_TAIL: usize = 80;
    /// Stated value of `zero_tail` (`bytes[3]`). Spec §Captured component positions.
    pub(crate) const ZERO_TAIL_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
}

/// Byte offsets for the `captured_position_v4` record.
///
/// Spec §Captured component positions. Record length 319 B.
pub(crate) mod captured_position_v4 {
    /// Record length in bytes. Spec §Captured component positions.
    pub(crate) const LEN: usize = 319;
    /// Offset of `row_count` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const ROW_COUNT: usize = 95;
    /// Stated value of `row_count` (`u32`). Spec §Captured component positions.
    pub(crate) const ROW_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `row` (`bytes[141]`). Spec §Captured component positions.
    pub(crate) const ROW: usize = 99;
}

/// Byte offsets for the `captured_position_v4_identity_locator` record.
///
/// Spec §Captured component positions. Record length 62 B.
pub(crate) mod captured_position_v4_identity_locator {
    /// Record length in bytes. Spec §Captured component positions.
    pub(crate) const LEN: usize = 62;
    /// Stated value of `discriminator` (`u32`). Spec §Captured component positions.
    pub(crate) const DISCRIMINATOR_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `captured_position_v4_path_wrapper` record.
///
/// Spec §Captured component positions. Record length 37 B.
pub(crate) mod captured_position_v4_path_wrapper {
    /// Record length in bytes. Spec §Captured component positions.
    #[cfg(test)]
    pub(crate) const LEN: usize = 37;
    /// Offset of `marker` (`u8`). Spec §Captured component positions.
    pub(crate) const MARKER: usize = 21;
    /// Stated value of `marker` (`u8`). Spec §Captured component positions.
    pub(crate) const MARKER_VALUE: u8 = 0;
}

/// Byte offsets for the `unmarked_sphere_local_frame` record.
///
/// Spec §3.1. Record length 128 B.
///
/// ```text
/// Offsets are relative to the first byte after the third prefix reference. The marked matrix form has identity flag zero; flag one supplies identity and omits its matrix.
/// ```
pub(crate) mod unmarked_sphere_local_frame {
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 0;
}

/// Byte offsets for the `marked_sphere_local_frame` record.
///
/// Spec §3.1. Record length 129 B.
///
/// ```text
/// Offsets are relative to the first byte after the third prefix reference. The marked matrix form has identity flag zero; flag one supplies identity and omits its matrix.
/// ```
pub(crate) mod marked_sphere_local_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 129;
    /// Offset of `identity` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY: usize = 0;
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 1;
}

/// Byte offsets for the `sheet_metal_fold_scope_prefix` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_fold_scope_prefix {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
}

/// Byte offsets for the `sheet_metal_bend_line` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_bend_line {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `control_bytes` (`bytes[2]`). Spec §3.1.
    pub(crate) const CONTROL_BYTES: usize = 21;
    /// Offset of `line_position` (`u32`, little-endian). Spec §3.1.
    pub(crate) const LINE_POSITION: usize = 23;
}

/// Byte offsets for the `sheet_metal_unfold_refold_group` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_unfold_refold_group {
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `name` (`bytes[46]`). Spec §3.1.
    pub(crate) const NAME: usize = 21;
    /// Offset of `mode` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MODE: usize = 67;
    /// Offset of `first_member` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MEMBER: usize = 76;
}

/// Byte offsets for the `edge_flange_reference_prologue` record.
///
/// Spec §3.1. Record length 8 B.
///
/// ```text
/// Offsets are relative to the first bend-position byte of the operation window.
/// ```
pub(crate) mod edge_flange_reference_prologue {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `edge_flange_reference_side_short` record.
///
/// Spec §3.1. Record length 18 B.
///
/// ```text
/// Offsets are relative to the reference-side discriminator.
/// ```
pub(crate) mod edge_flange_reference_side_short {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 18;
    /// Stated value of `reference_side` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_SIDE_VALUE: u32 = 0x0000_0004;
    /// Offset of `side_zero` (`bytes[2]`). Spec §3.1.
    pub(crate) const SIDE_ZERO: usize = 4;
    /// Offset of `radius_control` (`f64`, little-endian). Spec §3.1.
    pub(crate) const RADIUS_CONTROL: usize = 6;
    /// Offset of `radius_zero` (`bytes[4]`). Spec §3.1.
    pub(crate) const RADIUS_ZERO: usize = 14;
}

/// Byte offsets for the `edge_flange_reference_side_wide` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// Offsets are relative to the reference-side discriminator.
/// ```
pub(crate) mod edge_flange_reference_side_wide {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `side_zero` (`bytes[11]`). Spec §3.1.
    pub(crate) const SIDE_ZERO: usize = 4;
    /// Offset of `radius_control` (`f64`, little-endian). Spec §3.1.
    pub(crate) const RADIUS_CONTROL: usize = 15;
    /// Offset of `radius_zero` (`bytes[6]`). Spec §3.1.
    pub(crate) const RADIUS_ZERO: usize = 23;
}

/// Byte offsets for the `edge_flange_reference_side_v7` record.
///
/// Spec §3.1. Record length 31 B.
///
/// ```text
/// Offsets are relative to the reference-side discriminator. The nullable offset-owner and target-group references follow this block.
/// ```
pub(crate) mod edge_flange_reference_side_v7 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 31;
    /// Offset of `side_zero` (`bytes[10]`). Spec §3.1.
    pub(crate) const SIDE_ZERO: usize = 5;
    /// Offset of `radius_control` (`f64`, little-endian). Spec §3.1.
    pub(crate) const RADIUS_CONTROL: usize = 15;
    /// Offset of `radius_zero` (`bytes[4]`). Spec §3.1.
    pub(crate) const RADIUS_ZERO: usize = 27;
    /// Stated value of `radius_control_code` (`u32`). Spec §3.1.
    pub(crate) const RADIUS_CONTROL_CODE_VALUE: u32 = 0x0000_0002;
}

/// Byte offsets for the `edge_flange_reference_groups_short` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// Offsets are relative to the first padding byte after the aggregate reference.
/// ```
pub(crate) mod edge_flange_reference_groups_short {
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 8;
}

/// Byte offsets for the `edge_flange_reference_groups_wide` record.
///
/// Spec §3.1. Record length 16 B.
///
/// ```text
/// Offsets are relative to the first padding byte after the aggregate reference.
/// ```
pub(crate) mod edge_flange_reference_groups_wide {
    /// Offset of `group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const GROUP_COUNT: usize = 12;
}

/// Byte offsets for the `edge_flange_two_offset_wrapper` record.
///
/// Spec §3.1. Record length 112 B.
///
/// ```text
/// Offsets are relative to the indexed header with compact local references. Null and inline-type reference widths shift following fields.
/// ```
pub(crate) mod edge_flange_two_offset_wrapper {
    /// Offset of `zero_prefix` (`bytes[13]`). Spec §3.1.
    pub(crate) const ZERO_PREFIX: usize = 11;
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 24;
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0005;
    /// Stated value of `control` (`u32`). Spec §3.1.
    pub(crate) const CONTROL_VALUE: u32 = 0x0000_0001;
    /// Stated value of `closing_zero` (`u8`). Spec §3.1.
    pub(crate) const CLOSING_ZERO_VALUE: u8 = 0;
}

/// Byte offsets for the `edge_flange_full_edge_wrapper` record.
///
/// Spec §3.1. Record length 73 B.
///
/// ```text
/// Offsets are relative to the indexed header with compact local references. An inline-type reference width shifts the following fields.
/// ```
pub(crate) mod edge_flange_full_edge_wrapper {
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0001;
    /// Stated value of `control` (`u32`). Spec §3.1.
    pub(crate) const CONTROL_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `edge_flange_v7_prefix` record.
///
/// Spec §3.1.
///
/// ```text
/// Offsets are relative to the primary indexed header of the scope. Extension byte `1` inserts a zero u32 before the miter flag.
/// ```
pub(crate) mod edge_flange_v7_prefix {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
}

/// Byte offsets for the `sheet_metal_contour_short_prefix` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_contour_short_prefix {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
}

/// Byte offsets for the `sheet_metal_contour_expanded_prefix` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_contour_expanded_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
}

/// Byte offsets for the `sheet_metal_contour_v7_prefix` record.
///
/// Spec §3.1.
///
/// ```text
/// Offsets are relative to the scope's primary indexed header. The nullable `AgainstDistance` owner reference follows the vector.
/// ```
pub(crate) mod sheet_metal_contour_v7_prefix {
    /// Offset of `zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
    /// Offset of `control_zero_run` (`bytes[9]`). Spec §3.1.
    pub(crate) const CONTROL_ZERO_RUN: usize = 34;
    /// Offset of `symmetric` (`u8`). Spec §3.1.
    pub(crate) const SYMMETRIC: usize = 43;
}

/// Byte offsets for the `sheet_metal_contour_vector_owner` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_contour_vector_owner {
    /// Offset of `owner_reference_prefix` (`bytes[9]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE_PREFIX: usize = 25;
}

/// Byte offsets for the `sheet_metal_contour_compact_carrier` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_contour_compact_carrier {
    /// Offset of `carrier_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CARRIER_REFERENCE: usize = 5;
}

/// Byte offsets for the `split_body_scope_prefix` record.
///
/// Spec §3.1. Record length 20 B.
///
/// ```text
/// The common parameter-scope prologue begins at the leading-block presence byte.
/// ```
pub(crate) mod split_body_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 20;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `leading_block_presence` (`u8`). Spec §3.1.
    pub(crate) const LEADING_BLOCK_PRESENCE: usize = 19;
    /// Stated value of `leading_block_presence` (`u8`). Spec §3.1.
    pub(crate) const LEADING_BLOCK_PRESENCE_VALUE: u8 = 0;
}

/// Byte offsets for the `split_body_extension` record.
///
/// Spec §3.1. Record length 5 B.
///
/// ```text
/// Offsets start at the end of the parameter-scope prologue. A nullable local record reference follows this control.
/// ```
pub(crate) mod split_body_extension {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 5;
    /// Offset of `extend_tool` (`u8`). Spec §3.1.
    pub(crate) const EXTEND_TOOL: usize = 0;
    /// Offset of `following_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FOLLOWING_WORD: usize = 1;
    /// Stated value of `following_word` (`u32`). Spec §3.1.
    pub(crate) const FOLLOWING_WORD_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `split_body_compact_group_prefix` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// Counted member references follow this prefix.
/// ```
pub(crate) mod split_body_compact_group_prefix {
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 21;
}

/// Byte offsets for the `mesh_plane_cut_scope_prefix` record.
///
/// Spec §3.1. Record length 162 B.
///
/// ```text
/// Flag-00 prefix. Flag 01 inserts a four-byte word before the cut selector. Reference slots follow this prefix.
/// ```
pub(crate) mod mesh_plane_cut_scope_prefix {
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 29;
    /// Offset of `fill_selector` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FILL_SELECTOR: usize = 157;
}

/// Byte offsets for the `split_face_scope_prefix` record.
///
/// Spec §3.1. Record length 19 B.
pub(crate) mod split_face_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 19;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
}

/// Byte offsets for the `split_face_method_flags` record.
///
/// Spec §3.1. Record length 6 B.
pub(crate) mod split_face_method_flags {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 6;
    /// Offset of `family` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FAMILY: usize = 0;
    /// Offset of `projection` (`u8`). Spec §3.1.
    pub(crate) const PROJECTION: usize = 4;
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 5;
}

/// Byte offsets for the `boundary_fill_scope_prefix_plain` record.
///
/// Spec §3.1. Record length 25 B.
///
/// ```text
/// This form uses property flag zero and operation at offset 21.
/// ```
pub(crate) mod boundary_fill_scope_prefix_plain {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Offset of `property_flag` (`u8`). Spec §3.1.
    pub(crate) const PROPERTY_FLAG: usize = 20;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 21;
}

/// Byte offsets for the `boundary_fill_scope_prefix_property` record.
///
/// Spec §3.1. Record length 29 B.
///
/// ```text
/// This form uses property flag one, a zero word at offset 21, and operation at offset 25.
/// ```
pub(crate) mod boundary_fill_scope_prefix_property {
    /// Stated value of `optional_property_word` (`u32`). Spec §3.1.
    pub(crate) const OPTIONAL_PROPERTY_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
}

#[doc = "Byte offsets for the `replace_face_fixed_prefix` record."]
#[doc = ""]
#[doc = "Spec §3.1. Record length 26 B."]
#[doc = ""]
#[doc = "```text"]
#[doc = "Flag-00 fixed prefix. Flag 01 inserts a u32 word before the Boolean control; its fixed prefix is 30 bytes. Counted group references and the identifier follow."]
#[doc = "```"]
pub(crate) mod replace_face_fixed_prefix {
    #[doc = "Offset of `zero_run` (`bytes[9]`). Spec §3.1."]
    pub(crate) const ZERO_RUN: usize = 11;
    #[doc = "Offset of `prefix_flag` (`u8`). Spec §3.1."]
    pub(crate) const PREFIX_FLAG: usize = 20;
    #[doc = "Offset of `tangent_chain` (`u8`). Spec §3.1."]
    pub(crate) const TANGENT_CHAIN: usize = 21;
    #[doc = "Offset of `replacement_group_count` (`u32`, little-endian). Spec §3.1."]
    pub(crate) const REPLACEMENT_GROUP_COUNT: usize = 22;
}

#[doc = "Byte offsets for the `replace_face_flagged_prefix` record."]
#[doc = ""]
#[doc = "Spec §3.1. Record length 30 B."]
#[doc = ""]
#[doc = "```text"]
#[doc = "Flag-01 fixed prefix. Flag 00 omits the u32 word and has a 26-byte fixed prefix. Counted group references and the identifier follow."]
#[doc = "```"]
pub(crate) mod replace_face_flagged_prefix {
    #[doc = "Offset of `word` (`u32`, little-endian). Spec §3.1."]
    pub(crate) const WORD: usize = 21;
    #[doc = "Offset of `tangent_chain` (`u8`). Spec §3.1."]
    pub(crate) const TANGENT_CHAIN: usize = 25;
    #[doc = "Offset of `replacement_group_count` (`u32`, little-endian). Spec §3.1."]
    pub(crate) const REPLACEMENT_GROUP_COUNT: usize = 26;
}

/// Byte offsets for the `work_axis_two_point_carrier` record.
///
/// Spec §3.1. Record length 232 B.
pub(crate) mod work_axis_two_point_carrier {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 232;
    /// Offset of `zero_run` (`bytes[10]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `value_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const VALUE_COUNT: usize = 21;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 118;
}

/// Byte offsets for the `work_axis_endpoint_carrier` record.
///
/// Spec §3.1. Record length 197 B.
pub(crate) mod work_axis_endpoint_carrier {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 197;
    /// Offset of `zero_run` (`bytes[31]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Offset of `position` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const POSITION: usize = 42;
}

/// Byte offsets for the `derived_base_source_pair_prefix` record.
///
/// Spec §3.1. Record length 97 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of a one-body source-pair derived base scope.
/// ```
pub(crate) mod derived_base_source_pair_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 97;
    /// Offset of `body_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_MARKER: usize = 19;
    /// Stated value of `body_marker` (`u8`). Spec §3.1.
    pub(crate) const BODY_MARKER_VALUE: u8 = 1;
    /// Offset of `body_reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT: usize = 20;
    /// Stated value of `body_reference_count` (`u32`). Spec §3.1.
    pub(crate) const BODY_REFERENCE_COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `parameter_body_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_BODY_RECORD: usize = 25;
    /// Offset of `result_body_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const RESULT_BODY_RECORD: usize = 40;
    /// Offset of `copy_marker` (`u8`). Spec §3.1.
    pub(crate) const COPY_MARKER: usize = 54;
    /// Stated value of `copy_marker` (`u8`). Spec §3.1.
    pub(crate) const COPY_MARKER_VALUE: u8 = 1;
    /// Offset of `copy_zero` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COPY_ZERO: usize = 55;
    /// Stated value of `copy_zero` (`u32`). Spec §3.1.
    pub(crate) const COPY_ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `owner_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD: usize = 60;
    /// Offset of `source_pair_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_PAIR_COUNT: usize = 70;
    /// Stated value of `source_pair_count` (`u32`). Spec §3.1.
    pub(crate) const SOURCE_PAIR_COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `source_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_RECORD: usize = 75;
    /// Offset of `repeat_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const REPEAT_RECORD: usize = 86;
    /// Offset of `terminator` (`u8`). Spec §3.1.
    pub(crate) const TERMINATOR: usize = 96;
    /// Stated value of `terminator` (`u8`). Spec §3.1.
    pub(crate) const TERMINATOR_VALUE: u8 = 0;
}

/// Byte offsets for the `assembly_motion_parent_run` record.
///
/// Spec §Assembly operands.
pub(crate) mod assembly_motion_parent_run {
    /// Offset of `count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const COUNT: usize = 20;
    /// Offset of `first_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_REFERENCE: usize = 24;
}

/// Byte offsets for the `assembly_motion_parent_entry` record.
///
/// Spec §Assembly operands. Record length 15 B.
pub(crate) mod assembly_motion_parent_entry {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 15;
    /// Offset of `reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const REFERENCE: usize = 0;
}

/// Byte offsets for the `assembly_freedom_entry` record.
///
/// Spec §Assembly operands. Record length 25 B.
pub(crate) mod assembly_freedom_entry {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 25;
    /// Offset of `locked` (`u8`). Spec §Assembly operands.
    pub(crate) const LOCKED: usize = 4;
    /// Offset of `code` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CODE: usize = 21;
}

/// Byte offsets for the `assembly_motion_suffix` record.
///
/// Spec §Assembly operands. Record length 6 B.
pub(crate) mod assembly_motion_suffix {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 6;
    /// Offset of `suppressed` (`u8`). Spec §Assembly operands.
    pub(crate) const SUPPRESSED: usize = 0;
    /// Offset of `light_bulb` (`u8`). Spec §Assembly operands.
    pub(crate) const LIGHT_BULB: usize = 5;
}

/// Byte offsets for the `assembly_motion_v2_state` record.
///
/// Spec §Assembly operands. Record length 6 B.
pub(crate) mod assembly_motion_v2_state {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 6;
    /// Offset of `light_bulb` (`u8`). Spec §Assembly operands.
    pub(crate) const LIGHT_BULB: usize = 0;
    /// Offset of `suppressed` (`u8`). Spec §Assembly operands.
    pub(crate) const SUPPRESSED: usize = 1;
}

/// Byte offsets for the `motion_link_rotation_scope` record.
///
/// Spec §Assembly operands. Record length 297 B.
pub(crate) mod motion_link_rotation_scope {
    /// Record length in bytes. Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const LEN: usize = 297;
    /// Offset of `relation` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const RELATION: usize = 43;
}

/// Byte offsets for the `motion_link_rotation_relation` record.
///
/// Spec §Assembly operands. Record length 166 B.
///
/// ```text
/// In the 202-byte form each field from first_joint on stands four bytes earlier.
/// ```
pub(crate) mod motion_link_rotation_relation {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 166;
    /// Offset of `parent_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PARENT_COUNT: usize = 20;
    /// Offset of `first_parent` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_PARENT: usize = 24;
    /// Offset of `second_parent` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_PARENT: usize = 39;
    /// Offset of `first_joint` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_JOINT: usize = 63;
    /// Offset of `second_joint` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_JOINT: usize = 74;
    /// Offset of `first_axis` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_AXIS: usize = 85;
    /// Offset of `second_axis` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_AXIS: usize = 89;
    /// Offset of `phase` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const PHASE: usize = 93;
    /// Offset of `reversed` (`u8`). Spec §Assembly operands.
    pub(crate) const REVERSED: usize = 101;
    /// Offset of `zero_run` (`bytes[5]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN: usize = 102;
    /// Stated value of `zero_run` (`bytes[5]`). Spec §Assembly operands.
    pub(crate) const ZERO_RUN_VALUE: [u8; 5] = [0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `first_value` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const FIRST_VALUE: usize = 107;
    /// Offset of `second_value` (`f64`, little-endian). Spec §Assembly operands.
    pub(crate) const SECOND_VALUE: usize = 115;
}

/// Byte offsets for the `sketch_item_container_placed_words` record.
///
/// Spec §Records of a Sketch item. Record length 143 B.
///
/// ```text
/// The form with the identity marker `0`. Offsets are relative to the end of the dimension-frame run. The `X` references follow. The offsets hold when every reference is the eleven-byte same-segment form or the one-byte null reference; a fifteen-byte cross-segment reference moves every later offset by four bytes.
/// ```
pub(crate) mod sketch_item_container_placed_words {
    /// Offset of `zero_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_BYTE: usize = 0;
    /// Stated value of `zero_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `word` (`u32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const WORD: usize = 1;
    /// Offset of `flag` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const FLAG: usize = 9;
    /// Offset of `identity_marker` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const IDENTITY_MARKER: usize = 10;
    /// Stated value of `identity_marker` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const IDENTITY_MARKER_VALUE: u8 = 0;
    /// Offset of `component_placement` (`f64[16]`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const COMPONENT_PLACEMENT: usize = 11;
    /// Offset of `x_count` (`u32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const X_COUNT: usize = 139;
}

/// Byte offsets for the `sketch_item_geometry_member_run_head` record.
///
/// Spec §Records of a Sketch item. Record length 5 B.
///
/// ```text
/// Offsets are relative to the end of the display name. The `N` member references and the closing reference follow. The offsets hold when every reference is the eleven-byte same-segment form or the one-byte null reference; a fifteen-byte cross-segment reference moves every later offset by four bytes.
/// ```
pub(crate) mod sketch_item_geometry_member_run_head {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 5;
    /// Offset of `zero_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_BYTE: usize = 0;
    /// Stated value of `zero_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_BYTE_VALUE: u8 = 0;
    /// Offset of `member_count` (`u32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const MEMBER_COUNT: usize = 1;
}

/// Byte offsets for the `sketch_curve_members_v7` record.
///
/// Spec §3.1. Record length 8 B.
///
/// ```text
/// Base-type version 7. Offsets are relative to the end of the point-reference slots. A u32 count and that many references follow, then sketch_curve_members_end.
/// ```
pub(crate) mod sketch_curve_members_v7 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `construction` (`u8`). Spec §3.1.
    pub(crate) const CONSTRUCTION: usize = 0;
    /// Offset of `flag_z` (`u8`). Spec §3.1.
    pub(crate) const FLAG_Z: usize = 1;
    /// Offset of `zero_a` (`u8`). Spec §3.1.
    pub(crate) const ZERO_A: usize = 2;
    /// Offset of `fixed` (`u8`). Spec §3.1.
    pub(crate) const FIXED: usize = 3;
    /// Offset of `curve_flag_a` (`u8`). Spec §3.1.
    pub(crate) const CURVE_FLAG_A: usize = 4;
    /// Offset of `reference_flag_b` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_FLAG_B: usize = 5;
    /// Offset of `zero_b` (`u8`). Spec §3.1.
    pub(crate) const ZERO_B: usize = 6;
    /// Offset of `flag_i` (`u8`). Spec §3.1.
    pub(crate) const FLAG_I: usize = 7;
}

/// Byte offsets for the `sketch_curve_members_v8` record.
///
/// Spec §3.1. Record length 11 B.
///
/// ```text
/// Base-type version 8. Offsets are relative to the end of the point-reference slots. A u32 count and that many references follow, then sketch_curve_members_end.
/// ```
pub(crate) mod sketch_curve_members_v8 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `flag_g` (`u8`). Spec §3.1.
    pub(crate) const FLAG_G: usize = 0;
    /// Offset of `zero_a` (`u8`). Spec §3.1.
    pub(crate) const ZERO_A: usize = 1;
    /// Offset of `fixed` (`u8`). Spec §3.1.
    pub(crate) const FIXED: usize = 2;
    /// Offset of `curve_flag_a` (`u8`). Spec §3.1.
    pub(crate) const CURVE_FLAG_A: usize = 3;
    /// Offset of `reference_flag_b` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_FLAG_B: usize = 4;
    /// Offset of `zero_b` (`u8`). Spec §3.1.
    pub(crate) const ZERO_B: usize = 5;
    /// Offset of `construction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTRUCTION: usize = 6;
    /// Offset of `flag_i` (`u8`). Spec §3.1.
    pub(crate) const FLAG_I: usize = 10;
}

/// Byte offsets for the `sketch_curve_members_v9` record.
///
/// Spec §3.1. Record length 12 B.
///
/// ```text
/// Base-type version 9. Offsets are relative to the end of the point-reference slots, or to offset 19 of the nested sequence of a conic (sketch_conic_curve_members_head). A u32 count and that many references follow, then sketch_curve_members_end.
/// ```
pub(crate) mod sketch_curve_members_v9 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `flag_g` (`u8`). Spec §3.1.
    pub(crate) const FLAG_G: usize = 0;
    /// Offset of `zero_a` (`u8`). Spec §3.1.
    pub(crate) const ZERO_A: usize = 1;
    /// Offset of `fixed` (`u8`). Spec §3.1.
    pub(crate) const FIXED: usize = 2;
    /// Offset of `curve_flag_a` (`u8`). Spec §3.1.
    pub(crate) const CURVE_FLAG_A: usize = 3;
    /// Offset of `reference_flag_b` (`u8`). Spec §3.1.
    pub(crate) const REFERENCE_FLAG_B: usize = 4;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_PAIR: usize = 5;
    /// Offset of `construction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CONSTRUCTION: usize = 7;
    /// Offset of `flag_i` (`u8`). Spec §3.1.
    pub(crate) const FLAG_I: usize = 11;
}

/// Byte offsets for the `sketch_curve_members_end` record.
///
/// Spec §3.1. Record length 22 B.
///
/// ```text
/// Offsets are relative to the end of the counted reference list of the base members.
/// ```
pub(crate) mod sketch_curve_members_end {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 22;
    /// Offset of `projected_marker` (`u8`). Spec §3.1.
    pub(crate) const PROJECTED_MARKER: usize = 0;
    /// Offset of `red` (`f32`, little-endian). Spec §3.1.
    pub(crate) const RED: usize = 1;
    /// Offset of `green` (`f32`, little-endian). Spec §3.1.
    pub(crate) const GREEN: usize = 5;
    /// Offset of `blue` (`f32`, little-endian). Spec §3.1.
    pub(crate) const BLUE: usize = 9;
    /// Offset of `scale_a` (`f32`, little-endian). Spec §3.1.
    pub(crate) const SCALE_A: usize = 13;
    /// Stated value of `scale_a` (`f32`). Spec §3.1.
    pub(crate) const SCALE_A_VALUE: f32 = 1.0;
    /// Offset of `scale_b` (`f32`, little-endian). Spec §3.1.
    pub(crate) const SCALE_B: usize = 17;
    /// Stated value of `scale_b` (`f32`). Spec §3.1.
    pub(crate) const SCALE_B_VALUE: f32 = 1.0;
    /// Offset of `zero` (`u8`). Spec §3.1.
    pub(crate) const ZERO: usize = 21;
}

/// Byte offsets for the `sketch_conic_curve_members_head` record.
///
/// Spec §3.1. Record length 19 B.
///
/// ```text
/// Offsets are relative to the nested header at the conic frame's member end. The base members (sketch_curve_members_v9 for base-type version 9) follow at offset 19.
/// ```
pub(crate) mod sketch_conic_curve_members_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 19;
    /// Offset of `zero_run` (`bytes[8]`). Spec §3.1.
    pub(crate) const ZERO_RUN: usize = 11;
}

/// Byte offsets for the `sketch_item_dimension_frame_linear` record.
///
/// Spec §Records of a Sketch item. Record length 129 B.
///
/// ```text
/// Offsets are relative to the first byte after the property block.
/// ```
pub(crate) mod sketch_item_dimension_frame_linear {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 129;
    /// Offset of `value` (`f64`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const VALUE: usize = 97;
}

/// Byte offsets for the `sketch_item_dimension_frame_radial` record.
///
/// Spec §Records of a Sketch item. Record length 153 B.
///
/// ```text
/// Offsets are relative to the first byte after the property block.
/// ```
pub(crate) mod sketch_item_dimension_frame_radial {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 153;
    /// Offset of `radius` (`f64`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const RADIUS: usize = 145;
}

/// Byte offsets for the `sketch_item_dimension_frame_angular` record.
///
/// Spec §Records of a Sketch item. Record length 146 B.
///
/// ```text
/// Offsets are relative to the first byte after the property block.
/// ```
pub(crate) mod sketch_item_dimension_frame_angular {
    /// Record length in bytes. Spec §Records of a Sketch item.
    pub(crate) const LEN: usize = 146;
    /// Offset of `angle` (`f64`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const ANGLE: usize = 0;
}

/// Byte offsets for the `sketch_item_dimension_frame_text` record.
///
/// Spec §Records of a Sketch item. Record length 91 B.
///
/// ```text
/// Offsets are relative to the first byte after the measurement. The LP-UTF16 prefix follows at 91. A legacy annotated dimension frame in a segment whose serializer magic is neither 1234 nor 134225558 or more stores offsets 0 to 17 only, and its LP-UTF16 prefix follows at 18.
/// ```
pub(crate) mod sketch_item_dimension_frame_text {
    /// Offset of `style_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const STYLE_BYTE: usize = 0;
    /// Offset of `marker` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const MARKER: usize = 17;
    /// Offset of `zero_byte` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_BYTE: usize = 18;
}

/// Byte offsets for the `sketch_item_dimension_frame_head_typed` record.
///
/// Spec §Records of a Sketch item. Record length 79 B.
///
/// ```text
/// Offsets are relative to the frame's indexed header in the container generation that writes typed references. Derived: each measured member, the typed reference and its u32 relation ordinal, is 55 bytes and the first starts at 79.
/// ```
pub(crate) mod sketch_item_dimension_frame_head_typed {
    /// Offset of `zero_run` (`bytes[8]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Stated value of `zero_run` (`bytes[8]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `marker` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const MARKER: usize = 19;
    /// Stated value of `marker` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `operand_count` (`u32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const OPERAND_COUNT: usize = 20;
    /// Offset of `null_locus` (`bytes[51]`). Spec §Records of a Sketch item.
    pub(crate) const NULL_LOCUS: usize = 24;
}

/// Byte offsets for the `sketch_item_dimension_frame_paired_typed` record.
///
/// Spec §Records of a Sketch item. Record length 139 B.
///
/// ```text
/// Offsets are relative to the paired indexed header in the container generation that writes typed references.
/// ```
pub(crate) mod sketch_item_dimension_frame_paired_typed {
    /// Offset of `zero_run` (`bytes[8]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN: usize = 11;
    /// Stated value of `zero_run` (`bytes[8]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `container` (`bytes[51]`). Spec §Records of a Sketch item.
    pub(crate) const CONTAINER: usize = 19;
    /// Offset of `zero_run_2` (`bytes[12]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN_2: usize = 70;
    /// Stated value of `zero_run_2` (`bytes[12]`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_RUN_2_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `scale` (`f32`, little-endian). Spec §Records of a Sketch item.
    pub(crate) const SCALE: usize = 82;
    /// Stated value of `scale` (`f32`). Spec §Records of a Sketch item.
    pub(crate) const SCALE_VALUE: f32 = 1.0;
    /// Offset of `flag` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const FLAG: usize = 86;
    /// Offset of `zero` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO: usize = 87;
    /// Stated value of `zero` (`u8`). Spec §Records of a Sketch item.
    pub(crate) const ZERO_VALUE: u8 = 0;
    /// Offset of `container_closing` (`bytes[51]`). Spec §Records of a Sketch item.
    pub(crate) const CONTAINER_CLOSING: usize = 88;
}

/// Byte offsets for the `base_feature_zero_record` record.
///
/// Spec §Records of a Base Feature design. Record length 22 B.
///
/// ```text
/// Record 2, type `3B9288E7-E1DE-414D-90BD-1C0CDAC77EB1`.
/// ```
pub(crate) mod base_feature_zero_record {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 22] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_components_root` record.
///
/// Spec §Records of a Base Feature design. Record length 77 B.
///
/// ```text
/// Record 4, the components root.
/// ```
pub(crate) mod base_feature_components_root {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 65;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 77] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0e, 0x00, 0x00, 0x00, 0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e, 0x74, 0x73, 0x52,
        0x6f, 0x6f, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0e, 0x00,
        0x00, 0x00, 0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e, 0x74, 0x73, 0x52, 0x6f, 0x6f,
        0x74, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (65, 11)];
}

/// Byte offsets for the `base_feature_aggregate_link_25` record.
///
/// Spec §Records of a Base Feature design. Record length 36 B.
///
/// ```text
/// Record 5, type `F9CB8717-EB86-47F2-AAA7-39E142C57A09`.
/// ```
pub(crate) mod base_feature_aggregate_link_25 {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 25;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 36] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (25, 11)];
}

/// Byte offsets for the `base_feature_component_naming_space` record.
///
/// Spec §Records of a Base Feature design. Record length 52 B.
///
/// ```text
/// Record 6, the component naming space.
/// ```
pub(crate) mod base_feature_component_naming_space {
    /// Offset of `act_naming_space_link` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ACT_NAMING_SPACE_LINK: usize = 21;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 41;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 52] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (21, 15), (41, 11)];
}

/// Byte offsets for the `base_feature_sketch_collection` record.
///
/// Spec §Records of a Base Feature design. Record length 115 B.
///
/// ```text
/// Record 10, the sketch collection.
/// ```
pub(crate) mod base_feature_sketch_collection {
    /// Offset of `curve_collection` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const CURVE_COLLECTION: usize = 88;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 104;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 115] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x0e, 0x00, 0x00, 0x00, 0x63,
        0x72, 0x76, 0x5f, 0x74, 0x61, 0x67, 0x5f, 0x69, 0x64, 0x5f, 0x69, 0x64, 0x78, 0x17, 0x00,
        0x00, 0x00, 0x49, 0x6e, 0x74, 0x72, 0x69, 0x6e, 0x73, 0x69, 0x63, 0x4d, 0x65, 0x74, 0x61,
        0x54, 0x79, 0x70, 0x65, 0x75, 0x69, 0x6e, 0x74, 0x36, 0x34, 0x64, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (88, 11), (104, 11)];
}

/// Byte offsets for the `base_feature_record_11` record.
///
/// Spec §Records of a Base Feature design. Record length 70 B.
///
/// ```text
/// Record 11, type `A8635B5F-1E2C-45FD-8BA9-0173B0FEB75E`.
/// ```
pub(crate) mod base_feature_record_11 {
    /// Offset of `record_21` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_21: usize = 43;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 59;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 70] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (43, 11), (59, 11)];
}

/// Byte offsets for the `base_feature_flagged_aggregate_link_42` record.
///
/// Spec §Records of a Base Feature design. Record length 42 B.
///
/// ```text
/// Records 12 and 37.
/// ```
pub(crate) mod base_feature_flagged_aggregate_link_42 {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 31;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 42] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (31, 11)];
}

/// Byte offsets for the `base_feature_flagged_aggregate_link_46` record.
///
/// Spec §Records of a Base Feature design. Record length 46 B.
///
/// ```text
/// Record 13.
/// ```
pub(crate) mod base_feature_flagged_aggregate_link_46 {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 35;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 46] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (35, 11)];
}

/// Byte offsets for the `base_feature_aggregate_link_41` record.
///
/// Spec §Records of a Base Feature design. Record length 41 B.
///
/// ```text
/// Records 14, 16, 20, 21, and 22.
/// ```
pub(crate) mod base_feature_aggregate_link_41 {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 30;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 41] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (30, 11)];
}

/// Byte offsets for the `base_feature_aggregate_link_45` record.
///
/// Spec §Records of a Base Feature design. Record length 45 B.
///
/// ```text
/// Record 15.
/// ```
pub(crate) mod base_feature_aggregate_link_45 {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 34;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 45] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (34, 11)];
}

/// Byte offsets for the `base_feature_alternate_owner_list_empty` record.
///
/// Spec §Records of a Base Feature design. Record length 42 B.
///
/// ```text
/// Record 19 with no sheet body.
/// ```
pub(crate) mod base_feature_alternate_owner_list_empty {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 31;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 42] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (31, 11)];
}

/// Byte offsets for the `base_feature_paired_record_23` record.
///
/// Spec §Records of a Base Feature design. Record length 59 B.
///
/// ```text
/// Record 23.
/// ```
pub(crate) mod base_feature_paired_record_23 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 25;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 48;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 59] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (25, 11), (48, 11)];
}

/// Byte offsets for the `base_feature_paired_aggregate_link_55` record.
///
/// Spec §Records of a Base Feature design. Record length 55 B.
///
/// ```text
/// Records 32 and 33.
/// ```
pub(crate) mod base_feature_paired_aggregate_link_55 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 21;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 44;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 55] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (21, 11), (44, 11)];
}

/// Byte offsets for the `base_feature_record_34` record.
///
/// Spec §Records of a Base Feature design. Record length 80 B.
///
/// ```text
/// Record 34.
/// ```
pub(crate) mod base_feature_record_34 {
    /// Offset of `record_39` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_39: usize = 21;
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 46;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 69;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 80] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x80,
        0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (21, 11), (46, 11), (69, 11)];
}

/// Byte offsets for the `base_feature_record_36` record.
///
/// Spec §Records of a Base Feature design. Record length 60 B.
///
/// ```text
/// Record 36.
/// ```
pub(crate) mod base_feature_record_36 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 26;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 49;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 60] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (26, 11), (49, 11)];
}

/// Byte offsets for the `base_feature_record_38` record.
///
/// Spec §Records of a Base Feature design. Record length 62 B.
///
/// ```text
/// Record 38.
/// ```
pub(crate) mod base_feature_record_38 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 27;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 51;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 62] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (27, 11), (51, 11)];
}

/// Byte offsets for the `base_feature_record_39` record.
///
/// Spec §Records of a Base Feature design. Record length 60 B.
///
/// ```text
/// Record 39.
/// ```
pub(crate) mod base_feature_record_39 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 21;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 49;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 60] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (21, 11), (49, 11)];
}

/// Byte offsets for the `base_feature_record_40` record.
///
/// Spec §Records of a Base Feature design. Record length 61 B.
///
/// ```text
/// Record 40.
/// ```
pub(crate) mod base_feature_record_40 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 27;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 50;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 61] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (27, 11), (50, 11)];
}

/// Byte offsets for the `base_feature_record_41` record.
///
/// Spec §Records of a Base Feature design. Record length 72 B.
///
/// ```text
/// Record 41.
/// ```
pub(crate) mod base_feature_record_41 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 26;
    /// Offset of `record_42` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_42: usize = 50;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 61;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 72] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (26, 11), (50, 11), (61, 11)];
}

/// Byte offsets for the `base_feature_record_42` record.
///
/// Spec §Records of a Base Feature design. Record length 67 B.
///
/// ```text
/// Record 42.
/// ```
pub(crate) mod base_feature_record_42 {
    /// Offset of `asset_manager` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ASSET_MANAGER: usize = 21;
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 36;
    /// Offset of `record_41` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_41: usize = 56;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 67] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (21, 11), (36, 11), (56, 11)];
}

/// Byte offsets for the `base_feature_component_instances_root` record.
///
/// Spec §Records of a Base Feature design. Record length 85 B.
///
/// ```text
/// Record 44.
/// ```
pub(crate) mod base_feature_component_instances_root {
    /// Offset of `root_instance` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ROOT_INSTANCE: usize = 73;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 85] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x16, 0x00, 0x00, 0x00, 0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e, 0x74, 0x49, 0x6e,
        0x73, 0x74, 0x61, 0x6e, 0x63, 0x65, 0x73, 0x52, 0x6f, 0x6f, 0x74, 0x00, 0x00, 0x16, 0x00,
        0x00, 0x00, 0x43, 0x6f, 0x6d, 0x70, 0x6f, 0x6e, 0x65, 0x6e, 0x74, 0x49, 0x6e, 0x73, 0x74,
        0x61, 0x6e, 0x63, 0x65, 0x73, 0x52, 0x6f, 0x6f, 0x74, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (73, 11)];
}

/// Byte offsets for the `base_feature_visual_analyses` record.
///
/// Spec §Records of a Base Feature design. Record length 114 B.
///
/// ```text
/// Record 45.
/// ```
pub(crate) mod base_feature_visual_analyses {
    /// Offset of `record_0_a` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0_A: usize = 35;
    /// Offset of `record_0_b` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0_B: usize = 56;
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 76;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 114] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0e, 0x00, 0x00, 0x00, 0x56, 0x69, 0x73, 0x75, 0x61, 0x6c, 0x41, 0x6e, 0x61, 0x6c, 0x79,
        0x73, 0x65, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x0e, 0x00, 0x00, 0x00, 0x56, 0x69, 0x73, 0x75, 0x61, 0x6c, 0x41, 0x6e, 0x61, 0x6c,
        0x79, 0x73, 0x65, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (35, 11), (56, 11), (76, 11)];
}

/// Byte offsets for the `unit_record_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 21 B.
///
/// ```text
/// The fixed start of a unit-system record and of a ModelingLength or ModelingMass entry; the LP-ASCII key follows at offset 21.
/// ```
pub(crate) mod unit_record_prefix {
    /// Offset of `zero` (`bytes[10]`). Spec §Records of a Base Feature design.
    pub(crate) const ZERO: usize = 11;
    /// Stated value of `zero` (`bytes[10]`). Spec §Records of a Base Feature design.
    pub(crate) const ZERO_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `base_feature_unit_system_root` record.
///
/// Spec §Records of a Base Feature design. Record length 103 B.
///
/// ```text
/// Record 46.
/// ```
pub(crate) mod base_feature_unit_system_root {
    /// Offset of `cm_mks` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const CM_MKS: usize = 36;
    /// Offset of `mm_mks` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const MM_MKS: usize = 47;
    /// Offset of `m_mks` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const M_MKS: usize = 58;
    /// Offset of `inch_imperial` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const INCH_IMPERIAL: usize = 69;
    /// Offset of `imperial` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const IMPERIAL: usize = 80;
    /// Offset of `custom` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const CUSTOM: usize = 91;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 103] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0b, 0x00, 0x00, 0x00, 0x55, 0x6e, 0x69, 0x74, 0x53, 0x79, 0x73, 0x74, 0x65, 0x6d, 0x73,
        0x00, 0x00, 0x06, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 7] = [
        (0, 11),
        (36, 11),
        (47, 11),
        (58, 11),
        (69, 11),
        (80, 11),
        (91, 11),
    ];
}

/// Byte offsets for the `base_feature_named_tracked_entity_set` record.
///
/// Spec §Records of a Base Feature design. Record length 48 B.
///
/// ```text
/// Record 161.
/// ```
pub(crate) mod base_feature_named_tracked_entity_set {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 48] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x15, 0x00, 0x00, 0x00, 0x4e, 0x61, 0x6d, 0x65, 0x64, 0x54, 0x72, 0x61, 0x63, 0x6b, 0x65,
        0x64, 0x45, 0x6e, 0x74, 0x69, 0x74, 0x79, 0x53, 0x65, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_record_162` record.
///
/// Spec §Records of a Base Feature design. Record length 51 B.
///
/// ```text
/// Record 162.
/// ```
pub(crate) mod base_feature_record_162 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 21;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 40;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 51] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (21, 11), (40, 11)];
}

/// Byte offsets for the `base_feature_named_view_list` record.
///
/// Spec §Records of a Base Feature design. Record length 70 B.
///
/// ```text
/// Record 163.
/// ```
pub(crate) mod base_feature_named_view_list {
    /// Offset of `top` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const TOP: usize = 25;
    /// Offset of `front` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const FRONT: usize = 36;
    /// Offset of `right` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RIGHT: usize = 47;
    /// Offset of `home` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const HOME: usize = 58;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 70] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 5] =
        [(0, 11), (25, 11), (36, 11), (47, 11), (58, 11)];
}

/// Byte offsets for the `base_feature_camera` record.
///
/// Spec §Records of a Base Feature design. Record length 153 B.
///
/// ```text
/// Records 164, 166, 168, and 170. Values are stated where every camera of every design agrees; the fields of the fitted form depend on the body.
/// ```
pub(crate) mod base_feature_camera {
    /// Offset of `extent_0` (`f64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const EXTENT_0: usize = 43;
    /// Offset of `extent_1` (`f64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const EXTENT_1: usize = 51;
    /// Offset of `eye` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const EYE: usize = 77;
    /// Offset of `target` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const TARGET: usize = 105;
    /// Offset of `up` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const UP: usize = 129;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 153] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x40, 0x41, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x0c, 0x26, 0xf7, 0xf8, 0x41, 0x44,
        0xd9, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 6] =
        [(0, 11), (43, 8), (51, 8), (77, 24), (105, 24), (129, 24)];
}

/// Byte offsets for the `base_feature_view_name_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 22 B.
///
/// ```text
/// Records 165, 167, 169, and 171; the LP-UTF16 view name, the camera, and the named-view list follow.
/// ```
pub(crate) mod base_feature_view_name_prefix {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 22] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_lighting_environment` record.
///
/// Spec §Records of a Base Feature design. Record length 261 B.
///
/// ```text
/// Record 172.
/// ```
pub(crate) mod base_feature_lighting_environment {
    /// Offset of `name` (`bytes[36]`). Spec §Records of a Base Feature design.
    pub(crate) const NAME: usize = 21;
    /// Offset of `colour` (`f32[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const COLOUR: usize = 69;
    /// Offset of `record_0` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0: usize = 135;
    /// Offset of `environment` (`bytes[18]`). Spec §Records of a Base Feature design.
    pub(crate) const ENVIRONMENT: usize = 148;
    /// Offset of `entry_175` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_175: usize = 175;
    /// Offset of `entry_176` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_176: usize = 186;
    /// Offset of `entry_173` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_173: usize = 197;
    /// Offset of `entry_174` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_174: usize = 208;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 261] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x80, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x7a, 0x44, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0xe4, 0xcb, 0x16, 0xc0, 0x00, 0x00, 0x18, 0x41, 0x00, 0x00, 0x80, 0x3f, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x42, 0x44, 0xd9, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x62, 0x40, 0xcd, 0xcc, 0xcc, 0x3d, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 9] = [
        (0, 11),
        (21, 36),
        (69, 12),
        (135, 11),
        (148, 18),
        (175, 11),
        (186, 11),
        (197, 11),
        (208, 11),
    ];
}

/// Byte offsets for the `base_feature_archive_entry_name` record.
///
/// Spec §Records of a Base Feature design. Record length 25 B.
///
/// ```text
/// Records 173 to 176.
/// ```
pub(crate) mod base_feature_archive_entry_name {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 25] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_working_model_placeholder_root` record.
///
/// Spec §Records of a Base Feature design. Record length 99 B.
///
/// ```text
/// Record 177.
/// ```
pub(crate) mod base_feature_working_model_placeholder_root {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 48;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 99] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x1b, 0x00, 0x00, 0x00, 0x57, 0x6f, 0x72, 0x6b, 0x69, 0x6e, 0x67, 0x4d, 0x6f, 0x64, 0x65,
        0x6c, 0x50, 0x6c, 0x61, 0x63, 0x65, 0x68, 0x6f, 0x6c, 0x64, 0x65, 0x72, 0x52, 0x6f, 0x6f,
        0x74, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x1b, 0x00, 0x00, 0x00, 0x57, 0x6f, 0x72, 0x6b, 0x69, 0x6e, 0x67, 0x4d,
        0x6f, 0x64, 0x65, 0x6c, 0x50, 0x6c, 0x61, 0x63, 0x65, 0x68, 0x6f, 0x6c, 0x64, 0x65, 0x72,
        0x52, 0x6f, 0x6f, 0x74, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (48, 11)];
}

/// Byte offsets for the `base_feature_record_178` record.
///
/// Spec §Records of a Base Feature design. Record length 57 B.
///
/// ```text
/// Record 178.
/// ```
pub(crate) mod base_feature_record_178 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 22;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 46;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 57] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (22, 11), (46, 11)];
}

/// Byte offsets for the `base_feature_ogs_serializer` record.
///
/// Spec §Records of a Base Feature design. Record length 38 B.
///
/// ```text
/// Record 184.
/// ```
pub(crate) mod base_feature_ogs_serializer {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 38] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0d, 0x00, 0x00, 0x00, 0x4f, 0x47, 0x53, 0x53, 0x65, 0x72, 0x69, 0x61, 0x6c, 0x69, 0x7a,
        0x65, 0x72, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_configuration_table_trigger` record.
///
/// Spec §Records of a Base Feature design. Record length 202 B.
///
/// ```text
/// Record 185; the basename holds a 36-character UUID.
/// ```
pub(crate) mod base_feature_configuration_table_trigger {
    /// Offset of `basename` (`bytes[136]`). Spec §Records of a Base Feature design.
    pub(crate) const BASENAME: usize = 66;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 202] = *b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0)\0\0\0DesignConfigurationTableSerializerTrigger\0\0D\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (66, 136)];
}

/// Byte offsets for the `base_feature_configuration_rule_trigger` record.
///
/// Spec §Records of a Base Feature design. Record length 207 B.
///
/// ```text
/// Record 186; the basename holds a 36-character UUID.
/// ```
pub(crate) mod base_feature_configuration_rule_trigger {
    /// Offset of `basename` (`bytes[142]`). Spec §Records of a Base Feature design.
    pub(crate) const BASENAME: usize = 65;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 207] = *b"\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0(\0\0\0DesignConfigurationRuleSerializerTrigger\0\0G\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (65, 142)];
}

/// Byte offsets for the `base_feature_record_194` record.
///
/// Spec §Records of a Base Feature design. Record length 60 B.
///
/// ```text
/// Record 194.
/// ```
pub(crate) mod base_feature_record_194 {
    /// Offset of `paired_header` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PAIRED_HEADER: usize = 25;
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 49;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 60] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (25, 11), (49, 11)];
}

/// Byte offsets for the `base_feature_snapshot_map_companion` record.
///
/// Spec §Records of a Base Feature design. Record length 39 B.
///
/// ```text
/// Record 196.
/// ```
pub(crate) mod base_feature_snapshot_map_companion {
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 39] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 1] = [(0, 11)];
}

/// Byte offsets for the `base_feature_scene_node` record.
///
/// Spec §Records of a Base Feature design. Record length 133 B.
///
/// ```text
/// Records 188 and 220.
/// ```
pub(crate) mod base_feature_scene_node {
    /// Offset of `box_record` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const BOX_RECORD: usize = 33;
    /// Offset of `auxiliary` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AUXILIARY: usize = 48;
    /// Offset of `box` (`f64[6]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const BOX: usize = 84;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 133] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x02,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x03,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (33, 11), (48, 11), (84, 48)];
}

/// Byte offsets for the `base_feature_scene_box` record.
///
/// Spec §Records of a Base Feature design. Record length 95 B.
///
/// ```text
/// Records 189 and 221.
/// ```
pub(crate) mod base_feature_scene_box {
    /// Offset of `box` (`f64[6]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const BOX: usize = 46;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 95] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 2] = [(0, 11), (46, 48)];
}

/// Byte offsets for the `base_feature_scene_auxiliary` record.
///
/// Spec §Records of a Base Feature design. Record length 144 B.
///
/// ```text
/// Records 190 and 222.
/// ```
pub(crate) mod base_feature_scene_auxiliary {
    /// Offset of `record_0` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0: usize = 69;
    /// Offset of `box` (`f64[6]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const BOX: usize = 95;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 144] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 3] = [(0, 11), (69, 11), (95, 48)];
}

/// Byte offsets for the `base_feature_root_instance` record.
///
/// Spec §Records of a Base Feature design. Record length 252 B.
///
/// ```text
/// Record 43 with no properties.
/// ```
pub(crate) mod base_feature_root_instance {
    /// Offset of `aggregate` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 36;
    /// Offset of `guid_a` (`bytes[76]`). Spec §Records of a Base Feature design.
    pub(crate) const GUID_A: usize = 62;
    /// Offset of `guid_b` (`bytes[76]`). Spec §Records of a Base Feature design.
    pub(crate) const GUID_B: usize = 138;
    /// Offset of `act_instance_root` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ACT_INSTANCE_ROOT: usize = 214;
    /// Offset of `aggregate_repeat` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE_REPEAT: usize = 230;
    /// Offset of `record_0` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_0: usize = 241;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 252] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0c, 0x00, 0x00, 0x00, 0x72, 0x6f, 0x6f, 0x74, 0x49, 0x6e, 0x73, 0x74, 0x61, 0x6e, 0x63,
        0x65, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 7] = [
        (0, 11),
        (36, 11),
        (62, 76),
        (138, 76),
        (214, 15),
        (230, 11),
        (241, 11),
    ];
}

/// Byte offsets for the `base_feature_protein_asset_manager` record.
///
/// Spec §Records of a Base Feature design. Record length 334 B.
///
/// ```text
/// Record 1 with one appearance (`a = 1`) and a basename of 57 code units.
/// ```
pub(crate) mod base_feature_protein_asset_manager {
    /// Offset of `material_guid` (`bytes[76]`). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_GUID: usize = 44;
    /// Offset of `material_references` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const MATERIAL_REFERENCES: usize = 124;
    /// Offset of `appearance_guid` (`bytes[76]`). Spec §Records of a Base Feature design.
    pub(crate) const APPEARANCE_GUID: usize = 132;
    /// Offset of `appearance_references` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const APPEARANCE_REFERENCES: usize = 212;
    /// Offset of `basename` (`bytes[114]`). Spec §Records of a Base Feature design.
    pub(crate) const BASENAME: usize = 220;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 334] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x13, 0x00, 0x00, 0x00, 0x50, 0x72, 0x6f, 0x74, 0x65, 0x69, 0x6e, 0x41, 0x73, 0x73, 0x65,
        0x74, 0x4d, 0x61, 0x6e, 0x61, 0x67, 0x65, 0x72, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x39, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 6] =
        [(0, 11), (44, 76), (124, 4), (132, 76), (212, 4), (220, 114)];
}

/// Byte offsets for the `base_feature_asset_settings` record.
///
/// Spec §Records of a Base Feature design. Record length 494 B.
///
/// ```text
/// Record 0. Values are stated where every design agrees; the view block and the scene fields of the fitted form depend on the body.
/// ```
pub(crate) mod base_feature_asset_settings {
    /// Offset of `key` (`bytes[17]`). Spec §Records of a Base Feature design.
    pub(crate) const KEY: usize = 15;
    /// Stated value of `key` (`bytes[17]`). Spec §Records of a Base Feature design.
    pub(crate) const KEY_VALUE: [u8; 17] = [
        0x0d, 0x00, 0x00, 0x00, 0x41, 0x73, 0x73, 0x65, 0x74, 0x53, 0x65, 0x74, 0x74, 0x69, 0x6e,
        0x67, 0x73,
    ];
    /// Offset of `unit_system` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const UNIT_SYSTEM: usize = 38;
    /// Offset of `view_a_extent_0` (`f64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const VIEW_A_EXTENT_0: usize = 58;
    /// Offset of `view_b_extent_0` (`f64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const VIEW_B_EXTENT_0: usize = 154;
    /// Offset of `front_a` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const FRONT_A: usize = 246;
    /// Offset of `up_a` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const UP_A: usize = 270;
    /// Offset of `zero_d` (`bytes[37]`). Spec §Records of a Base Feature design.
    pub(crate) const ZERO_D: usize = 304;
    /// Offset of `named_views` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const NAMED_VIEWS: usize = 350;
    /// Offset of `lighting` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const LIGHTING: usize = 367;
    /// Offset of `scene_centre` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const SCENE_CENTRE: usize = 378;
    /// Offset of `scene_scale` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const SCENE_SCALE: usize = 402;
    /// Offset of `scene_radius` (`f64`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const SCENE_RADIUS: usize = 426;
    /// Offset of `front_b` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const FRONT_B: usize = 434;
    /// Offset of `up_b` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const UP_B: usize = 458;
    /// Offset of `record_2` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_2: usize = 483;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 494] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x0d, 0x00, 0x00, 0x00, 0x41, 0x73, 0x73, 0x65, 0x74, 0x53, 0x65, 0x74, 0x74, 0x69, 0x6e,
        0x67, 0x73, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0xcd, 0xcc, 0xcc, 0xcc,
        0xcc, 0xcc, 0xfc, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0xf0, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 22] = [
        (0, 11),
        (38, 11),
        (58, 8),
        (66, 8),
        (74, 24),
        (102, 24),
        (126, 24),
        (154, 8),
        (162, 8),
        (170, 24),
        (198, 24),
        (222, 24),
        (246, 24),
        (270, 24),
        (350, 11),
        (367, 11),
        (378, 24),
        (402, 24),
        (426, 8),
        (434, 24),
        (458, 24),
        (483, 11),
    ];
}

/// Byte offsets for the `asset_settings_v0` record.
///
/// Spec §Records of a Base Feature design. Record length 393 B.
///
/// ```text
/// The form of type version 0. It has no lists and no separator.
/// ```
pub(crate) mod asset_settings_v0 {
    /// Record length in bytes. Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const LEN: usize = 393;
    /// Offset of `zero_b` (`bytes[2]`). Spec §Records of a Base Feature design.
    pub(crate) const ZERO_B: usize = 32;
    /// Stated value of `zero_b` (`bytes[2]`). Spec §Records of a Base Feature design.
    pub(crate) const ZERO_B_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `unit_system` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const UNIT_SYSTEM: usize = 34;
    /// Offset of `view_a_extent_0` (`f64`, little-endian). Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const VIEW_A_EXTENT_0: usize = 45;
    /// Offset of `front_a` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const FRONT_A: usize = 229;
    /// Offset of `up_a` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const UP_A: usize = 253;
    /// Offset of `scene_scale` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const SCENE_SCALE: usize = 312;
    /// Offset of `front_b` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const FRONT_B: usize = 344;
    /// Offset of `up_b` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const UP_B: usize = 368;
}

/// Byte offsets for the `asset_settings_v18` record.
///
/// Spec §Records of a Base Feature design. Record length 515 B.
///
/// ```text
/// Record 0 in the 515-byte form: the long run lies between the named-view slot and the lighting slot.
/// ```
pub(crate) mod asset_settings_v18 {
    /// Record length in bytes. Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const LEN: usize = 515;
    /// Offset of `front_b` (`f64[3]`, little-endian). Spec §Records of a Base Feature design.
    #[cfg(test)]
    pub(crate) const FRONT_B: usize = 455;
}

/// Byte offsets for the `base_feature_browser_entry` record.
///
/// Spec §Records of a Base Feature design. Record length 115 B.
///
/// ```text
/// Browser records with no children and no kind name; the counts shift later fields by eleven bytes per child and by the kind-name length.
/// ```
pub(crate) mod base_feature_browser_entry {
    /// Offset of `design_record` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_RECORD: usize = 24;
    /// Offset of `position` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const POSITION: usize = 39;
    /// Offset of `child_count` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const CHILD_COUNT: usize = 54;
    /// Offset of `design_record_repeat` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_RECORD_REPEAT: usize = 58;
    /// Offset of `parent` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PARENT: usize = 85;
    /// Offset of `browser_root` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const BROWSER_ROOT: usize = 96;
    /// Offset of `kind_length` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const KIND_LENGTH: usize = 107;
    /// Offset of `terminator` (`u32`, little-endian). Spec §Records of a Base Feature design.
    pub(crate) const TERMINATOR: usize = 111;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 115] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 5] =
        [(0, 11), (24, 15), (58, 15), (85, 11), (96, 11)];
}

/// Byte offsets for the `base_feature_browser_document_structure_entry` record.
///
/// Spec §Records of a Base Feature design. Record length 153 B.
///
/// ```text
/// Browser record 29.
/// ```
pub(crate) mod base_feature_browser_document_structure_entry {
    /// Offset of `design_record` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_RECORD: usize = 24;
    /// Offset of `extra_design_record` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const EXTRA_DESIGN_RECORD: usize = 49;
    /// Offset of `parent` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const PARENT: usize = 86;
    /// Offset of `browser_root` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const BROWSER_ROOT: usize = 97;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 153] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x25, 0x00, 0x00, 0x00, 0x4e, 0x61, 0x3a, 0x3a, 0x44, 0x6f, 0x63, 0x75,
        0x6d, 0x65, 0x6e, 0x74, 0x53, 0x74, 0x72, 0x75, 0x63, 0x74, 0x75, 0x72, 0x65, 0x54, 0x79,
        0x70, 0x65, 0x42, 0x72, 0x6f, 0x77, 0x73, 0x65, 0x72, 0x45, 0x6e, 0x74, 0x72, 0x79, 0x00,
        0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 5] =
        [(0, 11), (24, 15), (49, 15), (86, 11), (97, 11)];
}

/// Byte offsets for the `base_feature_browser_component_node` record.
///
/// Spec §Records of a Base Feature design. Record length 464 B.
///
/// ```text
/// Browser record 1.
/// ```
pub(crate) mod base_feature_browser_component_node {
    /// Offset of `aggregate` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const AGGREGATE: usize = 24;
    /// Offset of `naming_space` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const NAMING_SPACE: usize = 43;
    /// Offset of `record_23` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const RECORD_23: usize = 62;
    /// Offset of `root_instance` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ROOT_INSTANCE: usize = 81;
    /// Offset of `act_instance_root` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ACT_INSTANCE_ROOT: usize = 102;
    /// Offset of `design_aggregate` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_AGGREGATE: usize = 122;
    /// Offset of `design_naming_space` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_NAMING_SPACE: usize = 137;
    /// Offset of `design_record_23` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const DESIGN_RECORD_23: usize = 152;
    /// Offset of `children` (`bytes[242]`). Spec §Records of a Base Feature design.
    pub(crate) const CHILDREN: usize = 176;
    /// Offset of `root_instance_repeat` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ROOT_INSTANCE_REPEAT: usize = 418;
    /// Offset of `browser_root` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const BROWSER_ROOT: usize = 433;
    /// Offset of `browser_root_repeat` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const BROWSER_ROOT_REPEAT: usize = 445;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 464] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x01, 0x04, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x03, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x16, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 13] = [
        (0, 11),
        (24, 15),
        (43, 15),
        (62, 15),
        (81, 15),
        (102, 15),
        (122, 15),
        (137, 15),
        (152, 15),
        (176, 242),
        (418, 15),
        (433, 11),
        (445, 11),
    ];
}

/// Byte offsets for the `base_feature_browser_root_prefix` record.
///
/// Spec §Records of a Base Feature design. Record length 696 B.
///
/// ```text
/// Browser record 0 through the component-node reference; the entry-map pairs are in any order, and the named-entry map follows.
/// ```
pub(crate) mod base_feature_browser_root_prefix {
    /// Offset of `root_instance` (`bytes[15]`). Spec §Records of a Base Feature design.
    pub(crate) const ROOT_INSTANCE: usize = 41;
    /// Offset of `entry_pairs` (`bytes[624]`). Spec §Records of a Base Feature design.
    pub(crate) const ENTRY_PAIRS: usize = 61;
    /// Offset of `component_node` (`bytes[11]`). Spec §Records of a Base Feature design.
    pub(crate) const COMPONENT_NODE: usize = 685;
    /// The record with each stated field value at its offset and zero bytes elsewhere. Spec §Records of a Base Feature design.
    pub(crate) const TEMPLATE: [u8; 696] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x14, 0x00, 0x00, 0x00, 0x50, 0x65, 0x72, 0x73, 0x69, 0x73, 0x74, 0x42, 0x72, 0x6f, 0x77,
        0x73, 0x65, 0x72, 0x52, 0x6f, 0x6f, 0x74, 0x49, 0x64, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x18, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// The `(offset, width)` of each field with no stated value, the header included. Spec §Records of a Base Feature design.
    pub(crate) const UNSTATED: [(usize, usize); 4] = [(0, 11), (41, 15), (61, 624), (685, 11)];
}

/// Byte offsets for the `manifest_reference_extension_prefix` record.
///
/// Spec §1.4. Record length 9 B.
///
/// ```text
/// Offsets are relative to the generation extension after the capability registry.
/// ```
pub(crate) mod manifest_reference_extension_prefix {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 9;
    /// Stated value of `zero_run` (`bytes[4]`). Spec §1.4.
    pub(crate) const ZERO_RUN_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Stated value of `reference_flag` (`u8`). Spec §1.4.
    pub(crate) const REFERENCE_FLAG_VALUE: u8 = 1;
}

/// Byte offsets for the `rectangular_pattern_linked_spacing_direction_record` record.
///
/// Spec §Assembly operands. Record length 216 B.
pub(crate) mod rectangular_pattern_linked_spacing_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 216;
    /// Offset of `selection_link_one` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_LINK_ONE: usize = 108;
    /// Offset of `selection_link_two` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_LINK_TWO: usize = 119;
    /// Offset of `auxiliary_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const AUXILIARY_COUNT: usize = 130;
}

/// Byte offsets for the `rectangular_pattern_linked_extent_direction_record` record.
///
/// Spec §Assembly operands. Record length 215 B.
pub(crate) mod rectangular_pattern_linked_extent_direction_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 215;
    /// Offset of `separator_zero_run` (`bytes[2]`). Spec §Assembly operands.
    pub(crate) const SEPARATOR_ZERO_RUN: usize = 190;
    /// Offset of `index_plus_one_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const INDEX_PLUS_ONE_REFERENCE: usize = 192;
}

/// Byte offsets for the `local_component_occurrence_attributed_source_matrix` record.
///
/// Spec §3.1. Record length 129 B.
///
/// ```text
/// Offsets are relative to the source flag after the occurrence ordinal. The carrier GUID follows this matrix.
/// ```
pub(crate) mod local_component_occurrence_attributed_source_matrix {
    /// Offset of `source_flag` (`u8`). Spec §3.1.
    pub(crate) const SOURCE_FLAG: usize = 0;
    /// Stated value of `source_flag` (`u8`). Spec §3.1.
    pub(crate) const SOURCE_FLAG_VALUE: u8 = 0;
    /// Offset of `source_matrix` (`bytes[128]`). Spec §3.1.
    pub(crate) const SOURCE_MATRIX: usize = 1;
}

/// Byte offsets for the `current_extrude_tapered_through_all_tail` record.
///
/// Spec §3.1. Record length 39 B.
///
/// ```text
/// Offsets are relative to the first-side extent word.
/// ```
pub(crate) mod current_extrude_tapered_through_all_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 39;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 0;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `separator` (`u8`). Spec §3.1.
    pub(crate) const SEPARATOR: usize = 4;
    /// Offset of `first_control` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_CONTROL: usize = 5;
    /// Stated value of `first_control` (`u32`). Spec §3.1.
    pub(crate) const FIRST_CONTROL_VALUE: u32 = 0x0000_0002;
    /// Offset of `target_option` (`u32`, little-endian). Spec §3.1.
    pub(crate) const TARGET_OPTION: usize = 9;
    /// Stated value of `target_option` (`u32`). Spec §3.1.
    pub(crate) const TARGET_OPTION_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 13;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `zero_run_2` (`bytes[2]`). Spec §3.1.
    pub(crate) const ZERO_RUN_2: usize = 17;
    /// Offset of `second_control` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_CONTROL: usize = 19;
    /// Stated value of `second_control` (`u32`). Spec §3.1.
    pub(crate) const SECOND_CONTROL_VALUE: u32 = 0x0000_0002;
    /// Offset of `second_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_REFERENCE: usize = 23;
    /// Offset of `post_taper_separator` (`u8`). Spec §3.1.
    pub(crate) const POST_TAPER_SEPARATOR: usize = 34;
    /// Offset of `measurement` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEASUREMENT: usize = 35;
    /// Stated value of `measurement` (`u32`). Spec §3.1.
    pub(crate) const MEASUREMENT_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `geometric_relationship_scope_prologue` record.
///
/// Spec §Assembly operands. Record length 29 B.
///
/// ```text
/// `N` eleven-byte relation references follow, then the u32 operand count, two locator references, and the constraint-set reference.
/// ```
pub(crate) mod geometric_relationship_scope_prologue {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 29;
    /// Offset of `relation_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const RELATION_COUNT: usize = 25;
}

/// Byte offsets for the `geometric_relationship_linear_relation` record.
///
/// Spec §Assembly operands. Record length 170 B.
pub(crate) mod geometric_relationship_linear_relation {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 170;
    /// Offset of `relation_code` (`u8`). Spec §Assembly operands.
    pub(crate) const RELATION_CODE: usize = 22;
    /// Offset of `owner` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const OWNER: usize = 28;
    /// Offset of `flip_word` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const FLIP_WORD: usize = 39;
    /// Offset of `first_point` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_POINT: usize = 47;
    /// Offset of `first_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR: usize = 62;
    /// Offset of `component` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const COMPONENT: usize = 73;
    /// Offset of `first_group` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_GROUP: usize = 88;
    /// Offset of `second_group` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_GROUP: usize = 103;
    /// Offset of `second_point` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_POINT: usize = 118;
    /// Offset of `second_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR: usize = 133;
    /// Offset of `timestamp_table` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const TIMESTAMP_TABLE: usize = 147;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 159;
}

/// Byte offsets for the `geometric_relationship_angular_relation` record.
///
/// Spec §Assembly operands. Record length 171 B.
pub(crate) mod geometric_relationship_angular_relation {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 171;
    /// Offset of `owner` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const OWNER: usize = 21;
    /// Offset of `first_point` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_POINT: usize = 48;
    /// Offset of `first_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR: usize = 63;
    /// Offset of `component` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const COMPONENT: usize = 74;
    /// Offset of `first_group` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_GROUP: usize = 89;
    /// Offset of `second_group` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_GROUP: usize = 104;
    /// Offset of `second_point` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_POINT: usize = 119;
    /// Offset of `second_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR: usize = 134;
    /// Offset of `timestamp_table` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const TIMESTAMP_TABLE: usize = 148;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SCOPE_BACKLINK: usize = 160;
}

/// Byte offsets for the `geometric_relationship_group` record.
///
/// Spec §Assembly operands. Record length 144 B.
pub(crate) mod geometric_relationship_group {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 144;
    /// Offset of `member_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const MEMBER_COUNT: usize = 21;
    /// Offset of `selection` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION: usize = 25;
    /// Offset of `first_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR: usize = 36;
    /// Offset of `second_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR: usize = 47;
}

/// Byte offsets for the `geometric_relationship_point` record.
///
/// Spec §Assembly operands. Record length 217 B.
pub(crate) mod geometric_relationship_point {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 217;
    /// Offset of `position` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const POSITION: usize = 42;
    /// Offset of `reference_type` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_TYPE: usize = 66;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const DIRECTION: usize = 70;
    /// Offset of `selection_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const SELECTION_COUNT: usize = 94;
    /// Offset of `selection` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION: usize = 98;
    /// Offset of `first_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR: usize = 109;
    /// Offset of `second_locator` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR: usize = 120;
}

/// Byte offsets for the `geometric_relationship_operand_locator` record.
///
/// Spec §Assembly operands. Record length 97 B.
pub(crate) mod geometric_relationship_operand_locator {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 97;
    /// Offset of `operation_table` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const OPERATION_TABLE: usize = 56;
    /// Offset of `identity_flag` (`u8`). Spec §Assembly operands.
    pub(crate) const IDENTITY_FLAG: usize = 67;
}

/// Byte offsets for the `geometric_relationship_selection_prefix` record.
///
/// Spec §Assembly operands. Record length 190 B.
///
/// ```text
/// Offsets are relative to the selection indexed header. The recipe fields follow the prefix.
/// ```
pub(crate) mod geometric_relationship_selection_prefix {
    /// Offset of `asset_length` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ASSET_LENGTH: usize = 38;
    /// Offset of `asset_uuid` (`bytes[72]`). Spec §Assembly operands.
    pub(crate) const ASSET_UUID: usize = 42;
    /// Offset of `context_length` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const CONTEXT_LENGTH: usize = 114;
    /// Offset of `context_uuid` (`bytes[72]`). Spec §Assembly operands.
    pub(crate) const CONTEXT_UUID: usize = 118;
}

/// Byte offsets for the `external_derive_prefix` record.
///
/// Spec §1.5. Record length 24 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of an ExternalDerived record. The counted result elements start at the end of the prefix.
/// ```
pub(crate) mod external_derive_prefix {
    /// Record length in bytes. Spec §1.5.
    pub(crate) const LEN: usize = 24;
    /// Offset of `result_marker` (`u8`). Spec §1.5.
    pub(crate) const RESULT_MARKER: usize = 19;
    /// Stated value of `result_marker` (`u8`). Spec §1.5.
    pub(crate) const RESULT_MARKER_VALUE: u8 = 1;
    /// Offset of `result_count` (`u32`, little-endian). Spec §1.5.
    pub(crate) const RESULT_COUNT: usize = 20;
}

/// Byte offsets for the `external_derive_result` record.
///
/// Spec §1.5. Record length 15 B.
///
/// ```text
/// Offsets are relative to the start of one result element.
/// ```
pub(crate) mod external_derive_result {
    /// Record length in bytes. Spec §1.5.
    pub(crate) const LEN: usize = 15;
    /// Offset of `marker` (`u8`). Spec §1.5.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `target` (`u64`, little-endian). Spec §1.5.
    pub(crate) const TARGET: usize = 1;
    /// Offset of `zero` (`bytes[2]`). Spec §1.5.
    pub(crate) const ZERO: usize = 9;
    /// Offset of `flag` (`u32`, little-endian). Spec §1.5.
    pub(crate) const FLAG: usize = 11;
}

/// Byte offsets for the `external_derive_element` record.
///
/// Spec §1.5. Record length 59 B.
///
/// ```text
/// Offsets are relative to the start of one cross-document typed reference element.
/// ```
pub(crate) mod external_derive_element {
    /// Record length in bytes. Spec §1.5.
    pub(crate) const LEN: usize = 59;
    /// Offset of `target` (`u64`, little-endian). Spec §1.5.
    pub(crate) const TARGET: usize = 1;
    /// Offset of `document_marker` (`u8`). Spec §1.5.
    pub(crate) const DOCUMENT_MARKER: usize = 9;
    /// Offset of `document_key` (`u64`, little-endian). Spec §1.5.
    pub(crate) const DOCUMENT_KEY: usize = 10;
    /// Offset of `separator` (`u8`). Spec §1.5.
    pub(crate) const SEPARATOR: usize = 18;
    /// Offset of `type_guid_length` (`u32`, little-endian). Spec §1.5.
    pub(crate) const TYPE_GUID_LENGTH: usize = 19;
}

/// Byte offsets for the `paste_typed_context_owner_tail` record.
///
/// Spec §3.1. Record length 172 B.
pub(crate) mod paste_typed_context_owner_tail {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 172;
    /// Offset of `paired_header` (`bytes[11]`). Spec §3.1.
    pub(crate) const PAIRED_HEADER: usize = 102;
}

/// Byte offsets for the `end_anchored_scope_tail_suffix` record.
///
/// Spec §Records of a sketch-and-extrude design. Record length 15 B.
///
/// ```text
/// Relative to frame end minus 15. Admission requires a nonzero ordinal, zero prefix word, empty label and zero associated count. Flags are Boolean; state at tail offset 16 is zero when s0 is zero. The reference is untyped local with a nonzero target.
/// ```
pub(crate) mod end_anchored_scope_tail_suffix {
    /// Record length in bytes. Spec §Records of a sketch-and-extrude design.
    pub(crate) const LEN: usize = 15;
    /// Offset of `rolled_back` (`bool8`). Spec §Records of a sketch-and-extrude design.
    pub(crate) const ROLLED_BACK: usize = 1;
    /// Offset of `timestamp_reference` (`bytes[11]`). Spec §Records of a sketch-and-extrude design.
    pub(crate) const TIMESTAMP_REFERENCE: usize = 2;
}

/// Byte offsets for the `class_323_two_sided_through_all_extrude_prefix` record.
///
/// Spec §3.1. Record length 140 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The complete frame is 474 bytes; its nine-reference table count is at offset 262.
/// ```
pub(crate) mod class_323_two_sided_through_all_extrude_prefix {
    /// Offset of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9: usize = 11;
    /// Stated value of `zero_run_9` (`bytes[9]`). Spec §3.1.
    pub(crate) const ZERO_RUN_9_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `prefix_constant` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT: usize = 20;
    /// Stated value of `prefix_constant` (`u32`). Spec §3.1.
    pub(crate) const PREFIX_CONSTANT_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3: usize = 24;
    /// Stated value of `zero_run_3` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_RUN_3_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 27;
    /// Stated value of `operation` (`u32`). Spec §3.1.
    pub(crate) const OPERATION_VALUE: u32 = 0x0000_0002;
    /// Offset of `direction` (`u32`, little-endian). Spec §3.1.
    pub(crate) const DIRECTION: usize = 31;
    /// Stated value of `direction` (`u32`). Spec §3.1.
    pub(crate) const DIRECTION_VALUE: u32 = 0x0000_0002;
    /// Offset of `face_extend` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FACE_EXTEND: usize = 35;
    /// Stated value of `face_extend` (`u32`). Spec §3.1.
    pub(crate) const FACE_EXTEND_VALUE: u32 = 0x0000_0000;
    /// Offset of `direction_reversed` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_REVERSED: usize = 39;
    /// Stated value of `direction_reversed` (`u8`). Spec §3.1.
    pub(crate) const DIRECTION_REVERSED_VALUE: u8 = 0;
    /// Offset of `geometry_kind` (`u8`). Spec §3.1.
    pub(crate) const GEOMETRY_KIND: usize = 40;
    /// Stated value of `geometry_kind` (`u8`). Spec §3.1.
    pub(crate) const GEOMETRY_KIND_VALUE: u8 = 1;
    /// Offset of `start_support` (`u8`). Spec §3.1.
    pub(crate) const START_SUPPORT: usize = 41;
    /// Stated value of `start_support` (`u8`). Spec §3.1.
    pub(crate) const START_SUPPORT_VALUE: u8 = 0;
    /// Offset of `normal_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const NORMAL_PADDING: usize = 42;
    /// Stated value of `normal_padding` (`bytes[3]`). Spec §3.1.
    pub(crate) const NORMAL_PADDING_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `profile_normal` (`f64[3]`, little-endian). Spec §3.1.
    pub(crate) const PROFILE_NORMAL: usize = 45;
    /// Offset of `absent_slots` (`bytes[3]`). Spec §3.1.
    pub(crate) const ABSENT_SLOTS: usize = 69;
    /// Stated value of `absent_slots` (`bytes[3]`). Spec §3.1.
    pub(crate) const ABSENT_SLOTS_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `trailing_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const TRAILING_REFERENCE: usize = 72;
    /// Offset of `second_body_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_BODY_GROUP_REFERENCE: usize = 83;
    /// Offset of `first_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_TAPER_REFERENCE: usize = 94;
    /// Offset of `absent_first_body_group` (`u8`). Spec §3.1.
    pub(crate) const ABSENT_FIRST_BODY_GROUP: usize = 105;
    /// Offset of `first_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT: usize = 106;
    /// Stated value of `first_side_extent` (`u32`). Spec §3.1.
    pub(crate) const FIRST_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `extent_separator` (`bytes[9]`). Spec §3.1.
    pub(crate) const EXTENT_SEPARATOR: usize = 110;
    /// Stated value of `extent_separator` (`bytes[9]`). Spec §3.1.
    pub(crate) const EXTENT_SEPARATOR_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_side_extent` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT: usize = 119;
    /// Stated value of `second_side_extent` (`u32`). Spec §3.1.
    pub(crate) const SECOND_SIDE_EXTENT_VALUE: u32 = 0x0000_0004;
    /// Offset of `second_taper_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_PADDING: usize = 123;
    /// Stated value of `second_taper_padding` (`bytes[6]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_PADDING_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `second_taper_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SECOND_TAPER_REFERENCE: usize = 129;
}

/// Byte offsets for the `class_323_two_sided_through_all_extrude_frame` record.
///
/// Spec §3.1. Record length 474 B.
pub(crate) mod class_323_two_sided_through_all_extrude_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 474;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 262;
    /// Stated value of `reference_count` (`u32`). Spec §3.1.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0009;
}

/// Byte offsets for the `circular_pattern_linked_axis_record` record.
///
/// Spec §Assembly operands. Record length 241 B.
///
/// ```text
/// The paired header starts at offset 241.
/// ```
pub(crate) mod circular_pattern_linked_axis_record {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 241;
    /// Offset of `negative_ones` (`f64[3]`, little-endian). Spec §Assembly operands.
    pub(crate) const NEGATIVE_ONES: usize = 94;
    /// Offset of `selection_link_one` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_LINK_ONE: usize = 133;
    /// Offset of `selection_link_two` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SELECTION_LINK_TWO: usize = 144;
    /// Offset of `auxiliary_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const AUXILIARY_COUNT: usize = 155;
}

/// Byte offsets for the `assembly_ownerless_as_built_scope` record.
///
/// Spec §Assembly operands. Record length 334 B.
pub(crate) mod assembly_ownerless_as_built_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 334;
    /// Offset of `first_leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LEADING_REFERENCE: usize = 21;
    /// Offset of `second_leading_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LEADING_REFERENCE: usize = 32;
    /// Offset of `additional_owner_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const ADDITIONAL_OWNER_COUNT: usize = 43;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 51;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 62;
    /// Offset of `joint_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const JOINT_REFERENCE: usize = 73;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 163;
}

/// Byte offsets for the `joint_origin_direct_carrier_v16` record.
///
/// Spec §3.1. Record length 388 B.
///
/// ```text
/// The one-input form. Each further input reference adds 11 bytes after the first one, and the scope backlink is the final 11 bytes.
/// ```
pub(crate) mod joint_origin_direct_carrier_v16 {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 388;
    /// Offset of `prefix_marker` (`u8`). Spec §3.1.
    pub(crate) const PREFIX_MARKER: usize = 48;
    /// Offset of `construction_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const CONSTRUCTION_REFERENCE: usize = 49;
    /// Stated value of `reference_suffix` (`bytes[7]`). Spec §3.1.
    pub(crate) const REFERENCE_SUFFIX_VALUE: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `matrix` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const MATRIX: usize = 69;
    /// Offset of `input_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INPUT_COUNT: usize = 285;
    /// Offset of `scope_backlink` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_BACKLINK: usize = 377;
}

/// Byte offsets for the `joint_origin_identity_carrier_v16` record.
///
/// Spec §3.1. Record length 260 B.
///
/// ```text
/// The one-input form. Each further input reference adds 11 bytes after the first one, and the scope backlink is the final 11 bytes.
/// ```
pub(crate) mod joint_origin_identity_carrier_v16 {
    /// Offset of `identity_marker` (`u8`). Spec §3.1.
    pub(crate) const IDENTITY_MARKER: usize = 68;
    /// Offset of `input_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INPUT_COUNT: usize = 157;
}

/// Byte offsets for the `coordinate_system_direct_carrier_v16` record.
///
/// Spec §3.1. Record length 410 B.
///
/// ```text
/// The one-input form. Each further input reference adds 11 bytes after the first one, and the scope backlink is the final 11 bytes.
/// ```
pub(crate) mod coordinate_system_direct_carrier_v16 {
    /// Stated value of `reference_suffix` (`bytes[9]`). Spec §3.1.
    pub(crate) const REFERENCE_SUFFIX_VALUE: [u8; 9] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `input_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const INPUT_COUNT: usize = 307;
}

/// Byte offsets for the `assembly_version_four_guid_scope` record.
///
/// Spec §Assembly operands. Record length 810 B.
pub(crate) mod assembly_version_four_guid_scope {
    /// Record length in bytes. Spec §Assembly operands.
    pub(crate) const LEN: usize = 810;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 650;
    /// Offset of `first_connector_guid` (`bytes[76]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const FIRST_CONNECTOR_GUID: usize = 182;
    /// Offset of `second_connector_guid` (`bytes[76]`). Spec §Assembly operands.
    #[cfg(test)]
    pub(crate) const SECOND_CONNECTOR_GUID: usize = 404;
}

/// Byte offsets for the `coil_matrix_boolean_section` record.
///
/// Spec §3.1. Record length 239 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header.
/// ```
pub(crate) mod coil_matrix_boolean_section {
    /// Offset of `section_placement` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_PLACEMENT: usize = 220;
    /// Offset of `section_shape` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_SHAPE: usize = 235;
}

/// Byte offsets for the `coil_matrix_578_section` record.
///
/// Spec §3.1. Record length 235 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header.
/// ```
pub(crate) mod coil_matrix_578_section {
    /// Offset of `section_placement` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_PLACEMENT: usize = 216;
    /// Offset of `section_shape` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SECTION_SHAPE: usize = 231;
}

/// Byte offsets for the `assembly_version_four_short_connector_prefix` record.
///
/// Spec §Assembly operands. Record length 17 B.
///
/// ```text
/// Offsets are relative to a version-four connector with the five-zero prefix.
/// ```
pub(crate) mod assembly_version_four_short_connector_prefix {
    /// Stated value of `zeros` (`bytes[5]`). Spec §Assembly operands.
    pub(crate) const ZEROS_VALUE: [u8; 5] = [0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `pathless_attributed_external_placement_prefix` record.
///
/// Spec §1.4. Record length 20 B.
pub(crate) mod pathless_attributed_external_placement_prefix {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 20;
    /// Offset of `empty_name` (`u32`, little-endian). Spec §1.4.
    pub(crate) const EMPTY_NAME: usize = 15;
    /// Offset of `path_flag` (`u8`). Spec §1.4.
    #[cfg(test)]
    pub(crate) const PATH_FLAG: usize = 19;
}
