// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/nx.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `assembly_placement_prefix` record.
///
/// Spec §2.3. Record length 4 B.
///
/// ```text
/// Sixteen variable-width matrix atoms follow this fixed prefix.
/// ```
pub(crate) mod assembly_placement_prefix {
    /// Stated value of `magic` (`bytes[4]`). Spec §2.3.
    pub(crate) const MAGIC_VALUE: [u8; 4] = [0x45, 0x01, 0x04, 0x01];
}

/// Byte offsets for the `splmsstr_header` record.
///
/// Spec §2. Record length 31 B.
///
/// ```text
/// Fixed prefix through the `HEADER` marker. The spec's byte map labels 0x1f as the start of the directory entries; the §2 prose and the parser both place `entry_count:u32 LE` there with the entries at 0x23. Recorded in the pull request.
/// ```
pub(crate) mod splmsstr_header {
    /// Stated value of `magic` (`bytes[8]`). Spec §2.
    pub(crate) const MAGIC_VALUE: [u8; 8] = *b"SPLMSSTR";
    /// Offset of `version_tag` (`u8`). Spec §2.
    pub(crate) const VERSION_TAG: usize = 8;
    /// Offset of `file_tag` (`u24`, little-endian). Spec §2.
    pub(crate) const FILE_TAG: usize = 9;
    /// Offset of `footer_offset` (`u48`). Spec §2.
    pub(crate) const FOOTER_OFFSET: usize = 17;
    /// Offset of `header_marker` (`bytes[6]`). Spec §2.
    pub(crate) const HEADER_MARKER: usize = 25;
}

/// Byte offsets for the `directory_entry` record.
///
/// Spec §2. Record length 4 B.
///
/// ```text
/// Only the leading count is at a fixed offset; `path[name_len]` and the 16-byte payload follow it. The path begins `/Root` and has length 6 through 128.
/// ```
pub(crate) mod directory_entry {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 4;
}

/// Byte offsets for the `directory_file_payload` record.
///
/// Spec §2. Record length 16 B.
///
/// ```text
/// The 16-byte payload of a directory entry when it names a file. Other payloads remain exact opaque bytes.
/// ```
pub(crate) mod directory_file_payload {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 16;
    /// Offset of `size` (`u64`, little-endian). Spec §2.
    pub(crate) const SIZE: usize = 8;
}

/// Byte offsets for the `legacy_ugii_payload_prefix` record.
///
/// Spec §2.4. Record length 9 B.
///
/// ```text
/// The CFB directory path identifies the NX wrapper; the CFB signature alone is not sufficient.
/// ```
pub(crate) mod legacy_ugii_payload_prefix {
    /// Record length in bytes. Spec §2.4.
    pub(crate) const LEN: usize = 9;
    /// Offset of `version` (`u8`). Spec §2.4.
    pub(crate) const VERSION: usize = 8;
}

/// Byte offsets for the `ug_part_segment_index_row` record.
///
/// Spec §2. Record length 12 B.
///
/// ```text
/// Row ordinal 1 has `type_code = 1`, `subtype_code = 1`, and a `value` equal to the payload-relative byte offset immediately after the index.
/// ```
pub(crate) mod ug_part_segment_index_row {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 12;
    /// Offset of `type_code` (`u32`, little-endian). Spec §2.
    pub(crate) const TYPE_CODE: usize = 0;
    /// Offset of `subtype_code` (`u32`, little-endian). Spec §2.
    pub(crate) const SUBTYPE_CODE: usize = 4;
    /// Offset of `value` (`u32`, little-endian). Spec §2.
    pub(crate) const VALUE: usize = 8;
}

/// Byte offsets for the `segment_table_header` record.
///
/// Spec §2. Record length 12 B.
pub(crate) mod segment_table_header {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 12;
    /// Offset of `version` (`u32`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 0;
    /// Stated value of `version` (`u32`). Spec §2.
    pub(crate) const VERSION_VALUE: u32 = 0x0000_0002;
    /// Offset of `row_count` (`u32`, little-endian). Spec §2.
    pub(crate) const ROW_COUNT: usize = 4;
}

/// Byte offsets for the `segment_table_row` record.
///
/// Spec §2. Record length 20 B.
pub(crate) mod segment_table_row {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 20;
    /// Offset of `segment_id` (`u32`, little-endian). Spec §2.
    pub(crate) const SEGMENT_ID: usize = 0;
    /// Offset of `segment_type` (`u32`, little-endian). Spec §2.
    pub(crate) const SEGMENT_TYPE: usize = 4;
    /// Offset of `offset` (`u64`, little-endian). Spec §2.
    pub(crate) const OFFSET: usize = 8;
}

