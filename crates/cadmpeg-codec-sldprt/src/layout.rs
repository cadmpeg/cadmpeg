// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/sldprt.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `hole_wizard_data_header` record.
///
/// Spec §Extrusion feature objects. Record length 18 B.
pub(crate) mod hole_wizard_data_header {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 18;
    /// Offset of `end_condition` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const END_CONDITION: usize = 0;
    /// Offset of `zero` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 4;
    /// Stated value of `zero` (`u16`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u16 = 0x0000;
    /// Offset of `depth` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const DEPTH: usize = 6;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 14;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `hole_wizard_second_data_form` record.
///
/// Spec §Extrusion feature objects. Record length 56 B.
pub(crate) mod hole_wizard_second_data_form {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 56;
    /// Offset of `first_sign` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_SIGN: usize = 0;
    /// Stated value of `first_sign` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const FIRST_SIGN_VALUE: f64 = -1.0;
    /// Offset of `first_unit` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_UNIT: usize = 8;
    /// Stated value of `first_unit` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const FIRST_UNIT_VALUE: f64 = 1.0;
    /// Offset of `second_unit` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_UNIT: usize = 16;
    /// Stated value of `second_unit` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const SECOND_UNIT_VALUE: f64 = 1.0;
    /// Offset of `second_sign` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_SIGN: usize = 24;
    /// Stated value of `second_sign` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const SECOND_SIGN_VALUE: f64 = -1.0;
    /// Offset of `separator` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SEPARATOR: usize = 32;
    /// Stated value of `separator` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SEPARATOR_VALUE: u32 = 0x0000_0000;
    /// Offset of `first_identifier` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_IDENTIFIER: usize = 36;
    /// Offset of `depth` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const DEPTH: usize = 44;
    /// Stated value of `depth` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const DEPTH_VALUE: f64 = 0.0;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 52;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `hole_wizard_catalog_tail` record.
///
/// Spec §Extrusion feature objects. Record length 20 B.
pub(crate) mod hole_wizard_catalog_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 20;
    /// Offset of `first_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE: usize = 0;
    /// Stated value of `first_one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ONE: usize = 4;
    /// Stated value of `second_one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL: usize = 8;
    /// Stated value of `sentinel` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL_VALUE: u32 = 0xffff_ffff;
}

/// Byte offsets for the `hole_wizard_catalog_tail_short` record.
///
/// Spec §Extrusion feature objects. Record length 12 B.
///
/// ```text
/// The same prefix where the eight native bytes are absent, in a file that states a `swVersion` below 10000, and the `ff fe ff` string marker of the long form does not follow it. The next object or the end of the stream follows it at once.
/// ```
pub(crate) mod hole_wizard_catalog_tail_short {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 12;
    /// Offset of `first_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE: usize = 0;
    /// Stated value of `first_one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ONE: usize = 4;
    /// Stated value of `second_one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL: usize = 8;
    /// Stated value of `sentinel` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL_VALUE: u32 = 0xffff_ffff;
}

/// Byte offsets for the `feature_input_shifted_scalar_trailer` record.
///
/// Spec §2. Record length 35 B.
///
/// ```text
/// The value-only scalar's fixed trailer prefix. Variable-count feature_input_operand_cell12 records follow at +35.
/// ```
pub(crate) mod feature_input_shifted_scalar_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 35;
    /// Offset of `zero_prefix` (`bytes[3]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 0;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 3;
    /// Offset of `zero_object_tail` (`bytes[14]`). Spec §2.
    pub(crate) const ZERO_OBJECT_TAIL: usize = 7;
    /// Offset of `layout_marker` (`bytes[6]`). Spec §2.
    pub(crate) const LAYOUT_MARKER: usize = 21;
    /// Offset of `role` (`u8`). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Offset of `zero_tail` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 28;
}

/// Byte offsets for the `feature_input_padded_scalar_cell` record.
///
/// Spec §2. Record length 19 B.
///
/// ```text
/// Offsets from the end of the 14-byte value-only header: the 18-byte header's last four bytes, the f64, and the opening of a trailer of the first form.
/// ```
pub(crate) mod feature_input_padded_scalar_cell {
    /// Offset of `padding` (`bytes[4]`). Spec §2.
    pub(crate) const PADDING: usize = 0;
    /// Offset of `value` (`f64`, little-endian). Spec §2.
    pub(crate) const VALUE: usize = 4;
    /// Offset of `trailer_zero_prefix` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_ZERO_PREFIX: usize = 12;
}

/// Byte offsets for the `feature_input_class_reference_trailer` record.
///
/// Spec §2. Record length 3 B.
///
/// ```text
/// The opening of a padded value-only scalar's trailer of the second form, at the padded cell's trailer offset. A class declaration's `ff ff` marker can stand where the token is.
/// ```
pub(crate) mod feature_input_class_reference_trailer {
    /// Offset of `zero` (`u8`). Spec §2.
    pub(crate) const ZERO: usize = 0;
    /// Offset of `class_reference` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_REFERENCE: usize = 1;
}

/// Byte offsets for the `feature_input_padded_sketch_trailer` record.
///
/// Spec §2. Record length 45 B.
///
/// ```text
/// Offsets from the end of the f64 behind the zero-padded 22-byte header, in a lane that writes that header. The decoder reads the operand cells and no role.
/// ```
pub(crate) mod feature_input_padded_sketch_trailer {
    /// Offset of `zero_prefix` (`bytes[3]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 0;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 3;
    /// Offset of `zero_object_tail` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_OBJECT_TAIL: usize = 7;
    /// Offset of `layout_marker` (`bytes[6]`). Spec §2.
    pub(crate) const LAYOUT_MARKER: usize = 15;
    /// Offset of `flag` (`u8`). Spec §2.
    pub(crate) const FLAG: usize = 21;
    /// Offset of `zero_tail` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 22;
    /// Offset of `first_operand` (`bytes[8]`). Spec §2.
    pub(crate) const FIRST_OPERAND: usize = 29;
    /// Offset of `second_operand` (`bytes[8]`). Spec §2.
    pub(crate) const SECOND_OPERAND: usize = 37;
}

/// Byte offsets for the `feature_input_operand_cell12` record.
///
/// Spec §2. Record length 12 B.
///
/// ```text
/// Primary and legacy named-scalar operand cell. A lane-local class declaration can begin immediately after this cell.
/// ```
pub(crate) mod feature_input_operand_cell12 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 12;
    /// Offset of `class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_TOKEN: usize = 0;
    /// Offset of `marker_address` (`u16`, little-endian). Spec §2.
    pub(crate) const MARKER_ADDRESS: usize = 2;
    /// Offset of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL: usize = 4;
    /// Offset of `zero_trailer` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 8;
}

/// Byte offsets for the `feature_input_scalar_class_prefix` record.
///
/// Spec §2. Record length 8 B.
///
/// ```text
/// The relation and parameter classes of a sketch dimension's named scalar in the token form; the scalar's name record begins at +8. The parameter-class token at +6 is the two bytes before the name record of every named scalar in the token form. A relation class declared in place ends at +2, and the zero u32 at +2 and the parameter-class token at +6 follow it.
/// ```
pub(crate) mod feature_input_scalar_class_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `relation_class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const RELATION_CLASS_TOKEN: usize = 0;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO: usize = 2;
    /// Offset of `parameter_class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const PARAMETER_CLASS_TOKEN: usize = 6;
}

/// Byte offsets for the `outer_header` record.
///
/// Spec §1.1. Record length 8 B.
pub(crate) mod outer_header {
    /// Record length in bytes. Spec §1.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `version` (`u32`, big-endian). Spec §1.1.
    pub(crate) const VERSION: usize = 4;
}

/// Byte offsets for the `block_frame_header` record.
///
/// Spec §1.1. Record length 26 B.
///
/// ```text
/// Marker-relative zero-extra-length projection of the native ZIP local header; the marker starts four bytes after the substituted local signature. Names and compressed bytes follow this prefix. Existing constant names denote packed ZIP fields.
/// ```
pub(crate) mod block_frame_header {
    /// Record length in bytes. Spec §1.1.
    pub(crate) const LEN: usize = 26;
    /// Stated value of `marker` (`bytes[6]`). Spec §1.1.
    pub(crate) const MARKER_VALUE: [u8; 6] = [0x14, 0x00, 0x06, 0x00, 0x08, 0x00];
    /// Offset of `type_id` (`u32`, little-endian). Spec §1.1.
    pub(crate) const TYPE_ID: usize = 6;
    /// Offset of `crc32` (`u32`, little-endian). Spec §1.1.
    pub(crate) const CRC32: usize = 10;
    /// Offset of `comp_sz` (`u32`, little-endian). Spec §1.1.
    pub(crate) const COMP_SZ: usize = 14;
    /// Offset of `uncomp_sz` (`u32`, little-endian). Spec §1.1.
    pub(crate) const UNCOMP_SZ: usize = 18;
    /// Offset of `pre_sz` (`u32`, little-endian). Spec §1.1.
    pub(crate) const PRE_SZ: usize = 22;
}

/// Byte offsets for the `cache_cell_header` record.
///
/// Spec §1.2. Record length 26 B.
///
/// ```text
/// Marker-relative prefix. Its packed time/date word copies an attached physical successor local member; it is not selected through the decoded cell name.
/// ```
pub(crate) mod cache_cell_header {
    /// Record length in bytes. Spec §1.2.
    pub(crate) const LEN: usize = 26;
    /// Offset of `two_l` (`u32`, little-endian). Spec §1.2.
    pub(crate) const TWO_L: usize = 10;
    /// Offset of `half_l` (`u32`, little-endian). Spec §1.2.
    pub(crate) const HALF_L: usize = 14;
    /// Offset of `l` (`u32`, little-endian). Spec §1.2.
    pub(crate) const L: usize = 18;
    /// Offset of `name_len` (`u32`, little-endian). Spec §1.2.
    pub(crate) const NAME_LEN: usize = 22;
}

/// Byte offsets for the `tail_directory_entry` record.
///
/// Spec §1.3. Record length 40 B.
///
/// ```text
/// Compatibility scan projection for an empty local member with zero extra length. It is a subset of central-directory fields, not a separate native record family. Bytes after the name belong to the following central record or other archive structure.
/// ```
pub(crate) mod tail_directory_entry {
    /// Record length in bytes. Spec §1.3.
    pub(crate) const LEN: usize = 40;
    /// Offset of `type_id` (`u32`, little-endian). Spec §1.3.
    pub(crate) const TYPE_ID: usize = 6;
    /// Offset of `zero_at_10` (`u32`, little-endian). Spec §1.3.
    pub(crate) const ZERO_AT_10: usize = 10;
    /// Offset of `size` (`u32`, little-endian). Spec §1.3.
    pub(crate) const SIZE: usize = 14;
    /// Offset of `zero_at_18` (`u32`, little-endian). Spec §1.3.
    pub(crate) const ZERO_AT_18: usize = 18;
    /// Offset of `name_len` (`u32`, little-endian). Spec §1.3.
    pub(crate) const NAME_LEN: usize = 22;
    /// Offset of `descriptor` (`bytes[14]`). Spec §1.3.
    pub(crate) const DESCRIPTOR: usize = 26;
}

/// Byte offsets for the `zip_central_header` record.
///
/// Spec §1.3. Record length 46 B.
///
/// ```text
/// Complete ZIP central header from its substituted signature. Name, extra bytes, then comment follow. Local offset is relative to archive base at absolute file offset 8.
/// ```
pub(crate) mod zip_central_header {
    /// Record length in bytes. Spec §1.3.
    pub(crate) const LEN: usize = 46;
    /// Offset of `version_made_by` (`u16`, little-endian). Spec §1.3.
    pub(crate) const VERSION_MADE_BY: usize = 4;
    /// Offset of `version_needed` (`u16`, little-endian). Spec §1.3.
    pub(crate) const VERSION_NEEDED: usize = 6;
    /// Offset of `comp_sz` (`u32`, little-endian). Spec §1.3.
    pub(crate) const COMP_SZ: usize = 20;
    /// Offset of `name_len` (`u16`, little-endian). Spec §1.3.
    pub(crate) const NAME_LEN: usize = 28;
    /// Offset of `extra_len` (`u16`, little-endian). Spec §1.3.
    pub(crate) const EXTRA_LEN: usize = 30;
    /// Offset of `comment_len` (`u16`, little-endian). Spec §1.3.
    pub(crate) const COMMENT_LEN: usize = 32;
    /// Offset of `disk_start` (`u16`, little-endian). Spec §1.3.
    pub(crate) const DISK_START: usize = 34;
    /// Offset of `local_offset` (`u32`, little-endian). Spec §1.3.
    pub(crate) const LOCAL_OFFSET: usize = 42;
}

/// Byte offsets for the `zip_central_descriptor` record.
///
/// Spec §1.3. Record length 14 B.
///
/// ```text
/// Final fourteen fixed bytes of a ZIP central header, beginning at central signature plus 32.
/// ```
pub(crate) mod zip_central_descriptor {
    /// Offset of `local_offset` (`u32`, little-endian). Spec §1.3.
    pub(crate) const LOCAL_OFFSET: usize = 10;
}

/// Byte offsets for the `zlb_wrapper_header` record.
///
/// Spec §1. Record length 24 B.
///
/// ```text
/// Fixed prefix only; the zlib member follows and an 8-byte trailer closes the wrapper.
/// ```
pub(crate) mod zlb_wrapper_header {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 24;
    /// Stated value of `magic` (`bytes[16]`). Spec §1.
    pub(crate) const MAGIC_VALUE: [u8; 16] = [
        0x23, 0x1d, 0xd5, 0x71, 0xda, 0x81, 0x48, 0xa2, 0xa8, 0x58, 0x98, 0xb2, 0x1b, 0x89, 0xef,
        0x99,
    ];
    /// Offset of `zlib_member_size` (`u32`, little-endian). Spec §1.
    pub(crate) const ZLIB_MEMBER_SIZE: usize = 20;
}

/// Byte offsets for the `parasolid_chain_section_header` record.
///
/// Spec §1. Record length 20 B.
///
/// ```text
/// The chain length is followed by the wrapper magic; frame headers and zero padding follow.
/// ```
pub(crate) mod parasolid_chain_section_header {
    /// Offset of `magic` (`bytes[16]`). Spec §1.
    pub(crate) const MAGIC: usize = 4;
}

/// Byte offsets for the `parasolid_chain_frame_header` record.
///
/// Spec §1. Record length 8 B.
///
/// ```text
/// The zlib member immediately follows this fixed header and occupies the declared member size.
/// ```
pub(crate) mod parasolid_chain_frame_header {
    /// Record length in bytes. Spec §1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `uncompressed_size` (`u32`, little-endian). Spec §1.
    pub(crate) const UNCOMPRESSED_SIZE: usize = 0;
    /// Offset of `zlib_member_size` (`u32`, little-endian). Spec §1.
    pub(crate) const ZLIB_MEMBER_SIZE: usize = 4;
}

/// Byte offsets for the `current_extended_zero_tail_92_profile_curve` record.
///
/// Spec §2. Record length 92 B.
///
/// ```text
/// Endpoint values are zero-based positions in the feature-owned coordinate-bearing geometry roster; the following bytes may be relation payload.
/// ```
pub(crate) mod current_extended_zero_tail_92_profile_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 92;
    /// Offset of `header` (`bytes[12]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Stated value of `header` (`bytes[12]`). Spec §2.
    pub(crate) const HEADER_VALUE: [u8; 12] = [
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x80, 0xbf,
    ];
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Stated value of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS_VALUE: [u8; 4] = [0x04, 0x00, 0x02, 0x00];
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 29;
    /// Stated value of `state` (`u16`). Spec §2.
    pub(crate) const STATE_VALUE: u16 = 0x0001;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Stated value of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR_VALUE: [u8; 8] = [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00];
    /// Offset of `state_scalar` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_SCALAR: usize = 48;
    /// Stated value of `state_scalar` (`f64`). Spec §2.
    pub(crate) const STATE_SCALAR_VALUE: f64 = 1.0;
    /// Offset of `zero_endpoint_prefix` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 56;
    /// Stated value of `zero_endpoint_prefix` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX_VALUE: [u8; 8] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 64;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 66;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 68;
    /// Stated value of `endpoint_selector` (`u32`). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR_VALUE: u32 = 0x0000_0001;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 72;
    /// Stated value of `signed_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `zero_tail` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 80;
    /// Stated value of `zero_tail` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_TAIL_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `extended_wide_104_profile_curve` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// The endpoint fields are zero-based ordinals in the feature-owned coordinate-bearing geometry roster.
/// ```
pub(crate) mod extended_wide_104_profile_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 104;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `zero_endpoint_prefix` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 56;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 64;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 68;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 72;
    /// Offset of `zero_trailer_prefix` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TRAILER_PREFIX: usize = 80;
    /// Offset of `trailer_tag0` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_TAG0: usize = 88;
    /// Offset of `trailer_tag1` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_TAG1: usize = 92;
    /// Offset of `zero_trailer_suffix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TRAILER_SUFFIX: usize = 96;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 100;
}

/// Byte offsets for the `legacy_wide_112_profile_roster_curve` record.
///
/// Spec §2. Record length 112 B.
///
/// ```text
/// The endpoint fields are zero-based ordinals in the complete feature-owned coordinate-bearing geometry roster; this state-zero trailer is distinct from the object-index wide curve trailer.
/// ```
pub(crate) mod legacy_wide_112_profile_roster_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 112;
    /// Offset of `trailer_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SELECTOR: usize = 80;
    /// Offset of `local_state` (`u16`, little-endian). Spec §2.
    pub(crate) const LOCAL_STATE: usize = 84;
    /// Offset of `reference_sentinels` (`i32[4]`, little-endian). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 86;
    /// Offset of `zero_trailer` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 102;
    /// Offset of `identity_first` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_FIRST: usize = 104;
    /// Offset of `identity_second` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_SECOND: usize = 108;
}

/// Byte offsets for the `legacy_wide_104_profile_roster_curve` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// The endpoint fields are zero-based ordinals in the complete feature-owned coordinate-bearing geometry roster.
/// ```
pub(crate) mod legacy_wide_104_profile_roster_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 104;
    /// Offset of `zero_trailer_prefix` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TRAILER_PREFIX: usize = 80;
    /// Offset of `local_id` (`u32`, little-endian). Spec §2.
    pub(crate) const LOCAL_ID: usize = 88;
    /// Offset of `zero_trailer_gap` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TRAILER_GAP: usize = 92;
    /// Offset of `trailer_tag` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_TAG: usize = 96;
    /// Offset of `next_object_index` (`u32`, little-endian). Spec §2.
    pub(crate) const NEXT_OBJECT_INDEX: usize = 100;
}

/// Byte offsets for the `extended_geometry_104_indexed_arc` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// Distinct endpoint indices define a minor arc; equal endpoint indices use the extended full-circle layout.
/// ```
pub(crate) mod extended_geometry_104_indexed_arc {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 104;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Offset of `signed_radius_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR: usize = 64;
    /// Offset of `arc_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const ARC_SELECTOR: usize = 72;
    /// Offset of `center_index` (`u16`, little-endian). Spec §2.
    pub(crate) const CENTER_INDEX: usize = 76;
    /// Offset of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 78;
    /// Offset of `terminator` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINATOR: usize = 94;
    /// Offset of `trailer_identities` (`u32[2]`, little-endian). Spec §2.
    pub(crate) const TRAILER_IDENTITIES: usize = 96;
}

/// Byte offsets for the `extended_geometry_104_indexed_circle` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// Equal radial indices use the explicit center index in the complete coordinate-bearing geometry roster.
/// ```
pub(crate) mod extended_geometry_104_indexed_circle {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 104;
    /// Offset of `radial_index` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX: usize = 56;
    /// Offset of `radial_index_repeat` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX_REPEAT: usize = 58;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Offset of `signed_radius_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR: usize = 64;
    /// Offset of `arc_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const ARC_SELECTOR: usize = 72;
    /// Offset of `center_index` (`u16`, little-endian). Spec §2.
    pub(crate) const CENTER_INDEX: usize = 76;
    /// Offset of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 78;
    /// Offset of `terminator` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINATOR: usize = 94;
}

/// Byte offsets for the `current_profile_104_indexed_circle` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// The repeated radial index uses the unique direct-object or one-based point-roster resolution rule.
/// ```
pub(crate) mod current_profile_104_indexed_circle {
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Stated value of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS_VALUE: [u8; 4] = [0x04, 0x00, 0x02, 0x00];
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 29;
    /// Stated value of `state` (`u16`). Spec §2.
    pub(crate) const STATE_VALUE: u16 = 0x0001;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Stated value of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR_VALUE: [u8; 8] = [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00];
    /// Offset of `state_scalar` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_SCALAR: usize = 48;
    /// Stated value of `state_scalar` (`f64`). Spec §2.
    pub(crate) const STATE_SCALAR_VALUE: f64 = 1.0;
    /// Offset of `radial_index` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX: usize = 56;
    /// Offset of `radial_index_repeat` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX_REPEAT: usize = 58;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Stated value of `endpoint_selector` (`u32`). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR_VALUE: u32 = 0x0000_0001;
    /// Offset of `signed_radius_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR: usize = 64;
    /// Stated value of `signed_radius_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `arc_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const ARC_SELECTOR: usize = 72;
    /// Offset of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 78;
    /// Stated value of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS_VALUE: [u8; 16] = [
        0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff,
        0xff,
    ];
    /// Offset of `terminator` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINATOR: usize = 94;
    /// Stated value of `terminator` (`u16`). Spec §2.
    pub(crate) const TERMINATOR_VALUE: u16 = 0x0000;
}

/// Byte offsets for the `current_profile_circle_dimension` record.
///
/// Spec §2. Record length 145 B.
///
/// ```text
/// The repeated one-based point-roster index selects the radial point; the first point is the center.
/// ```
pub(crate) mod current_profile_circle_dimension {
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Stated value of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS_VALUE: [u8; 4] = [0x04, 0x00, 0x02, 0x00];
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 29;
    /// Stated value of `state` (`u16`). Spec §2.
    pub(crate) const STATE_VALUE: u16 = 0x0001;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Stated value of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR_VALUE: [u8; 8] = [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00];
    /// Offset of `state_scalar` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_SCALAR: usize = 48;
    /// Stated value of `state_scalar` (`f64`). Spec §2.
    pub(crate) const STATE_SCALAR_VALUE: f64 = 1.0;
    /// Offset of `radial_index` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX: usize = 56;
    /// Offset of `radial_index_repeat` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_INDEX_REPEAT: usize = 58;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Stated value of `endpoint_selector` (`u32`). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR_VALUE: u32 = 0x0000_0001;
    /// Offset of `signed_radius_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR: usize = 64;
    /// Stated value of `signed_radius_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `arc_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const ARC_SELECTOR: usize = 72;
    /// Offset of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 78;
    /// Stated value of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS_VALUE: [u8; 16] = [
        0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff, 0xff, 0xfe, 0xff, 0xff,
        0xff,
    ];
    /// Offset of `zero_trailer` (`bytes[32]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 94;
    /// Stated value of `zero_trailer` (`bytes[32]`). Spec §2.
    pub(crate) const ZERO_TRAILER_VALUE: [u8; 32] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    /// Offset of `dimension_kind` (`u16`, little-endian). Spec §2.
    pub(crate) const DIMENSION_KIND: usize = 126;
    /// Offset of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER: usize = 128;
    /// Stated value of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER_VALUE: [u8; 4] = [0xff, 0xff, 0x01, 0x00];
    /// Offset of `class_length` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_LENGTH: usize = 132;
    /// Stated value of `class_length` (`u16`). Spec §2.
    pub(crate) const CLASS_LENGTH_VALUE: u16 = 0x000b;
    /// Offset of `class_name` (`bytes[11]`). Spec §2.
    pub(crate) const CLASS_NAME: usize = 134;
    /// Stated value of `class_name` (`bytes[11]`). Spec §2.
    pub(crate) const CLASS_NAME_VALUE: [u8; 11] = *b"sgCircleDim";
}

/// Byte offsets for the `extended_profile_104_indexed_arc` record.
///
/// Spec §2. Record length 104 B.
///
/// ```text
/// Distinct endpoint indices define a minor arc; one less than the smaller endpoint index selects the center under the profile-locus fallback rules.
/// ```
pub(crate) mod extended_profile_104_indexed_arc {
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Offset of `signed_radius_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_RADIUS_SELECTOR: usize = 64;
    /// Offset of `arc_selector` (`i32`, little-endian). Spec §2.
    pub(crate) const ARC_SELECTOR: usize = 72;
    /// Offset of `reference_sentinels` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINELS: usize = 78;
    /// Offset of `terminator` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINATOR: usize = 94;
}

/// Byte offsets for the `extended_profile_terminal_102_indexed_arc` record.
///
/// Spec §2. Record length 102 B.
///
/// ```text
/// The terminal record uses the same center resolution as the 104-byte compact indexed profile arc and has no following sketch marker.
/// ```
pub(crate) mod extended_profile_terminal_102_indexed_arc {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 102;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `zero_tail` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 94;
}

/// Byte offsets for the `compact_legacy_140_relation_display_curve` record.
///
/// Spec §2. Record length 140 B.
///
/// ```text
/// The endpoint ordinals use the complete feature-local marker roster; relation endpoints make this a display carrier.
/// ```
pub(crate) mod compact_legacy_140_relation_display_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 140;
    /// Offset of `marker` (`bytes[5]`). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Stated value of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `shared_selector` (`bytes[4]`). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Stated value of `shared_selector` (`bytes[4]`). Spec §2.
    pub(crate) const SHARED_SELECTOR_VALUE: [u8; 4] = [0x00, 0x00, 0x80, 0xbf];
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Stated value of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS_VALUE: [u8; 4] = [0x04, 0x00, 0x02, 0x00];
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 29;
    /// Stated value of `state` (`u16`). Spec §2.
    pub(crate) const STATE_VALUE: u16 = 0x0001;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Stated value of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR_VALUE: [u8; 8] = [0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00];
    /// Offset of `state_scalar` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_SCALAR: usize = 48;
    /// Stated value of `state_scalar` (`f64`). Spec §2.
    pub(crate) const STATE_SCALAR_VALUE: f64 = 1.0;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 58;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Stated value of `endpoint_selector` (`u32`). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR_VALUE: u32 = 0x0000_0001;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Stated value of `signed_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `continuation_padding` (`bytes[48]`). Spec §2.
    pub(crate) const CONTINUATION_PADDING: usize = 72;
    /// Offset of `continuation_kind` (`u16`, little-endian). Spec §2.
    pub(crate) const CONTINUATION_KIND: usize = 120;
    /// Offset of `continuation_selector` (`bytes[2]`). Spec §2.
    pub(crate) const CONTINUATION_SELECTOR: usize = 122;
    /// Offset of `zero_selector_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_PREFIX: usize = 124;
    /// Stated value of `zero_selector_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_PREFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `relation_selectors` (`bytes[4]`). Spec §2.
    pub(crate) const RELATION_SELECTORS: usize = 128;
    /// Offset of `continuation_tail` (`bytes[8]`). Spec §2.
    pub(crate) const CONTINUATION_TAIL: usize = 132;
    /// Stated value of `continuation_tail` (`bytes[8]`). Spec §2.
    pub(crate) const CONTINUATION_TAIL_VALUE: [u8; 8] =
        [0xff, 0xfe, 0xff, 0x02, 0x44, 0x00, 0x31, 0x00];
}

/// Byte offsets for the `extended_selector44_indexed_line_continuation` record.
///
/// Spec §2. Record length 84 B.
///
/// ```text
/// The endpoint fields are zero-based indices in the feature-owned coordinate-bearing point roster.
/// ```
pub(crate) mod extended_selector44_indexed_line_continuation {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 84;
    /// Offset of `continuation_header` (`bytes[9]`). Spec §2.
    pub(crate) const CONTINUATION_HEADER: usize = 39;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 58;
    /// Offset of `endpoint_selector` (`u32`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SELECTOR: usize = 60;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Offset of `continuation_body` (`bytes[12]`). Spec §2.
    pub(crate) const CONTINUATION_BODY: usize = 72;
}

/// Byte offsets for the `extended_selector44_indexed_line_control_terminal` record.
///
/// Spec §2. Record length 170 B.
///
/// ```text
/// The endpoint fields are zero-based indices in the feature-owned coordinate-bearing point roster.
/// ```
pub(crate) mod extended_selector44_indexed_line_control_terminal {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 170;
    /// Offset of `terminal_prefix` (`bytes[9]`). Spec §2.
    pub(crate) const TERMINAL_PREFIX: usize = 39;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `terminal_padding` (`bytes[70]`). Spec §2.
    pub(crate) const TERMINAL_PADDING: usize = 72;
    /// Offset of `terminal_tag` (`bytes[2]`). Spec §2.
    pub(crate) const TERMINAL_TAG: usize = 142;
    /// Offset of `terminal_suffix` (`bytes[10]`). Spec §2.
    pub(crate) const TERMINAL_SUFFIX: usize = 144;
    /// Offset of `control_sequence` (`bytes[16]`). Spec §2.
    pub(crate) const CONTROL_SEQUENCE: usize = 154;
}

