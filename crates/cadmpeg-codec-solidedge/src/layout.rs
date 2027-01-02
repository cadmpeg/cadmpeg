// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/solidedge.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `property_set_header` record.
///
/// Spec §2.1. Record length 16 B.
pub(crate) mod property_set_header {
    /// Record length in bytes. Spec §2.1.
    pub(crate) const LEN: usize = 16;
    /// Stated value of `tag` (`u16`). Spec §2.1.
    pub(crate) const TAG_VALUE: u16 = 0x5151;
    /// Offset of `index` (`u32`, little-endian). Spec §2.1.
    pub(crate) const INDEX: usize = 8;
    /// Offset of `count` (`u32`, little-endian). Spec §2.1.
    pub(crate) const COUNT: usize = 12;
}

/// Byte offsets for the `material_set_header` record.
///
/// Spec §2.3. Record length 48 B.
pub(crate) mod material_set_header {
    /// Stated value of `format_identifier` (`bytes[16]`). Spec §2.3.
    pub(crate) const FORMAT_IDENTIFIER_VALUE: [u8; 16] = [
        0xca, 0x4f, 0x02, 0xcc, 0xb5, 0x6e, 0xce, 0x11, 0x8a, 0xa2, 0x08, 0x00, 0x36, 0x01, 0xe9,
        0x88,
    ];
}

/// Byte offsets for the `space_map_header` record.
///
/// Spec §3.1. Record length 12 B.
pub(crate) mod space_map_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Stated value of `magic` (`bytes[4]`). Spec §3.1.
    pub(crate) const MAGIC_VALUE: [u8; 4] = *b"sseg";
    /// Offset of `item_count` (`u16`, little-endian). Spec §3.1.
    pub(crate) const ITEM_COUNT: usize = 4;
    /// Offset of `free_count` (`u16`, little-endian). Spec §3.1.
    pub(crate) const FREE_COUNT: usize = 10;
}

/// Byte offsets for the `space_map_item` record.
///
/// Spec §3.1. Record length 18 B.
pub(crate) mod space_map_item {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 18;
    /// Offset of `length` (`u16`, little-endian). Spec §3.1.
    pub(crate) const LENGTH: usize = 0;
    /// Offset of `object_offset` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OBJECT_OFFSET: usize = 2;
    /// Offset of `object_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OBJECT_ID: usize = 6;
    /// Offset of `form_word` (`u16`, little-endian). Spec §3.1.
    pub(crate) const FORM_WORD: usize = 10;
    /// Offset of `flags` (`u16`, little-endian). Spec §3.1.
    pub(crate) const FLAGS: usize = 16;
}

/// Byte offsets for the `cluster_header` record.
///
/// Spec §3.1. Record length 8 B.
pub(crate) mod cluster_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `magic` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`u32`). Spec §3.1.
    pub(crate) const MAGIC_VALUE: u32 = 0x6c90_f544;
    /// Offset of `object_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OBJECT_COUNT: usize = 4;
}

/// Byte offsets for the `object_frame` record.
///
/// Spec §3.1. Record length 8 B.
pub(crate) mod object_frame {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `tag` (`u16`, little-endian). Spec §3.1.
    pub(crate) const TAG: usize = 0;
    /// Stated value of `tag` (`u16`). Spec §3.1.
    pub(crate) const TAG_VALUE: u16 = 0x5151;
    /// Offset of `form` (`u16`, little-endian). Spec §3.1.
    pub(crate) const FORM: usize = 2;
    /// Offset of `object_id` (`u32`, little-endian). Spec §3.1.
    pub(crate) const OBJECT_ID: usize = 4;
}

/// Byte offsets for the `cluster_table_header` record.
///
/// Spec §3.1. Record length 12 B.
pub(crate) mod cluster_table_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Stated value of `magic` (`bytes[4]`). Spec §3.1.
    pub(crate) const MAGIC_VALUE: [u8; 4] = *b"clst";
    /// Offset of `entry_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const ENTRY_COUNT: usize = 4;
    /// Offset of `marker` (`u32`, little-endian). Spec §3.1.
    pub(crate) const MARKER: usize = 8;
    /// Stated value of `marker` (`u32`). Spec §3.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0010;
}

/// Byte offsets for the `cluster_table_entry` record.
///
/// Spec §3.1. Record length 11 B.
pub(crate) mod cluster_table_entry {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 11;
    /// Offset of `name_len` (`u32`, little-endian). Spec §3.1.
    pub(crate) const NAME_LEN: usize = 0;
    /// Offset of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG: usize = 4;
    /// Stated value of `flag` (`u8`). Spec §3.1.
    pub(crate) const FLAG_VALUE: u8 = 1;
    /// Offset of `index` (`u16`, little-endian). Spec §3.1.
    pub(crate) const INDEX: usize = 5;
    /// Offset of `cluster_count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const CLUSTER_COUNT: usize = 7;
}

/// Byte offsets for the `type_table_section_header` record.
///
/// Spec §3.2. Record length 20 B.
pub(crate) mod type_table_section_header {
    /// Record length in bytes. Spec §3.2.
    pub(crate) const LEN: usize = 20;
    /// Stated value of `magic` (`bytes[4]`). Spec §3.2.
    pub(crate) const MAGIC_VALUE: [u8; 4] = *b"ePyT";
    /// Offset of `count` (`u16`, little-endian). Spec §3.2.
    pub(crate) const COUNT: usize = 10;
    /// Offset of `count_repeat` (`u16`, little-endian). Spec §3.2.
    pub(crate) const COUNT_REPEAT: usize = 14;
}

/// Byte offsets for the `type_declaration` record.
///
/// Spec §3.2. Record length 30 B.
pub(crate) mod type_declaration {
    /// Record length in bytes. Spec §3.2.
    pub(crate) const LEN: usize = 30;
    /// Offset of `index` (`u32`, little-endian). Spec §3.2.
    pub(crate) const INDEX: usize = 16;
    /// Offset of `marker_one` (`u16`, little-endian). Spec §3.2.
    pub(crate) const MARKER_ONE: usize = 20;
    /// Stated value of `marker_one` (`u16`). Spec §3.2.
    pub(crate) const MARKER_ONE_VALUE: u16 = 0x0001;
    /// Offset of `relation_word` (`u16`, little-endian). Spec §3.2.
    pub(crate) const RELATION_WORD: usize = 22;
    /// Offset of `name_len` (`u16`, little-endian). Spec §3.2.
    pub(crate) const NAME_LEN: usize = 28;
}

/// Byte offsets for the `type_compact_record` record.
///
/// Spec §3.2. Record length 26 B.
pub(crate) mod type_compact_record {
    /// Record length in bytes. Spec §3.2.
    pub(crate) const LEN: usize = 26;
    /// Offset of `link` (`u16`, little-endian). Spec §3.2.
    pub(crate) const LINK: usize = 18;
}

/// Byte offsets for the `function_object` record.
///
/// Spec §4.2. Record length 136 B.
pub(crate) mod function_object {
    /// Offset of `state` (`u32`, little-endian). Spec §4.2.
    pub(crate) const STATE: usize = 8;
    /// Offset of `block_count` (`u32`, little-endian). Spec §4.2.
    pub(crate) const BLOCK_COUNT: usize = 132;
}

/// Byte offsets for the `navigator_prefix` record.
///
/// Spec §4.1. Record length 28 B.
pub(crate) mod navigator_prefix {
    /// Offset of `guid` (`bytes[16]`). Spec §4.1.
    pub(crate) const GUID: usize = 12;
}

/// Byte offsets for the `group_feature_object` record.
///
/// Spec §4.3. Record length 16 B.
pub(crate) mod group_feature_object {
    /// Offset of `suppressed` (`u32`, little-endian). Spec §4.3.
    pub(crate) const SUPPRESSED: usize = 12;
}

/// Byte offsets for the `folder_object` record.
///
/// Spec §4.3. Record length 12 B.
pub(crate) mod folder_object {
    /// Offset of `member_count` (`u32`, little-endian). Spec §4.3.
    pub(crate) const MEMBER_COUNT: usize = 8;
}

/// Byte offsets for the `profile` record.
///
/// Spec §5.1. Record length 304 B.
///
/// ```text
/// A navigator profile uses the same frame and member-list fields as a consumed profile; trailing bytes are not interpreted.
/// ```
pub(crate) mod profile {
    /// Offset of `kind` (`u8`). Spec §5.1.
    pub(crate) const KIND: usize = 12;
    /// Stated value of `kind` (`u8`). Spec §5.1.
    pub(crate) const KIND_VALUE: u8 = 0;
    /// Offset of `kind_marker` (`u8`). Spec §5.1.
    pub(crate) const KIND_MARKER: usize = 13;
    /// Stated value of `kind_marker` (`u8`). Spec §5.1.
    pub(crate) const KIND_MARKER_VALUE: u8 = 1;
    /// Offset of `curve_count` (`u16`, little-endian). Spec §5.1.
    pub(crate) const CURVE_COUNT: usize = 14;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §5.1.
    pub(crate) const ORIGIN: usize = 26;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §5.1.
    pub(crate) const NORMAL: usize = 50;
    /// Offset of `x_axis` (`f64[3]`, little-endian). Spec §5.1.
    pub(crate) const X_AXIS: usize = 74;
    /// Offset of `profile_2d` (`u32`, little-endian). Spec §5.1.
    pub(crate) const PROFILE_2D: usize = 127;
}

/// Byte offsets for the `profile_extended` record.
///
/// Spec §5.1. Record length 312 B.
///
/// ```text
/// The frame fields are shared with the profile record. The member and plane references have the extended offsets.
/// ```
pub(crate) mod profile_extended {
    /// Offset of `legacy_name_bytes` (`u32`, little-endian). Spec §5.1.
    pub(crate) const LEGACY_NAME_BYTES: usize = 126;
    /// Stated value of `legacy_name_bytes` (`u32`). Spec §5.1.
    pub(crate) const LEGACY_NAME_BYTES_VALUE: u32 = 0x0000_0012;
    /// Offset of `legacy_name` (`bytes[18]`). Spec §5.1.
    pub(crate) const LEGACY_NAME: usize = 130;
    /// Offset of `profile_2d` (`u32`, little-endian). Spec §5.1.
    pub(crate) const PROFILE_2D: usize = 148;
    /// Offset of `plane_marker_a` (`u32`, little-endian). Spec §5.1.
    pub(crate) const PLANE_MARKER_A: usize = 300;
    /// Stated value of `plane_marker_a` (`u32`). Spec §5.1.
    pub(crate) const PLANE_MARKER_A_VALUE: u32 = 0x0000_0010;
    /// Offset of `plane_marker_b` (`u32`, little-endian). Spec §5.1.
    pub(crate) const PLANE_MARKER_B: usize = 304;
    /// Stated value of `plane_marker_b` (`u32`). Spec §5.1.
    pub(crate) const PLANE_MARKER_B_VALUE: u32 = 0x8000_0000;
    /// Offset of `plane` (`u32`, little-endian). Spec §5.1.
    pub(crate) const PLANE: usize = 308;
}

/// Byte offsets for the `pattern_profile` record.
///
/// Spec §5.4. Record length 20 B.
///
/// ```text
/// The fixed part of a pattern profile with inline members. The repeated count, the curve entries and the frame follow the members.
/// ```
pub(crate) mod pattern_profile {
    /// Offset of `member_count` (`u32`, little-endian). Spec §5.4.
    pub(crate) const MEMBER_COUNT: usize = 12;
    /// Offset of `first_member` (`u32`, little-endian). Spec §5.4.
    pub(crate) const FIRST_MEMBER: usize = 16;
}

/// Byte offsets for the `profile_set` record.
///
/// Spec §5.1. Record length 33 B.
///
/// ```text
/// The fixed head of a CLSID_JProfileSet object. The first profile list, a second counted profile list, and the trailing marker follow.
/// ```
pub(crate) mod profile_set {
    /// Offset of `marker` (`u8`). Spec §5.1.
    pub(crate) const MARKER: usize = 8;
    /// Stated value of `marker` (`u8`). Spec §5.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `class` (`bytes[16]`). Spec §5.1.
    pub(crate) const CLASS: usize = 9;
    /// Stated value of `class` (`bytes[16]`). Spec §5.1.
    pub(crate) const CLASS_VALUE: [u8; 16] = [
        0x50, 0x6d, 0xf6, 0x44, 0xd1, 0x4d, 0xce, 0x11, 0xbf, 0x4e, 0x08, 0x00, 0x36, 0x01, 0xc7,
        0x2a,
    ];
    /// Offset of `first_count` (`u32`, little-endian). Spec §5.1.
    pub(crate) const FIRST_COUNT: usize = 25;
}

/// Byte offsets for the `profile_2d` record.
///
/// Spec §5.1. Record length 16 B.
pub(crate) mod profile_2d {
    /// Offset of `member_count` (`u32`, little-endian). Spec §5.1.
    pub(crate) const MEMBER_COUNT: usize = 8;
    /// Offset of `first_member` (`u32`, little-endian). Spec §5.1.
    pub(crate) const FIRST_MEMBER: usize = 12;
}

/// Byte offsets for the `profile_2d_current_members` record.
///
/// Spec §5.1. Record length 25 B.
///
/// ```text
/// Offsets are relative to the end of the first member table.
/// ```
pub(crate) mod profile_2d_current_members {
    /// Offset of `marker` (`u8`). Spec §5.1.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u8`). Spec §5.1.
    pub(crate) const MARKER_VALUE: u8 = 1;
    /// Offset of `class` (`bytes[16]`). Spec §5.1.
    pub(crate) const CLASS: usize = 1;
    /// Stated value of `class` (`bytes[16]`). Spec §5.1.
    pub(crate) const CLASS_VALUE: [u8; 16] = [
        0x50, 0x6d, 0xf6, 0x44, 0xd1, 0x4d, 0xce, 0x11, 0xbf, 0x4e, 0x08, 0x00, 0x36, 0x01, 0xc7,
        0x2a,
    ];
    /// Offset of `count` (`u32`, little-endian). Spec §5.1.
    pub(crate) const COUNT: usize = 17;
    /// Offset of `first_member` (`u32`, little-endian). Spec §5.1.
    pub(crate) const FIRST_MEMBER: usize = 21;
}

/// Byte offsets for the `profile_2d_trailing_relations` record.
///
/// Spec §5.1. Record length 8 B.
///
/// ```text
/// Offsets are relative to the end of the second member table.
/// ```
pub(crate) mod profile_2d_trailing_relations {
    /// Offset of `count` (`u32`, little-endian). Spec §5.1.
    pub(crate) const COUNT: usize = 0;
    /// Offset of `first_member` (`u32`, little-endian). Spec §5.1.
    pub(crate) const FIRST_MEMBER: usize = 4;
}

/// Byte offsets for the `line_2d` record.
///
/// Spec §5.2. Record length 46 B.
pub(crate) mod line_2d {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 46;
    /// Offset of `x0` (`f64`, little-endian). Spec §5.2.
    pub(crate) const X0: usize = 10;
    /// Offset of `x1` (`f64`, little-endian). Spec §5.2.
    pub(crate) const X1: usize = 26;
    /// Offset of `flags` (`u32`, little-endian). Spec §5.2.
    pub(crate) const FLAGS: usize = 42;
}

/// Byte offsets for the `circle_2d` record.
///
/// Spec §5.2. Record length 55 B.
pub(crate) mod circle_2d {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 55;
    /// Offset of `center_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const CENTER_X: usize = 10;
    /// Offset of `radius` (`f64`, little-endian). Spec §5.2.
    pub(crate) const RADIUS: usize = 26;
    /// Offset of `flags` (`u32`, little-endian). Spec §5.2.
    pub(crate) const FLAGS: usize = 51;
}

/// Byte offsets for the `arc_2d` record.
///
/// Spec §5.2. Record length 55 B.
pub(crate) mod arc_2d {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 55;
    /// Offset of `center_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const CENTER_X: usize = 10;
    /// Offset of `radius` (`f64`, little-endian). Spec §5.2.
    pub(crate) const RADIUS: usize = 26;
    /// Offset of `direction` (`u8`). Spec §5.2.
    pub(crate) const DIRECTION: usize = 34;
    /// Offset of `start_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const START_ANGLE: usize = 35;
    /// Offset of `end_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const END_ANGLE: usize = 43;
    /// Offset of `flags` (`u32`, little-endian). Spec §5.2.
    pub(crate) const FLAGS: usize = 51;
}

/// Byte offsets for the `arc_2d_long` record.
///
/// Spec §5.2. Record length 63 B.
pub(crate) mod arc_2d_long {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 63;
    /// Offset of `center_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const CENTER_X: usize = 10;
    /// Offset of `radius` (`f64`, little-endian). Spec §5.2.
    pub(crate) const RADIUS: usize = 26;
    /// Offset of `unidentified` (`f64`, little-endian). Spec §5.2.
    pub(crate) const UNIDENTIFIED: usize = 34;
    /// Offset of `direction` (`u8`). Spec §5.2.
    pub(crate) const DIRECTION: usize = 42;
    /// Offset of `start_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const START_ANGLE: usize = 43;
    /// Offset of `end_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const END_ANGLE: usize = 51;
    /// Offset of `flags` (`u32`, little-endian). Spec §5.2.
    pub(crate) const FLAGS: usize = 59;
}

/// Byte offsets for the `point_2d` record.
///
/// Spec §5.2. Record length 30 B.
pub(crate) mod point_2d {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 30;
    /// Offset of `x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const X: usize = 10;
}

/// Byte offsets for the `elliptical_arc_2d` record.
///
/// Spec §5.2. Record length 67 B.
pub(crate) mod elliptical_arc_2d {
    /// Offset of `center_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const CENTER_X: usize = 10;
    /// Offset of `axis_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const AXIS_X: usize = 26;
    /// Offset of `ratio` (`f64`, little-endian). Spec §5.2.
    pub(crate) const RATIO: usize = 42;
    /// Offset of `direction` (`u8`). Spec §5.2.
    pub(crate) const DIRECTION: usize = 50;
    /// Offset of `start_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const START_ANGLE: usize = 51;
    /// Offset of `end_angle` (`f64`, little-endian). Spec §5.2.
    pub(crate) const END_ANGLE: usize = 59;
}

/// Byte offsets for the `keypoint_2d` record.
///
/// Spec §5.5. Record length 46 B.
pub(crate) mod keypoint_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 46;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 12;
    /// Offset of `first_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_SELECTOR: usize = 34;
    /// Offset of `second_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_SELECTOR: usize = 42;
}

/// Byte offsets for the `point_on_2d` record.
///
/// Spec §5.5. Record length 34 B.
pub(crate) mod point_on_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 34;
    /// Offset of `point_owner` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_OWNER: usize = 8;
    /// Offset of `curve` (`u32`, little-endian). Spec §5.5.
    pub(crate) const CURVE: usize = 12;
    /// Offset of `point_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_SELECTOR: usize = 30;
}

/// Byte offsets for the `align_2d` record.
///
/// Spec §5.5. Record length 74 B.
pub(crate) mod align_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 74;
    /// Offset of `ref_word` (`u32`, little-endian). Spec §5.5.
    pub(crate) const REF_WORD: usize = 8;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 12;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 16;
    /// Offset of `first_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_SELECTOR: usize = 46;
    /// Offset of `second_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_SELECTOR: usize = 54;
    /// Offset of `dir_x` (`f64`, little-endian). Spec §5.5.
    pub(crate) const DIR_X: usize = 58;
    /// Offset of `dir_y` (`f64`, little-endian). Spec §5.5.
    pub(crate) const DIR_Y: usize = 66;
}

/// Byte offsets for the `intersect_2d` record.
///
/// Spec §5.5. Record length 38 B.
pub(crate) mod intersect_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 38;
    /// Offset of `target` (`u32`, little-endian). Spec §5.5.
    pub(crate) const TARGET: usize = 8;
    /// Offset of `first_curve` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_CURVE: usize = 12;
    /// Offset of `second_curve` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_CURVE: usize = 16;
    /// Offset of `target_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const TARGET_SELECTOR: usize = 34;
}

/// Byte offsets for the `orientation_2d` record.
///
/// Spec §5.5. Record length 38 B.
pub(crate) mod orientation_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 38;
    /// Offset of `entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ENTITY: usize = 8;
    /// Offset of `ref_entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const REF_ENTITY: usize = 12;
    /// Offset of `dir_x` (`f64`, little-endian). Spec §5.5.
    pub(crate) const DIR_X: usize = 22;
    /// Offset of `dir_y` (`f64`, little-endian). Spec §5.5.
    pub(crate) const DIR_Y: usize = 30;
}

/// Byte offsets for the `pair_relation_2d` record.
///
/// Spec §5.5. Record length 22 B.
pub(crate) mod pair_relation_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 22;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 12;
}

