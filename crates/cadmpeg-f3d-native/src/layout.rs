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
    /// Offset of `associated_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ASSOCIATED_COUNT: usize = 12;
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 19;
    /// Offset of `middle_reference` (`u8`). Spec §3.1.
    pub(crate) const MIDDLE_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 31;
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
    /// Offset of `record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 1;
}

/// Byte offsets for the `construction_operand_extended_path_prefix` record.
///
/// Spec §3.1. Record length 65 B.
///
/// ```text
/// Offsets are relative to the path record's indexed header. The placement follows the prefix.
/// ```
pub(crate) mod construction_operand_extended_path_prefix {
    /// Offset of `entity_reference` (`u64`, little-endian). Spec §3.1.
    pub(crate) const ENTITY_REFERENCE: usize = 57;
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
}

/// Byte offsets for the `fillet_set_compact_constant` record.
///
/// Spec §3.1. Record length 93 B.
pub(crate) mod fillet_set_compact_constant {
    /// Offset of `form_marker` (`u8`). Spec §3.1.
    pub(crate) const FORM_MARKER: usize = 22;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 24;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 27;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 59;
}

/// Byte offsets for the `fillet_set_short_constant` record.
///
/// Spec §3.1. Record length 80 B.
pub(crate) mod fillet_set_short_constant {
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 23;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 26;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 57;
}

/// Byte offsets for the `fillet_set_constant_version_3` record.
///
/// Spec §3.1. Record length 68 B.
///
/// ```text
/// Assumed for set type version 3: row 3 of the table in DR-390.
/// ```
pub(crate) mod fillet_set_constant_version_3 {
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 23;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 25;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 53;
}

/// Byte offsets for the `fillet_set_constant_version_6` record.
///
/// Spec §3.1. Record length 91 B.
///
/// ```text
/// Assumed for set type version 6: row 6 of the table in DR-390.
/// ```
pub(crate) mod fillet_set_constant_version_6 {
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 23;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 26;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 57;
}

/// Byte offsets for the `fillet_set_constant_version_7` record.
///
/// Spec §3.1. Record length 92 B.
///
/// ```text
/// Assumed for set type version 7: row 7 of the table in DR-390.
/// ```
pub(crate) mod fillet_set_constant_version_7 {
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 23;
    /// Offset of `edge_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const EDGE_GROUP_REFERENCE: usize = 26;
    /// Offset of `radius_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const RADIUS_OWNER_REFERENCE: usize = 58;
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
    /// Offset of `guid_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const GUID_RECORD_REFERENCE: usize = 21;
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
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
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
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 21;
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
}

/// Byte offsets for the `paramesh_body_wrapper` record.
///
/// Spec §3.1. Record length 40 B.
pub(crate) mod paramesh_body_wrapper {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `body_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const BODY_REFERENCE: usize = 21;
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
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 21;
}

/// Byte offsets for the `paramesh_flagged_feature_scope_prefix` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod paramesh_flagged_feature_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
    /// Offset of `body_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const BODY_COUNT: usize = 25;
}

/// Byte offsets for the `paramesh_feature_scope_base` record.
///
/// Spec §3.1. Record length 30 B.
pub(crate) mod paramesh_feature_scope_base {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `scope_owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCOPE_OWNER_REFERENCE: usize = 19;
}

/// Byte offsets for the `paramesh_scene_state` record.
///
/// Spec §3.1. Record length 95 B.
pub(crate) mod paramesh_scene_state {
    /// Offset of `footer_mask` (`bytes[49]`). Spec §3.1.
    pub(crate) const FOOTER_MASK: usize = 46;
}

/// Byte offsets for the `paramesh_scene_node` record.
///
/// Spec §3.1. Record length 133 B.
pub(crate) mod paramesh_scene_node {
    /// Offset of `scene_state_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SCENE_STATE_REFERENCE: usize = 33;
    /// Offset of `auxiliary_record_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const AUXILIARY_RECORD_REFERENCE: usize = 48;
    /// Offset of `footer_mask` (`bytes[49]`). Spec §3.1.
    pub(crate) const FOOTER_MASK: usize = 84;
}

