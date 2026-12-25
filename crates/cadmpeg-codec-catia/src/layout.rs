// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/catia.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Tag constants from the table inventory.
pub(crate) mod token {
    /// `named stream block` (`FINJPL  `). Spec §4.
    pub(crate) const NAMED_STREAM_BLOCK: [u8; 8] = *b"FINJPL  ";
    /// `E5 record family` (`E5 0D 03`). Spec §4.
    pub(crate) const E5_RECORD_FAMILY: [u8; 3] = [0xe5, 0x0d, 0x03];
}

/// Byte offsets for the `outer_header` record.
///
/// Spec §3.1. Record length 64 B.
///
/// ```text
/// `directory_offset + directory_length <= file_size`. The parser reads the magic, the directory words, and the fill. Matching fill selects an outer body that starts at byte 64. `hdr_flags` are not read.
/// ```
pub(crate) mod outer_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 64;
    /// Stated value of `magic` (`bytes[8]`). Spec §3.1.
    pub(crate) const MAGIC_VALUE: [u8; 8] = *b"V5_CFV2\0";
    /// Offset of `directory_offset` (`u32`, big-endian). Spec §3.1.
    pub(crate) const DIRECTORY_OFFSET: usize = 8;
    /// Offset of `directory_length` (`u32`, big-endian). Spec §3.1.
    pub(crate) const DIRECTORY_LENGTH: usize = 12;
    /// Offset of `fill_ff` (`bytes[8]`). Spec §3.1.
    pub(crate) const FILL_FF: usize = 16;
}

/// Byte offsets for the `preview_stream_prefix` record.
///
/// Spec §3.3. Record length 4 B.
///
/// ```text
/// Four-byte prefix preceding a JPEG preview in the outer `CATPreview` stream.
/// ```
pub(crate) mod preview_stream_prefix {
    /// Stated value of `reserved` (`bytes[4]`). Spec §3.3.
    pub(crate) const RESERVED_VALUE: [u8; 4] = [0x00, 0x00, 0x00, 0x00];
}

/// Byte offsets for the `property_sets_header` record.
///
/// Spec §3.3. Record length 7 B.
///
/// ```text
/// Header of an outer `CATPropertySets` stream. `byte_order` selects little-endian (`01 01 00`) or big-endian (`00 00 01`) encoding for `set_count` and every multi-byte integer in the stream.
/// ```
pub(crate) mod property_sets_header {
    /// Record length in bytes. Spec §3.3.
    pub(crate) const LEN: usize = 7;
    /// Offset of `byte_order` (`bytes[3]`). Spec §3.3.
    pub(crate) const BYTE_ORDER: usize = 0;
    /// Offset of `set_count` (`u32`, endianness unstated). Spec §3.3.
    pub(crate) const SET_COUNT: usize = 3;
}

/// Byte offsets for the `inner_header` record.
///
/// Spec §3.2. Record length 16 B.
///
/// ```text
/// Sixteen-byte nested header. Eight `ff` bytes and eight zero bytes follow it in a store that the outer directory lists (§3.2). `diroff = inner + A`.
/// ```
pub(crate) mod inner_header {
    /// Record length in bytes. Spec §3.2.
    pub(crate) const LEN: usize = 16;
    /// Offset of `directory_offset_delta` (`u32`, big-endian). Spec §3.2.
    pub(crate) const DIRECTORY_OFFSET_DELTA: usize = 8;
    /// Offset of `directory_length` (`u32`, big-endian). Spec §3.2.
    pub(crate) const DIRECTORY_LENGTH: usize = 12;
}

/// Byte offsets for the `catalog_entry0_discriminator` record.
///
/// Spec §3.2. Record length 174 B.
///
/// ```text
/// Prefix of a stream-directory catalog. The entry-0 discriminator separates an embedded document from the nested stream store.
/// ```
pub(crate) mod catalog_entry0_discriminator {
    /// Offset of `entry0` (`bytes[9]`). Spec §3.2.
    pub(crate) const ENTRY0: usize = 165;
}

/// Byte offsets for the `stream_descriptor_header` record.
///
/// Spec §3.4. Record length 84 B.
///
/// ```text
/// Descriptor-relative. `k` extent structs of 20 bytes each follow at ds+0x54. The standard name form ends at the three-byte tail ds-3..ds (`00 00 00`); the legacy form starts at ds+0x10 and ends with the same UTF-16LE terminator, with zero fill through ds+0x50.
/// ```
pub(crate) mod stream_descriptor_header {
    /// Record length in bytes. Spec §3.4.
    pub(crate) const LEN: usize = 84;
    /// Offset of `logical_stream_length` (`u32`, big-endian). Spec §3.4.
    pub(crate) const LOGICAL_STREAM_LENGTH: usize = 12;
    /// Offset of `extent_count` (`u32`, big-endian). Spec §3.4.
    pub(crate) const EXTENT_COUNT: usize = 80;
}

/// Byte offsets for the `extent_struct` record.
///
/// Spec §3.4. Record length 20 B.
///
/// ```text
/// `inner + phys_off + phys_len <= filesize`, `phys_len != 0`, `log_len == phys_len`, `sum(log_len) == logical_stream_length`, and the extents tile the stream in `log_off` order.
/// ```
pub(crate) mod extent_struct {
    /// Record length in bytes. Spec §3.4.
    pub(crate) const LEN: usize = 20;
    /// Offset of `phys_off` (`u32`, big-endian). Spec §3.4.
    pub(crate) const PHYS_OFF: usize = 0;
    /// Offset of `phys_len` (`u32`, big-endian). Spec §3.4.
    pub(crate) const PHYS_LEN: usize = 4;
    /// Offset of `log_len` (`u32`, big-endian). Spec §3.4.
    pub(crate) const LOG_LEN: usize = 8;
    /// Offset of `log_off` (`u32`, big-endian). Spec §3.4.
    pub(crate) const LOG_OFF: usize = 12;
    /// Offset of `trailing_word` (`u32`, big-endian). Spec §3.4.
    pub(crate) const TRAILING_WORD: usize = 16;
}

/// Byte offsets for the `visible_body_list_prefix` record.
///
/// Spec §3.1. Record length 4 B.
///
/// ```text
/// Each of the five lists starts with this count, and count u32le values follow it.
/// ```
pub(crate) mod visible_body_list_prefix {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 4;
    /// Offset of `count` (`u32`, little-endian). Spec §3.1.
    pub(crate) const COUNT: usize = 0;
}

/// Byte offsets for the `vertex_roster_row` record.
///
/// Spec §3.5. Record length 7 B.
///
/// ```text
/// The tags are unique and strictly increasing across the run.
/// ```
pub(crate) mod vertex_roster_row {
    /// Record length in bytes. Spec §3.5.
    pub(crate) const LEN: usize = 7;
    /// Offset of `marker` (`u8`). Spec §3.5.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `tag` (`u32`, little-endian). Spec §3.5.
    pub(crate) const TAG: usize = 1;
    /// Offset of `zero_run` (`bytes[2]`). Spec §3.5.
    pub(crate) const ZERO_RUN: usize = 5;
}

/// Byte offsets for the `freeform_surface_core` record.
///
/// Spec §3.5. Record length 47 B.
///
/// ```text
/// `mid` is `00 00` or `ff ff`. `f[0:3]` is the trimmed face's AABB centre, `f[3:6]` its AABB half-extents, `f[6:9]` its bounding-sphere centre, and `f[9]` the bounding-sphere radius. The containment invariant `|f[i]−f[6+i]| + f[3+i] ≤ f[9]` holds.
/// ```
pub(crate) mod freeform_surface_core {
    /// Record length in bytes. Spec §3.5.
    pub(crate) const LEN: usize = 47;
    /// Offset of `zero_run` (`bytes[2]`). Spec §3.5.
    pub(crate) const ZERO_RUN: usize = 4;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §3.5.
    pub(crate) const BOUNDS: usize = 6;
    /// Offset of `sign` (`i8`). Spec §3.5.
    pub(crate) const SIGN: usize = 46;
}

/// Byte offsets for the `analytic_surface_plane` record.
///
/// Spec §5.8. Record length 49 B.
///
/// ```text
/// Record start is `marker_pos − 5`. Grammar: `tag:u32le <parameter_length:u8> 00 33 <kind> <payload> <sign:i8>`. The payload holds BE f32 parameters; the spec states its slot order but no per-slot offsets.
/// ```
pub(crate) mod analytic_surface_plane {
    /// Record length in bytes. Spec §5.8.
    pub(crate) const LEN: usize = 49;
    /// Offset of `marker` (`bytes[2]`). Spec §5.8.
    pub(crate) const MARKER: usize = 5;
    /// Offset of `kind` (`u8`). Spec §5.8.
    pub(crate) const KIND: usize = 7;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §5.8.
    pub(crate) const BOUNDS: usize = 8;
    /// Offset of `sign` (`i8`). Spec §5.8.
    pub(crate) const SIGN: usize = 48;
}

