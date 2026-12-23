// SPDX-License-Identifier: Apache-2.0
//! Graph tests over locally built fixed-record fixtures.

#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

use super::*;

use crate::xmt::NonNullXmt;
use crate::xt::framing::{read_sequence_at, read_xmt};
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::record::FixedLayout;

/// The fixed-record boundaries the graph fixtures were built against.
///
/// The test layout reproduces the fixture record lengths, the compact payload
/// shifts, and the two schema boundaries the fixtures use. The graph algorithm
/// under test reads them only through [`FixedLayout`].
struct FixtureLayout;

/// Parasolid `MEMBER_OF_FEATURE` record tag.
const MEMBER_OF_FEATURE: u8 = 91;

/// Whether a complete `MEMBER_OF_FEATURE` frame with a non-null owner starts at
/// `pos`.
fn member_of_feature_frame(stream: &[u8], pos: usize) -> bool {
    let frame = |identity_at: usize| -> Option<()> {
        let (xmt, extra) = read_xmt(stream, identity_at)?;
        NonNullXmt::try_from(xmt).ok()?;
        let mut at = identity_at.checked_add(2 + extra + 4)?;
        let references = read_sequence_at::<6>(stream, &mut at)?;
        NonNullXmt::try_from(references[1]).ok()?;
        stream.get(pos..at).map(|_| ())
    };
    let identity_at = pos + 2;
    frame(identity_at).is_some()
        || (stream.get(identity_at) == Some(&0xff) && frame(identity_at + 1).is_some())
}

impl FixedLayout for FixtureLayout {
    fn kind(&self, tag: u8) -> Option<u16> {
        NodeKind::try_from(tag)
            .ok()
            .map(|kind| u16::from(kind.code()))
    }

    fn fixed_len(&self, kind: u16) -> Option<usize> {
        Some(match u8::try_from(kind).ok()? {
            12 | 13 => 24,
            14 => 39,
            15 => 16,
            16 => 32,
            17 => 23,
            18 => 28,
            19 => 16,
            29 => 40,
            30 => 67,
            50 => 91,
            56 => 66,
            60 => 31,
            133 => 85,
            _ => return None,
        })
    }

    fn payload_shift(
        &self,
        _stream: &[u8],
        _at: usize,
        _kind: u16,
        _header_shift: usize,
    ) -> Option<usize> {
        Some(0)
    }

    fn record_base(&self, _kind: u16) -> Option<usize> {
        None
    }

    fn analytic_base(&self) -> usize {
        8
    }

    fn nurbs(&self) -> NurbsLayout {
        NurbsLayout::default()
    }

    fn chart(&self) -> ChartLayout {
        ChartLayout::default()
    }

    fn boundary_override(&self, stream: &[u8], at: usize) -> bool {
        if self.schema_declaration_end(stream, at).is_some() {
            return true;
        }
        let Some(&tag) = at.checked_add(1).and_then(|position| stream.get(position)) else {
            return false;
        };
        tag == MEMBER_OF_FEATURE && member_of_feature_frame(stream, at)
    }

    fn schema_declaration_end(&self, stream: &[u8], at: usize) -> Option<usize> {
        let end = at.checked_add(TYPE_38_SCHEMA_HEADER.len())?;
        (stream.get(at..end) == Some(TYPE_38_SCHEMA_HEADER)).then_some(end)
    }
}

/// Type-38 first-use edit adding the support-UV `intersection_data` pointer.
const TYPE_38_SCHEMA_HEADER: &[u8] = &[
    0x00, 0x26, 0x0c, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x43, 0x41, 0x11,
    0x69, 0x6e, 0x74, 0x65, 0x72, 0x73, 0x65, 0x63, 0x74, 0x69, 0x6f, 0x6e, 0x5f, 0x64, 0x61, 0x74,
    0x61, 0x00, 0xcc, 0x00, 0x01, 0x5a,
];

fn be_f64(v: f64) -> [u8; 8] {
    v.to_be_bytes()
}

fn put_vec3(rec: &mut [u8], at: usize, xyz: [f64; 3]) {
    for (i, v) in xyz.iter().enumerate() {
        rec[at + 8 * i..at + 8 * i + 8].copy_from_slice(&be_f64(*v));
    }
}

fn put_f64(rec: &mut [u8], at: usize, v: f64) {
    rec[at..at + 8].copy_from_slice(&be_f64(v));
}

fn put_ref(rec: &mut [u8], at: usize, value: u16) {
    rec[at..at + 2].copy_from_slice(&value.to_be_bytes());
}

fn record(tag: u8, len: usize) -> Vec<u8> {
    let mut r = [0u8].repeat(len);
    r[0] = 0x00;
    r[1] = tag;
    r
}

const DELTAS_PREAMBLE: &[u8] =
    b"PS\x00\x00\x00,: TRANSMIT FILE (deltas) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00";

fn link_partition_face(stream: &mut [u8], reference: u16) {
    let face = stream
        .windows(4)
        .position(|window| window == [0, 14, 0, 4])
        .expect("face record");
    put_ref(stream, face + 26, reference);
}

fn topology_partition_stream() -> Vec<u8> {
    let mut s = Vec::new();
    s.extend_from_slice(b"PS\x00\x00\x00/: TRANSMIT FILE (partition) created by modeller\x00\x00\x00\x0fSCH_TEST_1_9999\x00");

    let mut body = record(12, 24);
    put_ref(&mut body, 2, 2);
    s.extend_from_slice(&body);

    let mut shell = record(13, 24);
    put_ref(&mut shell, 2, 3);
    put_ref(&mut shell, 8, 1); // attributes
    put_ref(&mut shell, 10, 2); // body
    put_ref(&mut shell, 12, 1); // next shell
    put_ref(&mut shell, 14, 4); // first face
    put_ref(&mut shell, 16, 1); // sentinel
    put_ref(&mut shell, 18, 1); // sentinel
    put_ref(&mut shell, 20, 12); // region
    put_ref(&mut shell, 22, 1); // sentinel
    s.extend_from_slice(&shell);

    let mut face = record(14, 39);
    put_ref(&mut face, 2, 4);
    put_f64(&mut face, 10, 0.000_2); // 0.2 mm
    put_ref(&mut face, 18, 1); // next face
    put_ref(&mut face, 20, 1); // previous face
    put_ref(&mut face, 22, 5); // loop
    put_ref(&mut face, 24, 3); // shell
    put_ref(&mut face, 26, 6); // plane
    face[28] = b'+';
    s.extend_from_slice(&face);

    let mut loop_ = record(15, 16);
    put_ref(&mut loop_, 2, 5);
    put_ref(&mut loop_, 10, 7); // fin
    put_ref(&mut loop_, 12, 4); // face
    put_ref(&mut loop_, 14, 1); // next loop
    s.extend_from_slice(&loop_);

    let mut fin = record(17, 23);
    put_ref(&mut fin, 2, 7);
    put_ref(&mut fin, 6, 5); // loop
    put_ref(&mut fin, 8, 7); // next (one-fin ring)
    put_ref(&mut fin, 10, 7); // previous
    put_ref(&mut fin, 12, 10); // vertex
    put_ref(&mut fin, 14, 1); // no partner fin
    put_ref(&mut fin, 16, 8); // edge
    put_ref(&mut fin, 18, 9); // curve
    fin[22] = b'+';
    s.extend_from_slice(&fin);

    let mut edge = record(16, 32);
    put_ref(&mut edge, 2, 8);
    put_f64(&mut edge, 10, 0.000_3); // 0.3 mm
    put_ref(&mut edge, 18, 7); // fin
    put_ref(&mut edge, 24, 9); // curve
    s.extend_from_slice(&edge);

    let mut plane = record(50, 91);
    put_ref(&mut plane, 2, 6);
    plane[18] = b'+';
    put_vec3(&mut plane, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut plane, 43, [0.0, 0.0, 1.0]);
    put_vec3(&mut plane, 67, [1.0, 0.0, 0.0]);
    s.extend_from_slice(&plane);

    let mut line = record(30, 67);
    put_ref(&mut line, 2, 9);
    line[18] = b'+';
    put_vec3(&mut line, 19, [0.0, 0.0, 0.0]);
    put_vec3(&mut line, 43, [1.0, 0.0, 0.0]);
    s.extend_from_slice(&line);

    let mut vertex = record(18, 28);
    put_ref(&mut vertex, 2, 10);
    put_ref(&mut vertex, 16, 11); // point
    put_f64(&mut vertex, 18, 0.000_1); // 0.1 mm
    s.extend_from_slice(&vertex);

    let mut region = record(19, 16);
    put_ref(&mut region, 2, 12);
    s.extend_from_slice(&region);

    let mut point = record(29, 40);
    put_ref(&mut point, 2, 11);
    put_vec3(&mut point, 16, [0.01, 0.02, 0.03]);
    s.extend_from_slice(&point);
    s
}

