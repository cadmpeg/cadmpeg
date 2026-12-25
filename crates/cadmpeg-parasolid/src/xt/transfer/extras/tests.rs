// SPDX-License-Identifier: Apache-2.0
//! Primary extras read from complete base-schema node sequences.

use super::{extras_from_records, PrimaryExtras};
use crate::records::PrimaryRecords;
use crate::test_support::transmit::{
    finish_transmit_stream, general_acorn_and_wire_stream, transmit_prefix, ShellVertexCase,
};
use crate::test_support::xt_nodes::XtNodes;

/// A partition stream of `nodes` under an embedded 13006 schema.
fn partition(nodes: &XtNodes) -> Vec<u8> {
    let mut bytes = transmit_prefix(b": TRANSMIT FILE (partition) extras", b"SCH_999_999_13006");
    bytes.extend_from_slice(&nodes.stream_body());
    bytes
}

fn extras(stream: &[u8]) -> PrimaryExtras {
    let primary = PrimaryRecords::read(stream)
        .expect("the stream reads")
        .expect("the stream frames");
    extras_from_records(&primary)
}

#[test]
fn a_solid_region_that_heads_no_shell_is_listed_with_its_body() {
    let mut nodes = XtNodes::new();
    nodes
        .body(900, 1, 901, 902)
        .region(902, 900, 901, (1, 600), b'S')
        .region(600, 900, 1, (902, 601), b'V')
        .region(601, 900, 1, (600, 1), b'S')
        .shell(901, 900, 902, 10)
        .face(10, 901, 1, 100, true, (1, 1), 1)
        .sphere(100, [0.0; 3], 1.0, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let extras = extras(&partition(&nodes));
    assert_eq!(extras.faceless_solid_regions, [(601, 900)]);
}

#[test]
fn shell_owned_vertex_chain_keeps_only_shell_owned_vertices() {
    let stream = finish_transmit_stream(general_acorn_and_wire_stream(
        ShellVertexCase::SharedBodyList,
    ));
    let extras = extras(&stream);
    let members: Vec<(u32, Vec<u32>, Vec<u32>)> = extras
        .wire_shells
        .iter()
        .map(|shell| {
            (
                shell.shell_xmt,
                shell.edges.iter().map(|(_, edge)| *edge).collect(),
                shell.vertices.clone(),
            )
        })
        .collect();
    assert_eq!(
        members,
        [
            (4, vec![], vec![20]),
            (5, vec![], vec![21]),
            (6, vec![7], vec![]),
        ]
    );
}

#[test]
fn non_shell_owned_and_contradictory_vertex_chains_keep_offending_vertices() {
    for (case, expected_shell4) in [
        (ShellVertexCase::NullOwnerChain, vec![20, 21]),
        (ShellVertexCase::ShellOwnedEdgeVertex, vec![10]),
        (ShellVertexCase::BodyOwnedEdgeVertex, vec![10, 11]),
    ] {
        let stream = finish_transmit_stream(general_acorn_and_wire_stream(case));
        let extras = extras(&stream);
        let shell4 = extras
            .wire_shells
            .iter()
            .find(|shell| shell.shell_xmt == 4)
            .expect("shell 4");
        assert_eq!(shell4.vertices, expected_shell4, "case {case:?}");
    }
}