/// Byte offsets for the `analytic_surface_cylinder` record.
///
/// Spec §5.8. Record length 73 B.
///
/// ```text
/// Cylinder and cone share the parameter-length byte and record length; the kind byte distinguishes them. Payload slots are `[px py pz ax ay radius]` as BE f32.
/// ```
pub(crate) mod analytic_surface_cylinder {
    /// Record length in bytes. Spec §5.8.
    pub(crate) const LEN: usize = 73;
    /// Offset of `marker` (`bytes[2]`). Spec §5.8.
    pub(crate) const MARKER: usize = 5;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §5.8.
    pub(crate) const BOUNDS: usize = 32;
    /// Offset of `sign` (`i8`). Spec §5.8.
    pub(crate) const SIGN: usize = 72;
}

/// Byte offsets for the `analytic_surface_cone` record.
///
/// Spec §5.8. Record length 73 B.
pub(crate) mod analytic_surface_cone {
    /// Record length in bytes. Spec §5.8.
    pub(crate) const LEN: usize = 73;
    /// Offset of `marker` (`bytes[2]`). Spec §5.8.
    pub(crate) const MARKER: usize = 5;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §5.8.
    pub(crate) const BOUNDS: usize = 32;
    /// Offset of `sign` (`i8`). Spec §5.8.
    pub(crate) const SIGN: usize = 72;
}

/// Byte offsets for the `analytic_surface_sphere` record.
///
/// Spec §5.8. Record length 65 B.
pub(crate) mod analytic_surface_sphere {
    /// Record length in bytes. Spec §5.8.
    pub(crate) const LEN: usize = 65;
    /// Offset of `marker` (`bytes[2]`). Spec §5.8.
    pub(crate) const MARKER: usize = 5;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §5.8.
    pub(crate) const BOUNDS: usize = 24;
    /// Offset of `sign` (`i8`). Spec §5.8.
    pub(crate) const SIGN: usize = 64;
}

/// Byte offsets for the `analytic_surface_torus` record.
///
/// Spec §5.8. Record length 77 B.
pub(crate) mod analytic_surface_torus {
    /// Record length in bytes. Spec §5.8.
    pub(crate) const LEN: usize = 77;
    /// Offset of `marker` (`bytes[2]`). Spec §5.8.
    pub(crate) const MARKER: usize = 5;
    /// Offset of `bounds` (`f32[10]`, little-endian). Spec §5.8.
    pub(crate) const BOUNDS: usize = 36;
    /// Offset of `sign` (`i8`). Spec §5.8.
    pub(crate) const SIGN: usize = 76;
}

/// Byte offsets for the `a_family_frame` record.
///
/// Spec §6. Record length 7 B.
///
/// ```text
/// Header only; the width-`W` header token occupies +7..+7+W and the payload starts at +7+W. `next = +7+W+payload_len`. The canonical header token is retained independently of the class-specific payload; it does not supply a per-record object id.
/// ```
pub(crate) mod a_family_frame {
    /// Record length in bytes. Spec §6.
    pub(crate) const LEN: usize = 7;
    /// Offset of `flag` (`u8`). Spec §6.
    pub(crate) const FLAG: usize = 1;
    /// Offset of `class` (`u8`). Spec §6.
    pub(crate) const CLASS: usize = 2;
    /// Offset of `payload_len` (`u32`, little-endian). Spec §6.
    pub(crate) const PAYLOAD_LEN: usize = 3;
}

/// Byte offsets for the `b_family_frame` record.
///
/// Spec §6. Record length 4 B.
///
/// ```text
/// Header only; the width-`W` header token occupies +4..+4+W and the payload starts at +4+W. `next = +4+W+payload_len`.
/// ```
pub(crate) mod b_family_frame {
    /// Record length in bytes. Spec §6.
    pub(crate) const LEN: usize = 4;
    /// Offset of `payload_len` (`u8`). Spec §6.
    pub(crate) const PAYLOAD_LEN: usize = 3;
}

/// Byte offsets for the `allocation_journal_preface_frame` record.
///
/// Spec §6. Record length 11 B.
pub(crate) mod allocation_journal_preface_frame {
    /// Record length in bytes. Spec §6.
    pub(crate) const LEN: usize = 11;
    /// Stated value of `lead` (`bytes[3]`). Spec §6.
    pub(crate) const LEAD_VALUE: [u8; 3] = [0xa8, 0x06, 0x7a];
    /// Offset of `journal_length` (`u32`, little-endian). Spec §6.
    pub(crate) const JOURNAL_LENGTH: usize = 7;
}

/// Byte offsets for the `a9_03_frame` record.
///
/// Spec §8. Record length 4 B.
///
/// ```text
/// Header only; the payload of `YY + 8` bytes follows at +4, so the record length is `YY + 12`. Records reference each other by one-based global record ordinal into the `a9 03` stream.
/// ```
pub(crate) mod a9_03_frame {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 4;
    /// Offset of `family` (`bytes[2]`). Spec §8.
    pub(crate) const FAMILY: usize = 0;
    /// Offset of `tag_hi` (`u8`). Spec §8.
    pub(crate) const TAG_HI: usize = 2;
    /// Offset of `tag_lo_length_driver` (`u8`). Spec §8.
    pub(crate) const TAG_LO_LENGTH_DRIVER: usize = 3;
}

/// Byte offsets for the `zero_entity_edge_stride_5e1a` record.
///
/// Spec §8. Record length 38 B.
///
/// ```text
/// Each tagged allocation value is one tag byte plus a little-endian u32, so the five values run at stride 5.
/// ```
pub(crate) mod zero_entity_edge_stride_5e1a {
    /// Offset of `tagged_one_prefix` (`bytes[5]`). Spec §8.
    pub(crate) const TAGGED_ONE_PREFIX: usize = 7;
    /// Offset of `allocations` (`bytes[25]`). Spec §8.
    pub(crate) const ALLOCATIONS: usize = 12;
    /// Offset of `terminal` (`u8`). Spec §8.
    pub(crate) const TERMINAL: usize = 37;
}

/// Byte offsets for the `zero_entity_vertex_owner_5d06` record.
///
/// Spec §8. Record length 18 B.
pub(crate) mod zero_entity_vertex_owner_5d06 {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 18;
    /// Offset of `tagged_one_a` (`bytes[5]`). Spec §8.
    pub(crate) const TAGGED_ONE_A: usize = 7;
    /// Offset of `tagged_one_b` (`bytes[5]`). Spec §8.
    pub(crate) const TAGGED_ONE_B: usize = 12;
    /// Offset of `terminal` (`u8`). Spec §8.
    pub(crate) const TERMINAL: usize = 17;
}

/// Byte offsets for the `zero_entity_pcurve_2171` record.
///
/// Spec §8. Record length 125 B.
///
/// ```text
/// One row of the §8 inline support-pcurve family table. Distinct f64 knots are followed by equally many tagged u32 multiplicities; `degree = first_multiplicity - 1` and `control_count = sum(multiplicities) - degree - 1`. The 125-byte total is the parser's required end for this tag; §8 states logical lengths only for `2145`, `2172`, and `219f`.
/// ```
pub(crate) mod zero_entity_pcurve_2171 {
    /// Record length in bytes. Spec §8.
    pub(crate) const LEN: usize = 125;
    /// Offset of `knots` (`f64[2]`, little-endian). Spec §8.
    pub(crate) const KNOTS: usize = 67;
    /// Offset of `multiplicities` (`bytes[10]`). Spec §8.
    pub(crate) const MULTIPLICITIES: usize = 83;
    /// Offset of `poles` (`f64[4]`, little-endian). Spec §8.
    pub(crate) const POLES: usize = 93;
}

/// Byte offsets for the `e5_record_frame` record.
///
/// Spec §9. Record length 13 B.
///
/// ```text
/// The 13-byte header precedes the counted payload; an initial payload reference-count byte is separate from the header.
/// ```
pub(crate) mod e5_record_frame {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 13;
    /// Offset of `class` (`u8`). Spec §9.
    pub(crate) const CLASS: usize = 3;
    /// Offset of `record_id` (`u32`, little-endian). Spec §9.
    pub(crate) const RECORD_ID: usize = 9;
}

/// Byte offsets for the `early_geometry_header` record.
///
/// Spec §9.1. Record length 9 B.
///
/// ```text
/// `order` gives the byte order of the stream: `01` is little-endian and `00` is big-endian. The header text follows.
/// ```
pub(crate) mod early_geometry_header {
    /// Record length in bytes. Spec §9.1.
    pub(crate) const LEN: usize = 9;
    /// Offset of `byte_length` (`u32`, endianness unstated). Spec §9.1.
    pub(crate) const BYTE_LENGTH: usize = 1;
    /// Offset of `text_length` (`u32`, endianness unstated). Spec §9.1.
    pub(crate) const TEXT_LENGTH: usize = 5;
}

/// Byte offsets for the `early_geometry_record` record.
///
/// Spec §9.1. Record length 21 B.
///
/// ```text
/// Frame of a wide record. Its integers have the byte order of the stream header. The counted payload follows.
/// ```
pub(crate) mod early_geometry_record {
    /// Record length in bytes. Spec §9.1.
    pub(crate) const LEN: usize = 21;
}

