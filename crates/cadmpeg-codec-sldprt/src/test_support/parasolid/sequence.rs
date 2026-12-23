// SPDX-License-Identifier: Apache-2.0
//! A complete base-schema node sequence with one node of each topology type.

/// One field value in base-schema order.
#[derive(Clone)]
pub(crate) enum F {
    I(u32),
    P(u16),
    R(f64),
    C(u8),
    B(u8),
    V([f64; 3]),
    /// A logical.
    L(bool),
    /// A variable byte or character field.
    Bytes(Vec<u8>),
    /// A variable integer field.
    Ints(Vec<u32>),
    /// A variable pointer field.
    Pointers(Vec<u16>),
    /// A pointer in its shortest encoded form, small or large.
    W(u32),
}

/// The null-real sentinel.
pub(crate) const NULL_REAL: f64 = -31_415_800_000_000.0;

fn node(out: &mut Vec<u8>, kind: u16, index: u16, fields: &[F]) {
    node_with_program(out, kind, &[0xff], index, fields);
}

/// A node whose first-use schema information is `program`: `ff` for the
/// base field list, or a field count and an edit program.
pub(crate) fn node_with_program(
    out: &mut Vec<u8>,
    kind: u16,
    program: &[u8],
    index: u16,
    fields: &[F],
) {
    write_node(out, kind, program, index, fields, false);
}

/// Write a Deltas image of one node with the base field list.
pub(crate) fn status_node(out: &mut Vec<u8>, kind: u16, index: u16, fields: &[F]) {
    write_node(out, kind, &[0xff], index, fields, true);
}

fn write_node(
    out: &mut Vec<u8>,
    kind: u16,
    program: &[u8],
    index: u16,
    fields: &[F],
    status: bool,
) {
    write_indexed_node(out, kind, program, &index.to_be_bytes(), fields, status);
}

fn write_indexed_node(
    out: &mut Vec<u8>,
    kind: u16,
    program: &[u8],
    index: &[u8],
    fields: &[F],
    status: bool,
) {
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(program);
    let count = fields.iter().find_map(|field| match field {
        F::Bytes(values) => Some(values.len()),
        F::Ints(values) => Some(values.len()),
        F::Pointers(values) => Some(values.len()),
        _ => None,
    });
    if let Some(count) = count {
        out.extend_from_slice(&u32::try_from(count).unwrap().to_be_bytes());
    }
    out.extend_from_slice(index);
    for field in fields {
        match field {
            F::W(value) => cadmpeg_parasolid::pointer::write(out, *value)
                .expect("the pointer is in the two-word range"),
            F::I(value) => out.extend_from_slice(&value.to_be_bytes()),
            F::P(value) => {
                out.extend_from_slice(&value.to_be_bytes());
                if status {
                    out.push(0);
                }
            }
            F::R(value) => out.extend_from_slice(&value.to_be_bytes()),
            F::C(value) | F::B(value) => out.push(*value),
            F::L(value) => out.push(u8::from(*value)),
            F::V(values) => values
                .iter()
                .for_each(|value| out.extend_from_slice(&value.to_be_bytes())),
            F::Bytes(values) => out.extend_from_slice(values),
            F::Ints(values) => values
                .iter()
                .for_each(|value| out.extend_from_slice(&value.to_be_bytes())),
            F::Pointers(values) => {
                for value in values {
                    out.extend_from_slice(&value.to_be_bytes());
                    if status {
                        out.push(0);
                    }
                }
            }
        }
    }
}

/// A partition stream holding BODY 2, REGION 3, SHELL 4, FACE 5, LOOP 6,
/// FIN 7, EDGE 8, VERTEX 9, and POINT 10, and the offset where its nodes start.
pub(crate) fn topology_sequence() -> (Vec<u8>, usize) {
    topology_sequence_with_face(None)
}

/// The base-schema FACE 5 fields.
pub(crate) fn face_fields() -> Vec<F> {
    use F::{C, I, P, R};
    #[rustfmt::skip]
    let fields = vec![
        I(4), P(1), R(NULL_REAL), P(1), P(1), P(6), P(4), P(20), C(b'+'),
        P(1), P(1), P(1), P(1), P(1),
    ];
    fields
}

