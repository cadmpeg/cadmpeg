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
    /// Offset of `part_offset` (`u64`, little-endian). Spec §2.
    pub(crate) const PART_OFFSET: usize = 9;
    /// Offset of `footer_offset` (`u64`, little-endian). Spec §2.
    pub(crate) const FOOTER_OFFSET: usize = 17;
    /// Offset of `header_marker` (`bytes[6]`). Spec §2.
    pub(crate) const HEADER_MARKER: usize = 25;
}

/// Byte offsets for the `part_header_record` record.
///
/// Spec §2. Record length 542 B.
///
/// ```text
/// Relative to the word count. The checksum of the HEADER region follows the record.
/// ```
pub(crate) mod part_header_record {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 542;
    /// Offset of `word_count` (`u16`, little-endian). Spec §2.
    pub(crate) const WORD_COUNT: usize = 0;
    /// Stated value of `word_count` (`u16`). Spec §2.
    pub(crate) const WORD_COUNT_VALUE: u16 = 0x010e;
    /// Offset of `marks` (`u16`, little-endian). Spec §2.
    pub(crate) const MARKS: usize = 22;
    /// Offset of `status` (`u16`, little-endian). Spec §2.
    pub(crate) const STATUS: usize = 32;
    /// Offset of `description_length` (`u16`, little-endian). Spec §2.
    pub(crate) const DESCRIPTION_LENGTH: usize = 34;
    /// Offset of `description` (`bytes[132]`). Spec §2.
    pub(crate) const DESCRIPTION: usize = 36;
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

/// Byte offsets for the `legacy_ugii_segment_table` record.
///
/// Spec §2.4. Record length 552 B.
///
/// ```text
/// Relative to the start of the payload. The rows follow.
/// ```
pub(crate) mod legacy_ugii_segment_table {
    /// Offset of `version` (`u32`, little-endian). Spec §2.4.
    pub(crate) const VERSION: usize = 540;
    /// Stated value of `version` (`u32`). Spec §2.4.
    pub(crate) const VERSION_VALUE: u32 = 0x0000_0001;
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

/// Byte offsets for the `segment_table_row_16` record.
///
/// Spec §2. Record length 16 B.
///
/// ```text
/// The row of a table whose version is 1.
/// ```
pub(crate) mod segment_table_row_16 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 16;
    /// Offset of `offset` (`u32`, little-endian). Spec §2.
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

/// Byte offsets for the `extrefstream_handle_set_record` record.
///
/// Spec §9.1. Record length 25 B.
///
/// ```text
/// Fixed prefix only. `count - 1` occurrences of `e0 + handle:u32 BE` follow at +25, then a closing byte equal to `count`. `count` is the one-byte form of an object-id token; its two-byte form at +24 moves the handles by one byte and stands again behind them. Note the mixed lane: `n` is big-endian while the four ID slots are little-endian.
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

/// Byte offsets for the `om_section_prefix` record.
///
/// Spec §3.4. Record length 35 B.
///
/// ```text
/// Relative to the start of the section. The platform bytes begin after the length word. Their length and the following file name length determine the start of the nine header words.
/// ```
pub(crate) mod om_section_prefix {
    /// Stated value of `signature` (`bytes[8]`). Spec §3.4.
    pub(crate) const SIGNATURE_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `payload_size` (`u32`, big-endian). Spec §3.4.
    pub(crate) const PAYLOAD_SIZE: usize = 8;
    /// Offset of `marker` (`bytes[4]`). Spec §3.4.
    pub(crate) const MARKER: usize = 12;
    /// Stated value of `marker` (`bytes[4]`). Spec §3.4.
    pub(crate) const MARKER_VALUE: [u8; 4] = [0x4f, 0x4d, 0x01, 0x01];
    /// Offset of `frame_version` (`u32`, big-endian). Spec §3.4.
    pub(crate) const FRAME_VERSION: usize = 16;
    /// Offset of `platform_length` (`u32`, little-endian). Spec §3.4.
    pub(crate) const PLATFORM_LENGTH: usize = 31;
}

/// Byte offsets for the `om_section_words` record.
///
/// Spec §3.4. Record length 36 B.
///
/// ```text
/// Relative to the first byte after both length-prefixed texts. Places count from byte 12 of the section.
/// ```
pub(crate) mod om_section_words {
    /// Record length in bytes. Spec §3.4.
    pub(crate) const LEN: usize = 36;
    /// Offset of `record_count` (`u32`, little-endian). Spec §3.4.
    pub(crate) const RECORD_COUNT: usize = 0;
    /// Offset of `class_count` (`u32`, little-endian). Spec §3.4.
    pub(crate) const CLASS_COUNT: usize = 12;
    /// Offset of `row_count` (`u32`, little-endian). Spec §3.4.
    pub(crate) const ROW_COUNT: usize = 16;
    /// Offset of `row_table_place` (`u32`, little-endian). Spec §3.4.
    pub(crate) const ROW_TABLE_PLACE: usize = 32;
}

/// Byte offsets for the `om_section_words_before_10` record.
///
/// Spec §3.4. Record length 32 B.
///
/// ```text
/// Relative to the first byte after both length-prefixed texts. Places count from byte 12 of the section.
/// ```
pub(crate) mod om_section_words_before_10 {
    /// Record length in bytes. Spec §3.4.
    pub(crate) const LEN: usize = 32;
    /// Offset of `row_table_place` (`u32`, little-endian). Spec §3.4.
    pub(crate) const ROW_TABLE_PLACE: usize = 28;
}
