// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{PI, TAU};

use cadmpeg_ir::geometry::analytic::{CylinderSurface, PlaneSurface};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength};

use crate::families::standard::decode::EmitStandardTopologyInputs;

use super::*;

fn circle_support(pos: usize, face: usize, z: f64) -> StandardCurveSupport {
    StandardCurveSupport {
        pos,
        tag: u32::try_from(pos).expect("test row tag"),
        faces: [face, face],
        geometry: StandardCurveGeometry::Circle {
            center: FinitePoint3::new(Point3::new(0.0, 0.0, z)).expect("finite center"),
            radius: PositiveLength::new(2.0).expect("positive radius"),
        },
    }
}

fn half_bounds(y: f64, z: f64) -> StandardFaceBounds {
    StandardFaceBounds {
        aabb_center: [0.0, y, z].map(|v| FiniteReal::new(v).expect("finite center")),
        aabb_half_extents: [2.1, 1.3, 3.1]
            .map(|v| NonNegativeLength::new(v).expect("nonnegative extent")),
        sphere_center: [FiniteReal::ZERO; 3],
        sphere_radius: NonNegativeLength::new(4.0).expect("nonnegative radius"),
    }
}

fn emit_strip(tilt: f64, strips: [bool; 2]) -> CadIr {
    emit_sampled_strip(tilt, strips, &[])
}

