// SPDX-License-Identifier: Apache-2.0

use super::{Graph, NodeKind};
use crate::test_support::{test_bytes::encoded_xmt, with_decode_context};

const END: [u8; 4] = [0, 1, 0, 1];

fn header(version: u16, embedded: bool) -> Vec<u8> {
    let description = ": TRANSMIT FILE (partition) owned edges";
    let schema = if embedded {
        format!("SCH_999_999_{version}")
    } else {
        format!("SCH_999_{version}")
    };
    let mut bytes = b"PS".to_vec();
    for field in [description, schema.as_str()] {
        bytes.extend(u32::try_from(field.len()).unwrap().to_be_bytes());
        bytes.extend(field.as_bytes());
    }
    if embedded {
        bytes.extend(250u16.to_be_bytes());
    }
    bytes.extend(0u32.to_be_bytes());
    bytes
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

fn vertex(xmt: u32, node_id: u32) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Vertex.code()).to_be_bytes().to_vec();
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    for reference in [1, 1, 1, 1, 45] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes.extend(0.0f64.to_be_bytes());
    bytes.extend(encoded_xmt(3));
    bytes
}

/// Whether `loss` is a `record.undecoded` give-up whose text states `code`.
fn gives_up_for(
    loss: &cadmpeg_ir::report::loss::LossNote,
    code: &cadmpeg_ir::report::loss::LossKind,
) -> bool {
    loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
        && loss.message.contains(&code.to_string())
}

/// The `(offset, length)` of each part of stream 0 that `decoded` gives up.
fn given_up_spans(decoded: &cadmpeg_ir::codec::DecodeResult) -> Vec<(usize, usize)> {
    decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind())
        .filter(|loss| {
            loss.message.starts_with("part ") && loss.message.contains(" stream=\"nx:parasolid#0:")
        })
        .filter_map(|loss| {
            let field = |name: &str| -> Option<usize> {
                let (_, rest) = loss.message.split_once(&format!(" {name}="))?;
                rest.split(|c: char| !c.is_ascii_digit())
                    .next()?
                    .parse()
                    .ok()
            };
            Some((field("offset")?, field("length")?))
        })
        .collect()
}

/// A first-use base-schema BODY: `highest_node_id`, then pointers, reals,
/// and bytes.
fn body(xmt: u32, highest_node_id: u32) -> Vec<u8> {
    stored_body(true, xmt, highest_node_id, 1.0e-8)
}

/// A base-schema BODY that stores `res_linear`; `first` writes the type's
/// first-use declaration.
fn stored_body(first: bool, xmt: u32, highest_node_id: u32, res_linear: f64) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Body.code()).to_be_bytes().to_vec();
    if first {
        bytes.push(255);
    }
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(highest_node_id.to_be_bytes());
    for _ in 0..6 {
        bytes.extend(encoded_xmt(1));
    }
    bytes.extend(1.0e3f64.to_be_bytes());
    bytes.extend(res_linear.to_be_bytes());
    for _ in 0..3 {
        bytes.extend(encoded_xmt(1));
    }
    bytes.push(0);
    bytes.extend(encoded_xmt(1));
    bytes.extend([1, 0]);
    for _ in 0..7 {
        bytes.extend(encoded_xmt(1));
    }
    bytes
}

/// A first-use base-schema REGION owned by `body`.
fn region(xmt: u32, node_id: u32, body: u32) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Region.code()).to_be_bytes().to_vec();
    bytes.push(255);
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    for reference in [1, body, 1, 1, 1] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes.push(b'S');
    bytes
}

/// A first-use EDGE whose edit program inserts a pointer before `tolerance`.
fn edited_edge(xmt: u32, node_id: u32) -> Vec<u8> {
    let mut bytes = 16u16.to_be_bytes().to_vec();
    bytes.push(11);
    bytes.extend(b"CC");
    bytes.push(b'I');
    bytes.push(5);
    bytes.extend(b"extra");
    bytes.extend(12u16.to_be_bytes());
    bytes.extend([0, 1]);
    bytes.extend(b"CCCCCCCC");
    bytes.push(b'Z');
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(node_id.to_be_bytes());
    bytes.extend(encoded_xmt(1));
    bytes.extend(encoded_xmt(1));
    bytes.extend(0.0f64.to_be_bytes());
    for reference in [45, 1, 46, 9, 1, 1, 3] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes
}

fn parse(bytes: &[u8]) -> Graph {
    Graph::parse_source(bytes).unwrap()
}