/// Byte offsets for the `legacy_140_single_incidence_profile_point` record.
///
/// Spec §2. Record length 140 B.
///
/// ```text
/// The record emits a point. The fixed layout includes the single-incidence and shared-f32 variants with their complete identity trailers.
/// ```
pub(crate) mod legacy_140_single_incidence_profile_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 140;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 56;
    /// Offset of `coordinate_first` (`f64`, little-endian). Spec §2.
    pub(crate) const COORDINATE_FIRST: usize = 58;
    /// Offset of `zero_link_prefix` (`u16`, little-endian). Spec §2.
    pub(crate) const ZERO_LINK_PREFIX: usize = 74;
    /// Offset of `link_state` (`u16`, little-endian). Spec §2.
    pub(crate) const LINK_STATE: usize = 76;
    /// Offset of `incidence_cell` (`bytes[12]`). Spec §2.
    pub(crate) const INCIDENCE_CELL: usize = 78;
    /// Offset of `link_terminator` (`bytes[6]`). Spec §2.
    pub(crate) const LINK_TERMINATOR: usize = 90;
    /// Offset of `trailer_prefix` (`bytes[32]`). Spec §2.
    pub(crate) const TRAILER_PREFIX: usize = 96;
}

/// Byte offsets for the `legacy_144_single_incidence_profile_point` record.
///
/// Spec §2. Record length 144 B.
///
/// ```text
/// The record emits a point. Its terminal identity and next-marker boundary are four bytes beyond the 140-byte shared-f32 form.
/// ```
pub(crate) mod legacy_144_single_incidence_profile_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 144;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `sentinel` (`f32`, little-endian). Spec §2.
    pub(crate) const SENTINEL: usize = 13;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_prefix` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 21;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `zero_state` (`u16`, little-endian). Spec §2.
    pub(crate) const ZERO_STATE: usize = 29;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `zero_state_prefix` (`bytes[9]`). Spec §2.
    pub(crate) const ZERO_STATE_PREFIX: usize = 39;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 56;
    /// Offset of `coordinate_first` (`f64`, little-endian). Spec §2.
    pub(crate) const COORDINATE_FIRST: usize = 58;
    /// Offset of `zero_link_prefix` (`u16`, little-endian). Spec §2.
    pub(crate) const ZERO_LINK_PREFIX: usize = 74;
    /// Offset of `link_state` (`u16`, little-endian). Spec §2.
    pub(crate) const LINK_STATE: usize = 76;
    /// Offset of `incidence_cell` (`bytes[12]`). Spec §2.
    pub(crate) const INCIDENCE_CELL: usize = 78;
    /// Offset of `zero_post_cell` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_POST_CELL: usize = 90;
    /// Offset of `link_terminator` (`bytes[6]`). Spec §2.
    pub(crate) const LINK_TERMINATOR: usize = 94;
    /// Offset of `trailer_prefix` (`bytes[40]`). Spec §2.
    pub(crate) const TRAILER_PREFIX: usize = 100;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 140;
}

/// Byte offsets for the `extended_geometry_locus_96_construction_line` record.
///
/// Spec §2. Record length 96 B.
///
/// ```text
/// The endpoint fields are direct feature-local object identifiers.
/// ```
pub(crate) mod extended_geometry_locus_96_construction_line {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 96;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 60;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Offset of `zero_selector_trailer` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_TRAILER: usize = 72;
    /// Offset of `tail_tag` (`bytes[4]`). Spec §2.
    pub(crate) const TAIL_TAG: usize = 80;
    /// Offset of `zero_tail_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TAIL_PREFIX: usize = 84;
    /// Offset of `identity_first` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_FIRST: usize = 88;
    /// Offset of `identity_second` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_SECOND: usize = 92;
}

/// Byte offsets for the `compact_legacy_96_profile_roster_curve` record.
///
/// Spec §2. Record length 96 B.
///
/// ```text
/// The endpoint fields are zero-based ordinals in the complete feature-local coordinate-bearing geometry-marker roster.
/// ```
pub(crate) mod compact_legacy_96_profile_roster_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 96;
    /// Offset of `marker` (`bytes[5]`). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `shared_selector` (`f32`, little-endian). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Stated value of `shared_selector` (`f32`). Spec §2.
    pub(crate) const SHARED_SELECTOR_VALUE: f32 = -1.0;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0001;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Stated value of `state_at_29` (`u16`). Spec §2.
    pub(crate) const STATE_AT_29_VALUE: u16 = 0x0000;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Stated value of `state_value` (`f64`). Spec §2.
    pub(crate) const STATE_VALUE_VALUE: f64 = 1.0;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 58;
    /// Offset of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 60;
    /// Stated value of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Stated value of `signed_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `zero_selector_trailer` (`bytes[10]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_TRAILER: usize = 72;
    /// Stated value of `zero_selector_trailer` (`bytes[10]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_TRAILER_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `tail_state` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_STATE: usize = 82;
    /// Offset of `tail_state_prefix` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_STATE_PREFIX: usize = 84;
    /// Stated value of `tail_state_prefix` (`u16`). Spec §2.
    pub(crate) const TAIL_STATE_PREFIX_VALUE: u16 = 0x0000;
    /// Offset of `tail_state_marker` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_STATE_MARKER: usize = 86;
    /// Stated value of `tail_state_marker` (`u16`). Spec §2.
    pub(crate) const TAIL_STATE_MARKER_VALUE: u16 = 0x0001;
    /// Offset of `zero_tail_identity` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_TAIL_IDENTITY: usize = 88;
    /// Stated value of `zero_tail_identity` (`u32`). Spec §2.
    pub(crate) const ZERO_TAIL_IDENTITY_VALUE: u32 = 0x0000_0000;
    /// Offset of `one_tail_identity` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE_TAIL_IDENTITY: usize = 92;
    /// Stated value of `one_tail_identity` (`u32`). Spec §2.
    pub(crate) const ONE_TAIL_IDENTITY_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `compact_legacy_84_construction_line` record.
///
/// Spec §2. Record length 84 B.
///
/// ```text
/// The endpoint fields are direct feature-local point-object identifiers.
/// ```
pub(crate) mod compact_legacy_84_construction_line {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 84;
    /// Offset of `marker` (`bytes[5]`). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `shared_selector` (`bytes[4]`). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0002;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0002;
    /// Offset of `state_at_29` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE_AT_29: usize = 29;
    /// Stated value of `state_at_29` (`u16`). Spec §2.
    pub(crate) const STATE_AT_29_VALUE: u16 = 0x0000;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Stated value of `state_value` (`f64`). Spec §2.
    pub(crate) const STATE_VALUE_VALUE: f64 = 1.0;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 58;
    /// Offset of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 60;
    /// Stated value of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Stated value of `signed_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `trailer_state` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_STATE: usize = 72;
    /// Offset of `identity_first` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_FIRST: usize = 76;
    /// Offset of `identity_second` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_SECOND: usize = 80;
}

/// Byte offsets for the `compact_legacy_84_coordinate_roster_curve` record.
///
/// Spec §2. Record length 84 B.
///
/// ```text
/// The endpoint fields are zero-based ordinals in the complete feature-local coordinate-bearing marker roster.
/// ```
pub(crate) mod compact_legacy_84_coordinate_roster_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 84;
    /// Offset of `marker` (`bytes[5]`). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `shared_selector` (`bytes[4]`). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Stated value of `state_value` (`f64`). Spec §2.
    pub(crate) const STATE_VALUE_VALUE: f64 = 1.0;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 56;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 58;
    /// Offset of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX: usize = 60;
    /// Stated value of `zero_endpoint_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_ENDPOINT_PREFIX_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 64;
    /// Stated value of `signed_selector` (`f64`). Spec §2.
    pub(crate) const SIGNED_SELECTOR_VALUE: f64 = -1.0;
    /// Offset of `trailer_state` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_STATE: usize = 72;
    /// Offset of `identity_first` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_FIRST: usize = 76;
    /// Offset of `identity_second` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_SECOND: usize = 80;
}

/// Byte offsets for the `compact_legacy_68_profile_variant_curve` record.
///
/// Spec §2. Record length 68 B.
///
/// ```text
/// The role-1 profile-body variant uses u16 24 at +33 and carries two feature-local trailer object values.
/// ```
pub(crate) mod compact_legacy_68_profile_variant_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 68;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 42;
    /// Offset of `selector_value` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR_VALUE: usize = 46;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 50;
    /// Offset of `tail_zero_first` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_ZERO_FIRST: usize = 58;
    /// Offset of `tail_zero_second` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_ZERO_SECOND: usize = 62;
    /// Offset of `linked_object_second` (`u16`, little-endian). Spec §2.
    pub(crate) const LINKED_OBJECT_SECOND: usize = 64;
}

/// Byte offsets for the `compact_legacy_90_geometry_line` record.
///
/// Spec §2. Record length 90 B.
///
/// ```text
/// Endpoint values are zero-based indices in the feature-owned sketch-marker roster. The terminal variant extends the fixed body to marker +138 and has the terminal suffix described by the spec.
/// ```
pub(crate) mod compact_legacy_90_geometry_line {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 90;
    /// Offset of `geometry_locus` (`bytes[4]`). Spec §2.
    pub(crate) const GEOMETRY_LOCUS: usize = 19;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 23;
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 25;
    /// Offset of `endpoint_first` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_FIRST: usize = 42;
    /// Offset of `endpoint_second` (`u16`, little-endian). Spec §2.
    pub(crate) const ENDPOINT_SECOND: usize = 44;
    /// Offset of `selector_value` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR_VALUE: usize = 46;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 50;
    /// Offset of `tail_value` (`u32`, little-endian). Spec §2.
    pub(crate) const TAIL_VALUE: usize = 58;
    /// Offset of `sentinel_cells` (`i32[4]`, little-endian). Spec §2.
    pub(crate) const SENTINEL_CELLS: usize = 64;
    /// Offset of `tail_zero_suffix` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_ZERO_SUFFIX: usize = 80;
    /// Offset of `identity_first` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_FIRST: usize = 82;
    /// Offset of `identity_second` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_SECOND: usize = 86;
}

/// Byte offsets for the `compact_legacy_142_profile_curve` record.
///
/// Spec §2. Record length 142 B.
///
/// ```text
/// The auxiliary pair is the arc-center candidate. Equal positive endpoint radii select a minor arc; otherwise the two endpoint pairs define a line. A four-byte separator may follow the 142-byte body before the next sketch marker.
/// ```
pub(crate) mod compact_legacy_142_profile_curve {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 142;
    /// Offset of `marker` (`bytes[5]`). Spec §2.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `shared_selector` (`f32`, little-endian). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Stated value of `shared_selector` (`f32`). Spec §2.
    pub(crate) const SHARED_SELECTOR_VALUE: f32 = -1.0;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0002;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Stated value of `state_value` (`f64`). Spec §2.
    pub(crate) const STATE_VALUE_VALUE: f64 = 1.0;
    /// Offset of `curve_tag` (`bytes[2]`). Spec §2.
    pub(crate) const CURVE_TAG: usize = 64;
    /// Offset of `auxiliary_first` (`f64`, little-endian). Spec §2.
    pub(crate) const AUXILIARY_FIRST: usize = 66;
    /// Offset of `body_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const BODY_KIND: usize = 82;
    /// Stated value of `body_kind` (`u32`). Spec §2.
    pub(crate) const BODY_KIND_VALUE: u32 = 0x0000_000b;
    /// Offset of `variant` (`u32`, little-endian). Spec §2.
    pub(crate) const VARIANT: usize = 92;
    /// Offset of `start_first` (`f64`, little-endian). Spec §2.
    pub(crate) const START_FIRST: usize = 96;
    /// Offset of `end_first` (`f64`, little-endian). Spec §2.
    pub(crate) const END_FIRST: usize = 112;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 138;
}

/// Byte offsets for the `compact_legacy_code_two_profile_point` record.
///
/// Spec §2. Record length 132 B.
///
/// ```text
/// The record emits a point and contributes its coordinate to the raw coordinate roster.
/// ```
pub(crate) mod compact_legacy_code_two_profile_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 132;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 13;
    /// Offset of `zero_prefix` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 17;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 19;
    /// Offset of `zero_state` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_STATE: usize = 25;
    /// Offset of `selector` (`bytes[11]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 42;
    /// Offset of `coordinate_first` (`f64`, little-endian). Spec §2.
    pub(crate) const COORDINATE_FIRST: usize = 44;
    /// Offset of `zero_link_prefix` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_LINK_PREFIX: usize = 60;
    /// Offset of `operand_tag` (`u16`, little-endian). Spec §2.
    pub(crate) const OPERAND_TAG: usize = 62;
    /// Offset of `operand_first` (`bytes[8]`). Spec §2.
    pub(crate) const OPERAND_FIRST: usize = 64;
    /// Offset of `operand_second` (`bytes[8]`). Spec §2.
    pub(crate) const OPERAND_SECOND: usize = 72;
    /// Offset of `link_terminator` (`bytes[6]`). Spec §2.
    pub(crate) const LINK_TERMINATOR: usize = 80;
    /// Offset of `zero_trailer` (`bytes[34]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 86;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 120;
    /// Offset of `zero_identity_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_IDENTITY_PREFIX: usize = 124;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 128;
}

/// Byte offsets for the `compact_legacy_terminal_diameter_circle` record.
///
/// Spec §2. Record length 121 B.
///
/// ```text
/// The radial ordinal is zero-based in the feature-owned raw coordinate roster, including coordinate-bearing geometry handles that do not emit sketch entities.
/// ```
pub(crate) mod compact_legacy_terminal_diameter_circle {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 121;
    /// Offset of `geometry_locus` (`bytes[4]`). Spec §2.
    pub(crate) const GEOMETRY_LOCUS: usize = 19;
    /// Offset of `state` (`u16`, little-endian). Spec §2.
    pub(crate) const STATE: usize = 25;
    /// Offset of `zero_selector_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_SELECTOR_PREFIX: usize = 27;
    /// Offset of `selector` (`bytes[11]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `radial_ordinal` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_ORDINAL: usize = 42;
    /// Offset of `radial_sentinel` (`u16`, little-endian). Spec §2.
    pub(crate) const RADIAL_SENTINEL: usize = 44;
    /// Offset of `selector_value` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR_VALUE: usize = 46;
    /// Offset of `signed_selector` (`f64`, little-endian). Spec §2.
    pub(crate) const SIGNED_SELECTOR: usize = 50;
    /// Offset of `zero_trailer` (`bytes[44]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 58;
    /// Offset of `terminal_state` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINAL_STATE: usize = 102;
    /// Offset of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER: usize = 104;
    /// Offset of `class_length` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_LENGTH: usize = 108;
    /// Offset of `class_name` (`bytes[11]`). Spec §2.
    pub(crate) const CLASS_NAME: usize = 110;
}

/// Byte offsets for the `current_geometry_locus_arc_handle_point` record.
///
/// Spec §2. Record length 167 B.
///
/// ```text
/// The record includes the following marker's object index at +163; the following marker begins at +167.
/// ```
pub(crate) mod current_geometry_locus_arc_handle_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 167;
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `shared_selector` (`bytes[4]`). Spec §2.
    pub(crate) const SHARED_SELECTOR: usize = 13;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Stated value of `native_kind` (`u32`). Spec §2.
    pub(crate) const NATIVE_KIND_VALUE: u32 = 0x0000_0000;
    /// Offset of `zero_locus_prefix` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_LOCUS_PREFIX: usize = 21;
    /// Offset of `geometry_locus` (`bytes[4]`). Spec §2.
    pub(crate) const GEOMETRY_LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §2.
    pub(crate) const ROLE: usize = 27;
    /// Stated value of `role` (`u16`). Spec §2.
    pub(crate) const ROLE_VALUE: u16 = 0x0001;
    /// Offset of `zero_state` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_STATE: usize = 29;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `zero_before_state_value` (`bytes[9]`). Spec §2.
    pub(crate) const ZERO_BEFORE_STATE_VALUE: usize = 39;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Stated value of `state_value` (`f64`). Spec §2.
    pub(crate) const STATE_VALUE_VALUE: f64 = 1.0;
    /// Offset of `zero_before_coordinate` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_COORDINATE: usize = 56;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 64;
    /// Offset of `coordinate_first` (`f64`, little-endian). Spec §2.
    pub(crate) const COORDINATE_FIRST: usize = 66;
    /// Offset of `handle_prefix` (`bytes[4]`). Spec §2.
    pub(crate) const HANDLE_PREFIX: usize = 82;
    /// Offset of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER: usize = 86;
    /// Offset of `class_length` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_LENGTH: usize = 90;
    /// Stated value of `class_length` (`u16`). Spec §2.
    pub(crate) const CLASS_LENGTH_VALUE: u16 = 0x000b;
    /// Offset of `class_name` (`bytes[11]`). Spec §2.
    pub(crate) const CLASS_NAME: usize = 92;
    /// Offset of `handle_id` (`u16`, little-endian). Spec §2.
    pub(crate) const HANDLE_ID: usize = 103;
    /// Offset of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL: usize = 105;
    /// Offset of `zero_reference_tail` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_REFERENCE_TAIL: usize = 109;
    /// Offset of `terminator` (`bytes[4]`). Spec §2.
    pub(crate) const TERMINATOR: usize = 117;
    /// Offset of `zero_trailer` (`bytes[42]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 121;
    /// Offset of `following_object_index` (`u32`, little-endian). Spec §2.
    pub(crate) const FOLLOWING_OBJECT_INDEX: usize = 163;
}

/// Byte offsets for the `current_geometry_locus_arc_handle_point_terminal` record.
///
/// Spec §2. Record length 171 B.
///
/// ```text
/// The record includes a four-byte zero separator at +163, the following marker's object index at +167, and the following marker begins at +171.
/// ```
pub(crate) mod current_geometry_locus_arc_handle_point_terminal {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 171;
    /// Offset of `following_object_index` (`u32`, little-endian). Spec §2.
    pub(crate) const FOLLOWING_OBJECT_INDEX: usize = 167;
}

/// Byte offsets for the `sketch_block_instance_name_tail` record.
///
/// Spec §2. Record length 30 B.
///
/// ```text
/// Offsets begin at the byte after the UTF-16LE feature name.
/// ```
pub(crate) mod sketch_block_instance_name_tail {
    /// Offset of `definition` (`u16`, little-endian). Spec §2.
    pub(crate) const DEFINITION: usize = 28;
}

/// Byte offsets for the `reference_point_short_solved_cache` record.
///
/// Spec §2. Record length 277 B.
///
/// ```text
/// Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.
/// ```
pub(crate) mod reference_point_short_solved_cache {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 277;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 8;
    /// Offset of `zero_after_id` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_AFTER_ID: usize = 12;
    /// Offset of `zero_before_position` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_BEFORE_POSITION: usize = 227;
    /// Offset of `position` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const POSITION: usize = 243;
    /// Offset of `construction_form` (`u16`, little-endian). Spec §2.
    pub(crate) const CONSTRUCTION_FORM: usize = 267;
    /// Offset of `zero_trailer` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 269;
}

/// Byte offsets for the `reference_point_middle_solved_cache` record.
///
/// Spec §2. Record length 281 B.
///
/// ```text
/// Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.
/// ```
pub(crate) mod reference_point_middle_solved_cache {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 281;
    /// Offset of `zero_before_position` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_BEFORE_POSITION: usize = 231;
    /// Offset of `position` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const POSITION: usize = 247;
    /// Offset of `construction_form` (`u16`, little-endian). Spec §2.
    pub(crate) const CONSTRUCTION_FORM: usize = 271;
    /// Offset of `zero_trailer` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 273;
}

/// Byte offsets for the `reference_point_long_solved_cache` record.
///
/// Spec §2. Record length 293 B.
///
/// ```text
/// Offsets begin at the byte after the UTF-16LE feature name. Unlisted bytes belong to the native construction state.
/// ```
pub(crate) mod reference_point_long_solved_cache {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 293;
    /// Offset of `zero_before_position` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_BEFORE_POSITION: usize = 243;
    /// Offset of `position` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const POSITION: usize = 259;
    /// Offset of `construction_form` (`u16`, little-endian). Spec §2.
    pub(crate) const CONSTRUCTION_FORM: usize = 283;
    /// Offset of `zero_trailer` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_TRAILER: usize = 285;
}

/// Byte offsets for the `extrusion_sparse_operation_trailer` record.
///
/// Spec §2. Record length 40 B.
pub(crate) mod extrusion_sparse_operation_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 40;
    /// Offset of `zero_header` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_HEADER: usize = 0;
    /// Offset of `family` (`u16`, little-endian). Spec §2.
    pub(crate) const FAMILY: usize = 4;
    /// Offset of `operation` (`u8`). Spec §2.
    pub(crate) const OPERATION: usize = 6;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 8;
    /// Offset of `zero_after_object` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_OBJECT: usize = 12;
    /// Offset of `sparse_zero_prefix` (`bytes[6]`). Spec §2.
    pub(crate) const SPARSE_ZERO_PREFIX: usize = 16;
    /// Offset of `sparse_marker` (`u16`, little-endian). Spec §2.
    pub(crate) const SPARSE_MARKER: usize = 22;
    /// Offset of `first_token` (`u16`, little-endian). Spec §2.
    pub(crate) const FIRST_TOKEN: usize = 24;
    /// Offset of `optional_identity` (`u32`, little-endian). Spec §2.
    pub(crate) const OPTIONAL_IDENTITY: usize = 26;
    /// Offset of `suppressed` (`u16`, little-endian). Spec §2.
    pub(crate) const SUPPRESSED: usize = 30;
    /// Offset of `zero_after_flag` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_AFTER_FLAG: usize = 32;
    /// Offset of `final_token` (`u16`, little-endian). Spec §2.
    pub(crate) const FINAL_TOKEN: usize = 38;
}

/// Byte offsets for the `extrusion_sparse_long_zero_operation_trailer` record.
///
/// Spec §2. Record length 44 B.
pub(crate) mod extrusion_sparse_long_zero_operation_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 44;
    /// Offset of `zero_before_final_token` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_FINAL_TOKEN: usize = 30;
    /// Offset of `final_token` (`u16`, little-endian). Spec §2.
    pub(crate) const FINAL_TOKEN: usize = 42;
}

/// Byte offsets for the `component_source_two_handle_record` record.
///
/// Spec §2. Record length 48 B.
pub(crate) mod component_source_two_handle_record {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 48;
    /// Offset of `feature_id` (`u32`, little-endian). Spec §2.
    pub(crate) const FEATURE_ID: usize = 0;
    /// Offset of `stamp` (`u32`, little-endian). Spec §2.
    pub(crate) const STAMP: usize = 4;
    /// Offset of `zero_after_stamp_word` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_STAMP_WORD: usize = 12;
    /// Offset of `zero_after_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_KIND: usize = 20;
    /// Offset of `reference_word` (`u32`, little-endian). Spec §2.
    pub(crate) const REFERENCE_WORD: usize = 24;
    /// Offset of `zero_after_reference` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_REFERENCE: usize = 28;
    /// Offset of `first_handle` (`u32`, little-endian). Spec §2.
    pub(crate) const FIRST_HANDLE: usize = 32;
    /// Offset of `second_handle` (`u32`, little-endian). Spec §2.
    pub(crate) const SECOND_HANDLE: usize = 36;
    /// Offset of `handle_end` (`u32`, little-endian). Spec §2.
    pub(crate) const HANDLE_END: usize = 40;
    /// Offset of `version` (`u32`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 44;
}

/// Byte offsets for the `component_source_three_handle_record` record.
///
/// Spec §2. Record length 52 B.
pub(crate) mod component_source_three_handle_record {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 52;
    /// Offset of `third_handle` (`u32`, little-endian). Spec §2.
    pub(crate) const THIRD_HANDLE: usize = 40;
    /// Offset of `handle_end` (`u32`, little-endian). Spec §2.
    pub(crate) const HANDLE_END: usize = 44;
    /// Offset of `version` (`u32`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 48;
}

/// Byte offsets for the `extrusion_boundary_operation_trailer` record.
///
/// Spec §2. Record length 24 B.
pub(crate) mod extrusion_boundary_operation_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero_prefix` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 16;
    /// Offset of `marker` (`u16`, little-endian). Spec §2.
    pub(crate) const MARKER: usize = 22;
}

/// Byte offsets for the `extrusion_narrow_boundary_operation_trailer` record.
///
/// Spec §2. Record length 20 B.
pub(crate) mod extrusion_narrow_boundary_operation_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 20;
    /// Offset of `zero_prefix` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_PREFIX: usize = 16;
    /// Offset of `marker` (`u16`, little-endian). Spec §2.
    pub(crate) const MARKER: usize = 18;
}

/// Byte offsets for the `coordinate_system_component_point` record.
///
/// Spec §2. Record length 151 B.
pub(crate) mod coordinate_system_component_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 151;
    /// Offset of `zero_header` (`bytes[35]`). Spec §2.
    pub(crate) const ZERO_HEADER: usize = 10;
    /// Offset of `sentinel` (`bytes[16]`). Spec §2.
    pub(crate) const SENTINEL: usize = 45;
    /// Offset of `zero_before_source` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_SOURCE: usize = 61;
    /// Offset of `source_id` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE_ID: usize = 69;
    /// Offset of `source_stamp` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE_STAMP: usize = 73;
    /// Offset of `zero_selector` (`u16`, little-endian). Spec §2.
    pub(crate) const ZERO_SELECTOR: usize = 77;
    /// Offset of `one_selector` (`u16`, little-endian). Spec §2.
    pub(crate) const ONE_SELECTOR: usize = 79;
    /// Offset of `zero_before_object` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_BEFORE_OBJECT: usize = 81;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 87;
    /// Offset of `zero_before_handles` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_HANDLES: usize = 91;
    /// Offset of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES: usize = 103;
    /// Offset of `zero_before_generation` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_GENERATION: usize = 111;
    /// Offset of `generation` (`u32`, little-endian). Spec §2.
    pub(crate) const GENERATION: usize = 115;
    /// Offset of `zero_before_origin` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN: usize = 119;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 127;
}

/// Byte offsets for the `coordinate_system_extended_component_point` record.
///
/// Spec §2. Record length 165 B.
pub(crate) mod coordinate_system_extended_component_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 165;
    /// Offset of `reference_id` (`u32`, little-endian). Spec §2.
    pub(crate) const REFERENCE_ID: usize = 77;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const SENTINEL: usize = 81;
    /// Offset of `zero_before_count` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_COUNT: usize = 85;
    /// Offset of `reference_count` (`u32`, little-endian). Spec §2.
    pub(crate) const REFERENCE_COUNT: usize = 89;
    /// Offset of `one` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE: usize = 93;
    /// Offset of `zero_before_object` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_OBJECT: usize = 97;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 101;
    /// Offset of `zero_before_handles` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_HANDLES: usize = 105;
    /// Offset of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES: usize = 117;
    /// Offset of `zero_before_generation` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_GENERATION: usize = 125;
    /// Offset of `generation` (`u32`, little-endian). Spec §2.
    pub(crate) const GENERATION: usize = 129;
    /// Offset of `zero_before_origin` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN: usize = 133;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 141;
}

/// Byte offsets for the `coordinate_system_component_path_prefix` record.
///
/// Spec §2. Record length 110 B.
///
/// ```text
/// The counted compact component path starts immediately after this prefix. Its byte length depends on its typed entries and separators.
/// ```
pub(crate) mod coordinate_system_component_path_prefix {
    /// Offset of `sentinel` (`bytes[7]`). Spec §2.
    pub(crate) const SENTINEL: usize = 73;
    /// Offset of `path_entry_count` (`u32`, little-endian). Spec §2.
    pub(crate) const PATH_ENTRY_COUNT: usize = 80;
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 92;
}

/// Byte offsets for the `coordinate_system_component_path_suffix` record.
///
/// Spec §2. Record length 86 B.
///
/// ```text
/// Path-end-relative. An optional eight-byte terminal null slot precedes this suffix and is not part of its size.
/// ```
pub(crate) mod coordinate_system_component_path_suffix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 86;
    /// Offset of `one` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE: usize = 14;
    /// Offset of `zero_before_object` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_OBJECT: usize = 18;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 22;
    /// Offset of `zero_before_handles` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_HANDLES: usize = 26;
    /// Offset of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES: usize = 38;
    /// Offset of `zero_before_generation` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_GENERATION: usize = 46;
    /// Offset of `generation` (`u32`, little-endian). Spec §2.
    pub(crate) const GENERATION: usize = 50;
    /// Offset of `zero_before_origin` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN: usize = 54;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 62;
}

/// Byte offsets for the `coordinate_system_ordinal_axis_tail` record.
///
/// Spec §2. Record length 35 B.
///
/// ```text
/// Origin-end-relative. One or two nonzero u16 tokens follow this fixed core and terminate the feature object.
/// ```
pub(crate) mod coordinate_system_ordinal_axis_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 35;
    /// Offset of `x_axis_ordinal` (`u16`, little-endian). Spec §2.
    pub(crate) const X_AXIS_ORDINAL: usize = 0;
    /// Offset of `y_axis_ordinal` (`u16`, little-endian). Spec §2.
    pub(crate) const Y_AXIS_ORDINAL: usize = 2;
    /// Offset of `zero_before_origin_z` (`bytes[23]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN_Z: usize = 4;
    /// Offset of `origin_z` (`f64`, little-endian). Spec §2.
    pub(crate) const ORIGIN_Z: usize = 27;
}

