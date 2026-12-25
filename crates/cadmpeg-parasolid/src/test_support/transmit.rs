// SPDX-License-Identifier: Apache-2.0
//! Neutral-binary transmit streams built node by node.

use super::encoded_xmt;

/// The opening of a neutral-binary transmit stream: `PS`, then the description
/// and the schema token, each after its big-endian `u32` length.
#[must_use]
pub fn transmit_prefix(description: &[u8], schema: &[u8]) -> Vec<u8> {
    let mut stream = b"PS".to_vec();
    for field in [description, schema] {
        stream.extend_from_slice(&u32::try_from(field.len()).unwrap().to_be_bytes());
        stream.extend_from_slice(field);
    }
    stream
}

/// [`transmit_prefix`], the maximum node type that an embedded schema declares,
/// and the `u32` zero that ends the header.
#[must_use]
pub fn transmit_header_of(description: &[u8], schema: &[u8], maximum: Option<u16>) -> Vec<u8> {
    let mut stream = transmit_prefix(description, schema);
    if let Some(maximum) = maximum {
        stream.extend_from_slice(&maximum.to_be_bytes());
    }
    stream.extend_from_slice(&0_u32.to_be_bytes());
    stream
}

/// A neutral-binary transmit header of schema 13006 with no node data.
#[must_use]
pub fn transmit_header() -> Vec<u8> {
    transmit_header_of(
        b": TRANSMIT FILE (partition)",
        b"SCH_999_999_13006",
        Some(250),
    )
}

/// One node with a counted variable field: its kind, the first-use schema
/// information `program`, `count`, the node index, and `payload`.
#[must_use]
pub fn declared_node(kind: u16, program: &[u8], count: u32, index: u32, payload: &[u8]) -> Vec<u8> {
    let mut bytes = kind.to_be_bytes().to_vec();
    bytes.extend_from_slice(program);
    bytes.extend(count.to_be_bytes());
    bytes.extend(encoded_xmt(index));
    bytes.extend_from_slice(payload);
    bytes
}

/// [`declared_node`] of a node whose type is already declared.
#[must_use]
pub fn counted_node(kind: u16, count: u32, index: u32, payload: &[u8]) -> Vec<u8> {
    declared_node(kind, &[], count, index, payload)
}

/// The fields of an `ATTRIBUTE_DEF` node.
#[must_use]
pub fn definition_fields() -> Vec<u8> {
    let mut fixed = encoded_xmt(1);
    fixed.extend(encoded_xmt(60));
    fixed.extend(9u32.to_be_bytes());
    fixed.extend([0; 8]);
    fixed.extend(encoded_xmt(1));
    fixed.extend([1; 14]);
    fixed.extend([1, 2]);
    fixed
}

/// A transmit-file preamble that declares `FORMAT=<format>`, with every line
/// ended by `newline`.
#[must_use]
pub fn transmit_file_preamble(format: &str, newline: &str) -> Vec<u8> {
    let pad = |head: &str| format!("{head}{}", "*".repeat(80 - head.len()));
    let lines = [
        pad("**ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz"),
        pad("**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789"),
        "**PART1;".to_owned(),
        "MC=fixture;".to_owned(),
        format!("FORMAT={format};"),
        "GUISE=transmit;".to_owned(),
        "**PART2;".to_owned(),
        "SCH=SCH_999_999;".to_owned(),
        "USFLD_SIZE=0;".to_owned(),
        "**PART3;".to_owned(),
        pad("**END_OF_HEADER"),
    ];
    let mut out = Vec::new();
    for line in lines {
        out.extend_from_slice(line.as_bytes());
        out.extend_from_slice(newline.as_bytes());
    }
    out
}

