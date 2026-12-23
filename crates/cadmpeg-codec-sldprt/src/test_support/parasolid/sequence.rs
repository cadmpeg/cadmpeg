// SPDX-License-Identifier: Apache-2.0
//! Node sequences that only the SOLIDWORKS tests read.

use cadmpeg_parasolid::test_support::sequence::{face_fields, node_with_program, F};
use cadmpeg_parasolid::test_support::transmit::transmit_header_of;

/// A partition stream of `nodes` under the direct schema token `schema`,
/// which states no maximum and no first-use information, and the offset where
/// its nodes start.
pub(crate) fn direct_sequence_of(schema: &str, nodes: &[(u16, u16, Vec<F>)]) -> (Vec<u8>, usize) {
    let mut out = transmit_header_of(
        b": TRANSMIT FILE (partition) node sequence",
        schema.as_bytes(),
        None,
    );
    let body_offset = out.len();
    for (kind, index, fields) in nodes {
        node_with_program(&mut out, *kind, &[], *index, fields);
    }
    out.extend_from_slice(&[0, 1, 0, 1]);
    (out, body_offset)
}

/// The fields of the node of `kind` with the attribute `attr`.
pub(crate) fn node_fields(nodes: &mut [(u16, u16, Vec<F>)], kind: u16, attr: u16) -> &mut Vec<F> {
    &mut nodes
        .iter_mut()
        .find(|node| (node.0, node.1) == (kind, attr))
        .unwrap()
        .2
}

/// The nodes of one body, region, and shell that hold FACE 5, which names
/// no loop, on surface 20 of node `kind`: a plane (50), a sphere (53), or a
/// torus (54).
pub(crate) fn loopless_nodes(kind: u16) -> Vec<(u16, u16, Vec<F>)> {
    use F::{B, C, I, P, R, V};
    let mut face = face_fields();
    face[5] = P(1);
    let mut surface = vec![I(7), P(1), P(1), P(1), P(1), P(1), C(b'+')];
    match kind {
        53 => surface.extend([
            V([0.0; 3]),
            R(0.007),
            V([0.0, 0.0, 1.0]),
            V([1.0, 0.0, 0.0]),
        ]),
        54 => surface.extend([
            V([0.0; 3]),
            V([0.0, 0.0, 1.0]),
            R(0.007),
            R(0.002),
            V([1.0, 0.0, 0.0]),
        ]),
        50 => surface.extend([V([0.0; 3]), V([0.0, 0.0, 1.0]), V([1.0, 0.0, 0.0])]),
        _ => panic!("unexpected branch"),
    }
    #[rustfmt::skip]
    let nodes = vec![
        (12, 2, vec![I(7), P(1), P(1), P(1), P(1), P(1), P(1), R(1000.0), R(1.0e-8), P(1), P(1), P(1), B(1), P(1), B(1), B(0), P(4), P(1), P(1), P(1), P(3), P(1), P(1)]),
        (19, 3, vec![I(2), P(1), P(2), P(1), P(1), P(4), C(b'S')]),
        (13, 4, vec![I(3), P(1), P(2), P(1), P(5), P(1), P(1), P(3), P(1)]),
        (14, 5, face),
        (kind, 20, surface),
    ];
    nodes
}
