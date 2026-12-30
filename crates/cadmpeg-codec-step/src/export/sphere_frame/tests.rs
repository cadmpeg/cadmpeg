// SPDX-License-Identifier: Apache-2.0
//! The placement of a sphere record under a face bounded by circles.

use cadmpeg_ir::geometry::analytic::{CircleCurve, EllipseCurve, SphereSurface};
use cadmpeg_ir::geometry::pcurve::{LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PcurveId, PointId, RegionId, ShellId,
    SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, PcurveUse, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::CadIr;

use crate::export::write_step;
use crate::{StepSchema, StepWriteOptions};

fn id<T>(
    mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>,
    kind: &str,
    index: usize,
) -> T {
    mint(format!("test:model:{kind}#{index}")).expect("identity grammar")
}

#[derive(Clone, Copy)]
struct Rim {
    normal: [f64; 3],
    reference: [f64; 3],
    ellipse: bool,
    pcurve: bool,
}

const fn circle(normal: [f64; 3], reference: [f64; 3]) -> Rim {
    Rim {
        normal,
        reference,
        ellipse: false,
        pcurve: false,
    }
}

const TOP: Rim = circle([0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
const RIGHT: Rim = circle([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
const LEFT: Rim = circle([-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

fn sheet(sphere_axis: [f64; 3], sphere_reference: [f64; 3], rims: &[Rim]) -> CadIr {
    let vector = |[x, y, z]: [f64; 3]| Vector3::new(x, y, z);
    let mut ir = CadIr::empty();
    let mut loops = Vec::new();
    for (index, rim) in rims.iter().enumerate() {
        let at = |along: f64, across: f64| {
            let [nx, ny, nz] = rim.normal;
            let [rx, ry, rz] = rim.reference;
            Point3::new(
                along * nx + across * rx,
                along * ny + across * ry,
                along * nz + across * rz,
            )
        };
        let start = FinitePoint3::new(at(4.0, 3.0)).expect("finite position");
        ir.geometry
            .points
            .push(Point::new(id(PointId::mint, "point", index), start, None));
        ir.geometry.vertices.push(Vertex::new(
            id(VertexId::mint, "vertex", index),
            id(PointId::mint, "point", index),
        ));
        let (center, axis, reference) = (at(4.0, 0.0), vector(rim.normal), vector(rim.reference));
        let curve = if rim.ellipse {
            SolvedCurveGeometry::Ellipse(
                EllipseCurve::try_new(center, axis, reference, 3.0, 2.0).expect("ellipse"),
            )
        } else {
            SolvedCurveGeometry::Circle(
                CircleCurve::try_new(center, axis, reference, 3.0).expect("circle"),
            )
        };
        ir.geometry.curves.push(Curve::new(
            id(CurveId::mint, "curve", index),
            CurveGeometry::Solved(curve),
        ));
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds::new(
                id(VertexId::mint, "vertex", index),
                id(VertexId::mint, "vertex", index),
            )),
            ..Edge::new(
                id(EdgeId::mint, "edge", index),
                EdgeCarrier::new(
                    Some(id(CurveId::mint, "curve", index)),
                    Some([0.0, std::f64::consts::TAU]),
                )
                .expect("closed curve"),
            )
        });
        let mut pcurves = Vec::new();
        if rim.pcurve {
            ir.geometry.pcurves.push(Pcurve {
                id: id(PcurveId::mint, "pcurve", index),
                geometry: PcurveGeometry::Line(
                    LinePcurve::try_new(Point2::new(0.0, 0.5), Point2::new(1.0, 0.0))
                        .expect("line pcurve"),
                ),
                metadata: PcurveMetadata::default(),
            });
            pcurves.push(PcurveUse::new(id(PcurveId::mint, "pcurve", index)));
        }
        ir.geometry.coedges.push(Coedge {
            pcurves,
            ..Coedge::new(
                id(CoedgeId::mint, "coedge", index),
                id(LoopId::mint, "loop", index),
                id(EdgeId::mint, "edge", index),
                id(CoedgeId::mint, "coedge", index),
                Sense::Forward,
            )
        });
        ir.geometry.loops.push(Loop {
            id: id(LoopId::mint, "loop", index),
            face: id(FaceId::mint, "face", 0),
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![id(CoedgeId::mint, "coedge", index)], Vec::new()).expect("ring"),
            ),
        });
        loops.push(id(LoopId::mint, "loop", index));
    }
    ir.geometry.surfaces.push(Surface::new(
        id(SurfaceId::mint, "surface", 0),
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                vector(sphere_axis),
                vector(sphere_reference),
                5.0,
            )
            .expect("sphere"),
        )),
    ));
    ir.geometry.faces.push(Face::new(
        id(FaceId::mint, "face", 0),
        id(ShellId::mint, "shell", 0),
        id(SurfaceId::mint, "surface", 0),
        Sense::Forward,
        FaceLoops::unspecified(loops),
    ));
    ir.geometry.shells.push(Shell::new(
        id(ShellId::mint, "shell", 0),
        id(RegionId::mint, "region", 0),
    ));
    ir.geometry.regions.push(Region::new(
        id(RegionId::mint, "region", 0),
        id(BodyId::mint, "body", 0),
        vec![id(ShellId::mint, "shell", 0)],
    ));
    ir.geometry
        .bodies
        .push(Body::new(id(BodyId::mint, "body", 0), BodyKind::Sheet));
    ir.finalize();
    ir
}

