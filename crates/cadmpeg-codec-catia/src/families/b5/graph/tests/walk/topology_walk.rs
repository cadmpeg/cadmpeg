// SPDX-License-Identifier: Apache-2.0
//! topology walk tests.

use super::{
    edge_vertex_references, face_loop_owner_counts, implicit_pcurve_bindings, parameter_incidence,
    parse_edge, parse_vertex_incidence_link, propagate_vertex_points, records, surface_node,
    B5Edge, B5EdgeTerminalControl, B5IncidenceLane, B5Record, B5Surface, B5VertexIncidenceControl,
    B5VertexIncidenceLink, BTreeMap, HashMap,
};
use crate::families::b5::graph::collect_object_stream_frames;
use crate::families::b5::graph::edge_support_pcurve_references_from_frames;
use crate::families::b5::graph::face_surface_references_from_frames;
use crate::families::b5::graph::tests::a8_record;
use crate::families::b5::graph::tests::b5_record;
use crate::families::b5::graph::typed_parameter_incidences_from_records;
use crate::families::b5::graph::typed_vertex_incidence_rosters_from_records;
use crate::test_support::test_b5::{append_b5_record, parsed_graph};

fn record_classes(bytes: &[u8]) -> std::collections::BTreeSet<(u32, u8)> {
    records(bytes)
        .iter()
        .map(|record| (record.object_id, record.class))
        .collect()
}

fn record(offset: usize, class: u8, object_id: u32, payload: Vec<u8>) -> B5Record {
    B5Record {
        offset,
        ..b5_record(class, object_id, payload)
    }
}

/// The loop at object 1 and the edge at object 10 bind pcurve 9 to surface 11
/// through `witnesses`.
#[track_caller]
fn assert_binds_unframed_pcurve(edge_control: u8, witnesses: Vec<B5Record>) {
    let mut records = vec![
        record(
            0,
            0x62,
            1,
            vec![
                0x83, 0x89, 0x8a, 0x8b, 0x81, 0x05, 0x05, 0x03, 0x01, 0x00, 0xff, 0xff, 0x01, 0x00,
                0x01,
            ],
        ),
        record(
            1,
            0x5e,
            10,
            vec![0x85, 0x8c, 0x8d, 0x8e, 0x8f, 0x90, edge_control],
        ),
    ];
    records.extend(witnesses);
    let by_id = records
        .iter()
        .map(|record| (record.object_id, record))
        .collect();
    let surfaces = BTreeMap::from([(
        11,
        B5Surface::Unknown {
            family: 0xb5,
            class: 0x34,
            payload: Vec::new(),
        },
    )]);

    assert_eq!(
        implicit_pcurve_bindings(
            &records,
            &by_id,
            &BTreeMap::new(),
            &BTreeMap::new(),
            &surfaces,
        ),
        BTreeMap::from([(9, 11)])
    );
}

#[test]
fn record_walk_includes_wide_header_loop_nodes() {
    let mut bytes = vec![0xa8, 0x03, 0x62];
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&[0x83, 0x81, 0x82]);
    bytes.extend_from_slice(&[0xb5, 0x03, 0x5e, 0x00]);
    bytes.extend_from_slice(&8u32.to_le_bytes());
    assert_eq!(
        records(&bytes),
        vec![
            B5Record {
                offset: 0,
                family: 0xa8,
                class: 0x62,
                object_id: 7,
                payload: vec![0x83, 0x81, 0x82],
            },
            B5Record {
                offset: 14,
                family: 0xb5,
                class: 0x5e,
                object_id: 8,
                payload: Vec::new(),
            },
        ]
    );
}

#[test]
fn record_walk_retains_opaque_a8_surface_nodes() {
    let mut bytes = vec![0xa8, 0x03, 0x34];
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&7u32.to_le_bytes());
    bytes.extend_from_slice(&[1, 2, 3]);
    bytes.extend_from_slice(&[0xb5, 0x03, 0x5e, 0x00]);
    bytes.extend_from_slice(&8u32.to_le_bytes());
    let records = records(&bytes);
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].family, 0xa8);
    assert_eq!(records[0].class, 0x34);
    assert_eq!(records[0].object_id, 7);
    assert_eq!(records[0].payload, [1, 2, 3]);
    assert_eq!(
        surface_node(&records[0], None),
        Some(B5Surface::Unknown {
            family: 0xa8,
            class: 0x34,
            payload: vec![1, 2, 3],
        })
    );
}