/// Appends one 16-bit node pointer.
pub fn tx_pointer(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Appends one 64-bit real.
pub fn tx_real(out: &mut Vec<u8>, value: f64) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// Appends the two-word node sequence terminator to one transmit stream.
#[must_use]
pub fn finish_transmit_stream(mut stream: Vec<u8>) -> Vec<u8> {
    stream.extend_from_slice(&1_u16.to_be_bytes());
    stream.extend_from_slice(&1_u16.to_be_bytes());
    stream
}

/// One transmit stream with a wire BODY, its SHELL, EDGE, two FINs, two
/// VERTEX records, and their two POINT records.
#[must_use]
pub fn transferable_wire_stream() -> Vec<u8> {
    wire_stream(None)
}

/// The CIRCLE of radius 10 mm about the `z` axis that the EDGE of a wire
/// stream names.
#[derive(Clone, Copy)]
pub struct WireCircle {
    /// Sense of the CIRCLE record.
    pub curve: u8,
    /// Sense of the FIN that the EDGE names.
    pub fin: u8,
    /// Whether the EDGE is the whole circle and has no VERTEX. Otherwise FIN 7
    /// is at `(0, 10, 0)` and FIN 8 at `(10, 0, 0)`, in millimetres.
    pub ring: bool,
}

/// The stream of [`transferable_wire_stream`] with its EDGE on `circle`.
#[must_use]
pub fn circle_wire_stream(circle: WireCircle) -> Vec<u8> {
    let mut stream = wire_stream(Some(circle));
    node_head(&mut stream, 31, true, 14);
    stream.extend_from_slice(&14_u32.to_be_bytes());
    for _ in 0..5 {
        tx_pointer(&mut stream, 1);
    }
    stream.push(circle.curve);
    for value in [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.01] {
        tx_real(&mut stream, value);
    }
    stream
}

fn wire_stream(circle: Option<WireCircle>) -> Vec<u8> {
    fn vector(out: &mut Vec<u8>, xyz: [f64; 3]) {
        for value in xyz {
            tx_real(out, value);
        }
    }

    let mut stream = transmit_header();

    stream.extend_from_slice(&12_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 2);
    stream.extend_from_slice(&20_u32.to_be_bytes());
    for _ in 0..6 {
        tx_pointer(&mut stream, 1);
    }
    tx_real(&mut stream, 1.0e-8);
    tx_real(&mut stream, 1.0e-8);
    for _ in 0..3 {
        tx_pointer(&mut stream, 1);
    }
    stream.push(1);
    tx_pointer(&mut stream, 1);
    stream.push(2);
    stream.push(1);
    tx_pointer(&mut stream, 3);
    for _ in 0..3 {
        tx_pointer(&mut stream, 1);
    }
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);

    stream.extend_from_slice(&13_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 3);
    stream.extend_from_slice(&3_u32.to_be_bytes());
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 2);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 6);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);

    stream.extend_from_slice(&16_u16.to_be_bytes());
    stream.push(0xff);
    tx_pointer(&mut stream, 6);
    stream.extend_from_slice(&60_u32.to_be_bytes());
    tx_pointer(&mut stream, 1);
    tx_real(&mut stream, 3.0e-4);
    tx_pointer(&mut stream, 7);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, if circle.is_some() { 14 } else { 1 });
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);

    let ring = circle.is_some_and(|circle| circle.ring);
    for (index, (fin, vertex, other)) in [(7_u16, 9_u16, 8_u16), (8, 10, 7)].into_iter().enumerate()
    {
        stream.extend_from_slice(&17_u16.to_be_bytes());
        if index == 0 {
            stream.push(0xff);
        }
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, if ring { 1 } else { vertex });
        tx_pointer(&mut stream, other);
        tx_pointer(&mut stream, 6);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        stream.push(match (circle, fin) {
            (Some(circle), 7) => circle.fin,
            (Some(circle), _) if circle.fin == b'+' => b'-',
            _ => b'+',
        });
    }
    if ring {
        return stream;
    }

    for (index, (vertex, fin, point, node_id)) in [(9_u16, 7_u16, 12_u16, 9_u32), (10, 8, 13, 10)]
        .into_iter()
        .enumerate()
    {
        stream.extend_from_slice(&18_u16.to_be_bytes());
        if index == 0 {
            stream.push(0xff);
        }
        tx_pointer(&mut stream, vertex);
        stream.extend_from_slice(&node_id.to_be_bytes());
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, point);
        tx_real(&mut stream, 1.0e-4);
        tx_pointer(&mut stream, 1);
    }

    for (index, (point, node_id, position)) in [
        (
            12_u16,
            12_u32,
            [0.0, if circle.is_some() { 0.01 } else { 0.0 }, 0.0],
        ),
        (13, 13, [0.01, 0.0, 0.0]),
    ]
    .into_iter()
    .enumerate()
    {
        stream.extend_from_slice(&29_u16.to_be_bytes());
        if index == 0 {
            stream.push(0xff);
        }
        tx_pointer(&mut stream, point);
        stream.extend_from_slice(&node_id.to_be_bytes());
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        vector(&mut stream, position);
    }
    stream
}