#[test]
fn primary_edge_full_node_id_does_not_require_a_complete_graph() {
    with_decode_context(|_ctx| {
        for version in [11004, 13006] {
            for embedded in [false, true] {
                let mut bytes = header(version, embedded);
                let start = bytes.len();
                bytes.extend(edge(embedded, 11, u32::MAX, 0.0));
                let end = bytes.len();
                bytes.extend(END);
                let graph = parse(&bytes);
                let edge = graph.get(NodeKind::Edge, 11).expect("owned EDGE");
                assert_eq!(
                    (edge.pos(), edge.end, edge.node_id()),
                    (start, end, Some(u32::MAX))
                );
            }
        }
    });
}

#[test]
fn primary_edge_inside_an_array_is_not_a_node() {
    with_decode_context(|_ctx| {
        let fake = edge(false, 11, 73, 0.0);
        let mut bytes = header(13006, false);
        bytes.extend(96u16.to_be_bytes());
        bytes.extend(u32::try_from(fake.len() / 2).unwrap().to_be_bytes());
        bytes.extend(encoded_xmt(50));
        bytes.extend(fake);
        bytes.extend(END);
        let graph = parse(&bytes);
        assert_eq!(graph.kind_count(NodeKind::Edge), 0);
        assert!(graph.primary_edge_refusals().is_empty());
    });
}

#[test]
fn candidate_inside_a_framed_record_does_not_invalidate_the_framed_node() {
    with_decode_context(|_ctx| {
        let fake = vertex(82, 74);
        let mut bytes = header(13006, false);
        let start = bytes.len();
        let real = vertex(82, 73);
        let end = start + real.len();
        bytes.extend(real);
        bytes.extend(96u16.to_be_bytes());
        bytes.extend(u32::try_from(fake.len() / 2).unwrap().to_be_bytes());
        bytes.extend(encoded_xmt(50));
        bytes.extend(fake);
        bytes.extend(END);
        let graph = parse(&bytes);
        let vertex = graph.get(NodeKind::Vertex, 82).expect("framed VERTEX");
        assert_eq!(
            (vertex.pos(), vertex.end, vertex.node_id()),
            (start, end, Some(73))
        );
        assert_eq!(graph.kind_count(NodeKind::Vertex), 1);
    });
}

#[test]
fn primary_edge_stopped_or_terminated_cursor_never_resumes_scanning() {
    with_decode_context(|_ctx| {
        for suffix in [vec![0, 0], END.to_vec()] {
            let mut bytes = header(13006, false);
            bytes.extend(suffix);
            bytes.extend(edge(false, 11, 73, 0.0));
            assert_eq!(parse(&bytes).kind_count(NodeKind::Edge), 0);
        }
    });
}

#[test]
fn primary_edge_first_use_and_extended_identity_are_independent() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(edge(true, 11, 73, 0.0));
        let start = bytes.len();
        let identity = 32_767 + 255;
        bytes.extend(edge(false, identity, 74, 0.0));
        bytes.extend(END);
        let graph = parse(&bytes);
        assert_eq!(graph.kind_count(NodeKind::Edge), 2);
        assert_eq!(graph.get(NodeKind::Edge, identity).unwrap().pos(), start);
    });
}

#[test]
fn primary_edge_duplicate_identity_with_invalid_scalar_denies_both() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, false);
        bytes.extend(edge(false, 11, 73, 0.0));
        bytes.extend(edge(false, 11, 74, f64::NAN));
        bytes.extend(END);
        assert_eq!(parse(&bytes).kind_count(NodeKind::Edge), 0);
    });
}

#[test]
fn primary_edge_complete_prefix_survives_a_later_stop() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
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
    let file = crate::test_support::test_prt::prt_with_partition(&bytes);
    let decoded = crate::NxCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .expect("retained stopped primary stream");
    let code = crate::loss::NxLossCode::PrimaryEdgeUnresolved.kind();
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| gives_up_for(loss, &code))
            .count(),
        1
    );
    assert_eq!(given_up_spans(&decoded), [(stop, bytes.len() - stop)]);
}

#[test]
fn primary_stop_with_no_unread_bytes_or_a_terminator_reports_no_unread_region() {
    with_decode_context(|_ctx| {
        let mut exhausted = header(13006, false);
        exhausted.extend(edge(false, 11, 73, 0.0));
        assert_eq!(parse(&exhausted).primary_unread_from(), None);
        let mut terminated = exhausted.clone();
        terminated.extend(END);
        terminated.extend([0, 0, 7]);
        assert_eq!(parse(&terminated).primary_unread_from(), None);
        let mut stopped = exhausted.clone();
        let offset = stopped.len();
        stopped.extend([0, 0]);
        assert_eq!(parse(&stopped).primary_unread_from(), Some(offset));
    });
}

