// SPDX-License-Identifier: Apache-2.0
//! Base-schema node sequences whose node indices start past the small-index
//! range.

use cadmpeg_parasolid::test_support::sequence::{wide_sequence_of, F, NULL_REAL};

/// A triangular planar sheet whose every node index is `base` plus its
/// offset: PLANE 100, FACE 10, LOOP 20, FINs 30–32, EDGEs 40–42 on LINEs
/// 70–72, VERTEXes 50–52 at POINTs 60–62 (the origin, `x = 1` mm, and
/// `y = 1` mm), BODY 900, SHELL 901, and REGION 902. FIN `30 + i` runs from
/// VERTEX `50 + i` to VERTEX `50 + (i + 1) % 3`. The result is a complete
/// partition stream.
pub(crate) fn triangle(base: u32) -> Vec<u8> {
    use F::{B, C, I, R, V};
    let p = |value: u32| F::W(if value > 1 { base + value } else { value });
    let corners: [[f64; 3]; 3] = [[0.0, 0.0, 0.0], [0.001, 0.0, 0.0], [0.0, 0.001, 0.0]];
    #[rustfmt::skip]
    let mut nodes = vec![
        (12, base + 900, vec![
            I(1), p(1), p(1), p(1), p(1), p(1), p(1), R(1000.0), R(1.0e-8), p(1), p(1), p(1),
            B(1), p(1), B(3), B(0), p(901), p(1), p(1), p(1), p(902), p(1), p(1),
        ]),
        (19, base + 902, vec![I(2), p(1), p(900), p(1), p(1), p(901), C(b'S')]),
        (13, base + 901, vec![I(3), p(1), p(900), p(1), p(10), p(1), p(1), p(902), p(1)]),
        (14, base + 10, vec![
            I(4), p(1), R(NULL_REAL), p(1), p(1), p(20), p(901), p(100), C(b'+'),
            p(1), p(1), p(1), p(1), p(1),
        ]),
        (15, base + 20, vec![I(5), p(1), p(30), p(10), p(1)]),
        (50, base + 100, vec![
            I(6), p(1), p(1), p(1), p(1), p(1), C(b'+'),
            V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0]),
        ]),
    ];
    for i in 0..3_u32 {
        let (fin, next, previous) = (30 + i, 30 + (i + 1) % 3, 30 + (i + 2) % 3);
        let (edge, vertex, line) = (40 + i, 50 + (i + 1) % 3, 70 + i);
        let corner = |k: u32| corners[usize::try_from(k % 3).expect("a corner")];
        let (start, end) = (corner(i), corner(i + 1));
        let length = (0..3)
            .map(|k| (end[k] - start[k]).powi(2))
            .sum::<f64>()
            .sqrt();
        let direction = [0, 1, 2].map(|k| (end[k] - start[k]) / length);
        #[rustfmt::skip]
        nodes.extend([
            (17, base + fin, vec![
                p(1), p(20), p(next), p(previous), p(vertex), p(1), p(edge), p(1), p(1), C(b'+'),
            ]),
            (16, base + edge, vec![
                I(10 + i), p(1), R(NULL_REAL), p(fin), p(1), p(1), p(line), p(1), p(1), p(900),
            ]),
            (30, base + line, vec![
                I(20 + i), p(1), p(1), p(1), p(1), p(1), C(b'+'), V(start), V(direction),
            ]),
            (18, base + 50 + i, vec![
                I(30 + i), p(1), p(previous), p(1), p(1), p(60 + i), R(NULL_REAL), p(900),
            ]),
            (29, base + 60 + i, vec![I(40 + i), p(1), p(50 + i), p(1), p(1), V(corner(i))]),
        ]);
    }
    wide_sequence_of(&nodes)
}