fn offset_surface_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    link_partition_face(&mut stream, 12);

    let mut offset = record(60, 31);
    put_ref(&mut offset, 2, 12);
    offset[18] = b'+';
    offset[19] = b'V';
    offset[20] = 1;
    put_ref(&mut offset, 21, 6);
    put_f64(&mut offset, 23, 0.002_5);
    stream.extend(offset);
    stream
}

fn blend_surface_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    link_partition_face(&mut stream, 12);

    let mut blend = record(56, 66);
    put_ref(&mut blend, 2, 12);
    blend[18] = b'+';
    blend[19] = b'R';
    put_ref(&mut blend, 20, 6);
    put_ref(&mut blend, 22, 6);
    put_ref(&mut blend, 24, 1);
    put_f64(&mut blend, 26, -0.003);
    put_f64(&mut blend, 34, 0.003);
    put_f64(&mut blend, 42, 1.0);
    put_f64(&mut blend, 50, 1.0);
    for at in [58, 60, 62, 64] {
        put_ref(&mut blend, at, 1);
    }
    stream.extend(blend);
    stream
}

fn trimmed_topology_partition_stream() -> Vec<u8> {
    let mut stream = topology_partition_stream();
    let edge = stream
        .windows(4)
        .position(|window| window == [0, 16, 0, 8])
        .expect("edge record");
    put_ref(&mut stream, edge + 24, 12);
    let mut trim = record(133, 85);
    put_ref(&mut trim, 2, 12);
    trim[18] = b'+';
    put_ref(&mut trim, 19, 9);
    put_f64(&mut trim, 69, 0.000_25);
    put_f64(&mut trim, 77, 0.000_75);
    // The closed edge's single vertex sits at the trim range's midpoint on the
    // basis line so both trimmed endpoints fall inside the edge's stored
    // 0.3 mm tolerance; the point record is the topology stream's last
    // 40 bytes, before the trim record is appended.
    let point_vec = stream.len() - 40 + 16;
    put_vec3(&mut stream, point_vec, [0.000_5, 0.0, 0.0]);
    stream.extend(trim);
    stream
}

fn variable_status_framed_deltas_stream() -> Vec<u8> {
    let mut stream = DELTAS_PREAMBLE.to_vec();
    stream.extend_from_slice(&15u16.to_be_bytes());
    stream.extend_from_slice(&(-100i16).to_be_bytes());
    stream.extend_from_slice(&0u16.to_be_bytes());
    stream.extend_from_slice(&8u32.to_be_bytes());
    for reference in [1u16, 2, 3, 4] {
        stream.extend_from_slice(&reference.to_be_bytes());
        stream.push(1);
    }
    stream.extend_from_slice(&17u16.to_be_bytes());
    stream.extend_from_slice(&101u16.to_be_bytes());
    stream.extend_from_slice(&9u32.to_be_bytes());
    for reference in [1u16, 2] {
        stream.extend_from_slice(&reference.to_be_bytes());
        stream.push(1);
    }
    stream
}
#[test]
fn unique_candidate_filter_reuses_input_storage() {
    let candidates = [9, 7, 2, 7, 4, 7]
        .into_iter()
        .enumerate()
        .map(|(index, xmt)| NodeCandidate {
            kind: NodeKind::Point,
            xmt: crate::xmt::NonNullXmt::try_from(xmt).unwrap(),
            pos: 40 * index,
            end: 40 * (index + 1),
            shift: index % 2,
        })
        .collect::<Vec<_>>();
    let storage = candidates.as_ptr();
    let capacity = candidates.capacity();
    let selected = Graph::select_unique_candidates(candidates);
    assert_eq!(selected.as_ptr(), storage);
    assert_eq!(selected.capacity(), capacity);
    assert_eq!(
        selected
            .iter()
            .map(|node| (node.xmt(), node.pos, node.end, node.shift))
            .collect::<Vec<_>>(),
        [(2, 80, 120, 0), (4, 160, 200, 0), (9, 0, 40, 0)]
    );
}

#[test]
fn unique_candidate_identity_includes_the_record_kind() {
    let point = NodeCandidate {
        kind: NodeKind::Point,
        xmt: crate::xmt::NonNullXmt::try_from(9).unwrap(),
        pos: 0,
        end: 40,
        shift: 0,
    };
    let line = NodeCandidate {
        kind: NodeKind::Line,
        pos: 40,
        end: 80,
        ..point
    };
    let selected = Graph::select_unique_candidates(vec![point, line]);
    assert_eq!(selected.len(), 2);
    assert!(selected
        .iter()
        .any(|node| node.kind == point.kind && node.pos == point.pos));
    assert!(selected
        .iter()
        .any(|node| node.kind == line.kind && node.pos == line.pos));
}

#[test]
fn topology_rejects_shell_with_broken_face_ownership_chain() {
    let valid = topology_partition_stream();
    let graph = Graph::parse(&valid, &FixtureLayout);
    assert_eq!(graph.body_shape_shells().count(), 1);

    let mut broken = valid;
    let face = broken
        .windows(2)
        .position(|window| window == [0, 14])
        .expect("face record");
    put_ref(&mut broken, face + 24, 99);
    assert!(Graph::parse(&broken, &FixtureLayout)
        .body_shape_shells()
        .next()
        .is_none());

    let mut independent_previous = topology_partition_stream();
    let face = independent_previous
        .windows(2)
        .position(|window| window == [0, 14])
        .expect("face record");
    put_ref(&mut independent_previous, face + 20, 99);
    assert_eq!(
        Graph::parse(&independent_previous, &FixtureLayout)
            .body_shape_shells()
            .count(),
        1
    );
}

/// The offset of the one record of `tag` with identity `xmt`.
fn record_at(stream: &[u8], tag: u8, xmt: u8) -> usize {
    stream
        .windows(4)
        .position(|window| window == [0, tag, 0, xmt])
        .expect("record")
}

#[test]
fn a_shell_defines_a_body_shape_whatever_its_attribute_field_holds() {
    for attributes in [1, 40] {
        let mut stream = topology_partition_stream();
        let shell = record_at(&stream, 13, 3);
        put_ref(&mut stream, shell + 8, attributes);
        let graph = Graph::parse(&stream, &FixtureLayout);
        let shells = graph.body_shape_shells().collect::<Vec<_>>();
        assert_eq!(shells.len(), 1, "attributes={attributes}");
        assert_eq!(graph.shell_face_xmts(shells[0]), Some(vec![4]));
        assert_eq!(graph.shell_owner_body(shells[0]), Some(2));
        assert_eq!(graph.shell_refusal(), None);

        // A null BODY reference leaves the BODY that the REGION names.
        put_ref(&mut stream, shell + 10, 1);
        let region = record_at(&stream, 19, 12);
        put_ref(&mut stream, region + 10, 2);
        let graph = Graph::parse(&stream, &FixtureLayout);
        assert_eq!(graph.body_shape_shells().count(), 0);
        let shells = graph.projected_shells();
        assert_eq!(shells.len(), 1, "attributes={attributes}");
        assert_eq!(graph.shell_owner_body(shells[0]), Some(2));
    }
}

#[test]
fn a_refused_shell_with_attributes_states_the_condition_it_breaks() {
    for (offset, value, defect) in [
        (10, 1, ShellDefect::Body),
        (14, 99, ShellDefect::FaceChain),
        (16, 8, ShellDefect::WireMembers),
        (18, 10, ShellDefect::WireMembers),
        (20, 1, ShellDefect::Region),
    ] {
        let mut stream = topology_partition_stream();
        let shell = record_at(&stream, 13, 3);
        put_ref(&mut stream, shell + 8, 40);
        put_ref(&mut stream, shell + offset, value);
        let graph = Graph::parse(&stream, &FixtureLayout);
        assert_eq!(graph.projected_shells().len(), 0, "offset={offset}");
        assert_eq!(
            graph.shell_refusal(),
            Some(ShellRefusal::Refused {
                shell_xmt: 3,
                defect,
                others: 0,
            }),
            "offset={offset}"
        );
        assert_eq!(graph.stated_face_count(), 1);
    }
}

#[test]
fn a_stream_with_faces_and_no_shell_states_the_absent_shell() {
    let mut stream = topology_partition_stream();
    let shell = record_at(&stream, 13, 3);
    stream.drain(shell..shell + 24);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.kind_count(NodeKind::Shell), 0);
    assert_eq!(graph.stated_face_count(), 1);
    assert_eq!(graph.shell_refusal(), Some(ShellRefusal::Absent));
}

#[test]
fn topology_accepts_high_node_identity_among_low_identity_neighbors() {
    let mut stream = topology_partition_stream();
    let initial_graph = Graph::parse(&stream, &FixtureLayout);
    let face = initial_graph.get(NodeKind::Face, 4).unwrap();
    let node_id_offset = face.pos() + 4 + face.shift;
    stream[node_id_offset..node_id_offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());

    let graph = Graph::parse(&stream, &FixtureLayout);

    assert_eq!(
        graph.get(NodeKind::Face, 4).and_then(Node::node_id),
        Some(u32::MAX)
    );
    assert_eq!(graph.body_shape_face_count(), 1);
    assert!(graph.has_complete_body_topology());
}