#[test]
fn primary_edge_unsupported_header_preserves_the_legacy_path() {
    with_decode_context(|_ctx| {
        let bytes = edge(false, 11, 73, 0.0);
        assert_eq!(parse(&bytes).kind_count(NodeKind::Edge), 1);
    });
}

#[test]
fn primary_edge_complete_duplicate_records_report_a_scoped_refusal() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    let mut bytes = header(13006, false);
    let first = bytes.len();
    bytes.extend(edge(false, 11, 73, 0.0));
    let second = bytes.len();
    bytes.extend(edge(false, 11, 74, f64::NAN));
    bytes.extend(END);
    with_decode_context(|_ctx| {
        assert_eq!(
            parse(&bytes)
                .primary_edge_refusals()
                .iter()
                .map(|(_, range)| range.start)
                .collect::<Vec<_>>(),
            [first, second]
        );
    });
    let file = crate::test_support::test_prt::prt_with_partition(&bytes);
    let decoded = crate::NxCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .expect("retained duplicate EDGE Source");
    let code = crate::loss::NxLossCode::PrimaryEdgeUnresolved.kind();
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| gives_up_for(loss, &code))
            .count(),
        2
    );
    let end = bytes.len() - END.len();
    assert_eq!(
        given_up_spans(&decoded),
        [(first, second - first), (second, end - second)]
    );
}

/// A base-schema type-38 record with five construction references.
fn intersection(xmt: u32, supports: [u32; 2]) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Intersection.code())
        .to_be_bytes()
        .to_vec();
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(7u32.to_be_bytes());
    for reference in [1, 1, 1, 1, 1] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes.push(b'+');
    for reference in [supports[0], supports[1], 1, 1, 1] {
        bytes.extend(encoded_xmt(reference));
    }
    bytes
}

fn point(xmt: u32) -> Vec<u8> {
    let mut bytes = u16::from(NodeKind::Point.code()).to_be_bytes().to_vec();
    bytes.extend(encoded_xmt(xmt));
    bytes.extend(9u32.to_be_bytes());
    for reference in [1, 1, 1, 1] {
        bytes.extend(encoded_xmt(reference));
    }
    for value in [0.0f64; 3] {
        bytes.extend(value.to_be_bytes());
    }
    bytes
}

#[test]
fn a_terminated_type_38_record_without_intersection_data_ends_at_its_fifth_reference() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, false);
        let start = bytes.len();
        bytes.extend(intersection(3, [20, 21]));
        let end = bytes.len();
        bytes.extend(point(5));
        bytes.extend(END);
        let graph = parse(&bytes);
        let node = graph.get(NodeKind::Intersection, 3).expect("type-38 node");
        assert_eq!((node.pos(), node.end), (start, end));
        let curves = graph.composite_curves();
        assert_eq!(curves.len(), 1);
        assert!(curves[0].references[2..].iter().all(Option::is_none));
        assert!(graph.get(NodeKind::Point, 5).is_some());
    });
}

#[test]
fn a_type_38_record_without_intersection_data_before_an_edge_keeps_its_node() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(intersection_first_use(3, [20, 21]));
        let end = bytes.len();
        bytes.extend(edge(true, 11, 7, 0.0));
        bytes.extend(END);
        let graph = parse(&bytes);
        let node = graph.get(NodeKind::Intersection, 3).expect("type-38 node");
        assert_eq!(node.end, end);
        assert_eq!(graph.composite_curves().len(), 1);
        assert!(graph.get(NodeKind::Edge, 11).is_some());
    });
}

/// [`intersection`] with the first-use `ff` of an embedded-schema stream.
fn intersection_first_use(xmt: u32, supports: [u32; 2]) -> Vec<u8> {
    let mut bytes = intersection(xmt, supports);
    bytes.insert(2, 255);
    bytes
}

#[test]
fn terminated_body_and_region_keep_their_framed_identity_and_span() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        let body_at = bytes.len();
        bytes.extend(body(3, 40));
        let region_at = bytes.len();
        bytes.extend(region(5, 41, 3));
        let end = bytes.len();
        bytes.extend(END);
        let graph = parse(&bytes);
        let body = graph.get(NodeKind::Body, 3).expect("framed BODY");
        let highest_node_id = body.node_id();
        assert_eq!(
            (body.pos(), body.end(), highest_node_id),
            (body_at, region_at, Some(40))
        );
        let region = graph.get(NodeKind::Region, 5).expect("framed REGION");
        assert_eq!(
            (region.pos(), region.end(), region.node_id()),
            (region_at, end, Some(41))
        );
    });
}