/// Byte offsets for the `numbered_points_2d` record.
///
/// Spec §5.5. Record length 26 B.
pub(crate) mod numbered_points_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 26;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 12;
    /// Offset of `first_number` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_NUMBER: usize = 16;
    /// Offset of `second_number` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_NUMBER: usize = 20;
    /// Offset of `tail` (`bytes[2]`). Spec §5.5.
    pub(crate) const TAIL: usize = 24;
}

/// Byte offsets for the `numbered_points_2d_padded` record.
///
/// Spec §5.5. Record length 30 B.
pub(crate) mod numbered_points_2d_padded {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 30;
}

/// Byte offsets for the `numbered_align_2d` record.
///
/// Spec §5.5. Record length 46 B.
pub(crate) mod numbered_align_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 46;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 12;
    /// Offset of `first_number` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_NUMBER: usize = 16;
    /// Offset of `second_number` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_NUMBER: usize = 20;
    /// Offset of `first_number_repeat` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_NUMBER_REPEAT: usize = 30;
    /// Offset of `first_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST_SELECTOR: usize = 34;
    /// Offset of `second_number_repeat` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_NUMBER_REPEAT: usize = 38;
    /// Offset of `second_selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND_SELECTOR: usize = 42;
}

/// Byte offsets for the `numbered_point_on_2d` record.
///
/// Spec §5.5. Record length 22 B.
pub(crate) mod numbered_point_on_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 22;
    /// Offset of `point_owner` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_OWNER: usize = 8;
    /// Offset of `curve` (`u32`, little-endian). Spec §5.5.
    pub(crate) const CURVE: usize = 12;
    /// Offset of `point_number` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_NUMBER: usize = 16;
    /// Offset of `tail` (`bytes[2]`). Spec §5.5.
    pub(crate) const TAIL: usize = 20;
}

/// Byte offsets for the `numbered_point_on_2d_padded` record.
///
/// Spec §5.5. Record length 26 B.
pub(crate) mod numbered_point_on_2d_padded {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 26;
}

/// Byte offsets for the `plain_orientation_2d` record.
///
/// Spec §5.5. Record length 14 B.
pub(crate) mod plain_orientation_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 14;
    /// Offset of `entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ENTITY: usize = 8;
    /// Offset of `tail` (`bytes[2]`). Spec §5.5.
    pub(crate) const TAIL: usize = 12;
}

/// Byte offsets for the `plain_orientation_2d_marked` record.
///
/// Spec §5.5. Record length 18 B.
pub(crate) mod plain_orientation_2d_marked {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 18;
    /// Offset of `entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ENTITY: usize = 8;
    /// Offset of `zeros` (`bytes[2]`). Spec §5.5.
    pub(crate) const ZEROS: usize = 12;
    /// Offset of `mark` (`u32`, little-endian). Spec §5.5.
    pub(crate) const MARK: usize = 14;
}

/// Byte offsets for the `plain_pair_2d` record.
///
/// Spec §5.5. Record length 18 B.
pub(crate) mod plain_pair_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 18;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 12;
    /// Offset of `tail` (`bytes[2]`). Spec §5.5.
    pub(crate) const TAIL: usize = 16;
}

/// Byte offsets for the `fix_2d` record.
///
/// Spec §5.5. Record length 30 B.
pub(crate) mod fix_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 30;
    /// Offset of `entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ENTITY: usize = 8;
    /// Offset of `point` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT: usize = 12;
    /// Offset of `zero` (`bytes[6]`). Spec §5.5.
    pub(crate) const ZERO: usize = 16;
    /// Stated value of `zero` (`bytes[6]`). Spec §5.5.
    pub(crate) const ZERO_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `point_repeat` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_REPEAT: usize = 22;
    /// Offset of `selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SELECTOR: usize = 26;
}

/// Byte offsets for the `symmetric_2d` record.
///
/// Spec §5.5. Record length 26 B.
pub(crate) mod symmetric_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 26;
    /// Offset of `axis` (`u32`, little-endian). Spec §5.5.
    pub(crate) const AXIS: usize = 8;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 12;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 16;
    /// Offset of `selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SELECTOR: usize = 22;
}

/// Byte offsets for the `fillet_cns_2d` record.
///
/// Spec §5.5. Record length 62 B.
pub(crate) mod fillet_cns_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 62;
    /// Offset of `first` (`u32`, little-endian). Spec §5.5.
    pub(crate) const FIRST: usize = 8;
    /// Offset of `arc` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ARC: usize = 12;
    /// Offset of `second` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SECOND: usize = 16;
}

/// Byte offsets for the `offset_cns_2d` record.
///
/// Spec §5.5. Record length 36 B.
pub(crate) mod offset_cns_2d {
    /// Offset of `count` (`u32`, little-endian). Spec §5.5.
    pub(crate) const COUNT: usize = 8;
    /// Offset of `distance` (`f64`, little-endian). Spec §5.5.
    pub(crate) const DISTANCE: usize = 12;
    /// Offset of `source_kind` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SOURCE_KIND: usize = 32;
}

/// Byte offsets for the `offset_cns_2d_entry` record.
///
/// Spec §5.5. Record length 12 B.
pub(crate) mod offset_cns_2d_entry {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `link_cns_2d` record.
///
/// Spec §5.5. Record length 26 B.
pub(crate) mod link_cns_2d {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 26;
    /// Offset of `source` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SOURCE: usize = 8;
    /// Offset of `result` (`u32`, little-endian). Spec §5.5.
    pub(crate) const RESULT: usize = 12;
    /// Offset of `curve_kind` (`u32`, little-endian). Spec §5.5.
    pub(crate) const CURVE_KIND: usize = 16;
    /// Offset of `zeros` (`bytes[6]`). Spec §5.5.
    pub(crate) const ZEROS: usize = 20;
}

/// Byte offsets for the `link_cns_2d_long` record.
///
/// Spec §5.5. Record length 30 B.
pub(crate) mod link_cns_2d_long {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 30;
    /// Offset of `last_word` (`u32`, little-endian). Spec §5.5.
    pub(crate) const LAST_WORD: usize = 26;
}

/// Byte offsets for the `embedded_spline_2d` record.
///
/// Spec §5.5. Record length 51 B.
///
/// ```text
/// Offsets start at the marker, which has no fixed offset in the proxy.
/// ```
pub(crate) mod embedded_spline_2d {
    /// Stated value of `marker` (`bytes[19]`). Spec §5.5.
    pub(crate) const MARKER_VALUE: [u8; 19] = [
        0x02, 0x00, 0x43, 0x83, 0x94, 0xe1, 0xd3, 0xcd, 0x11, 0x8a, 0xea, 0x08, 0x00, 0x36, 0x01,
        0xb4, 0x4a, 0x00, 0x00,
    ];
}

/// Byte offsets for the `sketch_dim_header` record.
///
/// Spec §5.5. Record length 18 B.
pub(crate) mod sketch_dim_header {
    /// Offset of `kind` (`u8`). Spec §5.5.
    pub(crate) const KIND: usize = 8;
    /// Offset of `orientation` (`u8`). Spec §5.5.
    pub(crate) const ORIENTATION: usize = 11;
    /// Offset of `radial_flag` (`u8`). Spec §5.5.
    pub(crate) const RADIAL_FLAG: usize = 12;
    /// Offset of `state` (`u8`). Spec §5.5.
    pub(crate) const STATE: usize = 15;
    /// Offset of `measure` (`u8`). Spec §5.5.
    pub(crate) const MEASURE: usize = 17;
}

/// Byte offsets for the `sketch_dim_operand` record.
///
/// Spec §5.5. Record length 38 B.
pub(crate) mod sketch_dim_operand {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 38;
    /// Offset of `entity` (`u32`, little-endian). Spec §5.5.
    pub(crate) const ENTITY: usize = 0;
    /// Offset of `selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SELECTOR: usize = 26;
}

/// Byte offsets for the `sketch_dim_legacy_counts` record.
///
/// Spec §5.5. Record length 116 B.
pub(crate) mod sketch_dim_legacy_counts {
    /// Offset of `short` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SHORT: usize = 88;
    /// Offset of `compact` (`u32`, little-endian). Spec §5.5.
    pub(crate) const COMPACT: usize = 92;
    /// Offset of `reduced` (`u32`, little-endian). Spec §5.5.
    pub(crate) const REDUCED: usize = 100;
    /// Offset of `standard` (`u32`, little-endian). Spec §5.5.
    pub(crate) const STANDARD: usize = 112;
}

/// Byte offsets for the `sketch_dim_legacy_operand` record.
///
/// Spec §5.5. Record length 38 B.
pub(crate) mod sketch_dim_legacy_operand {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 38;
    /// Offset of `point_index` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_INDEX: usize = 18;
}

/// Byte offsets for the `sketch_dim_compact_operand` record.
///
/// Spec §5.5. Record length 30 B.
pub(crate) mod sketch_dim_compact_operand {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 30;
    /// Offset of `selector` (`u32`, little-endian). Spec §5.5.
    pub(crate) const SELECTOR: usize = 26;
}

/// Byte offsets for the `sketch_dim_short_operand` record.
///
/// Spec §5.5. Record length 22 B.
pub(crate) mod sketch_dim_short_operand {
    /// Record length in bytes. Spec §5.5.
    pub(crate) const LEN: usize = 22;
    /// Offset of `point_index` (`u32`, little-endian). Spec §5.5.
    pub(crate) const POINT_INDEX: usize = 18;
}

/// Byte offsets for the `sketch_dim_after_operands` record.
///
/// Spec §5.5. Record length 24 B.
pub(crate) mod sketch_dim_after_operands {
    /// Offset of `reference_line` (`u32`, little-endian). Spec §5.5.
    pub(crate) const REFERENCE_LINE: usize = 8;
    /// Offset of `value` (`f64`, little-endian). Spec §5.5.
    pub(crate) const VALUE: usize = 16;
}

/// Byte offsets for the `double_value` record.
///
/// Spec §6.1. Record length 16 B.
pub(crate) mod double_value {
    /// Offset of `value` (`f64`, little-endian). Spec §6.1.
    pub(crate) const VALUE: usize = 8;
}

/// Byte offsets for the `dimension` record.
///
/// Spec §7.1. Record length 210 B.
pub(crate) mod dimension {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 144;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 148;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 198;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 202;
}

/// Byte offsets for the `dimension_compact` record.
///
/// Spec §7.1. Record length 206 B.
pub(crate) mod dimension_compact {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 140;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 144;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 194;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 198;
}

/// Byte offsets for the `dimension_older_434` record.
///
/// Spec §7.1. Record length 190 B.
pub(crate) mod dimension_older_434 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 124;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 128;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 178;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 182;
}

/// Byte offsets for the `dimension_older_423` record.
///
/// Spec §7.1. Record length 186 B.
pub(crate) mod dimension_older_423 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 120;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 124;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 174;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 178;
}

/// Byte offsets for the `dimension_older_402` record.
///
/// Spec §7.1. Record length 178 B.
pub(crate) mod dimension_older_402 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 112;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 116;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 166;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 170;
}

/// Byte offsets for the `hole_prop_data` record.
///
/// Spec §7.2. Record length 100 B.
pub(crate) mod hole_prop_data {
    /// Offset of `hole_type` (`u32`, little-endian). Spec §7.2.
    pub(crate) const HOLE_TYPE: usize = 8;
    /// Offset of `diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const DIAMETER: usize = 12;
    /// Offset of `head_diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const HEAD_DIAMETER: usize = 20;
    /// Offset of `head_depth` (`f64`, little-endian). Spec §7.2.
    pub(crate) const HEAD_DEPTH: usize = 28;
    /// Offset of `sink_angle` (`f64`, little-endian). Spec §7.2.
    pub(crate) const SINK_ANGLE: usize = 36;
    /// Offset of `depth` (`f64`, little-endian). Spec §7.2.
    pub(crate) const DEPTH: usize = 72;
    /// Offset of `threaded` (`u32`, little-endian). Spec §7.2.
    pub(crate) const THREADED: usize = 80;
    /// Offset of `thread_depth` (`f64`, little-endian). Spec §7.2.
    pub(crate) const THREAD_DEPTH: usize = 92;
}

/// Byte offsets for the `hole_2d` record.
///
/// Spec §7.2. Record length 74 B.
pub(crate) mod hole_2d {
    /// Offset of `x` (`f64`, little-endian). Spec §7.2.
    pub(crate) const X: usize = 8;
    /// Offset of `y` (`f64`, little-endian). Spec §7.2.
    pub(crate) const Y: usize = 16;
    /// Offset of `bore_diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const BORE_DIAMETER: usize = 40;
    /// Offset of `radius` (`f64`, little-endian). Spec §7.2.
    #[cfg(test)]
    pub(crate) const RADIUS: usize = 66;
}

/// Byte offsets for the `hole_thread` record.
///
/// Spec §7.2. Record length 1073 B.
pub(crate) mod hole_thread {
    /// Offset of `nominal_diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const NOMINAL_DIAMETER: usize = 1045;
    /// Offset of `minor_diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const MINOR_DIAMETER: usize = 1053;
    /// Offset of `major_diameter` (`f64`, little-endian). Spec §7.2.
    pub(crate) const MAJOR_DIAMETER: usize = 1061;
    /// Offset of `designation_length` (`u32`, little-endian). Spec §7.2.
    pub(crate) const DESIGNATION_LENGTH: usize = 1069;
}

/// Byte offsets for the `ref_axis` record.
///
/// Spec §6.4. Record length 77 B.
pub(crate) mod ref_axis {
    /// Offset of `marker` (`u8`). Spec §6.4.
    pub(crate) const MARKER: usize = 12;
    /// Stated value of `marker` (`u8`). Spec §6.4.
    pub(crate) const MARKER_VALUE: u8 = 3;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §6.4.
    pub(crate) const POINT: usize = 13;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §6.4.
    pub(crate) const DIRECTION: usize = 37;
    /// Offset of `length` (`f64`, little-endian). Spec §6.4.
    pub(crate) const LENGTH: usize = 69;
}

/// Byte offsets for the `ref_axis_source` record.
///
/// Spec §6.4. Record length 48 B.
///
/// ```text
/// Offsets are from the start of the block. The start varies with the length of the axis object.
/// ```
pub(crate) mod ref_axis_source {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 48;
    /// Stated value of `class_id` (`bytes[16]`). Spec §6.4.
    pub(crate) const CLASS_ID_VALUE: [u8; 16] = [
        0xd0, 0x81, 0x00, 0xd6, 0x01, 0x12, 0xce, 0x11, 0x8e, 0x3b, 0x08, 0x00, 0x36, 0x01, 0xec,
        0x31,
    ];
    /// Offset of `opening` (`u32`, little-endian). Spec §6.4.
    pub(crate) const OPENING: usize = 16;
    /// Stated value of `opening` (`u32`). Spec §6.4.
    pub(crate) const OPENING_VALUE: u32 = 0x0000_0010;
    /// Offset of `mark` (`u32`, little-endian). Spec §6.4.
    pub(crate) const MARK: usize = 20;
    /// Stated value of `mark` (`u32`). Spec §6.4.
    pub(crate) const MARK_VALUE: u32 = 0x8000_0000;
    /// Offset of `source` (`u32`, little-endian). Spec §6.4.
    pub(crate) const SOURCE: usize = 24;
    /// Offset of `end_id` (`bytes[16]`). Spec §6.4.
    pub(crate) const END_ID: usize = 28;
    /// Stated value of `end_id` (`bytes[16]`). Spec §6.4.
    pub(crate) const END_ID_VALUE: [u8; 16] = [
        0xc0, 0xfd, 0x6a, 0xa1, 0xc5, 0xae, 0xcd, 0x11, 0x8b, 0xa4, 0x08, 0x00, 0x36, 0x24, 0xfc,
        0x01,
    ];
    /// Offset of `closing` (`u32`, little-endian). Spec §6.4.
    pub(crate) const CLOSING: usize = 44;
    /// Stated value of `closing` (`u32`). Spec §6.4.
    pub(crate) const CLOSING_VALUE: u32 = 0x0000_0010;
}

/// Byte offsets for the `pattern_group` record.
///
/// Spec §8.1. Record length 341 B.
pub(crate) mod pattern_group {
    /// Offset of `fast_pattern_part` (`u32`, little-endian). Spec §8.1.
    pub(crate) const FAST_PATTERN_PART: usize = 106;
    /// Offset of `seed` (`u32`, little-endian). Spec §8.1.
    pub(crate) const SEED: usize = 337;
}

/// Byte offsets for the `pattern_group_older` record.
///
/// Spec §8.1. Record length 343 B.
pub(crate) mod pattern_group_older {
    /// Offset of `fast_pattern_part` (`u32`, little-endian). Spec §8.1.
    pub(crate) const FAST_PATTERN_PART: usize = 107;
    /// Offset of `seed` (`u32`, little-endian). Spec §8.1.
    pub(crate) const SEED: usize = 339;
}

/// Byte offsets for the `mirror_group` record.
///
/// Spec §8.2. Record length 329 B.
pub(crate) mod mirror_group {
    /// Offset of `seed_count` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SEED_COUNT: usize = 92;
    /// Offset of `first_seed` (`u32`, little-endian). Spec §8.2.
    pub(crate) const FIRST_SEED: usize = 96;
}

/// Byte offsets for the `dummy_fast_pattern_slots` record.
///
/// Spec §8.1. Record length 72 B.
///
/// ```text
/// Offsets start after the counted function name JMGroupDummyFastPatternFunction including its zero byte.
/// ```
pub(crate) mod dummy_fast_pattern_slots {
    /// Offset of `carrier_tag` (`u32`, little-endian). Spec §8.1.
    pub(crate) const CARRIER_TAG: usize = 32;
    /// Offset of `seed_tag` (`u32`, little-endian). Spec §8.1.
    pub(crate) const SEED_TAG: usize = 60;
}

/// Byte offsets for the `smart_pattern_group` record.
///
/// Spec §8.3. Record length 48 B.
pub(crate) mod smart_pattern_group {
    /// Record length in bytes. Spec §8.3.
    pub(crate) const LEN: usize = 48;
    /// Offset of `first_count` (`u32`, little-endian). Spec §8.3.
    pub(crate) const FIRST_COUNT: usize = 40;
    /// Offset of `second_count` (`u32`, little-endian). Spec §8.3.
    pub(crate) const SECOND_COUNT: usize = 44;
}

/// Byte offsets for the `smart_pattern_driver` record.
///
/// Spec §8.3. Record length 72 B.
///
/// ```text
/// Offsets start after the counted function name JMSmartPatternFunction including its zero byte.
/// ```
pub(crate) mod smart_pattern_driver {
    /// Offset of `driver` (`u32`, little-endian). Spec §8.3.
    pub(crate) const DRIVER: usize = 68;
}

/// Byte offsets for the `pattern_result_group` record.
///
/// Spec §8.3. Record length 56 B.
pub(crate) mod pattern_result_group {
    /// Record length in bytes. Spec §8.3.
    pub(crate) const LEN: usize = 56;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §8.3.
    pub(crate) const ENTRY_COUNT: usize = 40;
    /// Offset of `header` (`u32[3]`, little-endian). Spec §8.3.
    pub(crate) const HEADER: usize = 44;
}

/// Byte offsets for the `reference_plane` record.
///
/// Spec §8.2. Record length 61 B.
pub(crate) mod reference_plane {
    /// Record length in bytes. Spec §8.2.
    #[cfg(test)]
    pub(crate) const LEN: usize = 61;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §8.2.
    pub(crate) const POINT: usize = 13;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §8.2.
    pub(crate) const NORMAL: usize = 37;
}

/// Byte offsets for the `references_collection` record.
///
/// Spec §9.1. Record length 20 B.
pub(crate) mod references_collection {
    /// Record length in bytes. Spec §9.1.
    pub(crate) const LEN: usize = 20;
    /// Offset of `form` (`u8`). Spec §9.1.
    pub(crate) const FORM: usize = 15;
    /// Offset of `count` (`u32`, little-endian). Spec §9.1.
    pub(crate) const COUNT: usize = 16;
}

/// Byte offsets for the `assembly_reference` record.
///
/// Spec §9.2. Record length 229 B.
pub(crate) mod assembly_reference {
    /// Offset of `state` (`u32`, little-endian). Spec §9.2.
    pub(crate) const STATE: usize = 16;
    /// Offset of `site` (`u32`, little-endian). Spec §9.2.
    pub(crate) const SITE: usize = 113;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.2.
    pub(crate) const ROTATION: usize = 125;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.2.
    pub(crate) const TRANSLATION: usize = 197;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.2.
    pub(crate) const UNIT: usize = 221;
}

/// Byte offsets for the `assembly_reference_middle_tail` record.
///
/// Spec §9.2. Record length 225 B.
pub(crate) mod assembly_reference_middle_tail {
    /// Offset of `site` (`u32`, little-endian). Spec §9.2.
    pub(crate) const SITE: usize = 109;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.2.
    pub(crate) const ROTATION: usize = 121;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.2.
    pub(crate) const TRANSLATION: usize = 193;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.2.
    pub(crate) const UNIT: usize = 217;
}

