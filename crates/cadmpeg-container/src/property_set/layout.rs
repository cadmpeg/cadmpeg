// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/property_set.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `stream_header` record.
///
/// Spec §1. Record length 28 B.
pub(crate) mod stream_header {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 28;
    /// Offset of `byte_order` (`u16`, little-endian). Spec §1.
    pub(crate) const BYTE_ORDER: usize = 0;
    /// Stated value of `byte_order` (`u16`). Spec §1.
    pub(crate) const BYTE_ORDER_VALUE: u16 = 0xfffe;
    /// Offset of `version` (`u16`, little-endian). Spec §1.
    pub(crate) const VERSION: usize = 2;
    /// Offset of `system_identifier` (`u32`, little-endian). Spec §1.
    pub(crate) const SYSTEM_IDENTIFIER: usize = 4;
    /// Offset of `clsid` (`bytes[16]`). Spec §1.
    pub(crate) const CLSID: usize = 8;
    /// Offset of `section_count` (`u32`, little-endian). Spec §1.
    pub(crate) const SECTION_COUNT: usize = 24;
}

/// Byte offsets for the `section_entry` record.
///
/// Spec §1. Record length 20 B.
pub(crate) mod section_entry {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 20;
    /// Offset of `fmtid` (`bytes[16]`). Spec §1.
    pub(crate) const FMTID: usize = 0;
    /// Offset of `section_offset` (`u32`, little-endian). Spec §1.
    pub(crate) const SECTION_OFFSET: usize = 16;
}

/// Byte offsets for the `section_header` record.
///
/// Spec §2. Record length 8 B.
pub(crate) mod section_header {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `size` (`u32`, little-endian). Spec §2.
    pub(crate) const SIZE: usize = 0;
    /// Offset of `property_count` (`u32`, little-endian). Spec §2.
    pub(crate) const PROPERTY_COUNT: usize = 4;
}

/// Byte offsets for the `property_entry` record.
///
/// Spec §2. Record length 8 B.
pub(crate) mod property_entry {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `property_id` (`u32`, little-endian). Spec §2.
    pub(crate) const PROPERTY_ID: usize = 0;
    /// Offset of `value_offset` (`u32`, little-endian). Spec §2.
    pub(crate) const VALUE_OFFSET: usize = 4;
}

/// Byte offsets for the `value_header` record.
///
/// Spec §3. Record length 4 B.
pub(crate) mod value_header {
    /// Record length in bytes. Spec §3.
    pub(crate) const LEN: usize = 4;
    /// Offset of `type` (`u16`, little-endian). Spec §3.
    pub(crate) const TYPE: usize = 0;
    /// Offset of `padding` (`u16`, little-endian). Spec §3.
    pub(crate) const PADDING: usize = 2;
    /// Stated value of `padding` (`u16`). Spec §3.
    pub(crate) const PADDING_VALUE: u16 = 0x0000;
}

/// Byte offsets for the `dictionary_entry` record.
///
/// Spec §4. Record length 8 B.
pub(crate) mod dictionary_entry {
    /// Record length in bytes. Spec §4.
    pub(crate) const LEN: usize = 8;
    /// Offset of `property_id` (`u32`, little-endian). Spec §4.
    pub(crate) const PROPERTY_ID: usize = 0;
    /// Offset of `name_length` (`u32`, little-endian). Spec §4.
    pub(crate) const NAME_LENGTH: usize = 4;
}
