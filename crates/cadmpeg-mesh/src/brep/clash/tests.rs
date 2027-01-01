// SPDX-License-Identifier: Apache-2.0
//! Edges of one face that run along each other.

use super::grazes;

/// A curve over `[0, 1]` with a height for each of its samples.
fn curve(heights: &[f64]) -> Vec<[f64; 3]> {
    let last = heights.len() - 1;
    let step = |k: usize| f64::from(u32::try_from(k).expect("few samples"));
    (heights.iter().enumerate())
        .map(|(k, &height)| [step(k) / step(last), height, 0.0])
        .collect()
}

#[test]
fn a_curve_grazes_the_next_edge_only_away_from_their_corner() {
    let line = [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
    for (heights, along) in [
        (&[0.0, 0.05, 0.1, 0.2, 0.3][..], false),
        (&[0.0, 0.05, 0.001, 0.2, 0.3][..], true),
    ] {
        let curve = curve(heights);
        assert_eq!(grazes(&curve, &line, false), along);
        assert_eq!(grazes(&line, &curve, false), along);
    }
}

#[test]
fn two_curves_that_part_slowly_graze() {
    for (height, along) in [(0.01, true), (0.5, false)] {
        let rise: Vec<f64> = (0..=16_u32)
            .map(|k| height * (f64::from(k) / 16.0).powi(2))
            .collect();
        let fall: Vec<f64> = rise.iter().map(|rise| -rise).collect();
        assert_eq!(grazes(&curve(&rise), &curve(&fall), false), along);
    }
}

#[test]
fn two_edges_with_no_room_between_them_graze() {
    let line = [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0]];
    for (height, along) in [(0.001, true), (0.02, false)] {
        assert_eq!(grazes(&curve(&[0.0, height, 0.0]), &line, true), along);
    }
}