fn emit_sampled_strip(
    tilt: f64,
    [first_strip, second_strip]: [bool; 2],
    edge_samples: &[Option<Vec<Point3>>],
) -> CadIr {
    let points = [
        [2.0, 0.0, 0.0],
        [-2.0, 0.0, 0.0],
        [2.0 * tilt.cos(), 2.0 * tilt.sin(), 3.0],
        [-2.0 * tilt.cos(), -2.0 * tilt.sin(), 3.0],
        [2.0, 0.0, -3.0],
        [-2.0, 0.0, -3.0],
    ];
    let mut ir = CadIr::empty();
    ir.geometry.points = points
        .iter()
        .enumerate()
        .map(|(i, &[x, y, z])| {
            Point::new(
                standard_id("point", format_args!("{i}"), PointId::mint).expect("point ID"),
                FinitePoint3::new(Point3::new(x, y, z)).expect("finite point"),
                None,
            )
        })
        .collect();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let axis = Vector3::new(0.0, 0.0, 1.0);
    let reference = Vector3::new(1.0, 0.0, 0.0);
    let cylinder = CylinderSurface::try_new(origin, axis, reference, 2.0).expect("cylinder");
    let plane = PlaneSurface::try_new(origin, axis, reference).expect("plane");
    let mut bindings = Vec::new();
    let mut surface_indices = HashMap::new();
    for (i, geometry) in [
        SolvedSurfaceGeometry::Cylinder(cylinder),
        SolvedSurfaceGeometry::Plane(plane),
        SolvedSurfaceGeometry::Cylinder(cylinder),
    ]
    .into_iter()
    .enumerate()
    {
        let id = standard_id("surf", format_args!("{i}"), SurfaceId::mint).expect("surface ID");
        bindings.push((id.clone(), false, 0));
        surface_indices.insert(id.clone(), i);
        ir.geometry.surfaces.push(Surface {
            id: id.clone(),
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
        ir.geometry.faces.push(Face {
            id: standard_id("face", format_args!("{i}"), FaceId::mint).expect("face ID"),
            shell: ShellId::mint("catia:test:shell#strip").expect("shell ID"),
            surface: id,
            sense: Sense::Forward,
            loops: cadmpeg_ir::topology::FaceLoops::unspecified(Vec::new()),
            name: None,
            color: None,
            tolerance: None,
        });
    }
    let line = |pos, face| StandardCurveSupport {
        pos,
        tag: u32::try_from(pos).expect("test row tag"),
        faces: [face, face],
        geometry: StandardCurveGeometry::Line,
    };
    let supports = [
        StandardCurveSupport {
            pos: 1,
            tag: 1,
            faces: [0, 1],
            geometry: StandardCurveGeometry::Bspline,
        },
        line(2, 0),
        circle_support(3, 0, 3.0),
        line(4, 0),
        line(5, 2),
        circle_support(6, 2, -3.0),
        line(7, 2),
    ];
    let edges = [[0, 1], [1, 3], [2, 3], [2, 0], [0, 4], [4, 5], [5, 1]];
    let boundary = |stored: bool, rows: [(usize, bool); 4]| {
        if stored {
            vec![rows.to_vec()]
        } else {
            Vec::new()
        }
    };
    let topology = StandardTopology::new(
        &[
            boundary(first_strip, [(0, false), (1, false), (2, true), (3, false)]),
            Vec::new(),
            boundary(
                second_strip,
                [(0, true), (4, false), (5, false), (6, false)],
            ),
        ],
        edges.to_vec(),
        points.map(point).to_vec(),
    )
    .expect("admitted strip topology");
    let mut annotations = AnnotationBuilder::new();
    crate::test_support::with_service_context(|ctx| {
        emit_standard_topology(
            ctx,
            EmitStandardTopologyInputs {
                ir: &mut ir,
                annotations: &mut annotations,
                bindings: &bindings,
                brep: &[],
                face_bounds: &[
                    Some(half_bounds(-0.9, 1.5)),
                    None,
                    Some(half_bounds(0.9, -1.5)),
                ],
                surface_indices: &surface_indices,
                supports: &supports,
                topology: &topology,
                edge_samples,
                native_edge_supports: &[None; 7],
                limit_curve_bindings: &[None; 7],
                limit_curves: &[],
                refusal: &mut crate::nurbs::LaneRefusals::new(),
                admission: &mut crate::admission::FamilyEntityAdmission::new(ctx),
            },
        )
    })
    .expect("emit strip edges and coedges");
    ir
}

#[test]
fn cylindrical_arc_recovery_reverses_the_edge_and_its_occurrence() {
    let ir = emit_strip(0.0, [true, false]);
    let edge = &ir.geometry.edges[0];
    assert_eq!(edge.param_range().expect("recovered arc").get(), [PI, TAU]);
    assert_eq!(
        edge.ends
            .as_ref()
            .expect("edge has vertices")
            .start
            .as_str(),
        "catia:standard:v#1"
    );
    assert_eq!(
        edge.ends.as_ref().expect("edge has vertices").end.as_str(),
        "catia:standard:v#0"
    );
    assert_eq!(ir.geometry.coedges[0].sense, Sense::Reversed);
}

#[test]
fn stored_samples_select_the_arc_before_the_strip_witness() {
    let half = std::f64::consts::FRAC_1_SQRT_2 * 2.0;
    let samples = [
        Point3::new(half, half, 0.0),
        Point3::new(0.0, 2.0, 0.0),
        Point3::new(-half, half, 0.0),
    ];
    let ir = emit_sampled_strip(0.0, [true, false], &[Some(samples.to_vec())]);
    let edge = &ir.geometry.edges[0];
    let range = edge.param_range().expect("sampled arc").get();
    let curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| Some(&curve.id) == edge.curve())
        .expect("edge carrier");
    let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
        panic!("solved circular carrier");
    };
    let middle = range[0].midpoint(range[1]);
    let reference = *circle.frame().reference().as_raw();
    let tangent = circle.frame().axis().as_raw().cross(reference);
    let radial = reference.scale(middle.cos()) + tangent.scale(middle.sin());
    assert!((range[1] - range[0] - PI).abs() < 1e-12);
    assert!((radial.y - 1.0).abs() < 1e-12);
}

#[test]
fn cylindrical_arc_recovery_rejects_crossed_generators() {
    let ir = emit_strip(PI, [true, false]);
    assert!(ir.geometry.edges[2].param_range().is_some());
    assert!(ir.geometry.edges[0].param_range().is_none());
}

#[test]
fn cylindrical_arc_recovery_rejects_conflicting_opposite_arcs() {
    let opposite = emit_strip(0.0, [false, true]);
    assert_eq!(
        opposite.geometry.edges[0]
            .param_range()
            .expect("opposite strip range")
            .get(),
        [0.0, PI]
    );
    let ir = emit_strip(0.0, [true, true]);
    assert!(ir.geometry.edges[2].param_range().is_some());
    assert!(ir.geometry.edges[5].param_range().is_some());
    assert!(ir.geometry.edges[0].param_range().is_none());
}