/// Byte offsets for the `value_block_7c0b` record.
///
/// Spec §7.4. Record length 6 B.
///
/// ```text
/// Header only. `declared_len` measures from the `7C0B` marker through the byte before the terminator, so the complete block occupies `declared_len + 1` bytes: payload of `declared_len - 6` bytes at +6, the `FE` terminator at `+declared_len`, then the associated `7C02` catalog.
/// ```
pub(crate) mod value_block_7c0b {
    /// Record length in bytes. Spec §7.4.
    pub(crate) const LEN: usize = 6;
    /// Offset of `declared_len` (`u32`, little-endian). Spec §7.4.
    pub(crate) const DECLARED_LEN: usize = 2;
}

/// Byte offsets for the `outer_alias_row` record.
///
/// Spec §7.5. Record length 24 B.
///
/// ```text
/// Offsets are row-relative; the `01 00 04 00` marker sits at row offset 4. The lead is a u32 whose low byte is `0x01`, exact `0x8e`, or exact `0x8f`. The low 24 bits of `tag` are the persistent roster tag and the high byte remains part of the stored word.
/// ```
pub(crate) mod outer_alias_row {
    /// Record length in bytes. Spec §7.5.
    pub(crate) const LEN: usize = 24;
    /// Offset of `lead` (`u32`, little-endian). Spec §7.5.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `marker` (`bytes[4]`). Spec §7.5.
    pub(crate) const MARKER: usize = 4;
    /// Offset of `tag` (`u32`, little-endian). Spec §7.5.
    pub(crate) const TAG: usize = 8;
    /// Offset of `flag` (`u8`). Spec §7.5.
    pub(crate) const FLAG: usize = 12;
    /// Offset of `f1` (`bytes[3]`). Spec §7.5.
    pub(crate) const F1: usize = 13;
    /// Offset of `f2` (`u32`, little-endian). Spec §7.5.
    pub(crate) const F2: usize = 16;
    /// Offset of `f3` (`u32`, little-endian). Spec §7.5.
    pub(crate) const F3: usize = 20;
}

/// Byte offsets for the `fbb_face_row` record.
///
/// Spec §7.4. Record length 8 B.
///
/// ```text
/// The leading byte of a colour-bearing FBB marker can set bit 7 without changing its face-row role. §5.2 gives the row's marker form as `(30|b0) 04 04 ff` at stride 8.
/// ```
pub(crate) mod fbb_face_row {
    /// Record length in bytes. Spec §7.4.
    pub(crate) const LEN: usize = 8;
    /// Offset of `alpha` (`u8`). Spec §7.4.
    pub(crate) const ALPHA: usize = 4;
    /// Offset of `blue` (`u8`). Spec §7.4.
    pub(crate) const BLUE: usize = 5;
    /// Offset of `green` (`u8`). Spec §7.4.
    pub(crate) const GREEN: usize = 6;
    /// Offset of `red` (`u8`). Spec §7.4.
    pub(crate) const RED: usize = 7;
}

/// Byte offsets for the `standard_edge_table_delimiter` record.
///
/// Spec §5.2. Record length 8 B.
///
/// ```text
/// The high digit F of the second byte is the delimiter family: 2 in a standard spine. The three color bytes select nothing.
/// ```
pub(crate) mod standard_edge_table_delimiter {
    /// Record length in bytes. Spec §5.2.
    pub(crate) const LEN: usize = 8;
    /// Offset of `family` (`u8`). Spec §5.2.
    pub(crate) const FAMILY: usize = 1;
    /// Offset of `suffix` (`bytes[2]`). Spec §5.2.
    pub(crate) const SUFFIX: usize = 2;
    /// Offset of `blue` (`u8`). Spec §5.2.
    pub(crate) const BLUE: usize = 5;
}

/// Byte offsets for the `storage_member_core` record.
///
/// Spec §7.6. Record length 20 B.
pub(crate) mod storage_member_core {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 20;
    /// Offset of `tag` (`u32`, little-endian). Spec §7.6.
    pub(crate) const TAG: usize = 4;
    /// Offset of `flag` (`u8`). Spec §7.6.
    pub(crate) const FLAG: usize = 8;
    /// Offset of `prefix` (`bytes[2]`). Spec §7.6.
    pub(crate) const PREFIX: usize = 9;
    /// Offset of `slot` (`u32`, little-endian). Spec §7.6.
    pub(crate) const SLOT: usize = 11;
    /// Offset of `tail` (`bytes[5]`). Spec §7.6.
    pub(crate) const TAIL: usize = 15;
}

/// Byte offsets for the `storage_member_direct_prefix` record.
///
/// Spec §7.6. Record length 4 B.
pub(crate) mod storage_member_direct_prefix {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 4;
    /// Offset of `lead` (`u32`, little-endian). Spec §7.6.
    pub(crate) const LEAD: usize = 0;
}

/// Byte offsets for the `storage_member_nullable_prefix` record.
///
/// Spec §7.6. Record length 8 B.
pub(crate) mod storage_member_nullable_prefix {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 8;
    /// Offset of `state` (`u32`, little-endian). Spec §7.6.
    pub(crate) const STATE: usize = 0;
    /// Offset of `discriminator` (`u32`, little-endian). Spec §7.6.
    pub(crate) const DISCRIMINATOR: usize = 4;
}

/// Byte offsets for the `storage_member_number_prefix` record.
///
/// Spec §7.6. Record length 6 B.
pub(crate) mod storage_member_number_prefix {
    /// Record length in bytes. Spec §7.6.
    pub(crate) const LEN: usize = 6;
    /// Offset of `inclusive_length` (`u16`, little-endian). Spec §7.6.
    pub(crate) const INCLUSIVE_LENGTH: usize = 0;
    /// Offset of `digit_count` (`u32`, little-endian). Spec §7.6.
    pub(crate) const DIGIT_COUNT: usize = 2;
}

/// Byte offsets for the `inline_schema_words` record.
///
/// Spec §7.3. Record length 12 B.
pub(crate) mod inline_schema_words {
    /// Record length in bytes. Spec §7.3.
    pub(crate) const LEN: usize = 12;
    /// Offset of `open_count` (`u8`). Spec §7.3.
    pub(crate) const OPEN_COUNT: usize = 0;
    /// Offset of `outer_marker` (`u8`). Spec §7.3.
    pub(crate) const OUTER_MARKER: usize = 1;
    /// Offset of `outer_selector` (`u32`, little-endian). Spec §7.3.
    pub(crate) const OUTER_SELECTOR: usize = 2;
    /// Offset of `field_marker` (`u8`). Spec §7.3.
    pub(crate) const FIELD_MARKER: usize = 6;
    /// Offset of `field_selector` (`u32`, little-endian). Spec §7.3.
    pub(crate) const FIELD_SELECTOR: usize = 7;
    /// Offset of `close_count` (`u8`). Spec §7.3.
    pub(crate) const CLOSE_COUNT: usize = 11;
}

/// Byte offsets for the `e5_nurbs_pcurve_limits` record.
///
/// Spec §9. Record length 37 B.
pub(crate) mod e5_nurbs_pcurve_limits {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 37;
}

/// Byte offsets for the `e5_nurbs_surface_limits` record.
///
/// Spec §9. Record length 148 B.
pub(crate) mod e5_nurbs_surface_limits {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 148;
}

/// Byte offsets for the `b5_loop_numeric_terminal` record.
///
/// Spec §6.7. Record length 62 B.
///
/// ```text
/// Terminal-relative offsets; all six compact controls use the canonical one-byte form.
/// ```
pub(crate) mod b5_loop_numeric_terminal {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 62;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `scalars` (`f64[4]`, little-endian). Spec §6.7.
    pub(crate) const SCALARS: usize = 1;
    /// Offset of `trailing_controls` (`u8[5]`). Spec §6.7.
    pub(crate) const TRAILING_CONTROLS: usize = 33;
    /// Offset of `bounds` (`f32[6]`, little-endian). Spec §6.7.
    pub(crate) const BOUNDS: usize = 38;
}

/// Byte offsets for the `surface_terminal_span_tail` record.
///
/// Spec §6.6. Record length 141 B.
///
/// ```text
/// Fixed terminal-span production in section 6.6, with one-byte identifiers and a six-byte suffix. The surface_owned_tail slot layout in section 6.1 describes sheet-owned tails: compact identifier widths shift the following fields, and descriptor widths determine the suffix length.
/// ```
pub(crate) mod surface_terminal_span_tail {
    /// Record length in bytes. Spec §6.6.
    pub(crate) const LEN: usize = 141;
    /// Offset of `controls` (`bytes[4]`). Spec §6.6.
    pub(crate) const CONTROLS: usize = 0;
    /// Offset of `parameters` (`bytes[64]`). Spec §6.6.
    pub(crate) const PARAMETERS: usize = 4;
    /// Offset of `flags` (`bytes[3]`). Spec §6.6.
    pub(crate) const FLAGS: usize = 68;
    /// Offset of `continuation` (`bytes[64]`). Spec §6.6.
    pub(crate) const CONTINUATION: usize = 71;
    /// Offset of `suffix` (`bytes[6]`). Spec §6.6.
    pub(crate) const SUFFIX: usize = 135;
}