/// Byte offsets for the `assembly_reference_early_tail` record.
///
/// Spec §9.2. Record length 217 B.
pub(crate) mod assembly_reference_early_tail {
    /// Record length in bytes. Spec §9.2.
    pub(crate) const LEN: usize = 217;
    /// Offset of `site` (`u32`, little-endian). Spec §9.2.
    pub(crate) const SITE: usize = 101;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.2.
    pub(crate) const ROTATION: usize = 113;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.2.
    pub(crate) const TRANSLATION: usize = 185;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.2.
    pub(crate) const UNIT: usize = 209;
}

/// Byte offsets for the `occurrence_structure_header` record.
///
/// Spec §9.4. Record length 20 B.
pub(crate) mod occurrence_structure_header {
    /// Record length in bytes. Spec §9.4.
    pub(crate) const LEN: usize = 20;
    /// Offset of `count` (`u32`, little-endian). Spec §9.4.
    pub(crate) const COUNT: usize = 16;
}

/// Byte offsets for the `file_moniker` record.
///
/// Spec §9.3. Record length 22 B.
pub(crate) mod file_moniker {
    /// Record length in bytes. Spec §9.3.
    #[cfg(test)]
    pub(crate) const LEN: usize = 22;
    /// Stated value of `clsid` (`bytes[16]`). Spec §9.3.
    pub(crate) const CLSID_VALUE: [u8; 16] = [
        0x03, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x46,
    ];
    /// Offset of `up_level` (`u16`, little-endian). Spec §9.3.
    pub(crate) const UP_LEVEL: usize = 16;
    /// Offset of `path_len` (`u32`, little-endian). Spec §9.3.
    pub(crate) const PATH_LEN: usize = 18;
}

/// Byte offsets for the `attachments_header` record.
///
/// Spec §9.3. Record length 48 B.
pub(crate) mod attachments_header {
    /// Record length in bytes. Spec §9.3.
    pub(crate) const LEN: usize = 48;
    /// Stated value of `guid` (`bytes[16]`). Spec §9.3.
    pub(crate) const GUID_VALUE: [u8; 16] = [
        0xb0, 0x9d, 0xd8, 0xde, 0xb6, 0x45, 0xce, 0x11, 0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a, 0x1e,
        0x02,
    ];
    /// Offset of `version` (`u32`, little-endian). Spec §9.3.
    pub(crate) const VERSION: usize = 16;
    /// Offset of `site_count` (`u32`, little-endian). Spec §9.3.
    pub(crate) const SITE_COUNT: usize = 20;
    /// Offset of `occ_count` (`u32`, little-endian). Spec §9.3.
    pub(crate) const OCC_COUNT: usize = 24;
    /// Offset of `total_site_count` (`u32`, little-endian). Spec §9.3.
    pub(crate) const TOTAL_SITE_COUNT: usize = 28;
    /// Offset of `total_occ_count` (`u32`, little-endian). Spec §9.3.
    pub(crate) const TOTAL_OCC_COUNT: usize = 32;
}

/// Byte offsets for the `assembly_ground` record.
///
/// Spec §9.6. Record length 116 B.
///
/// ```text
/// The size is the length through the unit word; an object can be longer.
/// ```
pub(crate) mod assembly_ground {
    /// Record length in bytes. Spec §9.6.
    pub(crate) const LEN: usize = 116;
    /// Offset of `reference` (`u32`, little-endian). Spec §9.6.
    pub(crate) const REFERENCE: usize = 8;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.6.
    pub(crate) const ROTATION: usize = 12;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.6.
    pub(crate) const TRANSLATION: usize = 84;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.6.
    pub(crate) const UNIT: usize = 108;
}

/// Byte offsets for the `assembly_planar` record.
///
/// Spec §9.7. Record length 52 B.
pub(crate) mod assembly_planar {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 52;
    /// Offset of `operand_first` (`u32`, little-endian). Spec §9.7.
    pub(crate) const OPERAND_FIRST: usize = 8;
    /// Offset of `operand_second` (`u32`, little-endian). Spec §9.7.
    pub(crate) const OPERAND_SECOND: usize = 12;
    /// Offset of `pick_first` (`u32`, little-endian). Spec §9.7.
    pub(crate) const PICK_FIRST: usize = 16;
    /// Offset of `pick_second` (`u32`, little-endian). Spec §9.7.
    pub(crate) const PICK_SECOND: usize = 20;
    /// Offset of `offset` (`f64`, little-endian). Spec §9.7.
    pub(crate) const OFFSET: usize = 32;
    /// Offset of `one` (`u32`, little-endian). Spec §9.7.
    pub(crate) const ONE: usize = 40;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.7.
    pub(crate) const FLAGS: usize = 44;
    /// Offset of `dimension` (`u32`, little-endian). Spec §9.7.
    pub(crate) const DIMENSION: usize = 48;
}

/// Byte offsets for the `assembly_axial` record.
///
/// Spec §9.7. Record length 64 B.
pub(crate) mod assembly_axial {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 64;
    /// Offset of `one` (`u32`, little-endian). Spec §9.7.
    pub(crate) const ONE: usize = 32;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.7.
    pub(crate) const FLAGS: usize = 36;
    /// Offset of `offset` (`f64`, little-endian). Spec §9.7.
    pub(crate) const OFFSET: usize = 40;
    /// Offset of `tail` (`u32`, little-endian). Spec §9.7.
    pub(crate) const TAIL: usize = 52;
}

/// Byte offsets for the `assembly_axial_compact` record.
///
/// Spec §9.7. Record length 56 B.
pub(crate) mod assembly_axial_compact {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 56;
    /// Offset of `one` (`u32`, little-endian). Spec §9.7.
    pub(crate) const ONE: usize = 32;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.7.
    pub(crate) const FLAGS: usize = 36;
    /// Offset of `offset` (`f64`, little-endian). Spec §9.7.
    pub(crate) const OFFSET: usize = 40;
    /// Offset of `tail` (`u32`, little-endian). Spec §9.7.
    pub(crate) const TAIL: usize = 52;
}

/// Byte offsets for the `assembly_tangent` record.
///
/// Spec §9.7. Record length 60 B.
pub(crate) mod assembly_tangent {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 60;
    /// Offset of `one` (`u32`, little-endian). Spec §9.7.
    pub(crate) const ONE: usize = 32;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.7.
    pub(crate) const FLAGS: usize = 36;
    /// Offset of `dimension` (`u32`, little-endian). Spec §9.7.
    pub(crate) const DIMENSION: usize = 40;
    /// Offset of `tail` (`u32`, little-endian). Spec §9.7.
    pub(crate) const TAIL: usize = 52;
}

/// Byte offsets for the `assembly_angular_operand` record.
///
/// Spec §9.8. Record length 13 B.
pub(crate) mod assembly_angular_operand {
    /// Offset of `reference` (`u32`, little-endian). Spec §9.8.
    pub(crate) const REFERENCE: usize = 0;
    /// Offset of `pick` (`u32`, little-endian). Spec §9.8.
    pub(crate) const PICK: usize = 4;
    /// Offset of `tag` (`u8`). Spec §9.8.
    pub(crate) const TAG: usize = 8;
    /// Offset of `reference_again` (`u32`, little-endian). Spec §9.8.
    pub(crate) const REFERENCE_AGAIN: usize = 9;
}

/// Byte offsets for the `assembly_angular` record.
///
/// Spec §9.8. Record length 54 B.
pub(crate) mod assembly_angular {
    /// Record length in bytes. Spec §9.8.
    pub(crate) const LEN: usize = 54;
    /// Offset of `first_group` (`bytes[13]`). Spec §9.8.
    pub(crate) const FIRST_GROUP: usize = 8;
    /// Offset of `second_group` (`bytes[13]`). Spec §9.8.
    pub(crate) const SECOND_GROUP: usize = 21;
    /// Offset of `angle` (`f64`, little-endian). Spec §9.8.
    pub(crate) const ANGLE: usize = 34;
    /// Offset of `one` (`u32`, little-endian). Spec §9.8.
    pub(crate) const ONE: usize = 42;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.8.
    pub(crate) const FLAGS: usize = 46;
    /// Offset of `dimension` (`u32`, little-endian). Spec §9.8.
    pub(crate) const DIMENSION: usize = 50;
}

/// Byte offsets for the `assembly_angular_three_picks` record.
///
/// Spec §9.8. Record length 50 B.
///
/// ```text
/// The 54-byte form appends the dimension identifier at offset 50.
/// ```
pub(crate) mod assembly_angular_three_picks {
    /// Record length in bytes. Spec §9.8.
    pub(crate) const LEN: usize = 50;
    /// Offset of `operand_first` (`u32`, little-endian). Spec §9.8.
    pub(crate) const OPERAND_FIRST: usize = 8;
    /// Offset of `pick_first` (`u32`, little-endian). Spec §9.8.
    pub(crate) const PICK_FIRST: usize = 12;
    /// Offset of `direction_first` (`u8`). Spec §9.8.
    pub(crate) const DIRECTION_FIRST: usize = 16;
    /// Stated value of `direction_first` (`u8`). Spec §9.8.
    pub(crate) const DIRECTION_FIRST_VALUE: u8 = 2;
    /// Offset of `zero` (`u32`, little-endian). Spec §9.8.
    pub(crate) const ZERO: usize = 17;
    /// Stated value of `zero` (`u32`). Spec §9.8.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `operand_second` (`u32`, little-endian). Spec §9.8.
    pub(crate) const OPERAND_SECOND: usize = 21;
    /// Offset of `pick_second` (`u32`, little-endian). Spec §9.8.
    pub(crate) const PICK_SECOND: usize = 25;
    /// Offset of `direction_second` (`u8`). Spec §9.8.
    pub(crate) const DIRECTION_SECOND: usize = 29;
    /// Stated value of `direction_second` (`u8`). Spec §9.8.
    pub(crate) const DIRECTION_SECOND_VALUE: u8 = 18;
    /// Offset of `angle` (`f64`, little-endian). Spec §9.8.
    pub(crate) const ANGLE: usize = 34;
}

/// Byte offsets for the `file_moniker_extension` record.
///
/// Spec §9.3. Record length 30 B.
pub(crate) mod file_moniker_extension {
    /// Record length in bytes. Spec §9.3.
    pub(crate) const LEN: usize = 30;
    /// Offset of `size` (`u32`, little-endian). Spec §9.3.
    pub(crate) const SIZE: usize = 20;
    /// Offset of `path_bytes` (`u32`, little-endian). Spec §9.3.
    pub(crate) const PATH_BYTES: usize = 24;
}

/// Byte offsets for the `parts_lite_body_entry` record.
///
/// Spec §12.2. Record length 32 B.
pub(crate) mod parts_lite_body_entry {
    /// Stated value of `magic` (`bytes[4]`). Spec §12.2.
    pub(crate) const MAGIC_VALUE: [u8; 4] = *b"QQQQ";
    /// Stated value of `marker_word` (`u32`). Spec §12.2.
    pub(crate) const MARKER_WORD_VALUE: u32 = 0x0000_0008;
    /// Offset of `flags` (`u32`, little-endian). Spec §12.2.
    pub(crate) const FLAGS: usize = 8;
    /// Offset of `kind` (`u32`, little-endian). Spec §12.2.
    pub(crate) const KIND: usize = 16;
    /// Offset of `body_id` (`u32`, little-endian). Spec §12.2.
    pub(crate) const BODY_ID: usize = 20;
    /// Offset of `name_count` (`u32`, little-endian). Spec §12.2.
    pub(crate) const NAME_COUNT: usize = 28;
}

/// Byte offsets for the `parts_lite_older_body_entry` record.
///
/// Spec §12.2. Record length 24 B.
pub(crate) mod parts_lite_older_body_entry {
    /// Stated value of `marker_word` (`u32`). Spec §12.2.
    pub(crate) const MARKER_WORD_VALUE: u32 = 0x0000_0004;
    /// Offset of `flags` (`u32`, little-endian). Spec §12.2.
    pub(crate) const FLAGS: usize = 8;
    /// Offset of `kind` (`u32`, little-endian). Spec §12.2.
    pub(crate) const KIND: usize = 12;
    /// Offset of `body_id` (`u32`, little-endian). Spec §12.2.
    pub(crate) const BODY_ID: usize = 16;
    /// Offset of `name_count` (`u32`, little-endian). Spec §12.2.
    pub(crate) const NAME_COUNT: usize = 20;
}

/// Byte offsets for the `parts_lite_body_name` record.
///
/// Spec §12.2. Record length 80 B.
pub(crate) mod parts_lite_body_name {
    /// Offset of `count` (`u32`, little-endian). Spec §12.2.
    pub(crate) const COUNT: usize = 76;
}

/// Byte offsets for the `assembly_plane_pick` record.
///
/// Spec §9.7. Record length 71 B.
pub(crate) mod assembly_plane_pick {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 71;
    /// Offset of `marker` (`u16`, little-endian). Spec §9.7.
    pub(crate) const MARKER: usize = 8;
    /// Stated value of `marker` (`u16`). Spec §9.7.
    pub(crate) const MARKER_VALUE: u16 = 0x280c;
    /// Offset of `tag` (`u8`). Spec §9.7.
    pub(crate) const TAG: usize = 22;
    /// Stated value of `tag` (`u8`). Spec §9.7.
    pub(crate) const TAG_VALUE: u8 = 14;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const POINT: usize = 23;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const NORMAL: usize = 47;
}

/// Byte offsets for the `assembly_axis_pick` record.
///
/// Spec §9.7. Record length 71 B.
pub(crate) mod assembly_axis_pick {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 71;
    /// Offset of `marker` (`u16`, little-endian). Spec §9.7.
    pub(crate) const MARKER: usize = 8;
    /// Stated value of `marker` (`u16`). Spec §9.7.
    pub(crate) const MARKER_VALUE: u16 = 0x280c;
    /// Offset of `tag` (`u8`). Spec §9.7.
    pub(crate) const TAG: usize = 22;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const POINT: usize = 23;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const DIRECTION: usize = 47;
}

/// Byte offsets for the `assembly_point` record.
///
/// Spec §9.9. Record length 62 B.
pub(crate) mod assembly_point {
    /// Record length in bytes. Spec §9.9.
    pub(crate) const LEN: usize = 62;
    /// Offset of `operand_first` (`u32`, little-endian). Spec §9.9.
    pub(crate) const OPERAND_FIRST: usize = 8;
    /// Offset of `pick_first` (`u32`, little-endian). Spec §9.9.
    pub(crate) const PICK_FIRST: usize = 12;
    /// Offset of `selector_first` (`u8`). Spec §9.9.
    pub(crate) const SELECTOR_FIRST: usize = 16;
    /// Offset of `operand_second` (`u32`, little-endian). Spec §9.9.
    pub(crate) const OPERAND_SECOND: usize = 17;
    /// Offset of `pick_second` (`u32`, little-endian). Spec §9.9.
    pub(crate) const PICK_SECOND: usize = 21;
    /// Offset of `selector_second` (`u8`). Spec §9.9.
    pub(crate) const SELECTOR_SECOND: usize = 25;
    /// Offset of `state` (`u32`, little-endian). Spec §9.9.
    pub(crate) const STATE: usize = 26;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.9.
    pub(crate) const FLAGS: usize = 30;
}

/// Byte offsets for the `assembly_gear` record.
///
/// Spec §9.10. Record length 41 B.
pub(crate) mod assembly_gear {
    /// Record length in bytes. Spec §9.10.
    pub(crate) const LEN: usize = 41;
    /// Offset of `ratio_first` (`u32`, little-endian). Spec §9.10.
    pub(crate) const RATIO_FIRST: usize = 24;
    /// Offset of `ratio_second` (`u32`, little-endian). Spec §9.10.
    pub(crate) const RATIO_SECOND: usize = 28;
    /// Offset of `one` (`u32`, little-endian). Spec §9.10.
    pub(crate) const ONE: usize = 32;
    /// Offset of `flags` (`u32`, little-endian). Spec §9.10.
    pub(crate) const FLAGS: usize = 36;
    /// Offset of `mode` (`u8`). Spec §9.10.
    pub(crate) const MODE: usize = 40;
}

/// Byte offsets for the `assembly_ratio_value` record.
///
/// Spec §9.10. Record length 16 B.
///
/// ```text
/// The size ends after the value; the object can be longer.
/// ```
pub(crate) mod assembly_ratio_value {
    /// Offset of `value` (`f64`, little-endian). Spec §9.10.
    pub(crate) const VALUE: usize = 8;
}

/// Byte offsets for the `assembly_rigid_set` record.
///
/// Spec §9.11. Record length 28 B.
pub(crate) mod assembly_rigid_set {
    /// Record length in bytes. Spec §9.11.
    pub(crate) const LEN: usize = 28;
    /// Offset of `state` (`u32`, little-endian). Spec §9.11.
    pub(crate) const STATE: usize = 8;
    /// Offset of `references` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const REFERENCES: usize = 20;
}

/// Byte offsets for the `assembly_coordinate_system` record.
///
/// Spec §9.11. Record length 180 B.
pub(crate) mod assembly_coordinate_system {
    /// Record length in bytes. Spec §9.11.
    pub(crate) const LEN: usize = 180;
    /// Offset of `references_first` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const REFERENCES_FIRST: usize = 8;
    /// Offset of `picks_first` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const PICKS_FIRST: usize = 16;
    /// Offset of `state` (`u32`, little-endian). Spec §9.11.
    pub(crate) const STATE: usize = 24;
    /// Offset of `references_second` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const REFERENCES_SECOND: usize = 60;
    /// Offset of `picks_second` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const PICKS_SECOND: usize = 68;
    /// Offset of `references_third` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const REFERENCES_THIRD: usize = 124;
    /// Offset of `picks_third` (`u32[2]`, little-endian). Spec §9.11.
    pub(crate) const PICKS_THIRD: usize = 132;
}

/// Byte offsets for the `assembly_center_plane` record.
///
/// Spec §9.11. Record length 52 B.
pub(crate) mod assembly_center_plane {
    /// Record length in bytes. Spec §9.11.
    pub(crate) const LEN: usize = 52;
    /// Offset of `references` (`u32[4]`, little-endian). Spec §9.11.
    pub(crate) const REFERENCES: usize = 8;
    /// Offset of `picks` (`u32[4]`, little-endian). Spec §9.11.
    pub(crate) const PICKS: usize = 24;
    /// Offset of `state` (`u32`, little-endian). Spec §9.11.
    pub(crate) const STATE: usize = 40;
}

/// Byte offsets for the `sheet_dimension_pair` record.
///
/// Spec §14.2. Record length 16 B.
pub(crate) mod sheet_dimension_pair {
    /// Offset of `height` (`f64`, little-endian). Spec §14.2.
    pub(crate) const HEIGHT: usize = 0;
    /// Offset of `width` (`f64`, little-endian). Spec §14.2.
    pub(crate) const WIDTH: usize = 8;
}

/// Byte offsets for the `sheet_name_header` record.
///
/// Spec §14.2. Record length 4 B.
pub(crate) mod sheet_name_header {
    /// Offset of `code_units` (`u32`, little-endian). Spec §14.2.
    pub(crate) const CODE_UNITS: usize = 0;
}

/// Byte offsets for the `working_sheet_reference_prefix` record.
///
/// Spec §14.2. Record length 12 B.
///
/// ```text
/// The size ends after the first reference. Further references follow.
/// ```
pub(crate) mod working_sheet_reference_prefix {
    /// Offset of `first_reference` (`u32`, little-endian). Spec §14.2.
    pub(crate) const FIRST_REFERENCE: usize = 8;
}

/// Byte offsets for the `working_sheet_group_prefix` record.
///
/// Spec §14.3. Record length 12 B.
pub(crate) mod working_sheet_group_prefix {
    /// Record length in bytes. Spec §14.3.
    pub(crate) const LEN: usize = 12;
    /// Offset of `count` (`u32`, little-endian). Spec §14.3.
    pub(crate) const COUNT: usize = 8;
}

/// Byte offsets for the `sheet_reference_end` record.
///
/// Spec §14.2. Record length 8 B.
pub(crate) mod sheet_reference_end {
    /// Offset of `form` (`u32`, little-endian). Spec §14.2.
    pub(crate) const FORM: usize = 4;
}

/// Byte offsets for the `sheet_name_locator` record.
///
/// Spec §14.2. Record length 49 B.
pub(crate) mod sheet_name_locator {
    /// Offset of `extension` (`u8`). Spec §14.2.
    pub(crate) const EXTENSION: usize = 48;
}

/// Byte offsets for the `sheet_short_dimension_prefix` record.
///
/// Spec §14.2. Record length 36 B.
pub(crate) mod sheet_short_dimension_prefix {
    /// Offset of `height` (`f64`, little-endian). Spec §14.2.
    pub(crate) const HEIGHT: usize = 20;
}