/// `topology_sequence` with FACE 5 written as `(program, fields)`.
/// A partition transmit header with an embedded 13006 schema.
fn header() -> Vec<u8> {
    let description = b": TRANSMIT FILE (partition) node sequence";
    let schema = b"SCH_999_999_13006";
    let mut out = b"PS".to_vec();
    out.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    out.extend_from_slice(description);
    out.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    out.extend_from_slice(schema);
    out.extend_from_slice(&250u16.to_be_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    out
}

/// A partition stream of `nodes`, each `(kind, index, fields)`, and the
/// offset where its nodes start. The first node of each type carries base
/// first-use information.
pub(crate) fn sequence_of(nodes: &[(u16, u16, Vec<F>)]) -> (Vec<u8>, usize) {
    let mut out = header();
    let body_offset = out.len();
    let mut kinds = std::collections::HashSet::new();
    for (kind, index, fields) in nodes {
        let program: &[u8] = if kinds.insert(*kind) { &[0xff] } else { &[] };
        node_with_program(&mut out, *kind, program, *index, fields);
    }
    out.extend_from_slice(&[0, 1, 0, 1]);
    (out, body_offset)
}

/// A partition stream of `nodes` under the direct schema token `schema`,
/// which states no maximum and no first-use information, and the offset where
/// its nodes start.
pub(crate) fn direct_sequence_of(schema: &str, nodes: &[(u16, u16, Vec<F>)]) -> (Vec<u8>, usize) {
    let description = b": TRANSMIT FILE (partition) node sequence";
    let mut out = b"PS".to_vec();
    out.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    out.extend_from_slice(description);
    out.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    out.extend_from_slice(schema.as_bytes());
    out.extend_from_slice(&0u32.to_be_bytes());
    let body_offset = out.len();
    for (kind, index, fields) in nodes {
        node_with_program(&mut out, *kind, &[], *index, fields);
    }
    out.extend_from_slice(&[0, 1, 0, 1]);
    (out, body_offset)
}

/// [`sequence_of`] whose node indices take their shortest encoded form.
pub(crate) fn wide_sequence_of(nodes: &[(u16, u32, Vec<F>)]) -> Vec<u8> {
    let mut out = header();
    let mut kinds = std::collections::HashSet::new();
    for (kind, index, fields) in nodes {
        let program: &[u8] = if kinds.insert(*kind) { &[0xff] } else { &[] };
        let mut encoded = Vec::new();
        cadmpeg_parasolid::pointer::write(&mut encoded, *index)
            .expect("the index is in the two-word range");
        write_indexed_node(&mut out, *kind, program, &encoded, fields, false);
    }
    out.extend_from_slice(&[0, 1, 0, 1]);
    out
}

pub(crate) fn topology_sequence_with_face(face: Option<(&[u8], &[F])>) -> (Vec<u8>, usize) {
    use F::{B, C, I, P, R, V};
    let mut out = header();
    let body_offset = out.len();
    #[rustfmt::skip]
    node(&mut out, 12, 2, &[
        I(10), P(1), P(1), P(1), P(1), P(1), P(1), R(1000.0), R(1.0e-8), P(1), P(1), P(1),
        B(1), P(1), B(1), B(0), P(4), P(1), P(1), P(1), P(3), P(1), P(1),
    ]);
    node(
        &mut out,
        19,
        3,
        &[I(2), P(1), P(2), P(1), P(1), P(4), C(b'S')],
    );
    node(
        &mut out,
        13,
        4,
        &[I(3), P(1), P(2), P(1), P(5), P(1), P(1), P(3), P(1)],
    );
    let base_face = face_fields();
    let (program, fields) = face.unwrap_or((&[0xff], &base_face));
    node_with_program(&mut out, 14, program, 5, fields);
    node(&mut out, 15, 6, &[I(5), P(1), P(7), P(5), P(1)]);
    #[rustfmt::skip]
    node(&mut out, 17, 7, &[
        P(1), P(6), P(7), P(7), P(9), P(1), P(8), P(1), P(1), C(b'-'),
    ]);
    #[rustfmt::skip]
    node(&mut out, 16, 8, &[
        I(6), P(1), R(NULL_REAL), P(7), P(1), P(1), P(21), P(1), P(1), P(2),
    ]);
    node(
        &mut out,
        18,
        9,
        &[I(7), P(1), P(7), P(1), P(1), P(10), R(2.0e-8), P(2)],
    );
    node(
        &mut out,
        29,
        10,
        &[I(8), P(1), P(9), P(1), P(1), V([0.001, 0.002, 0.003])],
    );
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
