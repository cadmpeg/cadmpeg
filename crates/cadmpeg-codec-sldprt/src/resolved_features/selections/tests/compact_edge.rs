//! Compact edge-selection and reference-list tests.

use super::edge_vector_payload;
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::resolved_features::selections::compact_edge_component_path_at;
use crate::resolved_features::selections::compact_edge_selection_at;
use crate::resolved_features::selections::compact_surface_selection_at;

#[test]
fn compact_edge_selection_rejects_unbounded_counts_and_short_headers() {
    let mut payload = edge_vector_payload(40, u32::MAX);
    assert_eq!(compact_edge_selection_at(&payload, 12), None);
    assert_eq!(compact_edge_component_path_at(&payload, 12), None);

    payload[..16].copy_from_slice(&MARKER_VALUE);
    assert_eq!(compact_edge_selection_at(&payload, 0), None);
    assert_eq!(compact_edge_component_path_at(&payload, 0), None);
    assert_eq!(compact_surface_selection_at(&payload, 0), None);
}