/// The null real of an unset transmitted real field.
const NULL_REAL: f64 = -3.14158e13;

/// Appends the type tag, the first-use base-layout byte when `first`, and the
/// identity of one node.
fn node_head(out: &mut Vec<u8>, kind: u16, first: bool, xmt: u16) {
    out.extend_from_slice(&kind.to_be_bytes());
    if first {
        out.push(0xff);
    }
    tx_pointer(out, xmt);
}

/// Appends one ASSEMBLY node of the base field list whose `sub_instance`
/// chain starts at `sub_instance`.
pub fn push_assembly(out: &mut Vec<u8>, first: bool, xmt: u16, sub_instance: u16) {
    node_head(out, 10, first, xmt);
    out.extend_from_slice(&0_u32.to_be_bytes());
    for _ in 0..7 {
        tx_pointer(out, 1);
    }
    tx_real(out, 1000.0);
    tx_real(out, 1.0e-8);
    for _ in 0..3 {
        tx_pointer(out, 1);
    }
    out.push(1);
    tx_pointer(out, 1);
    out.push(1);
    tx_pointer(out, sub_instance);
}

/// The pointer fields of one INSTANCE node.
#[derive(Debug, Clone, Copy)]
pub struct InstanceNode {
    /// Node identity.
    pub xmt: u16,
    /// The `type` byte.
    pub kind: u8,
    /// The placed BODY or ASSEMBLY.
    pub part: u16,
    /// The TRANSFORM, or `1` for none.
    pub transform: u16,
    /// The owning ASSEMBLY.
    pub assembly: u16,
    /// The next INSTANCE of the owning assembly, or `1`.
    pub next_in_part: u16,
}

/// Appends one INSTANCE node of the base field list.
pub fn push_instance(out: &mut Vec<u8>, first: bool, node: InstanceNode) {
    node_head(out, 11, first, node.xmt);
    out.extend_from_slice(&u32::from(node.xmt).to_be_bytes());
    tx_pointer(out, 1);
    out.push(node.kind);
    tx_pointer(out, node.part);
    tx_pointer(out, node.transform);
    tx_pointer(out, node.assembly);
    tx_pointer(out, node.next_in_part);
    for _ in 0..3 {
        tx_pointer(out, 1);
    }
}

/// Appends one TRANSFORM node of the base field list. A `None` perspective
/// writes the null real in every component.
pub fn push_transform(
    out: &mut Vec<u8>,
    first: bool,
    xmt: u16,
    rotation: [f64; 9],
    translation: [f64; 3],
    scale: f64,
    perspective: Option<[f64; 3]>,
) {
    node_head(out, 100, first, xmt);
    out.extend_from_slice(&u32::from(xmt).to_be_bytes());
    for _ in 0..3 {
        tx_pointer(out, 1);
    }
    for value in rotation.into_iter().chain(translation) {
        tx_real(out, value);
    }
    tx_real(out, scale);
    out.extend_from_slice(&0_u32.to_be_bytes());
    for value in perspective.unwrap_or([NULL_REAL; 3]) {
        tx_real(out, value);
    }
}

/// Layout of the `SHELL.vertex` chain in [`general_acorn_and_wire_stream`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellVertexCase {
    /// Two shell-owned free vertices chained into body-owned wire-edge vertices.
    SharedBodyList,
    /// A shell's `vertex` pointer names a shell-owned vertex used by a wire edge.
    ShellOwnedEdgeVertex,
    /// A shell's `vertex` pointer names a body-owned vertex used by a wire edge.
    BodyOwnedEdgeVertex,
    /// Free vertices carry null owners and chain together without edge vertices.
    NullOwnerChain,
}