/// Byte offsets for the `paramesh_scene_node_placed` record.
///
/// Spec §3.1. Record length 261 B.
pub(crate) mod paramesh_scene_node_placed {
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
}

/// Byte offsets for the `compact_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 34 B.
///
/// ```text
/// Offsets are relative to the primary indexed header. The Loft scope body starts at offset 30.
/// ```
pub(crate) mod compact_loft_operation_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 25;
}

/// Byte offsets for the `standard_loft_operation_prefix` record.
///
/// Spec §3.1. Record length 34 B.
pub(crate) mod standard_loft_operation_prefix {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 29;
}

/// Byte offsets for the `six_lane_sweep_controls` record.
///
/// Spec §3.1. Record length 136 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of the Sweep scope.
/// ```
pub(crate) mod six_lane_sweep_controls {
    /// Offset of `solid_flag` (`u8`). Spec §3.1.
    pub(crate) const SOLID_FLAG: usize = 11;
    /// Offset of `orientation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION: usize = 128;
}

/// Byte offsets for the `short_six_lane_sweep_controls` record.
///
/// Spec §3.1. Record length 132 B.
///
/// ```text
/// Offsets are relative to the result-operation u32 of the Sweep scope.
/// ```
pub(crate) mod short_six_lane_sweep_controls {
    /// Offset of `solid_flag` (`u8`). Spec §3.1.
    pub(crate) const SOLID_FLAG: usize = 7;
    /// Offset of `orientation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ORIENTATION: usize = 124;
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
}

/// Byte offsets for the `fixed_pipe_operation_prefix` record.
///
/// Spec §3.1. Record length 28 B.
pub(crate) mod fixed_pipe_operation_prefix {
    /// Offset of `is_hollow` (`u8`). Spec §3.1.
    pub(crate) const IS_HOLLOW: usize = 21;
}

/// Byte offsets for the `pipe_section_frame` record.
///
/// Spec §3.1. Record length 71 B.
///
/// ```text
/// Offsets are relative to the byte after the two opaque bytes of the compact or legacy Pipe prefix of a Pipe without a point-selection pair.
/// ```
pub(crate) mod pipe_section_frame {
    /// Offset of `shape` (`u32`, little-endian). Spec §3.1.
    pub(crate) const SHAPE: usize = 67;
}

