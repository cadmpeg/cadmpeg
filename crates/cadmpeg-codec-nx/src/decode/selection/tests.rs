// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the active-body selection.

use std::collections::BTreeSet;

use cadmpeg_ir::ids::{BodyId, LoopId, VertexId};
use cadmpeg_ir::topology::{Loop, LoopBoundary, Vertex};

use super::{
    body_preselection, has_plain_beside_partition_streams, plain_history_images,
    prune_inactive_topology, select_terminal_feature_bodies,
};
use crate::native::segments::{SegmentBodyBinding, SegmentBodyLineageStatus};
use crate::parasolid::StreamKind;

#[test]
fn pruning_keeps_the_vertex_of_a_vertex_loop() {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("the example builds");
    let face = ir.geometry.faces[0].id.clone();
    let point = ir.geometry.points[0].id.clone();
    let apex = VertexId::mint("test:model:vertex#apex").expect("identity grammar");
    ir.geometry.vertices.push(Vertex {
        id: apex.clone(),
        point,
        tolerance: None,
    });
    ir.geometry.loops.push(Loop {
        id: LoopId::mint("test:model:loop#apex").expect("identity grammar"),
        face,
        boundary: LoopBoundary::Vertex {
            vertex: apex.clone(),
            pcurves: Vec::new(),
        },
    });
    let selected: BTreeSet<_> = ir
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect();
    prune_inactive_topology(&mut ir, &selected);
    assert!(
        ir.geometry.vertices.iter().any(|vertex| vertex.id == apex),
        "the vertex-loop vertex survives selection"
    );
}