/// Byte offsets for the `coordinate_system_two_point_separator` record.
///
/// Spec §2. Record length 14 B.
pub(crate) mod coordinate_system_two_point_separator {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 14;
    /// Offset of `selectors` (`u16[3]`, little-endian). Spec §2.
    pub(crate) const SELECTORS: usize = 0;
    /// Offset of `first_token` (`u16`, little-endian). Spec §2.
    pub(crate) const FIRST_TOKEN: usize = 6;
    /// Offset of `one` (`u16`, little-endian). Spec §2.
    pub(crate) const ONE: usize = 8;
    /// Offset of `final_tokens` (`u16[2]`, little-endian). Spec §2.
    pub(crate) const FINAL_TOKENS: usize = 10;
}

/// Byte offsets for the `coordinate_system_two_point_tail` record.
///
/// Spec §2. Record length 94 B.
pub(crate) mod coordinate_system_two_point_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 94;
    /// Offset of `origin_yz` (`f64[2]`, little-endian). Spec §2.
    pub(crate) const ORIGIN_YZ: usize = 0;
    /// Offset of `x_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const X_DIRECTION: usize = 16;
    /// Offset of `separator` (`u8`). Spec §2.
    pub(crate) const SEPARATOR: usize = 40;
    /// Offset of `repeated_x_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const REPEATED_X_DIRECTION: usize = 41;
    /// Offset of `zero_before_origin` (`bytes[3]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN: usize = 65;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 68;
    /// Offset of `terminal_token` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINAL_TOKEN: usize = 92;
}

/// Byte offsets for the `coordinate_system_endpoint_path_prefix` record.
///
/// Spec §2. Record length 110 B.
///
/// ```text
/// The counted compact component path starts immediately after this fixed prefix.
/// ```
pub(crate) mod coordinate_system_endpoint_path_prefix {
    /// Offset of `zero_header` (`bytes[28]`). Spec §2.
    pub(crate) const ZERO_HEADER: usize = 17;
    /// Offset of `sentinel` (`bytes[16]`). Spec §2.
    pub(crate) const SENTINEL: usize = 45;
    /// Offset of `zero_before_selector` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_SELECTOR: usize = 61;
    /// Offset of `selector` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR: usize = 69;
    /// Offset of `zero_before_count` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_BEFORE_COUNT: usize = 73;
    /// Offset of `path_entry_count` (`u32`, little-endian). Spec §2.
    pub(crate) const PATH_ENTRY_COUNT: usize = 80;
    /// Offset of `token` (`u32`, little-endian). Spec §2.
    pub(crate) const TOKEN: usize = 88;
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 92;
}

/// Byte offsets for the `coordinate_system_endpoint_path_suffix` record.
///
/// Spec §2. Record length 142 B.
///
/// ```text
/// Path-end-relative after the required eight-byte null slot.
/// ```
pub(crate) mod coordinate_system_endpoint_path_suffix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 142;
    /// Offset of `one` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE: usize = 70;
    /// Offset of `zero_before_object` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_OBJECT: usize = 74;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 78;
    /// Offset of `zero_before_handles` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_HANDLES: usize = 82;
    /// Offset of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES: usize = 94;
    /// Offset of `zero_before_generation` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_GENERATION: usize = 102;
    /// Offset of `generation` (`u32`, little-endian). Spec §2.
    pub(crate) const GENERATION: usize = 106;
    /// Offset of `zero_before_origin` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_BEFORE_ORIGIN: usize = 110;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 118;
}

/// Byte offsets for the `coordinate_system_line_axis` record.
///
/// Spec §2. Record length 113 B.
pub(crate) mod coordinate_system_line_axis {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 113;
    /// Offset of `zero_before_generation` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_BEFORE_GENERATION: usize = 8;
    /// Offset of `generation` (`u32`, little-endian). Spec §2.
    pub(crate) const GENERATION: usize = 12;
    /// Offset of `zero_before_scalar` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_BEFORE_SCALAR: usize = 16;
    /// Offset of `carrier_scalar` (`f64`, little-endian). Spec §2.
    pub(crate) const CARRIER_SCALAR: usize = 32;
    /// Offset of `line_point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const LINE_POINT: usize = 40;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const DIRECTION: usize = 64;
    /// Offset of `separator` (`u8`). Spec §2.
    pub(crate) const SEPARATOR: usize = 88;
    /// Offset of `repeated_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const REPEATED_DIRECTION: usize = 89;
}

/// Byte offsets for the `coordinate_system_xy_tail` record.
///
/// Spec §2. Record length 29 B.
pub(crate) mod coordinate_system_xy_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 29;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 3;
    /// Offset of `terminator` (`u16`, little-endian). Spec §2.
    pub(crate) const TERMINATOR: usize = 27;
}

/// Byte offsets for the `coordinate_system_numerical_frame` record.
///
/// Spec §2. Record length 366 B.
pub(crate) mod coordinate_system_numerical_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 366;
    /// Offset of `header_zeros` (`bytes[7]`). Spec §2.
    pub(crate) const HEADER_ZEROS: usize = 0;
    /// Stated value of `header_zeros` (`bytes[7]`). Spec §2.
    pub(crate) const HEADER_ZEROS_VALUE: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `schema` (`u8`). Spec §2.
    pub(crate) const SCHEMA: usize = 7;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 8;
    /// Offset of `zero_after_id` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_AFTER_ID: usize = 12;
    /// Stated value of `zero_after_id` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_AFTER_ID_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 259;
    /// Offset of `form_word` (`u32`, little-endian). Spec §2.
    pub(crate) const FORM_WORD: usize = 283;
    /// Stated value of `form_word` (`u32`). Spec §2.
    pub(crate) const FORM_WORD_VALUE: u32 = 0x0000_0004;
    /// Offset of `zero_before_axes` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_AXES: usize = 287;
    /// Stated value of `zero_before_axes` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_BEFORE_AXES_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `x_axis_ordinal` (`u16`, little-endian). Spec §2.
    pub(crate) const X_AXIS_ORDINAL: usize = 299;
    /// Stated value of `x_axis_ordinal` (`u16`). Spec §2.
    pub(crate) const X_AXIS_ORDINAL_VALUE: u16 = 0x0001;
    /// Offset of `y_axis_ordinal` (`u16`, little-endian). Spec §2.
    pub(crate) const Y_AXIS_ORDINAL: usize = 301;
    /// Stated value of `y_axis_ordinal` (`u16`). Spec §2.
    pub(crate) const Y_AXIS_ORDINAL_VALUE: u16 = 0x0002;
    /// Offset of `zero_before_repeated_origin` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_BEFORE_REPEATED_ORIGIN: usize = 303;
    /// Stated value of `zero_before_repeated_origin` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_BEFORE_REPEATED_ORIGIN_VALUE: [u8; 7] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `repeated_origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const REPEATED_ORIGIN: usize = 310;
    /// Offset of `translation_flag` (`u32`, little-endian). Spec §2.
    pub(crate) const TRANSLATION_FLAG: usize = 334;
    /// Offset of `rotation_flag` (`u32`, little-endian). Spec §2.
    pub(crate) const ROTATION_FLAG: usize = 338;
    /// Offset of `rotation_angles` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ROTATION_ANGLES: usize = 342;
}

/// Byte offsets for the `constructed_reference_plane_fixed_frame` record.
///
/// Spec §2. Record length 97 B.
///
/// ```text
/// Offsets begin immediately after the data-class name. The pairwise-orthogonal form uses both basis triples; the `moFixedRefPlnData_c` repeated-normal form uses one in-plane triple and duplicates the normal in the other. A valid 121-byte matrix frame at the same offset owns this 97-byte prefix.
/// ```
pub(crate) mod constructed_reference_plane_fixed_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 97;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 0;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const NORMAL: usize = 24;
    /// Offset of `frame_marker` (`u8`). Spec §2.
    pub(crate) const FRAME_MARKER: usize = 48;
    /// Offset of `u_axis` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const U_AXIS: usize = 49;
    /// Offset of `v_axis` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const V_AXIS: usize = 73;
}

/// Byte offsets for the `reference_plane_data_head` record.
///
/// Spec §2. Record length 49 B.
///
/// ```text
/// Offsets begin after the plane-data object's class token or class declaration. With flag `1` the head is the first 49 bytes of the 97-byte `constructed_reference_plane_fixed_frame`.
/// ```
pub(crate) mod reference_plane_data_head {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 49;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const POINT: usize = 0;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const NORMAL: usize = 24;
    /// Offset of `flag` (`u8`). Spec §2.
    pub(crate) const FLAG: usize = 48;
}

/// Byte offsets for the `constructed_reference_plane_matrix_frame` record.
///
/// Spec §2. Record length 121 B.
///
/// ```text
/// Offsets begin immediately after the `moConstraintCoincLineAtAnglePlaneRefplaneData_c`, `moConstraintCoincLinePerpPlaneRefplaneData_c`, `moFacePtRefPlnData_c`, `moFaceRefPlnData_c`, or `moPerLinePtRefPlnData_c` class name, or after the class token of a `moFaceRefPlnData_c` object.
/// ```
pub(crate) mod constructed_reference_plane_matrix_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 121;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 0;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const NORMAL: usize = 24;
    /// Offset of `frame_marker` (`u8`). Spec §2.
    pub(crate) const FRAME_MARKER: usize = 48;
    /// Offset of `basis_matrix` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const BASIS_MATRIX: usize = 49;
}

/// Byte offsets for the `constructed_reference_plane_minimal_frame` record.
///
/// Spec §2. Record length 81 B.
///
/// ```text
/// Offsets begin immediately after the `moDefaultRefPlnData_c`, `moConstraintPrllPlnTanOneCylinderRefplaneData_c`, `moConstraintCoincLineParallelPlaneRefplaneData_c`, `moFaceRefPlnData_c`, or `moPerLinePtRefPlnData_c` class name, or after the class token of a `moFaceRefPlnData_c` object.
/// ```
pub(crate) mod constructed_reference_plane_minimal_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 81;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 0;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const NORMAL: usize = 24;
    /// Offset of `frame_marker` (`u8`). Spec §2.
    pub(crate) const FRAME_MARKER: usize = 48;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const TRANSLATION: usize = 49;
    /// Offset of `scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SCALE: usize = 73;
}

/// Byte offsets for the `component_face_nested_reference_prefix` record.
///
/// Spec §2. Record length 102 B.
///
/// ```text
/// Offsets begin at the `moCompFace_c` body. The nested class declaration is variable within the fixed region; the component-path entries follow the marker tail.
/// ```
pub(crate) mod component_face_nested_reference_prefix {
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 84;
}

/// Byte offsets for the `component_face_compact_reference_prefix` record.
///
/// Spec §2. Record length 82 B.
///
/// ```text
/// Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.
/// ```
pub(crate) mod component_face_compact_reference_prefix {
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 64;
}

/// Byte offsets for the `component_face_flagged_operation_prefix` record.
///
/// Spec §2. Record length 86 B.
///
/// ```text
/// Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.
/// ```
pub(crate) mod component_face_flagged_operation_prefix {
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 68;
}

/// Byte offsets for the `component_face_shell_operation_prefix` record.
///
/// Spec §2. Record length 122 B.
///
/// ```text
/// Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.
/// ```
pub(crate) mod component_face_shell_operation_prefix {
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 104;
}

/// Byte offsets for the `component_face_shell_extended_operation_prefix` record.
///
/// Spec §2. Record length 126 B.
///
/// ```text
/// Offsets begin at the `moCompFace_c` body. The component-path entries follow the marker tail.
/// ```
pub(crate) mod component_face_shell_extended_operation_prefix {
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 108;
}

/// Byte offsets for the `temporary_axis_reference_nine_scalar` record.
///
/// Spec §2. Record length 311 B.
///
/// ```text
/// Offsets begin at the class declaration. The complete nine-scalar body ends before its exact tagged or declared boundary.
/// ```
pub(crate) mod temporary_axis_reference_nine_scalar {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 311;
    /// Offset of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER: usize = 0;
    /// Stated value of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER_VALUE: [u8; 4] = [0xff, 0xff, 0x01, 0x00];
    /// Offset of `name_length` (`u16`, little-endian). Spec §2.
    pub(crate) const NAME_LENGTH: usize = 4;
    /// Stated value of `name_length` (`u16`). Spec §2.
    pub(crate) const NAME_LENGTH_VALUE: u16 = 0x000f;
    /// Offset of `name` (`bytes[15]`). Spec §2.
    pub(crate) const NAME: usize = 6;
    /// Stated value of `name` (`bytes[15]`). Spec §2.
    pub(crate) const NAME_VALUE: [u8; 15] = *b"moTempAxisRef_w";
    /// Offset of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES: usize = 223;
    /// Stated value of `handles` (`bytes[8]`). Spec §2.
    pub(crate) const HANDLES_VALUE: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    /// Offset of `zero_before_version` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_BEFORE_VERSION: usize = 231;
    /// Stated value of `zero_before_version` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_BEFORE_VERSION_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `axis_frame` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const AXIS_FRAME: usize = 239;
}

/// Byte offsets for the `temporary_axis_compact_boundary` record.
///
/// Spec §2. Record length 13 B.
pub(crate) mod temporary_axis_compact_boundary {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 13;
    /// Offset of `zero` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `prologue` (`bytes[6]`). Spec §2.
    pub(crate) const PROLOGUE: usize = 7;
    /// Stated value of `prologue` (`bytes[6]`). Spec §2.
    pub(crate) const PROLOGUE_VALUE: [u8; 6] = [0xff, 0xfe, 0xff, 0x00, 0x04, 0x00];
}

/// Byte offsets for the `temporary_axis_declared_boundary_prefix` record.
///
/// Spec §2. Record length 7 B.
pub(crate) mod temporary_axis_declared_boundary_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 7;
    /// Offset of `zero` (`bytes[1]`). Spec §2.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`bytes[1]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 1] = [0x00];
    /// Offset of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER: usize = 1;
    /// Stated value of `class_marker` (`bytes[4]`). Spec §2.
    pub(crate) const CLASS_MARKER_VALUE: [u8; 4] = [0xff, 0xff, 0x01, 0x00];
    /// Offset of `name_length` (`u16`, little-endian). Spec §2.
    pub(crate) const NAME_LENGTH: usize = 5;
}

/// Byte offsets for the `cut_list_folder_tail` record.
///
/// Spec §Extrusion feature objects. Record length 43 B.
///
/// ```text
/// The bytes a cut-list folder writes after its last item.
/// ```
pub(crate) mod cut_list_folder_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 43;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 0;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `minus_one` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE: usize = 4;
    /// Stated value of `minus_one` (`i32`). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE_VALUE: i32 = -1;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 8;
    /// Offset of `zeros` (`bytes[23]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 12;
    /// Stated value of `zeros` (`bytes[23]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_VALUE: [u8; 23] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `flag_after_zeros` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG_AFTER_ZEROS: usize = 35;
    /// Offset of `one_last` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_LAST: usize = 39;
    /// Stated value of `one_last` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_LAST_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `cut_list_sort_head` record.
///
/// Spec §Extrusion feature objects. Record length 10 B.
///
/// ```text
/// The bytes a solid-body folder that holds a cut list writes before its `moCutListSortOptions_c`.
/// ```
pub(crate) mod cut_list_sort_head {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 10;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 0;
    /// Offset of `zeros` (`bytes[6]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 4;
    /// Stated value of `zeros` (`bytes[6]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `detail_folder_item_tail` record.
///
/// Spec §Extrusion feature objects. Record length 2 B.
///
/// ```text
/// The bytes a detail folder writes after its 64-byte block tail when an object follows directly, before that object.
/// ```
pub(crate) mod detail_folder_item_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 2;
    /// Offset of `one` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 0;
    /// Stated value of `one` (`u16`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u16 = 0x0001;
}

/// Byte offsets for the `stream_end_trailer` record.
///
/// Spec §2.2. Record length 8 B.
///
/// ```text
/// The last eight bytes of a `ResolvedFeatures` stream whose last object is a favourite handle.
/// ```
pub(crate) mod stream_end_trailer {
    /// Record length in bytes. Spec §2.2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `marker` (`bytes[8]`). Spec §2.2.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`bytes[8]`). Spec §2.2.
    pub(crate) const MARKER_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `detail_cabinet_link_tail` record.
///
/// Spec §2.3. Record length 4 B.
///
/// ```text
/// The bytes a detail cabinet writes after its two f64 in a file whose `swVersion` is below 10000, before the next object.
/// ```
pub(crate) mod detail_cabinet_link_tail {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 4;
    /// Offset of `zeros` (`bytes[2]`). Spec §2.3.
    pub(crate) const ZEROS: usize = 0;
    /// Stated value of `zeros` (`bytes[2]`). Spec §2.3.
    pub(crate) const ZEROS_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `word` (`u16`, little-endian). Spec §2.3.
    pub(crate) const WORD: usize = 2;
}

/// Byte offsets for the `sketch_relation_head_before_10000` record.
///
/// Spec §Sketch objects. Record length 30 B.
///
/// ```text
/// The bytes a sketch relation writes after its i32 `-1` in a file whose `swVersion` is below 10000, before its operand handles.
/// ```
pub(crate) mod sketch_relation_head_before_10000 {
    /// Stated value of `zeros` (`bytes[14]`). Spec §Sketch objects.
    pub(crate) const ZEROS_VALUE: [u8; 14] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `relation_type` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RELATION_TYPE: usize = 14;
}

/// Byte offsets for the `compact_plane_box_lead_before_9000` record.
///
/// Spec §Sketch objects. Record length 46 B.
///
/// ```text
/// The bytes of a `moCompRefPlane_c` from the end of its time stamp to its box in a file whose `swVersion` is below 9000.
/// ```
pub(crate) mod compact_plane_box_lead_before_9000 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 46;
    /// Offset of `sentinels` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const SENTINELS: usize = 30;
    /// Stated value of `sentinels` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const SENTINELS_VALUE: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    /// Offset of `zero` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const ZERO: usize = 38;
    /// Stated value of `zero` (`u32`). Spec §Sketch objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `version` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const VERSION: usize = 42;
}

/// Byte offsets for the `box_plane_value_tail` record.
///
/// Spec §Sketch objects. Record length 89 B.
///
/// ```text
/// The bytes a box-form plane writes after the f64 `1` of its frame. No field of the plane states how many values follow, so a decoder that reads the record asserts the count and reports `feature.archive-layout-assumed`.
/// ```
pub(crate) mod box_plane_value_tail {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 89;
    /// Offset of `zero` (`u8`). Spec §Sketch objects.
    pub(crate) const ZERO: usize = 88;
}

/// Byte offsets for the `sketch_dimension_tail_before_8000` record.
///
/// Spec §Sketch objects. Record length 10 B.
///
/// ```text
/// The bytes a sketch dimension writes after its handle objects in a file whose `swVersion` is below 8000.
/// ```
pub(crate) mod sketch_dimension_tail_before_8000 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 10;
    /// Offset of `words` (`bytes[6]`). Spec §Sketch objects.
    pub(crate) const WORDS: usize = 0;
    /// Offset of `zero` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const ZERO: usize = 6;
    /// Stated value of `zero` (`u32`). Spec §Sketch objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `scale_tail` record.
///
/// Spec §Extrusion feature objects. Record length 36 B.
///
/// ```text
/// Offsets from the end of the scale's `moPMarkRecord_c`. The scaled bodies follow the body count.
/// ```
pub(crate) mod scale_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 36;
    /// Offset of `factors` (`f64[3]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FACTORS: usize = 4;
    /// Offset of `center` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const CENTER: usize = 28;
    /// Offset of `zero` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 32;
    /// Offset of `body_count` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const BODY_COUNT: usize = 34;
}

/// Byte offsets for the `scale_body_reference` record.
///
/// Spec §Extrusion feature objects. Record length 63 B.
///
/// ```text
/// One scaled-body reference. The first starts at the body count. Later references of the same tag pair sit later in the interval.
/// ```
pub(crate) mod scale_body_reference {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 63;
    /// Offset of `body_tag` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const BODY_TAG: usize = 0;
    /// Offset of `child_tag` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const CHILD_TAG: usize = 2;
    /// Offset of `form` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FORM: usize = 4;
    /// Stated value of `form` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FORM_VALUE: u32 = 0x0000_0002;
    /// Offset of `flags` (`bytes[3]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS: usize = 8;
    /// Stated value of `flags` (`bytes[3]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `identity` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const IDENTITY: usize = 11;
    /// Offset of `identity_copy` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const IDENTITY_COPY: usize = 15;
    /// Offset of `zeros` (`bytes[28]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 19;
    /// Stated value of `zeros` (`bytes[28]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_VALUE: [u8; 28] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `sentinel` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL: usize = 47;
    /// Stated value of `sentinel` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const SENTINEL_VALUE: [u8; 16] = [
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff,
    ];
}

/// Byte offsets for the `weldment_feature_own_bytes` record.
///
/// Spec §2.3. Record length 8 B.
///
/// ```text
/// The bytes a weldment feature writes after its feature-object block.
/// ```
pub(crate) mod weldment_feature_own_bytes {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u32`). Spec §2.3.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `one` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE: usize = 4;
    /// Stated value of `one` (`u32`). Spec §2.3.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `body_move_transform` record.
///
/// Spec §2. Record length 204 B.
///
/// ```text
/// Offsets begin after the last body of the moMoveCopyBodyData_c. Lengths use metres.
/// ```
pub(crate) mod body_move_transform {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 204;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const ROTATION: usize = 0;
    /// Offset of `shift` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SHIFT: usize = 80;
    /// Offset of `unit` (`f64`, little-endian). Spec §2.
    pub(crate) const UNIT: usize = 104;
    /// Stated value of `unit` (`f64`). Spec §2.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
    /// Offset of `zeros` (`bytes[8]`). Spec §2.
    pub(crate) const ZEROS: usize = 112;
    /// Stated value of `zeros` (`bytes[8]`). Spec §2.
    pub(crate) const ZEROS_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `center` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const CENTER: usize = 120;
    /// Offset of `zero` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO: usize = 144;
    /// Stated value of `zero` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `angles` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ANGLES: usize = 148;
    /// Offset of `delta` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const DELTA: usize = 172;
    /// Offset of `copy` (`u32`, little-endian). Spec §2.
    pub(crate) const COPY: usize = 196;
    /// Offset of `copies` (`u32`, little-endian). Spec §2.
    pub(crate) const COPIES: usize = 200;
}

/// Byte offsets for the `revolution_turn_block` record.
///
/// Spec §Extrusion feature objects. Record length 9 B.
pub(crate) mod revolution_turn_block {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 9;
    /// Offset of `lead` (`bytes[2]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`bytes[2]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `reverse` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const REVERSE: usize = 2;
    /// Offset of `pad` (`bytes[2]`). Spec §Extrusion feature objects.
    pub(crate) const PAD: usize = 3;
    /// Stated value of `pad` (`bytes[2]`). Spec §Extrusion feature objects.
    pub(crate) const PAD_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 5;
}

/// Byte offsets for the `revolution_line_reference_record_tail` record.
///
/// Spec §2. Record length 57 B.
///
/// ```text
/// Offsets begin at the tail, the last seven values of an moLineRef_w scalar record and the zero byte after them. The tail states a segment of the line: its length, its start and its direction.
/// ```
pub(crate) mod revolution_line_reference_record_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 57;
    /// Offset of `length` (`f64`, little-endian). Spec §2.
    pub(crate) const LENGTH: usize = 0;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const POINT: usize = 8;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const DIRECTION: usize = 32;
    /// Offset of `zero` (`bytes[1]`). Spec §2.
    pub(crate) const ZERO: usize = 56;
    /// Stated value of `zero` (`bytes[1]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 1] = [0x00];
}

/// Byte offsets for the `revolution_line_reference_source_cell` record.
///
/// Spec §2. Record length 16 B.
///
/// ```text
/// Offsets begin at the source cell; the handle words follow at +44 or +48 in the declared and addressed variants.
/// ```
pub(crate) mod revolution_line_reference_source_cell {
    /// Offset of `source` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE: usize = 0;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 4;
    /// Offset of `token` (`u16`, little-endian). Spec §2.
    pub(crate) const TOKEN: usize = 8;
    /// Offset of `line` (`u16`, little-endian). Spec §2.
    pub(crate) const LINE: usize = 10;
    /// Offset of `marker` (`bytes[4]`). Spec §2.
    pub(crate) const MARKER: usize = 12;
    /// Stated value of `marker` (`bytes[4]`). Spec §2.
    pub(crate) const MARKER_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
}

/// Byte offsets for the `revolution_line_reference_versioned_prefix` record.
///
/// Spec §2. Record length 32 B.
///
/// ```text
/// Offsets begin at the end of the three handles; the axis tail follows at +32.
/// ```
pub(crate) mod revolution_line_reference_versioned_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 32;
    /// Offset of `zero_word` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_WORD: usize = 0;
    /// Stated value of `zero_word` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_WORD_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `version` (`u32`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 4;
    /// Offset of `zero_run` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_RUN: usize = 8;
    /// Stated value of `zero_run` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_RUN_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `marker` (`bytes[4]`). Spec §2.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`bytes[4]`). Spec §2.
    pub(crate) const MARKER_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `zero_scalar` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_SCALAR: usize = 24;
    /// Stated value of `zero_scalar` (`bytes[8]`). Spec §2.
    pub(crate) const ZERO_SCALAR_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `revolution_end_spec` record.
///
/// Spec §Extrusion feature objects. Record length 52 B.
///
/// ```text
/// Offsets begin after the class declaration or class token. An end at a face replaces the bytes from +16 with four zero bytes and the face reference.
/// ```
pub(crate) mod revolution_end_spec {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 52;
    /// Offset of `lead` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `zero_run` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_RUN: usize = 4;
    /// Offset of `condition` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const CONDITION: usize = 12;
    /// Offset of `zero_gap` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_GAP: usize = 16;
    /// Offset of `values` (`f64[2]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VALUES: usize = 28;
    /// Offset of `zero_tail` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_TAIL: usize = 44;
}

/// Byte offsets for the `linear_pattern_reverse_flags` record.
///
/// Spec §2. Record length 6 B.
///
/// ```text
/// Offsets begin at the reverse-flag u32; the first direction's reference follows at +6. Where the display objects leave the reader four bytes into the record, the u32 and the two zero bytes precede that position and the separator stands there (§2.3).
/// ```
pub(crate) mod linear_pattern_reverse_flags {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 6;
    /// Offset of `first` (`u8`). Spec §2.
    pub(crate) const FIRST: usize = 0;
    /// Offset of `second` (`u8`). Spec §2.
    pub(crate) const SECOND: usize = 1;
    /// Offset of `zero` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO: usize = 2;
    /// Stated value of `zero` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 2] = [0x00, 0x00];
    /// Stated value of `separator` (`bytes[2]`). Spec §2.
    pub(crate) const SEPARATOR_VALUE: [u8; 2] = [0x00, 0x00];
}

