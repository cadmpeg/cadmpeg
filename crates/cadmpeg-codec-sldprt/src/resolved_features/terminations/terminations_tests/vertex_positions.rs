//! The vertex position of an up-to-vertex end spec, and its agreement across
//! lanes.

use super::super::{point_reference_vertex, stored_vertex_point};

#[test]
fn a_vertex_position_follows_the_first_run_of_two_or_three_sentinel_words() {
    let sentinel = (-12_345_i32).to_le_bytes();
    let mut payload = vec![0; 4];
    payload.extend_from_slice(&sentinel);
    payload.extend_from_slice(&[0; 4]);
    for _ in 0..3 {
        payload.extend_from_slice(&sentinel);
    }
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&14_000_u32.to_le_bytes());
    payload.extend_from_slice(&[0; 12]);
    for coordinate in [0.01, 0.01, 0.022_f64] {
        payload.extend_from_slice(&coordinate.to_le_bytes());
    }
    assert_eq!(
        stored_vertex_point(&payload, 0, payload.len()),
        Some([0.01, 0.01, 0.022])
    );
    let single = payload[..8].to_vec();
    assert_eq!(stored_vertex_point(&single, 0, single.len()), None);
    let mut four = payload[..12].to_vec();
    four.extend_from_slice(&sentinel);
    four.extend_from_slice(&payload[12..]);
    assert_eq!(stored_vertex_point(&four, 0, four.len()), None);
}

/// The block of an up-to-vertex extrusion holding `point`, then the 74-byte
/// block and a class token.
fn vertex_block_bytes(point: [f64; 3]) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0x82, 0];
    bytes.extend_from_slice(&[0; 14]);
    for _ in 0..3 {
        bytes.extend_from_slice(&(-12_345_i32).to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&14_000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    for coordinate in point {
        bytes.extend_from_slice(&coordinate.to_le_bytes());
    }
    bytes.extend_from_slice(&[1, 0, 0, 1, 0, 0]);
    bytes.extend_from_slice(&[0; 56]);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0x31, 0x81]);
    bytes
}

/// A three-word handle run of a point reference: the run, u32 `0`, the
/// version, twelve zero bytes, i32 `-1` and a point.
fn point_handle_bytes(point: [f64; 3]) -> Vec<u8> {
    let mut bytes = Vec::new();
    for _ in 0..3 {
        bytes.extend_from_slice(&(-12_345_i32).to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&14_000_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 12]);
    bytes.extend_from_slice(&(-1_i32).to_le_bytes());
    for coordinate in point {
        bytes.extend_from_slice(&coordinate.to_le_bytes());
    }
    bytes
}

#[test]
fn the_vertex_block_gives_the_position_after_a_three_word_handle_run() {
    let mut payload = vec![0; 3];
    payload.extend(point_handle_bytes([0.5, 0.5, 0.5]));
    payload.extend_from_slice(&[0x2b, 0x80, 0, 0, 0]);
    payload.extend(vertex_block_bytes([0.01, 0.01, 0.022]));
    assert_eq!(
        stored_vertex_point(&payload, 0, payload.len()),
        Some([0.01, 0.01, 0.022])
    );
}

#[test]
fn the_handle_run_of_a_point_reference_gives_no_position() {
    let payload = point_handle_bytes([0.0, 0.0, 0.285]);
    assert_eq!(stored_vertex_point(&payload, 0, payload.len()), None);
    // The vertex that the point reference holds then names the position.
    let held = Some([0.0, 0.0, 0.285]);
    assert_eq!(
        point_reference_vertex(&payload, 0, payload.len(), held),
        held
    );
    let mut both = payload.clone();
    both.extend_from_slice(&[0x2b, 0x80, 0, 0, 0]);
    both.extend(vertex_block_bytes([0.01, 0.01, 0.022]));
    assert_eq!(
        point_reference_vertex(&both, 0, both.len(), held),
        Some([0.01, 0.01, 0.022])
    );
}

#[test]
fn a_run_whose_tail_is_not_a_position_is_passed_over() {
    let sentinel = (-12_345_i32).to_le_bytes();
    let mut payload = Vec::new();
    for _ in 0..2 {
        payload.extend_from_slice(&sentinel);
    }
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&14_000_u32.to_le_bytes());
    payload.extend_from_slice(&[0xff; 8]);
    for _ in 0..2 {
        payload.extend_from_slice(&sentinel);
    }
    payload.extend_from_slice(&0_u32.to_le_bytes());
    payload.extend_from_slice(&11_000_u32.to_le_bytes());
    payload.extend_from_slice(&[0; 8]);
    for coordinate in [-0.1545, -0.068, 0.032_f64] {
        payload.extend_from_slice(&coordinate.to_le_bytes());
    }
    assert_eq!(
        stored_vertex_point(&payload, 0, payload.len()),
        Some([-0.1545, -0.068, 0.032])
    );
    // A run two bytes off the four-byte steps from the child start is read.
    let mut shifted = vec![0; 2];
    shifted.extend_from_slice(&payload[16..]);
    assert_eq!(
        stored_vertex_point(&shifted, 0, shifted.len()),
        Some([-0.1545, -0.068, 0.032])
    );
}

#[test]
fn lanes_agree_on_a_vertex_by_its_reference_or_by_their_stored_positions() {
    use super::super::{consensus_termination_vote as vote, Termination};
    let vertex = |lane: &str, point: Option<[f64; 3]>| {
        Some(Termination::ToVertex {
            reference: format!("sldprt:feature-input:point-ref:{lane}:30"),
            point,
            entity: None,
            foreign: None,
        })
    };
    let point = Some([0.01, 0.01, 0.022]);
    let near = Some([0.01, 0.01, 0.022 + 1.0e-12]);
    let other = Some([0.01, 0.01, 0.01]);
    assert!(matches!(
        vote(&[vertex("a", point), vertex("b", near)]),
        Some(Termination::ToVertex { point: kept, .. }) if kept == point
    ));
    assert!(vote(&[vertex("a", None), vertex("a", None)]).is_some());
    assert!(vote(&[vertex("a", None), vertex("b", point)]).is_none());
    assert!(vote(&[vertex("a", None), vertex("b", None)]).is_none());
    assert!(vote(&[vertex("a", point), vertex("b", other)]).is_none());
}
