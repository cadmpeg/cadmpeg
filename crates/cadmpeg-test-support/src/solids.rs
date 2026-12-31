// SPDX-License-Identifier: Apache-2.0
//! A neutral solid cylinder whose two circle edges are closed and store no
//! parameter range.

use crate::model::id;
use cadmpeg_ir::geometry::analytic::{CircleCurve, CylinderSurface, LineCurve, PlaneSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing,
    Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::{CadIr, SourceObjectAssociation};

/// Radius of [`solid_cylinder`] in millimeters.
pub const CYLINDER_RADIUS: f64 = 10.0;
/// Height of [`solid_cylinder`] in millimeters.
pub const CYLINDER_HEIGHT: f64 = 30.0;

/// A closed edge on `curve` whose one vertex is `vertex`, with no stored
/// parameter range.
#[must_use]
pub fn closed_edge(edge: &str, curve: &str, vertex: &str) -> Edge {
    Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            id(VertexId::mint, "vertex", vertex),
            id(VertexId::mint, "vertex", vertex),
        )),
        ..Edge::new(
            id(EdgeId::mint, "edge", edge),
            EdgeCarrier::new(Some(id(CurveId::mint, "curve", curve)), None)
                .expect("a curve with no range is a carrier"),
        )
    }
}

/// A right circular solid cylinder about `+z` from `z = 0` to
/// [`CYLINDER_HEIGHT`] with radius [`CYLINDER_RADIUS`]. Its seam line runs
/// from `(r, 0, 0)` to `(r, 0, h)`. The bottom and top circles are closed
/// edges at those vertices with no stored parameter range. No curve has a
/// source association.
#[must_use]
pub fn solid_cylinder() -> CadIr {
    cylinder_with_curve_sources(|_| None)
}

/// [`solid_cylinder`] whose `bottom`, `top` and `seam` curves take the
/// source association that `curve_source` gives for that key.
#[must_use]
pub fn cylinder_with_curve_sources(
    curve_source: fn(&str) -> Option<SourceObjectAssociation>,
) -> CadIr {
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let mut ir = CadIr::empty();

    for (key, z) in [("bottom", 0.0), ("top", h)] {
        let position = FinitePoint3::new(Point3::new(r, 0.0, z)).expect("finite position");
        ir.geometry
            .points
            .push(Point::new(id(PointId::mint, "point", key), position, None));
        ir.geometry.vertices.push(Vertex::new(
            id(VertexId::mint, "vertex", key),
            id(PointId::mint, "point", key),
        ));
        ir.geometry.curves.push(Curve {
            source_object: curve_source(key),
            ..Curve::new(
                id(CurveId::mint, "curve", key),
                CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                    CircleCurve::try_new(Point3::new(0.0, 0.0, z), axis, reference, r)
                        .expect("circle"),
                )),
            )
        });
        ir.geometry.edges.push(closed_edge(key, key, key));
        ir.geometry.surfaces.push(Surface::new(
            id(SurfaceId::mint, "surface", key),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                PlaneSurface::try_new(Point3::new(0.0, 0.0, z), axis, reference).expect("plane"),
            )),
        ));
    }
    ir.geometry.curves.push(Curve {
        source_object: curve_source("seam"),
        ..Curve::new(
            id(CurveId::mint, "curve", "seam"),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(Point3::new(r, 0.0, 0.0), axis).expect("line"),
            )),
        )
    });
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            id(VertexId::mint, "vertex", "bottom"),
            id(VertexId::mint, "vertex", "top"),
        )),
        ..Edge::new(
            id(EdgeId::mint, "edge", "seam"),
            EdgeCarrier::new(Some(id(CurveId::mint, "curve", "seam")), Some([0.0, h]))
                .expect("bounded seam"),
        )
    });
    ir.geometry.surfaces.push(Surface::new(
        id(SurfaceId::mint, "surface", "side"),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
            CylinderSurface::try_new(Point3::new(0.0, 0.0, 0.0), axis, reference, r)
                .expect("cylinder"),
        )),
    ));

    let coedges = [
        ("side-bottom", "side", "bottom", Sense::Forward, "bottom"),
        (
            "side-seam-up",
            "side",
            "seam",
            Sense::Forward,
            "side-seam-down",
        ),
        ("side-top", "side", "top", Sense::Reversed, "top"),
        (
            "side-seam-down",
            "side",
            "seam",
            Sense::Reversed,
            "side-seam-up",
        ),
        ("bottom", "bottom", "bottom", Sense::Reversed, "side-bottom"),
        ("top", "top", "top", Sense::Forward, "side-top"),
    ];
    for (coedge, owner, edge, sense, partner) in coedges {
        ir.geometry.coedges.push(Coedge::new(
            id(CoedgeId::mint, "coedge", coedge),
            id(LoopId::mint, "loop", owner),
            id(EdgeId::mint, "edge", edge),
            id(CoedgeId::mint, "coedge", partner),
            sense,
        ));
    }

    let faces = [
        (
            "side",
            Sense::Forward,
            &["side-bottom", "side-seam-up", "side-top", "side-seam-down"][..],
        ),
        ("bottom", Sense::Reversed, &["bottom"][..]),
        ("top", Sense::Forward, &["top"][..]),
    ];
    for (face, sense, ring) in faces {
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", face),
            face: id(FaceId::mint, "face", face),
            boundary: LoopBoundary::Ring(
                LoopRing::new(
                    ring.iter()
                        .map(|coedge| id(CoedgeId::mint, "coedge", coedge))
                        .collect(),
                    Vec::new(),
                )
                .expect("non-empty ring"),
            ),
        });
        ir.geometry.faces.push(Face {
            name: Some(face.to_owned()),
            ..Face::new(
                id(FaceId::mint, "face", face),
                id(ShellId::mint, "shell", "cylinder"),
                id(SurfaceId::mint, "surface", face),
                sense,
                FaceLoops::classified(id(LoopId::mint, "loop", face), Vec::new()),
            )
        });
    }

    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell", "cylinder"),
        id(RegionId::mint, "region", "cylinder"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region", "cylinder"),
        id(BodyId::mint, "body", "cylinder"),
        vec![id(ShellId::mint, "shell", "cylinder")],
    ));
    ir.geometry.bodies.push(Body {
        name: Some("cylinder".into()),
        ..Body::new(id(BodyId::mint, "body", "cylinder"), BodyKind::Solid)
    });
    ir.finalize();
    ir
}

/// [`cadmpeg_ir::examples::unit_cube`] with no body or face name and no stored
/// edge parameter range.
///
/// # Panics
///
/// Panics if the unit cube fixture is not admitted.
#[must_use]
pub fn source_less_cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].name = None;
    ir.geometry
        .faces
        .iter_mut()
        .for_each(|face| face.name = None);
    ir.geometry
        .edges
        .iter_mut()
        .for_each(|edge| edge.set_param_range(None));
    ir
}