#[test]
fn inactive_body_pruning_keeps_the_vertex_of_a_kept_vertex_loop() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::ids::{BodyId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::topology::{Body, BodyKind, Point, Region, Shell, Vertex};

    let stream = crate::test_support::test_streams::vertex_loop_topology_partition_stream(40);
    let file = crate::test_support::test_prt::prt_with_partition(&stream);
    let decoded = crate::NxCodec
        .decode(&mut std::io::Cursor::new(file), &DecodeOptions::default())
        .expect("decode");
    let mut ir = decoded.ir().clone();
    let kept = ir.geometry.bodies[0].id.clone();
    let (vertex, _) = ir
        .geometry
        .loops
        .iter()
        .find_map(|loop_| loop_.singular_vertex())
        .expect("vertex loop");
    let vertex = vertex.clone();
    assert!(ir
        .geometry
        .edges
        .iter()
        .all(|edge| edge.vertices().all(|end| *end != vertex)));

    let point = PointId::mint("nx:test:point#other").expect("identity");
    let other_vertex = VertexId::mint("nx:test:vertex#other").expect("identity");
    let shell = ShellId::mint("nx:test:shell#other").expect("identity");
    let region = RegionId::mint("nx:test:region#other").expect("identity");
    let body = BodyId::mint("nx:test:body#other").expect("identity");
    ir.geometry.points.push(Point::new(
        point.clone(),
        cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(5.0, 5.0, 5.0))
            .expect("position"),
        None,
    ));
    ir.geometry.vertices.push(Vertex {
        id: other_vertex.clone(),
        point,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::with_free_vertex(
        shell.clone(),
        region.clone(),
        other_vertex,
    ));
    ir.geometry
        .regions
        .push(Region::new(region, body.clone(), vec![shell]));
    ir.geometry.bodies.push(Body {
        id: body,
        kind: BodyKind::General,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });

    prune_inactive_topology(&mut ir, &std::collections::BTreeSet::from([kept]));
    let kept_vertex = ir
        .geometry
        .vertices
        .iter()
        .find(|candidate| candidate.id == vertex)
        .expect("vertex-loop vertex is kept");
    assert!(ir
        .geometry
        .points
        .iter()
        .any(|point| point.id == kept_vertex.point));
    let validation =
        cadmpeg_ir::validate::validate_neutral(&ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

fn bodies(ids: &[&str]) -> Vec<BodyId> {
    ids.iter()
        .map(|id| BodyId::mint((*id).to_owned()).expect("body identity"))
        .collect()
}

fn stream_kinds(kinds: &[StreamKind]) -> impl Fn(usize) -> Option<StreamKind> + '_ {
    |index| kinds.get(index).copied()
}

#[test]
fn plain_images_are_withheld_only_beside_partition_bodies() {
    let kinds = [
        StreamKind::Partition,
        StreamKind::Deltas,
        StreamKind::Plain,
        StreamKind::Partition,
        StreamKind::Plain,
    ];
    let mixed = bodies(&[
        "nx:s0:body#3",
        "nx:s2:body#2",
        "nx:s3:body#2",
        "nx:s4:body#2",
    ]);
    let expected: BTreeSet<BodyId> = bodies(&["nx:s2:body#2", "nx:s4:body#2"])
        .into_iter()
        .collect();
    assert_eq!(
        plain_history_images(stream_kinds(&kinds), &mixed),
        Some(expected)
    );

    let plain_only = bodies(&["nx:s2:body#2", "nx:s4:body#2"]);
    assert_eq!(
        plain_history_images(stream_kinds(&kinds), &plain_only),
        None
    );

    let partitions_only = bodies(&["nx:s0:body#3", "nx:s3:body#2"]);
    assert_eq!(
        plain_history_images(stream_kinds(&kinds), &partitions_only),
        None
    );
}

#[test]
fn an_unattributed_body_withholds_no_plain_image() {
    let kinds = [StreamKind::Partition, StreamKind::Plain];
    let malformed = bodies(&["nx:s0:body#3", "nx:s1:body#2", "nx:model:body#9"]);
    assert_eq!(plain_history_images(stream_kinds(&kinds), &malformed), None);
    let unknown_stream = bodies(&["nx:s0:body#3", "nx:s1:body#2", "nx:s7:body#2"]);
    assert_eq!(
        plain_history_images(stream_kinds(&kinds), &unknown_stream),
        None
    );
}

#[test]
fn plain_images_beside_partitions_suppress_terminal_lineage_preselection() {
    assert!(has_plain_beside_partition_streams([
        StreamKind::Partition,
        StreamKind::Deltas,
        StreamKind::Plain,
    ]));
    assert!(!has_plain_beside_partition_streams([
        StreamKind::Plain,
        StreamKind::Plain
    ]));
    assert!(!has_plain_beside_partition_streams([
        StreamKind::Partition,
        StreamKind::Deltas
    ]));

    assert_eq!(body_preselection(None, Some("terminal"), true), None);
    assert_eq!(
        body_preselection(Some("membership"), Some("terminal"), true),
        Some("membership")
    );
    assert_eq!(
        body_preselection(None, Some("terminal"), false),
        Some("terminal")
    );
    assert_eq!(
        body_preselection(Some("membership"), Some("terminal"), false),
        Some("membership")
    );
}

#[test]
fn a_body_that_terminal_lineage_prunes_does_not_set_the_part_tolerance() {
    let body = |stream: u32| BodyId::mint(format!("nx:s{stream}:body#2")).expect("identity");
    let mut ir = cadmpeg_ir::CadIr::empty();
    for stream in [1, 2] {
        ir.geometry.bodies.push(cadmpeg_ir::topology::Body {
            id: body(stream),
            kind: cadmpeg_ir::topology::BodyKind::Solid,
            transform: None,
            name: None,
            color: None,
            visible: None,
            unstated: None,
        });
    }
    let bindings = [1, 2].map(|stream| SegmentBodyBinding {
        id: format!("binding#{stream}"),
        stream_link: format!("link#{stream}"),
        stream_ordinal: stream,
        stream_kind: StreamKind::Partition,
        body_object_index: 10 + stream,
        body_alias_object_index: 20 + stream,
        stream_role: 0,
        source_offset: u64::from(stream),
    });
    let statuses = bindings
        .iter()
        .map(|binding| SegmentBodyLineageStatus {
            id: format!("status#{}", binding.stream_ordinal),
            segment_body_binding: binding.id.clone(),
            body_object_index: binding.body_object_index,
            body_alias_object_index: binding.body_alias_object_index,
            terminal: binding.stream_ordinal == 1,
            source_offset: binding.source_offset,
        })
        .collect::<Vec<_>>();
    // The held body stores a value off the modeller default; the pruned body
    // stores a coarser one.
    let stored =
        std::collections::BTreeMap::from([(body(1), Some(1.0e-7)), (body(2), Some(1.0e-6))]);
    assert!(select_terminal_feature_bodies(
        &mut ir, &bindings, &statuses
    ));
    assert_eq!(
        ir.geometry
            .bodies
            .iter()
            .map(|held| held.id.clone())
            .collect::<Vec<_>>(),
        [body(1)]
    );
    let losses = cadmpeg_parasolid::xt::driver::state_held_body_tolerances(&mut ir, &stored);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        Some(ir.tolerances.linear),
        cadmpeg_parasolid::precision::linear_precision(1.0e-7)
    );
}