/// Byte offsets for the `sheet_long_dimension_prefix` record.
///
/// Spec §14.2. Record length 126 B.
pub(crate) mod sheet_long_dimension_prefix {
    /// Offset of `height` (`f64`, little-endian). Spec §14.2.
    pub(crate) const HEIGHT: usize = 110;
}

/// Byte offsets for the `sheet_short_name_prefix` record.
///
/// Spec §14.2. Record length 61 B.
pub(crate) mod sheet_short_name_prefix {
    /// Offset of `name_count` (`u32`, little-endian). Spec §14.2.
    pub(crate) const NAME_COUNT: usize = 57;
}

/// Byte offsets for the `sheet_long_name_prefix` record.
///
/// Spec §14.2. Record length 79 B.
pub(crate) mod sheet_long_name_prefix {
    /// Offset of `name_count` (`u32`, little-endian). Spec §14.2.
    pub(crate) const NAME_COUNT: usize = 75;
}

/// Byte offsets for the `drawing_view_header` record.
///
/// Spec §14.4. Record length 34 B.
pub(crate) mod drawing_view_header {
    /// Record length in bytes. Spec §14.4.
    #[cfg(test)]
    pub(crate) const LEN: usize = 34;
    /// Offset of `kind` (`u8`). Spec §14.4.
    pub(crate) const KIND: usize = 1;
    /// Offset of `related_kind` (`u32`, little-endian). Spec §14.4.
    pub(crate) const RELATED_KIND: usize = 9;
    /// Offset of `label_bytes` (`u32`, little-endian). Spec §14.4.
    pub(crate) const LABEL_BYTES: usize = 30;
}

/// Byte offsets for the `drawing_view_numeric` record.
///
/// Spec §14.4. Record length 104 B.
///
/// ```text
/// Offsets are relative to the numeric base after the two counted UTF-16LE strings and four unresolved bytes.
/// ```
pub(crate) mod drawing_view_numeric {
    /// Record length in bytes. Spec §14.4.
    pub(crate) const LEN: usize = 104;
    /// Offset of `diagonal_x` (`f64`, little-endian). Spec §14.4.
    pub(crate) const DIAGONAL_X: usize = 0;
    /// Offset of `diagonal_y` (`f64`, little-endian). Spec §14.4.
    pub(crate) const DIAGONAL_Y: usize = 32;
    /// Offset of `diagonal_z` (`f64`, little-endian). Spec §14.4.
    pub(crate) const DIAGONAL_Z: usize = 64;
    /// Offset of `x` (`f64`, little-endian). Spec §14.4.
    pub(crate) const X: usize = 72;
    /// Offset of `y` (`f64`, little-endian). Spec §14.4.
    pub(crate) const Y: usize = 80;
    /// Offset of `scale` (`f64`, little-endian). Spec §14.4.
    pub(crate) const SCALE: usize = 96;
}

/// Byte offsets for the `drawing_view_orientation` record.
///
/// Spec §14.4. Record length 373 B.
pub(crate) mod drawing_view_orientation {
    /// Offset of `numeric_base` (`f64`, little-endian). Spec §14.4.
    pub(crate) const NUMERIC_BASE: usize = 50;
    /// Offset of `rotation` (`f64`, little-endian). Spec §14.4.
    pub(crate) const ROTATION: usize = 365;
}

/// Byte offsets for the `occurrence_structure_head` record.
///
/// Spec §9.4. Record length 12 B.
pub(crate) mod occurrence_structure_head {
    /// Record length in bytes. Spec §9.4.
    pub(crate) const LEN: usize = 12;
    /// Offset of `detail` (`u32`, little-endian). Spec §9.4.
    pub(crate) const DETAIL: usize = 4;
    /// Offset of `object` (`u32`, little-endian). Spec §9.4.
    pub(crate) const OBJECT: usize = 8;
}

/// Byte offsets for the `occurrence_structure_placement` record.
///
/// Spec §9.4. Record length 160 B.
///
/// ```text
/// The placement block of a structure entry. It states no visibility.
/// ```
pub(crate) mod occurrence_structure_placement {
    /// Record length in bytes. Spec §9.4.
    pub(crate) const LEN: usize = 160;
}

/// Byte offsets for the `occurrence_structure_property` record.
///
/// Spec §9.4. Record length 8 B.
pub(crate) mod occurrence_structure_property {
    /// Record length in bytes. Spec §9.4.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `asm_pattern` record.
///
/// Spec §9.14. Record length 24 B.
pub(crate) mod asm_pattern {
    /// Offset of `seed` (`u32`, little-endian). Spec §9.14.
    pub(crate) const SEED: usize = 16;
    /// Offset of `layout` (`u32`, little-endian). Spec §9.14.
    pub(crate) const LAYOUT: usize = 20;
}

/// Byte offsets for the `asm_pattern_occurrence` record.
///
/// Spec §9.14. Record length 40 B.
pub(crate) mod asm_pattern_occurrence {
    /// Offset of `second_index` (`u32`, little-endian). Spec §9.14.
    pub(crate) const SECOND_INDEX: usize = 12;
    /// Offset of `first_index` (`u32`, little-endian). Spec §9.14.
    pub(crate) const FIRST_INDEX: usize = 16;
    /// Offset of `reference` (`u32`, little-endian). Spec §9.14.
    pub(crate) const REFERENCE: usize = 36;
}

/// Byte offsets for the `assembly_copy_header` record.
///
/// Spec §9.16. Record length 16 B.
pub(crate) mod assembly_copy_header {
    /// Record length in bytes. Spec §9.16.
    pub(crate) const LEN: usize = 16;
    /// Offset of `name_units` (`u32`, little-endian). Spec §9.16.
    pub(crate) const NAME_UNITS: usize = 12;
}

/// Byte offsets for the `assembly_copy_links` record.
///
/// Spec §9.16. Record length 32 B.
pub(crate) mod assembly_copy_links {
    /// Offset of `kind` (`u32`, little-endian). Spec §9.16.
    pub(crate) const KIND: usize = 0;
    /// Offset of `reference` (`u32`, little-endian). Spec §9.16.
    pub(crate) const REFERENCE: usize = 4;
    /// Offset of `plane` (`u32`, little-endian). Spec §9.16.
    pub(crate) const PLANE: usize = 8;
    /// Offset of `excluded_count` (`u32`, little-endian). Spec §9.16.
    pub(crate) const EXCLUDED_COUNT: usize = 28;
}

/// Byte offsets for the `assembly_copy_external` record.
///
/// Spec §9.16. Record length 251 B.
pub(crate) mod assembly_copy_external {
    /// Offset of `flags` (`u32`, little-endian). Spec §9.16.
    pub(crate) const FLAGS: usize = 56;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.16.
    pub(crate) const ROTATION: usize = 68;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const TRANSLATION: usize = 140;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.16.
    pub(crate) const UNIT: usize = 164;
    /// Offset of `copy_flag` (`u8`). Spec §9.16.
    pub(crate) const COPY_FLAG: usize = 172;
    /// Offset of `part_plane_kind` (`u32`, little-endian). Spec §9.16.
    pub(crate) const PART_PLANE_KIND: usize = 175;
    /// Offset of `part_plane_point` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const PART_PLANE_POINT: usize = 179;
    /// Offset of `part_plane_normal` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const PART_PLANE_NORMAL: usize = 203;
}

/// Byte offsets for the `assembly_plane_header` record.
///
/// Spec §9.16. Record length 16 B.
pub(crate) mod assembly_plane_header {
    /// Offset of `tag` (`u32`, little-endian). Spec §9.16.
    pub(crate) const TAG: usize = 8;
    /// Stated value of `tag` (`u32`). Spec §9.16.
    pub(crate) const TAG_VALUE: u32 = 0x0000_4101;
    /// Offset of `name_units` (`u32`, little-endian). Spec §9.16.
    pub(crate) const NAME_UNITS: usize = 12;
}

/// Byte offsets for the `assembly_plane_tail` record.
///
/// Spec §9.16. Record length 80 B.
pub(crate) mod assembly_plane_tail {
    /// Record length in bytes. Spec §9.16.
    pub(crate) const LEN: usize = 80;
    /// Stated value of `header` (`bytes[8]`). Spec §9.16.
    pub(crate) const HEADER_VALUE: [u8; 8] = [0x01, 0x19, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0e];
    /// Offset of `point` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const POINT: usize = 8;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const NORMAL: usize = 32;
    /// Offset of `x_axis` (`f64[3]`, little-endian). Spec §9.16.
    pub(crate) const X_AXIS: usize = 56;
}

/// Byte offsets for the `drawing_dimension_header` record.
///
/// Spec §14.5. Record length 156 B.
pub(crate) mod drawing_dimension_header {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 156;
    /// Offset of `kind` (`u16`, little-endian). Spec §14.5.
    pub(crate) const KIND: usize = 0;
    /// Offset of `text_offset_x` (`f32`, little-endian). Spec §14.5.
    pub(crate) const TEXT_OFFSET_X: usize = 63;
    /// Offset of `text_offset_y` (`f32`, little-endian). Spec §14.5.
    pub(crate) const TEXT_OFFSET_Y: usize = 67;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §14.5.
    pub(crate) const REFERENCE_COUNT: usize = 136;
    /// Offset of `member` (`u32`, little-endian). Spec §14.5.
    pub(crate) const MEMBER: usize = 140;
}

/// Byte offsets for the `drawing_dimension_reference` record.
///
/// Spec §14.5. Record length 38 B.
pub(crate) mod drawing_dimension_reference {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 38;
    /// Offset of `member` (`u32`, little-endian). Spec §14.5.
    pub(crate) const MEMBER: usize = 22;
}

/// Byte offsets for the `drawing_dimension_value` record.
///
/// Spec §14.5. Record length 97 B.
pub(crate) mod drawing_dimension_value {
    /// Record length in bytes. Spec §14.5.
    #[cfg(test)]
    pub(crate) const LEN: usize = 97;
    /// Offset of `measured` (`f64`, little-endian). Spec §14.5.
    pub(crate) const MEASURED: usize = 0;
    /// Offset of `anchor_x` (`f64`, little-endian). Spec §14.5.
    pub(crate) const ANCHOR_X: usize = 16;
    /// Offset of `anchor_y` (`f64`, little-endian). Spec §14.5.
    pub(crate) const ANCHOR_Y: usize = 24;
    /// Offset of `radial_copy` (`f64`, little-endian). Spec §14.5.
    pub(crate) const RADIAL_COPY: usize = 65;
    /// Offset of `linear_copy` (`f64`, little-endian). Spec §14.5.
    pub(crate) const LINEAR_COPY: usize = 89;
}

/// Byte offsets for the `drawing_member_association` record.
///
/// Spec §14.5. Record length 11 B.
pub(crate) mod drawing_member_association {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 11;
    /// Offset of `form` (`u8`). Spec §14.5.
    pub(crate) const FORM: usize = 5;
    /// Stated value of `form` (`u8`). Spec §14.5.
    pub(crate) const FORM_VALUE: u8 = 1;
    /// Offset of `count` (`u32`, little-endian). Spec §14.5.
    pub(crate) const COUNT: usize = 6;
}

/// Byte offsets for the `drawing_member_entry` record.
///
/// Spec §14.5. Record length 9 B.
pub(crate) mod drawing_member_entry {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 9;
    /// Offset of `member` (`u32`, little-endian). Spec §14.5.
    pub(crate) const MEMBER: usize = 0;
    /// Offset of `tag` (`u8`). Spec §14.5.
    pub(crate) const TAG: usize = 4;
    /// Stated value of `tag` (`u8`). Spec §14.5.
    pub(crate) const TAG_VALUE: u8 = 16;
    /// Offset of `target` (`u32`, little-endian). Spec §14.5.
    pub(crate) const TARGET: usize = 5;
}

/// Byte offsets for the `drawing_view_members` record.
///
/// Spec §14.5. Record length 250 B.
///
/// ```text
/// Offsets are relative to the drawing view numeric base.
/// ```
pub(crate) mod drawing_view_members {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 250;
    /// Offset of `form` (`u8`). Spec §14.5.
    pub(crate) const FORM: usize = 244;
    /// Stated value of `form` (`u8`). Spec §14.5.
    pub(crate) const FORM_VALUE: u8 = 3;
    /// Offset of `count` (`u32`, little-endian). Spec §14.5.
    pub(crate) const COUNT: usize = 245;
}

/// Byte offsets for the `drawing_edge_broker` record.
///
/// Spec §14.5. Record length 82 B.
pub(crate) mod drawing_edge_broker {
    /// Record length in bytes. Spec §14.5.
    #[cfg(test)]
    pub(crate) const LEN: usize = 82;
    /// Offset of `count` (`u32`, little-endian). Spec §14.5.
    pub(crate) const COUNT: usize = 78;
}

/// Byte offsets for the `drawing_curve_table` record.
///
/// Spec §14.6. Record length 90 B.
pub(crate) mod drawing_curve_table {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 90;
    /// Offset of `half_x` (`f64`, little-endian). Spec §14.6.
    #[cfg(test)]
    pub(crate) const HALF_X: usize = 4;
    /// Offset of `half_y` (`f64`, little-endian). Spec §14.6.
    #[cfg(test)]
    pub(crate) const HALF_Y: usize = 12;
    /// Offset of `half_z` (`f64`, little-endian). Spec §14.6.
    #[cfg(test)]
    pub(crate) const HALF_Z: usize = 20;
    /// Offset of `direction_x` (`f64`, little-endian). Spec §14.6.
    pub(crate) const DIRECTION_X: usize = 28;
    /// Offset of `direction_y` (`f64`, little-endian). Spec §14.6.
    pub(crate) const DIRECTION_Y: usize = 36;
    /// Offset of `direction_z` (`f64`, little-endian). Spec §14.6.
    pub(crate) const DIRECTION_Z: usize = 44;
    /// Offset of `x_direction_x` (`f64`, little-endian). Spec §14.6.
    pub(crate) const X_DIRECTION_X: usize = 52;
    /// Offset of `x_direction_y` (`f64`, little-endian). Spec §14.6.
    pub(crate) const X_DIRECTION_Y: usize = 60;
    /// Offset of `x_direction_z` (`f64`, little-endian). Spec §14.6.
    pub(crate) const X_DIRECTION_Z: usize = 68;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §14.6.
    pub(crate) const ENTRY_COUNT: usize = 86;
}

/// Byte offsets for the `drawing_curve_table_entry` record.
///
/// Spec §14.6. Record length 33 B.
pub(crate) mod drawing_curve_table_entry {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 33;
}

/// Byte offsets for the `drawing_curve_group_list` record.
///
/// Spec §14.6. Record length 5 B.
pub(crate) mod drawing_curve_group_list {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 5;
    /// Offset of `group_count` (`u32`, little-endian). Spec §14.6.
    pub(crate) const GROUP_COUNT: usize = 1;
}

/// Byte offsets for the `drawing_curve_group` record.
///
/// Spec §14.6. Record length 12 B.
pub(crate) mod drawing_curve_group {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 12;
    /// Offset of `marker` (`u32`, little-endian). Spec §14.6.
    pub(crate) const MARKER: usize = 4;
    /// Stated value of `marker` (`u32`). Spec §14.6.
    pub(crate) const MARKER_VALUE: u32 = 0xffff_ffff;
    /// Offset of `count` (`u32`, little-endian). Spec §14.6.
    pub(crate) const COUNT: usize = 8;
}

/// Byte offsets for the `drawing_curve_group_tail` record.
///
/// Spec §14.6. Record length 12 B.
pub(crate) mod drawing_curve_group_tail {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 12;
    /// Offset of `first` (`u32`, little-endian). Spec §14.6.
    pub(crate) const FIRST: usize = 0;
    /// Offset of `second` (`u32`, little-endian). Spec §14.6.
    pub(crate) const SECOND: usize = 4;
    /// Offset of `pair_count` (`u32`, little-endian). Spec §14.6.
    pub(crate) const PAIR_COUNT: usize = 8;
}

/// Byte offsets for the `drawing_curve_line` record.
///
/// Spec §14.6. Record length 54 B.
pub(crate) mod drawing_curve_line {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 54;
    /// Offset of `x` (`f64`, little-endian). Spec §14.6.
    pub(crate) const X: usize = 1;
    /// Offset of `y` (`f64`, little-endian). Spec §14.6.
    pub(crate) const Y: usize = 9;
    /// Offset of `dx` (`f64`, little-endian). Spec §14.6.
    pub(crate) const DX: usize = 17;
    /// Offset of `dy` (`f64`, little-endian). Spec §14.6.
    pub(crate) const DY: usize = 25;
    /// Offset of `parameter_start` (`f64`, little-endian). Spec §14.6.
    pub(crate) const PARAMETER_START: usize = 33;
    /// Offset of `parameter_end` (`f64`, little-endian). Spec §14.6.
    pub(crate) const PARAMETER_END: usize = 41;
    /// Offset of `flag` (`u8`). Spec §14.6.
    #[cfg(test)]
    pub(crate) const FLAG: usize = 49;
    /// Offset of `edge` (`u32`, little-endian). Spec §14.6.
    #[cfg(test)]
    pub(crate) const EDGE: usize = 50;
}

/// Byte offsets for the `drawing_curve_circle` record.
///
/// Spec §14.6. Record length 47 B.
pub(crate) mod drawing_curve_circle {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 47;
    /// Offset of `radius` (`f64`, little-endian). Spec §14.6.
    pub(crate) const RADIUS: usize = 17;
}

/// Byte offsets for the `drawing_curve_link` record.
///
/// Spec §14.6. Record length 311 B.
pub(crate) mod drawing_curve_link {
    /// Record length in bytes. Spec §14.6.
    #[cfg(test)]
    pub(crate) const LEN: usize = 311;
    /// Offset of `table` (`u32`, little-endian). Spec §14.6.
    pub(crate) const TABLE: usize = 307;
}

/// Byte offsets for the `drawing_conic_header` record.
///
/// Spec §14.6. Record length 43 B.
pub(crate) mod drawing_conic_header {
    /// Offset of `rotation` (`f64`, little-endian). Spec §14.6.
    pub(crate) const ROTATION: usize = 25;
    /// Offset of `ratio` (`f64`, little-endian). Spec §14.6.
    pub(crate) const RATIO: usize = 33;
    /// Offset of `flag` (`u8`). Spec §14.6.
    pub(crate) const FLAG: usize = 41;
    /// Offset of `form` (`u8`). Spec §14.6.
    pub(crate) const FORM: usize = 42;
}

/// Byte offsets for the `drawing_arc` record.
///
/// Spec §14.6. Record length 63 B.
pub(crate) mod drawing_arc {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 63;
    /// Offset of `start` (`f64`, little-endian). Spec §14.6.
    pub(crate) const START: usize = 42;
    /// Offset of `end` (`f64`, little-endian). Spec §14.6.
    pub(crate) const END: usize = 50;
}

/// Byte offsets for the `drawing_spline_header` record.
///
/// Spec §14.6. Record length 5 B.
pub(crate) mod drawing_spline_header {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 5;
    /// Offset of `count` (`u32`, little-endian). Spec §14.6.
    pub(crate) const COUNT: usize = 1;
}

/// Byte offsets for the `drawing_spline_tail` record.
///
/// Spec §14.6. Record length 18 B.
pub(crate) mod drawing_spline_tail {
    /// Record length in bytes. Spec §14.6.
    pub(crate) const LEN: usize = 18;
    /// Offset of `order` (`u8`). Spec §14.6.
    pub(crate) const ORDER: usize = 9;
    /// Offset of `polynomial` (`u8`). Spec §14.6.
    pub(crate) const POLYNOMIAL: usize = 10;
    /// Offset of `closed` (`u8`). Spec §14.6.
    pub(crate) const CLOSED: usize = 12;
}

/// Byte offsets for the `multi_profile_slots` record.
///
/// Spec §6.1. Record length 160 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod multi_profile_slots {
    /// Offset of `profile_side` (`u32`, little-endian). Spec §6.1.
    pub(crate) const PROFILE_SIDE: usize = 156;
}

/// Byte offsets for the `cutout_target_slot` record.
///
/// Spec §6.1. Record length 472 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod cutout_target_slot {
    /// Offset of `target` (`u32`, little-endian). Spec §6.1.
    pub(crate) const TARGET: usize = 468;
}

/// Byte offsets for the `reference_plane_construction` record.
///
/// Spec §8.2. Record length 526 B.
pub(crate) mod reference_plane_construction {
    /// Offset of `kind` (`u32`, little-endian). Spec §8.2.
    pub(crate) const KIND: usize = 438;
    /// Offset of `first_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const FIRST_PARENT: usize = 466;
    /// Offset of `second_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SECOND_PARENT: usize = 494;
    /// Offset of `third_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const THIRD_PARENT: usize = 522;
}