/// Byte offsets for the `b5_cone_payload` record.
///
/// Spec §6.7. Record length 185 B.
pub(crate) mod b5_cone_payload {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 185;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const ORIGIN: usize = 1;
    /// Offset of `direction_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_X: usize = 25;
    /// Offset of `direction_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_Y: usize = 49;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const AXIS: usize = 73;
    /// Offset of `radial_angle` (`f64`, little-endian). Spec §6.7.
    pub(crate) const RADIAL_ANGLE: usize = 97;
    /// Offset of `reference_radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const REFERENCE_RADIUS: usize = 105;
    /// Offset of `angular_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_RANGE: usize = 113;
    /// Offset of `slant_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const SLANT_RANGE: usize = 129;
    /// Offset of `angular_scale` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_SCALE: usize = 145;
    /// Offset of `parameter_scale` (`f64`, little-endian). Spec §6.7.
    pub(crate) const PARAMETER_SCALE: usize = 153;
    /// Offset of `parameter_shift` (`f64`, little-endian). Spec §6.7.
    pub(crate) const PARAMETER_SHIFT: usize = 161;
    /// Offset of `angular_domain` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_DOMAIN: usize = 169;
}

/// Byte offsets for the `rolling_ball_tail_prefix` record.
///
/// Spec §6.2. Record length 57 B.
pub(crate) mod rolling_ball_tail_prefix {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 57;
    /// Offset of `parameters` (`f64[5]`, little-endian). Spec §6.2.
    pub(crate) const PARAMETERS: usize = 0;
    /// Offset of `control` (`u8`). Spec §6.2.
    pub(crate) const CONTROL: usize = 40;
    /// Offset of `maximal_v` (`f64[2]`, little-endian). Spec §6.2.
    pub(crate) const MAXIMAL_V: usize = 41;
}

/// Byte offsets for the `rolling_ball_tail_unmapped_suffix` record.
///
/// Spec §6.2. Record length 22 B.
pub(crate) mod rolling_ball_tail_unmapped_suffix {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 22;
    /// Offset of `branch` (`bytes[6]`). Spec §6.2.
    pub(crate) const BRANCH: usize = 0;
    /// Offset of `maximal_u` (`f64[2]`, little-endian). Spec §6.2.
    pub(crate) const MAXIMAL_U: usize = 6;
}

/// Byte offsets for the `consolidated_wide_face_roster_prefix` record.
///
/// Spec §6.4. Record length 3 B.
pub(crate) mod consolidated_wide_face_roster_prefix {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 3;
    /// Offset of `marker` (`u8`). Spec §6.4.
    pub(crate) const MARKER: usize = 0;
    /// Offset of `face_count` (`u16`, little-endian). Spec §6.4.
    pub(crate) const FACE_COUNT: usize = 1;
}

/// Byte offsets for the `b5_plane_payload` record.
///
/// Spec §6.7. Record length 121 B.
pub(crate) mod b5_plane_payload {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 121;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const ORIGIN: usize = 1;
    /// Offset of `direction_u` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_U: usize = 25;
    /// Offset of `direction_v` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_V: usize = 49;
    /// Offset of `fixed_values` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const FIXED_VALUES: usize = 73;
    /// Offset of `u_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const U_RANGE: usize = 89;
    /// Offset of `v_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const V_RANGE: usize = 105;
}

/// Byte offsets for the `b5_cylinder_payload` record.
///
/// Spec §6.7. Record length 137 B.
pub(crate) mod b5_cylinder_payload {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 137;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const ORIGIN: usize = 1;
    /// Offset of `reference_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const REFERENCE_X: usize = 25;
    /// Offset of `stored_v` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const STORED_V: usize = 49;
    /// Offset of `radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const RADIUS: usize = 73;
    /// Offset of `u_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const U_RANGE: usize = 81;
    /// Offset of `v_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const V_RANGE: usize = 97;
    /// Offset of `angular_factor` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_FACTOR: usize = 113;
    /// Offset of `one` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ONE: usize = 121;
    /// Offset of `chart_origin` (`f64`, little-endian). Spec §6.7.
    pub(crate) const CHART_ORIGIN: usize = 129;
}

/// Byte offsets for the `b5_sphere_payload` record.
///
/// Spec §6.7. Record length 153 B.
pub(crate) mod b5_sphere_payload {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 153;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `center` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const CENTER: usize = 1;
    /// Offset of `scaled_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const SCALED_X: usize = 25;
    /// Offset of `scaled_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const SCALED_Y: usize = 49;
    /// Offset of `scaled_axis` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const SCALED_AXIS: usize = 73;
    /// Offset of `radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const RADIUS: usize = 97;
    /// Offset of `azimuth_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const AZIMUTH_RANGE: usize = 105;
    /// Offset of `latitude_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const LATITUDE_RANGE: usize = 121;
    /// Offset of `construction_radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const CONSTRUCTION_RADIUS: usize = 137;
    /// Offset of `chart_origin` (`f64`, little-endian). Spec §6.7.
    pub(crate) const CHART_ORIGIN: usize = 145;
}

/// Byte offsets for the `b5_torus_payload` record.
///
/// Spec §6.7. Record length 201 B.
pub(crate) mod b5_torus_payload {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 201;
    /// Offset of `lead` (`u8`). Spec §6.7.
    pub(crate) const LEAD: usize = 0;
    /// Offset of `center` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const CENTER: usize = 1;
    /// Offset of `direction_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_X: usize = 25;
    /// Offset of `direction_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_Y: usize = 49;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const AXIS: usize = 73;
    /// Offset of `major_radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const MAJOR_RADIUS: usize = 97;
    /// Offset of `minor_radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const MINOR_RADIUS: usize = 105;
    /// Offset of `major_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const MAJOR_RANGE: usize = 113;
    /// Offset of `major_domain` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const MAJOR_DOMAIN: usize = 129;
    /// Offset of `minor_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const MINOR_RANGE: usize = 145;
    /// Offset of `minor_domain` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const MINOR_DOMAIN: usize = 161;
    /// Offset of `major_scale` (`f64`, little-endian). Spec §6.7.
    pub(crate) const MAJOR_SCALE: usize = 177;
    /// Offset of `minor_scale` (`f64`, little-endian). Spec §6.7.
    pub(crate) const MINOR_SCALE: usize = 185;
    /// Offset of `major_shift` (`f64`, little-endian). Spec §6.7.
    pub(crate) const MAJOR_SHIFT: usize = 193;
}

/// Byte offsets for the `indexed_visualization_point_row` record.
///
/// Spec §5.4.2. Record length 12 B.
pub(crate) mod indexed_visualization_point_row {
    /// Record length in bytes. Spec §5.4.2.
    pub(crate) const LEN: usize = 12;
    /// Offset of `y` (`f32`, little-endian). Spec §5.4.2.
    pub(crate) const Y: usize = 4;
    /// Offset of `z` (`f32`, little-endian). Spec §5.4.2.
    pub(crate) const Z: usize = 8;
}

/// Byte offsets for the `compact_face_count_first_header` record.
///
/// Spec §5.4.3. Record length 8 B.
pub(crate) mod compact_face_count_first_header {
    /// Record length in bytes. Spec §5.4.3.
    pub(crate) const LEN: usize = 8;
    /// Offset of `scalar_count` (`u32`, little-endian). Spec §5.4.3.
    pub(crate) const SCALAR_COUNT: usize = 4;
}

/// Byte offsets for the `compact_face_count_u8_header` record.
///
/// Spec §5.4.3. Record length 4 B.
pub(crate) mod compact_face_count_u8_header {
    /// Record length in bytes. Spec §5.4.3.
    pub(crate) const LEN: usize = 4;
    /// Offset of `scalar_count` (`u8`). Spec §5.4.3.
    pub(crate) const SCALAR_COUNT: usize = 3;
}

/// Byte offsets for the `compact_face_mesh_prefix` record.
///
/// Spec §5.4.3. Record length 13 B.
pub(crate) mod compact_face_mesh_prefix {
    /// Record length in bytes. Spec §5.4.3.
    pub(crate) const LEN: usize = 13;
    /// Offset of `sag` (`f32`, little-endian). Spec §5.4.3.
    pub(crate) const SAG: usize = 0;
    /// Offset of `angle` (`f32`, little-endian). Spec §5.4.3.
    pub(crate) const ANGLE: usize = 4;
    /// Offset of `magic` (`bytes[4]`). Spec §5.4.3.
    pub(crate) const MAGIC: usize = 8;
    /// Offset of `kind` (`u8`). Spec §5.4.3.
    pub(crate) const KIND: usize = 12;
}

/// Byte offsets for the `compact_face_record_header` record.
///
/// Spec §5.4.3. Record length 9 B.
pub(crate) mod compact_face_record_header {
    /// Offset of `flag` (`u8`). Spec §5.4.3.
    pub(crate) const FLAG: usize = 8;
}

