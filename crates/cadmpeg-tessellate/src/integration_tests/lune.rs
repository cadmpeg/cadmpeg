// SPDX-License-Identifier: Apache-2.0
//! The sphere less a thin lune: a face whose loop runs up one meridian and
//! down a neighbouring one, with both junctions on poles.

use cadmpeg_ir::math::{Point3, Vector3};

use super::{area, facing, FACETED_AREA_RATIO};
use crate::plane::dot;
use crate::{Options, Tessellator};

const LUNE_RADIUS: f64 = 2.0;
const LUNE_GAP: f64 = 0.05;

/// The sphere of radius `LUNE_RADIUS` about the origin less the thin lune
/// between the meridians at `u = -LUNE_GAP` and `u = 0`: its one loop runs
/// up the first meridian and down the second, with both junctions on poles.
pub(super) fn sphere_less_a_lune() -> (cadmpeg_ir::CadIr, cadmpeg_ir::ids::FaceId) {
    use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
    use cadmpeg_ir::geometry::{
        Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
    };
    use cadmpeg_ir::ids::{
        CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, ShellId, SurfaceId, VertexId,
    };
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Point, Sense,
        Vertex,
    };
    use std::f64::consts::{FRAC_PI_2, PI};

    let r = LUNE_RADIUS;
    let mut ir = cadmpeg_ir::CadIr::empty();
    let surface = SurfaceId::mint("test:model:surface#sphere").unwrap();
    let face = FaceId::mint("test:model:face#lune").unwrap();
    let loop_id = LoopId::mint("test:model:loop#lune").unwrap();
    ir.geometry.surfaces.push(Surface {
        id: surface.clone(),
        source_object: None,
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                r,
            )
            .unwrap(),
        )),
    });
    let poles = [Point3::new(0.0, 0.0, -r), Point3::new(0.0, 0.0, r)];
    let vertex = |index: usize| VertexId::mint(format!("test:model:vertex#{index}")).unwrap();
    for (index, pole) in poles.iter().enumerate() {
        let point = PointId::mint(format!("test:model:point#{index}")).unwrap();
        ir.geometry.points.push(Point::new(
            point.clone(),
            cadmpeg_ir::units::FinitePoint3::new(*pole).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex(index),
            point,
            tolerance: None,
        });
    }
    // A meridian at longitude `u` is the circle in the plane through `z`
    // at that longitude, whose parameter runs from the south pole at
    // `3π/2` to the north pole at `5π/2`.
    let meridian = |u: f64| {
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(u.sin(), -u.cos(), 0.0),
                Vector3::new(u.cos(), u.sin(), 0.0),
                r,
            )
            .unwrap(),
        )
    };
    let sides = [
        (meridian(-LUNE_GAP), Sense::Forward),
        (meridian(0.0), Sense::Reversed),
    ];
    let mut ring = Vec::new();
    for (index, (geometry, sense)) in sides.into_iter().enumerate() {
        let curve = CurveId::mint(format!("test:model:curve#{index}")).unwrap();
        let edge = EdgeId::mint(format!("test:model:edge#{index}")).unwrap();
        let coedge = CoedgeId::mint(format!("test:model:coedge#{index}")).unwrap();
        ir.geometry.curves.push(Curve {
            id: curve.clone(),
            source_object: None,
            parameter_range: None,
            geometry: CurveGeometry::Solved(geometry),
        });
        ir.geometry.edges.push(Edge {
            id: edge.clone(),
            carrier: EdgeCarrier::new(Some(curve), Some([PI + FRAC_PI_2, 2.0 * PI + FRAC_PI_2]))
                .unwrap(),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex(0), vertex(1))),
            tolerance: None,
        });
        ir.geometry.coedges.push(Coedge {
            id: coedge.clone(),
            owner_loop: loop_id.clone(),
            edge,
            radial_next: coedge.clone(),
            sense,
            pcurves: Vec::new(),
            use_curve: None,
        });
        ring.push(coedge);
    }
    ir.geometry.loops.push(Loop {
        id: loop_id.clone(),
        face: face.clone(),
        boundary: LoopBoundary::Ring(LoopRing::new(ring, Vec::new()).unwrap()),
    });
    ir.geometry.faces.push(Face {
        non_boundary_wires: Vec::new(),
        id: face.clone(),
        shell: ShellId::mint("test:model:shell#lune").unwrap(),
        surface,
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![loop_id]),
        name: None,
        color: None,
        tolerance: None,
    });
    (ir, face)
}

/// Going up the meridian at `-LUNE_GAP` and down the one at zero keeps
/// the wide side on the left: the face is the lune of angle
/// `2π - LUNE_GAP`, of area `2 r² (2π - LUNE_GAP)`.
#[test]
fn a_loop_between_two_meridians_bounds_the_side_its_direction_selects() {
    let (ir, face) = sphere_less_a_lune();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face(&face).unwrap();
    let expected = 2.0 * LUNE_RADIUS * LUNE_RADIUS * (std::f64::consts::TAU - LUNE_GAP);
    assert!(
        (area(&mesh) - expected).abs() <= FACETED_AREA_RATIO * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}

/// Work units that trace the lune's loop and run out during refinement.
const SHORT_WORK: usize = 10_000;

/// A face whose work runs out keeps the mesh refinement reached while that
/// mesh stays on its surface: every triangle of the sphere faces outward.
#[test]
fn a_face_whose_work_runs_out_keeps_an_unfolded_mesh() {
    let (ir, face) = sphere_less_a_lune();
    let mut tessellator = Tessellator::new(&ir, Options::default());
    let mesh = tessellator.face_within(&face, SHORT_WORK).unwrap();
    for triangle in &mesh.triangles {
        let corner = mesh.positions[triangle[0]];
        let outward = Vector3::new(corner.x, corner.y, corner.z);
        assert!(dot(facing(&mesh, *triangle), outward) > 0.0, "{triangle:?}");
    }
}

/// Under limits so loose that the face takes no interior grid, each first
/// triangle between the two meridians has corners within the chord limit
/// of one another while it spans the far side of the sphere. Refinement
/// still covers the face.
#[test]
fn a_triangle_whose_corners_meet_across_a_thin_gap_still_refines() {
    let (ir, face) = sphere_less_a_lune();
    let options = Options {
        chord: 1.5 * LUNE_RADIUS,
        angle: std::f64::consts::PI,
        ..Options::default()
    };
    let mut tessellator = Tessellator::new(&ir, options);
    let mesh = tessellator.face(&face).unwrap();
    let expected = 2.0 * LUNE_RADIUS * LUNE_RADIUS * (std::f64::consts::TAU - LUNE_GAP);
    assert!(
        area(&mesh) >= 0.25 * expected,
        "area {}, expected {expected}",
        area(&mesh)
    );
}