#[test]
fn topology_rejects_unreferenced_high_identity_carrier() {
    let mut stream = topology_partition_stream();
    let plane_pos = stream
        .windows(4)
        .position(|window| window == [0, 50, 0, 6])
        .unwrap();
    let mut unreferenced = stream[plane_pos..plane_pos + 91].to_vec();
    put_ref(&mut unreferenced, 2, 99);
    unreferenced[4..8].copy_from_slice(&u32::MAX.to_be_bytes());
    stream.extend(unreferenced);
    let line_pos = stream
        .windows(4)
        .position(|window| window == [0, 30, 0, 9])
        .unwrap();
    let mut successor = stream[line_pos..line_pos + 67].to_vec();
    put_ref(&mut successor, 2, 100);
    stream.extend(successor);

    let graph = Graph::parse(&stream, &FixtureLayout);

    assert!(graph.get(NodeKind::Plane, 99).is_none());
    assert!(graph.get(NodeKind::Line, 100).is_some());
    assert!(graph.has_complete_body_topology());
}

#[test]
fn topology_admits_high_identity_region_from_shell_ownership() {
    let mut stream = topology_partition_stream();
    let initial_graph = Graph::parse(&stream, &FixtureLayout);
    let region = initial_graph.get(NodeKind::Region, 12).unwrap();
    let node_id_offset = region.pos + 4 + region.shift;
    stream[node_id_offset..node_id_offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());

    let graph = Graph::parse(&stream, &FixtureLayout);

    assert_eq!(
        graph.get(NodeKind::Region, 12).and_then(Node::node_id),
        Some(u32::MAX)
    );
    assert!(graph.has_complete_body_topology());
}

#[test]
fn topology_resolves_kernel_node_identity_only_within_one_unique_family() {
    let mut stream = topology_partition_stream();
    let graph = Graph::parse(&stream, &FixtureLayout);
    let face = graph.get(NodeKind::Face, 4).unwrap();
    let node_id = face.node_id().unwrap();
    assert_eq!(
        graph.unique_xmt_by_node_id(NodeKind::Face, node_id),
        Some(4)
    );
    assert_eq!(
        graph.unique_xmt_by_node_id(NodeKind::Edge, node_id),
        Some(8)
    );

    let mut duplicate = face.bytes.clone();
    duplicate[3] = 39;
    stream.extend(duplicate);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph.get(NodeKind::Face, 39).and_then(Node::node_id),
        Some(node_id)
    );
    assert_eq!(graph.unique_xmt_by_node_id(NodeKind::Face, node_id), None);
}

#[test]
fn a_query_sense_fin_of_the_edge_form_has_no_reading() {
    let mut bytes = record(17, 23);
    for offset in [4, 6, 8, 10, 12, 14, 16, 18, 20] {
        put_ref(&mut bytes, offset, 2);
    }
    bytes[22] = b'?';
    let node = Node {
        kind: NodeKind::Fin,
        xmt: crate::xmt::NonNullXmt::try_from(2).unwrap(),
        pos: 0,
        end: bytes.len(),
        shift: 0,
        bytes,
    };
    assert!(node.fin_fields().is_none());
    assert!(node.vertex_loop_fin_fields().is_none());
}

#[test]
fn topology_accepts_fixed_record_envelope_escape() {
    let mut stream = topology_partition_stream();
    let fin = stream
        .windows(4)
        .position(|window| window == [0, 17, 0, 7])
        .expect("fin record");
    stream.insert(fin + 2, 0xff);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph
            .get(NodeKind::Fin, 7)
            .unwrap()
            .attribute_field_offset(),
        Some(fin + 5)
    );
    assert_eq!(graph.face_loop_rings(4).unwrap().len(), 1);
}

#[test]
fn topology_prefers_escaped_body_shape_over_direct_extended_xmt() {
    let mut stream = topology_partition_stream();
    let shell = stream
        .windows(4)
        .position(|window| window == [0, 13, 0, 3])
        .expect("shell record");
    stream.insert(shell + 2, 0xff);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.get(NodeKind::Shell, 3).map(Node::pos), Some(shell));
    assert_eq!(graph.body_shape_shells().count(), 1);
    assert_eq!(graph.body_shape_face_count(), 1);
}

#[test]
fn topology_iterates_each_record_family_in_physical_order() {
    let mut stream = Vec::new();
    for (xmt, x) in [(77, 0.01), (3, 0.02)] {
        let mut point = record(29, 40);
        put_ref(&mut point, 2, xmt);
        put_vec3(&mut point, 16, [x, 0.0, 0.0]);
        stream.extend(point);
    }

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph
            .of_kind(NodeKind::Point)
            .map(Node::xmt)
            .collect::<Vec<_>>(),
        vec![77, 3]
    );
}

#[test]
fn topology_invalid_candidate_cannot_shadow_later_valid_record() {
    let mut stream = record(14, 39);
    put_ref(&mut stream, 2, 4);
    stream.extend(topology_partition_stream());

    let graph = Graph::parse(&stream, &FixtureLayout);
    let face = graph.get(NodeKind::Face, 4).expect("valid later FACE");
    assert!(face.pos() >= 39);
    assert!(face.face_fields().is_some());
}

#[test]
fn topology_selects_one_candidate_at_an_ambiguous_record_offset() {
    let mut stream = [0; 26].to_vec();
    stream[..7].copy_from_slice(&[0, 12, 0xff, 0xfe, 0x00, 0x02, 0x01]);
    let mut successor = record(12, 24);
    put_ref(&mut successor, 2, 3);
    stream.extend_from_slice(&successor);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.of_kind(NodeKind::Body).count(), 2);
    assert_eq!(graph.at_pos(0).map(Node::xmt), Some(65_536));
    assert_eq!(graph.at_pos(26).map(Node::xmt), Some(3));
}

#[test]
fn topology_disambiguates_direct_large_index_from_escaped_compact_record() {
    let mut stream = [0; 25].to_vec();
    stream[..6].copy_from_slice(&[0, 17, 0xff, 0x7f, 0x00, 0x01]);
    for index in 0..8 {
        put_ref(&mut stream, 6 + index * 2, 2);
    }
    stream[22..24].copy_from_slice(b"++");
    stream[24] = b'+';

    let mut successor = record(17, 23);
    put_ref(&mut successor, 2, 7);
    for index in 0..9 {
        put_ref(&mut successor, 4 + index * 2, 2);
    }
    successor[22] = b'+';
    stream.extend_from_slice(&successor);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.at_pos(0).map(Node::xmt), Some(32_896));
    assert_eq!(graph.at_pos(0).map(Node::end), Some(25));
    assert_eq!(graph.at_pos(25).map(Node::xmt), Some(7));

    let mut ambiguous = stream[..25].to_vec();
    ambiguous.extend_from_slice(&[0; 5]);
    assert!(Graph::parse(&ambiguous, &FixtureLayout).at_pos(0).is_none());
}

#[test]
fn topology_rejects_duplicate_fixed_record_identity() {
    let mut first = record(29, 40);
    put_ref(&mut first, 2, 11);
    put_vec3(&mut first, 16, [0.01, 0.02, 0.03]);
    let mut duplicate = record(29, 40);
    put_ref(&mut duplicate, 2, 11);
    put_vec3(&mut duplicate, 16, [0.04, 0.05, 0.06]);
    first.extend(duplicate);

    let graph = Graph::parse(&first, &FixtureLayout);
    assert!(graph.get(NodeKind::Point, 11).is_none());
    assert!(graph.of_kind(NodeKind::Point).next().is_none());
}

#[test]
fn topology_rejects_duplicate_identity_instead_of_preferring_body_shape() {
    let mut stream = topology_partition_stream();
    let mut duplicate = record(13, 24);
    put_ref(&mut duplicate, 2, 3);
    put_ref(&mut duplicate, 8, 2);
    put_ref(&mut duplicate, 10, 2);
    put_ref(&mut duplicate, 12, 2);
    put_ref(&mut duplicate, 14, 4);
    put_ref(&mut duplicate, 16, 0);
    put_ref(&mut duplicate, 18, 0);
    put_ref(&mut duplicate, 20, 12);
    put_ref(&mut duplicate, 22, 0);
    stream.extend(duplicate);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(graph.get(NodeKind::Shell, 3).is_none());
}

#[test]
fn topology_rejects_overlapping_candidates_without_ranking() {
    let first = NodeCandidate {
        kind: NodeKind::Point,
        xmt: crate::xmt::NonNullXmt::try_from(11).unwrap(),
        pos: 0,
        shift: 0,
        end: 24,
    };
    let second = NodeCandidate {
        kind: NodeKind::Point,
        xmt: crate::xmt::NonNullXmt::try_from(12).unwrap(),
        pos: 8,
        shift: 0,
        end: 32,
    };

    assert!(
        Graph::select_non_overlapping_candidates(&[], vec![first, second], &FixtureLayout)
            .is_empty()
    );
}