/// Byte offsets for the `surfacic_face_mesh_marker` record.
///
/// Spec §5.4.4. Record length 4 B.
pub(crate) mod surfacic_face_mesh_marker {
    /// Record length in bytes. Spec §5.4.4.
    pub(crate) const LEN: usize = 4;
    /// Offset of `marker` (`bytes[2]`). Spec §5.4.4.
    pub(crate) const MARKER: usize = 2;
}

/// Byte offsets for the `b_four_reference_edge_payload` record.
///
/// Spec §6.3. Record length 5 B.
///
/// ```text
/// Payload only; the surrounding B-family frame carries the independent width, flag and header token.
/// ```
pub(crate) mod b_four_reference_edge_payload {
    /// Record length in bytes. Spec §6.3.
    pub(crate) const LEN: usize = 5;
    /// Offset of `operands` (`u8[4]`). Spec §6.3.
    pub(crate) const OPERANDS: usize = 0;
    /// Offset of `terminal` (`u8`). Spec §6.3.
    pub(crate) const TERMINAL: usize = 4;
}

/// Byte offsets for the `rolling_ball_tail_scalar_branch` record.
///
/// Spec §6.2. Record length 2 B.
pub(crate) mod rolling_ball_tail_scalar_branch {
    /// Stated value of `branch` (`bytes[2]`). Spec §6.2.
    pub(crate) const BRANCH_VALUE: [u8; 2] = [0x01, 0x01];
}

/// Byte offsets for the `e5_rolling_ball_tail` record.
///
/// Spec §9. Record length 63 B.
pub(crate) mod e5_rolling_ball_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 63;
    /// Stated value of `terminal` (`bytes[3]`). Spec §9.
    pub(crate) const TERMINAL_VALUE: [u8; 3] = [0x01, 0x00, 0x00];
}

/// Byte offsets for the `e5_fillet_wrapper_tail` record.
///
/// Spec §9. Record length 28 B.
///
/// ```text
/// The tail follows the five references. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_fillet_wrapper_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 28;
    /// Offset of `kind` (`u16`, little-endian). Spec §9.
    pub(crate) const KIND: usize = 0;
    /// Offset of `flag` (`u16`, little-endian). Spec §9.
    pub(crate) const FLAG: usize = 2;
    /// Offset of `scalar` (`f64`, little-endian). Spec §9.
    pub(crate) const SCALAR: usize = 4;
    /// Offset of `sense0` (`i16`, little-endian). Spec §9.
    pub(crate) const SENSE0: usize = 12;
    /// Offset of `sense1` (`i16`, little-endian). Spec §9.
    pub(crate) const SENSE1: usize = 14;
    /// Offset of `extra` (`f64`, little-endian). Spec §9.
    pub(crate) const EXTRA: usize = 16;
    /// Offset of `mark0` (`i16`, little-endian). Spec §9.
    pub(crate) const MARK0: usize = 24;
    /// Offset of `mark1` (`i16`, little-endian). Spec §9.
    pub(crate) const MARK1: usize = 26;
}

/// Byte offsets for the `e5_sphere` record.
///
/// Spec §9. Record length 153 B.
pub(crate) mod e5_sphere {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 153;
    /// Offset of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD_VALUE: u8 = 128;
    /// Offset of `center` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const CENTER: usize = 1;
    /// Offset of `axis_u` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS_U: usize = 25;
    /// Offset of `axis_v` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS_V: usize = 49;
    /// Offset of `axis_w` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS_W: usize = 73;
    /// Offset of `radius` (`f64`, little-endian). Spec §9.
    pub(crate) const RADIUS: usize = 97;
    /// Offset of `azimuth` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const AZIMUTH: usize = 105;
    /// Offset of `latitude` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const LATITUDE: usize = 121;
    /// Offset of `construction_radius` (`f64`, little-endian). Spec §9.
    pub(crate) const CONSTRUCTION_RADIUS: usize = 137;
    /// Offset of `chart_origin` (`f64`, little-endian). Spec §9.
    pub(crate) const CHART_ORIGIN: usize = 145;
}

/// Byte offsets for the `e5_cylinder_payload` record.
///
/// Spec §9. Record length 129 B.
pub(crate) mod e5_cylinder_payload {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 129;
    /// Offset of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD_VALUE: u8 = 128;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const ORIGIN: usize = 1;
    /// Offset of `frame_u` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_U: usize = 25;
    /// Offset of `frame_v` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_V: usize = 49;
    /// Offset of `radius` (`f64`, little-endian). Spec §9.
    pub(crate) const RADIUS: usize = 73;
    /// Offset of `u_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const U_RANGE: usize = 81;
    /// Offset of `v_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const V_RANGE: usize = 97;
    /// Offset of `mark_u` (`f64`, little-endian). Spec §9.
    pub(crate) const MARK_U: usize = 113;
    /// Offset of `mark_v` (`f64`, little-endian). Spec §9.
    pub(crate) const MARK_V: usize = 121;
}

/// Byte offsets for the `e5_cone_payload` record.
///
/// Spec §9. Record length 185 B.
pub(crate) mod e5_cone_payload {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 185;
    /// Offset of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`u8`). Spec §9.
    pub(crate) const LEAD_VALUE: u8 = 128;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §9.
    #[cfg(test)]
    pub(crate) const ORIGIN: usize = 1;
    /// Offset of `frame_u` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_U: usize = 25;
    /// Offset of `frame_v` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_V: usize = 49;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS: usize = 73;
    /// Offset of `angle` (`f64`, little-endian). Spec §9.
    #[cfg(test)]
    pub(crate) const ANGLE: usize = 97;
    /// Offset of `reference_radius` (`f64`, little-endian). Spec §9.
    #[cfg(test)]
    pub(crate) const REFERENCE_RADIUS: usize = 105;
    /// Offset of `u_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const U_RANGE: usize = 113;
    /// Offset of `v_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const V_RANGE: usize = 129;
    /// Offset of `u_scale` (`f64`, little-endian). Spec §9.
    pub(crate) const U_SCALE: usize = 145;
    /// Offset of `v_scale` (`f64`, little-endian). Spec §9.
    pub(crate) const V_SCALE: usize = 153;
    /// Offset of `zero` (`f64`, little-endian). Spec §9.
    pub(crate) const ZERO: usize = 161;
}

/// Byte offsets for the `e5_torus_payload` record.
///
/// Spec §9. Record length 201 B.
pub(crate) mod e5_torus_payload {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 201;
    /// Offset of `lead` (`u8`). Spec §9.
    #[cfg(test)]
    pub(crate) const LEAD: usize = 0;
    /// Stated value of `lead` (`u8`). Spec §9.
    #[cfg(test)]
    pub(crate) const LEAD_VALUE: u8 = 128;
    /// Offset of `frame_u` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_U: usize = 25;
    /// Offset of `frame_v` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_V: usize = 49;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS: usize = 73;
    /// Offset of `major_radius` (`f64`, little-endian). Spec §9.
    #[cfg(test)]
    pub(crate) const MAJOR_RADIUS: usize = 97;
    /// Offset of `minor_radius` (`f64`, little-endian). Spec §9.
    #[cfg(test)]
    pub(crate) const MINOR_RADIUS: usize = 105;
    /// Offset of `chart_major_radius` (`f64`, little-endian). Spec §9.
    pub(crate) const CHART_MAJOR_RADIUS: usize = 177;
}

/// Byte offsets for the `e5_extrusion_surface_tail` record.
///
/// Spec §9. Record length 80 B.
///
/// ```text
/// The tail follows the restricted references. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_extrusion_surface_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 80;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const DIRECTION: usize = 0;
    /// Offset of `one` (`f64`, little-endian). Spec §9.
    pub(crate) const ONE: usize = 40;
    /// Stated value of `one` (`f64`). Spec §9.
    pub(crate) const ONE_VALUE: f64 = 1.0;
    /// Offset of `zero` (`f64`, little-endian). Spec §9.
    pub(crate) const ZERO: usize = 48;
    /// Stated value of `zero` (`f64`). Spec §9.
    pub(crate) const ZERO_VALUE: f64 = 0.0;
}

/// Byte offsets for the `e5_ruled_surface_tail` record.
///
/// Spec §9. Record length 48 B.
///
/// ```text
/// The tail follows the channel lanes. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_ruled_surface_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 48;
}

/// Byte offsets for the `e5_revolution_surface_tail` record.
///
/// Spec §9. Record length 180 B.
///
/// ```text
/// The tail follows the restricted references. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_revolution_surface_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 180;
    /// Offset of `origin` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const ORIGIN: usize = 0;
    /// Offset of `frame_u` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_U: usize = 24;
    /// Offset of `frame_v` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const FRAME_V: usize = 48;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const AXIS: usize = 72;
    /// Offset of `angle_scale` (`f64`, little-endian). Spec §9.
    pub(crate) const ANGLE_SCALE: usize = 136;
    /// Offset of `ones` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const ONES: usize = 144;
    /// Offset of `zero` (`f64`, little-endian). Spec §9.
    pub(crate) const ZERO: usize = 160;
    /// Stated value of `zero` (`f64`). Spec §9.
    pub(crate) const ZERO_VALUE: f64 = 0.0;
}