#[test]
fn record_walk_descends_into_length_bounded_a8_wrappers() {
    let mut payload = Vec::new();
    append_b5_record(&mut payload, 0x27, 1, &[]);
    append_b5_record(&mut payload, 0x5e, 2, &[]);
    let mut bytes = a8_record(7, &payload);
    append_b5_record(&mut bytes, 0x5e, 3, &[]);

    assert_eq!(
        records(&bytes)
            .iter()
            .map(|record| (record.offset, record.object_id, record.class))
            .collect::<Vec<_>>(),
        vec![(11, 1, 0x27), (19, 2, 0x5e), (0, 7, 0x34), (27, 3, 0x5e)]
    );
}

#[test]
fn record_walk_crosses_alternate_flag_bridge_records() {
    let mut bytes = vec![0xb5, 0x03, 0x27, 0x00];
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0xb5, 0x13, 0x5b, 0x00]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&[0xb5, 0x03, 0x5e, 0x00]);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    assert_eq!(
        records(&bytes)
            .iter()
            .map(|record| (record.object_id, record.class))
            .collect::<Vec<_>>(),
        vec![(1, 0x27), (3, 0x5e)]
    );
}

#[test]
fn record_walk_admits_unique_isolated_geometry_by_topology_reference() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x27, 1, &[]);
    bytes.push(0xff);
    append_b5_record(&mut bytes, 0x19, 2, &[]);
    bytes.push(0xff);
    append_b5_record(&mut bytes, 0x62, 4, &[0x83, 0x82, 0x83, 0x81]);
    append_b5_record(&mut bytes, 0x5e, 3, &[]);
    append_b5_record(&mut bytes, 0x5f, 5, &[0x82, 0x81, 0x84]);

    assert_eq!(
        record_classes(&bytes),
        std::collections::BTreeSet::from([(1, 0x27), (2, 0x19), (3, 0x5e), (4, 0x62), (5, 0x5f),])
    );

    bytes.push(0xff);
    append_b5_record(&mut bytes, 0x19, 2, &[0x01]);
    assert!(!records(&bytes).iter().any(|record| record.object_id == 2));
}

#[test]
fn record_walk_closes_native_vertex_incidence_dependencies() {
    let mut bytes = Vec::new();
    append_b5_record(&mut bytes, 0x18, 2, &[0x81, 0x81]);
    bytes.push(0xff);
    append_b5_record(&mut bytes, 0x5d, 6, &[0x81, 0x87, 0x00]);
    bytes.push(0xff);
    append_b5_record(&mut bytes, 0x05, 7, &[0x81, 0x88]);
    bytes.push(0xff);
    let mut parameter = vec![0x81, 0x82, 0x81];
    parameter.extend_from_slice(&0.5f64.to_le_bytes());
    parameter.push(0x05);
    append_b5_record(&mut bytes, 0x06, 8, &parameter);
    bytes.push(0xff);
    append_b5_record(
        &mut bytes,
        0x5e,
        10,
        &[0x85, 0x82, 0x86, 0x86, 0x88, 0x88, 0x21],
    );
    append_b5_record(&mut bytes, 0x5f, 11, &[]);

    assert_eq!(
        record_classes(&bytes),
        std::collections::BTreeSet::from([
            (2, 0x18),
            (6, 0x5d),
            (7, 0x05),
            (8, 0x06),
            (10, 0x5e),
            (11, 0x5f),
        ])
    );
}

#[test]
fn native_vertex_graph_rejects_inconsistent_ordered_loci() {
    let points = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 5e-3, 0.0],
        [0.0, 5e-3, 0.0],
    ];
    let constraints = [([10, 11], [0, 1]), ([11, 12], [2, 3]), ([12, 10], [3, 0])];
    let adjacency = HashMap::from([(10, vec![0, 2]), (11, vec![0, 1]), (12, vec![1, 2])]);
    let mapping = propagate_vertex_points(
        &constraints,
        &adjacency,
        &points.map(crate::test_support::test_b5::point),
    );
    assert!(mapping.is_empty());
}

