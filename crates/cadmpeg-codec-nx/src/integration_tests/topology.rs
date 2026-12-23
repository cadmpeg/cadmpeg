// SPDX-License-Identifier: Apache-2.0
//! Topology graph and NX loss contracts over synthesized NX streams.

#![allow(clippy::unwrap_used)]

use cadmpeg_core::decode::View;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_parasolid::xt::node_kind::NodeKind;
use cadmpeg_parasolid::xt::topology::{FaceLoopFailure, Graph, Node};
use std::io::Cursor;

use crate::loss::NxLossCode;
use crate::test_support::test_deltas::partnered_trimmed_topology_partition_stream;
use crate::test_support::test_prt::prt_with_partition;
use crate::NxCodec;
use cadmpeg_parasolid::test_support::fixed_streams::charted_intersection_with_edge_endpoint_witnesses_stream;
use cadmpeg_parasolid::test_support::fixed_streams::offset_surface_topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::{put_f64, put_ref, record};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;

mod give_ups;
mod primary_edges;
mod vertex_loops;

#[test]
fn topology_retains_shell_body_identity_without_body_record() {
    let mut stream = topology_partition_stream();
    let body = stream
        .windows(4)
        .position(|window| window == [0, 12, 0, 2])
        .expect("body record");
    stream[body..body + 24].fill(0xff);

    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, &ParasolidFixedLayout);
    assert!(graph.get(NodeKind::Body, 2).is_none());
    assert_eq!(graph.body_shape_shells().count(), 1);

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.bodies[0].id.as_str(), "nx:s0:body#2");
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn topology_accepts_complete_fixed_nodes_across_the_u32_identifier_domain() {
    let mut stream = topology_partition_stream();
    let fixed_nodes = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, &ParasolidFixedLayout)
        .nodes()
        .filter(|node| node.kind() != NodeKind::Fin)
        .map(|node| (node.pos(), node.shift()))
        .collect::<Vec<_>>();
    for (ordinal, (pos, shift)) in fixed_nodes.into_iter().enumerate() {
        let node_id = u32::MAX - u32::try_from(ordinal).unwrap();
        stream[pos + 4 + shift..pos + 8 + shift].copy_from_slice(&node_id.to_be_bytes());
    }

    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, &ParasolidFixedLayout);

    assert_eq!(graph.body_shape_shells().count(), 1);
    assert_eq!(graph.body_shape_face_count(), 1);
    assert!(graph.has_complete_body_topology());
    assert!(graph
        .nodes()
        .filter(|node| node.kind() != NodeKind::Fin)
        .all(|node| View::u32_be_at(node.bytes(), 4).is_some_and(|id| id > 1_000_000)));

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn topology_admits_high_identity_carriers_from_typed_topology_slots() {
    let mut stream = topology_partition_stream();
    let initial_graph = Graph::parse(&stream, &ParasolidFixedLayout);
    for (kind, xmt) in [(50, 6), (30, 9), (29, 11)] {
        let node = initial_graph
            .get(NodeKind::try_from(kind).unwrap(), xmt)
            .unwrap();
        let node_id_offset = node.pos() + 4 + node.shift();
        stream[node_id_offset..node_id_offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());
    }

    let graph = Graph::parse(&stream, &ParasolidFixedLayout);

    for (kind, xmt) in [(50, 6), (30, 9), (29, 11)] {
        assert_eq!(
            graph
                .get(NodeKind::try_from(kind).unwrap(), xmt)
                .and_then(|node| node.u32_at(4)),
            Some(u32::MAX)
        );
    }
    assert!(graph.has_complete_body_topology());

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(result.ir().geometry.points.len(), 1);
}

#[test]
fn topology_closes_high_identity_procedural_surface_dependencies() {
    let mut stream = offset_surface_topology_partition_stream();
    let initial_graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let offset = initial_graph.get(NodeKind::OffsetSurface, 12).unwrap();
    let node_id_offset = offset.pos() + 4 + offset.shift();
    stream[node_id_offset..node_id_offset + 4].copy_from_slice(&u32::MAX.to_be_bytes());

    let graph = Graph::parse(&stream, &ParasolidFixedLayout);

    assert_eq!(
        graph
            .get(NodeKind::OffsetSurface, 12)
            .and_then(|node| node.u32_at(4)),
        Some(u32::MAX)
    );
    assert_eq!(graph.offset_surfaces().len(), 1);

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.procedural_surfaces.len(), 1);
}