/// One transmit stream holding a general BODY (`body_type = 6`) with a void
/// REGION, two shells, and a wire shell whose EDGE uses vertices `10` and `11`.
#[must_use]
pub fn general_acorn_and_wire_stream(case: ShellVertexCase) -> Vec<u8> {
    struct VertexRow {
        xmt: u16,
        fin: u16,
        previous: u16,
        next: u16,
        point: u16,
        owner: u16,
    }
    struct PointRow {
        xmt: u16,
        xyz: [f64; 3],
    }
    struct Fixture {
        body_vertex: u16,
        shell4_vertex: u16,
        shell5_vertex: u16,
        vertices: Vec<VertexRow>,
        points: Vec<PointRow>,
    }
    const fn v(xmt: u16, fin: u16, previous: u16, next: u16, point: u16, owner: u16) -> VertexRow {
        VertexRow {
            xmt,
            fin,
            previous,
            next,
            point,
            owner,
        }
    }
    const fn p(xmt: u16, xyz: [f64; 3]) -> PointRow {
        PointRow { xmt, xyz }
    }

    let fixture = match case {
        ShellVertexCase::SharedBodyList => Fixture {
            body_vertex: 20,
            shell4_vertex: 20,
            shell5_vertex: 21,
            vertices: vec![
                v(20, 1, 1, 21, 30, 4),
                v(21, 1, 20, 10, 31, 5),
                v(10, 8, 21, 11, 32, 2),
                v(11, 9, 10, 1, 33, 2),
            ],
            points: vec![
                p(30, [0.0, 0.003, 0.0]),
                p(31, [0.0, 0.004, 0.0]),
                p(32, [0.0, 0.0, 0.0]),
                p(33, [0.01, 0.0, 0.0]),
            ],
        },
        ShellVertexCase::ShellOwnedEdgeVertex => Fixture {
            body_vertex: 10,
            shell4_vertex: 10,
            shell5_vertex: 1,
            vertices: vec![v(10, 8, 1, 11, 32, 4), v(11, 9, 10, 1, 33, 2)],
            points: vec![p(32, [0.0, 0.0, 0.0]), p(33, [0.01, 0.0, 0.0])],
        },
        ShellVertexCase::BodyOwnedEdgeVertex => Fixture {
            body_vertex: 10,
            shell4_vertex: 10,
            shell5_vertex: 1,
            vertices: vec![v(10, 8, 1, 11, 32, 2), v(11, 9, 10, 1, 33, 2)],
            points: vec![p(32, [0.0, 0.0, 0.0]), p(33, [0.01, 0.0, 0.0])],
        },
        ShellVertexCase::NullOwnerChain => Fixture {
            body_vertex: 20,
            shell4_vertex: 20,
            shell5_vertex: 1,
            vertices: vec![
                v(20, 1, 1, 21, 30, 1),
                v(21, 1, 20, 1, 31, 1),
                v(10, 8, 1, 11, 32, 1),
                v(11, 9, 10, 1, 33, 1),
            ],
            points: vec![
                p(30, [0.0, 0.003, 0.0]),
                p(31, [0.0, 0.004, 0.0]),
                p(32, [0.0, 0.0, 0.0]),
                p(33, [0.01, 0.0, 0.0]),
            ],
        },
    };

    let mut stream = transmit_header();

    // BODY (12): general body (`body_type = 6`) with shell 4, region 3.
    node_head(&mut stream, 12, true, 2);
    stream.extend_from_slice(&20_u32.to_be_bytes());
    for _ in 0..6 {
        tx_pointer(&mut stream, 1);
    }
    tx_real(&mut stream, 1000.0);
    tx_real(&mut stream, 1.0e-8);
    for _ in 0..3 {
        tx_pointer(&mut stream, 1);
    }
    stream.push(1);
    tx_pointer(&mut stream, 1);
    stream.push(6);
    stream.push(1);
    tx_pointer(&mut stream, 4);
    for _ in 0..3 {
        tx_pointer(&mut stream, 1);
    }
    tx_pointer(&mut stream, 3);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, fixture.body_vertex);

    // REGION (19): void region owning shell chain starting at shell 4.
    node_head(&mut stream, 19, true, 3);
    stream.extend_from_slice(&30_u32.to_be_bytes());
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 2);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 4);
    stream.push(b'V');

    // SHELL (13): two acorn shells (4, 5) and one wire shell (6).
    for (index, (shell, next, edge, vertex)) in [
        (4_u16, 5_u16, 1_u16, fixture.shell4_vertex),
        (5, 6, 1, fixture.shell5_vertex),
        (6, 1, 7, 1),
    ]
    .into_iter()
    .enumerate()
    {
        node_head(&mut stream, 13, index == 0, shell);
        stream.extend_from_slice(&u32::from(shell).to_be_bytes());
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 2);
        tx_pointer(&mut stream, next);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, edge);
        tx_pointer(&mut stream, vertex);
        tx_pointer(&mut stream, 3);
        tx_pointer(&mut stream, 1);
    }

    // EDGE (16): wire edge owned by shell 6.
    node_head(&mut stream, 16, true, 7);
    stream.extend_from_slice(&70_u32.to_be_bytes());
    tx_pointer(&mut stream, 1);
    tx_real(&mut stream, 3.0e-4);
    tx_pointer(&mut stream, 8);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 1);
    tx_pointer(&mut stream, 6);

    // FIN (17): paired wire-edge fins referencing vertices 10 and 11.
    for (index, (fin, vertex, other)) in
        [(8_u16, 10_u16, 9_u16), (9, 11, 8)].into_iter().enumerate()
    {
        node_head(&mut stream, 17, index == 0, fin);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, fin);
        tx_pointer(&mut stream, vertex);
        tx_pointer(&mut stream, other);
        tx_pointer(&mut stream, 7);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        stream.push(b'+');
    }

    // VERTEX (18).
    for (index, vertex) in fixture.vertices.iter().enumerate() {
        node_head(&mut stream, 18, index == 0, vertex.xmt);
        stream.extend_from_slice(&u32::from(vertex.xmt).to_be_bytes());
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, vertex.fin);
        tx_pointer(&mut stream, vertex.previous);
        tx_pointer(&mut stream, vertex.next);
        tx_pointer(&mut stream, vertex.point);
        tx_real(&mut stream, 1.0e-4);
        tx_pointer(&mut stream, vertex.owner);
    }

    // POINT (29).
    for (index, point) in fixture.points.iter().enumerate() {
        node_head(&mut stream, 29, index == 0, point.xmt);
        stream.extend_from_slice(&u32::from(point.xmt).to_be_bytes());
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        tx_pointer(&mut stream, 1);
        for value in point.xyz {
            tx_real(&mut stream, value);
        }
    }

    stream
}

