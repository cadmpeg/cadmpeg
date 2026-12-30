// SPDX-License-Identifier: Apache-2.0
//! A sheet body with one face whose loops are whole circles.

use std::f64::consts::TAU;

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

#[derive(Clone, Copy)]
pub(super) struct CircleLoop {
    pub(super) key: &'static str,
    pub(super) center: Point3,
    pub(super) axis: Vector3,
    pub(super) reference: Vector3,
    pub(super) radius: f64,
    pub(super) pcurve_origin: [f64; 2],
    pub(super) pcurve_direction: [f64; 2],
    pub(super) sense: Sense,
}

pub(super) fn circle_sheet(
    scope: &str,
    name: &str,
    surface: SolvedSurfaceGeometry,
    sense: Sense,
    circles: &[CircleLoop],
) -> CadIr {
    fn id<T>(
        mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
        scope: &str,
        key: &str,
    ) -> T {
        mint(format!("test:model:{scope}#{key}")).unwrap()
    }

    let mut ir = CadIr::empty();
    ir.geometry.surfaces.push(Surface::new(
        id(SurfaceId::mint, scope, "surface"),
        SurfaceGeometry::Solved(surface),
    ));
    for circle in circles {
        let key = circle.key;
        let start = Point3::new(
            circle.center.x + circle.radius * circle.reference.x,
            circle.center.y + circle.radius * circle.reference.y,
            circle.center.z + circle.radius * circle.reference.z,
        );
        ir.geometry.points.push(Point::new(
            id(PointId::mint, scope, key),
            cadmpeg_ir::scalar::FinitePoint3::new(start).unwrap(),
            None,
        ));
        ir.geometry.vertices.push(Vertex::new(
            id(VertexId::mint, scope, key),
            id(PointId::mint, scope, key),
        ));
        ir.geometry.curves.push(Curve::new(
            id(CurveId::mint, scope, key),
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                CircleCurve::try_new(circle.center, circle.axis, circle.reference, circle.radius)
                    .unwrap(),
            )),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, scope, key),
                id(VertexId::mint, scope, key),
            )),
            ..Edge::new(
                id(EdgeId::mint, scope, key),
                EdgeCarrier::new(Some(id(CurveId::mint, scope, key)), Some([0.0, TAU])).unwrap(),
            )
        });
        let [u, v] = circle.pcurve_origin;
        let [du, dv] = circle.pcurve_direction;
        ir.geometry.pcurves.push(Pcurve {
            id: id(PcurveId::mint, scope, key),
            geometry: PcurveGeometry::Line(
                LinePcurve::try_new(Point2::new(u, v), Point2::new(du, dv)).unwrap(),
            ),
            metadata: PcurveMetadata::general(None, None, None),
        });
        ir.geometry.coedges.push(Coedge {
            pcurves: vec![PcurveUse::new(id(PcurveId::mint, scope, key))],
            ..Coedge::new(
                id(CoedgeId::mint, scope, key),
                id(LoopId::mint, scope, key),
                id(EdgeId::mint, scope, key),
                id(CoedgeId::mint, scope, key),
                circle.sense,
            )
        });
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, scope, key),
            face: id(FaceId::mint, scope, "face"),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![id(CoedgeId::mint, scope, key)], Vec::new()).unwrap(),
            ),
        });
    }
    ir.geometry.faces.push(Face::new(
        id(FaceId::mint, scope, "face"),
        id(ShellId::mint, scope, "shell"),
        id(SurfaceId::mint, scope, "surface"),
        sense,
        FaceLoops::unspecified(
            circles
                .iter()
                .map(|circle| id(LoopId::mint, scope, circle.key))
                .collect(),
        ),
    ));
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, scope, "shell"),
        id(RegionId::mint, scope, "region"),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, scope, "region"),
        id(BodyId::mint, scope, "sheet"),
        vec![id(ShellId::mint, scope, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        name: Some(name.to_owned()),
        ..Body::new(id(BodyId::mint, scope, "sheet"), BodyKind::Sheet)
    });
    ir.finalize();
    ir
}