/// Byte offsets for the `bsp_curve_2d` record.
///
/// Spec §5.2. Record length 42 B.
pub(crate) mod bsp_curve_2d {
    /// Offset of `body` (`bytes[32]`). Spec §5.2.
    pub(crate) const BODY: usize = 10;
}

/// Byte offsets for the `spline_body_2d` record.
///
/// Spec §5.2. Record length 32 B.
///
/// ```text
/// Offsets start at the spline body. The poles, one byte, the knot count, the multiplicities and the knots follow from `first_pole_x`.
/// ```
pub(crate) mod spline_body_2d {
    /// Offset of `pole_count` (`u32`, little-endian). Spec §5.2.
    pub(crate) const POLE_COUNT: usize = 8;
    /// Offset of `first_pole_x` (`f64`, little-endian). Spec §5.2.
    pub(crate) const FIRST_POLE_X: usize = 16;
}

/// Byte offsets for the `part_copy` record.
///
/// Spec §6.6. Record length 520 B.
///
/// ```text
/// Offsets start after the counted function name and its zero byte.
/// ```
pub(crate) mod part_copy {
    /// Offset of `source` (`u32`, little-endian). Spec §6.6.
    pub(crate) const SOURCE: usize = 68;
    /// Offset of `double_1` (`u32`, little-endian). Spec §6.6.
    pub(crate) const DOUBLE_1: usize = 96;
    /// Offset of `double_2` (`u32`, little-endian). Spec §6.6.
    pub(crate) const DOUBLE_2: usize = 124;
    /// Offset of `double_3` (`u32`, little-endian). Spec §6.6.
    pub(crate) const DOUBLE_3: usize = 152;
    /// Offset of `optional_plane` (`u32`, little-endian). Spec §6.6.
    pub(crate) const OPTIONAL_PLANE: usize = 180;
    /// Offset of `double_4` (`u32`, little-endian). Spec §6.6.
    pub(crate) const DOUBLE_4: usize = 208;
    /// Offset of `second_source` (`u32`, little-endian). Spec §6.6.
    #[cfg(test)]
    pub(crate) const SECOND_SOURCE: usize = 516;
}

/// Byte offsets for the `part_reference` record.
///
/// Spec §6.6. Record length 32 B.
pub(crate) mod part_reference {
    /// Offset of `site` (`u32`, little-endian). Spec §6.6.
    pub(crate) const SITE: usize = 28;
}

/// Byte offsets for the `fast_mirror_slots` record.
///
/// Spec §8.2. Record length 72 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte.
/// ```
pub(crate) mod fast_mirror_slots {
    /// Offset of `plane` (`u32`, little-endian). Spec §8.2.
    pub(crate) const PLANE: usize = 68;
}

/// Byte offsets for the `fast_mirror_seed_list` record.
///
/// Spec §8.1. Record length 104 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte. Entries repeat at stride 20.
/// ```
pub(crate) mod fast_mirror_seed_list {
    /// Offset of `tag` (`u32`, little-endian). Spec §8.1.
    pub(crate) const TAG: usize = 88;
    /// Stated value of `tag` (`u32`). Spec §8.1.
    pub(crate) const TAG_VALUE: u32 = 0x8000_0010;
    /// Offset of `count` (`u32`, little-endian). Spec §8.1.
    pub(crate) const COUNT: usize = 92;
    /// Offset of `mark` (`u32`, little-endian). Spec §8.1.
    pub(crate) const MARK: usize = 96;
    /// Offset of `first_seed` (`u32`, little-endian). Spec §8.1.
    pub(crate) const FIRST_SEED: usize = 100;
}

/// Byte offsets for the `fast_pattern_seed_list` record.
///
/// Spec §8.1. Record length 132 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte. Entries repeat at stride 20.
/// ```
pub(crate) mod fast_pattern_seed_list {
    /// Offset of `tag` (`u32`, little-endian). Spec §8.1.
    pub(crate) const TAG: usize = 116;
    /// Stated value of `tag` (`u32`). Spec §8.1.
    pub(crate) const TAG_VALUE: u32 = 0x8000_0010;
    /// Offset of `count` (`u32`, little-endian). Spec §8.1.
    pub(crate) const COUNT: usize = 120;
    /// Offset of `mark` (`u32`, little-endian). Spec §8.1.
    pub(crate) const MARK: usize = 124;
    /// Offset of `first_seed` (`u32`, little-endian). Spec §8.1.
    pub(crate) const FIRST_SEED: usize = 128;
}

/// Byte offsets for the `construction_extrude_slots` record.
///
/// Spec §12.1. Record length 412 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte.
/// ```
pub(crate) mod construction_extrude_slots {
    /// Offset of `profile` (`u32`, little-endian). Spec §12.1.
    pub(crate) const PROFILE: usize = 72;
    /// Offset of `kind` (`u32`, little-endian). Spec §12.1.
    pub(crate) const KIND: usize = 100;
    /// Offset of `side` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SIDE: usize = 128;
    /// Offset of `depth` (`u32`, little-endian). Spec §12.1.
    pub(crate) const DEPTH: usize = 156;
    /// Offset of `second_kind` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SECOND_KIND: usize = 352;
    /// Offset of `second_side` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SECOND_SIDE: usize = 380;
    /// Offset of `second_depth` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SECOND_DEPTH: usize = 408;
}

/// Byte offsets for the `construction_loft_slots` record.
///
/// Spec §12.1. Record length 420 B.
///
/// ```text
/// Offsets are relative to the end of the function name, plus 20 bytes for each section.
/// ```
pub(crate) mod construction_loft_slots {
    /// Offset of `first_end` (`u32`, little-endian). Spec §12.1.
    pub(crate) const FIRST_END: usize = 112;
    /// Offset of `last_end` (`u32`, little-endian). Spec §12.1.
    pub(crate) const LAST_END: usize = 140;
    /// Offset of `first_value` (`u32`, little-endian). Spec §12.1.
    pub(crate) const FIRST_VALUE: usize = 168;
    /// Offset of `last_value` (`u32`, little-endian). Spec §12.1.
    pub(crate) const LAST_VALUE: usize = 236;
    /// Offset of `part` (`u32`, little-endian). Spec §12.1.
    pub(crate) const PART: usize = 416;
}

/// Byte offsets for the `construction_intersection_slots` record.
///
/// Spec §12.1. Record length 100 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte.
/// ```
pub(crate) mod construction_intersection_slots {
    /// Offset of `first` (`u32`, little-endian). Spec §12.1.
    pub(crate) const FIRST: usize = 68;
    /// Offset of `second` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SECOND: usize = 96;
}

/// Byte offsets for the `all_faces_proxy` record.
///
/// Spec §12.1. Record length 26 B.
///
/// ```text
/// Offsets start after the counted name `JMGetAllFacesOfFeature`, including its zero byte.
/// ```
pub(crate) mod all_faces_proxy {
    /// Offset of `feature` (`u32`, little-endian). Spec §12.1.
    pub(crate) const FEATURE: usize = 22;
}

/// Byte offsets for the `smooth_edge_proxy` record.
///
/// Spec §5.3. Record length 10 B.
///
/// ```text
/// Offsets start after the counted name `JMGetSmoothEdgeSeq`, including its zero byte.
/// ```
pub(crate) mod smooth_edge_proxy {
    /// Offset of `feature` (`u32`, little-endian). Spec §5.3.
    pub(crate) const FEATURE: usize = 6;
}

/// Byte offsets for the `construction_offset_slots` record.
///
/// Spec §12.1. Record length 128 B.
///
/// ```text
/// Offsets start after the function name, including its zero byte.
/// ```
pub(crate) mod construction_offset_slots {
    /// Offset of `source` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SOURCE: usize = 40;
    /// Offset of `faces` (`u32`, little-endian). Spec §12.1.
    pub(crate) const FACES: usize = 68;
    /// Offset of `side` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SIDE: usize = 96;
    /// Offset of `distance` (`u32`, little-endian). Spec §12.1.
    pub(crate) const DISTANCE: usize = 124;
}

/// Byte offsets for the `key_point_extent` record.
///
/// Spec §6.2. Record length 360 B.
pub(crate) mod key_point_extent {
    /// Offset of `vertex` (`u32`, little-endian). Spec §6.2.
    pub(crate) const VERTEX: usize = 200;
}

/// Byte offsets for the `between_planes_slots` record.
///
/// Spec §6.2. Record length 300 B.
pub(crate) mod between_planes_slots {
    /// Offset of `end_face` (`u32`, little-endian). Spec §6.2.
    pub(crate) const END_FACE: usize = 240;
    /// Offset of `start_plane` (`u32`, little-endian). Spec §6.2.
    pub(crate) const START_PLANE: usize = 268;
    /// Offset of `end_plane` (`u32`, little-endian). Spec §6.2.
    pub(crate) const END_PLANE: usize = 296;
}

/// Byte offsets for the `sweep_profile_lists` record.
///
/// Spec §5.3. Record length 64 B.
pub(crate) mod sweep_profile_lists {
    /// Offset of `first_header` (`u32`, little-endian). Spec §5.3.
    pub(crate) const FIRST_HEADER: usize = 60;
}

/// Byte offsets for the `sweep_list_header` record.
///
/// Spec §5.3. Record length 12 B.
pub(crate) mod sweep_list_header {
    /// Record length in bytes. Spec §5.3.
    pub(crate) const LEN: usize = 12;
    /// Stated value of `opening` (`u32`). Spec §5.3.
    pub(crate) const OPENING_VALUE: u32 = 0x8000_0010;
    /// Offset of `count` (`u32`, little-endian). Spec §5.3.
    pub(crate) const COUNT: usize = 4;
    /// Offset of `closing` (`u32`, little-endian). Spec §5.3.
    pub(crate) const CLOSING: usize = 8;
    /// Stated value of `closing` (`u32`). Spec §5.3.
    pub(crate) const CLOSING_VALUE: u32 = 0x8000_0000;
}

/// Byte offsets for the `sweep_list_entry` record.
///
/// Spec §5.3. Record length 20 B.
pub(crate) mod sweep_list_entry {
    /// Record length in bytes. Spec §5.3.
    pub(crate) const LEN: usize = 20;
    /// Offset of `profile` (`u32`, little-endian). Spec §5.3.
    pub(crate) const PROFILE: usize = 0;
}

/// Byte offsets for the `sweep_scale` record.
///
/// Spec §5.3. Record length 632 B.
pub(crate) mod sweep_scale {
    /// Offset of `start` (`u32`, little-endian). Spec §5.3.
    pub(crate) const START: usize = 600;
    /// Offset of `end` (`u32`, little-endian). Spec §5.3.
    pub(crate) const END: usize = 628;
}

/// Byte offsets for the `drawing_preference_value` record.
///
/// Spec §14.4. Record length 16 B.
pub(crate) mod drawing_preference_value {
    /// Record length in bytes. Spec §14.4.
    pub(crate) const LEN: usize = 16;
    /// Offset of `kind` (`u32`, little-endian). Spec §14.4.
    pub(crate) const KIND: usize = 8;
    /// Offset of `value` (`u32`, little-endian). Spec §14.4.
    pub(crate) const VALUE: usize = 12;
}

/// Byte offsets for the `drawing_typed_relation` record.
///
/// Spec §14.4. Record length 28 B.
pub(crate) mod drawing_typed_relation {
    /// Record length in bytes. Spec §14.4.
    pub(crate) const LEN: usize = 28;
    /// Offset of `source` (`u32`, little-endian). Spec §14.4.
    pub(crate) const SOURCE: usize = 16;
    /// Offset of `target` (`u32`, little-endian). Spec §14.4.
    pub(crate) const TARGET: usize = 20;
}

/// Byte offsets for the `drawing_model_occurrence` record.
///
/// Spec §14.4. Record length 20 B.
pub(crate) mod drawing_model_occurrence {
    /// Record length in bytes. Spec §14.4.
    #[cfg(test)]
    pub(crate) const LEN: usize = 20;
    /// Offset of `site` (`u32`, little-endian). Spec §14.4.
    pub(crate) const SITE: usize = 16;
}

/// Byte offsets for the `drawing_dimension_legacy_header` record.
///
/// Spec §14.5. Record length 136 B.
pub(crate) mod drawing_dimension_legacy_header {
    /// Record length in bytes. Spec §14.5.
    pub(crate) const LEN: usize = 136;
}

/// Byte offsets for the `drawing_dimension_legacy_end` record.
///
/// Spec §14.5. Record length 117 B.
pub(crate) mod drawing_dimension_legacy_end {
    /// Offset of `x` (`f64`, little-endian). Spec §14.5.
    pub(crate) const X: usize = 101;
    /// Offset of `y` (`f64`, little-endian). Spec §14.5.
    pub(crate) const Y: usize = 109;
}

/// Byte offsets for the `drawing_note_text` record.
///
/// Spec §14.7. Record length 28 B.
pub(crate) mod drawing_note_text {
    /// Offset of `x` (`f64`, little-endian). Spec §14.7.
    pub(crate) const X: usize = 8;
    /// Offset of `y` (`f64`, little-endian). Spec §14.7.
    pub(crate) const Y: usize = 16;
    /// Offset of `count` (`u32`, little-endian). Spec §14.7.
    pub(crate) const COUNT: usize = 24;
}

/// Byte offsets for the `drawing_balloon_text` record.
///
/// Spec §14.7. Record length 67 B.
pub(crate) mod drawing_balloon_text {
    /// Record length in bytes. Spec §14.7.
    pub(crate) const LEN: usize = 67;
    /// Offset of `count` (`u16`, little-endian). Spec §14.7.
    pub(crate) const COUNT: usize = 65;
}

/// Byte offsets for the `drawing_background_wrapper` record.
///
/// Spec §14.7. Record length 12 B.
pub(crate) mod drawing_background_wrapper {
    /// Offset of `sheet` (`u32`, little-endian). Spec §14.7.
    pub(crate) const SHEET: usize = 8;
}

/// Byte offsets for the `old_constraints_collection` record.
///
/// Spec §9.5. Record length 24 B.
pub(crate) mod old_constraints_collection {
    /// Record length in bytes. Spec §9.5.
    pub(crate) const LEN: usize = 24;
}

/// Byte offsets for the `old_constraint_entry` record.
///
/// Spec §9.5. Record length 8 B.
pub(crate) mod old_constraint_entry {
    /// Record length in bytes. Spec §9.5.
    pub(crate) const LEN: usize = 8;
    /// Offset of `object` (`u32`, little-endian). Spec §9.5.
    pub(crate) const OBJECT: usize = 0;
    /// Offset of `control` (`u32`, little-endian). Spec §9.5.
    pub(crate) const CONTROL: usize = 4;
}

/// Byte offsets for the `scale_body` record.
///
/// Spec §7.7. Record length 260 B.
pub(crate) mod scale_body {
    /// Record length in bytes. Spec §7.7.
    #[cfg(test)]
    pub(crate) const LEN: usize = 260;
    /// Offset of `body` (`u32`, little-endian). Spec §7.7.
    pub(crate) const BODY: usize = 72;
    /// Offset of `origin` (`u32`, little-endian). Spec §7.7.
    pub(crate) const ORIGIN: usize = 100;
    /// Offset of `sx` (`u32`, little-endian). Spec §7.7.
    pub(crate) const SX: usize = 160;
    /// Offset of `sy` (`u32`, little-endian). Spec §7.7.
    pub(crate) const SY: usize = 180;
    /// Offset of `sz` (`u32`, little-endian). Spec §7.7.
    pub(crate) const SZ: usize = 200;
}

/// Byte offsets for the `scale_body_proxy` record.
///
/// Spec §7.7. Record length 25 B.
pub(crate) mod scale_body_proxy {
    /// Offset of `key` (`u32`, little-endian). Spec §7.7.
    pub(crate) const KEY: usize = 21;
}

/// Byte offsets for the `scale_vertex_proxy` record.
///
/// Spec §7.7. Record length 160 B.
pub(crate) mod scale_vertex_proxy {
    /// Offset of `point` (`f64[3]`, little-endian). Spec §7.7.
    pub(crate) const POINT: usize = 136;
}

/// Byte offsets for the `variable_table_header` record.
///
/// Spec §15.1. Record length 8 B.
pub(crate) mod variable_table_header {
    /// Record length in bytes. Spec §15.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `count` (`u32`, little-endian). Spec §15.1.
    pub(crate) const COUNT: usize = 0;
    /// Offset of `version` (`u32`, little-endian). Spec §15.1.
    pub(crate) const VERSION: usize = 4;
    /// Stated value of `version` (`u32`). Spec §15.1.
    pub(crate) const VERSION_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `variable_record` record.
///
/// Spec §15.1. Record length 24 B.
pub(crate) mod variable_record {
    /// Record length in bytes. Spec §15.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `key` (`u32`, little-endian). Spec §15.1.
    pub(crate) const KEY: usize = 0;
    /// Offset of `object` (`u32`, little-endian). Spec §15.1.
    pub(crate) const OBJECT: usize = 8;
    /// Offset of `unit` (`u16`, little-endian). Spec §15.1.
    pub(crate) const UNIT: usize = 12;
    /// Offset of `reserved` (`u16`, little-endian). Spec §15.1.
    pub(crate) const RESERVED: usize = 14;
    /// Stated value of `reserved` (`u16`). Spec §15.1.
    pub(crate) const RESERVED_VALUE: u16 = 0x0000;
    /// Offset of `value` (`f64`, little-endian). Spec §15.1.
    pub(crate) const VALUE: usize = 16;
}

/// Byte offsets for the `standard_relation` record.
///
/// Spec §15.3. Record length 161 B.
pub(crate) mod standard_relation {
    /// Record length in bytes. Spec §15.3.
    pub(crate) const LEN: usize = 161;
    /// Offset of `own_object` (`u32`, little-endian). Spec §15.3.
    pub(crate) const OWN_OBJECT: usize = 99;
    /// Offset of `variable_object` (`u32`, little-endian). Spec §15.3.
    pub(crate) const VARIABLE_OBJECT: usize = 127;
}

/// Byte offsets for the `flange_slots` record.
///
/// Spec §15.3. Record length 892 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod flange_slots {
    /// Offset of `edge` (`u32`, little-endian). Spec §15.3.
    pub(crate) const EDGE: usize = 72;
    /// Offset of `length` (`u32`, little-endian). Spec §15.3.
    pub(crate) const LENGTH: usize = 100;
    /// Offset of `angle` (`u32`, little-endian). Spec §15.3.
    pub(crate) const ANGLE: usize = 128;
    /// Offset of `extent` (`u32`, little-endian). Spec §15.3.
    pub(crate) const EXTENT: usize = 184;
    /// Offset of `material_side` (`u32`, little-endian). Spec §15.3.
    pub(crate) const MATERIAL_SIDE: usize = 212;
    /// Offset of `side` (`u32`, little-endian). Spec §15.3.
    pub(crate) const SIDE: usize = 240;
    /// Offset of `dimension_side` (`u32`, little-endian). Spec §15.3.
    pub(crate) const DIMENSION_SIDE: usize = 268;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.3.
    pub(crate) const RADIUS: usize = 296;
    /// Offset of `neutral_factor` (`u32`, little-endian). Spec §15.3.
    pub(crate) const NEUTRAL_FACTOR: usize = 324;
    /// Offset of `relief_width` (`u32`, little-endian). Spec §15.3.
    pub(crate) const RELIEF_WIDTH: usize = 380;
    /// Offset of `relief_length` (`u32`, little-endian). Spec §15.3.
    pub(crate) const RELIEF_LENGTH: usize = 408;
    /// Offset of `relief_extension` (`u32`, little-endian). Spec §15.3.
    pub(crate) const RELIEF_EXTENSION: usize = 440;
    /// Offset of `option_mask` (`u32`, little-endian). Spec §15.3.
    pub(crate) const OPTION_MASK: usize = 460;
    /// Offset of `partial_width` (`u32`, little-endian). Spec §15.3.
    pub(crate) const PARTIAL_WIDTH: usize = 492;
    /// Offset of `relief_type` (`u32`, little-endian). Spec §15.3.
    pub(crate) const RELIEF_TYPE: usize = 496;
    /// Offset of `width` (`u32`, little-endian). Spec §15.3.
    pub(crate) const WIDTH: usize = 512;
    /// Offset of `corner_relief` (`u32`, little-endian). Spec §15.3.
    pub(crate) const CORNER_RELIEF: usize = 524;
    /// Offset of `bend_method` (`u32`, little-endian). Spec §15.3.
    pub(crate) const BEND_METHOD: usize = 832;
    /// Offset of `bend_deduction` (`u32`, little-endian). Spec §15.3.
    pub(crate) const BEND_DEDUCTION: usize = 860;
    /// Offset of `bend_allowance` (`u32`, little-endian). Spec §15.3.
    pub(crate) const BEND_ALLOWANCE: usize = 888;
}

