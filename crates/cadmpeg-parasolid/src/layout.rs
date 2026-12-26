// SPDX-License-Identifier: Apache-2.0
//! Byte-offset and value constants generated from `docs/layouts/parasolid.toml`.
//!
//! Do not edit by hand. Regenerate with:
//! `UPDATE_LAYOUT_CODE=1 cargo test -p cadmpeg-layout-tables`.

/// Byte offsets for the `analytic_common_header` record.
///
/// Spec §5.1. Record length 19 B.
///
/// ```text
/// Record-relative, after shifts. Each extended reference in the five-reference common header shifts the analytic payload and record end by two bytes, and the shifts accumulate.
/// ```
pub(crate) mod analytic_common_header {
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `face_node` record.
///
/// Spec §5.1. Record length 39 B.
///
/// ```text
/// Record-relative, after shifts. Unannotated fields are two-byte XMT references. FACE `tolerance` decodes as the sentinel `-3.14158e13` when unset. Any fixed record may place an envelope escape byte `ff` between its type and XMT fields, shifting every logical payload offset by one.
/// ```
pub(crate) mod face_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 39;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `edge_node` record.
///
/// Spec §5.1. Record length 32 B.
pub(crate) mod edge_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 32;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `fin_node` record.
///
/// Spec §5.1. Record length 23 B.
///
/// ```text
/// FIN has no `node_id`, so its field block starts at +4 rather than +8.
/// ```
pub(crate) mod fin_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 23;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 4;
}

/// Byte offsets for the `vertex_node` record.
///
/// Spec §5.1. Record length 28 B.
pub(crate) mod vertex_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 28;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `loop_node` record.
///
/// Spec §5.1. Record length 16 B.
pub(crate) mod loop_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 16;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `shell_node` record.
///
/// Spec §5.1. Record length 24 B.
pub(crate) mod shell_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 24;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `point_node` record.
///
/// Spec §5.1. Record length 40 B.
pub(crate) mod point_node {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 40;
    /// Offset of `attributes` (`xmt_ref`). Spec §5.1.
    pub(crate) const ATTRIBUTES: usize = 8;
}

/// Byte offsets for the `line_payload` record.
///
/// Spec §6.1. Record length 67 B.
///
/// ```text
/// Payload offsets are relative to the record's type tag, after the common header (§5.1). Each point or vector is three f64 BE. The 67-byte total is the §4.1 fixed record length for type 30.
/// ```
pub(crate) mod line_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 67;
}

/// Byte offsets for the `circle_payload` record.
///
/// Spec §6.1. Record length 99 B.
pub(crate) mod circle_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 99;
}

/// Byte offsets for the `ellipse_payload` record.
///
/// Spec §6.1. Record length 107 B.
pub(crate) mod ellipse_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 107;
}

/// Byte offsets for the `plane_payload` record.
///
/// Spec §6.1. Record length 91 B.
pub(crate) mod plane_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 91;
}

/// Byte offsets for the `cylinder_payload` record.
///
/// Spec §6.1. Record length 99 B.
pub(crate) mod cylinder_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 99;
}

/// Byte offsets for the `cone_payload` record.
///
/// Spec §6.1. Record length 115 B.
pub(crate) mod cone_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 115;
}

/// Byte offsets for the `sphere_payload` record.
///
/// Spec §6.1. Record length 99 B.
///
/// ```text
/// Note the slot order: the radius sits between the centre and the axis.
/// ```
pub(crate) mod sphere_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 99;
}

/// Byte offsets for the `torus_payload` record.
///
/// Spec §6.1. Record length 107 B.
pub(crate) mod torus_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 107;
}

/// Byte offsets for the `swept_surf_payload` record.
///
/// Spec §6.1. Record length 53 B.
///
/// ```text
/// The compact partition record ends after `scale`, closing the §4.1 length of 53.
/// ```
pub(crate) mod swept_surf_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 53;
}

/// Byte offsets for the `spun_surf_payload` record.
///
/// Spec §6.1. Record length 165 B.
///
/// ```text
/// The compact partition record ends after `scale`, closing the §4.1 length of 165.
/// ```
pub(crate) mod spun_surf_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 165;
}

/// Byte offsets for the `offset_surf_payload` record.
///
/// Spec §6.1. Record length 31 B.
///
/// ```text
/// The compact partition record ends after `offset_distance`, closing the §4.1 length of 31. The status-framed deltas form continues with one finite `state_scalar:f64 BE` outside this extent.
/// ```
pub(crate) mod offset_surf_payload {
    /// Record length in bytes. Spec §6.1.
    pub(crate) const LEN: usize = 31;
}

/// Byte offsets for the `trimmed_curve_payload` record.
///
/// Spec §6.4. Record length 85 B.
///
/// ```text
/// A large-index basis-curve reference shifts every later field by two bytes.
/// ```
pub(crate) mod trimmed_curve_payload {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 85;
}

/// Byte offsets for the `sp_curve_payload` record.
///
/// Spec §6.4. Record length 33 B.
pub(crate) mod sp_curve_payload {
    /// Record length in bytes. Spec §6.4.
    pub(crate) const LEN: usize = 33;
}

