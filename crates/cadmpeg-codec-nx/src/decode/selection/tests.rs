// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the active-body selection.

use crate::test_support::assert_valid_ir;
use crate::test_support::decode_prt;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeSet;

use cadmpeg_ir::ids::BodyId;

use super::{plain_history_images, prune_inactive_topology, select_terminal_feature_bodies};
use crate::native::segments::{SegmentBodyBinding, SegmentBodyLineageStatus};
use crate::parasolid::StreamKind;

#[test]
fn inactive_body_pruning_keeps_the_vertex_of_a_kept_vertex_loop() {
    use cadmpeg_ir::ids::{BodyId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::topology::{Body, BodyKind, Point, Region, Shell, Vertex};

    let stream = crate::test_support::test_streams::vertex_loop_topology_partition_stream(40);
    let file = crate::test_support::test_prt::prt_with_partition(&stream);
    let decoded = decode_prt(file);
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

    let point = mint::<PointId>("nx:test:point#other");
    let other_vertex = mint::<VertexId>("nx:test:vertex#other");
    let shell = mint::<ShellId>("nx:test:shell#other");
    let region = mint::<RegionId>("nx:test:region#other");
    let body = mint::<BodyId>("nx:test:body#other");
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
    assert_valid_ir(&ir);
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

#[test]
fn inactive_body_pruning_drops_pruned_pcurves_subds_and_closes_radial_rings() {
    use cadmpeg_ir::geometry::pcurve::{
        LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
    };
    use cadmpeg_ir::ids::{
        BodyId, CoedgeId, EdgeId, FaceId, LoopId, PcurveId, RegionId, ShellId, SubdId,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::subd::{SubdCage, SubdScheme, SubdSurface};
    use cadmpeg_ir::topology::{
        Body, BodyKind, Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse, Region,
        Sense, Shell, ShellMember,
    };

    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube");
    let kept = ir.geometry.bodies[0].id.clone();
    let shared_edge: EdgeId = ir.geometry.coedges[0].edge.clone();
    let kept_coedge_id = ir.geometry.coedges[0].id.clone();
    let orig_radial_next = ir.geometry.coedges[0].radial_next.clone();
    let surface_id = ir.geometry.surfaces[0].id.clone();

    let pruned_body = mint::<BodyId>("nx:test:body#pruned");
    let pruned_region = mint::<RegionId>("nx:test:region#pruned");
    let pruned_shell = mint::<ShellId>("nx:test:shell#pruned");
    let pruned_face = mint::<FaceId>("nx:test:face#pruned");
    let pruned_loop = mint::<LoopId>("nx:test:loop#pruned");
    let pruned_coedge = mint::<CoedgeId>("nx:test:coedge#pruned");
    let pruned_pcurve = mint::<PcurveId>("nx:test:pcurve#pruned");
    let pruned_subd = mint::<SubdId>("nx:test:subd#pruned");

    ir.geometry.pcurves.push(Pcurve {
        id: pruned_pcurve.clone(),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("line"),
        ),
        metadata: PcurveMetadata::General {
            form: PcurveGeneralForm::new(None, None, None),
        },
    });
    ir.geometry.subds.push(SubdSurface {
        id: pruned_subd.clone(),
        scheme: SubdScheme::CatmullClark,
        cage: SubdCage::default(),
        source_object: None,
    });
    ir.geometry.coedges[0].radial_next = pruned_coedge.clone();
    ir.geometry.coedges.push(Coedge {
        id: pruned_coedge.clone(),
        edge: shared_edge,
        sense: Sense::Forward,
        owner_loop: pruned_loop.clone(),
        radial_next: orig_radial_next.clone(),
        pcurves: vec![PcurveUse {
            pcurve: pruned_pcurve.clone(),
            isoparametric: None,
            parameter_range: None,
        }],
        use_curve: None,
    });
    ir.geometry.loops.push(Loop {
        id: pruned_loop.clone(),
        face: pruned_face.clone(),
        boundary: LoopBoundary::Ring(LoopRing::single(pruned_coedge.clone())),
    });
    let mut face = Face {
        id: pruned_face.clone(),
        shell: pruned_shell.clone(),
        surface: surface_id,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![pruned_loop]),
        name: None,
        color: None,
        tolerance: None,
    };
    let _ = &mut face;
    ir.geometry.faces.push(face);
    let mut shell = Shell::new(pruned_shell.clone(), pruned_region.clone());
    shell.members.push(ShellMember::Subd {
        id: pruned_subd.clone(),
    });
    ir.geometry.shells.push(shell);
    ir.geometry.regions.push(Region::new(
        pruned_region,
        pruned_body.clone(),
        vec![pruned_shell],
    ));
    ir.geometry.bodies.push(Body {
        id: pruned_body,
        kind: BodyKind::General,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });

    prune_inactive_topology(&mut ir, &BTreeSet::from([kept]));
    assert!(ir.geometry.pcurves.iter().all(|p| p.id != pruned_pcurve));
    assert!(ir.geometry.subds.iter().all(|s| s.id != pruned_subd));
    let kept_coedge = ir
        .geometry
        .coedges
        .iter()
        .find(|c| c.id == kept_coedge_id)
        .expect("kept coedge");
    assert_eq!(kept_coedge.radial_next, orig_radial_next);
    assert_valid_ir(&ir);
}