#[test]
fn edge_record_retains_references_and_each_admitted_terminal_control() {
    let record = b5_record(0x5e, 17, vec![0x85, 0x92, 0x8f, 0x95, 0x93, 0x94, 0x21]);
    assert_eq!(
        parse_edge(&record),
        Some(B5Edge {
            object_id: 17,
            support: 18,
            vertices: [15, 21],
            parameter_incidences: [19, 20],
            terminal_control: B5EdgeTerminalControl::Control21,
        })
    );

    let mut standard = record;
    for terminal_control in [0x01, 0x02, 0x21, 0x22, 0x25, 0x26, 0x29, 0x2a] {
        *standard.payload.last_mut().expect("tail") = terminal_control;
        let edge = parse_edge(&standard).expect("complete edge under each terminal");
        assert_eq!(edge.object_id, 17);
        assert_eq!(edge.support, 18);
        assert_eq!(edge.vertices, [15, 21]);
        assert_eq!(edge.parameter_incidences, [19, 20]);
        assert_eq!(edge.terminal_control.as_byte(), terminal_control);
    }
    standard.payload.pop();
    assert!(parse_edge(&standard).is_none());
    standard.payload.extend_from_slice(&[0x21, 0x00]);
    assert!(parse_edge(&standard).is_none());
    standard.payload.truncate(6);
    standard.payload.push(0x03);
    assert!(parse_edge(&standard).is_none());
    *standard.payload.last_mut().expect("tail") = 0x01;

    let mut bytes = vec![0xb5, 0x03, 0x5e, 7];
    bytes.extend_from_slice(&standard.object_id.to_le_bytes());
    bytes.extend_from_slice(&standard.payload);
    assert_eq!(
        edge_vertex_references(&bytes),
        BTreeMap::from([(17, [15, 21])])
    );
}

#[test]
fn referenced_edge_vertex_references_excludes_unreferenced_allocations() {
    let mut graph = parsed_graph(&crate::test_support::test_b5::b5_closed_triangle_stream());
    assert!(graph.complete);
    graph.edges.insert(
        301,
        B5Edge {
            object_id: 301,
            support: 600,
            vertices: [10, 11],
            parameter_incidences: [20, 21],
            terminal_control: B5EdgeTerminalControl::Control01,
        },
    );
    graph.edges.insert(
        900,
        B5Edge {
            object_id: 900,
            support: 601,
            vertices: [12, 13],
            parameter_incidences: [22, 23],
            terminal_control: B5EdgeTerminalControl::Control01,
        },
    );

    assert_eq!(
        graph.referenced_edge_vertex_references(),
        Some(BTreeMap::from([(301, [10, 11])]))
    );

    graph.complete = false;
    assert_eq!(graph.referenced_edge_vertex_references(), None);
}

#[test]
fn duplicate_face_loop_ownership_does_not_close_the_graph() {
    let mut bytes = crate::test_support::test_b5::b5_closed_triangle_stream();
    let mut face_payload = vec![0x82];
    face_payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(100));
    face_payload.extend_from_slice(&crate::test_support::test_b5::b5_object_ref(400));
    face_payload.push(0x03);
    append_b5_record(&mut bytes, 0x5f, 902, &face_payload);

    let graph = parsed_graph(&bytes);

    assert_eq!(graph.faces.len(), 2);
    assert_eq!(graph.loops.len(), 1);
    assert!(!graph.complete);
    assert_eq!(face_loop_owner_counts(&graph.faces).get(&400), Some(&2));
}

#[test]
fn vertex_incidence_link_accepts_both_exact_terminal_controls() {
    let record = |terminal_control| b5_record(0x5d, 17, vec![0x81, 0x92, terminal_control]);
    for terminal_control in [0x00, 0x04] {
        assert_eq!(
            B5VertexIncidenceControl::from_byte(terminal_control)
                .expect("declared terminal control")
                .as_byte(),
            terminal_control
        );
        assert_eq!(
            parse_vertex_incidence_link(&record(terminal_control)),
            Some(B5VertexIncidenceLink {
                object_id: 17,
                incidence: 18,
                terminal_control: B5VertexIncidenceControl::from_byte(terminal_control)
                    .expect("declared terminal control"),
            })
        );
    }
    assert_eq!(parse_vertex_incidence_link(&record(0x01)), None);

    let mut missing = record(0x00);
    missing.payload.pop();
    assert_eq!(parse_vertex_incidence_link(&missing), None);

    let mut residual = record(0x04);
    residual.payload.push(0);
    assert_eq!(parse_vertex_incidence_link(&residual), None);
}