/// Byte offsets for the `legacy_pipe_operation_prefix` record.
///
/// Spec §3.1. Record length 32 B.
pub(crate) mod legacy_pipe_operation_prefix {
    /// Offset of `is_hollow` (`u8`). Spec §3.1.
    pub(crate) const IS_HOLLOW: usize = 25;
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

/// Byte offsets for the `coil_long_scope_fixed_prologue` record.
///
/// Spec §3.1. Record length 52 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The two marked references repeat ordered-reference ordinals four and eight; their target records are dynamic indexed records.
/// ```
pub(crate) mod coil_long_scope_fixed_prologue {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 22;
}

/// Byte offsets for the `coil_ten_reference_compact_prologue` record.
///
/// Spec §3.1. Record length 58 B.
///
/// ```text
/// Offsets are relative to the primary indexed scope header. The section lanes at offsets 92 and 107 are those of coil_compact_scope_discriminators.
/// ```
pub(crate) mod coil_ten_reference_compact_prologue {
    /// Offset of `operation` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OPERATION: usize = 26;
}

/// Byte offsets for the `coil_short_ten_reference_compact_scope` record.
///
/// Spec §3.1. Record length 454 B.
pub(crate) mod coil_short_ten_reference_compact_scope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 454;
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
    /// Offset of `owner_record_index` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD_INDEX: usize = 33;
    /// Offset of `curve_persistent_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CURVE_PERSISTENT_ID: usize = 41;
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

/// Byte offsets for the `offset_23_extrude_prologue` record.
///
/// Spec §3.1. Record length 27 B.
pub(crate) mod offset_23_extrude_prologue {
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

/// Byte offsets for the `marked_thread_hole_companion_flags` record.
///
/// Spec §3.1. Record length 3 B.
///
/// ```text
/// Offsets are relative to the flags field of the 88-byte Thread companion tail, at tail offset 62.
/// ```
pub(crate) mod marked_thread_hole_companion_flags {
    /// Offset of `suppression_flag` (`u8`). Spec §3.1.
    pub(crate) const SUPPRESSION_FLAG: usize = 1;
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
    /// Offset of `previous_history_state` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE: usize = 31;
    /// Offset of `flags` (`bytes[3]`). Spec §3.1.
    pub(crate) const FLAGS: usize = 62;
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
}

/// Byte offsets for the `move_face_marker_zero_prologue` record.
///
/// Spec §3.1. Record length 131 B.
pub(crate) mod move_face_marker_zero_prologue {
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 127;
}

/// Byte offsets for the `move_face_marker_one_prologue` record.
///
/// Spec §3.1. Record length 135 B.
pub(crate) mod move_face_marker_one_prologue {
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 131;
}

/// Byte offsets for the `move_transform_frame_253` record.
///
/// Spec §3.1. Record length 253 B.
pub(crate) mod move_transform_frame_253 {
    /// Offset of `form` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 43;
}

/// Byte offsets for the `move_transform_frame_293` record.
///
/// Spec §3.1. Record length 293 B.
pub(crate) mod move_transform_frame_293 {
    /// Offset of `first_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const FIRST_REFERENCE: usize = 31;
    /// Offset of `form` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 83;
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
}

/// Byte offsets for the `component_insert_scope_283_262_385` record.
///
/// Spec §3.1. Record length 385 B.
///
/// ```text
/// Offsets are relative to the primary class-283 indexed header. The paired class-262 indexed header begins at offset 385. The final fixed tail contains generation state bytes between the typed lanes and the paired header.
/// ```
pub(crate) mod component_insert_scope_283_262_385 {
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 46;
    /// Offset of `zero_after_null_guid` (`bytes[3]`). Spec §3.1.
    pub(crate) const ZERO_AFTER_NULL_GUID: usize = 250;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 253;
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
    /// Offset of `component_reference_repeat` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 197;
}

/// Byte offsets for the `local_component_occurrence_sourced_prefix` record.
///
/// Spec §3.1. Record length 219 B.
///
/// ```text
/// The decoder assumes this form (DR-83). Offsets are relative to the carrier's indexed header. The identity tail or the matrix tail follows at offset 219.
/// ```
pub(crate) mod local_component_occurrence_sourced_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 219;
    /// Offset of `source_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SOURCE_REFERENCE: usize = 196;
    /// Offset of `component_reference_repeat` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 207;
}

/// Byte offsets for the `local_component_occurrence_empty_attributes_sourced_prefix` record.
///
/// Spec §3.1. Record length 223 B.
///
/// ```text
/// The decoder assumes this form (DR-83). Offsets are relative to the carrier's indexed header. The identity tail or the matrix tail follows at offset 223.
/// ```
pub(crate) mod local_component_occurrence_empty_attributes_sourced_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 223;
    /// Offset of `source_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SOURCE_REFERENCE: usize = 200;
    /// Offset of `component_reference_repeat` (`bytes[9]`). Spec §3.1.
    pub(crate) const COMPONENT_REFERENCE_REPEAT: usize = 211;
}

/// Byte offsets for the `local_component_occurrence_identity_tail` record.
///
/// Spec §3.1. Record length 20 B.
///
/// ```text
/// Offsets are relative to the end of the 209-byte prefix; the identity frame is 229 bytes.
/// ```
pub(crate) mod local_component_occurrence_identity_tail {
    /// Offset of `owner_entity` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_ENTITY: usize = 10;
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
}