/// Byte offsets for the `segment_table_end` record.
///
/// Spec §2. Record length 4 B.
///
/// ```text
/// The four bytes immediately after the last row of the counted segment table.
/// ```
pub(crate) mod segment_table_end {
    /// Record length in bytes. Spec §2.
    #[cfg(test)]
    pub(crate) const LEN: usize = 4;
    /// Stated value of `magic` (`bytes[4]`). Spec §2.
    pub(crate) const MAGIC_VALUE: [u8; 4] = [0xc0, 0xd1, 0xf1, 0xed];
}

/// Byte offsets for the `segment_shared_wrapper` record.
///
/// Spec §2. Record length 33 B.
///
/// ```text
/// The prefix of the wrapper up to the owner. The wrapper has no compressed stream.
/// ```
pub(crate) mod segment_shared_wrapper {
    /// Offset of `marker` (`u32`, little-endian). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u32`). Spec §2.
    pub(crate) const MARKER_VALUE: u32 = 0x4000_0000;
    /// Offset of `share_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const SHARE_KIND: usize = 24;
    /// Offset of `owner_segment_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OWNER_SEGMENT_ID: usize = 29;
}

/// Byte offsets for the `segment_stream_wrapper` record.
///
/// Spec §2. Record length 8 B.
pub(crate) mod segment_stream_wrapper {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `marker` (`u32`, little-endian). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `compressed_byte_len` (`u32`, little-endian). Spec §2.
    pub(crate) const COMPRESSED_BYTE_LEN: usize = 4;
}

/// Byte offsets for the `segment_stream_wrapper_a0` record.
///
/// Spec §2. Record length 16 B.
pub(crate) mod segment_stream_wrapper_a0 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 16;
    /// Offset of `duplicate_byte_len` (`u32`, little-endian). Spec §2.
    pub(crate) const DUPLICATE_BYTE_LEN: usize = 8;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO: usize = 12;
    /// Stated value of `zero` (`u32`). Spec §2.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `segment_stream_wrapper_c0_33` record.
///
/// Spec §2. Record length 33 B.
pub(crate) mod segment_stream_wrapper_c0_33 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 33;
    /// Offset of `header_code` (`u32`, little-endian). Spec §2.
    pub(crate) const HEADER_CODE: usize = 8;
    /// Stated value of `header_code` (`u32`). Spec §2.
    pub(crate) const HEADER_CODE_VALUE: u32 = 0x0000_0025;
    /// Offset of `version` (`u16`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 12;
    /// Stated value of `version` (`u16`). Spec §2.
    pub(crate) const VERSION_VALUE: u16 = 0x0004;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO: usize = 14;
    /// Stated value of `zero` (`u32`). Spec §2.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `segment_stream_wrapper_c0_45` record.
///
/// Spec §2. Record length 45 B.
pub(crate) mod segment_stream_wrapper_c0_45 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 45;
    /// Stated value of `header_code` (`u32`). Spec §2.
    pub(crate) const HEADER_CODE_VALUE: u32 = 0x0000_002d;
    /// Stated value of `version` (`u16`). Spec §2.
    pub(crate) const VERSION_VALUE: u16 = 0x0005;
    /// Offset of `duplicate_byte_len` (`u32`, little-endian). Spec §2.
    pub(crate) const DUPLICATE_BYTE_LEN: usize = 14;
}

/// Byte offsets for the `segment_stream_wrapper_c0_57` record.
///
/// Spec §2. Record length 57 B.
pub(crate) mod segment_stream_wrapper_c0_57 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 57;
    /// Stated value of `header_code` (`u32`). Spec §2.
    pub(crate) const HEADER_CODE_VALUE: u32 = 0x0000_003d;
    /// Stated value of `version` (`u16`). Spec §2.
    pub(crate) const VERSION_VALUE: u16 = 0x0004;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO: usize = 14;
    /// Stated value of `zero` (`u32`). Spec §2.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `fastload_structure_envelope` record.
///
/// Spec §2.3. Record length 12 B.
///
/// ```text
/// `payload_len + 12` equals the bounded directory-entry size. The payload begins `OM 01 01`.
/// ```
pub(crate) mod fastload_structure_envelope {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 12;
    /// Offset of `payload_len` (`u32`, big-endian). Spec §2.3.
    pub(crate) const PAYLOAD_LEN: usize = 8;
}