#[test]
fn topology_accepts_cached_last_face_and_implicit_region_identity() {
    let mut stream = topology_partition_stream();
    let shell = stream
        .windows(4)
        .position(|window| window == [0, 13, 0, 3])
        .expect("shell record");
    put_ref(&mut stream, shell + 22, 4);
    let region = stream
        .windows(4)
        .position(|window| window == [0, 19, 0, 12])
        .expect("region record");
    stream[region..region + 16].fill(0xff);
    let mut second_face = record(14, 39);
    put_ref(&mut second_face, 2, 20);
    put_f64(&mut second_face, 10, 0.000_2);
    put_ref(&mut second_face, 18, 1);
    put_ref(&mut second_face, 20, 1);
    put_ref(&mut second_face, 22, 1);
    put_ref(&mut second_face, 24, 3);
    put_ref(&mut second_face, 26, 6);
    second_face[28] = b'+';
    stream.extend(second_face);

    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, &ParasolidFixedLayout);
    assert!(graph.get(NodeKind::Region, 12).is_none());
    assert_eq!(graph.body_shape_shells().count(), 1);
    assert_eq!(graph.body_shape_face_count(), 2);

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert_eq!(result.ir().geometry.regions.len(), 1);
    assert_eq!(
        result.ir().geometry.regions[0].id.as_str(),
        "nx:s0:region#12"
    );
    assert_eq!(result.ir().geometry.faces.len(), 2);
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn topology_rejects_nonreciprocal_fin_ring() {
    let mut stream = topology_partition_stream();
    let fin = stream
        .windows(4)
        .position(|window| window == [0, 17, 0, 7])
        .expect("fin record");
    put_ref(&mut stream, fin + 8, 99);
    let graph = cadmpeg_parasolid::xt::topology::Graph::parse(&stream, &ParasolidFixedLayout);
    assert!(graph.face_loop_rings(4).is_err());

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .unwrap();
    assert!(result.ir().geometry.loops.is_empty());
    assert!(result.ir().geometry.coedges.is_empty());
    assert!(result.ir().geometry.edges.is_empty());

    let mut broken_partner = topology_partition_stream();
    let fin = broken_partner
        .windows(4)
        .position(|window| window == [0, 17, 0, 7])
        .expect("fin record");
    put_ref(&mut broken_partner, fin + 14, 99);
    let graph = Graph::parse(&broken_partner, &ParasolidFixedLayout);
    assert!(graph.face_loop_rings(4).is_err());
}

#[test]
fn unresolved_fin_edge_records_face_boundary_loss() {
    let mut stream = topology_partition_stream();
    let fin = stream
        .windows(4)
        .position(|window| window == [0, 17, 0, 7])
        .expect("FIN");
    put_ref(&mut stream, fin + 16, 99);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    assert!(matches!(
        graph.face_loop_rings(4),
        Err(FaceLoopFailure::UnresolvedFinEdge {
            loop_xmt: 5,
            fin_xmt: 7,
            edge_xmt: Some(99),
        })
    ));

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.loops.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == NxLossCode::TopologyFaceLoopUnresolved.kind()
            && loss.message.contains("FIN 7")
            && loss.message.contains("EDGE 99")
    }));
}

#[test]
fn admitted_loop_records_loss_when_its_edge_cannot_emit() {
    let mut stream = topology_partition_stream();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let vertex = graph.get(NodeKind::Vertex, 10).expect("vertex");
    put_ref(&mut stream, vertex.pos() + 16, 99);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    assert!(graph.face_loop_rings(4).is_ok());

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert!(result.ir().geometry.loops.is_empty());
    assert!(result.report().losses.iter().any(|loss| {
        loss.code == NxLossCode::TopologyLoopRingUnresolved.kind()
            && loss.message.contains("LOOP 5")
    }));
}