/// Byte offsets for the `reciprocal_hole_tail` record.
///
/// Spec §3.1. Record length 27 B.
///
/// ```text
/// Offsets are relative to the end of the LP-UTF16 Hole kind. The record covers the prefix through the self reference; the later fields move with the member count and the optional further reference.
/// ```
pub(crate) mod reciprocal_hole_tail {
    /// Offset of `self_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const SELF_REFERENCE: usize = 16;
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

/// Byte offsets for the `local_component_occurrence_unmarked_prefix` record.
///
/// Spec §3.1. Record length 121 B.
///
/// ```text
/// Offsets are relative to the indexed header. The path terminator replaces the attribute run, and the one-byte ordinal prefix follows it.
/// ```
pub(crate) mod local_component_occurrence_unmarked_prefix {
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 45;
}

/// Byte offsets for the `paramesh_flagged_mesh_collection_prefix` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod paramesh_flagged_mesh_collection_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 42;
    /// Offset of `flagged_word` (`u32`, little-endian). Spec §3.1.
    pub(crate) const FLAGGED_WORD: usize = 25;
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
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 70;
}

/// Byte offsets for the `typed_reference_extrude_selection_group_prefix` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Offsets are relative to the selection-group primary indexed header; 51-byte typed member references follow the count.
/// ```
pub(crate) mod typed_reference_extrude_selection_group_prefix {
    /// Offset of `member_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MEMBER_COUNT: usize = 72;
}

/// Byte offsets for the `compact_reference_profile_identity_record` record.
///
/// Spec §3.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the identity record indexed header; the counted region groups begin at offset 32.
/// ```
pub(crate) mod compact_reference_profile_identity_record {
    /// Offset of `region_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REGION_GROUP_COUNT: usize = 32;
}

/// Byte offsets for the `typed_reference_profile_identity_record` record.
///
/// Spec §3.1. Record length 76 B.
///
/// ```text
/// Offsets are relative to the identity record indexed header; the counted region groups begin at offset 72.
/// ```
pub(crate) mod typed_reference_profile_identity_record {
    /// Offset of `region_group_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REGION_GROUP_COUNT: usize = 72;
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

/// Byte offsets for the `assembly_rigid_as_built_scope` record.
///
/// Spec §Assembly operands. Record length 257 B.
pub(crate) mod assembly_rigid_as_built_scope {
    /// Offset of `pathless_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATHLESS_LOCATOR_REFERENCE: usize = 22;
    /// Offset of `locator_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const LOCATOR_COUNT: usize = 37;
    /// Offset of `first_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const FIRST_LOCATOR_REFERENCE: usize = 41;
    /// Offset of `second_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_LOCATOR_REFERENCE: usize = 52;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const REFERENCE_COUNT: usize = 153;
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

/// Byte offsets for the `cut_paste_prefix` record.
///
/// Spec §3.1. Record length 72 B.
pub(crate) mod cut_paste_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 72;
}

/// Byte offsets for the `copy_paste_prefix` record.
///
/// Spec §3.1. Record length 190 B.
pub(crate) mod copy_paste_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 190;
    /// Offset of `source_transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_TRANSFORM: usize = 34;
}

/// Byte offsets for the `copy_paste_identity_source_prefix` record.
///
/// Spec §3.1. Record length 62 B.
pub(crate) mod copy_paste_identity_source_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 62;
}

/// Byte offsets for the `component_insert_identity_scope_272_prefix` record.
///
/// Spec §3.1. Record length 126 B.
pub(crate) mod component_insert_identity_scope_272_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 126;
    /// Offset of `relation_reference` (`bytes[5]`). Spec §3.1.
    pub(crate) const RELATION_REFERENCE: usize = 37;
    /// Offset of `identity_markers` (`bytes[2]`). Spec §3.1.
    pub(crate) const IDENTITY_MARKERS: usize = 48;
}