/// Byte offsets for the `blend_options_block` record.
///
/// Spec §Extrusion feature objects. Record length 201 B.
///
/// ```text
/// Offsets begin at the block, which follows the cross-sections and u32 `0` of a `moBlend_c` loft.
/// ```
pub(crate) mod blend_options_block {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 201;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 4;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 12;
    /// Stated value of `zero` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `zero_f64` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_F64: usize = 32;
    /// Stated value of `zero_f64` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_F64_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `zero_run` (`bytes[24]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_RUN: usize = 72;
    /// Stated value of `zero_run` (`bytes[24]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_RUN_VALUE: [u8; 24] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `unit_first` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const UNIT_FIRST: usize = 99;
    /// Stated value of `unit_first` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const UNIT_FIRST_VALUE: f64 = 1.0;
    /// Offset of `zero_gap` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_GAP: usize = 107;
    /// Stated value of `zero_gap` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_GAP_VALUE: [u8; 16] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    /// Offset of `unit_second` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const UNIT_SECOND: usize = 123;
    /// Stated value of `unit_second` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const UNIT_SECOND_VALUE: f64 = 1.0;
    /// Offset of `unit_third` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const UNIT_THIRD: usize = 131;
    /// Stated value of `unit_third` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const UNIT_THIRD_VALUE: f64 = 1.0;
    /// Offset of `flags_lead` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS_LEAD: usize = 160;
    /// Stated value of `flags_lead` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS_LEAD_VALUE: [u8; 16] = [
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
        0x00,
    ];
    /// Offset of `flags_tail` (`bytes[9]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS_TAIL: usize = 192;
    /// Stated value of `flags_tail` (`bytes[9]`). Spec §Extrusion feature objects.
    pub(crate) const FLAGS_TAIL_VALUE: [u8; 9] =
        [0x01, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `axis_tail_version_15000_prefix` record.
///
/// Spec §Extrusion feature objects. Record length 24 B.
///
/// ```text
/// Offsets begin at the handle block's version word; the seven f64 of the tail follow at +24.
/// ```
pub(crate) mod axis_tail_version_15000_prefix {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 24;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 0;
    /// Stated value of `version` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const VERSION_VALUE: u32 = 0x0000_3a98;
    /// Offset of `zeros` (`bytes[20]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 4;
    /// Stated value of `zeros` (`bytes[20]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_VALUE: [u8; 20] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `revolution_line_reference_nested_end` record.
///
/// Spec §2. Record length 6 B.
///
/// ```text
/// Offsets begin after the seventh value of the nested-sketch-handle moLineRef_w record.
/// ```
pub(crate) mod revolution_line_reference_nested_end {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 6;
    /// Offset of `zero` (`bytes[5]`). Spec §2.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`bytes[5]`). Spec §2.
    pub(crate) const ZERO_VALUE: [u8; 5] = [0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `selector` (`u8`). Spec §2.
    pub(crate) const SELECTOR: usize = 5;
}

/// Byte offsets for the `cosmetic_thread_component_edge_wrapper_prefix` record.
///
/// Spec §2. Record length 17 B.
///
/// ```text
/// Offsets begin at the component-edge body. The compact edge-selection vector or the immediate edge-reference child follows this fixed wrapper prefix.
/// ```
pub(crate) mod cosmetic_thread_component_edge_wrapper_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 17;
    /// Offset of `inner_class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const INNER_CLASS_TOKEN: usize = 0;
    /// Offset of `wrapper_flags` (`bytes[7]`). Spec §2.
    pub(crate) const WRAPPER_FLAGS: usize = 2;
    /// Stated value of `wrapper_flags` (`bytes[7]`). Spec §2.
    pub(crate) const WRAPPER_FLAGS_VALUE: [u8; 7] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `component_count` (`u32`, little-endian). Spec §2.
    pub(crate) const COMPONENT_COUNT: usize = 9;
    /// Offset of `component_count_copy` (`u32`, little-endian). Spec §2.
    pub(crate) const COMPONENT_COUNT_COPY: usize = 13;
}

/// Byte offsets for the `cosmetic_thread_repeated_edge_ref_prefix` record.
///
/// Spec §2. Record length 8 B.
///
/// ```text
/// Offsets begin at the body opened by the repeated edge-reference class token.
/// ```
pub(crate) mod cosmetic_thread_repeated_edge_ref_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Stated value of `prefix` (`bytes[8]`). Spec §2.
    pub(crate) const PREFIX_VALUE: [u8; 8] = [0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `display_lists_scene_source_binding` record.
///
/// Spec §8. Record length 16 B.
pub(crate) mod display_lists_scene_source_binding {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 16;
    /// Stated value of `marker` (`bytes[12]`). Spec §8.
    pub(crate) const MARKER_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x30, 0x40, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `source_id` (`u32`, little-endian). Spec §8.
    pub(crate) const SOURCE_ID: usize = 12;
}

/// Byte offsets for the `display_lists_inline_visual_properties_prefix` record.
///
/// Spec §8. Record length 22 B.
///
/// ```text
/// The variable-length UTF-16LE material name begins at the end of this prefix. The class tag's value is the stream's own.
/// ```
pub(crate) mod display_lists_inline_visual_properties_prefix {
    /// Offset of `packed_color` (`u32`, little-endian). Spec §8.
    pub(crate) const PACKED_COLOR: usize = 2;
}

/// Byte offsets for the `visual_states_feature_appearance_prefix` record.
///
/// Spec §8. Record length 36 B.
///
/// ```text
/// The prefix ends after the packed colour. The remaining visual-property payload is outside this fixed layout.
/// ```
pub(crate) mod visual_states_feature_appearance_prefix {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 36;
    /// Offset of `prelude` (`u32`, little-endian). Spec §8.
    #[cfg(test)]
    pub(crate) const PRELUDE: usize = 0;
    /// Offset of `feature_source_id` (`u32`, little-endian). Spec §8.
    pub(crate) const FEATURE_SOURCE_ID: usize = 4;
    /// Offset of `feature_timestamp` (`u32`, little-endian). Spec §8.
    pub(crate) const FEATURE_TIMESTAMP: usize = 8;
    /// Offset of `selector_one_a` (`u32`, little-endian). Spec §8.
    pub(crate) const SELECTOR_ONE_A: usize = 12;
    /// Stated value of `selector_one_a` (`u32`). Spec §8.
    pub(crate) const SELECTOR_ONE_A_VALUE: u32 = 0x0000_0001;
    /// Offset of `selector_one_b` (`u32`, little-endian). Spec §8.
    pub(crate) const SELECTOR_ONE_B: usize = 16;
    /// Stated value of `selector_one_b` (`u32`). Spec §8.
    pub(crate) const SELECTOR_ONE_B_VALUE: u32 = 0x0000_0001;
    /// Offset of `selector_two` (`u32`, little-endian). Spec §8.
    pub(crate) const SELECTOR_TWO: usize = 20;
    /// Stated value of `selector_two` (`u32`). Spec §8.
    pub(crate) const SELECTOR_TWO_VALUE: u32 = 0x0000_0002;
    /// Offset of `instance_prefix` (`bytes[6]`). Spec §8.
    pub(crate) const INSTANCE_PREFIX: usize = 24;
    /// Stated value of `instance_prefix` (`bytes[6]`). Spec §8.
    pub(crate) const INSTANCE_PREFIX_VALUE: [u8; 6] = [0x07, 0x80, 0x01, 0x00, 0x00, 0x00];
    /// Offset of `marker` (`bytes[2]`). Spec §8.
    pub(crate) const MARKER: usize = 30;
    /// Stated value of `marker` (`bytes[2]`). Spec §8.
    pub(crate) const MARKER_VALUE: [u8; 2] = [0x09, 0x80];
    /// Offset of `packed_color` (`u32`, little-endian). Spec §8.
    pub(crate) const PACKED_COLOR: usize = 32;
}

/// Byte offsets for the `transformed_reference_plane_metadata` record.
///
/// Spec §8. Record length 25 B.
///
/// ```text
/// Body-relative fixed prologue; ten f64 values follow only when extent_present is one.
/// ```
pub(crate) mod transformed_reference_plane_metadata {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 25;
    /// Offset of `extent_present` (`u8`). Spec §8.
    pub(crate) const EXTENT_PRESENT: usize = 24;
}

/// Byte offsets for the `transformed_reference_enclosure_extent` record.
///
/// Spec §8. Record length 80 B.
///
/// ```text
/// Relative to the optional extent at class body +25. All fields are stored lengths in metres.
/// ```
pub(crate) mod transformed_reference_enclosure_extent {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 80;
}

/// Byte offsets for the `display_lists_compact_face_header` record.
///
/// Spec §8. Record length 8 B.
///
/// ```text
/// Offsets begin after the `uoTempFaceTessData_c` class token. The first descriptor starts at the end of this compact header.
/// ```
pub(crate) mod display_lists_compact_face_header {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 8;
    /// Offset of `triangle_count` (`u32`, little-endian). Spec §8.
    pub(crate) const TRIANGLE_COUNT: usize = 0;
    /// Offset of `strip_count` (`u32`, little-endian). Spec §8.
    pub(crate) const STRIP_COUNT: usize = 4;
}

/// Byte offsets for the `display_lists_extended_face_header` record.
///
/// Spec §8. Record length 40 B.
///
/// ```text
/// Offsets begin after the `uoTempFaceTessData_c` class token. The first descriptor starts at the end of this extended header.
/// ```
pub(crate) mod display_lists_extended_face_header {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 40;
    /// Offset of `form` (`u32`, little-endian). Spec §8.
    pub(crate) const FORM: usize = 8;
    /// Offset of `zero_at_12` (`u32`, little-endian). Spec §8.
    pub(crate) const ZERO_AT_12: usize = 12;
    /// Offset of `zero_at_16` (`u32`, little-endian). Spec §8.
    pub(crate) const ZERO_AT_16: usize = 16;
    /// Offset of `form_token` (`u32`, little-endian). Spec §8.
    pub(crate) const FORM_TOKEN: usize = 20;
    /// Offset of `zero_tail` (`bytes[16]`). Spec §8.
    pub(crate) const ZERO_TAIL: usize = 24;
}

/// Byte offsets for the `draft_plane_reference_prefix` record.
///
/// Spec §2. Record length 112 B.
///
/// ```text
/// The variable component-path entries follow this prefix. Offsets begin at the lane-scoped plane-reference token.
/// ```
pub(crate) mod draft_plane_reference_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 112;
    /// Offset of `child_token` (`u16`, little-endian). Spec §2.
    pub(crate) const CHILD_TOKEN: usize = 2;
    /// Offset of `form` (`u32`, little-endian). Spec §2.
    pub(crate) const FORM: usize = 4;
    /// Offset of `wrapper_flags` (`bytes[3]`). Spec §2.
    pub(crate) const WRAPPER_FLAGS: usize = 8;
    /// Offset of `identity` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY: usize = 11;
    /// Offset of `identity_copy` (`u32`, little-endian). Spec §2.
    pub(crate) const IDENTITY_COPY: usize = 15;
    /// Offset of `sentinel` (`bytes[16]`). Spec §2.
    pub(crate) const SENTINEL: usize = 47;
    /// Offset of `instance_token` (`u16`, little-endian). Spec §2.
    pub(crate) const INSTANCE_TOKEN: usize = 72;
    /// Offset of `zero_at_78` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AT_78: usize = 78;
    /// Offset of `cell_count` (`u32`, little-endian). Spec §2.
    pub(crate) const CELL_COUNT: usize = 82;
    /// Offset of `path_kind` (`bytes[4]`). Spec §2.
    pub(crate) const PATH_KIND: usize = 86;
    /// Offset of `selector` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR: usize = 90;
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 94;
}

/// Byte offsets for the `draft_compact_selection_prefix` record.
///
/// Spec §2. Record length 30 B.
///
/// ```text
/// Variable mixed component paths follow this prefix. Offsets begin at the bounded cell field.
/// ```
pub(crate) mod draft_compact_selection_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 30;
    /// Offset of `cell_field` (`u32`, little-endian). Spec §2.
    pub(crate) const CELL_FIELD: usize = 0;
    /// Offset of `selection_role` (`bytes[4]`). Spec §2.
    pub(crate) const SELECTION_ROLE: usize = 4;
    /// Offset of `selector` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR: usize = 8;
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 12;
}

/// Byte offsets for the `draft_aligned_direction_frame` record.
///
/// Spec §2. Record length 120 B.
pub(crate) mod draft_aligned_direction_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 120;
    /// Offset of `zero_at_8` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AT_8: usize = 8;
    /// Offset of `address` (`u32`, little-endian). Spec §2.
    pub(crate) const ADDRESS: usize = 12;
    /// Offset of `pull_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const PULL_DIRECTION: usize = 96;
}

/// Byte offsets for the `draft_extended_direction_frame` record.
///
/// Spec §2. Record length 153 B.
pub(crate) mod draft_extended_direction_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 153;
    /// Offset of `pull_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const PULL_DIRECTION: usize = 129;
}

/// Byte offsets for the `current_indexed_spatial_xyz_point_prefix` record.
///
/// Spec §2. Record length 96 B.
///
/// ```text
/// The fixed prefix ends at the relation terminator. An ordinary geometry point uses tail words `8`, `1`; a relation point uses `1`, `0`. The following native tail is bounded by a sketch marker at +158 or +162 after a four-byte separator, or by the terminal reference-table prefix.
/// ```
pub(crate) mod current_indexed_spatial_xyz_point_prefix {
    /// Offset of `header` (`bytes[8]`). Spec §2.
    pub(crate) const HEADER: usize = 5;
    /// Offset of `sentinel` (`f32`, little-endian). Spec §2.
    pub(crate) const SENTINEL: usize = 13;
    /// Offset of `native_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_KIND: usize = 17;
    /// Offset of `profile_locus` (`bytes[4]`). Spec §2.
    pub(crate) const PROFILE_LOCUS: usize = 23;
    /// Offset of `profile_role` (`u16`, little-endian). Spec §2.
    pub(crate) const PROFILE_ROLE: usize = 27;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 56;
    /// Offset of `coordinates` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const COORDINATES: usize = 58;
    /// Offset of `tail_word_0` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_WORD_0: usize = 82;
    /// Offset of `tail_word_1` (`u16`, little-endian). Spec §2.
    pub(crate) const TAIL_WORD_1: usize = 84;
    /// Offset of `tail_zero` (`bytes[6]`). Spec §2.
    pub(crate) const TAIL_ZERO: usize = 86;
    /// Offset of `terminator` (`bytes[4]`). Spec §2.
    pub(crate) const TERMINATOR: usize = 92;
}

/// Byte offsets for the `current_indexed_spatial_xyz_terminal_reference_prefix_short` record.
///
/// Spec §2. Record length 330 B.
///
/// ```text
/// The terminal prefix starts after the relation terminator. Its ten-byte alignment suffix places the table header at marker +232; the variable reference-table body follows the fixed control sequence.
/// ```
pub(crate) mod current_indexed_spatial_xyz_terminal_reference_prefix_short {
    /// Offset of `terminal_tag` (`bytes[2]`). Spec §2.
    pub(crate) const TERMINAL_TAG: usize = 220;
    /// Offset of `zero_alignment_suffix` (`bytes[10]`). Spec §2.
    pub(crate) const ZERO_ALIGNMENT_SUFFIX: usize = 222;
    /// Offset of `table_header` (`bytes[4]`). Spec §2.
    pub(crate) const TABLE_HEADER: usize = 232;
    /// Offset of `first_count` (`u32`, little-endian). Spec §2.
    pub(crate) const FIRST_COUNT: usize = 236;
    /// Offset of `second_count` (`u32`, little-endian). Spec §2.
    pub(crate) const SECOND_COUNT: usize = 240;
    /// Offset of `one_run` (`bytes[48]`). Spec §2.
    pub(crate) const ONE_RUN: usize = 244;
    /// Offset of `zero_after_one_run` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_ONE_RUN: usize = 292;
    /// Offset of `one_after_zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE_AFTER_ZERO: usize = 296;
    /// Offset of `zero_before_control` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_BEFORE_CONTROL: usize = 300;
    /// Offset of `control_sequence` (`bytes[24]`). Spec §2.
    pub(crate) const CONTROL_SEQUENCE: usize = 306;
}

/// Byte offsets for the `current_indexed_spatial_xyz_terminal_reference_prefix_long` record.
///
/// Spec §2. Record length 334 B.
///
/// ```text
/// The terminal prefix starts after the relation terminator. Its fourteen-byte alignment suffix places the table header at marker +236; the variable reference-table body follows the fixed control sequence.
/// ```
pub(crate) mod current_indexed_spatial_xyz_terminal_reference_prefix_long {
    /// Offset of `terminal_tag` (`bytes[2]`). Spec §2.
    pub(crate) const TERMINAL_TAG: usize = 220;
    /// Offset of `zero_alignment_suffix` (`bytes[14]`). Spec §2.
    pub(crate) const ZERO_ALIGNMENT_SUFFIX: usize = 222;
    /// Offset of `table_header` (`bytes[4]`). Spec §2.
    pub(crate) const TABLE_HEADER: usize = 236;
    /// Offset of `first_count` (`u32`, little-endian). Spec §2.
    pub(crate) const FIRST_COUNT: usize = 240;
    /// Offset of `second_count` (`u32`, little-endian). Spec §2.
    pub(crate) const SECOND_COUNT: usize = 244;
    /// Offset of `one_run` (`bytes[48]`). Spec §2.
    pub(crate) const ONE_RUN: usize = 248;
    /// Offset of `zero_after_one_run` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AFTER_ONE_RUN: usize = 296;
    /// Offset of `one_after_zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE_AFTER_ZERO: usize = 300;
    /// Offset of `zero_before_control` (`bytes[6]`). Spec §2.
    pub(crate) const ZERO_BEFORE_CONTROL: usize = 304;
    /// Offset of `control_sequence` (`bytes[24]`). Spec §2.
    pub(crate) const CONTROL_SEQUENCE: usize = 310;
}

/// Byte offsets for the `compact_current_spatial_marker_point` record.
///
/// Spec §2. Record length 82 B.
///
/// ```text
/// The compact point prefix ends after the third coordinate. The compact form is complete only at a next sketch marker at +82, at a next marker after a four-byte separator at +86, or at the feature-input lane end.
/// ```
pub(crate) mod compact_current_spatial_marker_point {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 82;
    /// Offset of `selector` (`bytes[8]`). Spec §2.
    pub(crate) const SELECTOR: usize = 31;
    /// Offset of `state_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STATE_VALUE: usize = 48;
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 56;
    /// Offset of `coordinates` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const COORDINATES: usize = 58;
}

/// Byte offsets for the `wide_spatial_marker_coordinate_prefix` record.
///
/// Spec §2. Record length 90 B.
///
/// ```text
/// The fixed coordinate prefix is shared by point and relation-handle markers. The record trailer follows the third coordinate.
/// ```
pub(crate) mod wide_spatial_marker_coordinate_prefix {
    /// Offset of `coordinate_tag` (`bytes[2]`). Spec §2.
    pub(crate) const COORDINATE_TAG: usize = 64;
    /// Offset of `coordinates` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const COORDINATES: usize = 66;
}

/// Byte offsets for the `mate_list_header` record.
///
/// Spec §11.3. Record length 6 B.
///
/// ```text
/// The head of a Contents/Config-N-MatesList section.
/// ```
pub(crate) mod mate_list_header {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 6;
    /// Offset of `class_map_base` (`u32`, little-endian). Spec §11.3.
    pub(crate) const CLASS_MAP_BASE: usize = 0;
    /// Offset of `mate_count` (`u16`, little-endian). Spec §11.3.
    pub(crate) const MATE_COUNT: usize = 4;
}

/// Byte offsets for the `mate_name_tail` record.
///
/// Spec §11.3. Record length 163 B.
///
/// ```text
/// Offsets are from the end of the mate name. A D1 parameter name has the same first 16 bytes.
/// ```
pub(crate) mod mate_name_tail {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 163;
    /// Offset of `mark` (`u32`, little-endian). Spec §11.3.
    pub(crate) const MARK: usize = 4;
    /// Stated value of `mark` (`u32`). Spec §11.3.
    pub(crate) const MARK_VALUE: u32 = 0x4000_0000;
    /// Offset of `source_id` (`u32`, little-endian). Spec §11.3.
    pub(crate) const SOURCE_ID: usize = 8;
    /// Offset of `zero` (`u32`, little-endian). Spec §11.3.
    pub(crate) const ZERO: usize = 12;
    /// Stated value of `zero` (`u32`). Spec §11.3.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `suppressed` (`u8`). Spec §11.3.
    pub(crate) const SUPPRESSED: usize = 32;
}

/// Byte offsets for the `mate_operand_head` record.
///
/// Spec §11.3. Record length 13 B.
///
/// ```text
/// Offsets are from the end of the name tail.
/// ```
pub(crate) mod mate_operand_head {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 13;
    /// Offset of `alignment` (`u16`, little-endian). Spec §11.3.
    pub(crate) const ALIGNMENT: usize = 0;
    /// Offset of `flag` (`u8`). Spec §11.3.
    pub(crate) const FLAG: usize = 2;
    /// Offset of `zero_pair` (`bytes[2]`). Spec §11.3.
    pub(crate) const ZERO_PAIR: usize = 3;
    /// Stated value of `zero_pair` (`bytes[2]`). Spec §11.3.
    pub(crate) const ZERO_PAIR_VALUE: [u8; 2] = [0x00, 0x00];
    /// Offset of `count` (`u32`, little-endian). Spec §11.3.
    pub(crate) const COUNT: usize = 5;
    /// Offset of `zero` (`u32`, little-endian). Spec §11.3.
    pub(crate) const ZERO: usize = 9;
    /// Stated value of `zero` (`u32`). Spec §11.3.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `mate_parameter_value` record.
///
/// Spec §11.3. Record length 30 B.
///
/// ```text
/// Offsets are from the end of the D1 parameter name.
/// ```
pub(crate) mod mate_parameter_value {
    /// Offset of `value` (`f64`, little-endian). Spec §11.3.
    pub(crate) const VALUE: usize = 22;
}

/// Byte offsets for the `mate_side_mark` record.
///
/// Spec §11.3. Record length 20 B.
///
/// ```text
/// Offsets are from the marker.
/// ```
pub(crate) mod mate_side_mark {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 20;
    /// Offset of `marker` (`bytes[2]`). Spec §11.3.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `two` (`u16`, little-endian). Spec §11.3.
    pub(crate) const TWO: usize = 2;
    /// Stated value of `two` (`u16`). Spec §11.3.
    pub(crate) const TWO_VALUE: u16 = 0x0002;
    /// Offset of `zero` (`bytes[16]`). Spec §11.3.
    pub(crate) const ZERO: usize = 4;
}

/// Byte offsets for the `mate_concentric_tail` record.
///
/// Spec §11.3. Record length 16 B.
///
/// ```text
/// Offsets are from 16 bytes before the end of a concentric mate record.
/// ```
pub(crate) mod mate_concentric_tail {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 16;
    /// Offset of `empty_strings` (`bytes[8]`). Spec §11.3.
    pub(crate) const EMPTY_STRINGS: usize = 0;
    /// Stated value of `empty_strings` (`bytes[8]`). Spec §11.3.
    pub(crate) const EMPTY_STRINGS_VALUE: [u8; 8] =
        [0xff, 0xfe, 0xff, 0x00, 0xff, 0xfe, 0xff, 0x00];
    /// Offset of `lock_rotation` (`u32`, little-endian). Spec §11.3.
    pub(crate) const LOCK_ROTATION: usize = 8;
    /// Offset of `end_mark` (`u32`, little-endian). Spec §11.3.
    pub(crate) const END_MARK: usize = 12;
    /// Stated value of `end_mark` (`u32`). Spec §11.3.
    pub(crate) const END_MARK_VALUE: u32 = 0xffff_ffff;
}

/// Byte offsets for the `mate_distance_tail` record.
///
/// Spec §11.3. Record length 16 B.
///
/// ```text
/// Offsets are from 16 bytes before the end of a distance mate record.
/// ```
pub(crate) mod mate_distance_tail {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 16;
    /// Offset of `unflipped` (`u16`, little-endian). Spec §11.3.
    pub(crate) const UNFLIPPED: usize = 0;
    /// Offset of `close` (`bytes[14]`). Spec §11.3.
    pub(crate) const CLOSE: usize = 2;
    /// Stated value of `close` (`bytes[14]`). Spec §11.3.
    pub(crate) const CLOSE_VALUE: [u8; 14] = [
        0x01, 0x00, 0x03, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `mate_angle_tail` record.
///
/// Spec §11.3. Record length 38 B.
///
/// ```text
/// Offsets are from 38 bytes before the end of an angle mate record.
/// ```
pub(crate) mod mate_angle_tail {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 38;
    /// Offset of `lead` (`u32`, little-endian). Spec §11.3.
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`u32`). Spec §11.3.
    pub(crate) const LEAD_VALUE: u32 = 0x0000_0018;
    /// Offset of `unflipped` (`u32`, little-endian). Spec §11.3.
    pub(crate) const UNFLIPPED: usize = 4;
    /// Offset of `unit_pair` (`bytes[16]`). Spec §11.3.
    pub(crate) const UNIT_PAIR: usize = 22;
    /// Stated value of `unit_pair` (`bytes[16]`). Spec §11.3.
    pub(crate) const UNIT_PAIR_VALUE: [u8; 16] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0, 0x3f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xf0,
        0xbf,
    ];
}

/// Byte offsets for the `swift_gtol_display_head` record.
///
/// Spec §2.1. Record length 10 B.
///
/// ```text
/// Opening bytes of each SWIFT geometric-tolerance display after the first, which declares moDisplayGtol_c.
/// ```
pub(crate) mod swift_gtol_display_head {
    /// Stated value of `display_tag` (`u16`). Spec §2.1.
    pub(crate) const DISPLAY_TAG_VALUE: u16 = 0x8008;
    /// Offset of `body_word` (`u32`, little-endian). Spec §2.1.
    pub(crate) const BODY_WORD: usize = 4;
    /// Stated value of `body_word` (`u32`). Spec §2.1.
    pub(crate) const BODY_WORD_VALUE: u32 = 0x0000_0006;
    /// Offset of `compound_tag` (`u16`, little-endian). Spec §2.1.
    pub(crate) const COMPOUND_TAG: usize = 8;
    /// Stated value of `compound_tag` (`u16`). Spec §2.1.
    pub(crate) const COMPOUND_TAG_VALUE: u16 = 0x800a;
}

/// Byte offsets for the `swift_feature_reference` record.
///
/// Spec §2.1. Record length 10 B.
///
/// ```text
/// A tagged moSwiftFR_c object; the declared form writes the class declaration in place of the tag.
/// ```
pub(crate) mod swift_feature_reference {
    /// Record length in bytes. Spec §2.1.
    pub(crate) const LEN: usize = 10;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.1.
    pub(crate) const OBJECT_ID: usize = 2;
    /// Offset of `stamp` (`u32`, little-endian). Spec §2.1.
    pub(crate) const STAMP: usize = 6;
}

/// Byte offsets for the `identity_reference_header` record.
///
/// Spec §2.3. Record length 38 B.
///
/// ```text
/// Header of a face or edge identity reference; the hop entries follow at +38.
/// ```
pub(crate) mod identity_reference_header {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 38;
    /// Offset of `form` (`u32`, little-endian). Spec §2.3.
    pub(crate) const FORM: usize = 0;
    /// Stated value of `form` (`u32`). Spec §2.3.
    pub(crate) const FORM_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ZERO_WORD: usize = 4;
    /// Stated value of `zero_word` (`u32`). Spec §2.3.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `hop_count` (`u32`, little-endian). Spec §2.3.
    pub(crate) const HOP_COUNT: usize = 8;
    /// Offset of `marker` (`bytes[16]`). Spec §2.3.
    pub(crate) const MARKER: usize = 20;
    /// Stated value of `marker` (`bytes[16]`). Spec §2.3.
    pub(crate) const MARKER_VALUE: [u8; 16] = [
        0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2, 0x54, 0x7d, 0xc3, 0x94, 0x25, 0xad, 0x49, 0xb2,
        0x54,
    ];
    /// Offset of `zero_tail` (`u16`, little-endian). Spec §2.3.
    pub(crate) const ZERO_TAIL: usize = 36;
    /// Stated value of `zero_tail` (`u16`). Spec §2.3.
    pub(crate) const ZERO_TAIL_VALUE: u16 = 0x0000;
}

/// Byte offsets for the `identity_hop_body` record.
///
/// Spec §2.3. Record length 14 B.
///
/// ```text
/// Head of an identity-representation object whose `moFR_c` object is tagged and refers to a document already written.
/// ```
pub(crate) mod identity_hop_body {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 14;
    /// Offset of `zero` (`u16`, little-endian). Spec §2.3.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u16`). Spec §2.3.
    pub(crate) const ZERO_VALUE: u16 = 0x0000;
    /// Offset of `record_tag` (`u16`, little-endian). Spec §2.3.
    pub(crate) const RECORD_TAG: usize = 2;
    /// Offset of `document` (`u16`, little-endian). Spec §2.3.
    pub(crate) const DOCUMENT: usize = 4;
    /// Offset of `producer` (`u32`, little-endian). Spec §2.3.
    pub(crate) const PRODUCER: usize = 6;
    /// Offset of `timestamp` (`u32`, little-endian). Spec §2.3.
    pub(crate) const TIMESTAMP: usize = 10;
}

/// Byte offsets for the `three_int_identity_own` record.
///
/// Spec §2.3. Record length 12 B.
///
/// ```text
/// Own bytes of a three-integer identity representation; they follow its `moFR_c` object.
/// ```
pub(crate) mod three_int_identity_own {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `named_object_header` record.
///
/// Spec §2.3. Record length 16 B.
///
/// ```text
/// Offsets from the end of the name object's string. A Unicode CString follows at +16.
/// ```
pub(crate) mod named_object_header {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 16;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.3.
    pub(crate) const OBJECT_ID: usize = 8;
    /// Offset of `word_12` (`u32`, little-endian). Spec §2.3.
    pub(crate) const WORD_12: usize = 12;
}

/// Byte offsets for the `feature_object_block_head` record.
///
/// Spec §2.3. Record length 55 B.
///
/// ```text
/// Offsets from the end of the named-object header's string, with an empty input list (n = 0); n inputs insert n object pointers at +8. An extrusion feature class writes two more bytes before +20. A Unicode CString follows at +55.
/// ```
pub(crate) mod feature_object_block_head {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 55;
    /// Offset of `input_zero` (`u32`, little-endian). Spec §2.3.
    pub(crate) const INPUT_ZERO: usize = 0;
    /// Offset of `input_count` (`u16`, little-endian). Spec §2.3.
    pub(crate) const INPUT_COUNT: usize = 6;
    /// Offset of `input_word` (`u32`, little-endian). Spec §2.3.
    pub(crate) const INPUT_WORD: usize = 8;
    /// Offset of `suppressed` (`u16`, little-endian). Spec §2.3.
    pub(crate) const SUPPRESSED: usize = 12;
    /// Offset of `zero_14` (`u16`, little-endian). Spec §2.3.
    pub(crate) const ZERO_14: usize = 14;
}

/// Byte offsets for the `profile_block_after_instance_prefix` record.
///
/// Spec §2.3. Record length 11 B.
pub(crate) mod profile_block_after_instance_prefix {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 11;
}

/// Byte offsets for the `feature_object_block_tail` record.
///
/// Spec §2.3. Record length 64 B.
///
/// ```text
/// Offsets from the end of the head's +55 CString. The tail has 60, 64 or 68 bytes; the last two u32 fields are optional.
/// ```
pub(crate) mod feature_object_block_tail {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 64;
    /// Offset of `marker` (`bytes[5]`). Spec §2.3.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `slot` (`u8`). Spec §2.3.
    pub(crate) const SLOT: usize = 5;
    /// Offset of `all_ones` (`bytes[8]`). Spec §2.3.
    pub(crate) const ALL_ONES: usize = 6;
    /// Offset of `minus_one` (`f32`, little-endian). Spec §2.3.
    pub(crate) const MINUS_ONE: usize = 14;
    /// Offset of `two` (`u16`, little-endian). Spec §2.3.
    pub(crate) const TWO: usize = 54;
}

/// Byte offsets for the `feature_object_block_tail_short` record.
///
/// Spec §2.3. Record length 60 B.
///
/// ```text
/// Offsets from the block tail marker. The body head follows the word at +56.
/// ```
pub(crate) mod feature_object_block_tail_short {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 60;
    /// Offset of `two` (`u16`, little-endian). Spec §2.3.
    pub(crate) const TWO: usize = 54;
}

/// Byte offsets for the `feature_object_block_tail_compact` record.
///
/// Spec §2.3. Record length 38 B.
pub(crate) mod feature_object_block_tail_compact {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 38;
}

/// Byte offsets for the `feature_body_head_compact_end` record.
///
/// Spec §2.3. Record length 16 B.
pub(crate) mod feature_body_head_compact_end {
    /// Offset of `data` (`bytes[10]`). Spec §2.3.
    pub(crate) const DATA: usize = 2;
    /// Offset of `last_one` (`u32`, little-endian). Spec §2.3.
    pub(crate) const LAST_ONE: usize = 12;
}

/// Byte offsets for the `atom_compact_null_header` record.
///
/// Spec §Configuration objects. Record length 16 B.
pub(crate) mod atom_compact_null_header {
    /// Record length in bytes. Spec §Configuration objects.
    pub(crate) const LEN: usize = 16;
    /// Offset of `name_tag` (`u16`, little-endian). Spec §Configuration objects.
    pub(crate) const NAME_TAG: usize = 0;
}

/// Byte offsets for the `atom_data` record.
///
/// Spec §Configuration objects. Record length 64 B.
pub(crate) mod atom_data {
    /// Record length in bytes. Spec §Configuration objects.
    pub(crate) const LEN: usize = 64;
}

/// Byte offsets for the `ref_plane_body` record.
///
/// Spec §2.3. Record length 140 B.
///
/// ```text
/// Offsets from the end of the feature-object block. Ten zero bytes follow at +140, or six below swVersion 13000. A plane below swVersion 7000 writes 40 zero bytes at +68 and stands four bytes earlier from +108 (`ref_plane_body_short_lead_tail_six`, `ref_plane_body_short_lead_tail_four`).
/// ```
pub(crate) mod ref_plane_body {
    /// Offset of `one_34` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE_34: usize = 34;
    /// Offset of `zero_38` (`bytes[16]`). Spec §2.3.
    pub(crate) const ZERO_38: usize = 38;
    /// Offset of `one_54` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE_54: usize = 54;
}

/// Byte offsets for the `units_length_unit_compound_three_word` record.
///
/// Spec §Configuration objects. Record length 46 B.
///
/// ```text
/// A `moLengthUserUnits_c` object after its class declaration, through its unit code, with the three-word base of a compound document. The table's `moNumberUserUnits_c` object is 44 bytes long.
/// ```
pub(crate) mod units_length_unit_compound_three_word {
    /// Offset of `display_decimals` (`u32`, little-endian). Spec §Configuration objects.
    pub(crate) const DISPLAY_DECIMALS: usize = 0;
    /// Offset of `unit_code` (`u16`, little-endian). Spec §Configuration objects.
    pub(crate) const UNIT_CODE: usize = 44;
}

/// Byte offsets for the `units_length_unit_compound_four_word` record.
///
/// Spec §Configuration objects. Record length 50 B.
///
/// ```text
/// A `moLengthUserUnits_c` object after its class declaration, through its unit code, with the four-word base of a compound document. The table's `moNumberUserUnits_c` object is 48 bytes long.
/// ```
pub(crate) mod units_length_unit_compound_four_word {
    /// Offset of `display_decimals` (`u32`, little-endian). Spec §Configuration objects.
    pub(crate) const DISPLAY_DECIMALS: usize = 0;
    /// Offset of `unit_code` (`u16`, little-endian). Spec §Configuration objects.
    pub(crate) const UNIT_CODE: usize = 48;
}

/// Byte offsets for the `units_length_unit_block` record.
///
/// Spec §Configuration objects. Record length 64 B.
///
/// ```text
/// A `moLengthUserUnits_c` object after its class declaration, through its unit code, in a block-container document. The table's `moNumberUserUnits_c` object is 62 bytes long.
/// ```
pub(crate) mod units_length_unit_block {
    /// Offset of `display_decimals` (`u32`, little-endian). Spec §Configuration objects.
    pub(crate) const DISPLAY_DECIMALS: usize = 0;
    /// Offset of `unit_code` (`u16`, little-endian). Spec §Configuration objects.
    pub(crate) const UNIT_CODE: usize = 62;
}

/// Byte offsets for the `sketch_record_head` record.
///
/// Spec §Sketch objects. Record length 64 B.
///
/// ```text
/// Head of every `sgSketch` record with a null object pointer at +35. In files before swVersion 11000 the eight zero bytes at +56 are absent.
/// ```
pub(crate) mod sketch_record_head {
    /// Offset of `schema` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const SCHEMA: usize = 2;
    /// Offset of `attribute_minus_one` (`f32`, little-endian). Spec §Sketch objects.
    pub(crate) const ATTRIBUTE_MINUS_ONE: usize = 13;
    /// Offset of `kind` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const KIND: usize = 17;
    /// Offset of `locus` (`bytes[4]`). Spec §Sketch objects.
    pub(crate) const LOCUS: usize = 23;
    /// Offset of `role` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const ROLE: usize = 27;
    /// Offset of `state` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const STATE: usize = 29;
    /// Offset of `minus_one` (`f32`, little-endian). Spec §Sketch objects.
    pub(crate) const MINUS_ONE: usize = 31;
    /// Offset of `object_pointer` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const OBJECT_POINTER: usize = 35;
    /// Offset of `selector` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const SELECTOR: usize = 37;
    /// Offset of `zero_pad` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const ZERO_PAD: usize = 56;
}

/// Byte offsets for the `sketch_record_head_48` record.
///
/// Spec §Sketch objects. Record length 48 B.
///
/// ```text
/// Head of a record of schema `07 00` without the f32 `-1` at +13 and +31, with f64 `1` at +40 or an object written at +27. Point and curve fields follow at +48.
/// ```
pub(crate) mod sketch_record_head_48 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 48;
    /// Offset of `tag` (`bytes[2]`). Spec §Sketch objects.
    pub(crate) const TAG: usize = 0;
    /// Stated value of `tag` (`bytes[2]`). Spec §Sketch objects.
    pub(crate) const TAG_VALUE: [u8; 2] = [0xff, 0xff];
    /// Offset of `schema` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const SCHEMA: usize = 2;
    /// Stated value of `schema` (`u16`). Spec §Sketch objects.
    pub(crate) const SCHEMA_VALUE: u16 = 0x0007;
    /// Offset of `attribute_word` (`i32`, little-endian). Spec §Sketch objects.
    pub(crate) const ATTRIBUTE_WORD: usize = 5;
    /// Stated value of `attribute_word` (`i32`). Spec §Sketch objects.
    pub(crate) const ATTRIBUTE_WORD_VALUE: i32 = -1;
    /// Offset of `kind` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const KIND: usize = 13;
    /// Offset of `zero_word` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const ZERO_WORD: usize = 17;
    /// Stated value of `zero_word` (`u16`). Spec §Sketch objects.
    pub(crate) const ZERO_WORD_VALUE: u16 = 0x0000;
    /// Offset of `locus` (`bytes[4]`). Spec §Sketch objects.
    pub(crate) const LOCUS: usize = 19;
    /// Offset of `role` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const ROLE: usize = 23;
    /// Offset of `state` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const STATE: usize = 25;
    /// Offset of `object_pointer` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const OBJECT_POINTER: usize = 27;
    /// Offset of `selector` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const SELECTOR: usize = 29;
    /// Offset of `unit` (`f64`, little-endian). Spec §Sketch objects.
    pub(crate) const UNIT: usize = 40;
    /// Stated value of `unit` (`f64`). Spec §Sketch objects.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
}

/// Byte offsets for the `sketch_record_head_42` record.
///
/// Spec §Sketch objects. Record length 42 B.
///
/// ```text
/// Head of a record of schema `07 00` without the f32 `-1` at +13 and +31 and without f64 `1`. Point and curve fields follow at +42.
/// ```
pub(crate) mod sketch_record_head_42 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 42;
    /// Offset of `kind` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const KIND: usize = 13;
    /// Offset of `locus` (`bytes[4]`). Spec §Sketch objects.
    pub(crate) const LOCUS: usize = 19;
    /// Offset of `role` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const ROLE: usize = 23;
    /// Offset of `state` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const STATE: usize = 25;
    /// Offset of `object_pointer` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const OBJECT_POINTER: usize = 29;
    /// Offset of `selector` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const SELECTOR: usize = 31;
}