#[test]
fn terminated_edge_with_an_inserted_base_field_is_refused() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend(edited_edge(11, 73));
        bytes.extend(END);
        let graph = parse(&bytes);
        assert_eq!(graph.kind_count(NodeKind::Edge), 0);
        assert_eq!(
            graph
                .primary_edge_refusals()
                .iter()
                .map(|(_, range)| range.start)
                .collect::<Vec<_>>(),
            [start]
        );
    });
}

/// A first-use VERTEX whose edit program either retypes `point` to a LINE
/// pointer or inserts a pointer before `tolerance`.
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
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    for retype_point in [false, true] {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend(edited_vertex(7, 73, retype_point));
        bytes.extend(END);
        with_decode_context(|_ctx| {
            let graph = parse(&bytes);
            assert_eq!(graph.kind_count(NodeKind::Vertex), 0);
            assert_eq!(
                graph
                    .primary_node_refusals()
                    .iter()
                    .map(|(kind, _, range)| (*kind, range.start))
                    .collect::<Vec<_>>(),
                [(NodeKind::Vertex, start)]
            );
        });
        let file = crate::test_support::test_prt::prt_with_partition(&bytes);
        let decoded = crate::NxCodec
            .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
            .expect("retained edited VERTEX Source");
        let code = crate::loss::NxLossCode::PrimaryNodeUnresolved.kind();
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| gives_up_for(loss, &code))
                .count(),
            1
        );
        assert_eq!(
            given_up_spans(&decoded),
            [(start, bytes.len() - END.len() - start)]
        );
    }
}

#[test]
fn terminated_vertices_that_share_an_identity_are_both_refused() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, false);
        let first = bytes.len();
        bytes.extend(vertex(82, 73));
        let second = bytes.len();
        bytes.extend(vertex(82, 74));
        bytes.extend(END);
        let graph = parse(&bytes);
        assert_eq!(graph.kind_count(NodeKind::Vertex), 0);
        assert_eq!(
            graph
                .primary_node_refusals()
                .iter()
                .map(|(kind, _, range)| (*kind, range.start))
                .collect::<Vec<_>>(),
            [(NodeKind::Vertex, first), (NodeKind::Vertex, second)]
        );
    });
}

/// A base-schema FIN: the nine references, then the sense byte.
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
fn terminated_vertex_loop_fin_is_admitted() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, false);
        bytes.extend(fin(49, [1, 50, 49, 49, 13, 1, 1, 1, 1], b'?'));
        bytes.extend(END);
        let graph = parse(&bytes);
        assert!(graph.primary_node_refusals().is_empty());
        let node = graph.get(NodeKind::Fin, 49).expect("vertex-loop FIN");
        assert!(node.fin_fields().is_none());
        let fields = node.vertex_loop_fin_fields().expect("vertex-loop fields");
        assert_eq!(
            (fields.loop_xmt.map(u32::from), fields.vertex.map(u32::from)),
            (Some(50), Some(13))
        );
    });
}

#[test]
fn terminated_query_sense_fin_of_another_form_reports_its_unresolved_projection() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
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
            assert_eq!(
                graph
                    .primary_node_refusals()
                    .iter()
                    .map(|(kind, _, range)| (*kind, range.start))
                    .collect::<Vec<_>>(),
                [(NodeKind::Fin, start)]
            );
        });
        let file = crate::test_support::test_prt::prt_with_partition(&bytes);
        let decoded = crate::NxCodec
            .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
            .expect("retained FIN Source");
        let code = crate::loss::NxLossCode::PrimaryNodeUnresolved.kind();
        assert_eq!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|loss| gives_up_for(loss, &code))
                .count(),
            1
        );
    }
}

#[test]
fn each_framed_body_keeps_its_stored_linear_resolution() {
    with_decode_context(|_ctx| {
        let mut bytes = header(13006, true);
        bytes.extend(stored_body(true, 3, 40, 1.0e-8));
        bytes.extend(stored_body(false, 5, 50, 1.0e-6));
        bytes.extend(END);
        let graph = parse(&bytes);
        assert_eq!(
            graph
                .body_linear_resolutions()
                .iter()
                .map(|(&xmt, &resolution)| (xmt, resolution))
                .collect::<Vec<_>>(),
            [(3, 1.0e-8), (5, 1.0e-6)]
        );
    });
}