/// Byte offsets for the `e5_offset_result_tail` record.
///
/// Spec §9. Record length 42 B.
///
/// ```text
/// The tail follows the restricted references. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_offset_result_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 42;
    /// Offset of `distance` (`f64`, little-endian). Spec §9.
    pub(crate) const DISTANCE: usize = 0;
    /// Offset of `kind` (`u16`, little-endian). Spec §9.
    pub(crate) const KIND: usize = 8;
}

/// Byte offsets for the `e5_offset_surface_tail` record.
///
/// Spec §9. Record length 40 B.
///
/// ```text
/// The tail follows the restricted reference. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_offset_surface_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 40;
    /// Offset of `distance` (`f64`, little-endian). Spec §9.
    pub(crate) const DISTANCE: usize = 0;
    /// Offset of `u_lo` (`f64`, little-endian). Spec §9.
    pub(crate) const U_LO: usize = 8;
    /// Offset of `v_lo` (`f64`, little-endian). Spec §9.
    pub(crate) const V_LO: usize = 16;
    /// Offset of `u_hi` (`f64`, little-endian). Spec §9.
    pub(crate) const U_HI: usize = 24;
    /// Offset of `v_hi` (`f64`, little-endian). Spec §9.
    pub(crate) const V_HI: usize = 32;
}

/// Byte offsets for the `e5_parallel_curve_tail` record.
///
/// Spec §9. Record length 68 B.
///
/// ```text
/// The tail follows the restricted reference. Its start is not a fixed payload offset.
/// ```
pub(crate) mod e5_parallel_curve_tail {
    /// Record length in bytes. Spec §9.
    pub(crate) const LEN: usize = 68;
    /// Offset of `source_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const SOURCE_RANGE: usize = 0;
    /// Offset of `word` (`u32`, little-endian). Spec §9.
    pub(crate) const WORD: usize = 16;
    /// Stated value of `word` (`u32`). Spec §9.
    pub(crate) const WORD_VALUE: u32 = 0x0000_0001;
    /// Offset of `offset` (`f64`, little-endian). Spec §9.
    pub(crate) const OFFSET: usize = 20;
    /// Offset of `normal` (`f64[3]`, little-endian). Spec §9.
    pub(crate) const NORMAL: usize = 28;
    /// Offset of `parameter_range` (`f64[2]`, little-endian). Spec §9.
    pub(crate) const PARAMETER_RANGE: usize = 52;
}

/// Byte offsets for the `b5_line_profile` record.
///
/// Spec §6.7. Record length 73 B.
pub(crate) mod b5_line_profile {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 73;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const POINT: usize = 1;
    /// Offset of `direction` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION: usize = 25;
    /// Offset of `one` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ONE: usize = 49;
    /// Offset of `parameter_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const PARAMETER_RANGE: usize = 57;
}

/// Byte offsets for the `b5_arc_profile` record.
///
/// Spec §6.7. Record length 113 B.
pub(crate) mod b5_arc_profile {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 113;
    /// Offset of `center` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const CENTER: usize = 1;
    /// Offset of `direction_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_X: usize = 25;
    /// Offset of `direction_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const DIRECTION_Y: usize = 49;
    /// Offset of `radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const RADIUS: usize = 73;
    /// Offset of `parameter_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const PARAMETER_RANGE: usize = 81;
    /// Offset of `one` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ONE: usize = 97;
    /// Offset of `chart_origin` (`f64`, little-endian). Spec §6.7.
    pub(crate) const CHART_ORIGIN: usize = 105;
}

/// Byte offsets for the `b5_surface_copy_tail` record.
///
/// Spec §6.7. Record length 132 B.
///
/// ```text
/// The tail starts after the variable-width base reference.
/// ```
pub(crate) mod b5_surface_copy_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 132;
    /// Offset of `bounds` (`f64[4]`, little-endian). Spec §6.7.
    pub(crate) const BOUNDS: usize = 0;
    /// Offset of `ordinals` (`u8[4]`). Spec §6.7.
    pub(crate) const ORDINALS: usize = 32;
    /// Offset of `image_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const IMAGE_X: usize = 36;
    /// Offset of `image_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const IMAGE_Y: usize = 60;
    /// Offset of `image_z` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const IMAGE_Z: usize = 84;
    /// Offset of `translation` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const TRANSLATION: usize = 108;
}

/// Byte offsets for the `b5_ellipse_pcurve_tail` record.
///
/// Spec §6.7. Record length 74 B.
///
/// ```text
/// The tail starts after the variable-width support reference.
/// ```
pub(crate) mod b5_ellipse_pcurve_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 74;
    /// Offset of `center` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const CENTER: usize = 0;
    /// Offset of `controls` (`bytes[2]`). Spec §6.7.
    pub(crate) const CONTROLS: usize = 16;
    /// Offset of `semi_axes` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const SEMI_AXES: usize = 18;
    /// Offset of `rotation` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ROTATION: usize = 34;
    /// Offset of `stations` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const STATIONS: usize = 42;
    /// Offset of `orientation` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ORIENTATION: usize = 58;
    /// Offset of `period_origin` (`f64`, little-endian). Spec §6.7.
    pub(crate) const PERIOD_ORIGIN: usize = 66;
}

/// Byte offsets for the `b5_wide_fillet_tail` record.
///
/// Spec §6.7. Record length 28 B.
///
/// ```text
/// The tail starts after the five variable-width references.
/// ```
pub(crate) mod b5_wide_fillet_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 28;
    /// Offset of `result` (`u16`, little-endian). Spec §6.7.
    pub(crate) const RESULT: usize = 0;
    /// Offset of `literal` (`u16`, little-endian). Spec §6.7.
    pub(crate) const LITERAL: usize = 2;
    /// Offset of `radius` (`f64`, little-endian). Spec §6.7.
    pub(crate) const RADIUS: usize = 4;
    /// Offset of `support0_side` (`u16`, little-endian). Spec §6.7.
    pub(crate) const SUPPORT0_SIDE: usize = 12;
    /// Offset of `support1_side` (`u16`, little-endian). Spec §6.7.
    pub(crate) const SUPPORT1_SIDE: usize = 14;
    /// Offset of `zero` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ZERO: usize = 16;
    /// Offset of `contact_order` (`u16`, little-endian). Spec §6.7.
    pub(crate) const CONTACT_ORDER: usize = 24;
    /// Offset of `closure` (`u16`, little-endian). Spec §6.7.
    pub(crate) const CLOSURE: usize = 26;
}

/// Byte offsets for the `b5_great_circle_pcurve_tail` record.
///
/// Spec §6.7. Record length 99 B.
pub(crate) mod b5_great_circle_pcurve_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 99;
    /// Offset of `affine_tag` (`bytes[2]`). Spec §6.7.
    pub(crate) const AFFINE_TAG: usize = 32;
    /// Stated value of `affine_tag` (`bytes[2]`). Spec §6.7.
    pub(crate) const AFFINE_TAG_VALUE: [u8; 2] = [0x05, 0x81];
    /// Offset of `circle_tag` (`bytes[1]`). Spec §6.7.
    pub(crate) const CIRCLE_TAG: usize = 58;
    /// Stated value of `circle_tag` (`bytes[1]`). Spec §6.7.
    pub(crate) const CIRCLE_TAG_VALUE: [u8; 1] = [0x1d];
}

/// Byte offsets for the `b5_reflected_great_circle_pcurve_tail` record.
///
/// Spec §6.7. Record length 218 B.
pub(crate) mod b5_reflected_great_circle_pcurve_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 218;
    /// Offset of `u_selector_tag` (`bytes[2]`). Spec §6.7.
    pub(crate) const U_SELECTOR_TAG: usize = 32;
    /// Stated value of `u_selector_tag` (`bytes[2]`). Spec §6.7.
    pub(crate) const U_SELECTOR_TAG_VALUE: [u8; 2] = [0x11, 0x82];
    /// Offset of `u_expression` (`bytes[67]`). Spec §6.7.
    pub(crate) const U_EXPRESSION: usize = 58;
    /// Offset of `v_selector_tag` (`bytes[2]`). Spec §6.7.
    pub(crate) const V_SELECTOR_TAG: usize = 125;
    /// Offset of `v_expression` (`bytes[67]`). Spec §6.7.
    pub(crate) const V_EXPRESSION: usize = 151;
}

/// Byte offsets for the `b5_revolution_carrier_tail` record.
///
/// Spec §6.7. Record length 171 B.
pub(crate) mod b5_revolution_carrier_tail {
    /// Record length in bytes. Spec §6.7.
    pub(crate) const LEN: usize = 171;
    /// Offset of `reference_x` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const REFERENCE_X: usize = 24;
    /// Offset of `reference_y` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const REFERENCE_Y: usize = 48;
    /// Offset of `axis` (`f64[3]`, little-endian). Spec §6.7.
    pub(crate) const AXIS: usize = 72;
    /// Offset of `angular_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_RANGE: usize = 96;
    /// Offset of `profile_range` (`f64[2]`, little-endian). Spec §6.7.
    pub(crate) const PROFILE_RANGE: usize = 112;
    /// Offset of `controls` (`bytes[2]`). Spec §6.7.
    pub(crate) const CONTROLS: usize = 128;
    /// Offset of `angular_scale` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ANGULAR_SCALE: usize = 130;
    /// Offset of `one0` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ONE0: usize = 138;
    /// Offset of `one1` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ONE1: usize = 146;
    /// Offset of `zero` (`f64`, little-endian). Spec §6.7.
    pub(crate) const ZERO: usize = 154;
    /// Offset of `terminal` (`u8`). Spec §6.7.
    pub(crate) const TERMINAL: usize = 162;
}