#[test]
fn topology_admits_disjoint_bounded_records_in_one_overlap_cluster() {
    let mut member = record(91, 20);
    put_ref(&mut member, 2, 30);
    put_ref(&mut member, 8, 31);
    put_ref(&mut member, 10, 4);
    for at in [12, 14, 16, 18] {
        put_ref(&mut member, at, 1);
    }
    let mut stream = [0xaa; 39].to_vec();
    stream.extend(member);
    stream.extend([0xaa; 39]);
    let face = |xmt, pos| NodeCandidate {
        kind: NodeKind::Face,
        xmt: crate::xmt::NonNullXmt::try_from(xmt).unwrap(),
        pos,
        shift: 0,
        end: pos + 39,
    };
    let spanning = NodeCandidate {
        kind: NodeKind::Edge,
        xmt: crate::xmt::NonNullXmt::try_from(40).unwrap(),
        pos: 20,
        shift: 0,
        end: 70,
    };

    let selected = Graph::select_non_overlapping_candidates(
        &stream,
        vec![face(4, 0), spanning, face(5, 59)],
        &FixtureLayout,
    );
    assert_eq!(
        selected.iter().map(|node| node.xmt()).collect::<Vec<_>>(),
        [4, 5]
    );
}

#[test]
fn topology_bounds_a_record_at_the_type_38_schema_header() {
    let mut stream = [0xaa; 91].to_vec();
    stream.extend_from_slice(TYPE_38_SCHEMA_HEADER);
    stream.extend([0xaa; 8]);
    let plane = NodeCandidate {
        kind: NodeKind::Plane,
        xmt: crate::xmt::NonNullXmt::try_from(6).unwrap(),
        pos: 0,
        shift: 0,
        end: 91,
    };
    let embedded = NodeCandidate {
        kind: NodeKind::Vertex,
        xmt: crate::xmt::NonNullXmt::try_from(19).unwrap(),
        pos: 11,
        shift: 0,
        end: 39,
    };

    let selected =
        Graph::select_non_overlapping_candidates(&stream, vec![plane, embedded], &FixtureLayout);
    assert_eq!(
        selected.iter().map(|node| node.xmt()).collect::<Vec<_>>(),
        [6]
    );
}

#[test]
fn topology_ownership_candidate_cannot_suppress_typed_candidate() {
    let mut face = record(14, 39);
    put_ref(&mut face, 2, 4);
    put_f64(&mut face, 10, 0.000_2);
    put_ref(&mut face, 18, 1);
    put_ref(&mut face, 20, 1);
    put_ref(&mut face, 22, 1);
    put_ref(&mut face, 24, 3);
    put_ref(&mut face, 26, 6);
    face[28] = b'+';

    let mut stream = vec![0, 12];
    stream.extend(face);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(graph.get(NodeKind::Face, 4).is_some());
    assert!(graph.get(NodeKind::Body, 14).is_none());
}

#[test]
fn topology_resolves_ownership_overlap_before_duplicate_identity() {
    let mut outer = record(12, 24);
    put_ref(&mut outer, 2, 7);
    outer[8..10].copy_from_slice(&[0, 12]);
    put_ref(&mut outer, 10, 7);
    let mut successor = record(12, 24);
    put_ref(&mut successor, 2, 8);

    let mut stream = outer;
    stream.extend(successor);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.get(NodeKind::Body, 7).map(Node::pos), Some(0));
    assert_eq!(graph.get(NodeKind::Body, 8).map(Node::pos), Some(24));
}

#[test]
fn topology_retains_non_overlapping_ownership_records() {
    let graph = Graph::parse(&topology_partition_stream(), &FixtureLayout);

    assert!(graph.get(NodeKind::Body, 2).is_some());
    assert!(graph.get(NodeKind::Region, 12).is_some());
}

#[test]
fn topology_resolves_overlap_before_duplicate_identity() {
    let stream = [0; 40].to_vec();
    let outer = NodeCandidate {
        kind: NodeKind::Point,
        xmt: crate::xmt::NonNullXmt::try_from(11).unwrap(),
        pos: 0,
        shift: 0,
        end: 40,
    };
    let embedded = NodeCandidate {
        kind: NodeKind::Point,
        xmt: crate::xmt::NonNullXmt::try_from(11).unwrap(),
        pos: 8,
        shift: 0,
        end: 32,
    };

    assert!(Graph::select_unique_candidates(vec![outer, embedded]).is_empty());
    let selected = Graph::select_unique_candidates(Graph::select_non_overlapping_candidates(
        &stream,
        vec![outer, embedded],
        &FixtureLayout,
    ));
    assert_eq!(selected.len(), 1);
    assert_eq!(selected[0].pos, outer.pos);
    assert_eq!(selected[0].end(), outer.end());
}

#[test]
fn topology_rejects_status_framed_delta_as_fixed_record() {
    let graph = Graph::parse(&variable_status_framed_deltas_stream(), &FixtureLayout);

    assert!(graph.of_kind(NodeKind::Loop).next().is_none());
}

#[test]
fn topology_reference_views_reserve_only_one_as_null() {
    for raw in [0_u16, 1, 2, 32_767] {
        for (kind, len, offsets, sense) in [
            (NodeKind::Face, 39, &[8, 18, 20, 22, 24, 26][..], Some(28)),
            (
                NodeKind::Edge,
                32,
                &[8, 18, 20, 22, 24, 26, 28, 30][..],
                None,
            ),
            (
                NodeKind::Shell,
                24,
                &[8, 10, 12, 14, 16, 18, 20, 22][..],
                None,
            ),
            (NodeKind::Loop, 16, &[8, 10, 12, 14][..], None),
            (
                NodeKind::Fin,
                23,
                &[4, 6, 8, 10, 12, 14, 16, 18, 20][..],
                Some(22),
            ),
            (NodeKind::Vertex, 28, &[8, 10, 12, 14, 16][..], None),
        ] {
            let mut bytes = [0].repeat(len);
            for &offset in offsets {
                put_ref(&mut bytes, offset, raw);
            }
            if let Some(offset) = sense {
                bytes[offset] = b'+';
            }
            let node = Node {
                kind,
                xmt: crate::xmt::NonNullXmt::try_from(2).unwrap(),
                pos: 0,
                end: bytes.len(),
                shift: 0,
                bytes,
            };
            let references = match kind {
                NodeKind::Face => {
                    let f = node.face_fields().unwrap();
                    vec![f.attributes, f.next_face, f.loop_xmt, f.shell, f.surface]
                }
                NodeKind::Edge => {
                    let f = node.edge_fields().unwrap();
                    vec![f.attributes, f.fin, f.curve]
                }
                NodeKind::Shell => {
                    let f = node.shell_fields().unwrap();
                    vec![
                        f.attributes,
                        f.body,
                        f.next_shell,
                        f.first_face,
                        f.sentinel_0,
                        f.sentinel_1,
                        f.region,
                        f.last_face,
                    ]
                }
                NodeKind::Loop => {
                    let f = node.loop_fields().unwrap();
                    vec![f.attributes, f.fin, f.face, f.next_loop]
                }
                NodeKind::Fin => {
                    let f = node.fin_fields().unwrap();
                    vec![
                        f.attributes,
                        f.loop_xmt,
                        f.forward,
                        f.backward,
                        f.vertex,
                        f.edge,
                        f.other,
                        f.curve_xmt,
                    ]
                }
                NodeKind::Vertex => {
                    let f = node.vertex_fields().unwrap();
                    vec![f.attributes, f.point]
                }
                _ => panic!("topology reference family"),
            };
            for reference in references {
                assert_eq!(
                    reference.map(u32::from),
                    (raw != 1).then_some(u32::from(raw))
                );
            }
        }
    }
}

#[test]
fn shell_census_work_does_not_scan_unrelated_record_kinds() {
    let mut stream = topology_partition_stream();
    for xmt in 100..1100 {
        let mut point = record(29, 40);
        put_ref(&mut point, 2, xmt);
        put_vec3(&mut point, 16, [0.01, 0.02, 0.03]);
        stream.extend(point);
    }
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.kind_count(NodeKind::Face), 1);
    assert_eq!(graph.kind_count(NodeKind::Point), 1001);

    let shells: Vec<_> = graph.body_shape_shells().collect();
    assert_eq!(shells.len(), 1);
    assert_eq!(graph.body_shape_face_count(), 1);
    assert_eq!(graph.shell_face_xmts(shells[0]), Some(vec![4]));
    assert_eq!(graph.of_kind(NodeKind::Face).count(), 1);
}

#[test]
fn topology_nodes_retain_the_admitted_header_identity_and_source_span() {
    let bytes = topology_partition_stream();
    let graph = Graph::parse(&bytes, &FixtureLayout);
    for node in graph.nodes.values() {
        let cloned = node.clone();
        let (identity, _) =
            crate::xt::framing::read_xmt(&cloned.bytes, 2 + usize::from(cloned.bytes[2] == 0xff))
                .unwrap();
        assert_eq!(cloned.xmt(), identity);
        assert!(cloned.xmt() > 1);
        assert_eq!(cloned.end(), cloned.pos() + cloned.bytes.len());
        assert_eq!(&bytes[cloned.pos()..cloned.end()], cloned.bytes.as_slice());
        if let Some(offset) = cloned.attribute_field_offset() {
            assert!((cloned.pos()..cloned.end()).contains(&offset));
        }
    }
}

