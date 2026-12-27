// SPDX-License-Identifier: Apache-2.0
//! Topologies that the reach and placement tests of bodies and the state
//! tests of validation share.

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

pub fn id<T: From<Identity>>(kind: &str, key: &str) -> T {
    Identity::new(format!("test:model:{kind}#{key}"))
        .expect("identity grammar")
        .into()
}

pub fn twin() -> Topology {
    let text = unit_cube()
        .expect("the example builds")
        .to_canonical_json()
        .expect("the example has a text")
        .replace("synthetic:cube:", "synthetic:twin:");
    CadIr::from_json(&text).expect("the text reads").geometry
}

pub fn add_curve(geometry: &mut Topology, key: &str) -> CurveId {
    let mut curve = geometry.curves[0].clone();
    curve.id = id("curve", key);
    geometry.curves.push(curve);
    id("curve", key)
}

pub fn placed_composite(pieces: &[CurveId]) -> CurveGeometry {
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

pub fn add_vertex(geometry: &mut Topology, key: &str) -> VertexId {
    let mut vertex = geometry.vertices[0].clone();
    let mut point = geometry.points[0].clone();
    vertex.id = id("vertex", key);
    vertex.point = id("point", key);
    point.id = id("point", key);
    geometry.vertices.push(vertex);
    geometry.points.push(point);
    id("vertex", key)
}

pub fn cube_with_every_use() -> Topology {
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