/// Byte offsets for the `intersection_type_38` record.
///
/// Spec §6.3. Record length 31 B.
///
/// ```text
/// The record is 31 bytes with the appended `intersection_data` reference, as §4.1 gives, and 29 bytes without it.
/// ```
pub(crate) mod intersection_type_38 {
    /// Record length in bytes. Spec §6.3.
    pub(crate) const LEN: usize = 31;
}

/// Byte offsets for the `chart_s_preamble` record.
///
/// Spec §6.3. Record length 52 B.
///
/// ```text
/// Offsets are relative to `pre`, the end of the `count` and `xmt` fields. The Hvec block always starts at `pre+52`. Field offsets are derived by laying the spec's ordered field list out from `pre`; the stated `pre+52` block start confirms the arithmetic.
/// ```
pub(crate) mod chart_s_preamble {
    /// Record length in bytes. Spec §6.3.
    pub(crate) const LEN: usize = 52;
}

/// Byte offsets for the `nurbs_surface_descriptor_prefix` record.
///
/// Spec §6.2. Record length 34 B.
///
/// ```text
/// Offsets are relative to the type tag after the optional envelope and large-index shift. The prefix ends after the vertex dimension; the later reference layout is variable-width.
/// ```
pub(crate) mod nurbs_surface_descriptor_prefix {
    /// Offset of `u_periodic` (`u8`). Spec §6.2.
    pub(crate) const U_PERIODIC: usize = 4;
    /// Offset of `v_periodic` (`u8`). Spec §6.2.
    pub(crate) const V_PERIODIC: usize = 5;
    /// Offset of `u_degree` (`u16`, big-endian). Spec §6.2.
    pub(crate) const U_DEGREE: usize = 6;
    /// Offset of `v_degree` (`u16`, big-endian). Spec §6.2.
    pub(crate) const V_DEGREE: usize = 8;
    /// Offset of `u_pole_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const U_POLE_COUNT: usize = 10;
    /// Offset of `v_pole_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const V_POLE_COUNT: usize = 14;
    /// Offset of `u_knot_type` (`u8`). Spec §6.2.
    pub(crate) const U_KNOT_TYPE: usize = 18;
    /// Offset of `v_knot_type` (`u8`). Spec §6.2.
    pub(crate) const V_KNOT_TYPE: usize = 19;
    /// Offset of `u_distinct_knot_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const U_DISTINCT_KNOT_COUNT: usize = 20;
    /// Offset of `v_distinct_knot_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const V_DISTINCT_KNOT_COUNT: usize = 24;
    /// Offset of `rational` (`u8`). Spec §6.2.
    pub(crate) const RATIONAL: usize = 28;
    /// Offset of `dimension` (`u16`, big-endian). Spec §6.2.
    pub(crate) const DIMENSION: usize = 32;
}

/// Byte offsets for the `nurbs_curve_descriptor_prefix` record.
///
/// Spec §6.2. Record length 21 B.
///
/// ```text
/// Offsets are relative to the type tag after the optional envelope and large-index shift. The reference lane begins at +21 or +23 depending on the selected descriptor framing.
/// ```
pub(crate) mod nurbs_curve_descriptor_prefix {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 21;
    /// Offset of `degree` (`u16`, big-endian). Spec §6.2.
    pub(crate) const DEGREE: usize = 4;
    /// Offset of `pole_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const POLE_COUNT: usize = 6;
    /// Offset of `dimension` (`u16`, big-endian). Spec §6.2.
    pub(crate) const DIMENSION: usize = 10;
    /// Offset of `distinct_knot_count` (`u32`, big-endian). Spec §6.2.
    pub(crate) const DISTINCT_KNOT_COUNT: usize = 12;
    /// Offset of `knot_type` (`u8`). Spec §6.2.
    pub(crate) const KNOT_TYPE: usize = 16;
    /// Offset of `periodic` (`u8`). Spec §6.2.
    pub(crate) const PERIODIC: usize = 17;
}

/// Byte offsets for the `b_curve_short` record.
///
/// Spec §6.2. Record length 21 B.
///
/// ```text
/// Offsets are relative to the byte after the two-byte type tag, with short XMT references and no envelope escape.
/// ```
pub(crate) mod b_curve_short {
    /// Record length in bytes. Spec §6.2.
    pub(crate) const LEN: usize = 21;
    /// Offset of `attributes` (`xmt_ref`). Spec §6.2.
    pub(crate) const ATTRIBUTES: usize = 6;
    /// Offset of `sense` (`u8`). Spec §6.2.
    pub(crate) const SENSE: usize = 16;
    /// Offset of `nurbs` (`xmt_ref`). Spec §6.2.
    pub(crate) const NURBS: usize = 17;
}

/// Byte offsets for the `bspline_vertices_header` record.
///
/// Spec §6.7. Record length 6 B.
///
/// ```text
/// Offsets are relative to the byte after the type tag and the optional envelope escape, with a short XMT. The values start at +6.
/// ```
pub(crate) mod bspline_vertices_header {
    /// Offset of `count` (`u32`, big-endian). Spec §6.7.
    pub(crate) const COUNT: usize = 0;
    /// Offset of `xmt` (`xmt_ref`). Spec §6.7.
    pub(crate) const XMT: usize = 4;
}