#[test]
fn topology_field_tolerances_require_finite_native_values() {
    let bytes = topology_partition_stream();
    let graph = Graph::parse(&bytes, &FixtureLayout);
    for (kind, identity, offset) in [
        (NodeKind::Face, 4, 10),
        (NodeKind::Edge, 8, 10),
        (NodeKind::Vertex, 10, 18),
    ] {
        let mut node = graph.get(kind, identity).unwrap().clone();
        for value in [
            -1.0,
            0.0,
            f64::MAX,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ] {
            put_f64(&mut node.bytes, offset, value);
            let tolerance = match kind {
                NodeKind::Face => node.face_fields().map(FaceFields::tolerance),
                NodeKind::Edge => node.edge_fields().map(EdgeFields::tolerance),
                NodeKind::Vertex => node.vertex_fields().map(VertexFields::tolerance),
                _ => panic!("test family"),
            };
            if value.is_finite() {
                assert_eq!(tolerance, Some(value));
            } else {
                assert_eq!(tolerance, None);
            }
        }
    }
    assert!(graph
        .unique_curve_edge_witness(9)
        .unwrap()
        .tolerance()
        .is_finite());
}

#[test]
fn ownership_admission_matches_pairwise_overlap() {
    let span = |kind, xmt: u32, pos: usize, len: usize| NodeCandidate {
        kind,
        xmt: crate::xmt::NonNullXmt::try_from(xmt).unwrap(),
        pos,
        end: pos + len,
        shift: 0,
    };
    // Typed spans in key order, with one long span that reaches past later
    // starts, so the admission cannot rely on sorted or disjoint input.
    let mut selected = Vec::new();
    for index in 0..1024_usize {
        let xmt = u32::try_from(1024 - index).unwrap() + 1;
        selected.push(span(NodeKind::Point, xmt, 97 * index, 40 + index % 7));
    }
    selected.push(span(NodeKind::Line, 2, 20_000, 9_000));
    let ownership = (0..1024_usize)
        .map(|index| {
            let xmt = u32::try_from(index).unwrap() + 2;
            span(NodeKind::Body, xmt, 13 * index * 7 + 40, 24)
        })
        .collect::<Vec<_>>();

    let pairwise = ownership
        .iter()
        .copied()
        .filter(|candidate| {
            selected
                .iter()
                .all(|typed| !(typed.pos < candidate.end && candidate.pos < typed.end))
        })
        .collect::<Vec<_>>();
    let admitted = Graph::admit_disjoint_ownership(ownership, &selected);
    assert!(!admitted.is_empty() && admitted.len() < 1024);
    assert_eq!(admitted, pairwise);
}

/// A body-shape SHELL whose first FACE is `face`; `last_face` 1 is null.
fn shell_record(xmt: u16, face: u16, last_face: u16) -> Vec<u8> {
    let mut shell = record(13, 24);
    put_ref(&mut shell, 2, xmt);
    for (at, value) in [(8, 1), (10, 2), (12, 1), (14, face), (16, 1), (18, 1)] {
        put_ref(&mut shell, at, value);
    }
    put_ref(&mut shell, 20, 12);
    put_ref(&mut shell, 22, last_face);
    shell
}

fn face_record(xmt: u16, next_face: u16, shell: u16) -> Vec<u8> {
    let mut face = record(14, 39);
    put_ref(&mut face, 2, xmt);
    put_f64(&mut face, 10, 0.000_2);
    for (at, value) in [
        (8, 1),
        (18, next_face),
        (20, 1),
        (22, 5),
        (24, shell),
        (26, 6),
    ] {
        put_ref(&mut face, at, value);
    }
    face[28] = b'+';
    face
}

// Fixture identities stay in 0x0100..=0x09ff: no high byte is a record tag,
// so no reference field frames a second record.
#[test]
fn cyclic_shell_face_chains_are_rejected_in_one_lap() {
    const SHELLS: u16 = 1024;
    let mut stream = Vec::new();
    for index in 0..SHELLS {
        let (shell, face) = (0x100 + 2 * index, 0x101 + 2 * index);
        stream.extend(shell_record(shell, face, 1));
        stream.extend(face_record(face, face, shell));
    }
    stream.extend(shell_record(0x900, 0x901, 1));
    stream.extend(face_record(0x901, 0x902, 0x900));
    stream.extend(face_record(0x902, 1, 0x900));

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.kind_count(NodeKind::Shell), usize::from(SHELLS) + 1);
    let shells = graph.body_shape_shells().collect::<Vec<_>>();
    assert_eq!(shells.len(), 1);
    assert_eq!(shells[0].xmt(), 0x900);
    assert_eq!(graph.body_shape_face_count(), 2);
    assert_eq!(graph.shell_face_xmts(shells[0]), Some(vec![0x901, 0x902]));
}

#[test]
fn last_face_shells_count_their_faces_from_the_shell_index() {
    const SHELLS: u16 = 512;
    let mut stream = Vec::new();
    for index in 0..SHELLS {
        let (shell, face) = (0x100 + 3 * index, 0x101 + 3 * index);
        stream.extend(shell_record(shell, face, face));
        stream.extend(face_record(face, 1, shell));
        stream.extend(face_record(face + 1, 1, shell));
    }

    let graph = Graph::parse(&stream, &FixtureLayout);
    let shells = graph.body_shape_shells().collect::<Vec<_>>();
    assert_eq!(shells.len(), usize::from(SHELLS));
    assert_eq!(graph.body_shape_face_count(), 2 * usize::from(SHELLS));
    for shell in shells {
        let face = shell.xmt() + 1;
        assert_eq!(graph.shell_face_xmts(shell), Some(vec![face, face + 1]));
    }
}

#[test]
fn identical_domain_selection_materializes_node_payloads_once() {
    let mut stream = Vec::new();
    for xmt in 100..200 {
        let mut point = record(29, 40);
        put_ref(&mut point, 2, xmt);
        put_vec3(&mut point, 16, [0.01, 0.02, 0.03]);
        stream.extend(point);
    }
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.kind_count(NodeKind::Point), 100);
    for xmt in 100..200 {
        assert!(graph.get(NodeKind::Point, xmt).is_some());
    }
}

#[test]
fn edge_endpoint_witness_uses_partner_and_only_null_falls_back() {
    use cadmpeg_ir::math::Point3;

    for (partner, point, expected_end) in [
        (20, 22, Some(Point3::new(40.0, 50.0, 60.0))),
        (1, 22, Some(Point3::new(10.0, 20.0, 30.0))),
        (0, 22, None),
        (99, 22, None),
        (20, 99, None),
    ] {
        let mut stream = topology_partition_stream();
        let first_fin = stream.windows(4).position(|w| w == [0, 17, 0, 7]).unwrap();
        put_ref(&mut stream, first_fin + 14, partner);
        let mut fin = record(17, 23);
        put_ref(&mut fin, 2, 20);
        put_ref(&mut fin, 6, 1); // dummy partner has no loop
        put_ref(&mut fin, 8, 20);
        put_ref(&mut fin, 10, 20);
        put_ref(&mut fin, 12, 21);
        put_ref(&mut fin, 14, 7);
        put_ref(&mut fin, 16, 8);
        put_ref(&mut fin, 18, 9);
        fin[22] = b'-';
        stream.extend(fin);
        let mut vertex = record(18, 28);
        put_ref(&mut vertex, 2, 21);
        put_ref(&mut vertex, 16, point);
        put_f64(&mut vertex, 18, 0.000_1);
        stream.extend(vertex);
        let mut position = record(29, 40);
        put_ref(&mut position, 2, 22);
        put_ref(&mut position, 10, 21);
        put_vec3(&mut position, 16, [0.04, 0.05, 0.06]);
        stream.extend(position);
        crate::test_support::with_decode_context(|_ctx| {
            let graph = Graph::parse(&stream, &FixtureLayout);
            let witness = graph.unique_curve_edge_witness(9);
            assert_eq!(
                witness.map(|w| w.endpoints[1].get()),
                expected_end,
                "partner={partner}, point={point}"
            );
            if let Some(witness) = witness {
                assert_eq!(witness.endpoints[0].get(), Point3::new(10.0, 20.0, 30.0));
            }
        });
    }
}

fn analytic_points(stream: &[u8]) -> Vec<cadmpeg_ir::units::FinitePoint3> {
    crate::xt::carrier::points(&FixtureLayout, stream)
}

#[test]
fn offset_surface_accepts_unbounded_representable_distance() {
    let mut stream = offset_surface_topology_partition_stream();
    let offset = stream
        .windows(4)
        .position(|window| window == [0, 60, 0, 12])
        .expect("offset record");
    put_f64(&mut stream, offset + 23, 1_001.0);
    let surfaces = offset_surfaces(&stream, &FixtureLayout);
    let [surface] = surfaces.as_slice() else {
        panic!("offset surface")
    };
    assert_eq!(surface.state.distance().get(), 1_001_000.0);

    put_f64(&mut stream, offset + 23, f64::INFINITY);
    assert!(offset_surfaces(&stream, &FixtureLayout).is_empty());

    put_f64(&mut stream, offset + 23, f64::MAX);
    assert!(offset_surfaces(&stream, &FixtureLayout).is_empty());
}

