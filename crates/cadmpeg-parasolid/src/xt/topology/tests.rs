// SPDX-License-Identifier: Apache-2.0
//! Graph tests over locally built fixed-record fixtures.

#![allow(clippy::unwrap_used)]
#![allow(clippy::default_trait_access)]

use super::*;
use crate::test_support::fixed_streams::{
    blend_surface_topology_partition_stream, offset_surface_topology_partition_stream,
    topology_partition_stream, trimmed_topology_partition_stream,
    variable_status_framed_deltas_stream,
};

use crate::test_support::encoded_xmt;
use crate::test_support::fixed_layout::{
    boundary_override, intersection_data_schema_header_end, TYPE_38_SCHEMA_HEADER,
};
use crate::test_support::fixed_record::{self, put_f64, put_ref, put_vec3, record};
use crate::test_support::transmit::declared_node;
use crate::xt::layout::{ChartLayout, NurbsLayout};
use crate::xt::record::FixedLayout;

struct FixtureLayout;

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
        boundary_override(stream, at)
    }

    fn schema_declaration_end(&self, stream: &[u8], at: usize) -> Option<usize> {
        intersection_data_schema_header_end(stream, at)
    }
}

#[test]
fn a_spun_profile_range_is_stated_only_by_distinct_finite_bounds() {
    assert_eq!(super::spun_profile_range([0.5, 1.5]), Some([0.5, 1.5]));
    assert_eq!(super::spun_profile_range([1.5, 0.5]), Some([1.5, 0.5]));
    let missing = crate::records::fields::NULL_REAL;
    for unusable in [
        [0.5, 0.5],
        [0.0, -0.0],
        [0.5, missing],
        [missing, missing],
        [0.5, f64::MAX],
        [f64::NAN, 0.5],
    ] {
        assert_eq!(super::spun_profile_range(unusable), None, "{unusable:?}");
    }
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
fn topology_reads_node_id_for_face_edge_vertex_and_point_with_escape() {
    let mut stream = topology_partition_stream();
    let initial = Graph::parse(&stream, &FixtureLayout);
    let targets = [
        (NodeKind::Face, 4u32, 0x0123_4567u32),
        (NodeKind::Edge, 8u32, 0x0089_abcd_u32),
        (NodeKind::Vertex, 10u32, 0x000f_1234_u32),
        (NodeKind::Point, 11u32, 0x0005_6789_u32),
    ];
    let mut updates: Vec<(usize, usize, u32)> = targets
        .into_iter()
        .map(|(kind, xmt, node_id)| {
            let node = initial.get(kind, xmt).expect("fixture node");
            (node.pos(), node.shift(), node_id)
        })
        .collect();
    updates.sort_by_key(|&(pos, _, _)| std::cmp::Reverse(pos));
    for (pos, shift, node_id) in updates {
        let offset = pos + 4 + shift;
        stream[offset..offset + 4].copy_from_slice(&node_id.to_be_bytes());
        stream.insert(pos + 2, 0xff);
    }

    let graph = Graph::parse(&stream, &FixtureLayout);
    for (kind, xmt, expected) in targets {
        assert_eq!(
            graph.get(kind, xmt).and_then(Node::node_id),
            Some(expected),
            "{kind:?} #{xmt}"
        );
    }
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
    let mut face = fixed_record::face_record(xmt, 0.000_2, [next_face, 1, 5, shell, 6]);
    put_ref(&mut face, 8, 1);
    face
}

#[test]
fn a_hollow_body_keeps_both_shells_in_the_region_chain() {
    let mut stream = shell_record(0x100, 0x101, 1);
    put_ref(&mut stream, 12, 0x102); // Link the outer shell to the cavity.
    stream.extend(face_record(0x101, 1, 0x100));
    stream.extend(shell_record(0x102, 0x103, 1));
    stream.extend(face_record(0x103, 1, 0x102));

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.body_shape_shells().count(), 2);
    assert_eq!(graph.body_shape_face_count(), 2);
}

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