/// Byte offsets for the `container_property_header` record.
///
/// Spec §3.1. Record length 12 B.
pub(crate) mod container_property_header {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 12;
    /// Offset of `total_size` (`u32`, big-endian). Spec §3.1.
    pub(crate) const TOTAL_SIZE: usize = 0;
    /// Offset of `count` (`u32`, big-endian). Spec §3.1.
    pub(crate) const COUNT: usize = 8;
}

/// Byte offsets for the `container_property_record` record.
///
/// Spec §3.1. Record length 14 B.
pub(crate) mod container_property_record {
    /// Record length in bytes. Spec §3.1.
    pub(crate) const LEN: usize = 14;
    /// Offset of `size` (`u32`, big-endian). Spec §3.1.
    pub(crate) const SIZE: usize = 0;
    /// Offset of `value_type` (`u16`, big-endian). Spec §3.1.
    pub(crate) const VALUE_TYPE: usize = 8;
    /// Offset of `value_bytes` (`u32`, big-endian). Spec §3.1.
    pub(crate) const VALUE_BYTES: usize = 10;
}

/// Byte offsets for the `surface_weight_row_prefix` record.
///
/// Spec §6.1. Record length 3 B.
pub(crate) mod surface_weight_row_prefix {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 3;
    /// Offset of `command` (`u8`). Spec §6.1.
    pub(crate) const COMMAND: usize = 0;
    /// Offset of `mirror` (`u16`, little-endian). Spec §6.1.
    pub(crate) const MIRROR: usize = 1;
}

/// Byte offsets for the `surface_weight_repeat_row_prefix` record.
///
/// Spec §6.1. Record length 5 B.
pub(crate) mod surface_weight_repeat_row_prefix {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 5;
    /// Stated value of `command` (`u8`). Spec §6.1.
    pub(crate) const COMMAND_VALUE: u8 = 5;
    /// Offset of `leading_repeats` (`u16`, little-endian). Spec §6.1.
    pub(crate) const LEADING_REPEATS: usize = 3;
}

/// Byte offsets for the `surface_weight_symmetric_03_prefix` record.
///
/// Spec §6.1. Record length 3 B.
pub(crate) mod surface_weight_symmetric_03_prefix {
    /// Stated value of `command` (`u8`). Spec §6.1.
    pub(crate) const COMMAND_VALUE: u8 = 1;
    /// Stated value of `control` (`u16`). Spec §6.1.
    pub(crate) const CONTROL_VALUE: u16 = 0x0003;
}

/// Byte offsets for the `surface_weight_symmetric_07_prefix` record.
///
/// Spec §6.1. Record length 3 B.
pub(crate) mod surface_weight_symmetric_07_prefix {
    /// Stated value of `control` (`u16`). Spec §6.1.
    pub(crate) const CONTROL_VALUE: u16 = 0x0007;
}

/// Byte offsets for the `consolidated_vertex_wide_roster` record.
///
/// Spec §6.4. Record length 5 B.
pub(crate) mod consolidated_vertex_wide_roster {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 5;
    /// Offset of `marker` (`u8`). Spec §6.4.
    pub(crate) const MARKER: usize = 0;
    /// Stated value of `marker` (`u8`). Spec §6.4.
    pub(crate) const MARKER_VALUE: u8 = 14;
    /// Offset of `ordinal` (`u24`, little-endian). Spec §6.4.
    pub(crate) const ORDINAL: usize = 1;
    /// Offset of `terminal` (`u8`). Spec §6.4.
    pub(crate) const TERMINAL: usize = 4;
    /// Stated value of `terminal` (`u8`). Spec §6.4.
    pub(crate) const TERMINAL_VALUE: u8 = 0;
}

/// Byte offsets for the `sheet_plane_explicit_v_a0_payload` record.
///
/// Spec §6.4. Record length 82 B.
pub(crate) mod sheet_plane_explicit_v_a0_payload {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 82;
}

/// Byte offsets for the `sphere_pcurve_coordinate_selector` record.
///
/// Spec §6.7. Record length 27 B.
pub(crate) mod sphere_pcurve_coordinate_selector {
    /// Stated value of `tag` (`bytes[3]`). Spec §6.7.
    pub(crate) const TAG_VALUE: [u8; 3] = [0x41, 0x11, 0x82];
}

/// Byte offsets for the `owned_pcurve_wide_channel_header` record.
///
/// Spec §6.3. Record length 3 B.
pub(crate) mod owned_pcurve_wide_channel_header {
    /// Record length in bytes. Spec §6.3.
    pub(crate) const LEN: usize = 3;
    /// Stated value of `marker` (`u8`). Spec §6.3.
    pub(crate) const MARKER_VALUE: u8 = 20;
    /// Offset of `site_count` (`u16`, little-endian). Spec §6.3.
    pub(crate) const SITE_COUNT: usize = 1;
}

/// Byte offsets for the `mds_bagrep_header` record.
///
/// Spec §3.6. Record length 42 B.
///
/// ```text
/// `BagRep` (`0x62`) header starting at the `04 FD FF` or `04 FF FF` marker. The generated marker value is the primary `04 FD FF` form.
/// ```
pub(crate) mod mds_bagrep_header {
    /// Record length in bytes. Spec §3.6.
    pub(crate) const LEN: usize = 42;
    /// Stated value of `marker` (`bytes[3]`). Spec §3.6.
    pub(crate) const MARKER_VALUE: [u8; 3] = [0x04, 0xfd, 0xff];
    /// Offset of `has_sphere` (`u32`, big-endian). Spec §3.6.
    pub(crate) const HAS_SPHERE: usize = 3;
    /// Offset of `entity_id` (`u32`, little-endian). Spec §3.6.
    pub(crate) const ENTITY_ID: usize = 28;
    /// Offset of `kind` (`bytes[2]`). Spec §3.6.
    pub(crate) const KIND: usize = 32;
    /// Offset of `vis_byte` (`u8`). Spec §3.6.
    pub(crate) const VIS_BYTE: usize = 34;
    /// Offset of `child_count` (`u32`, little-endian). Spec §3.6.
    pub(crate) const CHILD_COUNT: usize = 38;
}

/// Byte offsets for the `mds_rep_allocation_header` record.
///
/// Spec §3.6. Record length 32 B.
///
/// ```text
/// `3DRep` (`0x95`) and auxiliary (`0x64`/`0x78`) allocation-end header starting at `04 FD FF`.
/// ```
pub(crate) mod mds_rep_allocation_header {
    /// Record length in bytes. Spec §3.6.
    pub(crate) const LEN: usize = 32;
    /// Stated value of `marker` (`bytes[3]`). Spec §3.6.
    pub(crate) const MARKER_VALUE: [u8; 3] = [0x04, 0xfd, 0xff];
    /// Offset of `has_sphere` (`u32`, big-endian). Spec §3.6.
    pub(crate) const HAS_SPHERE: usize = 3;
    /// Offset of `cgm_allocation_end` (`u32`, little-endian). Spec §3.6.
    pub(crate) const CGM_ALLOCATION_END: usize = 28;
}

/// Byte offsets for the `mds_point_symbol` record.
///
/// Spec §3.6. Record length 58 B.
///
/// ```text
/// Symbol of a point, from the marker of its allocation-end header.
/// ```
pub(crate) mod mds_point_symbol {
    /// Offset of `kind` (`bytes[6]`). Spec §3.6.
    pub(crate) const KIND: usize = 32;
    /// Stated value of `kind` (`bytes[6]`). Spec §3.6.
    pub(crate) const KIND_VALUE: [u8; 6] = [0xff, 0xff, 0x02, 0x00, 0x01, 0x54];
    /// Offset of `position` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const POSITION: usize = 46;
}

/// Byte offsets for the `mds_plane_symbol` record.
///
/// Spec §3.6. Record length 84 B.
///
/// ```text
/// Symbol of a plane, from the marker of its allocation-end header.
/// ```
pub(crate) mod mds_plane_symbol {
    /// Offset of `kind` (`bytes[6]`). Spec §3.6.
    pub(crate) const KIND: usize = 32;
    /// Stated value of `kind` (`bytes[6]`). Spec §3.6.
    pub(crate) const KIND_VALUE: [u8; 6] = [0xff, 0xff, 0x02, 0x00, 0x01, 0x56];
    /// Offset of `center` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const CENTER: usize = 44;
    /// Offset of `first_diagonal` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const FIRST_DIAGONAL: usize = 56;
    /// Offset of `second_diagonal` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const SECOND_DIAGONAL: usize = 68;
}