/// Byte offsets for the `jt_document_header` record.
///
/// Spec §2.3. Record length 105 B.
///
/// ```text
/// Byte order is zero and the reserved word is zero. Field offsets are derived by laying the spec's ordered field list out from the header start; the total 105 is the derived sum.
/// ```
pub(crate) mod jt_document_header {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 105;
    /// Offset of `byte_order` (`u8`). Spec §2.3.
    pub(crate) const BYTE_ORDER: usize = 80;
    /// Offset of `reserved` (`u32`, little-endian). Spec §2.3.
    pub(crate) const RESERVED: usize = 81;
    /// Offset of `toc_offset` (`u32`, little-endian). Spec §2.3.
    pub(crate) const TOC_OFFSET: usize = 85;
    /// Offset of `lsg_segment_id` (`bytes[16]`). Spec §2.3.
    pub(crate) const LSG_SEGMENT_ID: usize = 89;
}

/// Byte offsets for the `jt_toc_entry` record.
///
/// Spec §2.3. Record length 28 B.
pub(crate) mod jt_toc_entry {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 28;
}

/// Byte offsets for the `jt_tristrip_shape_node_family_data` record.
///
/// Spec §2.3. Record length 100 B.
///
/// ```text
/// Offsets are derived by laying the spec's ordered field list out from the block start; the stated 100-byte total for vertex version 1 confirms the arithmetic. Vertex version 2 appends `version_2_vertex_bindings:u64 LE` and occupies 108 bytes.
/// ```
pub(crate) mod jt_tristrip_shape_node_family_data {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 100;
    /// Offset of `shape_version` (`u16`, little-endian). Spec §2.3.
    pub(crate) const SHAPE_VERSION: usize = 0;
    /// Offset of `reserved_bounds` (`f32[6]`, little-endian). Spec §2.3.
    pub(crate) const RESERVED_BOUNDS: usize = 2;
    /// Offset of `untransformed_bounds` (`f32[6]`, little-endian). Spec §2.3.
    pub(crate) const UNTRANSFORMED_BOUNDS: usize = 26;
    /// Offset of `area` (`f32`, little-endian). Spec §2.3.
    pub(crate) const AREA: usize = 50;
    /// Offset of `vertex_count_range` (`i32[2]`, little-endian). Spec §2.3.
    pub(crate) const VERTEX_COUNT_RANGE: usize = 54;
    /// Offset of `node_count_range` (`i32[2]`, little-endian). Spec §2.3.
    pub(crate) const NODE_COUNT_RANGE: usize = 62;
    /// Offset of `polygon_count_range` (`i32[2]`, little-endian). Spec §2.3.
    pub(crate) const POLYGON_COUNT_RANGE: usize = 70;
    /// Offset of `memory_byte_len` (`u32`, little-endian). Spec §2.3.
    pub(crate) const MEMORY_BYTE_LEN: usize = 78;
    /// Offset of `compression_level` (`f32`, little-endian). Spec §2.3.
    pub(crate) const COMPRESSION_LEVEL: usize = 82;
    /// Offset of `vertex_version` (`u16`, little-endian). Spec §2.3.
    pub(crate) const VERTEX_VERSION: usize = 86;
    /// Offset of `vertex_bindings` (`u64`, little-endian). Spec §2.3.
    pub(crate) const VERTEX_BINDINGS: usize = 88;
    /// Offset of `vertex_quantization_bits` (`u8`). Spec §2.3.
    pub(crate) const VERTEX_QUANTIZATION_BITS: usize = 96;
    /// Offset of `normal_quantization_factor` (`u8`). Spec §2.3.
    pub(crate) const NORMAL_QUANTIZATION_FACTOR: usize = 97;
    /// Offset of `texture_quantization_bits` (`u8`). Spec §2.3.
    pub(crate) const TEXTURE_QUANTIZATION_BITS: usize = 98;
    /// Offset of `color_quantization_bits` (`u8`). Spec §2.3.
    pub(crate) const COLOR_QUANTIZATION_BITS: usize = 99;
}

