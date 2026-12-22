// SPDX-License-Identifier: Apache-2.0
//! The edges that give the directions of a linear pattern.

use super::super::direction_edges;

/// A line block of two handle words and eight zero bytes, whose line runs along x.
fn block() -> Vec<u8> {
    let mut bytes = [0xc7, 0xcf, 0xff, 0xff].repeat(2);
    bytes.extend([0; 8]);
    for value in [0.02_f64, 0.0, 0.01, 0.0, 1.0, 0.0, 0.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    bytes
}

/// The vectors at `offsets` that are kept in a pattern whose line blocks start at `blocks`.
fn kept(offsets: &[usize], blocks: &[usize]) -> Vec<usize> {
    let mut payload = vec![0; 1200];
    for &at in blocks {
        let block = block();
        payload[at..at + block.len()].copy_from_slice(&block);
    }
    let mut vectors = offsets.iter().map(|&at| (at, Vec::new())).collect();
    direction_edges(&mut vectors, &payload, 0, 1200);
    vectors.into_iter().map(|(at, _)| at).collect()
}

#[test]
fn the_last_edge_before_each_line_block_gives_its_direction() {
    assert_eq!(kept(&[100, 200, 400, 700], &[250, 500]), [200, 400]);
}

#[test]
fn an_edge_far_from_the_line_block_gives_no_direction() {
    assert_eq!(kept(&[100], &[600]), Vec::<usize>::new());
    // The second direction has no edge of its own.
    assert_eq!(kept(&[200], &[250, 500]), [200]);
}