/// Byte offsets for the `flange_centred_extension` record.
///
/// Spec §15.3. Record length 24 B.
///
/// ```text
/// Bytes that a centred partial width inserts before the slot at offset 492.
/// ```
pub(crate) mod flange_centred_extension {
    /// Record length in bytes. Spec §15.3.
    pub(crate) const LEN: usize = 24;
}

/// Byte offsets for the `flange_offset_extension` record.
///
/// Spec §15.3. Record length 44 B.
///
/// ```text
/// Bytes that an offset and a width insert before the slots from offset 492 on.
/// ```
pub(crate) mod flange_offset_extension {
    /// Record length in bytes. Spec §15.3.
    pub(crate) const LEN: usize = 44;
}

/// Byte offsets for the `hem_slots` record.
///
/// Spec §15.4. Record length 324 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod hem_slots {
    /// Offset of `edge` (`u32`, little-endian). Spec §15.4.
    pub(crate) const EDGE: usize = 68;
    /// Offset of `form` (`u32`, little-endian). Spec §15.4.
    pub(crate) const FORM: usize = 96;
    /// Offset of `side` (`u32`, little-endian). Spec §15.4.
    pub(crate) const SIDE: usize = 124;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.4.
    pub(crate) const RADIUS: usize = 208;
    /// Offset of `straight` (`u32`, little-endian). Spec §15.4.
    pub(crate) const STRAIGHT: usize = 236;
    /// Offset of `second_radius` (`u32`, little-endian). Spec §15.4.
    pub(crate) const SECOND_RADIUS: usize = 264;
    /// Offset of `second_length` (`u32`, little-endian). Spec §15.4.
    pub(crate) const SECOND_LENGTH: usize = 292;
    /// Offset of `sweep` (`u32`, little-endian). Spec §15.4.
    pub(crate) const SWEEP: usize = 320;
}

/// Byte offsets for the `contour_slots` record.
///
/// Spec §15.5. Record length 688 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod contour_slots {
    /// Offset of `profile` (`u32`, little-endian). Spec §15.5.
    pub(crate) const PROFILE: usize = 68;
    /// Offset of `thickness` (`u32`, little-endian). Spec §15.5.
    pub(crate) const THICKNESS: usize = 96;
    /// Offset of `thickness_side` (`u32`, little-endian). Spec §15.5.
    pub(crate) const THICKNESS_SIDE: usize = 124;
    /// Offset of `kind` (`u32`, little-endian). Spec §15.5.
    pub(crate) const KIND: usize = 152;
    /// Offset of `projection_side` (`u32`, little-endian). Spec §15.5.
    pub(crate) const PROJECTION_SIDE: usize = 180;
    /// Offset of `width` (`u32`, little-endian). Spec §15.5.
    pub(crate) const WIDTH: usize = 208;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.5.
    pub(crate) const RADIUS: usize = 236;
    /// Offset of `neutral_factor` (`u32`, little-endian). Spec §15.5.
    pub(crate) const NEUTRAL_FACTOR: usize = 264;
    /// Offset of `first_code` (`u32`, little-endian). Spec §15.5.
    pub(crate) const FIRST_CODE: usize = 292;
    /// Offset of `miter_position` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_POSITION: usize = 320;
    /// Offset of `miter_type_1` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_TYPE_1: usize = 348;
    /// Offset of `miter_type_2` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_TYPE_2: usize = 376;
    /// Offset of `miter_side_1` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_SIDE_1: usize = 404;
    /// Offset of `miter_side_2` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_SIDE_2: usize = 432;
    /// Offset of `miter_value_kind_1` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_VALUE_KIND_1: usize = 460;
    /// Offset of `miter_value_kind_2` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_VALUE_KIND_2: usize = 488;
    /// Offset of `miter_angle_1` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_ANGLE_1: usize = 516;
    /// Offset of `miter_angle_2` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_ANGLE_2: usize = 544;
    /// Offset of `miter_cut_type` (`u32`, little-endian). Spec §15.5.
    pub(crate) const MITER_CUT_TYPE: usize = 572;
    /// Offset of `bend_method` (`u32`, little-endian). Spec §15.5.
    pub(crate) const BEND_METHOD: usize = 628;
    /// Offset of `bend_deduction` (`u32`, little-endian). Spec §15.5.
    pub(crate) const BEND_DEDUCTION: usize = 656;
    /// Offset of `bend_allowance` (`u32`, little-endian). Spec §15.5.
    pub(crate) const BEND_ALLOWANCE: usize = 684;
}

/// Byte offsets for the `unfold_slots` record.
///
/// Spec §15.6. Record length 100 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod unfold_slots {
    /// Offset of `fixed` (`u32`, little-endian). Spec §15.6.
    pub(crate) const FIXED: usize = 68;
    /// Offset of `bends` (`u32`, little-endian). Spec §15.6.
    pub(crate) const BENDS: usize = 96;
}

/// Byte offsets for the `lofted_flange_slots` record.
///
/// Spec §15.8. Record length 228 B.
///
/// ```text
/// Offsets are relative to the end of the function name, plus 20 bytes for each section.
/// ```
pub(crate) mod lofted_flange_slots {
    /// Offset of `thickness` (`u32`, little-endian). Spec §15.8.
    pub(crate) const THICKNESS: usize = 112;
    /// Offset of `thickness_side` (`u32`, little-endian). Spec §15.8.
    pub(crate) const THICKNESS_SIDE: usize = 140;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.8.
    pub(crate) const RADIUS: usize = 168;
    /// Offset of `neutral_factor` (`u32`, little-endian). Spec §15.8.
    pub(crate) const NEUTRAL_FACTOR: usize = 196;
    /// Offset of `option_code` (`u32`, little-endian). Spec §15.8.
    pub(crate) const OPTION_CODE: usize = 224;
}

/// Byte offsets for the `refold_slots` record.
///
/// Spec §15.6. Record length 72 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod refold_slots {
    /// Offset of `bends` (`u32`, little-endian). Spec §15.6.
    pub(crate) const BENDS: usize = 68;
}

/// Byte offsets for the `bend_proxy` record.
///
/// Spec §15.6. Record length 1410 B.
///
/// ```text
/// The proxy of one selected bend.
/// ```
pub(crate) mod bend_proxy {
    /// Record length in bytes. Spec §15.6.
    pub(crate) const LEN: usize = 1410;
    /// Offset of `number` (`u32`, little-endian). Spec §15.6.
    pub(crate) const NUMBER: usize = 90;
    /// Offset of `first_group` (`bytes[334]`). Spec §15.6.
    pub(crate) const FIRST_GROUP: usize = 237;
    /// Offset of `second_group` (`bytes[334]`). Spec §15.6.
    pub(crate) const SECOND_GROUP: usize = 695;
}

/// Byte offsets for the `bend_group_marker` record.
///
/// Spec §15.6. Record length 10 B.
///
/// ```text
/// The edge records follow the marker.
/// ```
pub(crate) mod bend_group_marker {
    /// Record length in bytes. Spec §15.6.
    pub(crate) const LEN: usize = 10;
    /// Stated value of `opening` (`u32`). Spec §15.6.
    pub(crate) const OPENING_VALUE: u32 = 0x0000_0001;
    /// Offset of `count` (`u32`, little-endian). Spec §15.6.
    pub(crate) const COUNT: usize = 4;
    /// Offset of `closing` (`u16`, little-endian). Spec §15.6.
    pub(crate) const CLOSING: usize = 8;
    /// Stated value of `closing` (`u16`). Spec §15.6.
    pub(crate) const CLOSING_VALUE: u16 = 0x0002;
}

/// Byte offsets for the `bend_line` record.
///
/// Spec §15.6. Record length 65 B.
///
/// ```text
/// Offsets are relative to the kind byte.
/// ```
pub(crate) mod bend_line {
    /// Record length in bytes. Spec §15.6.
    pub(crate) const LEN: usize = 65;
    /// Stated value of `kind` (`u8`). Spec §15.6.
    pub(crate) const KIND_VALUE: u8 = 3;
    /// Offset of `length` (`f64`, little-endian). Spec §15.6.
    pub(crate) const LENGTH: usize = 57;
}

/// Byte offsets for the `bend_arc` record.
///
/// Spec §15.6. Record length 97 B.
///
/// ```text
/// Offsets are relative to the kind byte. Topology proxy geometry in section 7.6 uses the same vector offsets, the arc start-angle and end-angle offsets, and an 85-byte circular edge record ending with a u32 0 at offset 81.
/// ```
pub(crate) mod bend_arc {
    /// Record length in bytes. Spec §15.6.
    pub(crate) const LEN: usize = 97;
    /// Stated value of `kind` (`u8`). Spec §15.6.
    pub(crate) const KIND_VALUE: u8 = 16;
    /// Offset of `center` (`f64[3]`, little-endian). Spec §15.6.
    pub(crate) const CENTER: usize = 1;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §15.6.
    pub(crate) const NORMAL: usize = 25;
    /// Offset of `radius_vector` (`f64[3]`, little-endian). Spec §15.6.
    pub(crate) const RADIUS_VECTOR: usize = 49;
    /// Offset of `one` (`f64`, little-endian). Spec §15.6.
    pub(crate) const ONE: usize = 73;
    /// Offset of `start_angle` (`f64`, little-endian). Spec §15.6.
    pub(crate) const START_ANGLE: usize = 81;
    /// Offset of `end_angle` (`f64`, little-endian). Spec §15.6.
    pub(crate) const END_ANGLE: usize = 89;
}

/// Byte offsets for the `corner_slots` record.
///
/// Spec §15.7. Record length 424 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod corner_slots {
    /// Offset of `corner` (`u32`, little-endian). Spec §15.7.
    pub(crate) const CORNER: usize = 68;
    /// Offset of `closure` (`u32`, little-endian). Spec §15.7.
    pub(crate) const CLOSURE: usize = 124;
    /// Offset of `relief` (`u32`, little-endian). Spec §15.7.
    pub(crate) const RELIEF: usize = 152;
    /// Offset of `size` (`u32`, little-endian). Spec §15.7.
    pub(crate) const SIZE: usize = 180;
    /// Offset of `gap` (`u32`, little-endian). Spec §15.7.
    pub(crate) const GAP: usize = 244;
    /// Offset of `overlap` (`u32`, little-endian). Spec §15.7.
    pub(crate) const OVERLAP: usize = 272;
    /// Offset of `offset` (`u32`, little-endian). Spec §15.7.
    pub(crate) const OFFSET: usize = 364;
    /// Offset of `angle` (`u32`, little-endian). Spec §15.7.
    pub(crate) const ANGLE: usize = 392;
    /// Offset of `side` (`u32`, little-endian). Spec §15.7.
    pub(crate) const SIDE: usize = 420;
}

/// Byte offsets for the `helix_options` record.
///
/// Spec §6.5. Record length 720 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod helix_options {
    /// Offset of `axis` (`u32`, little-endian). Spec §6.5.
    pub(crate) const AXIS: usize = 68;
    /// Offset of `start_end` (`u32`, little-endian). Spec §6.5.
    pub(crate) const START_END: usize = 96;
    /// Offset of `profile` (`u32`, little-endian). Spec §6.5.
    pub(crate) const PROFILE: usize = 128;
    /// Offset of `extent_kind` (`u32`, little-endian). Spec §6.5.
    pub(crate) const EXTENT_KIND: usize = 156;
    /// Offset of `height` (`u32`, little-endian). Spec §6.5.
    pub(crate) const HEIGHT: usize = 184;
    /// Offset of `pitch` (`u32`, little-endian). Spec §6.5.
    pub(crate) const PITCH: usize = 212;
    /// Offset of `turns` (`u32`, little-endian). Spec §6.5.
    pub(crate) const TURNS: usize = 240;
    /// Offset of `hand` (`u32`, little-endian). Spec §6.5.
    pub(crate) const HAND: usize = 268;
    /// Offset of `first_limit` (`u32`, little-endian). Spec §6.5.
    pub(crate) const FIRST_LIMIT: usize = 296;
    /// Offset of `second_limit` (`u32`, little-endian). Spec §6.5.
    pub(crate) const SECOND_LIMIT: usize = 324;
    /// Offset of `taper_angle` (`u32`, little-endian). Spec §6.5.
    pub(crate) const TAPER_ANGLE: usize = 352;
    /// Offset of `taper_side` (`u32`, little-endian). Spec §6.5.
    pub(crate) const TAPER_SIDE: usize = 380;
    /// Offset of `end_pitch` (`u32`, little-endian). Spec §6.5.
    pub(crate) const END_PITCH: usize = 408;
    /// Offset of `pitch_increment` (`u32`, little-endian). Spec §6.5.
    pub(crate) const PITCH_INCREMENT: usize = 436;
    /// Offset of `start_radius` (`u32`, little-endian). Spec §6.5.
    pub(crate) const START_RADIUS: usize = 464;
    /// Offset of `end_radius` (`u32`, little-endian). Spec §6.5.
    pub(crate) const END_RADIUS: usize = 492;
    /// Offset of `option_selector` (`u32`, little-endian). Spec §6.5.
    pub(crate) const OPTION_SELECTOR: usize = 520;
    /// Offset of `thin_wall_enabled` (`u32`, little-endian). Spec §6.5.
    pub(crate) const THIN_WALL_ENABLED: usize = 636;
    /// Offset of `thin_wall_end_caps` (`u32`, little-endian). Spec §6.5.
    pub(crate) const THIN_WALL_END_CAPS: usize = 656;
    /// Offset of `thin_wall_remove_inside` (`u32`, little-endian). Spec §6.5.
    pub(crate) const THIN_WALL_REMOVE_INSIDE: usize = 676;
    /// Offset of `thin_wall_thickness` (`u32`, little-endian). Spec §6.5.
    pub(crate) const THIN_WALL_THICKNESS: usize = 696;
    /// Offset of `thin_wall_side` (`u32`, little-endian). Spec §6.5.
    pub(crate) const THIN_WALL_SIDE: usize = 716;
}

/// Byte offsets for the `helix_first_limit` record.
///
/// Spec §6.5. Record length 29 B.
pub(crate) mod helix_first_limit {
    /// Offset of `offset` (`f64`, little-endian). Spec §6.5.
    pub(crate) const OFFSET: usize = 21;
}

/// Byte offsets for the `extent_slots` record.
///
/// Spec §6.1. Record length 412 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod extent_slots {
    /// Offset of `profile` (`u32`, little-endian). Spec §6.1.
    pub(crate) const PROFILE: usize = 72;
    /// Offset of `kind` (`u32`, little-endian). Spec §6.1.
    pub(crate) const KIND: usize = 100;
    /// Offset of `side` (`u32`, little-endian). Spec §6.1.
    pub(crate) const SIDE: usize = 128;
    /// Offset of `depth` (`u32`, little-endian). Spec §6.1.
    pub(crate) const DEPTH: usize = 184;
    /// Offset of `second_kind` (`u32`, little-endian). Spec §6.1.
    pub(crate) const SECOND_KIND: usize = 352;
    /// Offset of `second_side` (`u32`, little-endian). Spec §6.1.
    pub(crate) const SECOND_SIDE: usize = 380;
    /// Offset of `second_depth` (`u32`, little-endian). Spec §6.1.
    pub(crate) const SECOND_DEPTH: usize = 408;
}

/// Byte offsets for the `revolve_slots` record.
///
/// Spec §6.1. Record length 216 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod revolve_slots {
    /// Offset of `axis` (`u32`, little-endian). Spec §6.1.
    pub(crate) const AXIS: usize = 184;
    /// Offset of `angle` (`u32`, little-endian). Spec §6.1.
    pub(crate) const ANGLE: usize = 212;
}

/// Byte offsets for the `hole_slots` record.
///
/// Spec §7.2. Record length 520 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod hole_slots {
    /// Offset of `profile` (`u32`, little-endian). Spec §7.2.
    pub(crate) const PROFILE: usize = 68;
    /// Offset of `properties` (`u32`, little-endian). Spec §7.2.
    pub(crate) const PROPERTIES: usize = 96;
    /// Offset of `counterbore_depth` (`u32`, little-endian). Spec §7.2.
    pub(crate) const COUNTERBORE_DEPTH: usize = 124;
    /// Offset of `sink_angle` (`u32`, little-endian). Spec §7.2.
    pub(crate) const SINK_ANGLE: usize = 152;
    /// Offset of `kind` (`u32`, little-endian). Spec §7.2.
    pub(crate) const KIND: usize = 208;
    /// Offset of `side` (`u32`, little-endian). Spec §7.2.
    pub(crate) const SIDE: usize = 236;
    /// Offset of `depth` (`u32`, little-endian). Spec §7.2.
    pub(crate) const DEPTH: usize = 264;
    /// Offset of `from_plane` (`u32`, little-endian). Spec §7.2.
    pub(crate) const FROM_PLANE: usize = 292;
    /// Offset of `to_plane` (`u32`, little-endian). Spec §7.2.
    pub(crate) const TO_PLANE: usize = 320;
    /// Offset of `thread_depth` (`u32`, little-endian). Spec §7.2.
    pub(crate) const THREAD_DEPTH: usize = 460;
    /// Offset of `diameter` (`u32`, little-endian). Spec §7.2.
    pub(crate) const DIAMETER: usize = 488;
    /// Offset of `head_diameter` (`u32`, little-endian). Spec §7.2.
    pub(crate) const HEAD_DIAMETER: usize = 516;
}

/// Byte offsets for the `round_slots` record.
///
/// Spec §7.3. Record length 100 B.
///
/// ```text
/// Base offsets relative to the end of the function name; set stride is 20 bytes (`kind` shifts by `20 * n` and `radius` shifts by `40 * n`).
/// ```
pub(crate) mod round_slots {
    /// Offset of `proxy` (`u32`, little-endian). Spec §7.3.
    pub(crate) const PROXY: usize = 72;
    /// Offset of `kind` (`u32`, little-endian). Spec §7.3.
    pub(crate) const KIND: usize = 84;
    /// Offset of `radius` (`u32`, little-endian). Spec §7.3.
    pub(crate) const RADIUS: usize = 96;
}

/// Byte offsets for the `chamfer_slots` record.
///
/// Spec §7.4. Record length 188 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod chamfer_slots {
    /// Offset of `kind` (`u32`, little-endian). Spec §7.4.
    pub(crate) const KIND: usize = 68;
    /// Offset of `reference` (`u32`, little-endian). Spec §7.4.
    pub(crate) const REFERENCE: usize = 96;
    /// Offset of `edges` (`u32`, little-endian). Spec §7.4.
    pub(crate) const EDGES: usize = 128;
    /// Offset of `first` (`u32`, little-endian). Spec §7.4.
    pub(crate) const FIRST: usize = 156;
    /// Offset of `second` (`u32`, little-endian). Spec §7.4.
    pub(crate) const SECOND: usize = 184;
}

/// Byte offsets for the `thin_wall_slots` record.
///
/// Spec §7.5. Record length 128 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod thin_wall_slots {
    /// Offset of `kind` (`u32`, little-endian). Spec §7.5.
    pub(crate) const KIND: usize = 68;
    /// Offset of `thickness` (`u32`, little-endian). Spec §7.5.
    pub(crate) const THICKNESS: usize = 96;
    /// Offset of `faces` (`u32`, little-endian). Spec §7.5.
    pub(crate) const FACES: usize = 124;
}

/// Byte offsets for the `loft_slots` record.
///
/// Spec §5.3. Record length 444 B.
///
/// ```text
/// Offsets are relative to the end of the function name, plus 20 bytes for each section.
/// ```
pub(crate) mod loft_slots {
    /// Offset of `first_extent` (`u32`, little-endian). Spec §5.3.
    pub(crate) const FIRST_EXTENT: usize = 140;
    /// Offset of `second_extent` (`u32`, little-endian). Spec §5.3.
    pub(crate) const SECOND_EXTENT: usize = 224;
    /// Offset of `guide_count` (`u32`, little-endian). Spec §5.3.
    pub(crate) const GUIDE_COUNT: usize = 440;
}

/// Byte offsets for the `operand_slot` record.
///
/// Spec §5.3. Record length 28 B.
pub(crate) mod operand_slot {
    /// Record length in bytes. Spec §5.3.
    pub(crate) const LEN: usize = 28;
    /// Stated value of `opening` (`u32`). Spec §5.3.
    pub(crate) const OPENING_VALUE: u32 = 0x0000_0010;
}

