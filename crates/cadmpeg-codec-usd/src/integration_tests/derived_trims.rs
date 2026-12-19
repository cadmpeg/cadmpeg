// SPDX-License-Identifier: Apache-2.0
//! Trim curves derived from the edges of a face whose coedges state no
//! pcurve.

use std::io::Cursor;

use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::LineCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::{CadIr, Codec, DecodeOptions};

use crate::UsdCodec;

/// Points checked on each knot span of a read trim curve.
const SPAN_CHECKS: u32 = 32;

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, key: &str) -> T {
    mint(format!("test:model:graded-patch#{key}")).unwrap()
}

/// The corners of a quadrilateral with no side along a parameter line of
/// the patch, counterclockwise about `+z`.
const CORNERS: [[f64; 2]; 4] = [[3.0, 2.0], [17.0, 6.0], [15.0, 18.0], [4.0, 13.0]];

/// A sheet with one face on a NURBS patch of degree two in `u` over the
/// square `[0, 20]²` at `z = 0`, whose interior pole row sits off the middle
/// so that `u` is not proportional to `x`. The face is the part of the
/// patch inside the quadrilateral `CORNERS`. Its sides are straight lines
/// with no pcurve, so each trim curve is derived, and none is a line in the
/// patch parameters.
pub(super) fn graded_sheet() -> (CadIr, Vec<Point3>) {
    let mut ir = CadIr::empty();
    let pole = |x: f64, y: f64| Point3::new(x, y, 0.0);
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false),
        NurbsPoleGrid::from_lanes(
            vec![
                vec![pole(0.0, 0.0), pole(0.0, 20.0)],
                vec![pole(4.0, 0.0), pole(4.0, 20.0)],
                vec![pole(20.0, 0.0), pole(20.0, 20.0)],
            ],
            None,
        )
        .unwrap(),
        false,
    )
    .unwrap();
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface)),
    });
    let corners: Vec<Point3> = CORNERS.iter().map(|[x, y]| pole(*x, *y)).collect();
    let key = |index: usize| format!("{index}");
    for (index, corner) in corners.iter().enumerate() {
        ir.geometry.points.push(Point::new(
            id(PointId::mint, &key(index)),
            cadmpeg_ir::units::FinitePoint3::new(*corner).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: id(VertexId::mint, &key(index)),
            point: id(PointId::mint, &key(index)),
            tolerance: None,
        });
    }
    let mut ring = Vec::new();
    for start in 0..4 {
        let end = (start + 1) % 4;
        let (from, to) = (corners[start], corners[end]);
        let chord = Vector3::new(to.x - from.x, to.y - from.y, to.z - from.z);
        ir.geometry.curves.push(Curve {
            id: id(CurveId::mint, &key(start)),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
                cadmpeg_ir::units::FinitePoint3::new(corners[start]).unwrap(),
                cadmpeg_ir::units::UnitVector3::normalized(chord).unwrap(),
            ))),
        });
        ir.geometry.edges.push(Edge {
            id: id(EdgeId::mint, &key(start)),
            carrier: EdgeCarrier::new(
                Some(id(CurveId::mint, &key(start))),
                Some([0.0, chord.norm()]),
            )
            .unwrap(),
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, &key(start)),
                id(VertexId::mint, &key(end)),
            )),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: id(CoedgeId::mint, &key(start)),
            owner_loop: id(LoopId::mint, "loop"),
            edge: id(EdgeId::mint, &key(start)),
            radial_next: id(CoedgeId::mint, &key(start)),
            sense: Sense::Forward,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(id(CoedgeId::mint, &key(start)));
    }
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop"),
        face: id(FaceId::mint, "face"),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense: Sense::Forward,
        loops: FaceLoops::classified(id(LoopId::mint, "loop"), Vec::new()),
        name: None,
        color: None,
        tolerance: None,
    });
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell"),
        id(RegionId::mint, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region"),
        id(BodyId::mint, "sheet"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "sheet"),
        kind: BodyKind::Sheet,
        transform: None,
        name: Some("Patch".to_owned()),
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    (ir, corners)
}