/// Byte offsets for the `sketch_line_record_42` record.
///
/// Spec §Sketch objects. Record length 68 B.
///
/// ```text
/// A line after a 42-byte head: no curve type stands between its f64 `-1` and its closing u16, u32 and u32 record identifier.
/// ```
pub(crate) mod sketch_line_record_42 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 68;
}

/// Byte offsets for the `sketch_line_record` record.
///
/// Spec §Sketch objects. Record length 92 B.
///
/// ```text
/// A curve record with curve type `0` after a 64-byte head. The endpoint indices are zero-based positions in the point records of the same `sgSketch` object.
/// ```
pub(crate) mod sketch_line_record {
    /// Offset of `trailer` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const TRAILER: usize = 84;
    /// Offset of `record_id` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RECORD_ID: usize = 88;
}

/// Byte offsets for the `sketch_arc_record` record.
///
/// Spec §Sketch objects. Record length 112 B.
///
/// ```text
/// A curve record with sense `1` or `-1` after a 64-byte head. Equal endpoint indices make the full circle about the centre point record.
/// ```
pub(crate) mod sketch_arc_record {
    /// Offset of `start` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const START: usize = 64;
    /// Offset of `minus_one` (`f64`, little-endian). Spec §Sketch objects.
    pub(crate) const MINUS_ONE: usize = 72;
    /// Offset of `sense` (`i32`, little-endian). Spec §Sketch objects.
    pub(crate) const SENSE: usize = 80;
    /// Offset of `center` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const CENTER: usize = 84;
    /// Offset of `minus_two` (`i32[4]`, little-endian). Spec §Sketch objects.
    pub(crate) const MINUS_TWO: usize = 86;
}

/// Byte offsets for the `sketch_arc_record_legacy` record.
///
/// Spec §Sketch objects. Record length 104 B.
///
/// ```text
/// sketch_arc_record without the eight zero bytes of the head: every field after the head stands 8 bytes earlier.
/// ```
pub(crate) mod sketch_arc_record_legacy {
    /// Offset of `start` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const START: usize = 56;
}

/// Byte offsets for the `display_lists_extended_metadata` record.
///
/// Spec §8. Record length 128 B.
///
/// ```text
/// Offsets begin at the exact sixth-descriptor payload end M. The complete interval ends before the next table header.
/// ```
pub(crate) mod display_lists_extended_metadata {
    /// Offset of `state` (`u32`, little-endian). Spec §8.
    pub(crate) const STATE: usize = 96;
    /// Offset of `face_key` (`u32`, little-endian). Spec §8.
    pub(crate) const FACE_KEY: usize = 100;
}

/// Byte offsets for the `visual_component_body_prefix` record.
///
/// Spec §8. Record length 17 B.
///
/// ```text
/// Relative to a moCompSolidBody_c body. The identity scalar resolves only through a current BODY native attribute owner.
/// ```
pub(crate) mod visual_component_body_prefix {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 17;
    /// Offset of `class_token` (`u16`, little-endian). Spec §8.
    pub(crate) const CLASS_TOKEN: usize = 0;
    /// Offset of `zero_padding` (`bytes[7]`). Spec §8.
    pub(crate) const ZERO_PADDING: usize = 2;
    /// Stated value of `zero_padding` (`bytes[7]`). Spec §8.
    pub(crate) const ZERO_PADDING_VALUE: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `identity` (`u32`, little-endian). Spec §8.
    pub(crate) const IDENTITY: usize = 9;
    /// Offset of `identity_copy` (`u32`, little-endian). Spec §8.
    pub(crate) const IDENTITY_COPY: usize = 13;
}

/// Byte offsets for the `named_padding_header` record.
///
/// Spec §1.4. Record length 40 B.
///
/// ```text
/// Marker-relative central-like padding prefix. The name follows at +40; the complete physical cell includes its opaque prefix and residual.
/// ```
pub(crate) mod named_padding_header {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 40;
    /// Offset of `two_l` (`u32`, little-endian). Spec §1.4.
    pub(crate) const TWO_L: usize = 10;
    /// Offset of `half_l` (`u32`, little-endian). Spec §1.4.
    pub(crate) const HALF_L: usize = 14;
    /// Offset of `l` (`u32`, little-endian). Spec §1.4.
    pub(crate) const L: usize = 18;
    /// Offset of `name_len` (`u16`, little-endian). Spec §1.4.
    pub(crate) const NAME_LEN: usize = 22;
    /// Offset of `extra_len` (`u16`, little-endian). Spec §1.4.
    pub(crate) const EXTRA_LEN: usize = 24;
}

/// Byte offsets for the `footer_padding_body` record.
///
/// Spec §1.4. Record length 18 B.
///
/// ```text
/// Body-relative ordinary footer fields. Complete cell stride and body displacement come from the five_l scaling and exact footer tiling.
/// ```
pub(crate) mod footer_padding_body {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 18;
    /// Offset of `disk_fields` (`u32`, little-endian). Spec §1.4.
    pub(crate) const DISK_FIELDS: usize = 0;
    /// Offset of `entries_disk` (`u16`, little-endian). Spec §1.4.
    pub(crate) const ENTRIES_DISK: usize = 4;
    /// Offset of `entries_total` (`u16`, little-endian). Spec §1.4.
    pub(crate) const ENTRIES_TOTAL: usize = 6;
    /// Offset of `named_stride` (`u32`, little-endian). Spec §1.4.
    pub(crate) const NAMED_STRIDE: usize = 8;
    /// Offset of `five_l` (`u32`, little-endian). Spec §1.4.
    pub(crate) const FIVE_L: usize = 12;
    /// Offset of `comment_len` (`u16`, little-endian). Spec §1.4.
    pub(crate) const COMMENT_LEN: usize = 16;
}

/// Byte offsets for the `zip_eocd_header` record.
///
/// Spec §1.4. Record length 22 B.
///
/// ```text
/// Native ZIP EOCD header, including substituted signature. Its count and both directory locators distinguish the real root from ordinary footer bodies.
/// ```
pub(crate) mod zip_eocd_header {
    /// Record length in bytes. Spec §1.4.
    pub(crate) const LEN: usize = 22;
    /// Offset of `disk_number` (`u16`, little-endian). Spec §1.4.
    pub(crate) const DISK_NUMBER: usize = 4;
    /// Offset of `central_disk` (`u16`, little-endian). Spec §1.4.
    pub(crate) const CENTRAL_DISK: usize = 6;
    /// Offset of `entries_disk` (`u16`, little-endian). Spec §1.4.
    pub(crate) const ENTRIES_DISK: usize = 8;
    /// Offset of `entries_total` (`u16`, little-endian). Spec §1.4.
    pub(crate) const ENTRIES_TOTAL: usize = 10;
    /// Offset of `central_size` (`u32`, little-endian). Spec §1.4.
    pub(crate) const CENTRAL_SIZE: usize = 12;
    /// Offset of `central_offset` (`u32`, little-endian). Spec §1.4.
    pub(crate) const CENTRAL_OFFSET: usize = 16;
    /// Offset of `comment_len` (`u16`, little-endian). Spec §1.4.
    pub(crate) const COMMENT_LEN: usize = 20;
}

/// Byte offsets for the `mfc_new_class_header` record.
///
/// Spec §8. Record length 6 B.
pub(crate) mod mfc_new_class_header {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 6;
    /// Offset of `tag` (`u16`, little-endian). Spec §8.
    pub(crate) const TAG: usize = 0;
    /// Offset of `schema` (`u16`, little-endian). Spec §8.
    pub(crate) const SCHEMA: usize = 2;
    /// Offset of `name_length` (`u16`, little-endian). Spec §8.
    pub(crate) const NAME_LENGTH: usize = 4;
}

/// Byte offsets for the `part_root_short` record.
///
/// Spec §8. Record length 4 B.
pub(crate) mod part_root_short {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 4;
    /// Offset of `first_word` (`u32`, little-endian). Spec §8.
    pub(crate) const FIRST_WORD: usize = 0;
}

/// Byte offsets for the `part_root_long` record.
///
/// Spec §8. Record length 12 B.
pub(crate) mod part_root_long {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 12;
    /// Offset of `reserved` (`u32`, little-endian). Spec §8.
    pub(crate) const RESERVED: usize = 4;
    /// Offset of `trailing_word` (`u32`, little-endian). Spec §8.
    pub(crate) const TRAILING_WORD: usize = 8;
}

/// Byte offsets for the `component_edge_type_signature` record.
///
/// Spec §2. Record length 12 B.
pub(crate) mod component_edge_type_signature {
    /// Offset of `native_feature_object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const NATIVE_FEATURE_OBJECT_ID: usize = 4;
}

/// Byte offsets for the `parasolid_terminal` record.
///
/// Spec §3.1.1. Record length 4 B.
///
/// ```text
/// Valid only at the effective-schema node cursor boundary.
/// ```
pub(crate) mod parasolid_terminal {
    /// Record length in bytes. Spec §3.1.1.
    pub(crate) const LEN: usize = 4;
    /// Offset of `node_type` (`u16`, big-endian). Spec §3.1.1.
    pub(crate) const NODE_TYPE: usize = 0;
    /// Stated value of `node_type` (`u16`). Spec §3.1.1.
    pub(crate) const NODE_TYPE_VALUE: u16 = 0x0001;
    /// Offset of `null_index_wire` (`u16`, big-endian). Spec §3.1.1.
    pub(crate) const NULL_INDEX_WIRE: usize = 2;
    /// Stated value of `null_index_wire` (`u16`). Spec §3.1.1.
    pub(crate) const NULL_INDEX_WIRE_VALUE: u16 = 0x0001;
}

/// Byte offsets for the `weldment_xt_entry_prefix` record.
///
/// Spec §3.1.1. Record length 8 B.
///
/// ```text
/// Direct ThirdPty/WELDMENT_STORAGE carrier prefix; XT begins at +8.
/// ```
pub(crate) mod weldment_xt_entry_prefix {
    /// Record length in bytes. Spec §3.1.1.
    pub(crate) const LEN: usize = 8;
    /// Offset of `leading_word` (`u32`, little-endian). Spec §3.1.1.
    pub(crate) const LEADING_WORD: usize = 0;
    /// Stated value of `leading_word` (`u32`). Spec §3.1.1.
    pub(crate) const LEADING_WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `stream_len` (`u32`, little-endian). Spec §3.1.1.
    pub(crate) const STREAM_LEN: usize = 4;
}

/// Byte offsets for the `equation_token_words` record.
///
/// Spec §2. Record length 16 B.
///
/// ```text
/// Follows the counted string of each token of a relation side stored as tokens; the repeated assigned name has no words.
/// ```
pub(crate) mod equation_token_words {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 16;
}

/// Byte offsets for the `equation_expression_separator` record.
///
/// Spec §2. Record length 10 B.
///
/// ```text
/// The expression side's class tag and token count follow.
/// ```
pub(crate) mod equation_expression_separator {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 10;
    /// Stated value of `separator_lead` (`bytes[8]`). Spec §2.
    pub(crate) const SEPARATOR_LEAD_VALUE: [u8; 8] =
        [0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `equation_dimension_reference_token` record.
///
/// Spec §2. Record length 16 B.
///
/// ```text
/// The first reference of a stream declares the two classes in place of their repeat tokens; its four zero bytes and value follow the same way. The reference's handle objects and name token follow the value.
/// ```
pub(crate) mod equation_dimension_reference_token {
    /// Offset of `dimension_pad` (`bytes[4]`). Spec §2.
    pub(crate) const DIMENSION_PAD: usize = 2;
    /// Stated value of `dimension_pad` (`bytes[4]`). Spec §2.
    pub(crate) const DIMENSION_PAD_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
    /// Offset of `wrapper_class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const WRAPPER_CLASS_TOKEN: usize = 6;
    /// Offset of `stored_value` (`f64`, little-endian). Spec §2.
    pub(crate) const STORED_VALUE: usize = 8;
}

/// Byte offsets for the `draft_declared_neutral_frame` record.
///
/// Spec §2. Record length 120 B.
pub(crate) mod draft_declared_neutral_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 120;
    /// Offset of `zero_at_8` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AT_8: usize = 8;
    /// Offset of `address` (`u32`, little-endian). Spec §2.
    pub(crate) const ADDRESS: usize = 12;
    /// Offset of `prefix_zero` (`bytes[8]`). Spec §2.
    pub(crate) const PREFIX_ZERO: usize = 16;
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §2.
    pub(crate) const BOUNDS: usize = 24;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 56;
    /// Offset of `pull_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const PULL_DIRECTION: usize = 80;
    /// Offset of `zero_tail` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 104;
}

/// Byte offsets for the `draft_pull_normal_at_16` record.
///
/// Spec §2. Record length 96 B.
pub(crate) mod draft_pull_normal_at_16 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 96;
    /// Offset of `zero_at_8` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AT_8: usize = 8;
    /// Stated value of `zero_at_8` (`u32`). Spec §2.
    pub(crate) const ZERO_AT_8_VALUE: u32 = 0x0000_0000;
    /// Offset of `version_word` (`u32`, little-endian). Spec §2.
    #[cfg(test)]
    pub(crate) const VERSION_WORD: usize = 12;
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §2.
    pub(crate) const BOUNDS: usize = 16;
    /// Offset of `pull_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const PULL_DIRECTION: usize = 72;
}

/// Byte offsets for the `draft_pull_normal_at_28` record.
///
/// Spec §2. Record length 108 B.
pub(crate) mod draft_pull_normal_at_28 {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 108;
    /// Offset of `zero_at_8` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_AT_8: usize = 8;
    /// Stated value of `zero_at_8` (`u32`). Spec §2.
    pub(crate) const ZERO_AT_8_VALUE: u32 = 0x0000_0000;
    /// Offset of `version_word` (`u32`, little-endian). Spec §2.
    #[cfg(test)]
    pub(crate) const VERSION_WORD: usize = 12;
    /// Offset of `extra_zero` (`u32`, little-endian). Spec §2.
    pub(crate) const EXTRA_ZERO: usize = 16;
    /// Stated value of `extra_zero` (`u32`). Spec §2.
    pub(crate) const EXTRA_ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `pad` (`bytes[8]`). Spec §2.
    pub(crate) const PAD: usize = 20;
    /// Stated value of `pad` (`bytes[8]`). Spec §2.
    pub(crate) const PAD_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §2.
    pub(crate) const BOUNDS: usize = 28;
    /// Offset of `pull_direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const PULL_DIRECTION: usize = 84;
}

/// Byte offsets for the `relation_handle_cell_narrow` record.
///
/// Spec §2. Record length 12 B.
///
/// ```text
/// The class reference is a u16 tag.
/// ```
pub(crate) mod relation_handle_cell_narrow {
    /// Offset of `sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const SENTINEL: usize = 4;
    /// Offset of `zero_tail` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 8;
}

/// Byte offsets for the `configuration_manager_scalar_prefix` record.
///
/// Spec §8. Record length 125 B.
///
/// ```text
/// Read prefix only; it does not delimit the configuration graph.
/// ```
pub(crate) mod configuration_manager_scalar_prefix {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 125;
    /// Offset of `minor_version` (`u32`, little-endian). Spec §8.
    pub(crate) const MINOR_VERSION: usize = 66;
    /// Offset of `state_count` (`u8`). Spec §8.
    pub(crate) const STATE_COUNT: usize = 107;
    /// Offset of `filetime` (`u64`, little-endian). Spec §8.
    pub(crate) const FILETIME: usize = 117;
}

/// Byte offsets for the `compact_principal_plane_component` record.
///
/// Spec §2. Record length 138 B.
pub(crate) mod compact_principal_plane_component {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 138;
    /// Offset of `source` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE: usize = 0;
    /// Offset of `reserved` (`bytes[2]`). Spec §2.
    pub(crate) const RESERVED: usize = 8;
    /// Offset of `selector` (`u32`, little-endian). Spec §2.
    pub(crate) const SELECTOR: usize = 10;
    /// Offset of `matrix_present` (`u8`). Spec §2.
    pub(crate) const MATRIX_PRESENT: usize = 14;
    /// Offset of `basis` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const BASIS: usize = 15;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const TRANSLATION: usize = 87;
    /// Offset of `scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SCALE: usize = 111;
    /// Offset of `trailer_reserved` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 119;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 122;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 126;
}

/// Byte offsets for the `compact_component_plane_frame` record.
///
/// Spec §2. Record length 138 B.
///
/// ```text
/// A component frame record with one frame: the sketch frame.
/// ```
pub(crate) mod compact_component_plane_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 138;
    /// Offset of `source` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE: usize = 0;
    /// Offset of `reserved` (`bytes[2]`). Spec §2.
    pub(crate) const RESERVED: usize = 8;
    /// Offset of `matrix_present` (`u8`). Spec §2.
    pub(crate) const MATRIX_PRESENT: usize = 14;
    /// Offset of `basis` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const BASIS: usize = 15;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const TRANSLATION: usize = 87;
    /// Offset of `scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SCALE: usize = 111;
    /// Offset of `trailer_reserved` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 119;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 122;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 126;
}

/// Byte offsets for the `compact_component_plane_second_translation` record.
///
/// Spec §2. Record length 164 B.
///
/// ```text
/// A component frame record whose first frame is followed by a second frame with no rotation. The first frame is the sketch frame.
/// ```
pub(crate) mod compact_component_plane_second_translation {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 164;
    /// Offset of `second_marker` (`bytes[3]`). Spec §2.
    pub(crate) const SECOND_MARKER: usize = 119;
    /// Offset of `second_flag` (`u8`). Spec §2.
    pub(crate) const SECOND_FLAG: usize = 122;
    /// Offset of `second_translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SECOND_TRANSLATION: usize = 123;
    /// Offset of `second_scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SECOND_SCALE: usize = 147;
    /// Offset of `trailer_reserved` (`u8`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 155;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 156;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 160;
}

/// Byte offsets for the `compact_component_plane_second_rotation` record.
///
/// Spec §2. Record length 236 B.
///
/// ```text
/// A component frame record whose first frame is followed by a second frame with a rotation. The first frame is the sketch frame.
/// ```
pub(crate) mod compact_component_plane_second_rotation {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 236;
    /// Offset of `second_basis` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const SECOND_BASIS: usize = 123;
    /// Offset of `second_translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SECOND_TRANSLATION: usize = 195;
    /// Offset of `second_scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SECOND_SCALE: usize = 219;
    /// Offset of `trailer_reserved` (`u8`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 227;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 228;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 232;
}

/// Byte offsets for the `compact_principal_plane_component_second_translation` record.
///
/// Spec §2. Record length 164 B.
///
/// ```text
/// A principal-plane component record whose first frame is followed by a second frame with no rotation. The first frame is the sketch frame.
/// ```
pub(crate) mod compact_principal_plane_component_second_translation {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 164;
    /// Offset of `second_marker` (`bytes[3]`). Spec §2.
    pub(crate) const SECOND_MARKER: usize = 119;
    /// Offset of `second_flag` (`u8`). Spec §2.
    pub(crate) const SECOND_FLAG: usize = 122;
    /// Offset of `second_translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SECOND_TRANSLATION: usize = 123;
    /// Offset of `second_scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SECOND_SCALE: usize = 147;
    /// Offset of `trailer_reserved` (`u8`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 155;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 156;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 160;
}

/// Byte offsets for the `compact_principal_plane_component_second_rotation` record.
///
/// Spec §2. Record length 236 B.
///
/// ```text
/// A principal-plane component record whose first frame is followed by a second frame with a rotation. The first frame is the sketch frame.
/// ```
pub(crate) mod compact_principal_plane_component_second_rotation {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 236;
    /// Offset of `second_basis` (`f64[9]`, little-endian). Spec §2.
    pub(crate) const SECOND_BASIS: usize = 123;
    /// Offset of `second_translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SECOND_TRANSLATION: usize = 195;
    /// Offset of `second_scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SECOND_SCALE: usize = 219;
    /// Offset of `trailer_reserved` (`u8`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 227;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 228;
    /// Offset of `trailer_sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 232;
}

/// Byte offsets for the `compact_offset_front_plane_component` record.
///
/// Spec §2. Record length 63 B.
///
/// ```text
/// A component record with no matrix. The sketch frame has the Front axes and the origin -t.
/// ```
pub(crate) mod compact_offset_front_plane_component {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 63;
    /// Offset of `source` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE: usize = 0;
    /// Offset of `reserved` (`bytes[2]`). Spec §2.
    pub(crate) const RESERVED: usize = 8;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const TRANSLATION: usize = 15;
    /// Offset of `scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SCALE: usize = 39;
    /// Offset of `trailer_reserved` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_RESERVED: usize = 47;
    /// Offset of `trailer_kind` (`u32`, little-endian). Spec §2.
    pub(crate) const TRAILER_KIND: usize = 50;
    /// Offset of `trailer_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_SENTINEL: usize = 54;
    /// Offset of `trailer_zero` (`bytes[4]`). Spec §2.
    pub(crate) const TRAILER_ZERO: usize = 58;
    /// Offset of `object_kind` (`u8`). Spec §2.
    pub(crate) const OBJECT_KIND: usize = 62;
}