/// `docs/formats/parasolid.md`: `face_anchor` heads the chain of the front faces of a sheet.
#[test]
fn a_sheet_shell_can_head_its_two_face_chains_with_two_faces() {
    let faces = |anchor: u16| {
        let mut stream = shell_record(0x100, 0x101, anchor);
        stream.extend(face_record(0x101, 0x102, 0x100));
        stream.extend(face_record(0x102, 1, 0x100));
        stream.extend(face_record(0x103, 1, 0x200));
        let graph = Graph::parse(&stream, &FixtureLayout);
        let shells = graph.body_shape_shells().collect::<Vec<_>>();
        let [shell] = shells[..] else {
            return None;
        };
        graph.shell_face_xmts(shell)
    };
    assert_eq!(faces(0x102), Some(vec![0x101, 0x102]));
    assert_eq!(faces(0x103), None, "a face of another shell");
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
        put_ref(&mut fin, 6, 1);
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
fn a_graph_owned_point_has_no_magnitude_limit() {
    let mut stream = topology_partition_stream();
    let point = stream
        .windows(4)
        .position(|window| window == [0, 29, 0, 11])
        .expect("point record");
    put_vec3(&mut stream, point + 16, [1_001.0, f64::from_bits(1), 0.0]);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(
        graph
            .get(NodeKind::Point, 11)
            .and_then(Node::point_position)
            .map(cadmpeg_ir::scalar::FinitePoint3::get),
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
        graph.face_loop_rings_until(
            4,
            &std::collections::BTreeSet::new(),
            UnpairedFinLink::Refused,
            Some(99),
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
    put_ref(&mut stream, fin + 12, 1);
    put_ref(&mut stream, fin + 14, 20);
    let edge = stream
        .windows(4)
        .position(|window| window == [0, 16, 0, 8])
        .expect("edge record");
    put_ref(&mut stream, edge + 18, 20);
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

/// Two type-88 records. The references of the first have the form of a
/// complete POINT 11; the second holds one large index.
fn tag_records(program: &[u8]) -> Vec<u8> {
    let mut references = vec![1; 20];
    references[..2].copy_from_slice(&[29, 11]);
    let lane: Vec<u8> = references.into_iter().flat_map(encoded_xmt).collect();
    let mut bytes = declared_node(88, program, 20, 300, &lane);
    bytes.extend(declared_node(88, &[], 1, 301, &encoded_xmt(40_000)));
    bytes
}

#[test]
fn a_scanned_body_after_tag_values_keeps_its_topology() {
    let topology = topology_partition_stream();
    let body = topology
        .windows(4)
        .position(|window| window == [0, 12, 0, 2])
        .expect("the fixture opens with a BODY record");
    let point = topology
        .windows(4)
        .position(|window| window == [0, 29, 0, 11])
        .expect("the fixture holds POINT 11");
    let tags = tag_records(&[]);
    let mut stream = topology[..body].to_vec();
    stream.extend_from_slice(&tags);
    stream.extend_from_slice(&topology[body..]);

    let graph = parse_profile(&stream);
    assert_eq!(graph.body_shape_shells().count(), 1);
    assert_eq!(
        graph.get(NodeKind::Point, 11).map(Node::pos),
        Some(point + tags.len())
    );
}

#[test]
fn a_scanned_point_before_a_long_tag_list_keeps_its_place() {
    let topology = topology_partition_stream();
    let plain = parse_profile(&topology);
    let lane: Vec<u8> = std::iter::repeat_n(5, 9_000)
        .flat_map(encoded_xmt)
        .collect();
    let mut stream = topology;
    stream.extend(declared_node(88, &[], 9_000, 300, &lane));

    let graph = parse_profile(&stream);
    assert_eq!(graph.body_shape_shells().count(), 1);
    assert_eq!(graph.node_count(), plain.node_count());
    assert_eq!(
        graph.get(NodeKind::Point, 11).map(Node::pos),
        plain.get(NodeKind::Point, 11).map(Node::pos)
    );
}

#[test]
fn a_framed_body_after_tag_values_keeps_its_topology() {
    let (plain, body) = crate::test_support::sequence::topology_sequence();
    let mut stream = plain[..body].to_vec();
    stream.extend(tag_records(&[0xff]));
    stream.extend_from_slice(&plain[body..]);

    let records = crate::records::PrimaryRecords::read(&stream)
        .unwrap()
        .expect("the header frames");
    assert!(records.is_complete());
    let layout = &crate::xt::layout_profile::ParasolidFixedLayout;
    let expected = Graph::parse_source(&plain, layout).expect("the plain sequence parses");
    let graph = Graph::parse_source(&stream, layout).expect("the sequence with tags parses");
    assert!(expected.node_count() > 0);
    assert_eq!(graph.node_count(), expected.node_count());
}

#[test]
fn fin_followed_by_an_attribute_record_survives_overlapping_tag_matches() {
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

    type Break = (&'static str, fn(&mut Links));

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
            (9, region(12, 24, 5)),
            (24, region(447, 445, 426)),
            (445, region(446, NULL, 436)),
        ]);
        (bodies, regions)
    }

    const fn region(owner: u32, next: u32, shell: u32) -> RegionLinks {
        RegionLinks {
            owner: Some(owner),
            body: Some(2),
            next: Some(next),
            shell: Some(shell),
        }
    }

    fn chain_with_two_regions_of_one_child() -> Links {
        let mut links = chain();
        links.1.insert(24, region(447, 25, 427));
        links.1.insert(25, region(447, 445, 426));
        links
    }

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
        let breaks: [Break; 14] = [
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
                links.1.get_mut(&24).unwrap().owner = Some(446);
            }),
            ("a region of another body", |links| {
                links.1.get_mut(&24).unwrap().body = Some(3);
            }),
            ("another shell", |links| {
                links.0.get_mut(&447).unwrap().shell = Some(999);
            }),
            ("a null region shell", |links| {
                links.0.get_mut(&447).unwrap().shell = Some(NULL);
                links.1.get_mut(&24).unwrap().shell = Some(NULL);
            }),
            ("no next region field", |links| {
                links.1.get_mut(&24).unwrap().next = None;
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
    fn a_child_owns_a_run_of_the_region_chain_that_holds_its_shell() {
        let selected = &all_selected() | &BTreeSet::from([25]);
        let links = chain_with_two_regions_of_one_child();
        assert_eq!(
            parts(&links, &[2], &selected),
            BTreeMap::from([(2, vec![12, 447, 446])])
        );
        assert!(parts(&links, &[2], &all_selected()).is_empty());
        let breaks: [Break; 4] = [
            ("a shell outside the run", |links| {
                links.0.get_mut(&447).unwrap().shell = Some(436);
            }),
            ("a later region of another body", |links| {
                links.1.get_mut(&25).unwrap().body = Some(3);
            }),
            ("a later region with a null shell", |links| {
                links.1.get_mut(&25).unwrap().shell = Some(NULL);
            }),
            ("a run that is a ring", |links| {
                links.1.get_mut(&25).unwrap().next = Some(24);
            }),
        ];
        for (name, break_link) in breaks {
            let mut links = chain_with_two_regions_of_one_child();
            break_link(&mut links);
            assert!(parts(&links, &[2], &selected).is_empty(), "{name}");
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
        links.1.insert(9, region(2, 24, 5));
        assert!(parts(&links, &[2], &all_selected()).is_empty());
    }
}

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
        put_ref(&mut fin, 6, 5);
        put_ref(&mut fin, 8, forward);
        put_ref(&mut fin, 10, backward);
        put_ref(&mut fin, 12, 10);
        put_ref(&mut fin, 14, 1);
        put_ref(&mut fin, 16, edge);
        put_ref(&mut fin, 18, 1);
        fin[22] = b'+';
        stream.extend_from_slice(&fin);
        let mut edge_record = record(16, 32);
        put_ref(&mut edge_record, 2, edge);
        put_f64(&mut edge_record, 10, 0.000_3);
        put_ref(&mut edge_record, 18, fin_xmt);
        put_ref(&mut edge_record, 24, 9);
        stream.extend_from_slice(&edge_record);
    }
    stream
}

#[test]
fn an_unpaired_forward_link_among_forward_links_keeps_the_forward_ring() {
    let stream = doubly_linked_triangle_stream(32);
    let graph = Graph::parse(&stream, &FixtureLayout);
    assert!(matches!(
        graph.face_loop_rings(4),
        Err(super::FaceLoopFailure::InvalidFinRing { loop_xmt: 5, .. })
    ));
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

#[test]
fn body_node_ids_ignores_detached_fin_pointing_to_valid_loop() {
    let mut stream = topology_partition_stream();
    // Append an unlinked FIN whose loop back-pointer names the valid loop 5,
    // with null edge (1) and null vertex (1), not reachable from loop 5's ring.
    let mut detached = record(17, 23);
    put_ref(&mut detached, 2, 99);
    put_ref(&mut detached, 6, 5);
    put_ref(&mut detached, 8, 99);
    put_ref(&mut detached, 10, 99);
    put_ref(&mut detached, 12, 1);
    put_ref(&mut detached, 14, 1);
    put_ref(&mut detached, 16, 1);
    put_ref(&mut detached, 18, 1);
    detached[22] = b'+';
    stream.extend_from_slice(&detached);

    let graph = Graph::parse(&stream, &FixtureLayout);
    assert_eq!(graph.face_loop_rings(4), Ok(vec![(5, vec![7])]));
    let scope = XtIdScope::new("test", "s0").expect("scope");
    let body_id: BodyId = scope.id_from_display_kind("body", 2).expect("body id");
    let ids = body_node_ids(&graph, &scope, "body").expect("body node ids");
    assert!(
        ids.contains_key(&body_id),
        "valid body {body_id} should not be dropped by a detached FIN: {ids:?}"
    );
}

#[test]
fn declared_composite_curve_accepts_chart_with_null_end_terms() {
    // Type-38 INTERSECTION with chart = 14 (>1), start term = 15 (>1), end term = 1 (null).
    let mut stream = TYPE_38_SCHEMA_HEADER.to_vec();
    let mut payload = Vec::new();
    payload.extend_from_slice(&12u16.to_be_bytes());
    payload.extend_from_slice(&100u32.to_be_bytes());
    for value in [1u16, 1, 1, 1, 1] {
        payload.extend_from_slice(&value.to_be_bytes());
    }
    payload.push(b'+');
    for value in [10u16, 11, 14, 15, 1, 1] {
        payload.extend_from_slice(&value.to_be_bytes());
    }
    stream.extend_from_slice(&payload);

    let declared = declared_composite_curves(&stream, &FixtureLayout, XtKind::Partition);
    assert_eq!(
        declared.len(),
        1,
        "expected chart with null end term to decode"
    );
    assert_eq!(declared[0].xmt, 12);
    assert_eq!(declared[0].references[2].map(u32::from), Some(14));
    assert_eq!(declared[0].references[3].map(u32::from), Some(15));
    assert_eq!(declared[0].references[4], None);
}

fn pre11004_fin_record(xmt: u16, loop_xmt: u16, edge_xmt: u16, vertex_xmt: u16) -> Vec<u8> {
    let mut fin = record(17, 21);
    put_ref(&mut fin, 2, xmt);
    put_ref(&mut fin, 4, loop_xmt);
    put_ref(&mut fin, 6, xmt);
    put_ref(&mut fin, 8, xmt);
    put_ref(&mut fin, 10, vertex_xmt);
    put_ref(&mut fin, 12, 1);
    put_ref(&mut fin, 14, edge_xmt);
    put_ref(&mut fin, 16, 1);
    put_ref(&mut fin, 18, 1);
    fin[20] = b'+';
    fin
}

#[test]
fn pre11004_nine_field_fin_frames_only_when_schema_framed_and_has_no_attributes() {
    let fin = pre11004_fin_record(30, 5, 20, 40);
    assert!(super::candidate_has_valid_family_framing(
        &fin,
        0,
        (NodeKind::Fin, 30),
        0,
        fin.len(),
        true,
        true,
    )
    .is_some());
    assert!(super::candidate_has_valid_family_framing(
        &fin,
        0,
        (NodeKind::Fin, 30),
        0,
        fin.len(),
        true,
        false,
    )
    .is_none());
    assert!(super::candidate_has_valid_family_framing(
        &fin,
        0,
        (NodeKind::Fin, 30),
        0,
        fin.len() - 1,
        true,
        true,
    )
    .is_none());

    let node = Node {
        kind: NodeKind::Fin,
        xmt: NonNullXmt::try_from(30).unwrap(),
        pos: 0,
        shift: 0,
        end: fin.len(),
        bytes: fin,
    };
    assert_eq!(node.attribute_field_offset(), None);
    let fields = node.fin_fields().expect("nine-field FIN decodes");
    assert_eq!(fields.attributes, None);
    assert_eq!(fields.loop_xmt.map(u32::from), Some(5));
    assert_eq!(fields.vertex.map(u32::from), Some(40));
    assert_eq!(fields.edge.map(u32::from), Some(20));
    assert_eq!(fields.sense, cadmpeg_ir::topology::Sense::Forward);
}