#[test]
fn linked_fin_ring_order_is_emitted() {
    let mut stream = charted_intersection_with_edge_endpoint_witnesses_stream();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let loop_node = graph.get(NodeKind::Loop, 5).expect("loop node");
    put_ref(&mut stream, loop_node.pos() + 10, 13);
    let first_fin = graph.get(NodeKind::Fin, 7).expect("first FIN");
    put_ref(&mut stream, first_fin.pos() + 8, 6);
    let second_fin = graph.get(NodeKind::Fin, 13).expect("second FIN");
    put_ref(&mut stream, second_fin.pos() + 10, 6);
    let mut third_fin = record(17, 23);
    put_ref(&mut third_fin, 2, 6);
    put_ref(&mut third_fin, 6, 5);
    put_ref(&mut third_fin, 8, 13);
    put_ref(&mut third_fin, 10, 7);
    put_ref(&mut third_fin, 12, 14);
    put_ref(&mut third_fin, 14, 1);
    put_ref(&mut third_fin, 16, 8);
    put_ref(&mut third_fin, 18, 12);
    third_fin[22] = b'+';
    stream.extend(third_fin);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    assert_eq!(
        graph.face_loop_rings(4).expect("source ring")[0].1,
        vec![13, 7, 6]
    );

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    let ids = result.ir().geometry.loops[0]
        .coedges()
        .iter()
        .map(cadmpeg_ir::ids::CoedgeId::as_str)
        .collect::<Vec<_>>();
    assert!(
        ids[0].ends_with("#13") && ids[1].ends_with("#7") && ids[2].ends_with("#6"),
        "{ids:?}"
    );
}

#[test]
fn face_loop_chain_order_is_emitted() {
    let mut stream = partnered_trimmed_topology_partition_stream();
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let face = graph.get(NodeKind::Face, 4).expect("first face");
    let first_loop = graph.get(NodeKind::Loop, 5).expect("first loop");
    let second_loop = graph.get(NodeKind::Loop, 21).expect("second loop");
    put_ref(&mut stream, face.pos() + 22, 21);
    put_ref(&mut stream, second_loop.pos() + 12, 4);
    put_ref(&mut stream, second_loop.pos() + 14, 5);
    put_ref(&mut stream, first_loop.pos() + 14, 1);
    let graph = Graph::parse(&stream, &ParasolidFixedLayout);
    let source = graph.face_loop_rings(4).expect("linked loop chain");
    assert_eq!(
        source.iter().map(|(xmt, _)| *xmt).collect::<Vec<_>>(),
        vec![21, 5]
    );

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str().ends_with("#4"))
        .expect("face");
    let ids = face
        .loops
        .stated()
        .map(cadmpeg_ir::ids::LoopId::as_str)
        .collect::<Vec<_>>();
    assert!(ids[0].ends_with("#21") && ids[1].ends_with("#5"), "{ids:?}");
}

/// The body node ids of stream 0 of an NX part.
fn stream_body_node_ids(
    graph: &Graph,
) -> Result<
    std::collections::BTreeMap<cadmpeg_ir::ids::BodyId, std::collections::BTreeSet<u32>>,
    cadmpeg_core::CodecError,
> {
    use cadmpeg_parasolid::xt::identity::{
        ParasolidIdentityProfile, XtIdentityKind, XtIdentityProfile, XtScopeRole,
    };
    let profile = ParasolidIdentityProfile::new("nx");
    cadmpeg_parasolid::xt::topology::body_node_ids(
        graph,
        &profile.scope(XtScopeRole::Stream(0))?,
        profile.kind(XtIdentityKind::Body),
    )
}

#[test]
fn body_node_ids_omit_the_vertex_loop_vertex_that_emission_omits() {
    let mut resolved = crate::test_support::test_streams::vertex_loop_topology_partition_stream(40);
    let apex = crate::test_support::test_bytes::record_offset(&resolved, 18, 40);
    resolved[apex + 4..apex + 8].copy_from_slice(&777_u32.to_be_bytes());
    let graph = Graph::parse(&resolved, &ParasolidFixedLayout);
    let vertex_id = graph
        .get(NodeKind::Vertex, 40)
        .and_then(|vertex| vertex.u32_at(4))
        .expect("vertex node id");
    let resolved_ids = stream_body_node_ids(&graph).expect("body node ids");
    assert_eq!(resolved_ids.len(), 1);
    let mut expected = resolved_ids.values().next().expect("body").clone();
    assert_eq!(vertex_id, 777);
    assert!(expected.remove(&vertex_id));

    let mut unresolved = resolved;
    cadmpeg_parasolid::test_support::fixed_streams::put_ref(&mut unresolved, apex + 16, 99);
    let graph = Graph::parse(&unresolved, &ParasolidFixedLayout);
    assert!(graph.get(NodeKind::Vertex, 40).is_some());
    let unresolved_ids = stream_body_node_ids(&graph).expect("body node ids");
    assert_eq!(
        unresolved_ids.keys().collect::<Vec<_>>(),
        resolved_ids.keys().collect::<Vec<_>>()
    );
    assert_eq!(unresolved_ids.values().next(), Some(&expected));
}