/// Byte offsets for the `extrusion_compact_operation_trailer` record.
///
/// Spec §2. Record length 40 B.
pub(crate) mod extrusion_compact_operation_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 40;
    /// Offset of `continuation_word` (`u16`, little-endian). Spec §2.
    pub(crate) const CONTINUATION_WORD: usize = 16;
    /// Offset of `marker` (`u16`, little-endian). Spec §2.
    pub(crate) const MARKER: usize = 18;
    /// Offset of `reference` (`u16`, little-endian). Spec §2.
    pub(crate) const REFERENCE: usize = 20;
    /// Offset of `zero_after_reference` (`bytes[12]`). Spec §2.
    pub(crate) const ZERO_AFTER_REFERENCE: usize = 22;
    /// Offset of `final_token` (`u16`, little-endian). Spec §2.
    pub(crate) const FINAL_TOKEN: usize = 34;
    /// Offset of `zero_tail` (`bytes[4]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 36;
}

/// Byte offsets for the `extrusion_end_spec_header` record.
///
/// Spec §2. Record length 26 B.
///
/// ```text
/// Offsets from the end-spec anchor: the class token, or the final `_c` bytes of a direct `moEndSpec_c` declaration. The compact blind form omits the second-direction word and begins its display-distance dimension child at +22; the other forms begin their continuation at +26.
/// ```
pub(crate) mod extrusion_end_spec_header {
    /// Offset of `zero_after_class` (`bytes[2]`). Spec §2.
    pub(crate) const ZERO_AFTER_CLASS: usize = 2;
    /// Offset of `direction_count` (`u32`, little-endian). Spec §2.
    pub(crate) const DIRECTION_COUNT: usize = 4;
    /// Offset of `boolean_word` (`u32`, little-endian). Spec §2.
    pub(crate) const BOOLEAN_WORD: usize = 8;
    /// Offset of `reversal` (`u32`, little-endian). Spec §2.
    pub(crate) const REVERSAL: usize = 12;
}

/// Byte offsets for the `extrusion_depth_dimension_travel` record.
///
/// Spec §2. Record length 129 B.
///
/// ```text
/// Offsets from the f64 value of an extrusion depth dimension. The points and the direction are in model coordinates; the points are in metres.
/// ```
pub(crate) mod extrusion_depth_dimension_travel {
    /// Offset of `value` (`f64`, little-endian). Spec §2.
    pub(crate) const VALUE: usize = 0;
    /// Offset of `trailer_zero_prefix` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_ZERO_PREFIX: usize = 8;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 11;
    /// Offset of `zero_before_points` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_BEFORE_POINTS: usize = 15;
    /// Offset of `start_point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const START_POINT: usize = 31;
    /// Offset of `end_point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const END_POINT: usize = 55;
    /// Offset of `zero_after_points` (`bytes[24]`). Spec §2.
    pub(crate) const ZERO_AFTER_POINTS: usize = 79;
    /// Offset of `direction_marker` (`u16`, little-endian). Spec §2.
    pub(crate) const DIRECTION_MARKER: usize = 103;
    /// Stated value of `direction_marker` (`u16`). Spec §2.
    pub(crate) const DIRECTION_MARKER_VALUE: u16 = 0x0001;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const DIRECTION: usize = 105;
}

/// Byte offsets for the `extrusion_vertex_point_tail` record.
///
/// Spec §2. Record length 8 B.
///
/// ```text
/// Offsets from the end of the run of i32 -12345 words. As many zero u32 words as the run holds follow, then the position as three f64 values in metres.
/// ```
pub(crate) mod extrusion_vertex_point_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `zero_word` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO_WORD: usize = 0;
    /// Stated value of `zero_word` (`u32`). Spec §2.
    pub(crate) const ZERO_WORD_VALUE: u32 = 0x0000_0000;
    /// Offset of `version` (`u32`, little-endian). Spec §2.
    pub(crate) const VERSION: usize = 4;
}

/// Byte offsets for the `extrusion_depth_dimension_travel_extra_zero` record.
///
/// Spec §2. Record length 130 B.
///
/// ```text
/// The extrusion_depth_dimension_travel record with seventeen zero bytes before the points. Offsets from the f64 value of an extrusion depth dimension.
/// ```
pub(crate) mod extrusion_depth_dimension_travel_extra_zero {
    /// Offset of `value` (`f64`, little-endian). Spec §2.
    pub(crate) const VALUE: usize = 0;
    /// Offset of `trailer_zero_prefix` (`bytes[3]`). Spec §2.
    pub(crate) const TRAILER_ZERO_PREFIX: usize = 8;
    /// Offset of `object_id` (`u32`, little-endian). Spec §2.
    pub(crate) const OBJECT_ID: usize = 11;
    /// Offset of `zero_before_points` (`bytes[17]`). Spec §2.
    pub(crate) const ZERO_BEFORE_POINTS: usize = 15;
    /// Offset of `start_point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const START_POINT: usize = 32;
    /// Offset of `end_point` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const END_POINT: usize = 56;
    /// Offset of `zero_after_points` (`bytes[24]`). Spec §2.
    pub(crate) const ZERO_AFTER_POINTS: usize = 80;
    /// Offset of `direction_marker` (`u16`, little-endian). Spec §2.
    pub(crate) const DIRECTION_MARKER: usize = 104;
    /// Stated value of `direction_marker` (`u16`). Spec §2.
    pub(crate) const DIRECTION_MARKER_VALUE: u16 = 0x0001;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const DIRECTION: usize = 106;
}

/// Byte offsets for the `pmark_record_head` record.
///
/// Spec §3.4. Record length 12 B.
pub(crate) mod pmark_record_head {
    /// Record length in bytes. Spec §3.4.
    pub(crate) const LEN: usize = 12;
    /// Offset of `mark` (`u32`, little-endian). Spec §3.4.
    pub(crate) const MARK: usize = 0;
    /// Offset of `form` (`u32`, little-endian). Spec §3.4.
    pub(crate) const FORM: usize = 4;
    /// Offset of `form_word` (`u32`, little-endian). Spec §3.4.
    pub(crate) const FORM_WORD: usize = 8;
}

/// Byte offsets for the `wrap_values` record.
///
/// Spec §2.3. Record length 13 B.
pub(crate) mod wrap_values {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 13;
    /// Offset of `marker` (`u32`, little-endian). Spec §2.3.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u32`). Spec §2.3.
    pub(crate) const MARKER_VALUE: u32 = 0x0000_0001;
    /// Offset of `depth` (`f64`, little-endian). Spec §2.3.
    pub(crate) const DEPTH: usize = 4;
    /// Offset of `kind` (`u8`). Spec §2.3.
    pub(crate) const KIND: usize = 12;
}

/// Byte offsets for the `sweep_wire_contact` record.
///
/// Spec §2. Record length 62 B.
pub(crate) mod sweep_wire_contact {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 62;
    /// Offset of `first_vector` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const FIRST_VECTOR: usize = 0;
    /// Offset of `zero` (`u32`, little-endian). Spec §2.
    pub(crate) const ZERO: usize = 24;
    /// Stated value of `zero` (`u32`). Spec §2.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `one` (`u32`, little-endian). Spec §2.
    pub(crate) const ONE: usize = 28;
    /// Stated value of `one` (`u32`). Spec §2.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `sentinel` (`i32`, little-endian). Spec §2.
    pub(crate) const SENTINEL: usize = 32;
    /// Stated value of `sentinel` (`i32`). Spec §2.
    pub(crate) const SENTINEL_VALUE: i32 = -1;
    /// Offset of `dimension` (`u16`, little-endian). Spec §2.
    pub(crate) const DIMENSION: usize = 36;
    /// Stated value of `dimension` (`u16`). Spec §2.
    pub(crate) const DIMENSION_VALUE: u16 = 0x0002;
    /// Offset of `second_vector` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const SECOND_VECTOR: usize = 38;
}

/// Byte offsets for the `sweep_component_tail` record.
///
/// Spec §2. Record length 33 B.
pub(crate) mod sweep_component_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 33;
    /// Offset of `leading_zeros` (`bytes[12]`). Spec §2.
    pub(crate) const LEADING_ZEROS: usize = 0;
    /// Stated value of `leading_zeros` (`bytes[12]`). Spec §2.
    pub(crate) const LEADING_ZEROS_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL: usize = 12;
    /// Stated value of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `second_zeros` (`bytes[8]`). Spec §2.
    pub(crate) const SECOND_ZEROS: usize = 16;
    /// Stated value of `second_zeros` (`bytes[8]`). Spec §2.
    pub(crate) const SECOND_ZEROS_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `unit` (`f64`, little-endian). Spec §2.
    pub(crate) const UNIT: usize = 24;
    /// Stated value of `unit` (`f64`). Spec §2.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
    /// Offset of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG: usize = 32;
}

/// Byte offsets for the `sweep_component_suffix` record.
///
/// Spec §2. Record length 14 B.
pub(crate) mod sweep_component_suffix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 14;
    /// Offset of `sentinel` (`bytes[8]`). Spec §2.
    pub(crate) const SENTINEL: usize = 0;
    /// Stated value of `sentinel` (`bytes[8]`). Spec §2.
    pub(crate) const SENTINEL_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `zeros` (`bytes[6]`). Spec §2.
    pub(crate) const ZEROS: usize = 8;
    /// Stated value of `zeros` (`bytes[6]`). Spec §2.
    pub(crate) const ZEROS_VALUE: [u8; 6] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `loft_section_tail` record.
///
/// Spec §2. Record length 29 B.
pub(crate) mod loft_section_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 29;
    /// Offset of `zeros` (`bytes[20]`). Spec §2.
    pub(crate) const ZEROS: usize = 0;
    /// Stated value of `zeros` (`bytes[20]`). Spec §2.
    pub(crate) const ZEROS_VALUE: [u8; 20] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `unit` (`f64`, little-endian). Spec §2.
    pub(crate) const UNIT: usize = 20;
    /// Stated value of `unit` (`f64`). Spec §2.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
    /// Offset of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG: usize = 28;
    /// Stated value of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG_VALUE: u8 = 0;
}

/// Byte offsets for the `loft_section_short_tail` record.
///
/// Spec §2. Record length 17 B.
pub(crate) mod loft_section_short_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 17;
    /// Offset of `zeros` (`bytes[8]`). Spec §2.
    pub(crate) const ZEROS: usize = 0;
    /// Stated value of `zeros` (`bytes[8]`). Spec §2.
    pub(crate) const ZEROS_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `unit` (`f64`, little-endian). Spec §2.
    pub(crate) const UNIT: usize = 8;
    /// Stated value of `unit` (`f64`). Spec §2.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
    /// Offset of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG: usize = 16;
    /// Stated value of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG_VALUE: u8 = 0;
}

/// Byte offsets for the `loft_section_reference_tail` record.
///
/// Spec §2. Record length 33 B.
pub(crate) mod loft_section_reference_tail {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 33;
    /// Offset of `leading_zeros` (`bytes[12]`). Spec §2.
    pub(crate) const LEADING_ZEROS: usize = 0;
    /// Stated value of `leading_zeros` (`bytes[12]`). Spec §2.
    pub(crate) const LEADING_ZEROS_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    /// Offset of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL: usize = 12;
    /// Stated value of `reference_sentinel` (`bytes[4]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `second_zeros` (`bytes[8]`). Spec §2.
    pub(crate) const SECOND_ZEROS: usize = 16;
    /// Stated value of `second_zeros` (`bytes[8]`). Spec §2.
    pub(crate) const SECOND_ZEROS_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `unit` (`f64`, little-endian). Spec §2.
    pub(crate) const UNIT: usize = 24;
    /// Stated value of `unit` (`f64`). Spec §2.
    pub(crate) const UNIT_VALUE: f64 = 1.0;
    /// Offset of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG: usize = 32;
    /// Stated value of `body_flag` (`u8`). Spec §2.
    pub(crate) const BODY_FLAG_VALUE: u8 = 0;
}

/// Byte offsets for the `component_profile_source_placements` record.
///
/// Spec §2. Record length 85 B.
pub(crate) mod component_profile_source_placements {
    /// Offset of `class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_TOKEN: usize = 0;
    /// Offset of `child_kind` (`bytes[8]`). Spec §2.
    pub(crate) const CHILD_KIND: usize = 2;
    /// Stated value of `child_kind` (`bytes[8]`). Spec §2.
    pub(crate) const CHILD_KIND_VALUE: [u8; 8] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `short_source` (`u32`, little-endian). Spec §2.
    pub(crate) const SHORT_SOURCE: usize = 41;
    /// Offset of `source` (`u32`, little-endian). Spec §2.
    pub(crate) const SOURCE: usize = 45;
    /// Offset of `extended_source` (`u32`, little-endian). Spec §2.
    pub(crate) const EXTENDED_SOURCE: usize = 69;
    /// Offset of `late_extended_source` (`u32`, little-endian). Spec §2.
    pub(crate) const LATE_EXTENDED_SOURCE: usize = 81;
}

/// Byte offsets for the `sweep_reference_blob_prefix` record.
///
/// Spec §2. Record length 10 B.
pub(crate) mod sweep_reference_blob_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 10;
    /// Offset of `first_zero` (`u8`). Spec §2.
    pub(crate) const FIRST_ZERO: usize = 0;
    /// Stated value of `first_zero` (`u8`). Spec §2.
    pub(crate) const FIRST_ZERO_VALUE: u8 = 0;
    /// Offset of `outer_length` (`u32`, little-endian). Spec §2.
    pub(crate) const OUTER_LENGTH: usize = 1;
    /// Offset of `second_zero` (`u8`). Spec §2.
    pub(crate) const SECOND_ZERO: usize = 5;
    /// Stated value of `second_zero` (`u8`). Spec §2.
    pub(crate) const SECOND_ZERO_VALUE: u8 = 0;
    /// Offset of `inner_length` (`u32`, little-endian). Spec §2.
    pub(crate) const INNER_LENGTH: usize = 6;
}

/// Byte offsets for the `sweep_options` record.
///
/// Spec §2. Record length 105 B.
pub(crate) mod sweep_options {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 105;
    /// Offset of `circular_section` (`u16`, little-endian). Spec §2.
    pub(crate) const CIRCULAR_SECTION: usize = 86;
    /// Offset of `section_word` (`u16`, little-endian). Spec §2.
    pub(crate) const SECTION_WORD: usize = 88;
    /// Stated value of `section_word` (`u16`). Spec §2.
    pub(crate) const SECTION_WORD_VALUE: u16 = 0x0000;
    /// Offset of `diameter` (`f64`, little-endian). Spec §2.
    pub(crate) const DIAMETER: usize = 90;
    /// Offset of `scale` (`f64`, little-endian). Spec §2.
    pub(crate) const SCALE: usize = 8;
    /// Stated value of `scale` (`f64`). Spec §2.
    pub(crate) const SCALE_VALUE: f64 = 1.0;
    /// Offset of `thin` (`u8`). Spec §2.
    pub(crate) const THIN: usize = 35;
    /// Offset of `wall_type` (`u32`, little-endian). Spec §2.
    pub(crate) const WALL_TYPE: usize = 52;
}

/// Byte offsets for the `sweep_reference_blob_trailer` record.
///
/// Spec §2. Record length 8 B.
pub(crate) mod sweep_reference_blob_trailer {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `sweep_component_profile_extended_prefix` record.
///
/// Spec §2. Record length 85 B.
pub(crate) mod sweep_component_profile_extended_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 85;
    /// Offset of `reference_sentinel` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL: usize = 45;
    /// Stated value of `reference_sentinel` (`bytes[16]`). Spec §2.
    pub(crate) const REFERENCE_SENTINEL_VALUE: [u8; 16] = [
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff,
    ];
    /// Offset of `header_word` (`u32`, little-endian). Spec §2.
    pub(crate) const HEADER_WORD: usize = 81;
}

/// Byte offsets for the `sweep_section_source_prefix` record.
///
/// Spec §2. Record length 45 B.
pub(crate) mod sweep_section_source_prefix {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 45;
    /// Offset of `class_token` (`u16`, little-endian). Spec §2.
    pub(crate) const CLASS_TOKEN: usize = 0;
    /// Offset of `child_kind` (`bytes[8]`). Spec §2.
    pub(crate) const CHILD_KIND: usize = 2;
    /// Stated value of `child_kind` (`bytes[8]`). Spec §2.
    pub(crate) const CHILD_KIND_VALUE: [u8; 8] = [0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `zero_block` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_BLOCK: usize = 10;
    /// Stated value of `zero_block` (`bytes[7]`). Spec §2.
    pub(crate) const ZERO_BLOCK_VALUE: [u8; 7] = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    /// Offset of `schema_word` (`u32`, little-endian). Spec §2.
    pub(crate) const SCHEMA_WORD: usize = 17;
    /// Offset of `zero_run` (`bytes[24]`). Spec §2.
    pub(crate) const ZERO_RUN: usize = 21;
    /// Stated value of `zero_run` (`bytes[24]`). Spec §2.
    pub(crate) const ZERO_RUN_VALUE: [u8; 24] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
}

/// Byte offsets for the `profile_line_side_words` record.
///
/// Spec §5. Record length 92 B.
///
/// ```text
/// The words of the current-prefix 92-byte profile-locus line record (value 1 or 2, role and state 1, selector 04 00 at marker +37) that join the side faces of an extruded polygon to its lines. Bytes 0..80 are those of the profile curve records of section 2. Bytes 80..92 overlap the zero tail of current_extended_zero_tail_92_profile_curve, which stores zero at +80, +84 and +88 and so names no side face, and the direct profile line of section 2, whose +84 value 1 with a nonzero +88 is a selector and names no side face.
/// ```
pub(crate) mod profile_line_side_words {
    /// Record length in bytes. Spec §5.
    pub(crate) const LEN: usize = 92;
    /// Offset of `line_state` (`u32`, little-endian). Spec §5.
    pub(crate) const LINE_STATE: usize = 80;
    /// Offset of `next_side` (`u32`, little-endian). Spec §5.
    pub(crate) const NEXT_SIDE: usize = 84;
    /// Offset of `identity` (`u32`, little-endian). Spec §5.
    pub(crate) const IDENTITY: usize = 88;
}

/// Byte offsets for the `sketch_dimension_parameter_trailer` record.
///
/// Spec §Sketch objects. Record length 32 B.
///
/// ```text
/// The trailer of a sketch dimension's moLengthParameter_c or moAngleParameter_c after its tolerance pointer.
/// ```
pub(crate) mod sketch_dimension_parameter_trailer {
    /// Offset of `operand_count` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const OPERAND_COUNT: usize = 24;
    /// Offset of `word` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const WORD: usize = 26;
    /// Offset of `placement` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const PLACEMENT: usize = 30;
}

/// Byte offsets for the `sketch_dimension_parameter_trailer_before_10000` record.
///
/// Spec §Sketch objects. Record length 32 B.
///
/// ```text
/// The trailer of a sketch dimension's moLengthParameter_c or moAngleParameter_c after its tolerance pointer in a file whose swVersion is below 10000.
/// ```
pub(crate) mod sketch_dimension_parameter_trailer_before_10000 {
    /// Offset of `operand_count` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const OPERAND_COUNT: usize = 22;
    /// Offset of `word` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const WORD: usize = 24;
    /// Offset of `placement` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const PLACEMENT: usize = 30;
}

/// Byte offsets for the `mate_list_compact_header` record.
///
/// Spec §11.3. Record length 2 B.
pub(crate) mod mate_list_compact_header {
    /// Record length in bytes. Spec §11.3.
    pub(crate) const LEN: usize = 2;
    /// Offset of `mate_count` (`u16`, little-endian). Spec §11.3.
    pub(crate) const MATE_COUNT: usize = 0;
}

/// Byte offsets for the `split_surface_prefix` record.
///
/// Spec §Split surface-reference prefix. Record length 64 B.
///
/// ```text
/// Offsets start at the common tail marker. The wide prefix inserts four zero bytes before the count.
/// ```
pub(crate) mod split_surface_prefix {
    /// Offset of `count` (`u16`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const COUNT: usize = 60;
}

/// Byte offsets for the `split_surface_wide_prefix` record.
///
/// Spec §Split surface-reference prefix. Record length 68 B.
///
/// ```text
/// Offsets start at the common tail marker.
/// ```
pub(crate) mod split_surface_wide_prefix {
    /// Offset of `padding` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const PADDING: usize = 60;
    /// Stated value of `padding` (`u32`). Spec §Split surface-reference prefix.
    pub(crate) const PADDING_VALUE: u32 = 0x0000_0000;
    /// Offset of `count` (`u16`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const COUNT: usize = 64;
}

/// Byte offsets for the `split_first_surface_identity_short` record.
///
/// Spec §Split surface-reference prefix. Record length 26 B.
///
/// ```text
/// The body after the outer surface-identity class tag or declaration. The moFR class tag repeats and the producer pointer is short.
/// ```
pub(crate) mod split_first_surface_identity_short {
    /// Offset of `word` (`u16`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const WORD: usize = 0;
    /// Offset of `fr_class_token` (`u16`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const FR_CLASS_TOKEN: usize = 2;
    /// Offset of `feature_id` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const FEATURE_ID: usize = 6;
    /// Offset of `stamp` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const STAMP: usize = 10;
    /// Offset of `own_word_0` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const OWN_WORD_0: usize = 14;
    /// Offset of `own_word_1` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const OWN_WORD_1: usize = 18;
    /// Offset of `own_word_2` (`u32`, little-endian). Spec §Split surface-reference prefix.
    pub(crate) const OWN_WORD_2: usize = 22;
}

/// Byte offsets for the `net_blend_controls` record.
///
/// Spec §Native net-blend inputs. Record length 20 B.
pub(crate) mod net_blend_controls {
    /// Record length in bytes. Spec §Native net-blend inputs.
    pub(crate) const LEN: usize = 20;
    /// Offset of `first` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const FIRST: usize = 0;
    /// Offset of `second` (`u32`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const SECOND: usize = 2;
    /// Offset of `third` (`u32`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const THIRD: usize = 6;
    /// Offset of `fourth` (`u32`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const FOURTH: usize = 10;
    /// Offset of `fifth` (`u32`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const FIFTH: usize = 14;
    /// Offset of `sixth` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const SIXTH: usize = 18;
}

/// Byte offsets for the `net_blend_reference_prefix` record.
///
/// Spec §Native net-blend inputs. Record length 18 B.
pub(crate) mod net_blend_reference_prefix {
    /// Record length in bytes. Spec §Native net-blend inputs.
    pub(crate) const LEN: usize = 18;
    /// Offset of `zero` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u16`). Spec §Native net-blend inputs.
    pub(crate) const ZERO_VALUE: u16 = 0x0000;
    /// Offset of `first_marker` (`bytes[4]`). Spec §Native net-blend inputs.
    pub(crate) const FIRST_MARKER: usize = 2;
    /// Stated value of `first_marker` (`bytes[4]`). Spec §Native net-blend inputs.
    pub(crate) const FIRST_MARKER_VALUE: [u8; 4] = [0x01, 0x00, 0x00, 0x00];
    /// Offset of `first_tag` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const FIRST_TAG: usize = 6;
    /// Stated value of `first_tag` (`u16`). Spec §Native net-blend inputs.
    pub(crate) const FIRST_TAG_VALUE: u16 = 0x0001;
    /// Offset of `first_reference` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const FIRST_REFERENCE: usize = 8;
    /// Offset of `second_marker` (`bytes[4]`). Spec §Native net-blend inputs.
    pub(crate) const SECOND_MARKER: usize = 10;
    /// Stated value of `second_marker` (`bytes[4]`). Spec §Native net-blend inputs.
    pub(crate) const SECOND_MARKER_VALUE: [u8; 4] = [0x01, 0x00, 0x00, 0x00];
    /// Offset of `second_tag` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const SECOND_TAG: usize = 14;
    /// Stated value of `second_tag` (`u16`). Spec §Native net-blend inputs.
    pub(crate) const SECOND_TAG_VALUE: u16 = 0x0001;
    /// Offset of `second_reference` (`u16`, little-endian). Spec §Native net-blend inputs.
    pub(crate) const SECOND_REFERENCE: usize = 16;
}

/// Byte offsets for the `cam_box_geometry` record.
///
/// Spec §13. Record length 48 B.
pub(crate) mod cam_box_geometry {
    /// Offset of `x_min` (`f64`, little-endian). Spec §13.
    pub(crate) const X_MIN: usize = 0;
    /// Offset of `x_max` (`f64`, little-endian). Spec §13.
    pub(crate) const X_MAX: usize = 8;
    /// Offset of `y_min` (`f64`, little-endian). Spec §13.
    pub(crate) const Y_MIN: usize = 16;
    /// Offset of `y_max` (`f64`, little-endian). Spec §13.
    pub(crate) const Y_MAX: usize = 24;
    /// Offset of `z_min` (`f64`, little-endian). Spec §13.
    pub(crate) const Z_MIN: usize = 32;
    /// Offset of `z_max` (`f64`, little-endian). Spec §13.
    pub(crate) const Z_MAX: usize = 40;
}

/// Byte offsets for the `cam_workpiece_offset` record.
///
/// Spec §13. Record length 50 B.
///
/// ```text
/// The fixed prefix of the offset object.
/// ```
pub(crate) mod cam_workpiece_offset {
    /// Offset of `offsets` (`f64[6]`, little-endian). Spec §13.
    pub(crate) const OFFSETS: usize = 2;
}

/// Byte offsets for the `cam_tool_crib_prefix` record.
///
/// Spec §13. Record length 4 B.
pub(crate) mod cam_tool_crib_prefix {
    /// Record length in bytes. Spec §13.
    pub(crate) const LEN: usize = 4;
    /// Offset of `identity` (`u32`, little-endian). Spec §13.
    pub(crate) const IDENTITY: usize = 0;
}

/// Byte offsets for the `cam_machine_label` record.
///
/// Spec §13. Record length 32 B.
///
/// ```text
/// The window of a machine declaration body that holds its label.
/// ```
pub(crate) mod cam_machine_label {
    /// Record length in bytes. Spec §13.
    pub(crate) const LEN: usize = 32;
}

/// Byte offsets for the `wrap_scalar_compact` record.
///
/// Spec §Wrap scalar records. Record length 73 B.
pub(crate) mod wrap_scalar_compact {
    /// Record length in bytes. Spec §Wrap scalar records.
    #[cfg(test)]
    pub(crate) const LEN: usize = 73;
    /// Offset of `header_value` (`f64`, little-endian). Spec §Wrap scalar records.
    pub(crate) const HEADER_VALUE: usize = 0;
    /// Offset of `scalar` (`f64`, little-endian). Spec §Wrap scalar records.
    pub(crate) const SCALAR: usize = 55;
    /// Offset of `reference` (`u16`, little-endian). Spec §Wrap scalar records.
    pub(crate) const REFERENCE: usize = 63;
    /// Offset of `marker` (`u32`, little-endian). Spec §Wrap scalar records.
    pub(crate) const MARKER: usize = 65;
    /// Offset of `empty_text` (`bytes[4]`). Spec §Wrap scalar records.
    pub(crate) const EMPTY_TEXT: usize = 69;
}

/// Byte offsets for the `wrap_scalar_expanded` record.
///
/// Spec §Wrap scalar records. Record length 81 B.
pub(crate) mod wrap_scalar_expanded {
    /// Record length in bytes. Spec §Wrap scalar records.
    #[cfg(test)]
    pub(crate) const LEN: usize = 81;
    /// Offset of `scalar` (`f64`, little-endian). Spec §Wrap scalar records.
    pub(crate) const SCALAR: usize = 63;
    /// Offset of `reference` (`u16`, little-endian). Spec §Wrap scalar records.
    pub(crate) const REFERENCE: usize = 71;
    /// Offset of `marker` (`u32`, little-endian). Spec §Wrap scalar records.
    pub(crate) const MARKER: usize = 73;
    /// Offset of `empty_text` (`bytes[4]`). Spec §Wrap scalar records.
    pub(crate) const EMPTY_TEXT: usize = 77;
}

/// Byte offsets for the `draft_addressed_face_reference` record.
///
/// Spec §2. Record length 128 B.
pub(crate) mod draft_addressed_face_reference {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 128;
    /// Offset of `zero` (`bytes[20]`). Spec §2.
    pub(crate) const ZERO: usize = 63;
    /// Offset of `address` (`u32`, little-endian). Spec §2.
    pub(crate) const ADDRESS: usize = 83;
    /// Offset of `zero_tail` (`u8`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 87;
    /// Offset of `instance_token` (`u16`, little-endian). Spec §2.
    pub(crate) const INSTANCE_TOKEN: usize = 88;
    /// Offset of `component_marker` (`bytes[16]`). Spec §2.
    pub(crate) const COMPONENT_MARKER: usize = 110;
}

/// Byte offsets for the `draft_addressed_normal_frame` record.
///
/// Spec §2. Record length 128 B.
pub(crate) mod draft_addressed_normal_frame {
    /// Record length in bytes. Spec §2.
    pub(crate) const LEN: usize = 128;
    /// Offset of `sentinel` (`u32`, little-endian). Spec §2.
    pub(crate) const SENTINEL: usize = 28;
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §2.
    pub(crate) const BOUNDS: usize = 32;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const ORIGIN: usize = 64;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §2.
    pub(crate) const NORMAL: usize = 88;
    /// Offset of `zero_tail` (`bytes[16]`). Spec §2.
    pub(crate) const ZERO_TAIL: usize = 112;
}

/// Byte offsets for the `from_end_spec_stamped_start` record.
///
/// Spec §Extrusion feature objects. Record length 20 B.
pub(crate) mod from_end_spec_stamped_start {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 20;
    /// Offset of `start_type` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const START_TYPE: usize = 0;
    /// Stated value of `start_type` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const START_TYPE_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `sheet_metal_flag_words` record.
///
/// Spec §Extrusion feature objects. Record length 8 B.
pub(crate) mod sheet_metal_flag_words {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 8;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 0;
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 4;
    /// Stated value of `zero` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `bend_block_trailer` record.
///
/// Spec §Extrusion feature objects. Record length 67 B.
pub(crate) mod bend_block_trailer {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 67;
    /// Offset of `scale` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SCALE: usize = 0;
    /// Stated value of `scale` (`f64`). Spec §Extrusion feature objects.
    pub(crate) const SCALE_VALUE: f64 = 1.0;
    /// Offset of `flag` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 8;
    /// Stated value of `flag` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const FLAG_VALUE: u8 = 0;
    /// Offset of `minus_ones` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONES: usize = 9;
    /// Offset of `one_first` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST: usize = 17;
    /// Stated value of `one_first` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u32 = 0x0000_0001;
    /// Offset of `one_second` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND: usize = 21;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
    /// Offset of `zeros` (`bytes[26]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 25;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 51;
    /// Offset of `end_marks` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const END_MARKS: usize = 55;
}

/// Byte offsets for the `bend_line_reference_tail` record.
///
/// Spec §Extrusion feature objects. Record length 93 B.
pub(crate) mod bend_line_reference_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 93;
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 0;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 4;
    /// Offset of `version_gap` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const VERSION_GAP: usize = 8;
    /// Offset of `minus_one` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE: usize = 20;
    /// Offset of `values_lead` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const VALUES_LEAD: usize = 24;
    /// Offset of `values` (`bytes[56]`). Spec §Extrusion feature objects.
    pub(crate) const VALUES: usize = 32;
    /// Offset of `trailer` (`bytes[5]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILER: usize = 88;
}

/// Byte offsets for the `bend_flange_block_lead` record.
///
/// Spec §Extrusion feature objects. Record length 47 B.
pub(crate) mod bend_flange_block_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 47;
    /// Offset of `zeros` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 0;
    /// Offset of `body` (`bytes[35]`). Spec §Extrusion feature objects.
    pub(crate) const BODY: usize = 12;
}

/// Byte offsets for the `bend_table_axes_lead` record.
///
/// Spec §Extrusion feature objects. Record length 3 B.
pub(crate) mod bend_table_axes_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 3;
    /// Offset of `zero` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u16`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u16 = 0x0000;
    /// Offset of `one` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 2;
    /// Stated value of `one` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u8 = 1;
}