/// Byte offsets for the `face_bare` record.
///
/// Spec §5.1. Record length 37 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod face_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 37;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `attributes_head` (`u16`, big-endian). Spec §5.1.
    pub(crate) const ATTRIBUTES_HEAD: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 8;
    /// Offset of `refs` (`u16[5]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 16;
    /// Offset of `sense` (`u8`). Spec §5.1.
    pub(crate) const SENSE: usize = 26;
    /// Offset of `surface_front_refs` (`u16[5]`, big-endian). Spec §5.1.
    pub(crate) const SURFACE_FRONT_REFS: usize = 27;
}

/// Byte offsets for the `face_tripled` record.
///
/// Spec §5.1. Record length 48 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod face_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 48;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `attributes_head` (`bytes[3]`). Spec §5.1.
    pub(crate) const ATTRIBUTES_HEAD: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 9;
    /// Offset of `refs` (`bytes[15]`). Spec §5.1.
    pub(crate) const REFS: usize = 17;
    /// Offset of `sense` (`u8`). Spec §5.1.
    pub(crate) const SENSE: usize = 32;
    /// Offset of `surface_front_refs` (`bytes[15]`). Spec §5.1.
    pub(crate) const SURFACE_FRONT_REFS: usize = 33;
}

/// Byte offsets for the `loop_bare` record.
///
/// Spec §5.1. Record length 14 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod loop_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 14;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`u16[4]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 6;
}

/// Byte offsets for the `loop_tripled` record.
///
/// Spec §5.1. Record length 18 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod loop_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 18;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`bytes[12]`). Spec §5.1.
    pub(crate) const REFS: usize = 6;
}

/// Byte offsets for the `edge_bare` record.
///
/// Spec §5.1. Record length 30 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod edge_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `attributes_head` (`u16`, big-endian). Spec §5.1.
    pub(crate) const ATTRIBUTES_HEAD: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 8;
    /// Offset of `refs` (`u16[7]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 16;
}

/// Byte offsets for the `edge_tripled` record.
///
/// Spec §5.1. Record length 38 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod edge_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `attributes_head` (`bytes[3]`). Spec §5.1.
    pub(crate) const ATTRIBUTES_HEAD: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 9;
    /// Offset of `refs` (`bytes[21]`). Spec §5.1.
    pub(crate) const REFS: usize = 17;
}

/// Byte offsets for the `fin_bare` record.
///
/// Spec §5.1. Record length 21 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod fin_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 21;
    /// Offset of `refs` (`u16[9]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 2;
    /// Offset of `sense` (`u8`). Spec §5.1.
    pub(crate) const SENSE: usize = 20;
}

/// Byte offsets for the `fin_tripled` record.
///
/// Spec §5.1. Record length 30 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod fin_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 30;
    /// Offset of `refs` (`bytes[27]`). Spec §5.1.
    pub(crate) const REFS: usize = 2;
    /// Offset of `sense` (`u8`). Spec §5.1.
    pub(crate) const SENSE: usize = 29;
}

/// Byte offsets for the `vertex_bare` record.
///
/// Spec §5.1. Record length 26 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod vertex_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 26;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`u16[5]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 16;
    /// Offset of `owner` (`u16`, big-endian). Spec §5.1.
    pub(crate) const OWNER: usize = 24;
}

/// Byte offsets for the `vertex_tripled` record.
///
/// Spec §5.1. Record length 32 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod vertex_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 32;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`bytes[15]`). Spec §5.1.
    pub(crate) const REFS: usize = 6;
    /// Offset of `tolerance` (`f64`, big-endian). Spec §5.1.
    pub(crate) const TOLERANCE: usize = 21;
    /// Offset of `owner` (`bytes[3]`). Spec §5.1.
    pub(crate) const OWNER: usize = 29;
}

/// Byte offsets for the `point_bare` record.
///
/// Spec §5.1. Record length 38 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod point_bare {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 38;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`u16[4]`, big-endian). Spec §5.1.
    pub(crate) const REFS: usize = 6;
    /// Offset of `xyz` (`f64[3]`, big-endian). Spec §5.1.
    pub(crate) const XYZ: usize = 14;
}

/// Byte offsets for the `point_tripled` record.
///
/// Spec §5.1. Record length 42 B.
///
/// ```text
/// Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.
/// ```
pub(crate) mod point_tripled {
    /// Record length in bytes. Spec §5.1.
    pub(crate) const LEN: usize = 42;
    /// Offset of `node_id` (`u32`, big-endian). Spec §5.1.
    pub(crate) const NODE_ID: usize = 2;
    /// Offset of `refs` (`bytes[12]`). Spec §5.1.
    pub(crate) const REFS: usize = 6;
    /// Offset of `xyz` (`f64[3]`, big-endian). Spec §5.1.
    pub(crate) const XYZ: usize = 18;
}