/// Byte offsets for the `extrefstream_handle_set_record` record.
///
/// Spec §9.1. Record length 25 B.
///
/// ```text
/// Fixed prefix only. `count - 1` occurrences of `e0 + handle:u32 BE` follow at +25, then a closing byte equal to `count`. Note the mixed lane: `n` is big-endian while the four ID slots are little-endian.
/// ```
pub(crate) mod extrefstream_handle_set_record {
    /// Record length in bytes. Spec §9.1.
    pub(crate) const LEN: usize = 25;
    /// Offset of `n` (`u16`, big-endian). Spec §9.1.
    pub(crate) const N: usize = 4;
    /// Offset of `marker_a` (`u8`). Spec §9.1.
    pub(crate) const MARKER_A: usize = 6;
    /// Offset of `id_slots` (`u32[4]`, little-endian). Spec §9.1.
    pub(crate) const ID_SLOTS: usize = 7;
    /// Offset of `marker_b` (`u8`). Spec §9.1.
    pub(crate) const MARKER_B: usize = 23;
    /// Offset of `count` (`u8`). Spec §9.1.
    pub(crate) const COUNT: usize = 24;
}

/// Byte offsets for the `fset_parameter_prefix` record.
///
/// Spec §7.1. Record length 21 B.
///
/// ```text
/// The counted, empty, or two-group construction field follows this fixed parameter prefix.
/// ```
pub(crate) mod fset_parameter_prefix {
    /// Record length in bytes. Spec §7.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `class_index` (`u8`). Spec §7.1.
    pub(crate) const CLASS_INDEX: usize = 0;
    /// Offset of `fixed_prefix` (`bytes[3]`). Spec §7.1.
    pub(crate) const FIXED_PREFIX: usize = 1;
    /// Stated value of `fixed_prefix` (`bytes[3]`). Spec §7.1.
    pub(crate) const FIXED_PREFIX_VALUE: [u8; 3] = [0x00, 0x00, 0x01];
    /// Offset of `zeros` (`bytes[17]`). Spec §7.1.
    pub(crate) const ZEROS: usize = 4;
    /// Stated value of `zeros` (`bytes[17]`). Spec §7.1.
    pub(crate) const ZEROS_VALUE: [u8; 17] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
}

/// Byte offsets for the `named_construction_target_prefix` record.
///
/// Spec §7.1. Record length 5 B.
///
/// ```text
/// A canonical variable-width feature-object reference follows this fixed prefix.
/// ```
pub(crate) mod named_construction_target_prefix {
    /// Stated value of `magic` (`bytes[5]`). Spec §7.1.
    pub(crate) const MAGIC_VALUE: [u8; 5] = [0xe0, 0x3c, 0x01, 0x16, 0xa1];
}

/// Byte offsets for the `named_construction_name_prefix` record.
///
/// Spec §7.1. Record length 5 B.
///
/// ```text
/// Offsets are relative to the first byte after the variable-width reference. The name length, printable bytes, and terminator follow.
/// ```
pub(crate) mod named_construction_name_prefix {
    /// Stated value of `magic` (`bytes[5]`). Spec §7.1.
    pub(crate) const MAGIC_VALUE: [u8; 5] = [0xa7, 0x01, 0x66, 0x32, 0x03];
}

/// Byte offsets for the `rmfastload_prefix` record.
///
/// Spec §7.1. Record length 35 B.
///
/// ```text
/// Entry-relative. The platform bytes begin after the length word. Their length and the following filename length determine the nine-word header start.
/// ```
pub(crate) mod rmfastload_prefix {
    /// Stated value of `signature` (`bytes[8]`). Spec §7.1.
    pub(crate) const SIGNATURE_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `payload_len` (`u32`, big-endian). Spec §7.1.
    pub(crate) const PAYLOAD_LEN: usize = 8;
    /// Offset of `marker` (`bytes[4]`). Spec §7.1.
    pub(crate) const MARKER: usize = 12;
    /// Stated value of `marker` (`bytes[4]`). Spec §7.1.
    pub(crate) const MARKER_VALUE: [u8; 4] = [0x4f, 0x4d, 0x01, 0x01];
    /// Offset of `platform_length` (`u32`, little-endian). Spec §7.1.
    pub(crate) const PLATFORM_LENGTH: usize = 31;
}

/// Byte offsets for the `rmfastload_header` record.
///
/// Spec §7.1. Record length 36 B.
///
/// ```text
/// Offsets are relative to the first byte after both length-prefixed strings.
/// ```
pub(crate) mod rmfastload_header {
    /// Record length in bytes. Spec §7.1.
    pub(crate) const LEN: usize = 36;
}
