// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_parasolid::test_support::transmit::transmit_header_of;
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::Graph;

use super::charged_spans;
use crate::loss::NxLossCode;
use crate::test_support::test_prt::prt_with_partition;
use crate::test_support::{decode_prt, with_decode_context};
use cadmpeg_parasolid::test_support::encoded_xmt;
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;

const END: [u8; 4] = [0, 1, 0, 1];

fn header(version: u16, embedded: bool) -> Vec<u8> {
    let description = ": TRANSMIT FILE (partition) owned edges";
    let schema = if embedded {
        format!("SCH_999_999_{version}")
    } else {
        format!("SCH_999_{version}")
    };
    transmit_header_of(
        description.as_bytes(),
        schema.as_bytes(),
        embedded.then_some(250),
    )
}

fn edge(first: bool, xmt: u32, node_id: u32, tolerance: f64) -> Vec<u8> {
    let mut bytes = 16u16.to_be_bytes().to_vec();
    if first {
        bytes.push(255);
    }
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    bytes.extend(encoded_xmt(1));
    bytes.extend(tolerance.to_be_bytes());
    for reference in [45, 1, 46, 9, 1, 1, 3] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes
}

fn gives_up_for(
    loss: &cadmpeg_ir::report::loss::LossNote,
    code: &cadmpeg_ir::report::loss::LossKind,
) -> bool {
    loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
        && loss.message.contains(&code.to_string())
}

fn given_up_spans(decoded: &DecodeResult) -> Vec<(usize, usize)> {
    charged_spans(&decoded.report().losses, |message| {
        message.starts_with("part ") && message.contains(" stream=\"nx:parasolid#0:")
    })
}

fn parse(bytes: &[u8]) -> Graph {
    Graph::parse_source(bytes, &ParasolidFixedLayout).unwrap()
}

fn refused_nodes(graph: &Graph) -> Vec<(NodeKind, usize)> {
    graph
        .primary_node_refusals()
        .iter()
        .map(|(kind, _, range)| (*kind, range.start))
        .collect()
}

fn refused_edges(graph: &Graph) -> Vec<usize> {
    graph
        .primary_edge_refusals()
        .iter()
        .map(|(_, range)| range.start)
        .collect()
}

#[track_caller]
fn decode_giving_up(bytes: &[u8], code: NxLossCode, count: usize) -> DecodeResult {
    let decoded = decode_prt(prt_with_partition(bytes));
    let code = code.kind();
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| gives_up_for(loss, &code))
            .count(),
        count
    );
    decoded
}

#[test]
fn primary_edge_complete_prefix_survives_a_later_stop() {
    let mut bytes = header(13006, false);
    bytes.extend(edge(false, 11, 73, 0.0));
    let stop = bytes.len();
    bytes.extend([0, 0]);
    bytes.extend(edge(false, 12, 74, 0.0));
    with_decode_context(|_ctx| {
        let graph = parse(&bytes);
        assert_eq!(graph.kind_count(NodeKind::Edge), 1);
        assert!(graph.get(NodeKind::Edge, 11).is_some());
        assert!(graph.get(NodeKind::Edge, 12).is_none());
    });
    let decoded = decode_giving_up(&bytes, NxLossCode::PrimaryEdgeUnresolved, 1);
    assert_eq!(given_up_spans(&decoded), [(stop, bytes.len() - stop)]);
}

#[test]
fn primary_edge_complete_duplicate_records_report_a_scoped_refusal() {
    let mut bytes = header(13006, false);
    let first = bytes.len();
    bytes.extend(edge(false, 11, 73, 0.0));
    let second = bytes.len();
    bytes.extend(edge(false, 11, 74, f64::NAN));
    bytes.extend(END);
    with_decode_context(|_ctx| {
        assert_eq!(refused_edges(&parse(&bytes)), [first, second]);
    });
    let decoded = decode_giving_up(&bytes, NxLossCode::PrimaryEdgeUnresolved, 2);
    let end = bytes.len() - END.len();
    assert_eq!(
        given_up_spans(&decoded),
        [(first, second - first), (second, end - second)]
    );
}

fn edited_vertex(xmt: u32, node_id: u32, retype_point: bool) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Vertex.code()).to_be_bytes().to_vec();
    bytes.push(if retype_point { 8 } else { 9 });
    if retype_point {
        bytes.extend(b"CCCCCD");
        bytes.push(b'I');
        bytes.push(5);
        bytes.extend(b"point");
        bytes.extend(u16::from(NodeKind::Line.code()).to_be_bytes());
    } else {
        bytes.extend(b"CCCCCC");
        bytes.push(b'I');
        bytes.push(5);
        bytes.extend(b"extra");
        bytes.extend(12u16.to_be_bytes());
    }
    bytes.extend([0, 1]);
    bytes.extend(b"CC");
    bytes.push(b'Z');
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    for reference in [1, 1, 1, 1, 45] {
        bytes.extend(encoded_xmt(reference));
    }
    if !retype_point {
        bytes.extend(encoded_xmt(1));
    }
    bytes.extend(0.0f64.to_be_bytes());
    bytes.extend(encoded_xmt(3));
    bytes
}

#[test]
fn terminated_vertex_with_an_edited_base_field_reports_its_unresolved_projection() {
    for retype_point in [false, true] {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend(edited_vertex(7, 73, retype_point));
        bytes.extend(END);
        with_decode_context(|_ctx| {
            let graph = parse(&bytes);
            assert_eq!(graph.kind_count(NodeKind::Vertex), 0);
            assert_eq!(refused_nodes(&graph), [(NodeKind::Vertex, start)]);
        });
        let decoded = decode_giving_up(&bytes, NxLossCode::PrimaryNodeUnresolved, 1);
        assert_eq!(
            given_up_spans(&decoded),
            [(start, bytes.len() - END.len() - start)]
        );
    }
}

fn fin(xmt: u32, references: [u32; 9], sense: u8) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Fin.code()).to_be_bytes().to_vec();
    bytes.extend(encoded_xmt(xmt));
    for reference in references {
        bytes.extend(encoded_xmt(reference));
    }
    bytes.push(sense);
    bytes
}

#[test]
fn terminated_query_sense_fin_of_another_form_reports_its_unresolved_projection() {
    for references in [
        [1, 50, 51, 49, 13, 1, 1, 1, 1],
        [1, 50, 49, 51, 13, 1, 1, 1, 1],
        [1, 50, 49, 49, 13, 52, 1, 1, 1],
        [1, 50, 49, 49, 13, 1, 53, 1, 1],
    ] {
        let mut bytes = header(13006, false);
        let start = bytes.len();
        bytes.extend(fin(49, references, b'?'));
        bytes.extend(END);
        with_decode_context(|_ctx| {
            let graph = parse(&bytes);
            assert_eq!(graph.kind_count(NodeKind::Fin), 0, "{references:?}");
            assert_eq!(refused_nodes(&graph), [(NodeKind::Fin, start)]);
        });
        decode_giving_up(&bytes, NxLossCode::PrimaryNodeUnresolved, 1);
    }
}