/// Byte offsets for the `bend_table_axis` record.
///
/// Spec §Extrusion feature objects. Record length 16 B.
pub(crate) mod bend_table_axis {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 16;
    /// Offset of `element_size` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ELEMENT_SIZE: usize = 0;
    /// Stated value of `element_size` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ELEMENT_SIZE_VALUE: u32 = 0x0000_0008;
    /// Offset of `kind` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const KIND: usize = 4;
    /// Stated value of `kind` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const KIND_VALUE: u32 = 0x0000_0010;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 8;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `count` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const COUNT: usize = 12;
}

/// Byte offsets for the `bend_table_axes_end` record.
///
/// Spec §Extrusion feature objects. Record length 5 B.
pub(crate) mod bend_table_axes_end {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 5;
    /// Offset of `axis_count` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const AXIS_COUNT: usize = 0;
    /// Stated value of `axis_count` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const AXIS_COUNT_VALUE: u32 = 0x0000_0003;
    /// Offset of `one` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 4;
    /// Stated value of `one` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u8 = 1;
}

/// Byte offsets for the `bend_table_values_lead` record.
///
/// Spec §Extrusion feature objects. Record length 8 B.
pub(crate) mod bend_table_values_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 8;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 0;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 4;
    /// Stated value of `zero` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `bend_table_values_tail` record.
///
/// Spec §Extrusion feature objects. Record length 18 B.
pub(crate) mod bend_table_values_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 18;
    /// Offset of `one_first` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST: usize = 8;
    /// Stated value of `one_first` (`u16`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u16 = 0x0001;
    /// Offset of `one_second` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND: usize = 12;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `flange_edge_data_lead` record.
///
/// Spec §Extrusion feature objects. Record length 20 B.
pub(crate) mod flange_edge_data_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 20;
    /// Offset of `count` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const COUNT: usize = 18;
}

/// Byte offsets for the `flange_edge_zeros` record.
///
/// Spec §Extrusion feature objects. Record length 66 B.
pub(crate) mod flange_edge_zeros {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 66;
}

/// Byte offsets for the `linear_edge_geometry` record.
///
/// Spec §Extrusion feature objects. Record length 124 B.
pub(crate) mod linear_edge_geometry {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 124;
    /// Stated value of `zero` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `corner_relief_tail` record.
///
/// Spec §Extrusion feature objects. Record length 126 B.
pub(crate) mod corner_relief_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 126;
    /// Offset of `zeros_lead` (`bytes[14]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_LEAD: usize = 0;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 14;
    /// Offset of `zeros_first` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_FIRST: usize = 18;
    /// Offset of `one_first` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST: usize = 34;
    /// Stated value of `one_first` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u32 = 0x0000_0001;
    /// Offset of `zeros_second` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_SECOND: usize = 38;
    /// Offset of `one_second` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND: usize = 54;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
    /// Offset of `class_tag` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const CLASS_TAG: usize = 58;
    /// Offset of `object_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const OBJECT_ONE: usize = 68;
    /// Stated value of `object_one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const OBJECT_ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zeros_end` (`bytes[50]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_END: usize = 76;
}

/// Byte offsets for the `corner_relief_round_parameters` record.
///
/// Spec §Extrusion feature objects. Record length 62 B.
pub(crate) mod corner_relief_round_parameters {
    /// Offset of `shape_code` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE: usize = 0;
    /// Stated value of `shape_code` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE_VALUE: u32 = 0x0000_0000;
    /// Offset of `words` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORDS: usize = 30;
    /// Stated value of `words` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const WORDS_VALUE: u32 = 0x0000_0008;
    /// Stated value of `one_first` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u32 = 0x0000_0001;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
    /// Stated value of `count` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const COUNT_VALUE: u32 = 0x0000_0002;
    /// Offset of `radius` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const RADIUS: usize = 54;
}

/// Byte offsets for the `corner_relief_round_parameters_long` record.
///
/// Spec §Extrusion feature objects. Record length 64 B.
pub(crate) mod corner_relief_round_parameters_long {
    /// Offset of `words` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORDS: usize = 32;
    /// Offset of `radius` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const RADIUS: usize = 56;
}

/// Byte offsets for the `corner_relief_square_parameters` record.
///
/// Spec §Extrusion feature objects. Record length 78 B.
pub(crate) mod corner_relief_square_parameters {
    /// Offset of `shape_code` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE: usize = 0;
    /// Stated value of `shape_code` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE_VALUE: u32 = 0x0000_0001;
    /// Offset of `words` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORDS: usize = 38;
    /// Stated value of `words` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const WORDS_VALUE: u32 = 0x0000_0008;
    /// Stated value of `one_first` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u32 = 0x0000_0001;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
    /// Stated value of `count` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const COUNT_VALUE: u32 = 0x0000_0003;
    /// Offset of `width` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WIDTH: usize = 62;
}

/// Byte offsets for the `corner_relief_tear_parameters` record.
///
/// Spec §Extrusion feature objects. Record length 46 B.
pub(crate) mod corner_relief_tear_parameters {
    /// Offset of `shape_code` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE: usize = 0;
    /// Stated value of `shape_code` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const SHAPE_CODE_VALUE: u32 = 0x0000_0003;
    /// Offset of `words` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORDS: usize = 22;
    /// Stated value of `words` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const WORDS_VALUE: u32 = 0x0000_0008;
    /// Stated value of `one_first` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_FIRST_VALUE: u32 = 0x0000_0001;
    /// Stated value of `one_second` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_SECOND_VALUE: u32 = 0x0000_0001;
    /// Stated value of `count` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const COUNT_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `corner_relief_bend_component` record.
///
/// Spec §Extrusion feature objects. Record length 93 B.
pub(crate) mod corner_relief_bend_component {
    /// Offset of `component_tag` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const COMPONENT_TAG: usize = 0;
    /// Offset of `form` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FORM: usize = 2;
    /// Stated value of `form` (`u16`). Spec §Extrusion feature objects.
    pub(crate) const FORM_VALUE: u16 = 0x0002;
    /// Offset of `zeros_first` (`bytes[39]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_FIRST: usize = 6;
    /// Offset of `ff_run` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const FF_RUN: usize = 45;
    /// Offset of `zeros_second` (`bytes[20]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS_SECOND: usize = 61;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 81;
    /// Offset of `feature` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FEATURE: usize = 85;
}

/// Byte offsets for the `block_definition_identity` record.
///
/// Spec §Extrusion feature objects. Record length 20 B.
///
/// ```text
/// The identity a sketch block definition writes after the two zero counts of its plane trailer.
/// ```
pub(crate) mod block_definition_identity {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 20;
}

/// Byte offsets for the `display_object_lead` record.
///
/// Spec §Extrusion feature objects. Record length 25 B.
pub(crate) mod display_object_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zeros` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 0;
    /// Offset of `marks` (`bytes[9]`). Spec §Extrusion feature objects.
    pub(crate) const MARKS: usize = 16;
}

/// Byte offsets for the `flat_pattern_tail_block` record.
///
/// Spec §Extrusion feature objects. Record length 168 B.
pub(crate) mod flat_pattern_tail_block {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 168;
    /// Offset of `run` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const RUN: usize = 128;
    /// Offset of `id` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ID: usize = 144;
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 148;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 152;
    /// Offset of `previous` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const PREVIOUS: usize = 156;
    /// Offset of `minus_one` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE: usize = 160;
    /// Offset of `end_zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const END_ZERO: usize = 164;
}

/// Byte offsets for the `fold_head` record.
///
/// Spec §Extrusion feature objects. Record length 58 B.
///
/// ```text
/// The bytes a sheet-metal fold (`moFold_c`) or unfold (`moUnFold_c`) writes after its feature-object block, before its mark record.
/// ```
pub(crate) mod fold_head {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 58;
}

/// Byte offsets for the `ui_bend_trailer` record.
///
/// Spec §Extrusion feature objects. Record length 130 B.
pub(crate) mod ui_bend_trailer {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 130;
    /// Offset of `first_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE: usize = 34;
    /// Offset of `second_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ONE: usize = 54;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 64;
    /// Offset of `reference` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const REFERENCE: usize = 122;
    /// Offset of `end_zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const END_ZERO: usize = 126;
}

/// Byte offsets for the `byref_end_point_handle` record.
///
/// Spec §Extrusion feature objects. Record length 58 B.
pub(crate) mod byref_end_point_handle {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 58;
    /// Offset of `first_one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_ONE: usize = 2;
    /// Offset of `second_zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_ZERO: usize = 6;
    /// Offset of `identifier` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const IDENTIFIER: usize = 10;
    /// Offset of `first_sentinel` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_SENTINEL: usize = 26;
    /// Offset of `third_zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const THIRD_ZERO: usize = 38;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 42;
}

/// Byte offsets for the `byref_end_point_handle_tail` record.
///
/// Spec §Extrusion feature objects. Record length 24 B.
pub(crate) mod byref_end_point_handle_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 24;
    /// Offset of `value` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VALUE: usize = 16;
}

/// Byte offsets for the `plane_geometry_handle_short` record.
///
/// Spec §In-context references. Record length 24 B.
pub(crate) mod plane_geometry_handle_short {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 24;
    /// Offset of `zero` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const ZERO: usize = 8;
    /// Offset of `version` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const VERSION: usize = 12;
}

/// Byte offsets for the `reference_dimension_prefix` record.
///
/// Spec §Dimension display objects. Record length 29 B.
pub(crate) mod reference_dimension_prefix {
    /// Offset of `zeros` (`bytes[16]`). Spec §Dimension display objects.
    pub(crate) const ZEROS: usize = 12;
    /// Offset of `frame_flag` (`u8`). Spec §Dimension display objects.
    pub(crate) const FRAME_FLAG: usize = 28;
}

/// Byte offsets for the `spatial_dim_handle_head` record.
///
/// Spec §Dimension display objects. Record length 18 B.
pub(crate) mod spatial_dim_handle_head {
    /// Record length in bytes. Spec §Dimension display objects.
    pub(crate) const LEN: usize = 18;
    /// Offset of `flag` (`u32`, little-endian). Spec §Dimension display objects.
    pub(crate) const FLAG: usize = 2;
    /// Offset of `zeros` (`bytes[12]`). Spec §Dimension display objects.
    pub(crate) const ZEROS: usize = 6;
}

/// Byte offsets for the `sketch_block_map_entry` record.
///
/// Spec §2.3. Record length 8 B.
pub(crate) mod sketch_block_map_entry {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 8;
    /// Stated value of `count` (`u32`). Spec §2.3.
    pub(crate) const COUNT_VALUE: u32 = 0x0000_0001;
    /// Offset of `identifier` (`u32`, little-endian). Spec §2.3.
    pub(crate) const IDENTIFIER: usize = 4;
}

/// Byte offsets for the `sketch_block_object_head` record.
///
/// Spec §2.3. Record length 8 B.
pub(crate) mod sketch_block_object_head {
    /// Offset of `zero` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ZERO: usize = 0;
    /// Stated value of `zero` (`u32`). Spec §2.3.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `identifier` (`u32`, little-endian). Spec §2.3.
    pub(crate) const IDENTIFIER: usize = 4;
}

/// Byte offsets for the `extrusion_drafted_short_tail` record.
///
/// Spec §Extrusion feature objects. Record length 30 B.
pub(crate) mod extrusion_drafted_short_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 30;
    /// Offset of `leading_zeros` (`bytes[22]`). Spec §Extrusion feature objects.
    pub(crate) const LEADING_ZEROS: usize = 0;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 22;
    /// Stated value of `flag` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FLAG_VALUE: u32 = 0x0000_0001;
    /// Offset of `trailing_zeros` (`bytes[4]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILING_ZEROS: usize = 26;
}

/// Byte offsets for the `extrusion_start_block` record.
///
/// Spec §Extrusion feature objects. Record length 76 B.
///
/// ```text
/// The 72-byte block ends after four of the trailing zero bytes; the 74-byte block lacks the first two bytes.
/// ```
pub(crate) mod extrusion_start_block {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 76;
    /// Offset of `anchor` (`bytes[6]`). Spec §Extrusion feature objects.
    pub(crate) const ANCHOR: usize = 2;
    /// Offset of `head_zeros` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const HEAD_ZEROS: usize = 16;
    /// Offset of `first_flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_FLAG: usize = 24;
    /// Offset of `second_flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_FLAG: usize = 28;
    /// Offset of `middle_zeros` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const MIDDLE_ZEROS: usize = 32;
    /// Offset of `pointer_slot` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const POINTER_SLOT: usize = 40;
    /// Offset of `slot_zeros` (`bytes[22]`). Spec §Extrusion feature objects.
    pub(crate) const SLOT_ZEROS: usize = 42;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 64;
    /// Offset of `trailing_zeros` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILING_ZEROS: usize = 68;
}

/// Byte offsets for the `extrusion_vertex_block_head` record.
///
/// Spec §Extrusion feature objects. Record length 26 B.
///
/// ```text
/// The run of i32 -12345 words follows at +26.
/// ```
pub(crate) mod extrusion_vertex_block_head {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 26;
    /// Offset of `lead` (`bytes[5]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `lead_zeros` (`bytes[5]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD_ZEROS: usize = 5;
    /// Offset of `token` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const TOKEN: usize = 10;
    /// Offset of `zeros` (`bytes[14]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 12;
}

/// Byte offsets for the `named_two_sentinel_sketch_handle_before_9000` record.
///
/// Spec §Sketch objects. Record length 42 B.
///
/// ```text
/// The handle block of a vertex with a name after its six zero bytes, in a file whose `swVersion` is below 9000; the name's string marker follows the block.
/// ```
pub(crate) mod named_two_sentinel_sketch_handle_before_9000 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 42;
    /// Offset of `sentinels` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const SENTINELS: usize = 16;
    /// Stated value of `sentinels` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const SENTINELS_VALUE: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    /// Offset of `reserved` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RESERVED: usize = 24;
    /// Stated value of `reserved` (`u32`). Spec §Sketch objects.
    pub(crate) const RESERVED_VALUE: u32 = 0x0000_0000;
    /// Offset of `version` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const VERSION: usize = 28;
    /// Offset of `tail` (`bytes[10]`). Spec §Sketch objects.
    pub(crate) const TAIL: usize = 32;
}

/// Byte offsets for the `named_two_sentinel_sketch_handle` record.
///
/// Spec §Sketch objects. Record length 54 B.
pub(crate) mod named_two_sentinel_sketch_handle {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 54;
    /// Offset of `first_sentinel` (`i32`, little-endian). Spec §Sketch objects.
    pub(crate) const FIRST_SENTINEL: usize = 20;
    /// Offset of `reserved` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RESERVED: usize = 28;
    /// Stated value of `reserved` (`u32`). Spec §Sketch objects.
    pub(crate) const RESERVED_VALUE: u32 = 0x0000_0000;
    /// Offset of `version` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const VERSION: usize = 32;
    /// Offset of `tail` (`bytes[18]`). Spec §Sketch objects.
    pub(crate) const TAIL: usize = 36;
}

/// Byte offsets for the `sketch_relation_head_10000` record.
///
/// Spec §Sketch objects. Record length 30 B.
pub(crate) mod sketch_relation_head_10000 {
    /// Offset of `flag` (`u16`, little-endian). Spec §Sketch objects.
    pub(crate) const FLAG: usize = 14;
    /// Offset of `relation_type` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RELATION_TYPE: usize = 16;
}

/// Byte offsets for the `sketch_pattern_member_relation` record.
///
/// Spec §Sketch objects. Record length 126 B.
pub(crate) mod sketch_pattern_member_relation {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 126;
    /// Offset of `minus_one` (`i32`, little-endian). Spec §Sketch objects.
    pub(crate) const MINUS_ONE: usize = 8;
    /// Offset of `head` (`bytes[30]`). Spec §Sketch objects.
    pub(crate) const HEAD: usize = 12;
    /// Offset of `first_handle` (`bytes[12]`). Spec §Sketch objects.
    pub(crate) const FIRST_HANDLE: usize = 42;
    /// Offset of `second_handle` (`bytes[12]`). Spec §Sketch objects.
    pub(crate) const SECOND_HANDLE: usize = 54;
    /// Offset of `operand_zeros` (`bytes[6]`). Spec §Sketch objects.
    pub(crate) const OPERAND_ZEROS: usize = 66;
    /// Offset of `operand_ff` (`bytes[8]`). Spec §Sketch objects.
    pub(crate) const OPERAND_FF: usize = 74;
    /// Offset of `tail_zeros` (`bytes[24]`). Spec §Sketch objects.
    pub(crate) const TAIL_ZEROS: usize = 82;
}

/// Byte offsets for the `compact_mirror_plane_tail` record.
///
/// Spec §Extrusion feature objects. Record length 260 B.
pub(crate) mod compact_mirror_plane_tail {
    /// Offset of `sentinels` (`i32[2]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SENTINELS: usize = 30;
    /// Offset of `reserved` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const RESERVED: usize = 38;
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const BOUNDS: usize = 54;
    /// Offset of `frame_flag` (`u8`). Spec §Extrusion feature objects.
    pub(crate) const FRAME_FLAG: usize = 134;
    /// Offset of `scale` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SCALE: usize = 231;
    /// Offset of `trailer` (`bytes[21]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILER: usize = 239;
}

/// Byte offsets for the `favourite_view_string_tail` record.
///
/// Spec §Dimension display objects. Record length 12 B.
pub(crate) mod favourite_view_string_tail {
    /// Record length in bytes. Spec §Dimension display objects.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `favourite_flag_lead_before_5000` record.
///
/// Spec §Dimension display objects. Record length 42 B.
///
/// ```text
/// Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is below 5000.
/// ```
pub(crate) mod favourite_flag_lead_before_5000 {
    /// Stated value of `head` (`bytes[8]`). Spec §Dimension display objects.
    pub(crate) const HEAD_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `flag` (`u32`, little-endian). Spec §Dimension display objects.
    pub(crate) const FLAG: usize = 38;
}

/// Byte offsets for the `favourite_flag_lead_before_6000` record.
///
/// Spec §Dimension display objects. Record length 44 B.
///
/// ```text
/// Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is 5000 or above and below 6000.
/// ```
pub(crate) mod favourite_flag_lead_before_6000 {
    /// Stated value of `head` (`bytes[8]`). Spec §Dimension display objects.
    pub(crate) const HEAD_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `flag` (`u32`, little-endian). Spec §Dimension display objects.
    pub(crate) const FLAG: usize = 40;
}

/// Byte offsets for the `favourite_flag_lead_before_7000` record.
///
/// Spec §Dimension display objects. Record length 72 B.
///
/// ```text
/// Offsets from the end of a favourite handle's four `CString` values in a file whose `swVersion` is 6000 or above and below 7000.
/// ```
pub(crate) mod favourite_flag_lead_before_7000 {
    /// Stated value of `head` (`bytes[8]`). Spec §Dimension display objects.
    pub(crate) const HEAD_VALUE: [u8; 8] = [0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `flag` (`u32`, little-endian). Spec §Dimension display objects.
    pub(crate) const FLAG: usize = 68;
}

/// Byte offsets for the `display_object_string_before_7000` record.
///
/// Spec §Dimension display objects. Record length 82 B.
///
/// ```text
/// Offsets from the end of a display-dimension object's identifiers in a file whose `swVersion` is below 7000, up to the marker of its `CString`.
/// ```
pub(crate) mod display_object_string_before_7000 {
    /// Offset of `string_mark` (`bytes[3]`). Spec §Dimension display objects.
    pub(crate) const STRING_MARK: usize = 79;
}

/// Byte offsets for the `dimension_handle_end_before_5000` record.
///
/// Spec §Dimension display objects. Record length 7 B.
///
/// ```text
/// The zero byte, i32 `-1` and zero bytes that end a dimension handle in a file whose `swVersion` is below 5000.
/// ```
pub(crate) mod dimension_handle_end_before_5000 {
    /// Stated value of `zeros` (`bytes[2]`). Spec §Dimension display objects.
    pub(crate) const ZEROS_VALUE: [u8; 2] = [0x00, 0x00];
}

/// Byte offsets for the `ent_handle_body_before_7000` record.
///
/// Spec §Sketch objects. Record length 10 B.
///
/// ```text
/// The body of an `sgEntHandle` after its class in a file whose `swVersion` is below 7000.
/// ```
pub(crate) mod ent_handle_body_before_7000 {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 10;
}

/// Byte offsets for the `split_body_single_input_head` record.
///
/// Spec §2.3. Record length 66 B.
pub(crate) mod split_body_single_input_head {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 66;
    /// Offset of `prefix` (`bytes[12]`). Spec §2.3.
    pub(crate) const PREFIX: usize = 0;
    /// Stated value of `prefix` (`bytes[12]`). Spec §2.3.
    pub(crate) const PREFIX_VALUE: [u8; 12] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00,
    ];
    /// Offset of `input_object` (`u16`, little-endian). Spec §2.3.
    pub(crate) const INPUT_OBJECT: usize = 12;
    /// Offset of `middle` (`bytes[10]`). Spec §2.3.
    pub(crate) const MIDDLE: usize = 14;
    /// Stated value of `middle` (`bytes[10]`). Spec §2.3.
    pub(crate) const MIDDLE_VALUE: [u8; 10] =
        [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    /// Offset of `m_value` (`u32`, little-endian). Spec §2.3.
    pub(crate) const M_VALUE: usize = 24;
    /// Offset of `suffix` (`bytes[16]`). Spec §2.3.
    pub(crate) const SUFFIX: usize = 28;
    /// Stated value of `suffix` (`bytes[16]`). Spec §2.3.
    pub(crate) const SUFFIX_VALUE: [u8; 16] = [
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01,
        0x00,
    ];
    /// Offset of `state` (`bytes[18]`). Spec §2.3.
    pub(crate) const STATE: usize = 44;
    /// Offset of `end_word` (`u32`, little-endian). Spec §2.3.
    pub(crate) const END_WORD: usize = 62;
    /// Stated value of `end_word` (`u32`). Spec §2.3.
    pub(crate) const END_WORD_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `component_mirror_plane` record.
///
/// Spec §11.7. Record length 153 B.
///
/// ```text
/// The form with the flag 1.
/// ```
pub(crate) mod component_mirror_plane {
    /// Offset of `point` (`f64[3]`, little-endian). Spec §11.7.
    pub(crate) const POINT: usize = 0;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §11.7.
    pub(crate) const NORMAL: usize = 24;
    /// Offset of `flag` (`u8`). Spec §11.7.
    pub(crate) const FLAG: usize = 48;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §11.7.
    pub(crate) const ROTATION: usize = 49;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §11.7.
    pub(crate) const TRANSLATION: usize = 121;
    /// Offset of `scale` (`f64`, little-endian). Spec §11.7.
    pub(crate) const SCALE: usize = 145;
}

/// Byte offsets for the `extrusion_drafted_compact_tail` record.
///
/// Spec §Extrusion feature objects. Record length 32 B.
pub(crate) mod extrusion_drafted_compact_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 32;
    /// Offset of `leading_zeros` (`bytes[20]`). Spec §Extrusion feature objects.
    pub(crate) const LEADING_ZEROS: usize = 0;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FLAG_VALUE: u32 = 0x0000_0001;
    /// Offset of `trailing_zeros` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILING_ZEROS: usize = 24;
}

/// Byte offsets for the `sheet_metal_convert_parameters_head` record.
///
/// Spec §Extrusion feature objects. Record length 121 B.
///
/// ```text
/// The head of the parameters of a Convert to Sheet Metal, from the end of the `moCompSheetmetalFeat_c` declaration to the class of its fixed face.
/// ```
pub(crate) mod sheet_metal_convert_parameters_head {
    /// Offset of `thickness` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const THICKNESS: usize = 111;
    /// Offset of `fixed_face_class` (`bytes[2]`). Spec §Extrusion feature objects.
    pub(crate) const FIXED_FACE_CLASS: usize = 119;
}

/// Byte offsets for the `context_form_a_tail` record.
///
/// Spec §In-context references. Record length 20 B.
///
/// ```text
/// The tail after the sixteen `ff` bytes of a form A context component, in a file of `swVersion` other than 11000 and 12000.
/// ```
pub(crate) mod context_form_a_tail {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 20;
}

/// Byte offsets for the `context_form_a_tail_short` record.
///
/// Spec §In-context references. Record length 8 B.
pub(crate) mod context_form_a_tail_short {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 8;
}

/// Byte offsets for the `context_form_a_tail_middle` record.
///
/// Spec §In-context references. Record length 16 B.
pub(crate) mod context_form_a_tail_middle {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 16;
}

/// Byte offsets for the `context_old_lead` record.
///
/// Spec §In-context references. Record length 25 B.
///
/// ```text
/// The lead of a form A context component that holds its referenced entity in place, in a file of `swVersion` below 11000; the entity's object follows it.
/// ```
pub(crate) mod context_old_lead {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 25;
    /// Offset of `one` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const ONE: usize = 4;
    /// Stated value of `one` (`u32`). Spec §In-context references.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `zeros_after_one` (`bytes[4]`). Spec §In-context references.
    pub(crate) const ZEROS_AFTER_ONE: usize = 8;
    /// Offset of `flag` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const FLAG: usize = 12;
    /// Offset of `tail` (`bytes[9]`). Spec §In-context references.
    pub(crate) const TAIL: usize = 16;
}

/// Byte offsets for the `edge_context_lead` record.
///
/// Spec §In-context references. Record length 64 B.
///
/// ```text
/// The zero bytes between an edge component whose context component holds the edge in place and its owner's next context component, in a file of `swVersion` 10000 or later.
/// ```
pub(crate) mod edge_context_lead {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 64;
}

/// Byte offsets for the `edge_context_lead_narrow` record.
///
/// Spec §In-context references. Record length 60 B.
///
/// ```text
/// The edge context lead in a file of `swVersion` below 10000.
/// ```
pub(crate) mod edge_context_lead_narrow {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 60;
}

/// Byte offsets for the `context_vertex_name_tail` record.
///
/// Spec §In-context references. Record length 22 B.
///
/// ```text
/// From the last of a form B context component's six u32 to the name of the in-context vertex that holds it.
/// ```
pub(crate) mod context_vertex_name_tail {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 22;
    /// Offset of `zeros` (`bytes[18]`). Spec §In-context references.
    pub(crate) const ZEROS: usize = 4;
}

/// Byte offsets for the `named_two_word_sketch_handle` record.
///
/// Spec §Sketch objects. Record length 54 B.
///
/// ```text
/// The named handle block with two words in place of its sentinels; the name follows it. Below `swVersion` 10000 the block lacks its first four bytes.
/// ```
pub(crate) mod named_two_word_sketch_handle {
    /// Record length in bytes. Spec §Sketch objects.
    pub(crate) const LEN: usize = 54;
    /// Offset of `first_word` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const FIRST_WORD: usize = 20;
    /// Offset of `reserved` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const RESERVED: usize = 28;
    /// Offset of `version` (`u32`, little-endian). Spec §Sketch objects.
    pub(crate) const VERSION: usize = 32;
    /// Offset of `tail` (`bytes[18]`). Spec §Sketch objects.
    pub(crate) const TAIL: usize = 36;
}

/// Byte offsets for the `face_support_two_sentinel` record.
///
/// Spec §Extrusion feature objects. Record length 40 B.
///
/// ```text
/// The face form of the in-context support sequence with two i32 `-12345`, from the end of its gap to its tail zero bytes.
/// ```
pub(crate) mod face_support_two_sentinel {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 40;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 8;
    /// Offset of `frame` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const FRAME: usize = 12;
    /// Offset of `first_sentinel` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_SENTINEL: usize = 24;
    /// Offset of `reserved` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const RESERVED: usize = 32;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 36;
}

/// Byte offsets for the `face_support_two_sentinel_narrow` record.
///
/// Spec §Extrusion feature objects. Record length 36 B.
///
/// ```text
/// The two-sentinel face form in a file of `swVersion` below 10000.
/// ```
pub(crate) mod face_support_two_sentinel_narrow {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 36;
    /// Offset of `word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const WORD: usize = 4;
    /// Offset of `frame` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const FRAME: usize = 8;
    /// Offset of `first_sentinel` (`i32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_SENTINEL: usize = 20;
    /// Offset of `reserved` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const RESERVED: usize = 28;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 32;
}

/// Byte offsets for the `up_to_surface_short_tail` record.
///
/// Spec §Extrusion feature objects. Record length 75 B.
///
/// ```text
/// The bytes a swVersion 9000 up-to-surface end writes after its face references, before its moFromEndSpec_c object.
/// ```
pub(crate) mod up_to_surface_short_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 75;
    /// Offset of `lead` (`bytes[3]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD: usize = 8;
    /// Stated value of `lead` (`bytes[3]`). Spec §Extrusion feature objects.
    pub(crate) const LEAD_VALUE: [u8; 3] = [0x01, 0x00, 0x00];
    /// Offset of `surface_offset` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SURFACE_OFFSET: usize = 11;
    /// Offset of `zeros` (`bytes[48]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 19;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 67;
    /// Offset of `trailing_zeros` (`bytes[4]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILING_ZEROS: usize = 71;
}

/// Byte offsets for the `favourite_drafted_block_lead` record.
///
/// Spec §Dimension display objects. Record length 52 B.
///
/// ```text
/// The tail of a swVersion 9000 favourite handle before a drafted extrusion block, with the block's first eight bytes.
/// ```
pub(crate) mod favourite_drafted_block_lead {
    /// Offset of `word` (`u32`, little-endian). Spec §Dimension display objects.
    pub(crate) const WORD: usize = 40;
    /// Offset of `block_lead` (`bytes[8]`). Spec §Dimension display objects.
    pub(crate) const BLOCK_LEAD: usize = 44;
    /// Stated value of `block_lead` (`bytes[8]`). Spec §Dimension display objects.
    pub(crate) const BLOCK_LEAD_VALUE: [u8; 8] = [0x00, 0x00, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00];
}

/// Byte offsets for the `hole_instance_tail` record.
///
/// Spec §Extrusion feature objects. Record length 52 B.
///
/// ```text
/// The bytes after a Hole Wizard data record's instance table, before its CString.
/// ```
pub(crate) mod hole_instance_tail {
    /// Offset of `first_flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_FLAG: usize = 4;
    /// Offset of `zeros` (`bytes[40]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 8;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 48;
}

/// Byte offsets for the `extrusion_drafted_second_slot_tail` record.
///
/// Spec §Extrusion feature objects. Record length 28 B.
///
/// ```text
/// The bytes of a swVersion 9000 drafted block after a second display object, before its moFromEndSpec_c object.
/// ```
pub(crate) mod extrusion_drafted_second_slot_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 28;
    /// Offset of `flag` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FLAG: usize = 20;
    /// Stated value of `flag` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const FLAG_VALUE: u32 = 0x0000_0001;
    /// Offset of `trailing_zeros` (`bytes[4]`). Spec §Extrusion feature objects.
    pub(crate) const TRAILING_ZEROS: usize = 24;
}