/// Byte offsets for the `operand_end` record.
///
/// Spec §5.3. Record length 8 B.
pub(crate) mod operand_end {
    /// Offset of `marker` (`u32`, little-endian). Spec §5.3.
    pub(crate) const MARKER: usize = 4;
    /// Stated value of `marker` (`u32`). Spec §5.3.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `link_stream_header` record.
///
/// Spec §9.3. Record length 12 B.
///
/// ```text
/// The first file moniker follows the header.
/// ```
pub(crate) mod link_stream_header {
    /// Record length in bytes. Spec §9.3.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `visibility_header` record.
///
/// Spec §9.12. Record length 4 B.
///
/// ```text
/// The root node follows the form word.
/// ```
pub(crate) mod visibility_header {
    /// Record length in bytes. Spec §9.12.
    pub(crate) const LEN: usize = 4;
    /// Offset of `form` (`u32`, little-endian). Spec §9.12.
    pub(crate) const FORM: usize = 0;
}

/// Byte offsets for the `visibility_placement` record.
///
/// Spec §9.12. Record length 140 B.
///
/// ```text
/// The placement block of an entry. It states no visibility.
/// ```
pub(crate) mod visibility_placement {
    /// Record length in bytes. Spec §9.12.
    pub(crate) const LEN: usize = 140;
}

/// Byte offsets for the `visibility_property` record.
///
/// Spec §9.12. Record length 12 B.
///
/// ```text
/// Three words of a node property. They state no visibility.
/// ```
pub(crate) mod visibility_property {
    /// Record length in bytes. Spec §9.12.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `visibility_record` record.
///
/// Spec §9.12. Record length 12 B.
///
/// ```text
/// The head of an entry or a node of form 2.
/// ```
pub(crate) mod visibility_record {
    /// Offset of `reserved` (`u32`, little-endian). Spec §9.12.
    pub(crate) const RESERVED: usize = 4;
    /// Offset of `occurrence` (`u32`, little-endian). Spec §9.12.
    pub(crate) const OCCURRENCE: usize = 8;
}

/// Byte offsets for the `family_member_header` record.
///
/// Spec §9.13. Record length 8 B.
pub(crate) mod family_member_header {
    /// Record length in bytes. Spec §9.13.
    pub(crate) const LEN: usize = 8;
    /// Offset of `member` (`u32`, little-endian). Spec §9.13.
    pub(crate) const MEMBER: usize = 4;
}

/// Byte offsets for the `family_replacement_entry` record.
///
/// Spec §9.13. Record length 12 B.
pub(crate) mod family_replacement_entry {
    /// Record length in bytes. Spec §9.13.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `family_replacement_tail` record.
///
/// Spec §9.13. Record length 8 B.
pub(crate) mod family_replacement_tail {
    /// Record length in bytes. Spec §9.13.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `family_block` record.
///
/// Spec §9.13. Record length 24 B.
pub(crate) mod family_block {
    /// Record length in bytes. Spec §9.13.
    pub(crate) const LEN: usize = 24;
    /// Stated value of `opening` (`u32`). Spec §9.13.
    pub(crate) const OPENING_VALUE: u32 = 0x0000_0001;
    /// Offset of `closing` (`u32`, little-endian). Spec §9.13.
    pub(crate) const CLOSING: usize = 20;
    /// Stated value of `closing` (`u32`). Spec §9.13.
    pub(crate) const CLOSING_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `family_occurrence_entry` record.
///
/// Spec §9.13. Record length 111 B.
pub(crate) mod family_occurrence_entry {
    /// Record length in bytes. Spec §9.13.
    pub(crate) const LEN: usize = 111;
}

/// Byte offsets for the `feature_predecessor` record.
///
/// Spec §4.2. Record length 44 B.
pub(crate) mod feature_predecessor {
    /// Offset of `previous` (`u32`, little-endian). Spec §4.2.
    pub(crate) const PREVIOUS: usize = 40;
}

/// Byte offsets for the `section_view_owner` record.
///
/// Spec §4.1. Record length 48 B.
pub(crate) mod section_view_owner {
    /// Record length in bytes. Spec §4.1.
    pub(crate) const LEN: usize = 48;
    /// Offset of `name_length` (`u32`, little-endian). Spec §4.1.
    pub(crate) const NAME_LENGTH: usize = 12;
    /// Stated value of `name_length` (`u32`). Spec §4.1.
    pub(crate) const NAME_LENGTH_VALUE: u32 = 0x0000_0013;
    /// Offset of `name` (`bytes[18]`). Spec §4.1.
    pub(crate) const NAME: usize = 16;
    /// Stated value of `name` (`bytes[18]`). Spec §4.1.
    pub(crate) const NAME_VALUE: [u8; 18] = *b"SECTIONVIEWMANAGER";
    /// Offset of `entry_count` (`u32`, little-endian). Spec §4.1.
    pub(crate) const ENTRY_COUNT: usize = 44;
}

/// Byte offsets for the `procedure_owner` record.
///
/// Spec §4.1. Record length 63 B.
pub(crate) mod procedure_owner {
    /// Record length in bytes. Spec §4.1.
    pub(crate) const LEN: usize = 63;
    /// Offset of `name_length` (`u32`, little-endian). Spec §4.1.
    pub(crate) const NAME_LENGTH: usize = 12;
    /// Stated value of `name_length` (`u32`). Spec §4.1.
    pub(crate) const NAME_LENGTH_VALUE: u32 = 0x0000_000a;
    /// Offset of `name` (`bytes[9]`). Spec §4.1.
    pub(crate) const NAME: usize = 16;
    /// Stated value of `name` (`bytes[9]`). Spec §4.1.
    pub(crate) const NAME_VALUE: [u8; 9] = *b"PROCEDURE";
    /// Offset of `form` (`u8`). Spec §4.1.
    pub(crate) const FORM: usize = 58;
    /// Stated value of `form` (`u8`). Spec §4.1.
    pub(crate) const FORM_VALUE: u8 = 3;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §4.1.
    pub(crate) const ENTRY_COUNT: usize = 59;
}

/// Byte offsets for the `part_owner_rollback` record.
///
/// Spec §4.3. Record length 72 B.
pub(crate) mod part_owner_rollback {
    /// Offset of `marker` (`u32`, little-endian). Spec §4.3.
    pub(crate) const MARKER: usize = 60;
    /// Offset of `flags` (`u32`, little-endian). Spec §4.3.
    pub(crate) const FLAGS: usize = 64;
    /// Offset of `last_feature` (`u32`, little-endian). Spec §4.3.
    pub(crate) const LAST_FEATURE: usize = 68;
}

/// Byte offsets for the `dimension_older_450` record.
///
/// Spec §7.1. Record length 202 B.
pub(crate) mod dimension_older_450 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 136;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 140;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 190;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 194;
}

/// Byte offsets for the `dimension_older_410` record.
///
/// Spec §7.1. Record length 182 B.
pub(crate) mod dimension_older_410 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 116;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 120;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 170;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 174;
}

/// Byte offsets for the `dimension_older_358` record.
///
/// Spec §7.1. Record length 170 B.
pub(crate) mod dimension_older_358 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 104;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 108;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 158;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 162;
}

/// Byte offsets for the `dimension_older_348` record.
///
/// Spec §7.1. Record length 166 B.
pub(crate) mod dimension_older_348 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 100;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 104;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 154;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 158;
}

/// Byte offsets for the `dimension_legacy_317` record.
///
/// Spec §7.1. Record length 142 B.
pub(crate) mod dimension_legacy_317 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 92;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 96;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 130;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 134;
}

/// Byte offsets for the `dimension_legacy_325` record.
///
/// Spec §7.1. Record length 150 B.
pub(crate) mod dimension_legacy_325 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 92;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 96;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 138;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 142;
}

/// Byte offsets for the `dimension_legacy_289` record.
///
/// Spec §7.1. Record length 138 B.
pub(crate) mod dimension_legacy_289 {
    /// Offset of `marker` (`u32`, little-endian). Spec §7.1.
    pub(crate) const MARKER: usize = 88;
    /// Stated value of `marker` (`u32`). Spec §7.1.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `target` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET: usize = 92;
    /// Offset of `target_repeat` (`u32`, little-endian). Spec §7.1.
    pub(crate) const TARGET_REPEAT: usize = 126;
    /// Offset of `value` (`f64`, little-endian). Spec §7.1.
    pub(crate) const VALUE: usize = 130;
}

/// Byte offsets for the `topology_proxy` record.
///
/// Spec §7.6. Record length 34 B.
pub(crate) mod topology_proxy {
    /// Offset of `marker` (`u8`). Spec §7.6.
    pub(crate) const MARKER: usize = 16;
    /// Stated value of `marker` (`u8`). Spec §7.6.
    pub(crate) const MARKER_VALUE: u8 = 200;
    /// Offset of `entity_kind` (`u8`). Spec §7.6.
    pub(crate) const ENTITY_KIND: usize = 17;
    /// Offset of `body_key` (`u32`, little-endian). Spec §7.6.
    pub(crate) const BODY_KEY: usize = 21;
    /// Offset of `face_name_count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const FACE_NAME_COUNT: usize = 30;
}

/// Byte offsets for the `topology_proxy_bodies` record.
///
/// Spec §7.6. Record length 29 B.
///
/// ```text
/// The entries of the bodies follow the record.
/// ```
pub(crate) mod topology_proxy_bodies {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 29;
    /// Offset of `marker` (`u8`). Spec §7.6.
    pub(crate) const MARKER: usize = 16;
    /// Stated value of `marker` (`u8`). Spec §7.6.
    pub(crate) const MARKER_VALUE: u8 = 200;
    /// Offset of `entity_kind` (`u8`). Spec §7.6.
    pub(crate) const ENTITY_KIND: usize = 17;
    /// Offset of `count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const COUNT: usize = 25;
}

/// Byte offsets for the `topology_proxy_body` record.
///
/// Spec §7.6. Record length 17 B.
pub(crate) mod topology_proxy_body {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 17;
    /// Offset of `entity_kind` (`u8`). Spec §7.6.
    pub(crate) const ENTITY_KIND: usize = 0;
    /// Offset of `body_key` (`u32`, little-endian). Spec §7.6.
    pub(crate) const BODY_KEY: usize = 4;
}

/// Byte offsets for the `spline_face` record.
///
/// Spec §7.6. Record length 9 B.
///
/// ```text
/// Offsets are relative to the kind byte. The poles follow the record.
/// ```
pub(crate) mod spline_face {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 9;
    /// Stated value of `kind` (`u8`). Spec §7.6.
    pub(crate) const KIND_VALUE: u8 = 24;
    /// Offset of `u_count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const U_COUNT: usize = 1;
    /// Offset of `v_count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const V_COUNT: usize = 5;
}

/// Byte offsets for the `part_owner_bodies` record.
///
/// Spec §12.3. Record length 59 B.
pub(crate) mod part_owner_bodies {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 59;
    /// Offset of `entry_count` (`u32`, little-endian). Spec §12.3.
    pub(crate) const ENTRY_COUNT: usize = 33;
}

/// Byte offsets for the `part_owner_body_entry` record.
///
/// Spec §12.3. Record length 16 B.
pub(crate) mod part_owner_body_entry {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 16;
    /// Offset of `feature_object` (`u32`, little-endian). Spec §12.3.
    pub(crate) const FEATURE_OBJECT: usize = 0;
    /// Offset of `owner_object` (`u32`, little-endian). Spec §12.3.
    pub(crate) const OWNER_OBJECT: usize = 8;
    /// Offset of `feature_object_repeat` (`u32`, little-endian). Spec §12.3.
    pub(crate) const FEATURE_OBJECT_REPEAT: usize = 12;
}

/// Byte offsets for the `part_owner_body_count` record.
///
/// Spec §12.3. Record length 403 B.
pub(crate) mod part_owner_body_count {
    /// Offset of `record_count` (`u32`, little-endian). Spec §12.3.
    pub(crate) const RECORD_COUNT: usize = 399;
}

/// Byte offsets for the `part_owner_body_record` record.
///
/// Spec §12.3. Record length 8 B.
pub(crate) mod part_owner_body_record {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `kind` (`u8`). Spec §12.3.
    pub(crate) const KIND: usize = 2;
    /// Offset of `marker` (`u8`). Spec §12.3.
    pub(crate) const MARKER: usize = 3;
    /// Offset of `form` (`u32`, little-endian). Spec §12.3.
    pub(crate) const FORM: usize = 4;
}

