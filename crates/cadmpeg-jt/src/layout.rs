// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/jt.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `jt_document_header` record.
///
/// Spec §1. Record length 105 B.
///
/// ```text
/// JT 8 and JT 9 document header. Multi-byte fields use the file's declared byte_order (0 = little-endian, 1 = big-endian). Field offsets are derived by laying the ordered field list out from the header start.
/// ```
pub(crate) mod jt_document_header {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 105;
    /// Offset of `byte_order` (`u8`). Spec §1.
    pub(crate) const BYTE_ORDER: usize = 80;
    /// Offset of `reserved` (`u32`, little-endian). Spec §1.
    pub(crate) const RESERVED: usize = 81;
    /// Offset of `toc_offset` (`u32`, little-endian). Spec §1.
    pub(crate) const TOC_OFFSET: usize = 85;
    /// Offset of `lsg_segment_id` (`bytes[16]`). Spec §1.
    pub(crate) const LSG_SEGMENT_ID: usize = 89;
}

/// Byte offsets for the `jt_document_header_v10` record.
///
/// Spec §1. Record length 109 B.
///
/// ```text
/// JT 10+ document header with 64-bit toc_offset. Multi-byte fields use the file's declared byte_order. Field offsets are derived by laying the ordered field list out from the header start.
/// ```
pub(crate) mod jt_document_header_v10 {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 109;
    /// Offset of `toc_offset` (`u64`, little-endian). Spec §1.
    pub(crate) const TOC_OFFSET: usize = 85;
    /// Offset of `lsg_segment_id` (`bytes[16]`). Spec §1.
    pub(crate) const LSG_SEGMENT_ID: usize = 93;
}

/// Byte offsets for the `jt_toc_entry` record.
///
/// Spec §1. Record length 28 B.
pub(crate) mod jt_toc_entry {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 28;
}

/// Byte offsets for the `jt_toc_entry_v10` record.
///
/// Spec §1. Record length 32 B.
pub(crate) mod jt_toc_entry_v10 {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 32;
}

/// Byte offsets for the `jt_tristrip_shape_node_family_data` record.
///
/// Spec §4. Record length 100 B.
///
/// ```text
/// Offsets are derived by laying the spec's ordered field list out from the block start; the stated 100-byte total for vertex version 1 confirms the arithmetic. Vertex version 2 appends `version_2_vertex_bindings:u64 LE` and occupies 108 bytes.
/// ```
pub(crate) mod jt_tristrip_shape_node_family_data {
    /// Record length in bytes. Spec §4.
    pub(crate) const LEN: usize = 100;
    /// Offset of `shape_version` (`u16`, little-endian). Spec §4.
    pub(crate) const SHAPE_VERSION: usize = 0;
    /// Offset of `reserved_bounds` (`f32[6]`, little-endian). Spec §4.
    pub(crate) const RESERVED_BOUNDS: usize = 2;
    /// Offset of `untransformed_bounds` (`f32[6]`, little-endian). Spec §4.
    pub(crate) const UNTRANSFORMED_BOUNDS: usize = 26;
    /// Offset of `area` (`f32`, little-endian). Spec §4.
    pub(crate) const AREA: usize = 50;
    /// Offset of `vertex_count_range` (`i32[2]`, little-endian). Spec §4.
    pub(crate) const VERTEX_COUNT_RANGE: usize = 54;
    /// Offset of `node_count_range` (`i32[2]`, little-endian). Spec §4.
    pub(crate) const NODE_COUNT_RANGE: usize = 62;
    /// Offset of `polygon_count_range` (`i32[2]`, little-endian). Spec §4.
    pub(crate) const POLYGON_COUNT_RANGE: usize = 70;
    /// Offset of `memory_byte_len` (`u32`, little-endian). Spec §4.
    pub(crate) const MEMORY_BYTE_LEN: usize = 78;
    /// Offset of `compression_level` (`f32`, little-endian). Spec §4.
    pub(crate) const COMPRESSION_LEVEL: usize = 82;
    /// Offset of `vertex_version` (`u16`, little-endian). Spec §4.
    pub(crate) const VERTEX_VERSION: usize = 86;
    /// Offset of `vertex_bindings` (`u64`, little-endian). Spec §4.
    pub(crate) const VERTEX_BINDINGS: usize = 88;
    /// Offset of `vertex_quantization_bits` (`u8`). Spec §4.
    pub(crate) const VERTEX_QUANTIZATION_BITS: usize = 96;
    /// Offset of `normal_quantization_factor` (`u8`). Spec §4.
    pub(crate) const NORMAL_QUANTIZATION_FACTOR: usize = 97;
    /// Offset of `texture_quantization_bits` (`u8`). Spec §4.
    pub(crate) const TEXTURE_QUANTIZATION_BITS: usize = 98;
    /// Offset of `color_quantization_bits` (`u8`). Spec §4.
    pub(crate) const COLOR_QUANTIZATION_BITS: usize = 99;
}