/// Byte offsets for the `component_insert_matrix_scope_400_prefix` record.
///
/// Spec §3.1. Record length 254 B.
pub(crate) mod component_insert_matrix_scope_400_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 254;
}

/// Byte offsets for the `component_insert_matrix_scope_404_prefix` record.
///
/// Spec §3.1. Record length 258 B.
pub(crate) mod component_insert_matrix_scope_404_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 258;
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
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 86;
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
    /// Offset of `carrier_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const CARRIER_GUID: usize = 84;
    /// Offset of `occurrence_guid` (`bytes[76]`). Spec §3.1.
    pub(crate) const OCCURRENCE_GUID: usize = 160;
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
}

/// Byte offsets for the `local_component_occurrence_typed_identity_tail` record.
///
/// Spec §3.1. Record length 60 B.
///
/// ```text
/// Relative to the end of the typed identity prefix. This record describes the frame with an empty instance name and an empty role. Each UTF-16 code unit of the name or the role moves the owner reference on by two bytes.
/// ```
pub(crate) mod local_component_occurrence_typed_identity_tail {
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
    /// Offset of `owner_reference` (`bytes[51]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 137;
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
    /// Offset of `additional_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const ADDITIONAL_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 41;
    /// Offset of `second_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const SECOND_REFERENCE: usize = 61;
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
    /// Offset of `null_reference` (`u8`). Spec §Assembly operands.
    pub(crate) const NULL_REFERENCE: usize = 30;
    /// Offset of `previous_history_state_id` (`u32`, little-endian). Spec §Assembly operands.
    pub(crate) const PREVIOUS_HISTORY_STATE_ID: usize = 31;
}

/// Byte offsets for the `assembly_alternate_rigid_group_prefix` record.
///
/// Spec §Assembly operands. Record length 67 B.
///
/// ```text
/// The alternate ordinary prologue through its first two member references. Offsets are relative to the primary indexed header.
/// ```
pub(crate) mod assembly_alternate_rigid_group_prefix {
    /// Offset of `pathless_locator_reference` (`bytes[11]`). Spec §Assembly operands.
    pub(crate) const PATHLESS_LOCATOR_REFERENCE: usize = 26;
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
    /// Offset of `profile_group_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const PROFILE_GROUP_REFERENCE: usize = 37;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const REFERENCE_COUNT: usize = 154;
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
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
}

/// Byte offsets for the `sketch_short_explicit_member_head` record.
///
/// Spec §3.1. Record length 161 B.
///
/// ```text
/// Offsets are relative to the indexed head-placement header.
/// ```
pub(crate) mod sketch_short_explicit_member_head {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 161;
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 21;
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
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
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
    /// Offset of `transform` (`f64[16]`, little-endian). Spec §3.1.
    pub(crate) const TRANSFORM: usize = 22;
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
}

/// Byte offsets for the `derived_base_owner_reference` record.
///
/// Spec §3.1. Record length 70 B.
///
/// ```text
/// Offsets are relative to the primary indexed header of a derived base scope whose references use the eleven-byte form and that has two body references; each further body moves the fields by 30 bytes. The 711-, 707-, and 491-byte typed-reference forms store other fields here. The same eleven bytes repeat twelve bytes before the frame end, followed by u8 0.
/// ```
pub(crate) mod derived_base_owner_reference {
    /// Offset of `record_index` (`u64`, little-endian). Spec §3.1.
    pub(crate) const RECORD_INDEX: usize = 60;
}

/// Byte offsets for the `derived_base_mirror_scope` record.
///
/// Spec §3.1. Record length 664 B.
pub(crate) mod derived_base_mirror_scope {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 664;
    /// Offset of `first_body_reference` (`bytes[15]`). Spec §3.1.
    pub(crate) const FIRST_BODY_REFERENCE: usize = 24;
    /// Offset of `result_body_reference` (`bytes[15]`). Spec §3.1.
    pub(crate) const RESULT_BODY_REFERENCE: usize = 39;
    /// Offset of `paired_header` (`bytes[30]`). Spec §3.1.
    pub(crate) const PAIRED_HEADER: usize = 634;
}

