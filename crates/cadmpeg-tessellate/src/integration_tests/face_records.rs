// SPDX-License-Identifier: Apache-2.0
//! Records of the hand-built faces, identified as `test:model:KIND#KEY`.

use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, FaceId, LoopId, PcurveId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::topology::{
    Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Sense,
};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::model::{id, push_edge, push_vertex};

use crate::plane::sub;

/// Appends the surface `key`.
pub(super) fn push_surface(ir: &mut CadIr, key: &str, surface: SolvedSurfaceGeometry) {
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface", key),
        source_object: None,
        geometry: SurfaceGeometry::Solved(surface),
    });
}

/// The bilinear NURBS patch over `[0, 1]²` with the pole rows `lanes`.
pub(super) fn bilinear_patch(lanes: [[Point3; 2]; 2]) -> SolvedSurfaceGeometry {
    SolvedSurfaceGeometry::Nurbs(
        NurbsSurface::new(
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
            NurbsPoleGrid::from_lanes(lanes.map(Vec::from).into(), None).unwrap(),
            false,
        )
        .unwrap(),
    )
}

/// Appends the vertex and point of each corner, keyed by its index.
pub(super) fn push_corners(ir: &mut CadIr, corners: &[Point3]) {
    for (index, corner) in corners.iter().enumerate() {
        push_vertex(ir, &index.to_string(), *corner);
    }
}

/// Appends the curve, edge and coedge `key`, from the vertex `ends[0]` to the
/// vertex `ends[1]`, the coedge in the loop `owner`, and returns the coedge.
pub(super) fn push_side<K: ToString>(
    ir: &mut CadIr,
    key: &str,
    owner: &str,
    curve: SolvedCurveGeometry,
    range: impl Into<Option<[f64; 2]>>,
    ends: [K; 2],
    sense: Sense,
) -> CoedgeId {
    let ends = ends.map(|end| end.to_string());
    push_edge(ir, key, curve, range, [&ends[0], &ends[1]]);
    push_coedge(ir, key, owner, key, sense)
}

/// Appends the edge and coedge `key`, which has no curve and both ends at the
/// vertex `corner`, the coedge in the loop `owner`, and returns the coedge.
pub(super) fn push_point_side(
    ir: &mut CadIr,
    key: &str,
    owner: &str,
    corner: impl ToString,
) -> CoedgeId {
    let corner: VertexId = id(VertexId::mint, "vertex", &corner.to_string());
    ir.geometry.edges.push(Edge {
        id: id(EdgeId::mint, "edge", key),
        carrier: EdgeCarrier::Free,
        ends: Some(EdgeEnds::new(corner.clone(), corner)),
        tolerance: None,
    });
    push_coedge(ir, key, owner, key, Sense::Forward)
}

/// Appends the coedge `key` of the edge `edge` in the loop `owner`, and returns
/// it.
pub(super) fn push_coedge(
    ir: &mut CadIr,
    key: &str,
    owner: &str,
    edge: &str,
    sense: Sense,
) -> CoedgeId {
    let coedge = id(CoedgeId::mint, "coedge", key);
    ir.geometry.coedges.push(Coedge {
        id: coedge.clone(),
        owner_loop: id(LoopId::mint, "loop", owner),
        edge: id(EdgeId::mint, "edge", edge),
        radial_next: coedge.clone(),
        sense,
        pcurves: Vec::new(),
        use_curve: None,
    });
    coedge
}

/// Gives the coedge `key` the straight pcurve from `origin` along `direction`,
/// over `range` where the use states one.
pub(super) fn push_line_pcurve(
    ir: &mut CadIr,
    key: &str,
    origin: [f64; 2],
    direction: [f64; 2],
    range: Option<[f64; 2]>,
) {
    let pcurve = id(PcurveId::mint, "pcurve", key);
    let [origin, direction] = [origin, direction].map(|[u, v]| Point2::new(u, v));
    ir.geometry.pcurves.push(Pcurve {
        id: pcurve.clone(),
        geometry: PcurveGeometry::Line(LinePcurve::try_new(origin, direction).unwrap()),
        metadata: PcurveMetadata::default(),
    });
    let coedge: CoedgeId = id(CoedgeId::mint, "coedge", key);
    let coedge = ir
        .geometry
        .coedges
        .iter_mut()
        .find(|found| found.id == coedge)
        .unwrap();
    coedge.pcurves = vec![PcurveUse {
        pcurve,
        isoparametric: None,
        parameter_range: range.map(|range| DirectedParameterRange::new(range).unwrap()),
    }];
}

/// Appends the straight side of the polygon `corners` that runs from corner
/// `start` to the next one, keyed `start`, and returns its coedge.
pub(super) fn push_polygon_side(
    ir: &mut CadIr,
    owner: &str,
    corners: &[Point3],
    start: usize,
) -> CoedgeId {
    let end = (start + 1) % corners.len();
    let chord = sub(corners[end], corners[start]);
    push_side(
        ir,
        &start.to_string(),
        owner,
        SolvedCurveGeometry::Line(LineCurve::new(
            FinitePoint3::new(corners[start]).unwrap(),
            UnitVector3::normalized(chord).unwrap(),
        )),
        [0.0, chord.norm()],
        [start, end],
        Sense::Forward,
    )
}

/// Appends the loop `key` of the face `face` around `ring`.
pub(super) fn push_loop(ir: &mut CadIr, face: &str, key: &str, ring: Vec<CoedgeId>) -> LoopId {
    let loop_id = id(LoopId::mint, "loop", key);
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: id(FaceId::mint, "face", face),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
    });
    loop_id
}

/// Appends the face `key` of the shell `key` on the surface `surface`.
pub(super) fn push_face(
    ir: &mut CadIr,
    key: &str,
    surface: &str,
    sense: Sense,
    loops: FaceLoops,
) -> FaceId {
    let face = id(FaceId::mint, "face", key);
    ir.geometry.faces.push(Face {
        id: face.clone(),
        shell: id(ShellId::mint, "shell", key),
        surface: id(SurfaceId::mint, "surface", surface),
        sense,
        loops,
        name: None,
        color: None,
        tolerance: None,
    });
    face
}
