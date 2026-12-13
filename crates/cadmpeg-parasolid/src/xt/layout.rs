// SPDX-License-Identifier: Apache-2.0
//! Layout values the shared XT readers take as data.
//!
//! A fixed-record profile supplies the NURBS descriptor offsets and the chart
//! preamble length through [`crate::xt::record::FixedLayout::nurbs`] and
//! [`crate::xt::record::FixedLayout::chart`];
//! [`crate::xt::layout_profile::ParasolidFixedLayout`] states the Parasolid
//! values. The readers own the algorithms.
//! The structs carry offsets and tag values.

/// The NURBS descriptor offsets and payload tags of one fixed-record profile.
///
/// The surface fields are relative to the surface descriptor type tag, and the
/// curve fields to the curve descriptor type tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct NurbsLayout {
    /// Offset of the surface `u_periodic` flag.
    pub(crate) surface_u_periodic: usize,
    /// Offset of the surface `v_periodic` flag.
    pub(crate) surface_v_periodic: usize,
    /// Offset of the surface `u_degree`.
    pub(crate) surface_u_degree: usize,
    /// Offset of the surface `v_degree`.
    pub(crate) surface_v_degree: usize,
    /// Offset of the surface `u_pole_count`.
    pub(crate) surface_u_pole_count: usize,
    /// Offset of the surface `v_pole_count`.
    pub(crate) surface_v_pole_count: usize,
    /// Offset of the surface `u_knot_type`.
    pub(crate) surface_u_knot_type: usize,
    /// Offset of the surface `v_knot_type`.
    pub(crate) surface_v_knot_type: usize,
    /// Offset of the surface `u_distinct_knot_count`.
    pub(crate) surface_u_distinct_knot_count: usize,
    /// Offset of the surface `v_distinct_knot_count`.
    pub(crate) surface_v_distinct_knot_count: usize,
    /// Offset of the surface rational-weight flag.
    pub(crate) surface_rational: usize,
    /// Offset of the surface control-point dimension.
    pub(crate) surface_dimension: usize,
    /// Offset of the surface short-layout tag probe.
    pub(crate) surface_short_probe: usize,
    /// Offset of the surface short-layout payload reference.
    pub(crate) surface_short_payload: usize,
    /// Offset of the first surface descriptor reference.
    pub(crate) surface_references: usize,
    /// Offset of the short-layout `u_multiplicity` count.
    pub(crate) surface_u_multiplicity: usize,
    /// Offset of the short-layout `v_multiplicity` count.
    pub(crate) surface_v_multiplicity: usize,
    /// Offset of the short-layout `u_knots` reference.
    pub(crate) surface_u_knots: usize,
    /// Offset of the short-layout `v_knots` reference.
    pub(crate) surface_v_knots: usize,
    /// Offset at which the surface descriptor reference lane ends.
    pub(crate) surface_reference_end: usize,
    /// Length of the fixed curve descriptor prefix.
    pub(crate) curve_len: usize,
    /// Offset of the curve `degree`.
    pub(crate) curve_degree: usize,
    /// Offset of the curve `pole_count`.
    pub(crate) curve_pole_count: usize,
    /// Offset of the curve control-point dimension.
    pub(crate) curve_dimension: usize,
    /// Offset of the curve `distinct_knot_count`.
    pub(crate) curve_distinct_knot_count: usize,
    /// Offset of the curve `knot_type`.
    pub(crate) curve_knot_type: usize,
    /// Offset of the curve `periodic` flag.
    pub(crate) curve_periodic: usize,
    /// Offset of the compact curve multiplicity-and-knot lane.
    pub(crate) curve_compact_lane: usize,
    /// Type tag of the inline surface payload record.
    pub(crate) surface_payload_tag: u16,
    /// Type tag of the curve payload record.
    pub(crate) curve_payload_tag: u16,
}

/// The chart record offsets of one fixed-record profile.
///
/// The chart point block starts one preamble block after the preamble start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChartLayout {
    /// Byte length of the chart preamble block.
    pub(crate) preamble_len: usize,
}