/// Byte offsets for the `derived_base_mirror_companion` record.
///
/// Spec §3.1. Record length 115 B.
pub(crate) mod derived_base_mirror_companion {
    /// Offset of `owner_reference` (`bytes[11]`). Spec §3.1.
    pub(crate) const OWNER_REFERENCE: usize = 31;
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

/// Byte offsets for the `thread_compact_owned_scope_prefix` record.
///
/// Spec §3.1. Record length 42 B.
pub(crate) mod thread_compact_owned_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 42;
}

/// Byte offsets for the `rigid_transform_leading_prefix` record.
///
/// Spec §3.1. Record length 29 B.
pub(crate) mod rigid_transform_leading_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 29;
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
    /// Offset of `zero_word` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const ZERO_WORD: usize = 21;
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
    /// Offset of `identity_length` (`u32`, little-endian). Spec §Captured component positions.
    pub(crate) const IDENTITY_LENGTH: usize = 4;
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
    /// Offset of `row` (`bytes[141]`). Spec §Captured component positions.
    pub(crate) const ROW: usize = 99;
}

/// Byte offsets for the `sheet_metal_fold_scope_prefix` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_fold_scope_prefix {
    /// Offset of `extension` (`u8`). Spec §3.1.
    pub(crate) const EXTENSION: usize = 20;
}

/// Byte offsets for the `sheet_metal_unfold_refold_group` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_unfold_refold_group {
    /// Offset of `first_member` (`u8`). Spec §3.1.
    pub(crate) const FIRST_MEMBER: usize = 76;
}

/// Byte offsets for the `edge_flange_two_offset_wrapper` record.
///
/// Spec §3.1. Record length 112 B.
///
/// ```text
/// Offsets are relative to the indexed header with compact local references. Null and inline-type reference widths shift following fields.
/// ```
pub(crate) mod edge_flange_two_offset_wrapper {
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0005;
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
}

/// Byte offsets for the `edge_flange_symmetric_wrapper` record.
///
/// Spec §3.1. Record length 82 B.
///
/// ```text
/// Offsets are relative to the indexed header with compact local references. An inline-type reference width shifts the following fields.
/// ```
pub(crate) mod edge_flange_symmetric_wrapper {
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0002;
}

/// Byte offsets for the `edge_flange_two_side_wrapper` record.
///
/// Spec §3.1. Record length 92 B.
///
/// ```text
/// Offsets are relative to the indexed header with compact local references. An inline-type reference width shifts the following fields.
/// ```
pub(crate) mod edge_flange_two_side_wrapper {
    /// Stated value of `member_count` (`u32`). Spec §3.1.
    pub(crate) const MEMBER_COUNT_VALUE: u32 = 0x0000_0003;
}

/// Byte offsets for the `sheet_metal_contour_short_prefix` record.
///
/// Spec §3.1.
pub(crate) mod sheet_metal_contour_short_prefix {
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
}

/// Byte offsets for the `split_face_scope_prefix` record.
///
/// Spec §3.1. Record length 19 B.
pub(crate) mod split_face_scope_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 19;
}

/// Byte offsets for the `split_face_method_flags` record.
///
/// Spec §3.1. Record length 6 B.
pub(crate) mod split_face_method_flags {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 6;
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
    /// Offset of `parameter_body_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const PARAMETER_BODY_RECORD: usize = 25;
    /// Offset of `result_body_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const RESULT_BODY_RECORD: usize = 40;
    /// Offset of `owner_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const OWNER_RECORD: usize = 60;
    /// Offset of `source_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const SOURCE_RECORD: usize = 75;
    /// Offset of `repeat_record` (`u64`, little-endian). Spec §3.1.
    pub(crate) const REPEAT_RECORD: usize = 86;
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
