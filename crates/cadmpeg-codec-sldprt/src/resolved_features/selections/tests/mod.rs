//! Tests for the `selections` module.

mod compact_edge;
mod delete_body;
mod operands;
mod surfaces;
use crate::layout::identity_reference_header::MARKER_VALUE;

fn edge_vector_payload(length: usize, count: u32) -> Vec<u8> {
    let mut payload = vec![0; length];
    payload[..4].copy_from_slice(&count.to_le_bytes());
    payload[4..8].copy_from_slice(&[0, 2, 0, 0]);
    payload[12..28].copy_from_slice(&MARKER_VALUE);
    payload
}