#[test]
fn loop_and_endpoint_incidences_bind_an_unframed_pcurve_occurrence() {
    let incidence_payload = |parameter: f64, control| {
        let mut payload = vec![0x81, 0x89, 0x81];
        payload.extend_from_slice(&parameter.to_le_bytes());
        payload.push(control);
        payload
    };
    assert_binds_unframed_pcurve(
        0x21,
        vec![
            record(2, 0x06, 15, incidence_payload(0.0, 0x15)),
            record(3, 0x06, 16, incidence_payload(1.0, 0x05)),
        ],
    );
}

#[test]
fn parameter_incidence_retains_aligned_compact_controls() {
    let mut payload = vec![0x82, 0x89, 0x8a, 0x82];
    payload.extend_from_slice(&1.25f64.to_le_bytes());
    payload.push(0x15);
    payload.extend_from_slice(&2.5f64.to_le_bytes());
    payload.push(0x2d);
    let incidence =
        parameter_incidence(&b5_record(0x06, 17, payload)).expect("parameter incidence");

    assert_eq!(incidence.object_id, 17);
    assert_eq!(
        incidence.lanes,
        [
            B5IncidenceLane {
                curve: 9,
                parameter: crate::test_support::test_b5::finite(1.25),
                control: 5,
            },
            B5IncidenceLane {
                curve: 10,
                parameter: crate::test_support::test_b5::finite(2.5),
                control: 11,
            },
        ]
    );
}

#[test]
fn loop_and_edge_curve_wrapper_bind_an_unframed_pcurve_occurrence() {
    assert_binds_unframed_pcurve(
        0x22,
        vec![record(2, 0x25, 12, vec![0x82, 0x89, 0x91, 0x81])],
    );
}

#[test]
fn edge_face_and_support_references_resolve_from_object_frames() {
    let mut reference_bytes = Vec::new();
    append_b5_record(
        &mut reference_bytes,
        0x5e,
        17,
        &[0x85, 0x92, 0x8f, 0x95, 0x93, 0x94, 0x21],
    );
    append_b5_record(&mut reference_bytes, 0x23, 18, &[0x82, 0x89, 0x8a]);
    append_b5_record(&mut reference_bytes, 0x5f, 19, &[0x81, 0x89]);
    let frames = collect_object_stream_frames(&reference_bytes);
    let edge_ids = std::collections::HashSet::from([17]);
    assert_eq!(
        edge_vertex_references(&reference_bytes),
        BTreeMap::from([(17, [15, 21])])
    );
    assert_eq!(
        face_surface_references_from_frames(&reference_bytes, &frames),
        [(19, 9)]
    );
    assert_eq!(
        edge_support_pcurve_references_from_frames(&reference_bytes, &edge_ids, &frames),
        BTreeMap::from([(17, [9, 10])])
    );
}

#[test]
fn parameter_record_has_two_lanes_and_roster_lists_two_vertices() {
    let roster = b5_record(0x05, 18, vec![0x82, 0x89, 0x8a]);
    let mut payload = vec![0x82, 0x89, 0x8a, 0x82];
    payload.extend_from_slice(&1.25f64.to_le_bytes());
    payload.push(0x15);
    payload.extend_from_slice(&2.5f64.to_le_bytes());
    payload.push(0x2d);
    let parameter = b5_record(0x06, 17, payload);
    assert_eq!(
        typed_parameter_incidences_from_records(std::slice::from_ref(&parameter))[&17]
            .lanes
            .len(),
        2
    );
    assert_eq!(
        typed_vertex_incidence_rosters_from_records(std::slice::from_ref(&roster))[&18],
        [9, 10]
    );
}