/// Byte offsets for the `part_owner_body_zeros` record.
///
/// Spec §12.3. Record length 8 B.
pub(crate) mod part_owner_body_zeros {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `group_member_slots` record.
///
/// Spec §4.2. Record length 48 B.
pub(crate) mod group_member_slots {
    /// Offset of `tag` (`u32`, little-endian). Spec §4.2.
    pub(crate) const TAG: usize = 32;
    /// Stated value of `tag` (`u32`). Spec §4.2.
    pub(crate) const TAG_VALUE: u32 = 0x8000_0010;
    /// Offset of `count` (`u32`, little-endian). Spec §4.2.
    pub(crate) const COUNT: usize = 36;
    /// Offset of `mark` (`u32`, little-endian). Spec §4.2.
    pub(crate) const MARK: usize = 40;
    /// Stated value of `mark` (`u32`). Spec §4.2.
    pub(crate) const MARK_VALUE: u32 = 0x8000_0000;
    /// Offset of `first_member` (`u32`, little-endian). Spec §4.2.
    pub(crate) const FIRST_MEMBER: usize = 44;
}

/// Byte offsets for the `group_mirror_slots` record.
///
/// Spec §4.2. Record length 104 B.
pub(crate) mod group_mirror_slots {
    /// Offset of `plane` (`u32`, little-endian). Spec §4.2.
    pub(crate) const PLANE: usize = 68;
    /// Offset of `tag` (`u32`, little-endian). Spec §4.2.
    pub(crate) const TAG: usize = 88;
    /// Stated value of `tag` (`u32`). Spec §4.2.
    pub(crate) const TAG_VALUE: u32 = 0x8000_0010;
    /// Offset of `count` (`u32`, little-endian). Spec §4.2.
    pub(crate) const COUNT: usize = 92;
    /// Offset of `mark` (`u32`, little-endian). Spec §4.2.
    pub(crate) const MARK: usize = 96;
    /// Stated value of `mark` (`u32`). Spec §4.2.
    pub(crate) const MARK_VALUE: u32 = 0x8000_0000;
    /// Offset of `first_seed` (`u32`, little-endian). Spec §4.2.
    pub(crate) const FIRST_SEED: usize = 100;
}

/// Byte offsets for the `part_owner_body_tail` record.
///
/// Spec §12.3. Record length 17 B.
pub(crate) mod part_owner_body_tail {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 17;
    /// Offset of `body_id` (`u32`, little-endian). Spec §12.3.
    pub(crate) const BODY_ID: usize = 0;
    /// Offset of `style` (`u32`, little-endian). Spec §12.3.
    pub(crate) const STYLE: usize = 4;
    /// Offset of `one` (`u8`). Spec §12.3.
    pub(crate) const ONE: usize = 8;
    /// Stated value of `one` (`u8`). Spec §12.3.
    pub(crate) const ONE_VALUE: u8 = 1;
    /// Offset of `feature` (`u32`, little-endian). Spec §12.3.
    pub(crate) const FEATURE: usize = 9;
    /// Offset of `feature_count` (`u32`, little-endian). Spec §12.3.
    pub(crate) const FEATURE_COUNT: usize = 13;
}

/// Byte offsets for the `part_owner_older_body_start` record.
///
/// Spec §12.3. Record length 410 B.
pub(crate) mod part_owner_older_body_start {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 410;
    /// Offset of `prefix` (`bytes[11]`). Spec §12.3.
    pub(crate) const PREFIX: usize = 399;
    /// Stated value of `prefix` (`bytes[11]`). Spec §12.3.
    pub(crate) const PREFIX_VALUE: [u8; 11] = [
        0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `part_owner_older_body_record` record.
///
/// Spec §12.3. Record length 17 B.
pub(crate) mod part_owner_older_body_record {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 17;
    /// Offset of `zero` (`u8`). Spec §12.3.
    pub(crate) const ZERO: usize = 1;
    /// Stated value of `zero` (`u8`). Spec §12.3.
    pub(crate) const ZERO_VALUE: u8 = 0;
    /// Offset of `kind` (`u8`). Spec §12.3.
    pub(crate) const KIND: usize = 2;
    /// Offset of `marker` (`u8`). Spec §12.3.
    pub(crate) const MARKER: usize = 3;
    /// Offset of `creator` (`u32`, little-endian). Spec §12.3.
    pub(crate) const CREATOR: usize = 4;
    /// Offset of `one` (`u8`). Spec §12.3.
    pub(crate) const ONE: usize = 12;
    /// Stated value of `one` (`u8`). Spec §12.3.
    pub(crate) const ONE_VALUE: u8 = 1;
    /// Offset of `creator_repeat` (`u32`, little-endian). Spec §12.3.
    pub(crate) const CREATOR_REPEAT: usize = 13;
}

/// Byte offsets for the `part_owner_older_body_ones` record.
///
/// Spec §12.3. Record length 8 B.
pub(crate) mod part_owner_older_body_ones {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `one` (`u32`, little-endian). Spec §12.3.
    pub(crate) const ONE: usize = 0;
    /// Stated value of `one` (`u32`). Spec §12.3.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `one_repeat` (`u32`, little-endian). Spec §12.3.
    pub(crate) const ONE_REPEAT: usize = 4;
    /// Stated value of `one_repeat` (`u32`). Spec §12.3.
    pub(crate) const ONE_REPEAT_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `part_owner_function_end` record.
///
/// Spec §12.3. Record length 68 B.
pub(crate) mod part_owner_function_end {
    /// Record length in bytes. Spec §12.3.
    pub(crate) const LEN: usize = 68;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §12.3.
    pub(crate) const REFERENCE_COUNT: usize = 0;
    /// Stated value of `reference_count` (`u32`). Spec §12.3.
    pub(crate) const REFERENCE_COUNT_VALUE: u32 = 0x0000_0002;
}

/// Byte offsets for the `sheet_cutout_slots` record.
///
/// Spec §6.1. Record length 356 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod sheet_cutout_slots {
    /// Offset of `cut_option` (`u32`, little-endian). Spec §6.1.
    pub(crate) const CUT_OPTION: usize = 352;
}

/// Byte offsets for the `reference_engine` record.
///
/// Spec §9.17. Record length 12 B.
pub(crate) mod reference_engine {
    /// Offset of `site` (`u32`, little-endian). Spec §9.17.
    pub(crate) const SITE: usize = 8;
}

/// Byte offsets for the `weld_part_tail` record.
///
/// Spec §9.17. Record length 44 B.
pub(crate) mod weld_part_tail {
    /// Offset of `reference` (`u32`, little-endian). Spec §9.17.
    pub(crate) const REFERENCE: usize = 40;
}

/// Byte offsets for the `external_reference` record.
///
/// Spec §9.17. Record length 160 B.
pub(crate) mod external_reference {
    /// Offset of `node` (`u32`, little-endian). Spec §9.17.
    pub(crate) const NODE: usize = 20;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §9.17.
    pub(crate) const ROTATION: usize = 56;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §9.17.
    pub(crate) const TRANSLATION: usize = 128;
    /// Offset of `unit` (`f64`, little-endian). Spec §9.17.
    pub(crate) const UNIT: usize = 152;
}

/// Byte offsets for the `inter_part_node` record.
///
/// Spec §9.17. Record length 72 B.
pub(crate) mod inter_part_node {
    /// Offset of `occurrence` (`u32`, little-endian). Spec §9.17.
    pub(crate) const OCCURRENCE: usize = 20;
    /// Offset of `reference` (`u32`, little-endian). Spec §9.17.
    pub(crate) const REFERENCE: usize = 24;
}

/// Byte offsets for the `spline_edge` record.
///
/// Spec §7.6. Record length 5 B.
///
/// ```text
/// Offsets are relative to the kind byte. The poles follow the record.
/// ```
pub(crate) mod spline_edge {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 5;
    /// Stated value of `kind` (`u8`). Spec §7.6.
    pub(crate) const KIND_VALUE: u8 = 27;
    /// Offset of `pole_count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const POLE_COUNT: usize = 1;
}

/// Byte offsets for the `default_styles` record.
///
/// Spec §16.2. Record length 12 B.
pub(crate) mod default_styles {
    /// Record length in bytes. Spec §16.2.
    pub(crate) const LEN: usize = 12;
    /// Offset of `version` (`u32`, little-endian). Spec §16.2.
    pub(crate) const VERSION: usize = 0;
    /// Stated value of `version` (`u32`). Spec §16.2.
    pub(crate) const VERSION_VALUE: u32 = 0x0000_0001;
    /// Offset of `model_key` (`u32`, little-endian). Spec §16.2.
    pub(crate) const MODEL_KEY: usize = 4;
    /// Offset of `construction_key` (`u32`, little-endian). Spec §16.2.
    pub(crate) const CONSTRUCTION_KEY: usize = 8;
}

/// Byte offsets for the `display_style_record_header` record.
///
/// Spec §16.2. Record length 20 B.
pub(crate) mod display_style_record_header {
    /// Record length in bytes. Spec §16.2.
    pub(crate) const LEN: usize = 20;
    /// Offset of `magic` (`bytes[2]`). Spec §16.2.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`bytes[2]`). Spec §16.2.
    pub(crate) const MAGIC_VALUE: [u8; 2] = [0x07, 0x00];
    /// Offset of `version` (`u8`). Spec §16.2.
    pub(crate) const VERSION: usize = 2;
    /// Offset of `form` (`u8`). Spec §16.2.
    pub(crate) const FORM: usize = 3;
    /// Offset of `tag` (`u32`, little-endian). Spec §16.2.
    pub(crate) const TAG: usize = 4;
    /// Stated value of `tag` (`u32`). Spec §16.2.
    pub(crate) const TAG_VALUE: u32 = 0x0000_0005;
    /// Offset of `kind` (`u32`, little-endian). Spec §16.2.
    pub(crate) const KIND: usize = 8;
    /// Offset of `key` (`u32`, little-endian). Spec §16.2.
    pub(crate) const KEY: usize = 12;
    /// Offset of `name_units` (`u32`, little-endian). Spec §16.2.
    pub(crate) const NAME_UNITS: usize = 16;
}

/// Byte offsets for the `display_cache_info_header` record.
///
/// Spec §16.3. Record length 8 B.
pub(crate) mod display_cache_info_header {
    /// Record length in bytes. Spec §16.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC_VALUE: [u8; 2] = [0x05, 0x00];
    /// Offset of `flag` (`u8`). Spec §16.3.
    pub(crate) const FLAG: usize = 3;
    /// Offset of `size` (`u32`, little-endian). Spec §16.3.
    pub(crate) const SIZE: usize = 4;
}

/// Byte offsets for the `display_cache_level_header` record.
///
/// Spec §16.3. Record length 4 B.
pub(crate) mod display_cache_level_header {
    /// Record length in bytes. Spec §16.3.
    pub(crate) const LEN: usize = 4;
    /// Offset of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC_VALUE: [u8; 2] = [0x04, 0x00];
    /// Offset of `flag` (`u8`). Spec §16.3.
    pub(crate) const FLAG: usize = 3;
}

/// Byte offsets for the `display_cache_face_header` record.
///
/// Spec §16.3. Record length 8 B.
pub(crate) mod display_cache_face_header {
    /// Record length in bytes. Spec §16.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC_VALUE: [u8; 2] = [0x03, 0x00];
    /// Offset of `flag` (`u8`). Spec §16.3.
    pub(crate) const FLAG: usize = 3;
    /// Offset of `hdr_size` (`u32`, little-endian). Spec §16.3.
    pub(crate) const HDR_SIZE: usize = 4;
}

/// Byte offsets for the `display_cache_mesh_header` record.
///
/// Spec §16.3. Record length 20 B.
pub(crate) mod display_cache_mesh_header {
    /// Record length in bytes. Spec §16.3.
    pub(crate) const LEN: usize = 20;
    /// Offset of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC: usize = 0;
    /// Stated value of `magic` (`bytes[2]`). Spec §16.3.
    pub(crate) const MAGIC_VALUE: [u8; 2] = [0x02, 0x00];
    /// Offset of `version` (`u8`). Spec §16.3.
    pub(crate) const VERSION: usize = 2;
    /// Offset of `flag` (`u8`). Spec §16.3.
    pub(crate) const FLAG: usize = 3;
    /// Offset of `mesh_size` (`u32`, little-endian). Spec §16.3.
    pub(crate) const MESH_SIZE: usize = 4;
    /// Offset of `vertex_count` (`u32`, little-endian). Spec §16.3.
    pub(crate) const VERTEX_COUNT: usize = 8;
    /// Offset of `flags` (`bytes[4]`). Spec §16.3.
    pub(crate) const FLAGS: usize = 16;
}

/// Byte offsets for the `name_manager_header` record.
///
/// Spec §17.1. Record length 12 B.
pub(crate) mod name_manager_header {
    /// Record length in bytes. Spec §17.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `count` (`u32`, little-endian). Spec §17.1.
    pub(crate) const COUNT: usize = 8;
}

/// Byte offsets for the `double_value_object` record.
///
/// Spec §17.2. Record length 20 B.
pub(crate) mod double_value_object {
    /// Record length in bytes. Spec §17.2.
    pub(crate) const LEN: usize = 20;
    /// Offset of `value` (`f64`, little-endian). Spec §17.2.
    pub(crate) const VALUE: usize = 8;
    /// Offset of `unit` (`u16`, little-endian). Spec §17.2.
    pub(crate) const UNIT: usize = 16;
    /// Offset of `flags` (`u16`, little-endian). Spec §17.2.
    pub(crate) const FLAGS: usize = 18;
}

/// Byte offsets for the `jdim_kind_header` record.
///
/// Spec §17.2. Record length 9 B.
pub(crate) mod jdim_kind_header {
    /// Offset of `kind` (`u8`). Spec §17.2.
    pub(crate) const KIND: usize = 8;
}

/// Byte offsets for the `assoc_relation_header` record.
///
/// Spec §17.3. Record length 74 B.
pub(crate) mod assoc_relation_header {
    /// Record length in bytes. Spec §17.3.
    pub(crate) const LEN: usize = 74;
    /// Offset of `sig_len` (`u32`, little-endian). Spec §17.3.
    pub(crate) const SIG_LEN: usize = 70;
}

/// Byte offsets for the `assoc_relation_port` record.
///
/// Spec §17.3. Record length 28 B.
pub(crate) mod assoc_relation_port {
    /// Record length in bytes. Spec §17.3.
    pub(crate) const LEN: usize = 28;
    /// Offset of `flag` (`u16`, little-endian). Spec §17.3.
    pub(crate) const FLAG: usize = 6;
    /// Offset of `object_id` (`u32`, little-endian). Spec §17.3.
    pub(crate) const OBJECT_ID: usize = 8;
}

/// Byte offsets for the `reference_plane_display` record.
///
/// Spec §8.2. Record length 222 B.
pub(crate) mod reference_plane_display {
    /// Offset of `x_axis` (`f64[3]`, little-endian). Spec §8.2.
    pub(crate) const X_AXIS: usize = 61;
    /// Offset of `rect_corner_0` (`f64[3]`, little-endian). Spec §8.2.
    pub(crate) const RECT_CORNER_0: usize = 102;
}

/// Byte offsets for the `reference_plane_construction_current` record.
///
/// Spec §8.2. Record length 613 B.
pub(crate) mod reference_plane_construction_current {
    /// Offset of `slot_tag` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SLOT_TAG: usize = 433;
    /// Offset of `kind` (`u32`, little-endian). Spec §8.2.
    pub(crate) const KIND: usize = 441;
    /// Offset of `first_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const FIRST_PARENT: usize = 469;
    /// Offset of `second_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SECOND_PARENT: usize = 497;
    /// Offset of `third_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const THIRD_PARENT: usize = 525;
    /// Offset of `value` (`u32`, little-endian). Spec §8.2.
    pub(crate) const VALUE: usize = 553;
    /// Offset of `side` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SIDE: usize = 581;
    /// Offset of `option` (`u32`, little-endian). Spec §8.2.
    pub(crate) const OPTION: usize = 609;
}

/// Byte offsets for the `insert_bend_slots` record.
///
/// Spec §15.2. Record length 288 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod insert_bend_slots {
    /// Offset of `thickness` (`u32`, little-endian). Spec §15.2.
    pub(crate) const THICKNESS: usize = 96;
    /// Offset of `code_1` (`u32`, little-endian). Spec §15.2.
    pub(crate) const CODE_1: usize = 124;
    /// Offset of `code_2` (`u32`, little-endian). Spec §15.2.
    pub(crate) const CODE_2: usize = 152;
    /// Offset of `code_3` (`u32`, little-endian). Spec §15.2.
    pub(crate) const CODE_3: usize = 180;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.2.
    pub(crate) const RADIUS: usize = 208;
    /// Offset of `angle` (`u32`, little-endian). Spec §15.2.
    pub(crate) const ANGLE: usize = 236;
    /// Offset of `neutral_factor` (`u32`, little-endian). Spec §15.2.
    pub(crate) const NEUTRAL_FACTOR: usize = 264;
}

/// Byte offsets for the `sketch_3d_slots` record.
///
/// Spec §12.1. Record length 100 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod sketch_3d_slots {
    /// Offset of `header` (`u32`, little-endian). Spec §12.1.
    pub(crate) const HEADER: usize = 88;
    /// Offset of `sketch` (`u32`, little-endian). Spec §12.1.
    pub(crate) const SKETCH: usize = 96;
}

/// Byte offsets for the `sketch_3d` record.
///
/// Spec §12.1. Record length 24 B.
///
/// ```text
/// A variable-length bitmap and member identifier list follow at offset 24.
/// ```
pub(crate) mod sketch_3d {
    /// Record length in bytes. Spec §12.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `count` (`u32`, little-endian). Spec §12.1.
    pub(crate) const COUNT: usize = 20;
}

/// Byte offsets for the `jline` record.
///
/// Spec §12.1. Record length 73 B.
pub(crate) mod jline {
    /// Offset of `kind` (`u8`). Spec §12.1.
    pub(crate) const KIND: usize = 8;
    /// Stated value of `kind` (`u8`). Spec §12.1.
    pub(crate) const KIND_VALUE: u8 = 3;
    /// Offset of `start` (`f64[3]`, little-endian). Spec §12.1.
    pub(crate) const START: usize = 9;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §12.1.
    pub(crate) const DIRECTION: usize = 33;
    /// Offset of `t0` (`f64`, little-endian). Spec §12.1.
    pub(crate) const T0: usize = 57;
    /// Offset of `length` (`f64`, little-endian). Spec §12.1.
    pub(crate) const LENGTH: usize = 65;
}

/// Byte offsets for the `curve_by_table_slots` record.
///
/// Spec §12.1. Record length 100 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod curve_by_table_slots {
    /// Offset of `point_set_header` (`u32`, little-endian). Spec §12.1.
    pub(crate) const POINT_SET_HEADER: usize = 60;
    /// Offset of `point_set` (`u32`, little-endian). Spec §12.1.
    pub(crate) const POINT_SET: usize = 68;
    /// Offset of `csys_header` (`u32`, little-endian). Spec §12.1.
    pub(crate) const CSYS_HEADER: usize = 88;
    /// Offset of `csys` (`u32`, little-endian). Spec §12.1.
    pub(crate) const CSYS: usize = 96;
}

/// Byte offsets for the `point_set` record.
///
/// Spec §12.1. Record length 412 B.
///
/// ```text
/// Point coordinates follow from offset 412.
/// ```
pub(crate) mod point_set {
    /// Record length in bytes. Spec §12.1.
    pub(crate) const LEN: usize = 412;
    /// Offset of `count` (`u32`, little-endian). Spec §12.1.
    pub(crate) const COUNT: usize = 408;
}

/// Byte offsets for the `older_body_box_long` record.
///
/// Spec §6.7. Record length 84 B.
pub(crate) mod older_body_box_long {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 84;
    /// Stated value of `prefix` (`bytes[12]`). Spec §6.7.
    pub(crate) const PREFIX_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x88, 0x00, 0x00, 0x0b, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `low` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const LOW: usize = 12;
    /// Offset of `high` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const HIGH: usize = 36;
    /// Stated value of `suffix` (`bytes[24]`). Spec §6.7.
    pub(crate) const SUFFIX_VALUE: [u8; 24] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `older_body_box_short` record.
///
/// Spec §6.7. Record length 64 B.
pub(crate) mod older_body_box_short {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 64;
    /// Stated value of `prefix` (`bytes[12]`). Spec §6.7.
    pub(crate) const PREFIX_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `low` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const LOW: usize = 12;
    /// Offset of `high` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const HIGH: usize = 36;
    /// Stated value of `suffix` (`bytes[4]`). Spec §6.7.
    pub(crate) const SUFFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `pattern_occurrence_table` record.
///
/// Spec §8.1. Record length 78 B.
///
/// ```text
/// Offsets start after the parameter GUID, with the older parameter shift when applicable.
/// ```
pub(crate) mod pattern_occurrence_table {
    /// Record length in bytes. Spec §8.1.
    pub(crate) const LEN: usize = 78;
    /// Offset of `count` (`u32`, little-endian). Spec §8.1.
    pub(crate) const COUNT: usize = 74;
}

/// Byte offsets for the `pattern_occurrence` record.
///
/// Spec §8.1. Record length 12 B.
pub(crate) mod pattern_occurrence {
    /// Record length in bytes. Spec §8.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `first_index` (`u16`, little-endian). Spec §8.1.
    pub(crate) const FIRST_INDEX: usize = 0;
    /// Offset of `second_index` (`u16`, little-endian). Spec §8.1.
    pub(crate) const SECOND_INDEX: usize = 2;
    /// Offset of `suppressed` (`u32`, little-endian). Spec §8.1.
    pub(crate) const SUPPRESSED: usize = 4;
    /// Offset of `suppressed_repeat` (`u32`, little-endian). Spec §8.1.
    pub(crate) const SUPPRESSED_REPEAT: usize = 8;
}

/// Byte offsets for the `smart_pattern_occurrence` record.
///
/// Spec §8.3. Record length 12 B.
pub(crate) mod smart_pattern_occurrence {
    /// Record length in bytes. Spec §8.3.
    pub(crate) const LEN: usize = 12;
    /// Offset of `made` (`u32`, little-endian). Spec §8.3.
    pub(crate) const MADE: usize = 0;
    /// Offset of `separator` (`u32`, little-endian). Spec §8.3.
    pub(crate) const SEPARATOR: usize = 4;
    /// Offset of `name_length` (`u32`, little-endian). Spec §8.3.
    pub(crate) const NAME_LENGTH: usize = 8;
}

/// Byte offsets for the `external_vertex_record` record.
///
/// Spec §6.2. Record length 32 B.
///
/// ```text
/// Offsets start after the geometry class identifier.
/// ```
pub(crate) mod external_vertex_record {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 32;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §6.2.
    pub(crate) const POINT: usize = 0;
}

/// Byte offsets for the `external_text` record.
///
/// Spec §6.2. Record length 8 B.
pub(crate) mod external_text {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `units` (`u32`, little-endian). Spec §6.2.
    pub(crate) const UNITS: usize = 4;
}

/// Byte offsets for the `construction_object` record.
///
/// Spec §12.1. Record length 140 B.
pub(crate) mod construction_object {
    /// Offset of `state` (`u32`, little-endian). Spec §12.1.
    pub(crate) const STATE: usize = 12;
}

/// Byte offsets for the `attached_contour_slots` record.
///
/// Spec §15.9. Record length 972 B.
///
/// ```text
/// Offsets are relative to the end of the function name.
/// ```
pub(crate) mod attached_contour_slots {
    /// Offset of `profile` (`u32`, little-endian). Spec §15.9.
    pub(crate) const PROFILE: usize = 68;
    /// Offset of `edge` (`u32`, little-endian). Spec §15.9.
    pub(crate) const EDGE: usize = 96;
    /// Offset of `thickness_side` (`u32`, little-endian). Spec §15.9.
    pub(crate) const THICKNESS_SIDE: usize = 124;
    /// Offset of `thickness` (`u32`, little-endian). Spec §15.9.
    pub(crate) const THICKNESS: usize = 152;
    /// Offset of `kind` (`u32`, little-endian). Spec §15.9.
    pub(crate) const KIND: usize = 180;
    /// Offset of `projection_side` (`u32`, little-endian). Spec §15.9.
    pub(crate) const PROJECTION_SIDE: usize = 208;
    /// Offset of `distance` (`u32`, little-endian). Spec §15.9.
    pub(crate) const DISTANCE: usize = 236;
    /// Offset of `radius` (`u32`, little-endian). Spec §15.9.
    pub(crate) const RADIUS: usize = 264;
    /// Offset of `neutral_factor` (`u32`, little-endian). Spec §15.9.
    pub(crate) const NEUTRAL_FACTOR: usize = 292;
    /// Offset of `relief_type` (`u32`, little-endian). Spec §15.9.
    pub(crate) const RELIEF_TYPE: usize = 348;
    /// Offset of `relief_width` (`u32`, little-endian). Spec §15.9.
    pub(crate) const RELIEF_WIDTH: usize = 376;
    /// Offset of `relief_length` (`u32`, little-endian). Spec §15.9.
    pub(crate) const RELIEF_LENGTH: usize = 404;
    /// Offset of `corner_relief` (`u32`, little-endian). Spec §15.9.
    pub(crate) const CORNER_RELIEF: usize = 432;
    /// Offset of `miter_position` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_POSITION: usize = 460;
    /// Offset of `miter_type_1` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_TYPE_1: usize = 488;
    /// Offset of `miter_type_2` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_TYPE_2: usize = 516;
    /// Offset of `miter_side_1` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_SIDE_1: usize = 544;
    /// Offset of `miter_side_2` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_SIDE_2: usize = 572;
    /// Offset of `miter_angle_1` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_ANGLE_1: usize = 656;
    /// Offset of `miter_angle_2` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MITER_ANGLE_2: usize = 684;
    /// Offset of `more_edges` (`u32`, little-endian). Spec §15.9.
    pub(crate) const MORE_EDGES: usize = 740;
    /// Offset of `corner_treatment` (`u32`, little-endian). Spec §15.9.
    pub(crate) const CORNER_TREATMENT: usize = 828;
    /// Offset of `corner_gap` (`u32`, little-endian). Spec §15.9.
    pub(crate) const CORNER_GAP: usize = 884;
    /// Offset of `bend_method` (`u32`, little-endian). Spec §15.9.
    pub(crate) const BEND_METHOD: usize = 912;
    /// Offset of `bend_deduction` (`u32`, little-endian). Spec §15.9.
    pub(crate) const BEND_DEDUCTION: usize = 940;
    /// Offset of `bend_allowance` (`u32`, little-endian). Spec §15.9.
    pub(crate) const BEND_ALLOWANCE: usize = 968;
}

/// Byte offsets for the `reference_plane_parent_slots` record.
///
/// Spec §8.2. Record length 268 B.
///
/// ```text
/// Offsets are relative to the end of the counted construction function name.
/// ```
pub(crate) mod reference_plane_parent_slots {
    /// Offset of `kind` (`u32`, little-endian). Spec §8.2.
    pub(crate) const KIND: usize = 40;
    /// Offset of `first_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const FIRST_PARENT: usize = 68;
    /// Offset of `second_parent` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SECOND_PARENT: usize = 96;
    /// Offset of `edge` (`u32`, little-endian). Spec §8.2.
    pub(crate) const EDGE: usize = 124;
    /// Offset of `measure` (`u32`, little-endian). Spec §8.2.
    pub(crate) const MEASURE: usize = 152;
    /// Offset of `side` (`u32`, little-endian). Spec §8.2.
    pub(crate) const SIDE: usize = 180;
    /// Offset of `edge_sense` (`u32`, little-endian). Spec §8.2.
    pub(crate) const EDGE_SENSE: usize = 208;
    /// Offset of `key_point` (`u32`, little-endian). Spec §8.2.
    pub(crate) const KEY_POINT: usize = 264;
}

/// Byte offsets for the `assembly_ref_plane_prefix` record.
///
/// Spec §9.7. Record length 16 B.
pub(crate) mod assembly_ref_plane_prefix {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 16;
    /// Offset of `word` (`u32`, little-endian). Spec §9.7.
    pub(crate) const WORD: usize = 8;
    /// Offset of `name_count` (`u32`, little-endian). Spec §9.7.
    pub(crate) const NAME_COUNT: usize = 12;
}

/// Byte offsets for the `assembly_ref_plane_frame` record.
///
/// Spec §9.7. Record length 80 B.
pub(crate) mod assembly_ref_plane_frame {
    /// Record length in bytes. Spec §9.7.
    pub(crate) const LEN: usize = 80;
    /// Offset of `header` (`bytes[8]`). Spec §9.7.
    pub(crate) const HEADER: usize = 0;
    /// Stated value of `header` (`bytes[8]`). Spec §9.7.
    pub(crate) const HEADER_VALUE: [u8; 8] = [0x01, 0x19, 0x00, 0x07, 0x00, 0x00, 0x00, 0x0e];
    /// Offset of `point` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const POINT: usize = 8;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const NORMAL: usize = 32;
    /// Offset of `x_axis` (`f64[3]`, little-endian). Spec §9.7.
    pub(crate) const X_AXIS: usize = 56;
}

/// Byte offsets for the `hole_thread_names` record.
///
/// Spec §7.2. Record length 102 B.
///
/// ```text
/// Offsets are relative to the designation end.
/// ```
pub(crate) mod hole_thread_names {
    /// Offset of `first_name_length` (`u32`, little-endian). Spec §7.2.
    pub(crate) const FIRST_NAME_LENGTH: usize = 98;
}

/// Byte offsets for the `hole_thread_drill` record.
///
/// Spec §7.2. Record length 72 B.
///
/// ```text
/// Offsets are relative to the third name end.
/// ```
pub(crate) mod hole_thread_drill {
    /// Offset of `tap_drill` (`f64`, little-endian). Spec §7.2.
    pub(crate) const TAP_DRILL: usize = 64;
}