#[test]
fn offset_surface_envelope_does_not_consume_the_following_record() {
    let mut stream = offset_surface_topology_partition_stream();
    let offset_end = stream.len();
    let mut point = record(29, 40);
    put_ref(&mut point, 2, 20);
    put_vec3(&mut point, 16, [0.001, 0.002, 0.003]);
    stream.extend(point);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph.get(NodeKind::OffsetSurface, 12).map(Node::end),
        Some(offset_end)
    );
    assert!(graph.get(NodeKind::Point, 20).is_some());
}

#[test]
fn blend_surface_admits_an_edge_canal_and_requires_equal_range_magnitudes() {
    let mut stream = blend_surface_topology_partition_stream();
    let blend = stream
        .windows(4)
        .position(|window| window == [0, 56, 0, 12])
        .expect("blend record");
    put_f64(&mut stream, blend + 26, 0.0);
    put_f64(&mut stream, blend + 34, 0.0);
    let edge = blend_surfaces(&stream, &FixtureLayout);
    assert_eq!(edge.len(), 1, "two zero ranges state the edge canal");
    assert_eq!(edge[0].state.offsets(), [0.0, 0.0]);

    put_f64(&mut stream, blend + 26, 0.5e-9);
    assert!(blend_surfaces(&stream, &FixtureLayout).is_empty());

    put_f64(&mut stream, blend + 26, f64::MAX);
    put_f64(&mut stream, blend + 34, f64::MAX);
    assert!(blend_surfaces(&stream, &FixtureLayout).is_empty());
}

#[test]
fn trimmed_curves_reject_nonfinite_endpoint_witnesses() {
    let mut stream = trimmed_topology_partition_stream();
    let trim = stream
        .windows(4)
        .position(|window| window == [0, 133, 0, 12])
        .expect("trimmed curve");
    put_f64(&mut stream, trim + 21, f64::NAN);
    assert!(trimmed_curves(&stream, &FixtureLayout).is_empty());

    put_f64(&mut stream, trim + 21, f64::MAX);
    assert!(trimmed_curves(&stream, &FixtureLayout).is_empty());
}

#[test]
fn graph_owned_point_has_no_scanner_magnitude_limit() {
    let mut stream = topology_partition_stream();
    let point = stream
        .windows(4)
        .position(|window| window == [0, 29, 0, 11])
        .expect("point record");
    put_vec3(&mut stream, point + 16, [1_001.0, f64::from_bits(1), 0.0]);

    assert_eq!(analytic_points(&stream).len(), 1);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph
            .get(NodeKind::Point, 11)
            .and_then(Node::point_position)
            .map(cadmpeg_ir::units::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(
            1_001_000.0,
            f64::from_bits(1) * 1000.0,
            0.0,
        ))
    );

    put_vec3(&mut stream, point + 16, [f64::INFINITY, 0.0, 0.0]);
    assert!(Graph::parse(&stream, &FixtureLayout)
        .get(NodeKind::Point, 11)
        .is_none());
}

#[test]
fn an_unestablished_base_keeps_the_fixed_scan_and_reports_the_base() {
    let fixture = topology_partition_stream();
    let body_start = fixture
        .windows(2)
        .position(|window| window == [0, 12])
        .expect("the fixture opens with a BODY record");
    let description = b": TRANSMIT FILE (partition) created by modeller";
    let schema = b"SCH_TEST_1_9998";
    let mut stream = b"PS".to_vec();
    stream.extend_from_slice(&u32::try_from(description.len()).unwrap().to_be_bytes());
    stream.extend_from_slice(description);
    stream.extend_from_slice(&u32::try_from(schema.len()).unwrap().to_be_bytes());
    stream.extend_from_slice(schema);
    stream.extend_from_slice(&250u16.to_be_bytes());
    stream.extend_from_slice(&0u32.to_be_bytes());
    let body_offset = stream.len();
    stream.extend_from_slice(&fixture[body_start..]);

    let scanned = Graph::parse(&stream, &FixtureLayout);
    let parsed = Graph::parse_source(&stream, &FixtureLayout)
        .expect("the unestablished base parses by fixed scan");
    assert_eq!(
        parsed.unestablished_base(),
        Some(crate::records::UnestablishedBase {
            base: 9998,
            offset: body_offset,
            embedded: true,
        })
    );
    assert!(parsed.node_count() > 1);
    assert_eq!(parsed.node_count(), scanned.node_count());
    assert_eq!(scanned.unestablished_base(), None);
}

/// The first FIN record start in the partition fixture.
fn fixture_fin(stream: &[u8]) -> usize {
    stream
        .windows(2)
        .position(|window| window == [0, 17])
        .expect("the fixture holds one FIN record")
}

#[test]
fn a_missing_next_loop_leaves_the_chain_unresolved_and_the_prefix_readable() {
    let stream = topology_partition_stream();
    let graph = Graph::parse(&stream, &FixtureLayout);
    let rings = graph
        .face_loop_rings(4)
        .expect("the fixture chain resolves");
    let mut cut = stream;
    let loop_ = cut
        .windows(4)
        .position(|window| window == [0, 15, 0, 5])
        .expect("loop record");
    put_ref(&mut cut, loop_ + 14, 99);
    let graph = Graph::parse(&cut, &FixtureLayout);
    assert_eq!(
        graph.face_loop_rings(4),
        Err(FaceLoopFailure::InvalidLoopChain { loop_xmt: 99 })
    );
    assert_eq!(
        graph.face_loop_rings_before(
            4,
            99,
            &std::collections::BTreeSet::new(),
            UnpairedFinLink::Refused
        ),
        Ok(rings)
    );
}

#[test]
fn an_isolated_fin_closes_its_loop_ring() {
    let mut stream = topology_partition_stream();
    let fin = fixture_fin(&stream);
    stream[fin + 16..fin + 18].copy_from_slice(&1u16.to_be_bytes());
    stream[fin + 18..fin + 20].copy_from_slice(&1u16.to_be_bytes());
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.isolated_fin_vertex(7), Some(10));
    assert_eq!(graph.face_loop_rings(4), Ok(vec![(5, vec![7])]));
}

#[test]
fn a_null_edge_fin_that_breaks_the_isolated_shape_is_refused() {
    let mut stream = topology_partition_stream();
    let fin = fixture_fin(&stream);
    stream[fin + 16..fin + 18].copy_from_slice(&1u16.to_be_bytes());
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph.face_loop_rings(4),
        Err(FaceLoopFailure::UnresolvedFinEdge {
            loop_xmt: 5,
            fin_xmt: 7,
            edge_xmt: None,
        })
    );
}

#[test]
fn a_closed_laminar_edge_takes_its_looped_fin_as_the_closed_witness() {
    let mut stream = topology_partition_stream();
    let fin = fixture_fin(&stream);
    put_ref(&mut stream, fin + 12, 1); // null vertex
    put_ref(&mut stream, fin + 14, 20); // partner
    let edge = stream
        .windows(4)
        .position(|window| window == [0, 16, 0, 8])
        .expect("edge record");
    put_ref(&mut stream, edge + 18, 20); // EDGE.fin names the loopless FIN
    let mut loopless = record(17, 23);
    put_ref(&mut loopless, 2, 20);
    for field in [6, 8, 10, 12, 18] {
        put_ref(&mut loopless, field, 1);
    }
    put_ref(&mut loopless, 14, 7);
    put_ref(&mut loopless, 16, 8);
    loopless[22] = b'+';
    stream.extend(loopless);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(graph.closed_null_fin_edge(7));
    assert!(graph.closed_null_fin_edge(20));

    let looped_vertex = stream.windows(4).position(|w| w == [0, 17, 0, 7]).unwrap();
    put_ref(&mut stream, looped_vertex + 12, 10);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(!graph.closed_null_fin_edge(20));
}

#[test]
fn attribute_reference_with_a_high_byte_of_one_does_not_hide_the_real_edge() {
    let mut stream = vec![
        0x00, 0x10, 0x01, 0x20, 0x00, 0x00, 0x01, 0x31, 0x01, 0x22, 0xc2, 0xbc, 0x92, 0x8f, 0x99,
        0x6e, 0x00, 0x00, 0x01, 0x23, 0x01, 0x24, 0x01, 0x1c, 0x01, 0x1d, 0x00, 0x01, 0x00, 0x01,
        0x00, 0x03,
    ];
    stream.extend([
        0x00, 0x51, 0x00, 0x00, 0x00, 0x01, 0x01, 0x22, 0x00, 0x00, 0x01, 0xf7, 0x00, 0x10, 0x01,
        0x20, 0x00, 0x01, 0x00, 0x01, 0x01, 0x11, 0x01, 0x1e, 0x02, 0x4d, 0x00, 0x54, 0x00, 0x00,
        0x00, 0x02, 0x02, 0x4c, 0x32, 0x64, 0x00, 0x00,
    ]);
    let graph = Graph::parse(&stream, &FixtureLayout);
    let edge = graph
        .get(NodeKind::Edge, 288)
        .expect("the real EDGE is kept");
    assert_eq!(edge.pos(), 0);
}