#[test]
fn a_body_past_the_primary_stop_keeps_its_stored_linear_resolution() {
    with_decode_context(|_ctx| {
        let stream = crate::test_support::test_streams::primary_stopped_topology_stream(1.0e-6);
        let graph = parse(&stream);
        assert!(graph.primary_unread_from().is_some());
        assert_eq!(
            graph
                .body_linear_resolutions()
                .iter()
                .map(|(&xmt, &resolution)| (xmt, resolution))
                .collect::<Vec<_>>(),
            [(2, 1.0e-6)]
        );
    });
}

/// The PS-25 fields of `form` that a [`declared_body`] can set, each with a
/// nonzero value.
///
/// [`declared_body`]: crate::test_support::test_streams::declared_body
fn unprojected_fields(form: u8) -> Vec<(&'static str, u32)> {
    [
        ("lattice", 36, 35),
        ("mesh", 34, 34),
        ("polyline", 34, 34),
        ("boundary_lattice", 36, 36),
        ("boundary_mesh", 34, 34),
        ("boundary_polyline", 34, 34),
        ("mesh_offset_data", 34, 34),
        ("child", 12, 29),
        ("lowest_node_id", 5, 29),
    ]
    .into_iter()
    .filter(|(_, _, first_form)| form >= *first_form)
    .map(|(name, value, _)| (name, value))
    .collect()
}

#[test]
fn terminated_declared_body_that_a_shell_names_is_admitted_with_its_unprojected_fields() {
    use crate::test_support::test_streams::primary_terminated_declared_body_stream;
    for form in [27, 29, 34, 35, 36] {
        let all = unprojected_fields(form);
        for set in [&[][..], &all[..]] {
            let bytes = primary_terminated_declared_body_stream(form, set);
            with_decode_context(|_ctx| {
                let graph = parse(&bytes);
                assert!(graph.primary_node_refusals().is_empty(), "{form} {set:?}");
                assert!(graph.get(NodeKind::Body, 2).is_some(), "{form} {set:?}");
                assert_eq!(
                    graph.body_unprojected_fields(2),
                    set.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
                    "{form} {set:?}"
                );
            });
        }
    }
}

#[test]
fn terminated_declared_body_that_no_shell_names_keeps_the_base_layout_rule() {
    use crate::test_support::test_streams::declared_body;
    for form in [27, 29, 34, 35, 36] {
        let mut bytes = header(13006, true);
        let start = bytes.len();
        bytes.extend(declared_body(form, 3, &[]));
        bytes.extend(END);
        with_decode_context(|_ctx| {
            let graph = parse(&bytes);
            let refused = form >= 34;
            assert_eq!(
                graph.kind_count(NodeKind::Body),
                usize::from(!refused),
                "{form}"
            );
            assert_eq!(
                graph
                    .primary_node_refusals()
                    .iter()
                    .map(|(kind, _, range)| (*kind, range.start))
                    .collect::<Vec<_>>(),
                if refused {
                    vec![(NodeKind::Body, start)]
                } else {
                    vec![]
                },
                "{form}"
            );
        });
    }
}

#[test]
fn terminated_declared_body_with_another_field_name_is_refused() {
    use crate::test_support::test_streams::primary_terminated_declared_body_stream;
    for (form, from, to) in [
        (34, &b"\x08polyline"[..], &b"\x08polylind"[..]),
        (35, b"\x07lattice", b"\x07latticf"),
        (36, b"\x07lattice", b"\x07latticf"),
    ] {
        let mut bytes = primary_terminated_declared_body_stream(form, &[]);
        let at = bytes
            .windows(from.len())
            .position(|window| window == from)
            .unwrap();
        bytes.splice(at..at + from.len(), to.iter().copied());
        let start = bytes
            .windows(2)
            .position(|window| window == [0, 12])
            .unwrap();
        with_decode_context(|_ctx| {
            let graph = parse(&bytes);
            assert_eq!(graph.kind_count(NodeKind::Body), 0, "{form}");
            assert!(
                graph
                    .primary_node_refusals()
                    .iter()
                    .any(|(kind, _, range)| *kind == NodeKind::Body && range.start == start),
                "{form}"
            );
        });
    }
}

mod child_lists {
    use std::collections::{BTreeMap, BTreeSet};

    use crate::topology::primary_edges::{child_parts, BodyLinks, RegionLinks};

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