/// Byte offsets for the `mds_line_symbol` record.
///
/// Spec §3.6. Record length 83 B.
///
/// ```text
/// Drawing of a line, from the marker of its allocation-end header.
/// ```
pub(crate) mod mds_line_symbol {
    /// Offset of `mark` (`bytes[4]`). Spec §3.6.
    pub(crate) const MARK: usize = 32;
    /// Stated value of `mark` (`bytes[4]`). Spec §3.6.
    pub(crate) const MARK_VALUE: [u8; 4] = [0xff, 0xff, 0x02, 0x00];
    /// Offset of `ends_mark` (`bytes[4]`). Spec §3.6.
    pub(crate) const ENDS_MARK: usize = 55;
    /// Stated value of `ends_mark` (`bytes[4]`). Spec §3.6.
    pub(crate) const ENDS_MARK_VALUE: [u8; 4] = [0x33, 0x36, 0x02, 0x01];
    /// Offset of `start` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const START: usize = 59;
    /// Offset of `end` (`f32[3]`, little-endian). Spec §3.6.
    pub(crate) const END: usize = 71;
}

/// Byte offsets for the `compact_definition_prefix_header` record.
///
/// Spec §7.3.2. Record length 2 B.
///
/// ```text
/// First two bytes of a compact `7C06` definition prefix before the class and second field tokens.
/// ```
pub(crate) mod compact_definition_prefix_header {
    /// Record length in bytes. Spec §7.3.2.
    pub(crate) const LEN: usize = 2;
    /// Offset of `flags` (`u8`). Spec §7.3.2.
    pub(crate) const FLAGS: usize = 1;
}

/// Byte offsets for the `b2_unbounded_bitmask_plane_header` record.
///
/// Spec §6.5. Record length 3 B.
///
/// ```text
/// Three-byte header of an unbounded `b2 03 27` bitmask plane payload.
/// ```
pub(crate) mod b2_unbounded_bitmask_plane_header {
    /// Stated value of `layout` (`u8`). Spec §6.5.
    pub(crate) const LAYOUT_VALUE: u8 = 8;
}

/// Byte offsets for the `b2_axis_mask_cylinder_header` record.
///
/// Spec §5.11. Record length 25 B.
///
/// ```text
/// Fixed 25-byte prefix of a consolidated `b2 03 28` axis-mask cylinder before variable radial components.
/// ```
pub(crate) mod b2_axis_mask_cylinder_header {
    /// Record length in bytes. Spec §5.11.
    pub(crate) const LEN: usize = 25;
    /// Offset of `zero_mask` (`u8`). Spec §5.11.
    pub(crate) const ZERO_MASK: usize = 24;
}

/// Byte offsets for the `connector_proxy_point` record.
///
/// Spec §3.7.8. Record length 38 B.
///
/// ```text
/// The record is the last part of the inline body of a proxy. Other bytes can follow the terminator. The opening `A5 01 00 00 00` uses the same layout with big-endian coordinates.
/// ```
pub(crate) mod connector_proxy_point {
    /// Stated value of `opening` (`bytes[5]`). Spec §3.7.8.
    pub(crate) const OPENING_VALUE: [u8; 5] = [0xa5, 0x0d, 0x00, 0x00, 0x00];
    /// Offset of `side` (`i32`, little-endian). Spec §3.7.8.
    pub(crate) const SIDE: usize = 5;
    /// Offset of `point` (`f64[3]`, little-endian). Spec §3.7.8.
    pub(crate) const POINT: usize = 9;
    /// Offset of `terminator` (`u8`). Spec §3.7.8.
    pub(crate) const TERMINATOR: usize = 37;
}

/// Byte offsets for the `connector_geometry_row_header` record.
///
/// Spec §3.7.8. Record length 26 B.
///
/// ```text
/// The cell count, the cells, and the carrier name follow the header.
/// ```
pub(crate) mod connector_geometry_row_header {
    /// Record length in bytes. Spec §3.7.8.
    pub(crate) const LEN: usize = 26;
    /// Stated value of `opening` (`bytes[2]`). Spec §3.7.8.
    pub(crate) const OPENING_VALUE: [u8; 2] = [0x02, 0x00];
    /// Offset of `body_length` (`u32`, little-endian). Spec §3.7.8.
    pub(crate) const BODY_LENGTH: usize = 6;
    /// Offset of `body` (`bytes[1]`). Spec §3.7.8.
    pub(crate) const BODY: usize = 10;
    /// Stated value of `body` (`bytes[1]`). Spec §3.7.8.
    pub(crate) const BODY_VALUE: [u8; 1] = [0x00];
    /// Offset of `proxy_marker` (`bytes[2]`). Spec §3.7.8.
    pub(crate) const PROXY_MARKER: usize = 19;
    /// Stated value of `proxy_marker` (`bytes[2]`). Spec §3.7.8.
    pub(crate) const PROXY_MARKER_VALUE: [u8; 2] = [0x04, 0x00];
    /// Offset of `proxy` (`u32`, little-endian). Spec §3.7.8.
    pub(crate) const PROXY: usize = 21;
    /// Offset of `cell_list` (`bytes[1]`). Spec §3.7.8.
    pub(crate) const CELL_LIST: usize = 25;
    /// Stated value of `cell_list` (`bytes[1]`). Spec §3.7.8.
    pub(crate) const CELL_LIST_VALUE: [u8; 1] = [0x01];
}

/// Byte offsets for the `stored_identity_header` record.
///
/// Spec §7.3.4. Record length 24 B.
///
/// ```text
/// The `E5 <length:u32le>` prefix is not part of this record. The bytes of the first name follow it.
/// ```
pub(crate) mod stored_identity_header {
    /// Stated value of `opening` (`bytes[2]`). Spec §7.3.4.
    pub(crate) const OPENING_VALUE: [u8; 2] = [0x11, 0x03];
    /// Offset of `document` (`bytes[16]`). Spec §7.3.4.
    pub(crate) const DOCUMENT: usize = 2;
    /// Offset of `names_length` (`u32`, little-endian). Spec §7.3.4.
    pub(crate) const NAMES_LENGTH: usize = 18;
    /// Offset of `name_length` (`u16`, little-endian). Spec §7.3.4.
    pub(crate) const NAME_LENGTH: usize = 22;
}

/// Byte offsets for the `stored_identity_time` record.
///
/// Spec §7.3.4. Record length 16 B.
pub(crate) mod stored_identity_time {
    /// Record length in bytes. Spec §7.3.4.
    pub(crate) const LEN: usize = 16;
    /// Stated value of `opening` (`bytes[12]`). Spec §7.3.4.
    pub(crate) const OPENING_VALUE: [u8; 12] = [
        0x0c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x04,
    ];
    /// Offset of `time` (`u32`, little-endian). Spec §7.3.4.
    pub(crate) const TIME: usize = 12;
}

/// Byte offsets for the `stored_identity_prefixed_name` record.
///
/// Spec §7.3.4. Record length 18 B.
///
/// ```text
/// The record is the name of a stored identity (section 7.3.4).
/// ```
pub(crate) mod stored_identity_prefixed_name {
    /// Record length in bytes. Spec §7.3.4.
    pub(crate) const LEN: usize = 18;
    /// Stated value of `opening` (`bytes[2]`). Spec §7.3.4.
    pub(crate) const OPENING_VALUE: [u8; 2] = [0x02, 0x10];
    /// Offset of `prefix` (`bytes[12]`). Spec §7.3.4.
    pub(crate) const PREFIX: usize = 2;
    /// Offset of `number` (`u32`, big-endian). Spec §7.3.4.
    pub(crate) const NUMBER: usize = 14;
}

/// Byte offsets for the `naming_report_row` record.
///
/// Spec §7.7. Record length 10 B.
///
/// ```text
/// The body follows the row opening and has the stored length.
/// ```
pub(crate) mod naming_report_row {
    /// Record length in bytes. Spec §7.7.
    pub(crate) const LEN: usize = 10;
    /// Offset of `kind` (`u16`, little-endian). Spec §7.7.
    pub(crate) const KIND: usize = 0;
    /// Offset of `id` (`u32`, little-endian). Spec §7.7.
    pub(crate) const ID: usize = 2;
    /// Offset of `body_length` (`u32`, little-endian). Spec §7.7.
    pub(crate) const BODY_LENGTH: usize = 6;
}

/// Byte offsets for the `naming_report_result_body` record.
///
/// Spec §7.7. Record length 15 B.
///
/// ```text
/// The flag, the member count, and the members follow. Sections 3.7.8 and 7.7 describe the same row for different results.
/// ```
pub(crate) mod naming_report_result_body {
    /// Record length in bytes. Spec §7.7.
    pub(crate) const LEN: usize = 15;
    /// Offset of `entity_kind` (`u16`, little-endian). Spec §7.7.
    pub(crate) const ENTITY_KIND: usize = 9;
    /// Offset of `entity` (`u32`, little-endian). Spec §7.7.
    pub(crate) const ENTITY: usize = 11;
}