/// Byte offsets for the `hole_wizard_face_form_lead` record.
///
/// Spec §Extrusion feature objects. Record length 4 B.
///
/// ```text
/// The u32 before the face reference of a Hole Wizard data record's face form.
/// ```
pub(crate) mod hole_wizard_face_form_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 4;
}

/// Byte offsets for the `fillet_entry_tail_before_10000` record.
///
/// Spec §In-context references. Record length 58 B.
///
/// ```text
/// The bytes after the moCompEdge_c of a fillet's radius entry in a file of swVersion 6000 to 9000.
/// ```
pub(crate) mod fillet_entry_tail_before_10000 {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 58;
}

/// Byte offsets for the `fillet_end_block_before_10000` record.
///
/// Spec §In-context references. Record length 35 B.
///
/// ```text
/// A fillet's end block in a file of swVersion 7000 to 9000; a file of swVersion 6000 writes its first 26 bytes.
/// ```
pub(crate) mod fillet_end_block_before_10000 {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 35;
    /// Offset of `zeros` (`bytes[5]`). Spec §In-context references.
    pub(crate) const ZEROS: usize = 26;
    /// Offset of `byte` (`u8`). Spec §In-context references.
    pub(crate) const BYTE: usize = 31;
    /// Offset of `trailing_zeros` (`bytes[3]`). Spec §In-context references.
    pub(crate) const TRAILING_ZEROS: usize = 32;
}

/// Byte offsets for the `fillet_stream_end_zeros` record.
///
/// Spec §In-context references. Record length 22 B.
///
/// ```text
/// The zero bytes that end a stream in place of a fillet's end block, in a file of swVersion 16000 or later.
/// ```
pub(crate) mod fillet_stream_end_zeros {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 22;
}

/// Byte offsets for the `fillet_zero_block_before_6000` record.
///
/// Spec §In-context references. Record length 42 B.
///
/// ```text
/// The zero block that a fillet of a file below swVersion 6000 writes in place of its end block, before the next object.
/// ```
pub(crate) mod fillet_zero_block_before_6000 {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 42;
    /// Offset of `first_word` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const FIRST_WORD: usize = 5;
    /// Offset of `zeros` (`bytes[29]`). Spec §In-context references.
    pub(crate) const ZEROS: usize = 13;
}

/// Byte offsets for the `chamfer_surface_identity_lead` record.
///
/// Spec §Extrusion feature objects. Record length 66 B.
///
/// ```text
/// The lead of a chamfer's surface-identity tail, and the count of identity reps that follows its zero run. The identity reps start at +66.
/// ```
pub(crate) mod chamfer_surface_identity_lead {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 66;
    /// Offset of `first_word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const FIRST_WORD: usize = 0;
    /// Offset of `one` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ONE: usize = 4;
    /// Stated value of `one` (`u32`). Spec §Extrusion feature objects.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `second_word` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SECOND_WORD: usize = 8;
    /// Offset of `zero_run` (`bytes[50]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_RUN: usize = 12;
    /// Offset of `rep_count` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const REP_COUNT: usize = 62;
}

/// Byte offsets for the `folder_block_own_word` record.
///
/// Spec §2.3. Record length 4 B.
///
/// ```text
/// The u32 `0` that a folder class writes after its block tail, before its own bytes, in a file whose `swVersion` is 11000 or above.
/// ```
pub(crate) mod folder_block_own_word {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 4;
    /// Stated value of `word` (`u32`). Spec §2.3.
    pub(crate) const WORD_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `sketch_feature_own_zeros` record.
///
/// Spec §2.3. Record length 10 B.
///
/// ```text
/// The ten zero bytes that a `moProfileFeature_c` or `mo3DProfileFeature_c` sketch feature writes after its feature-object block, before its `sgSketch` object.
/// ```
pub(crate) mod sketch_feature_own_zeros {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 10;
}

/// Byte offsets for the `body_folder_own_zeros_before_10000` record.
///
/// Spec §2.3. Record length 10 B.
///
/// ```text
/// The zero lead that a body folder writes after its feature-object block in a file whose `swVersion` is below 10000, before the reference or the object that follows it.
/// ```
pub(crate) mod body_folder_own_zeros_before_10000 {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 10;
}

/// Byte offsets for the `body_folder_own_zeros` record.
///
/// Spec §2.3. Record length 12 B.
///
/// ```text
/// The zero lead that a body folder writes after its feature-object block from `swVersion` 10000: the ten zero bytes of `body_folder_own_zeros_before_10000` and two further zero bytes, before the reference or the object that follows it.
/// ```
pub(crate) mod body_folder_own_zeros {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `selection_set_folder_own_bytes` record.
///
/// Spec §2.3. Record length 6 B.
///
/// ```text
/// The own bytes of a `moSelectionSetFolder_c` after its block tail, before the next object. A file from `swVersion` 11000 writes the folder's u32 `0` before them (`folder_block_own_word`).
/// ```
pub(crate) mod selection_set_folder_own_bytes {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 6;
    /// Offset of `count` (`u16`, little-endian). Spec §2.3.
    pub(crate) const COUNT: usize = 0;
    /// Stated value of `count` (`u16`). Spec §2.3.
    pub(crate) const COUNT_VALUE: u16 = 0x0000;
    /// Offset of `one` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE: usize = 2;
    /// Stated value of `one` (`u32`). Spec §2.3.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `fillet_own_bytes` record.
///
/// Spec §2.3. Record length 58 B.
///
/// ```text
/// The first table of the own bytes that a fillet or a chamfer writes at the end of its feature-object block. The u32 at +58 follows the table only when the count at +14 is not zero, and the second table then starts after it; without it the second table starts at +58.
/// ```
pub(crate) mod fillet_own_bytes {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 58;
    /// Offset of `identity_count` (`u16`, little-endian). Spec §2.3.
    pub(crate) const IDENTITY_COUNT: usize = 14;
    /// Offset of `count_gap` (`bytes[4]`). Spec §2.3.
    pub(crate) const COUNT_GAP: usize = 16;
    /// Offset of `kind` (`u32`, little-endian). Spec §2.3.
    pub(crate) const KIND: usize = 20;
    /// Offset of `kind_gap` (`bytes[10]`). Spec §2.3.
    pub(crate) const KIND_GAP: usize = 24;
    /// Offset of `one_34` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE_34: usize = 34;
    /// Stated value of `one_34` (`u32`). Spec §2.3.
    pub(crate) const ONE_34_VALUE: u32 = 0x0000_0001;
    /// Offset of `one_gap` (`bytes[16]`). Spec §2.3.
    pub(crate) const ONE_GAP: usize = 38;
    /// Offset of `one_54` (`u32`, little-endian). Spec §2.3.
    pub(crate) const ONE_54: usize = 54;
    /// Stated value of `one_54` (`u32`). Spec §2.3.
    pub(crate) const ONE_54_VALUE: u32 = 0x0000_0001;
}

/// Byte offsets for the `fillet_own_tail` record.
///
/// Spec §2.3. Record length 68 B.
///
/// ```text
/// The second table of a fillet's own bytes, at the offsets that the specification gives from the end of the u32 at +54, or of the u32 at +58 when the count at +14 of `fillet_own_bytes` is not zero. The next object opens at the end of the table.
/// ```
pub(crate) mod fillet_own_tail {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 68;
    /// Offset of `count` (`u16`, little-endian). Spec §2.3.
    pub(crate) const COUNT: usize = 0;
    /// Stated value of `count` (`u16`). Spec §2.3.
    pub(crate) const COUNT_VALUE: u16 = 0x0000;
    /// Offset of `word` (`u32`, little-endian). Spec §2.3.
    pub(crate) const WORD: usize = 2;
    /// Offset of `flag` (`u32`, little-endian). Spec §2.3.
    pub(crate) const FLAG: usize = 6;
    /// Offset of `value` (`u32`, little-endian). Spec §2.3.
    pub(crate) const VALUE: usize = 10;
    /// Offset of `gap` (`bytes[16]`). Spec §2.3.
    pub(crate) const GAP: usize = 14;
    /// Offset of `word_30` (`u32`, little-endian). Spec §2.3.
    pub(crate) const WORD_30: usize = 30;
    /// Offset of `gap_30` (`bytes[30]`). Spec §2.3.
    pub(crate) const GAP_30: usize = 34;
    /// Offset of `last` (`u32`, little-endian). Spec §2.3.
    pub(crate) const LAST: usize = 64;
}

/// Byte offsets for the `sketch_pattern_reference_tail` record.
///
/// Spec §Extrusion feature objects. Record length 54 B.
pub(crate) mod sketch_pattern_reference_tail {
    /// Record length in bytes. Spec §Extrusion feature objects.
    pub(crate) const LEN: usize = 54;
    /// Offset of `kind` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const KIND: usize = 12;
    /// Offset of `separator` (`u16`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const SEPARATOR: usize = 16;
    /// Offset of `x` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const X: usize = 18;
    /// Offset of `y` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const Y: usize = 26;
    /// Offset of `z` (`f64`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const Z: usize = 34;
    /// Offset of `zero_tail` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const ZERO_TAIL: usize = 42;
}

/// Byte offsets for the `three_sentinel_box_block` record.
///
/// Spec §In-context references. Record length 64 B.
///
/// ```text
/// The handle block of a face or an edge, from its run of i32 `-12345`, with the face's box after it.
/// ```
pub(crate) mod three_sentinel_box_block {
    /// Record length in bytes. Spec §In-context references.
    pub(crate) const LEN: usize = 64;
    /// Offset of `sentinels` (`bytes[12]`). Spec §In-context references.
    pub(crate) const SENTINELS: usize = 0;
    /// Stated value of `sentinels` (`bytes[12]`). Spec §In-context references.
    pub(crate) const SENTINELS_VALUE: [u8; 12] = [
        0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff,
    ];
    /// Offset of `zero` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const ZERO: usize = 12;
    /// Stated value of `zero` (`u32`). Spec §In-context references.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `version` (`u32`, little-endian). Spec §In-context references.
    pub(crate) const VERSION: usize = 16;
    /// Offset of `zeros` (`bytes[12]`). Spec §In-context references.
    pub(crate) const ZEROS: usize = 20;
    /// Offset of `box` (`f64[4]`, little-endian). Spec §In-context references.
    pub(crate) const BOX: usize = 32;
}

/// Byte offsets for the `macro_curve_component_tail` record.
///
/// Spec §2.3. Record length 15 B.
pub(crate) mod macro_curve_component_tail {
    /// Record length in bytes. Spec §2.3.
    pub(crate) const LEN: usize = 15;
    /// Offset of `flag` (`u8`). Spec §2.3.
    pub(crate) const FLAG: usize = 0;
    /// Offset of `minus_ones` (`bytes[8]`). Spec §2.3.
    pub(crate) const MINUS_ONES: usize = 1;
    /// Stated value of `minus_ones` (`bytes[8]`). Spec §2.3.
    pub(crate) const MINUS_ONES_VALUE: [u8; 8] = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff];
    /// Offset of `zeros` (`bytes[6]`). Spec §2.3.
    pub(crate) const ZEROS: usize = 9;
}

/// Byte offsets for the `held_line` record.
///
/// Spec §Extrusion feature objects. Record length 100 B.
pub(crate) mod held_line {
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 12;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 16;
    /// Offset of `zeros` (`bytes[12]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 20;
    /// Offset of `minus_one` (`bytes[4]`). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE: usize = 32;
    /// Stated value of `minus_one` (`bytes[4]`). Spec §Extrusion feature objects.
    pub(crate) const MINUS_ONE_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `tail_zeros` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const TAIL_ZEROS: usize = 36;
    /// Offset of `line` (`f64[7]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const LINE: usize = 44;
}

/// Byte offsets for the `held_line_short` record.
///
/// Spec §Extrusion feature objects. Record length 96 B.
pub(crate) mod held_line_short {
    /// Offset of `zeros` (`bytes[20]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 20;
    /// Offset of `line` (`f64[7]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const LINE: usize = 40;
}

/// Byte offsets for the `held_line_old` record.
///
/// Spec §Extrusion feature objects. Record length 88 B.
pub(crate) mod held_line_old {
    /// Stated value of `run` (`bytes[8]`). Spec §Extrusion feature objects.
    pub(crate) const RUN_VALUE: [u8; 8] = [0xc7, 0xcf, 0xff, 0xff, 0xc7, 0xcf, 0xff, 0xff];
    /// Offset of `zero` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const ZERO: usize = 8;
    /// Offset of `version` (`u32`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const VERSION: usize = 12;
    /// Offset of `zeros` (`bytes[16]`). Spec §Extrusion feature objects.
    pub(crate) const ZEROS: usize = 16;
    /// Offset of `line` (`f64[7]`, little-endian). Spec §Extrusion feature objects.
    pub(crate) const LINE: usize = 32;
}

/// Byte offsets for the `listed_document_tail` record.
///
/// Spec §11.9. Record length 27 B.
///
/// ```text
/// Offsets are from the end of the document name.
/// ```
pub(crate) mod listed_document_tail {
    /// Offset of `configuration` (`bytes[3]`). Spec §11.9.
    pub(crate) const CONFIGURATION: usize = 24;
}

/// Byte offsets for the `listed_document_end` record.
///
/// Spec §11.9. Record length 12 B.
///
/// ```text
/// Offsets are from the end of the configuration name.
/// ```
pub(crate) mod listed_document_end {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 12;
}

/// Byte offsets for the `listed_root_tail` record.
///
/// Spec §11.9. Record length 22 B.
///
/// ```text
/// Offsets are from the end of the name of the assembly. The count is absent when the list flag is 0.
/// ```
pub(crate) mod listed_root_tail {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 22;
    /// Offset of `form` (`u8`). Spec §11.9.
    pub(crate) const FORM: usize = 7;
    /// Offset of `lists` (`u32`, little-endian). Spec §11.9.
    pub(crate) const LISTS: usize = 16;
    /// Offset of `count` (`u16`, little-endian). Spec §11.9.
    pub(crate) const COUNT: usize = 20;
}

/// Byte offsets for the `listed_root_tail_short` record.
///
/// Spec §11.9. Record length 18 B.
///
/// ```text
/// Offsets are from the end of the name of the assembly. The count is absent when the list flag is 0.
/// ```
pub(crate) mod listed_root_tail_short {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 18;
    /// Offset of `form` (`u8`). Spec §11.9.
    pub(crate) const FORM: usize = 7;
    /// Offset of `lists` (`u32`, little-endian). Spec §11.9.
    pub(crate) const LISTS: usize = 12;
    /// Offset of `count` (`u16`, little-endian). Spec §11.9.
    pub(crate) const COUNT: usize = 16;
}

/// Byte offsets for the `listed_entry_name_tail` record.
///
/// Spec §11.9. Record length 41 B.
///
/// ```text
/// Offsets are from the end of the name.
/// ```
pub(crate) mod listed_entry_name_tail {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 41;
    /// Offset of `zeros` (`bytes[3]`). Spec §11.9.
    pub(crate) const ZEROS: usize = 4;
    /// Stated value of `zeros` (`bytes[3]`). Spec §11.9.
    pub(crate) const ZEROS_VALUE: [u8; 3] = [0x00, 0x00, 0x00];
    /// Offset of `form` (`u8`). Spec §11.9.
    pub(crate) const FORM: usize = 7;
    /// Offset of `source_id` (`u32`, little-endian). Spec §11.9.
    pub(crate) const SOURCE_ID: usize = 8;
    /// Offset of `message` (`u8`). Spec §11.9.
    pub(crate) const MESSAGE: usize = 40;
}

/// Byte offsets for the `listed_entry_name_tail_short` record.
///
/// Spec §11.9. Record length 37 B.
///
/// ```text
/// Offsets are from the end of the name.
/// ```
pub(crate) mod listed_entry_name_tail_short {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 37;
    /// Offset of `zeros` (`bytes[3]`). Spec §11.9.
    pub(crate) const ZEROS: usize = 4;
    /// Offset of `form` (`u8`). Spec §11.9.
    pub(crate) const FORM: usize = 7;
    /// Offset of `source_id` (`u32`, little-endian). Spec §11.9.
    pub(crate) const SOURCE_ID: usize = 8;
    /// Offset of `message` (`u8`). Spec §11.9.
    pub(crate) const MESSAGE: usize = 36;
}

/// Byte offsets for the `listed_entry_message_tail` record.
///
/// Spec §11.9. Record length 33 B.
///
/// ```text
/// Offsets are from the end of the message, or of the name tail when there is no message.
/// ```
pub(crate) mod listed_entry_message_tail {
    /// Offset of `comment` (`bytes[3]`). Spec §11.9.
    pub(crate) const COMMENT: usize = 30;
}

/// Byte offsets for the `listed_component_comment_tail` record.
///
/// Spec §11.9. Record length 57 B.
///
/// ```text
/// Offsets are from the end of the comment.
/// ```
pub(crate) mod listed_component_comment_tail {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 57;
    /// Offset of `mark` (`u8`). Spec §11.9.
    pub(crate) const MARK: usize = 54;
    /// Offset of `zero` (`u8`). Spec §11.9.
    pub(crate) const ZERO: usize = 55;
    /// Stated value of `zero` (`u8`). Spec §11.9.
    pub(crate) const ZERO_VALUE: u8 = 0;
    /// Offset of `one` (`u8`). Spec §11.9.
    pub(crate) const ONE: usize = 56;
    /// Stated value of `one` (`u8`). Spec §11.9.
    pub(crate) const ONE_VALUE: u8 = 1;
}

/// Byte offsets for the `listed_component_comment_tail_short` record.
///
/// Spec §11.9. Record length 47 B.
///
/// ```text
/// Offsets are from the end of the comment.
/// ```
pub(crate) mod listed_component_comment_tail_short {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 47;
    /// Offset of `mark` (`bytes[4]`). Spec §11.9.
    pub(crate) const MARK: usize = 42;
    /// Stated value of `mark` (`bytes[4]`). Spec §11.9.
    pub(crate) const MARK_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
    /// Offset of `one` (`u8`). Spec §11.9.
    pub(crate) const ONE: usize = 46;
    /// Stated value of `one` (`u8`). Spec §11.9.
    pub(crate) const ONE_VALUE: u8 = 1;
}

/// Byte offsets for the `listed_component_placement` record.
///
/// Spec §11.9. Record length 33 B.
pub(crate) mod listed_component_placement {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 33;
    /// Stated value of `turned` (`u8`). Spec §11.9.
    pub(crate) const TURNED_VALUE: u8 = 0;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §11.9.
    pub(crate) const TRANSLATION: usize = 1;
    /// Offset of `scale` (`f64`, little-endian). Spec §11.9.
    pub(crate) const SCALE: usize = 25;
}

/// Byte offsets for the `listed_component_placement_turned` record.
///
/// Spec §11.9. Record length 105 B.
pub(crate) mod listed_component_placement_turned {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 105;
    /// Stated value of `turned` (`u8`). Spec §11.9.
    pub(crate) const TURNED_VALUE: u8 = 1;
    /// Offset of `rotation` (`f64[9]`, little-endian). Spec §11.9.
    pub(crate) const ROTATION: usize = 1;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §11.9.
    pub(crate) const TRANSLATION: usize = 73;
    /// Offset of `scale` (`f64`, little-endian). Spec §11.9.
    pub(crate) const SCALE: usize = 97;
}

/// Byte offsets for the `listed_component_box_absent` record.
///
/// Spec §11.9. Record length 2 B.
pub(crate) mod listed_component_box_absent {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 2;
    /// Stated value of `flag` (`bytes[2]`). Spec §11.9.
    pub(crate) const FLAG_VALUE: [u8; 2] = [0x00, 0x00];
}

/// Byte offsets for the `listed_component_box` record.
///
/// Spec §11.9. Record length 82 B.
pub(crate) mod listed_component_box {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 82;
    /// Stated value of `flag` (`bytes[2]`). Spec §11.9.
    pub(crate) const FLAG_VALUE: [u8; 2] = [0x00, 0x01];
}

/// Byte offsets for the `listed_component_document_tail` record.
///
/// Spec §11.9. Record length 11 B.
///
/// ```text
/// Offsets are from the end of the object reference.
/// ```
pub(crate) mod listed_component_document_tail {
    /// Offset of `configuration` (`bytes[3]`). Spec §11.9.
    pub(crate) const CONFIGURATION: usize = 8;
}

/// Byte offsets for the `listed_component_configuration_tail` record.
///
/// Spec §11.9. Record length 14 B.
///
/// ```text
/// Offsets are from the end of the configuration name.
/// ```
pub(crate) mod listed_component_configuration_tail {
    /// Offset of `stamp` (`u32`, little-endian). Spec §11.9.
    pub(crate) const STAMP: usize = 10;
}

/// Byte offsets for the `managed_component_state` record.
///
/// Spec §11.9. Record length 40 B.
///
/// ```text
/// The display state name follows the words.
/// ```
pub(crate) mod managed_component_state {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 40;
    /// Offset of `visibility` (`u32`, little-endian). Spec §11.9.
    pub(crate) const VISIBILITY: usize = 0;
    /// Offset of `shown` (`u32`, little-endian). Spec §11.9.
    pub(crate) const SHOWN: usize = 8;
    /// Offset of `resolution` (`u32`, little-endian). Spec §11.9.
    pub(crate) const RESOLUTION: usize = 16;
    /// Offset of `suppressed` (`u32`, little-endian). Spec §11.9.
    pub(crate) const SUPPRESSED: usize = 20;
    /// Offset of `zero` (`u32`, little-endian). Spec §11.9.
    pub(crate) const ZERO: usize = 24;
    /// Stated value of `zero` (`u32`). Spec §11.9.
    pub(crate) const ZERO_VALUE: u32 = 0x0000_0000;
    /// Offset of `six` (`u32`, little-endian). Spec §11.9.
    pub(crate) const SIX: usize = 28;
    /// Stated value of `six` (`u32`). Spec §11.9.
    pub(crate) const SIX_VALUE: u32 = 0x0000_0006;
    /// Offset of `one` (`u32`, little-endian). Spec §11.9.
    pub(crate) const ONE: usize = 32;
    /// Stated value of `one` (`u32`). Spec §11.9.
    pub(crate) const ONE_VALUE: u32 = 0x0000_0001;
    /// Offset of `end` (`u32`, little-endian). Spec §11.9.
    pub(crate) const END: usize = 36;
    /// Stated value of `end` (`u32`). Spec §11.9.
    pub(crate) const END_VALUE: u32 = 0x0000_0000;
}

/// Byte offsets for the `managed_component_display_tail` record.
///
/// Spec §11.9. Record length 22 B.
///
/// ```text
/// Offsets are from the end of the display state name.
/// ```
pub(crate) mod managed_component_display_tail {
    /// Offset of `component` (`u16`, little-endian). Spec §11.9.
    pub(crate) const COMPONENT: usize = 20;
}

/// Byte offsets for the `managed_component_display_tail_short` record.
///
/// Spec §11.9. Record length 18 B.
///
/// ```text
/// Offsets are from the end of the display state name.
/// ```
pub(crate) mod managed_component_display_tail_short {
    /// Offset of `component` (`u16`, little-endian). Spec §11.9.
    pub(crate) const COMPONENT: usize = 16;
}

/// Byte offsets for the `managed_component_display_tail_bare` record.
///
/// Spec §11.9. Record length 6 B.
///
/// ```text
/// Offsets are from the end of the display state name.
/// ```
pub(crate) mod managed_component_display_tail_bare {
    /// Offset of `component` (`u16`, little-endian). Spec §11.9.
    pub(crate) const COMPONENT: usize = 4;
}

/// Byte offsets for the `managed_component_assembly_tail` record.
///
/// Spec §11.9. Record length 7 B.
///
/// ```text
/// Offsets are from the end of the title of the assembly.
/// ```
pub(crate) mod managed_component_assembly_tail {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 7;
    /// Offset of `kind` (`u16`, little-endian). Spec §11.9.
    pub(crate) const KIND: usize = 0;
    /// Stated value of `kind` (`u16`). Spec §11.9.
    pub(crate) const KIND_VALUE: u16 = 0x0003;
}

/// Byte offsets for the `managed_component_feature_tail` record.
///
/// Spec §11.9. Record length 9 B.
///
/// ```text
/// Offsets are from the end of the framed string.
/// ```
pub(crate) mod managed_component_feature_tail {
    /// Record length in bytes. Spec §11.9.
    pub(crate) const LEN: usize = 9;
    /// Offset of `end` (`bytes[4]`). Spec §11.9.
    pub(crate) const END: usize = 0;
    /// Stated value of `end` (`bytes[4]`). Spec §11.9.
    pub(crate) const END_VALUE: [u8; 4] = [0xff, 0xff, 0xff, 0xff];
}
