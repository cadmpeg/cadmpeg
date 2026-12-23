//! Tests for the `selections` module.

mod compact_edge;
mod cosmetic_threads;
mod delete_body;
mod direction_edges;
mod generated_surfaces;
mod profile_support;
mod surfaces;

use super::COMPACT_EDGE_VECTOR_MARKER;

/// A payload of `length` bytes whose edge vector at byte 12 states `count` entries.
fn edge_vector_payload(length: usize, count: u32) -> Vec<u8> {
    let mut payload = vec![0; length];
    payload[..4].copy_from_slice(&count.to_le_bytes());
    payload[4..8].copy_from_slice(&[0, 2, 0, 0]);
    payload[12..28].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    payload
}
