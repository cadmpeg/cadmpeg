// SPDX-License-Identifier: Apache-2.0
//! The placement of a sphere record under a face bounded by one circle.

use cadmpeg_ir::geometry::analytic::{CircleCurve, SphereSurface};
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, EdgeId, FaceId, LoopId, PointId, RegionId, ShellId, SurfaceId,
    VertexId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{
    Body, BodyKind, Coedge, Edge, EdgeCarrier, EdgeEnds, Face, FaceLoops, Loop, LoopBoundary,
    LoopRing, Point, Region, Sense, Shell, Vertex,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;

use crate::export::write_step;
use crate::{StepSchema, StepWriteOptions};

fn id<T>(mint: fn(String) -> Result<T, cadmpeg_ir::ids::IdentityError>, kind: &str) -> T {
    mint(format!("test:model:{kind}#cap")).expect("identity grammar")
}

/// A sheet of one face on the sphere of radius 5 about the origin with its
/// frame axis along y, bounded by the circle of latitude z = 4.
fn cap_sheet(sphere_axis: Vector3, sphere_reference: Vector3) -> CadIr {
    let mut ir = CadIr::empty();
    let start = FinitePoint3::new(Point3::new(3.0, 0.0, 4.0)).expect("finite position");
    ir.geometry
        .points
        .push(Point::new(id(PointId::mint, "point"), start, None));
    ir.geometry.vertices.push(Vertex {
        id: id(VertexId::mint, "vertex"),
        point: id(PointId::mint, "point"),
        tolerance: None,
    });
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: id(CurveId::mint, "curve"),
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, 4.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                3.0,
            )
            .expect("circle"),
        )),
        source_object: None,
    });
    ir.geometry.edges.push(Edge {
        id: id(EdgeId::mint, "edge"),
        carrier: EdgeCarrier::new(
            Some(id(CurveId::mint, "curve")),
            Some([0.0, std::f64::consts::TAU]),
        )
        .expect("closed circle"),
        ends: Some(EdgeEnds::new(
            id(VertexId::mint, "vertex"),
            id(VertexId::mint, "vertex"),
        )),
        tolerance: None,
    });
    ir.geometry.coedges.push(Coedge {
        id: id(CoedgeId::mint, "coedge"),
        owner_loop: id(LoopId::mint, "loop"),
        edge: id(EdgeId::mint, "edge"),
        radial_next: id(CoedgeId::mint, "coedge"),
        sense: Sense::Forward,
        pcurves: Vec::new(),
        use_curve: None,
    });
    ir.geometry.surfaces.push(Surface {
        id: id(SurfaceId::mint, "surface"),
        geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
            SphereSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                sphere_axis,
                sphere_reference,
                5.0,
            )
            .expect("sphere"),
        )),
        source_object: None,
    });
    ir.geometry.loops.push(Loop {
        id: id(LoopId::mint, "loop"),
        face: id(FaceId::mint, "face"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(vec![id(CoedgeId::mint, "coedge")], Vec::new()).expect("ring"),
        ),
    });
    ir.geometry.faces.push(Face {
        id: id(FaceId::mint, "face"),
        shell: id(ShellId::mint, "shell"),
        surface: id(SurfaceId::mint, "surface"),
        sense: Sense::Forward,
        loops: FaceLoops::unspecified(vec![id(LoopId::mint, "loop")]),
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
        id(BodyId::mint, "body"),
        vec![id(ShellId::mint, "shell")],
    ));
    ir.geometry.bodies.push(Body {
        id: id(BodyId::mint, "body"),
        kind: BodyKind::Sheet,
        transform: None,
        name: None,
        color: None,
        visible: None,
        unstated: None,
    });
    ir.finalize();
    ir
}

/// The axis direction of the written sphere's placement.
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

#[test]
fn a_sphere_with_one_circle_loop_is_placed_on_the_circle_axis() {
    let ir = cap_sheet(Vector3::new(0.0, 1.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(sphere_axis(&ir), [0.0, 0.0, 1.0]);
}

#[test]
fn a_sphere_already_on_the_circle_axis_keeps_its_frame() {
    let ir = cap_sheet(Vector3::new(0.0, 0.0, -1.0), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(sphere_axis(&ir), [0.0, 0.0, -1.0]);
}
