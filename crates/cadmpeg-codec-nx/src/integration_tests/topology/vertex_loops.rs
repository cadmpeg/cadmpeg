// SPDX-License-Identifier: Apache-2.0
//! Vertex loops of NX faces: the vertex boundary a resolved vertex-loop FIN
//! states, and the loss and give-ups of one whose VERTEX does not resolve.

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use super::{FaceLoopFailure, Graph, Node, NodeKind};
use crate::loss::NxLossCode;
use crate::test_support::test_prt::prt_with_partition;
use crate::test_support::test_streams::{push_vertex_loop, vertex_loop_topology_partition_stream};
use crate::NxCodec;
use cadmpeg_parasolid::test_support::fixed_streams::topology_partition_stream;
use cadmpeg_parasolid::test_support::fixed_streams::{put_f64, put_ref, record};
use cadmpeg_parasolid::xt::layout_profile::ParasolidFixedLayout;

fn parse(stream: &[u8]) -> Graph {
    Graph::parse(stream, &ParasolidFixedLayout)
}

#[test]
fn vertex_loop_fin_emits_a_vertex_boundary_beside_the_ring_loop() {
    let stream = vertex_loop_topology_partition_stream(40);
    let graph = parse(&stream);
    assert_eq!(
        graph.face_loop_rings(4).expect("face loops"),
        vec![(5, vec![7]), (21, vec![22])]
    );
    assert_eq!(
        graph
            .get(NodeKind::Fin, 22)
            .and_then(Node::vertex_loop_fin_fields)
            .map(|fields| (fields.loop_xmt, fields.vertex)),
        Some((
            cadmpeg_parasolid::xmt::XmtTarget::from_wire(21),
            cadmpeg_parasolid::xmt::XmtTarget::from_wire(40)
        ))
    );
    assert!(graph.has_complete_body_topology());

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    let model = &result.ir().geometry;
    assert_eq!(model.faces.len(), 1);
    let loops = model.faces[0]
        .loops
        .stated()
        .map(cadmpeg_ir::ids::LoopId::as_str)
        .collect::<Vec<_>>();
    assert!(
        loops.len() == 2 && loops[0].ends_with("#5") && loops[1].ends_with("#21"),
        "{loops:?}"
    );
    let vertex_loop = model
        .loops
        .iter()
        .find(|loop_| loop_.id.as_str().ends_with("#21"))
        .expect("vertex loop");
    let (vertex, pcurves) = vertex_loop.singular_vertex().expect("vertex boundary");
    assert!(vertex.as_str().ends_with("#40"), "{vertex:?}");
    assert!(pcurves.is_empty());
    assert!(model.vertices.iter().any(|kept| &kept.id == vertex));
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == NxLossCode::TopologyVertexLoopUnresolved.kind()));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn an_unresolved_vertex_loop_is_omitted_and_its_face_is_kept() {
    let mut stream = topology_partition_stream();
    let graph = parse(&stream);
    let face = graph.get(NodeKind::Face, 4).expect("first face");
    put_ref(&mut stream, face.pos() + 18, 30);
    let mut second_face = record(14, 39);
    put_ref(&mut second_face, 2, 30);
    put_ref(&mut second_face, 8, 1);
    put_f64(&mut second_face, 10, 0.000_2);
    put_ref(&mut second_face, 18, 1);
    put_ref(&mut second_face, 20, 4);
    put_ref(&mut second_face, 22, 31);
    put_ref(&mut second_face, 24, 3);
    put_ref(&mut second_face, 26, 6);
    second_face[28] = b'+';
    stream.extend(second_face);
    push_vertex_loop(&mut stream, 31, 32, 30, 99);
    let graph = parse(&stream);
    assert_eq!(
        graph.face_loop_rings(30),
        Err(FaceLoopFailure::UnresolvedLoopVertex {
            loop_xmt: 31,
            fin_xmt: 32,
            vertex_xmt: Some(99),
        })
    );

    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    let model = &result.ir().geometry;
    assert_eq!(model.faces.len(), 2);
    let face = model
        .faces
        .iter()
        .find(|face| face.id.as_str() == "nx:s0:face#30")
        .expect("FACE 30 is kept");
    assert!(face.loops.stated().next().is_none(), "{:?}", face.loops);
    assert!(face.loops.is_partial(), "{:?}", face.loops);
    assert!(model
        .loops
        .iter()
        .all(|loop_| loop_.singular_vertex().is_none()));
    assert!(model
        .shells
        .iter()
        .any(|shell| shell.id.as_str() == "nx:s0:shell#3"));
    assert!(model
        .bodies
        .iter()
        .any(|body| body.id.as_str() == "nx:s0:body#2"));
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == NxLossCode::TopologyVertexLoopUnresolved.kind()
                && loss.message.contains("LOOP 31 of FACE 30")
                && loss.message.contains("VERTEX 99")
        }),
        "{:#?}",
        result.report().losses
    );
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn a_face_keeps_its_ring_loop_when_its_vertex_loop_is_unresolved() {
    let stream = vertex_loop_topology_partition_stream(99);
    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    let model = &result.ir().geometry;
    assert_eq!(model.faces.len(), 1);
    let loops = model.faces[0]
        .loops
        .stated()
        .map(cadmpeg_ir::ids::LoopId::as_str)
        .collect::<Vec<_>>();
    assert!(loops.len() == 1 && loops[0].ends_with("#5"), "{loops:?}");
    // The face keeps the loop it read and states that one is not stated.
    assert!(model.faces[0].loops.is_partial());
    assert!(model
        .bodies
        .iter()
        .any(|body| body.id.as_str() == "nx:s0:body#2"));
    let losses = &result.report().losses;
    assert!(
        losses.iter().any(|loss| {
            loss.code == NxLossCode::TopologyVertexLoopUnresolved.kind()
                && loss.message.contains("LOOP 21 of FACE 4")
        }),
        "{losses:#?}"
    );
    assert!(model
        .shells
        .iter()
        .any(|shell| shell.id.as_str() == "nx:s0:shell#3"));
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

#[test]
fn a_withheld_face_leaves_no_loss_that_states_it_partial() {
    // FACE 4's vertex loop names an unresolved VERTEX, and the face has no
    // surface, so its shell stays in the partial form without the face: no
    // loss states the face partial.
    let mut stream = vertex_loop_topology_partition_stream(99);
    let face = parse(&stream).get(NodeKind::Face, 4).expect("face").pos();
    put_ref(&mut stream, face + 26, 1);
    let mut input = Cursor::new(prt_with_partition(&stream));
    let result = NxCodec
        .decode(&mut input, &DecodeOptions::default())
        .expect("decode");
    assert!(result.ir().geometry.faces.is_empty());
    assert!(result.ir().geometry.shells.iter().any(|shell| {
        shell.id.as_str() == "nx:s0:shell#3"
            && shell.unstated == Some(cadmpeg_ir::topology::Unstated::Members)
    }));
    let losses = &result.report().losses;
    assert!(
        losses
            .iter()
            .all(|loss| !loss.message.contains("is stated partial")),
        "{losses:#?}"
    );
}
