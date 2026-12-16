//! The vertex position of an up-to-vertex end spec, and its agreement across
//! lanes.

use super::super::stored_vertex_point;

#[test]
fn a_vertex_position_follows_the_first_run_of_two_or_more_sentinel_words() {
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
    // A run off the four-byte steps from the child start is not read.
    let mut shifted = vec![0; 1];
    shifted.extend_from_slice(&payload[16..]);
    assert_eq!(stored_vertex_point(&shifted, 0, shifted.len()), None);
}

#[test]
fn lanes_agree_on_one_stored_vertex_position() {
    let vertex = |point: Option<[f64; 3]>| super::super::Termination::ToVertex {
        reference: "point-ref".into(),
        point,
    };
    let point = Some([0.01, 0.01, 0.022]);
    let kept = super::super::consensus_termination_vote(&[Some(vertex(None)), Some(vertex(point))]);
    assert!(
        matches!(kept, Some(super::super::Termination::ToVertex { point: kept, .. }) if kept == point)
    );
    let near = Some([0.01, 0.01, 0.022 + 1.0e-12]);
    assert!(
        super::super::consensus_termination_vote(&[Some(vertex(point)), Some(vertex(near))])
            .is_some()
    );
    let other = Some([0.01, 0.01, 0.01]);
    assert!(
        super::super::consensus_termination_vote(&[Some(vertex(point)), Some(vertex(other))])
            .is_none()
    );
    assert!(super::super::consensus_termination_vote(&[
        Some(vertex(None)),
        Some(vertex(point)),
        Some(vertex(other)),
    ])
    .is_none());
}
