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
    pub(crate) surface_u_periodic: usize,
    pub(crate) surface_v_periodic: usize,
    pub(crate) surface_u_degree: usize,
    pub(crate) surface_v_degree: usize,
    pub(crate) surface_u_pole_count: usize,
    pub(crate) surface_v_pole_count: usize,
    pub(crate) surface_u_knot_type: usize,
    pub(crate) surface_v_knot_type: usize,
    pub(crate) surface_u_distinct_knot_count: usize,
    pub(crate) surface_v_distinct_knot_count: usize,
    pub(crate) surface_rational: usize,
    pub(crate) surface_dimension: usize,
    pub(crate) surface_short_probe: usize,
    pub(crate) surface_short_payload: usize,
    /// Offset of the first surface descriptor reference.
    pub(crate) surface_references: usize,
    pub(crate) surface_u_multiplicity: usize,
    pub(crate) surface_v_multiplicity: usize,
    pub(crate) surface_u_knots: usize,
    pub(crate) surface_v_knots: usize,
    /// Offset at which the surface descriptor reference lane ends.
    pub(crate) surface_reference_end: usize,
    /// Length of the fixed curve descriptor prefix.
    pub(crate) curve_len: usize,
    pub(crate) curve_degree: usize,
    pub(crate) curve_pole_count: usize,
    pub(crate) curve_dimension: usize,
    pub(crate) curve_distinct_knot_count: usize,
    pub(crate) curve_knot_type: usize,
    pub(crate) curve_periodic: usize,
    pub(crate) curve_compact_lane: usize,
    pub(crate) surface_payload_tag: u16,
    pub(crate) curve_payload_tag: u16,
}

/// The chart record offsets of one fixed-record profile.
///
/// The chart point block starts one preamble block after the preamble start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChartLayout {
    pub(crate) preamble_len: usize,
}