fn sphere_axis(ir: &CadIr) -> [f64; 3] {
    let mut output = Vec::new();
    write_step(
        ir,
        &mut output,
        StepSchema::Ap214,
        &StepWriteOptions::default(),
    )
    .expect("report mode writes the document");
    let text = String::from_utf8(output).expect("utf8");
    let record = |name: &str| {
        let prefix = format!("{name} = ");
        text.lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .expect("record")
    };
    let references = |body: &str| {
        body.split(['(', ',', ')', ';'])
            .filter(|field| field.starts_with('#'))
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    let sphere = text
        .lines()
        .find(|line| line.contains("= SPHERICAL_SURFACE("))
        .expect("sphere record");
    let placement = references(sphere.split_once(" = ").expect("assignment").1);
    let direction = &references(record(&placement[0]))[1];
    let components = record(direction)
        .split(['(', ',', ')', ';'])
        .filter_map(|field| field.parse::<f64>().ok())
        .collect::<Vec<_>>();
    components.try_into().expect("three components")
}

const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

#[test]
fn a_sphere_already_on_the_circle_axis_keeps_its_frame() {
    let down = [0.0, 0.0, -1.0];
    assert_eq!(sphere_axis(&sheet(down, X, &[TOP])), down);
}

#[test]
fn a_sphere_with_no_circle_about_its_axis_is_placed_on_the_first_one() {
    assert_eq!(sphere_axis(&sheet(Y, X, &[TOP, RIGHT, LEFT])), Z);
}

#[test]
fn a_sphere_with_a_later_circle_about_its_axis_keeps_its_frame() {
    assert_eq!(sphere_axis(&sheet(X, Y, &[TOP, RIGHT, LEFT])), X);
}

#[test]
fn a_sphere_with_a_loop_that_is_not_a_circle_keeps_its_frame() {
    let ellipse = Rim {
        ellipse: true,
        ..RIGHT
    };
    assert_eq!(sphere_axis(&sheet(Y, X, &[TOP, ellipse])), Y);
}

#[test]
fn a_sphere_with_a_parameter_space_curve_keeps_its_frame() {
    let stated = Rim {
        pcurve: true,
        ..RIGHT
    };
    assert_eq!(sphere_axis(&sheet(Y, X, &[TOP, stated])), Y);
}
