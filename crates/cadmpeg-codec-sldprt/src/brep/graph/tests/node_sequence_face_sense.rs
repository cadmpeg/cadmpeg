// SPDX-License-Identifier: Apache-2.0

#[test]
fn node_sequence_face_sense_reaches_cadir() {
    use super::super::{self as graph, topology, typed};
    use super::with_test_context;
    use crate::test_support::parasolid::sequence::{face_fields, sequence_of, F};
    use cadmpeg_ir::topology::Sense;
    use std::collections::HashSet;
    for (marker, expected) in [
        (b'+', Sense::Forward),
        (b'-', Sense::Reversed),
        (0, Sense::Forward),
        (b'?', Sense::Forward),
    ] {
        let mut fields = face_fields();
        fields[5] = F::P(20);
        fields[7] = F::P(100);
        fields[8] = F::C(marker);
        let (payload, offset) = sequence_of(&[(14, 10, fields)]);
        let records = topology::nodes::sequence(&payload).unwrap();
        let nodes = topology::nodes::tables(&records, &payload, offset).unwrap();
        let body = crate::test_support::parasolid::triangle_body();
        with_test_context(|ctx| {
            let mut carriers =
                graph::scan_carriers_for_role(ctx, &body, false, &HashSet::new()).unwrap();
            let mut tables = topology::scan_with_owner_attrs(
                &body,
                &carriers.curve_attrs(),
                &HashSet::new(),
                &HashSet::new(),
            );
            tables.insert_bridge(nodes.bridges()[&10].clone());
            let decoded = graph::decode_graph(
                ctx,
                &mut carriers,
                &tables,
                graph::entity::scan_metadata(&body, false),
                &typed::Facts::default(),
                &cadmpeg_ir::stream_name!("node-face-sense"),
                None,
            )
            .unwrap();
            assert_eq!(decoded.faces.len(), 1);
            assert_eq!(decoded.faces[0].sense, expected);
            assert_eq!(
                decoded
                    .losses
                    .iter()
                    .any(|note| note.code.local_code() == "topology.face-sense-invalid"),
                !matches!(marker, b'+' | b'-')
            );
        });
    }
}