/// The text tokens of [`transferable_wire_stream`] and its terminator
/// (`parasolid.md` §3.2), unwrapped.
pub const TRANSFERABLE_WIRE_TEXT: &str = concat!(
    "T27 : TRANSMIT FILE (partition)17 SCH_999_999_13006250 0 ",
    "12 255 1 20 0 0 0 0 0 0 1e-8 1e-8 0 0 0 1 0 2 1 2 0 0 0 0 0 0 ",
    "13 255 2 3 0 1 0 0 5 0 0 0 ",
    "16 255 5 60 0 3e-4 6 0 0 0 0 0 0 ",
    "17 255 6 0 0 6 6 8 7 5 0 0 +",
    "17 7 0 0 7 7 9 6 5 0 0 +",
    "18 255 8 9 0 6 0 0 11 1e-4 0 ",
    "18 9 10 0 7 0 0 12 1e-4 0 ",
    "29 255 11 12 0 0 0 0 0 0 0 ",
    "29 12 13 0 0 0 0 .01 0 0 ",
    "1 0",
);

/// `text` divided into lines of `width` bytes, each ended by `newline`. The
/// breaks fall inside tokens.
#[must_use]
pub fn wrap_text_lines(text: &str, width: usize, newline: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for line in text.as_bytes().chunks(width) {
        out.extend_from_slice(line);
        out.extend_from_slice(newline.as_bytes());
    }
    out
}