/// `ir` written to USD under `target` and read back.
fn round_trip(ir: &CadIr, target: &str) -> CadIr {
    let plan = UsdCodec
        .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit(target)))
        .unwrap();
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    UsdCodec
        .decode(&mut Cursor::new(written), &DecodeOptions::default())
        .unwrap()
        .ir()
        .clone()
}

/// The point at `s` of a clamped B-spline of `degree`, by de Boor's
/// algorithm.
fn de_boor(degree: usize, knots: &[f64], points: &[[f64; 2]], s: f64) -> [f64; 2] {
    let last = points.len() - 1;
    let span = (degree..=last)
        .rev()
        .find(|&span| knots[span] <= s && knots[span] < knots[span + 1])
        .unwrap_or(degree);
    let mut local: Vec<[f64; 2]> = (0..=degree).map(|j| points[span - degree + j]).collect();
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let at = span - degree + j;
            let alpha = (s - knots[at]) / (knots[at + 1 + degree - r] - knots[at]);
            let previous = local[j - 1];
            for (value, before) in local[j].iter_mut().zip(previous) {
                *value = (1.0 - alpha) * before + alpha * *value;
            }
        }
    }
    local[degree]
}

/// The distance from `point` to the segment from `a` to `b`.
fn segment_distance(point: Point3, a: Point3, b: Point3) -> f64 {
    let along = Vector3::new(b.x - a.x, b.y - a.y, b.z - a.z);
    let from = Vector3::new(point.x - a.x, point.y - a.y, point.z - a.z);
    let t = (from.dot(along) / along.dot(along)).clamp(0.0, 1.0);
    point.distance(a.translated(along, t))
}

/// Read back from USDA and USDC, each side of the face carries a cubic trim
/// curve that, mapped onto the read surface, lies within half the model
/// tolerance of the side at every checked point of every span.
#[test]
fn derived_trims_are_cubic_and_follow_their_edges_after_a_round_trip() {
    let (ir, corners) = graded_sheet();
    let tolerance = ir.tolerances.linear.get() / 2.0;
    for target in ["usda-1.0", "usdc-0.8.0"] {
        let read = round_trip(&ir, target);
        let index = ModelIndex::new_model_only(&read);
        let [face] = read.geometry.faces.as_slice() else {
            panic!("{target}: one face")
        };
        let mut trims = 0;
        let mut gap = 0.0_f64;
        for coedge in &read.geometry.coedges {
            let [used] = coedge.pcurves.as_slice() else {
                continue;
            };
            let pcurve = index.pcurves(used.pcurve.as_str(), StandardIndex).unwrap();
            let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
                panic!("{target}: a NURBS trim")
            };
            assert_eq!(nurbs.degree(), 3, "{target}");
            assert!(nurbs
                .weights()
                .is_none_or(|weights| weights.iter().all(|w| w.get() == 1.0)));
            trims += 1;
            let edge = index.edges(coedge.edge.as_str(), StandardIndex).unwrap();
            let ends: Vec<Point3> = edge
                .vertices()
                .map(|vertex| {
                    let vertex = index.vertices(vertex.as_str(), StandardIndex).unwrap();
                    index
                        .points(vertex.point.as_str(), StandardIndex)
                        .unwrap()
                        .position()
                        .get()
                })
                .collect();
            let knots = nurbs.knots().as_slice();
            let points: Vec<[f64; 2]> = nurbs
                .control_points()
                .into_iter()
                .map(|point| [point.get().u, point.get().v])
                .collect();
            for pair in knots.windows(2).filter(|pair| pair[0] < pair[1]) {
                for step in 0..=SPAN_CHECKS {
                    let s =
                        pair[0] + (pair[1] - pair[0]) * f64::from(step) / f64::from(SPAN_CHECKS);
                    let [u, v] = de_boor(3, knots, &points, s);
                    let on_surface = model_surface_point_by_id(
                        EvaluationAdmission::Standard,
                        &index,
                        &face.surface,
                        u,
                        v,
                    )
                    .unwrap()
                    .get();
                    gap = gap.max(segment_distance(on_surface, ends[0], ends[1]));
                }
            }
        }
        assert_eq!(trims, corners.len(), "{target}");
        assert!(gap <= tolerance, "{target}: gap {gap} past {tolerance}");
    }
}
