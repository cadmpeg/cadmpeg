// SPDX-License-Identifier: Apache-2.0
//! Primary extras read from complete base-schema node sequences.

use crate::test_support::transmit::transmit_prefix;
use crate::test_support::xt_nodes::XtNodes;

/// A partition stream of `nodes` under an embedded 13006 schema.
fn partition(nodes: &XtNodes) -> Vec<u8> {
    let mut bytes = transmit_prefix(b": TRANSMIT FILE (partition) extras", b"SCH_999_999_13006");
    bytes.extend_from_slice(&nodes.stream_body());
    bytes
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
    let stream = partition(&nodes);
    let primary = crate::records::PrimaryRecords::read(&stream)
        .expect("the stream reads")
        .expect("the stream frames");
    let extras = super::extras_from_records(&primary);
    assert_eq!(extras.faceless_solid_regions, [(601, 900)]);
}
