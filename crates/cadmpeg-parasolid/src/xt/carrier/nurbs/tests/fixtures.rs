// SPDX-License-Identifier: Apache-2.0
//! Host layout and byte fixtures for the shared NURBS tests.

use crate::test_support::fixed_layout::CompactFixtureLayout;
use crate::xt::layout::NurbsLayout;

/// The host layout of the NURBS fixtures.
pub(super) const FIXTURE_LAYOUT: CompactFixtureLayout = CompactFixtureLayout {
    nurbs: fixture_nurbs,
};

/// The descriptor and payload offsets of the NURBS fixtures.
fn fixture_nurbs() -> NurbsLayout {
    NurbsLayout {
        surface_u_periodic: 4,
        surface_v_periodic: 5,
        surface_u_degree: 6,
        surface_v_degree: 8,
        surface_u_pole_count: 10,
        surface_v_pole_count: 14,
        surface_u_knot_type: 18,
        surface_v_knot_type: 19,
        surface_u_distinct_knot_count: 20,
        surface_v_distinct_knot_count: 24,
        surface_rational: 28,
        surface_dimension: 32,
        surface_short_probe: 44,
        surface_short_payload: 46,
        surface_references: 34,
        surface_u_multiplicity: 36,
        surface_v_multiplicity: 38,
        surface_u_knots: 40,
        surface_v_knots: 42,
        surface_reference_end: 54,
        curve_len: 21,
        curve_degree: 4,
        curve_pole_count: 6,
        curve_dimension: 10,
        curve_distinct_knot_count: 12,
        curve_knot_type: 16,
        curve_periodic: 17,
        curve_compact_lane: 23,
        surface_payload_tag: 125,
        curve_payload_tag: 135,
    }
}
