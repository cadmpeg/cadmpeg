// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::test_support::service_decode_context;

use super::{is_self_contained, BodyIndex, UsedRecord};
use crate::document::{CadIr, Topology};
use crate::examples::unit_cube;
use crate::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeneralForm, PcurveGeometry, PcurveMetadata,
};
use crate::geometry::{
    CompositeCurveSegment, CompositeCurveSegments, CompositeCurveTransition, CurveGeometry,
    PlacedCurve, SolvedCurveGeometry,
};
use crate::ids::{CurveId, Identity, VertexId};
use crate::math::Point2;
use crate::topology::{
    CoedgeUseCurve, Edge, EdgeCarrier, FaceLoops, Loop, LoopBoundary, ParameterInterval, PcurveUse,
    ShellMember,
};
use crate::transform::Transform;

pub(in crate::topology) fn id<T: From<Identity>>(kind: &str, key: &str) -> T {
    Identity::new(format!("test:model:{kind}#{key}"))
        .expect("identity grammar")
        .into()
}

/// The unit cube under identities of its own.
pub(in crate::topology) fn twin() -> Topology {
    let text = unit_cube()
        .expect("the example builds")
        .to_canonical_json()
        .expect("the example has a text")
        .replace("synthetic:cube:", "synthetic:twin:");
    CadIr::from_json(&text).expect("the text reads").geometry
}

/// Adds the curve `key`, a copy of the first curve.
pub(in crate::topology) fn add_curve(geometry: &mut Topology, key: &str) -> CurveId {
    let mut curve = geometry.curves[0].clone();
    curve.id = id("curve", key);
    geometry.curves.push(curve);
    id("curve", key)
}

/// The placed curve that `pieces` make one after the other.
pub(in crate::topology) fn placed_composite(pieces: &[CurveId]) -> CurveGeometry {
    let segments = pieces
        .iter()
        .map(|curve| CompositeCurveSegment {
            curve: curve.clone(),
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        })
        .collect::<Vec<_>>();
    let composite = SolvedCurveGeometry::Composite {
        segments: CompositeCurveSegments::try_from(segments).expect("a composite has pieces"),
        self_intersect: None,
    };
    CurveGeometry::Solved(SolvedCurveGeometry::Transformed(
        PlacedCurve::try_new(Box::new(composite), Transform::identity()).expect("one placement"),
    ))
}

fn add_vertex(geometry: &mut Topology, key: &str) -> VertexId {
    let mut vertex = geometry.vertices[0].clone();
    let mut point = geometry.points[0].clone();
    vertex.id = id("vertex", key);
    vertex.point = id("point", key);
    point.id = id("point", key);
    geometry.vertices.push(vertex);
    geometry.points.push(point);
    id("vertex", key)
}

/// The unit cube with one more use of each kind: a composite curve on an edge,
/// a curve on a coedge, a loop of one vertex whose parameter curve states a
/// support, a wire edge and a free vertex.
pub(crate) fn cube_with_every_use() -> Topology {
    let mut geometry = unit_cube().expect("the example builds").geometry;
    let line = add_curve(&mut geometry, "piece-a");
    let pieces = [line, add_curve(&mut geometry, "piece-b")];
    geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
        curve: add_curve(&mut geometry, "use"),
        parameter_range: ParameterInterval::UNIT,
    });
    let wire = Edge {
        id: id("edge", "wire"),
        carrier: EdgeCarrier::unbounded(Some(add_curve(&mut geometry, "wire"))),
        ends: None,
        tolerance: None,
    };
    geometry.edges.push(wire);
    let free = add_vertex(&mut geometry, "free");
    geometry.shells[0].members = vec![
        ShellMember::WireEdge {
            id: id("edge", "wire"),
        },
        ShellMember::FreeVertex { id: free },
    ];
    let mut support = geometry.surfaces[0].clone();
    support.id = id("surface", "support");
    geometry.surfaces.push(support);
    let mut form = PcurveGeneralForm::new(None, None, None);
    form.support_surface = Some(id("surface", "support"));
    geometry.pcurves.push(Pcurve {
        id: id("pcurve", "tip"),
        geometry: PcurveGeometry::Line(
            LinePcurve::try_new(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)).expect("a direction"),
        ),
        metadata: PcurveMetadata::General { form },
    });
    let tip = add_vertex(&mut geometry, "tip");
    let mut loops: Vec<_> = geometry.faces[0].loops.stated().cloned().collect();
    loops.push(id("loop", "tip"));
    geometry.loops.push(Loop {
        id: id("loop", "tip"),
        face: geometry.faces[0].id.clone(),
        boundary: LoopBoundary::Vertex {
            vertex: tip,
            pcurves: vec![PcurveUse {
                pcurve: id("pcurve", "tip"),
                isoparametric: None,
                parameter_range: None,
            }],
        },
    });
    geometry.faces[0].loops = FaceLoops::unspecified(loops);
    geometry.curves[0].geometry = placed_composite(&pieces);
    geometry
}

#[test]
fn a_body_uses_what_its_topology_names_and_no_body_that_shares_a_radial_ring() {
    let ctx = service_decode_context();
    let cube = cube_with_every_use();
    let mut both = cube.clone();
    both.append(twin());
    add_curve(&mut both, "of-no-body");
    let beyond = both.coedges.len() - 1;
    both.coedges[beyond].radial_next = both.coedges[0].radial_next.clone();
    both.coedges[0].radial_next = both.coedges[beyond].id.clone();

    let reached = BodyIndex::new(&both).reach(UsedRecord::Body(&both.bodies[0].id));
    assert_eq!(both.subset(|id| reached.contains(id)), cube);
    let mut retained = both.clone();
    retained.cut_to(|id| reached.contains(id));
    assert_eq!(retained, cube);
    assert!(is_self_contained(&ctx, &cube, &reached).unwrap());
    assert!(!is_self_contained(&ctx, &both, &reached).unwrap());
}

#[test]
fn a_set_with_a_missing_or_a_repeated_record_is_not_self_contained() {
    let ctx = service_decode_context();
    let cube = cube_with_every_use();
    let reached = BodyIndex::new(&cube).reach(UsedRecord::Body(&cube.bodies[0].id));
    let mut missing = cube.clone();
    missing.surfaces.pop();
    assert!(!is_self_contained(&ctx, &missing, &reached).unwrap());
    let mut repeated = cube.clone();
    repeated.points.push(cube.points[0].clone());
    assert!(!is_self_contained(&ctx, &repeated, &reached).unwrap());
}