/// A subtype `E` record has the fields of a subtype `R` record, and its edge
/// support is a subtype `R` record with zero offsets: the zero-radius canal of
/// the edge. Both are blend records.
#[test]
fn cliff_edge_blend_and_its_zero_radius_edge_support_are_blend_records() {
    let mut stream = blend_surface_topology_partition_stream();
    let blend = stream
        .windows(4)
        .position(|window| window == [0, 56, 0, 12])
        .expect("blend record");
    stream[blend + 19] = b'E';
    let mut edge_support = record(56, 66);
    put_ref(&mut edge_support, 2, 40);
    edge_support[18] = b'+';
    edge_support[19] = b'R';
    put_ref(&mut edge_support, 20, 6);
    put_ref(&mut edge_support, 22, 6);
    put_ref(&mut edge_support, 24, 41);
    put_f64(&mut edge_support, 42, 1.0);
    put_f64(&mut edge_support, 50, 1.0);
    for at in [58, 60, 62, 64] {
        put_ref(&mut edge_support, at, 1);
    }
    stream.extend(edge_support);

    let graph = Graph::parse(&stream, &FixtureLayout);
    let blends = graph.blend_surfaces();
    assert_eq!(blends.len(), 2);
    assert_eq!((blends[0].xmt, blends[0].subtype), (12, b'E'));
    let edges = blends
        .iter()
        .filter(|blend| blend.state.offsets() == [0.0, 0.0])
        .collect::<Vec<_>>();
    assert_eq!(edges.len(), 1);
    assert_eq!((edges[0].xmt, edges[0].state.spine_xmt()), (40, 41));
}

#[test]
fn schema_text_read_as_an_attribute_record_does_not_hide_the_topology_after_it() {
    let topology = topology_partition_stream();
    let expected_faces = Graph::parse(&topology, &FixtureLayout)
        .of_kind(NodeKind::Face)
        .count();
    assert!(expected_faces > 0);

    let count = 82_196_u32;
    let span = usize::try_from(count).unwrap() * 4;
    let mut stream = vec![0, 0x52];
    stream.extend_from_slice(&count.to_be_bytes());
    stream.extend_from_slice(b"sc");
    stream.extend_from_slice(&topology);
    let padding = 8 + span - stream.len();
    stream.extend_from_slice(&[0].repeat(padding));

    assert_eq!(
        Graph::parse(&stream, &FixtureLayout)
            .of_kind(NodeKind::Face)
            .count(),
        expected_faces
    );
}

fn parse_profile(stream: &[u8]) -> Graph {
    Graph::parse(stream, &crate::xt::layout_profile::ParasolidFixedLayout)
}

#[test]
fn fin_followed_by_an_attribute_record_survives_overlapping_tag_matches() {
    // The FIN's reference bytes also read as other record tags, so only the
    // attribute record at its end identifies the FIN as the owner of those bytes.
    let stream = [
        0x00, 0x11, 0x00, 0x1e, 0x00, 0x01, 0x00, 0x6d, 0x00, 0x1d, 0x00, 0x24, 0x00, 0x0b, 0x00,
        0x1f, 0x00, 0x18, 0x00, 0x01, 0x00, 0x23, 0x2d, 0x00, 0x51, 0x00, 0x00, 0x00, 0x01, 0x00,
        0x52, 0x00, 0x00, 0x00, 0x55, 0x00, 0x51, 0x00, 0x4e, 0x00, 0x01, 0x00, 0x01, 0x00, 0x4f,
        0x00, 0x16, 0x00, 0xbd, 0x00, 0x54, 0x00, 0x00, 0x00, 0x20, 0x00, 0x69, 0x61, 0x38,
    ];
    let graph = parse_profile(&stream);
    let fin = graph
        .get(NodeKind::Fin, 30)
        .and_then(Node::fin_fields)
        .expect("the FIN record is kept");
    assert_eq!(fin.forward.map(u32::from), Some(29));
    assert_eq!(fin.other.map(u32::from), Some(31));
}

#[test]
fn a_tag_match_inside_an_integer_attribute_does_not_duplicate_a_real_vertex() {
    let stream = [
        0x00, 0x12, 0x00, 0x51, 0x00, 0x00, 0x00, 0xbc, 0x00, 0x01, 0x00, 0x53, 0x00, 0x4e, 0x00,
        0x54, 0x00, 0x4f, 0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00, 0x00, 0x03, 0x00, 0x52,
        0x00, 0x00, 0x00, 0x01, 0x01, 0xed, 0x00, 0x00, 0x00, 0x12, 0x00, 0x51, 0x00, 0x00, 0x00,
        0x01, 0x01, 0xee, 0x00, 0x00, 0x01, 0xff, 0x00, 0x10, 0x01, 0x50, 0x01, 0xf0, 0x00, 0x01,
        0x01, 0xf1, 0x01, 0x9f, 0x01, 0xf2, 0x00, 0x51, 0x00, 0x00, 0x00, 0x01, 0x01, 0x83, 0x00,
        0x00, 0x01, 0xff, 0x00, 0x10, 0x00, 0x60, 0x00, 0x61, 0x00, 0x01, 0x00, 0x62, 0x00, 0x63,
        0x00, 0x64,
    ];
    let graph = parse_profile(&stream);
    let vertex = graph
        .get(NodeKind::Vertex, 81)
        .expect("the real VERTEX keeps its identity");
    assert_eq!(vertex.pos(), 0);
}

#[test]
fn a_tag_match_with_the_identity_of_a_real_shell_does_not_remove_the_shell() {
    let mut stream = topology_partition_stream();
    let graph = parse_profile(&stream);
    let shell = graph.of_kind(NodeKind::Shell).next().unwrap().xmt();
    assert_eq!(graph.body_shape_shells().count(), 1);

    stream.extend_from_slice(&[0, 13]);
    stream.extend_from_slice(&u16::try_from(shell).unwrap().to_be_bytes());
    stream.extend_from_slice(&[0, 1, 0x53, 0]);
    stream.extend_from_slice(&[0x41; 24]);

    assert_eq!(parse_profile(&stream).body_shape_shells().count(), 1);
}

#[test]
fn a_tag_match_inside_an_attribute_record_does_not_take_the_following_fin() {
    let stream = [
        0x00, 0x51, 0x00, 0x00, 0x00, 0x01, 0x00, 0x14, 0x00, 0x00, 0x00, 0x1d, 0x00, 0x17, 0x00,
        0x09, 0x00, 0x01, 0x00, 0x01, 0x00, 0x01, 0x00, 0x18, 0x00, 0x19, 0x00, 0x11, 0xff, 0x00,
        0x15, 0x00, 0x01, 0x00, 0x1a, 0x00, 0x15, 0x00, 0x15, 0x00, 0x01, 0x00, 0x1b, 0x00, 0x09,
        0x00, 0x01, 0x00, 0x01, 0x2b, 0x00, 0x10, 0x00, 0x16, 0x00, 0x00, 0x00, 0x06, 0x00, 0x18,
        0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00, 0x00, 0x1c, 0x00, 0x09, 0x00, 0x01, 0x00,
        0x12, 0x00, 0x01, 0x00, 0x01, 0x00, 0x02,
    ];
    let graph = parse_profile(&stream);
    assert!(graph
        .get(NodeKind::Fin, 21)
        .and_then(Node::fin_fields)
        .is_some());
    assert!(graph.get(NodeKind::Point, 23).is_none());
}

#[test]
fn fin_followed_by_an_attribute_name_survives_overlapping_tag_matches() {
    let stream = [
        0x00, 0x11, 0x00, 0x1e, 0x00, 0x01, 0x00, 0x8c, 0x00, 0x1d, 0x00, 0x24, 0x00, 0x0b, 0x00,
        0x1f, 0x00, 0x18, 0x00, 0x01, 0x00, 0x23, 0x2d, 0x00, 0x4f, 0x00, 0x00, 0x00, 0x0f, 0x00,
        0x67, 0x55, 0x47, 0x53, 0x2f, 0x4f, 0x62, 0x6a, 0x65, 0x63, 0x74, 0x53, 0x74, 0x61, 0x74,
        0x65, 0x00, 0x54, 0x00, 0x00, 0x00, 0x20, 0x00, 0x53, 0x32, 0x65, 0x65, 0x34, 0x63,
    ];
    let graph = parse_profile(&stream);
    assert!(graph
        .get(NodeKind::Fin, 30)
        .and_then(Node::fin_fields)
        .is_some());
}

#[test]
fn face_frames_preserve_each_stored_sense() {
    for (marker, expected) in [(b'+', Sense::Forward), (b'-', Sense::Reversed)] {
        let mut stream = topology_partition_stream();
        let face = stream
            .windows(4)
            .position(|window| window == [0, 14, 0, 4])
            .expect("face record");
        stream[face + 28] = marker;
        let graph = Graph::parse(&stream, &FixtureLayout);
        let fields = graph
            .get(NodeKind::Face, 4)
            .and_then(Node::face_fields)
            .expect("FACE 4");
        assert_eq!(fields.sense, expected);
        assert!(fields.sense_stated);
    }
}

#[test]
fn ownership_faces_preserve_each_stored_sense() {
    for (marker, expected) in [
        (b'+', Sense::Forward),
        (b'-', Sense::Reversed),
        (0, Sense::Forward),
        (b'?', Sense::Forward),
    ] {
        let mut bytes = [0; 39].to_vec();
        for offset in [8, 18, 20, 22, 24, 26] {
            put_ref(&mut bytes, offset, 2);
        }
        bytes[28] = marker;
        let node = Node {
            kind: NodeKind::Face,
            xmt: crate::xmt::NonNullXmt::try_from(5).unwrap(),
            pos: 0,
            end: bytes.len(),
            shift: 0,
            bytes,
        };
        let fields = node.face_fields().expect("FACE fields");
        assert_eq!(fields.sense, expected);
        assert_eq!(fields.sense_stated, matches!(marker, b'+' | b'-'));
    }
}

mod child_lists {
    use std::collections::{BTreeMap, BTreeSet};

    use super::super::primary_edges::{child_parts, BodyLinks, RegionLinks};

    const NULL: u32 = 1;

    type Links = (BTreeMap<u32, BodyLinks>, BTreeMap<u32, RegionLinks>);

    /// A named change that breaks one link of [`chain`].
    type Break = (&'static str, fn(&mut Links));

    /// A parent BODY 2 whose `child` list is 12, 447, 446, each the owner of
    /// one REGION of BODY 2 with that region's SHELL.
    fn chain() -> Links {
        let body = |owner, child, next, previous, region, shell| BodyLinks {
            owner: Some(owner),
            child: Some(child),
            next: Some(next),
            previous: Some(previous),
            region: Some(region),
            shell: Some(shell),
        };
        let bodies = BTreeMap::from([
            (2, body(NULL, 12, NULL, NULL, 9, 5)),
            (12, body(2, NULL, 447, NULL, 9, 5)),
            (447, body(2, NULL, 446, 12, 24, 426)),
            (446, body(2, NULL, NULL, 447, 445, 436)),
        ]);
        let regions = BTreeMap::from([
            (9, [Some(12), Some(2), Some(5)]),
            (24, [Some(447), Some(2), Some(426)]),
            (445, [Some(446), Some(2), Some(436)]),
        ]);
        (bodies, regions)
    }

    /// Every BODY and REGION node of [`chain`].
    fn all_selected() -> BTreeSet<u32> {
        BTreeSet::from([2, 12, 447, 446, 9, 24, 445])
    }

    fn parts(links: &Links, named: &[u32], selected: &BTreeSet<u32>) -> BTreeMap<u32, Vec<u32>> {
        child_parts(
            &links.0,
            &links.1,
            &named.iter().copied().collect::<BTreeSet<_>>(),
            selected,
        )
    }

    #[test]
    fn a_child_list_of_region_owners_reads_as_the_parts_of_its_body() {
        let links = chain();
        assert_eq!(
            parts(&links, &[2], &all_selected()),
            BTreeMap::from([(2, vec![12, 447, 446])])
        );
        assert!(parts(&links, &[], &all_selected()).is_empty());
    }

    #[test]
    fn a_child_list_is_refused_whole_when_one_member_breaks_a_link() {
        let breaks: [Break; 13] = [
            ("another owner", |links| {
                links.0.get_mut(&447).unwrap().owner = Some(3);
            }),
            ("another previous", |links| {
                links.0.get_mut(&446).unwrap().previous = Some(12);
            }),
            ("a head with a previous", |links| {
                links.0.get_mut(&12).unwrap().previous = Some(446);
            }),
            ("a head with no previous field", |links| {
                links.0.get_mut(&12).unwrap().previous = None;
            }),
            ("a region of another owner", |links| {
                links.1.get_mut(&24).unwrap()[0] = Some(446);
            }),
            ("a region of another body", |links| {
                links.1.get_mut(&24).unwrap()[1] = Some(3);
            }),
            ("another shell", |links| {
                links.0.get_mut(&447).unwrap().shell = Some(999);
            }),
            ("a null region shell", |links| {
                links.0.get_mut(&447).unwrap().shell = Some(NULL);
                links.1.get_mut(&24).unwrap()[2] = Some(NULL);
            }),
            ("no region field", |links| {
                links.0.get_mut(&447).unwrap().region = None;
            }),
            ("a region that is no REGION", |links| {
                links.0.get_mut(&447).unwrap().region = Some(446);
            }),
            ("a next that is no BODY", |links| {
                links.0.get_mut(&447).unwrap().next = Some(24);
            }),
            ("a cycle", |links| {
                links.0.get_mut(&446).unwrap().next = Some(12);
            }),
            ("no next field", |links| {
                links.0.get_mut(&446).unwrap().next = None;
            }),
        ];
        for (name, break_link) in breaks {
            let mut links = chain();
            break_link(&mut links);
            assert!(parts(&links, &[2], &all_selected()).is_empty(), "{name}");
        }
    }

    #[test]
    fn a_child_list_needs_each_of_its_nodes_read() {
        for refused in [2, 447, 24] {
            let mut selected = all_selected();
            selected.remove(&refused);
            assert!(parts(&chain(), &[2], &selected).is_empty(), "{refused}");
        }
    }

    #[test]
    fn a_child_list_is_refused_when_a_shell_names_a_member() {
        assert!(parts(&chain(), &[2, 447], &all_selected()).is_empty());
    }

    #[test]
    fn a_body_that_lists_itself_has_no_parts() {
        let mut links = chain();
        let parent = links.0.get_mut(&2).unwrap();
        parent.child = Some(2);
        parent.owner = Some(2);
        links.1.insert(9, [Some(2), Some(2), Some(5)]);
        assert!(parts(&links, &[2], &all_selected()).is_empty());
    }

    #[test]
    fn a_body_with_a_null_child_has_no_parts() {
        let mut links = chain();
        links.0.get_mut(&2).unwrap().child = Some(NULL);
        assert!(parts(&links, &[2], &all_selected()).is_empty());
    }
}

/// A triangle loop of FINs 30, 31, and 32 on edges 40, 41, and 42. Every FIN
/// states a forward and a backward link; `forward_of_30` is FIN 30's forward
/// link.
fn doubly_linked_triangle_stream(forward_of_30: u16) -> Vec<u8> {
    let mut stream = topology_partition_stream();
    let loop_ = stream
        .windows(4)
        .position(|window| window == [0, 15, 0, 5])
        .expect("loop record");
    put_ref(&mut stream, loop_ + 10, 30);
    for (fin_xmt, forward, backward, edge) in [
        (30u16, forward_of_30, 32u16, 40u16),
        (31, 32, 30, 41),
        (32, 30, 31, 42),
    ] {
        let mut fin = record(17, 23);
        put_ref(&mut fin, 2, fin_xmt);
        put_ref(&mut fin, 6, 5); // loop
        put_ref(&mut fin, 8, forward);
        put_ref(&mut fin, 10, backward);
        put_ref(&mut fin, 12, 10); // vertex
        put_ref(&mut fin, 14, 1); // no partner fin
        put_ref(&mut fin, 16, edge);
        put_ref(&mut fin, 18, 1); // no fin curve
        fin[22] = b'+';
        stream.extend_from_slice(&fin);
        let mut edge_record = record(16, 32);
        put_ref(&mut edge_record, 2, edge);
        put_f64(&mut edge_record, 10, 0.000_3);
        put_ref(&mut edge_record, 18, fin_xmt);
        put_ref(&mut edge_record, 24, 9); // curve
        stream.extend_from_slice(&edge_record);
    }
    stream
}

/// Every FIN of a doubly linked triangle stores a forward link, and the
/// forward link of FIN 30 names FIN 32, whose backward link names FIN 31.
/// The ring follows the closed backward links, in forward order.
#[test]
fn an_unpaired_forward_link_among_forward_links_keeps_the_forward_ring() {
    let stream = doubly_linked_triangle_stream(32);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(graph.face_loop_rings(4).is_err());
    let rings = graph
        .face_loop_rings_reading(4, super::UnpairedFinLink::BackwardRing)
        .expect("the ring closes");
    assert_eq!(rings, vec![(5, vec![30, 31, 32])]);
    assert!(graph.ring_forward_link_unpaired(5, &rings[0].1));
}

#[test]
fn a_reciprocal_ring_has_no_unpaired_forward_link() {
    let stream = doubly_linked_triangle_stream(31);
    let graph = Graph::parse(&stream, &FixtureLayout);
    let rings = graph.face_loop_rings(4).expect("the ring closes");
    assert_eq!(rings, vec![(5, vec![30, 31, 32])]);
    assert!(!graph.ring_forward_link_unpaired(5, &rings[0].1));
}
