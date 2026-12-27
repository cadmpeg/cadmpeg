// SPDX-License-Identifier: Apache-2.0
//! The boundaries of curved faces in the parameters of their surfaces.

use std::f64::consts::PI;
use std::fs;

use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::document::Topology;
use cadmpeg_ir::eval::admission::EvaluationAdmission::Standard;
use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::model_surface_point_by_id;
use cadmpeg_ir::geometry::analytic::{ConeSurface, SphereSurface};
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis};
use cadmpeg_ir::geometry::pcurve::{
    LinePcurve, Pcurve, PcurveGeometry, PcurveMetadata, PcurveNurbs, PlacedPcurve,
};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{LoopId, PcurveId, VertexId};
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::topology::{
    BodyKind, Edge, EdgeCarrier, EdgeEnds, FaceLoops, Loop, LoopBoundary, LoopRing, PcurveUse,
    Point, Sense, ShellMember, Vertex,
};
use cadmpeg_ir::transform::{Transform, Transform2};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::solids::{solid_cylinder, CYLINDER_HEIGHT, CYLINDER_RADIUS};

use super::live::{freecad_cli_path, output_directory, run_script};
use super::shapes::{archive_of, read_back};
use crate::FcstdCodec;

fn ring(coedges: &[&str]) -> LoopBoundary {
    let coedges = coedges
        .iter()
        .map(|key| {
            format!("test:model:coedge#{key}")
                .try_into()
                .expect("a coedge id")
        })
        .collect();
    LoopBoundary::Ring(LoopRing::new(coedges, Vec::new()).expect("a ring"))
}

fn add_loop(ir: &mut CadIr, key: &str, boundary: LoopBoundary) -> LoopId {
    let id: LoopId = format!("test:model:loop#{key}")
        .try_into()
        .expect("a loop id");
    ir.geometry.loops.push(Loop {
        id: id.clone(),
        face: ir.geometry.faces[side(ir)].id.clone(),
        boundary,
    });
    id
}

fn side(ir: &CadIr) -> usize {
    let named = |name: Option<&str>| name == Some("side");
    let faces = &ir.geometry.faces;
    let found = faces.iter().position(|face| named(face.name.as_deref()));
    found.expect("the side")
}

/// The solid cylinder whose side states its two circles and no seam.
fn seamless_cylinder() -> CadIr {
    let mut ir = solid_cylinder();
    ir.geometry
        .coedges
        .retain(|coedge| !coedge.id.as_str().contains("seam"));
    ir.geometry
        .edges
        .retain(|edge| !edge.id.as_str().contains("seam"));
    ir.geometry
        .curves
        .retain(|curve| !curve.id.as_str().contains("seam"));
    let side = side(&ir);
    let bottom = ir.geometry.faces[side]
        .loops
        .stated()
        .next()
        .expect("the ring")
        .clone();
    for loop_ in &mut ir.geometry.loops {
        if loop_.id == bottom {
            loop_.boundary = ring(&["side-bottom"]);
        }
    }
    let top = add_loop(&mut ir, "side-top", ring(&["side-top"]));
    for coedge in &mut ir.geometry.coedges {
        if coedge.id.as_str().ends_with("#side-top") {
            coedge.owner_loop = top.clone();
        }
    }
    ir.geometry.faces[side].loops = FaceLoops::classified(bottom, vec![top]);
    ir
}

/// The bottom of the solid cylinder below one face on `surface`, which ends at
/// a pole. `stated` tells whether the face states the pole at `tip`.
fn pointed(surface: &SolvedSurfaceGeometry, tip: f64, stated: bool) -> CadIr {
    let mut ir = seamless_cylinder();
    let side = side(&ir);
    ir.geometry
        .faces
        .retain(|face| face.name.as_deref() != Some("top"));
    ir.geometry
        .loops
        .retain(|loop_| !loop_.id.as_str().ends_with("top"));
    ir.geometry
        .coedges
        .retain(|coedge| !coedge.id.as_str().ends_with("top"));
    for coedge in &mut ir.geometry.coedges {
        if coedge.radial_next.as_str().ends_with("top") {
            coedge.radial_next = coedge.id.clone();
        }
    }
    ir.geometry
        .edges
        .retain(|edge| !edge.id.as_str().ends_with("top"));
    let face = &mut ir.geometry.faces[side];
    let id = face.surface.clone();
    let bottom = face.loops.stated().next().expect("the ring").clone();
    let mut inner = Vec::new();
    if stated {
        let vertex: VertexId = "test:model:vertex#tip".try_into().expect("a vertex id");
        let point = "test:model:point#tip";
        ir.geometry.points.push(Point::new(
            point.try_into().expect("a point id"),
            FinitePoint3::new(Point3::new(0.0, 0.0, tip)).expect("a point"),
            None,
        ));
        ir.geometry.vertices.push(Vertex {
            id: vertex.clone(),
            point: point.try_into().expect("a point id"),
            tolerance: None,
        });
        let boundary = LoopBoundary::Vertex {
            vertex,
            pcurves: Vec::new(),
        };
        inner.push(add_loop(&mut ir, "tip", boundary));
    }
    ir.geometry.faces[side].loops = FaceLoops::classified(bottom, inner);
    for carrier in &mut ir.geometry.surfaces {
        if carrier.id == id {
            carrier.geometry = SurfaceGeometry::Solved(surface.clone());
        }
    }
    ir
}

fn cone(stated: bool) -> CadIr {
    let half_angle = -(CYLINDER_RADIUS / CYLINDER_HEIGHT).atan();
    let surface = ConeSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        CYLINDER_RADIUS,
        1.0,
        half_angle,
    );
    let surface = SolvedSurfaceGeometry::Cone(surface.expect("a cone"));
    pointed(&surface, CYLINDER_HEIGHT, stated)
}

fn hemisphere(stated: bool) -> CadIr {
    let surface = SphereSurface::try_new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
        CYLINDER_RADIUS,
    );
    let surface = SolvedSurfaceGeometry::Sphere(surface.expect("a sphere"));
    pointed(&surface, CYLINDER_RADIUS, stated)
}

const PERIOD: f64 = 8.0;

/// The volume of [`tube`]: a prism on the knots of the spline with a
/// parabolic segment on each of its sides.
fn tube_volume() -> f64 {
    let half = PI / PERIOD;
    let (chord, sagitta) = (
        2.0 * CYLINDER_RADIUS * half.sin(),
        CYLINDER_RADIUS * (1.0 / half.cos() - half.cos()),
    );
    let triangle = CYLINDER_RADIUS.powi(2) * half.sin() * half.cos();
    PERIOD * (triangle + chord * sagitta / 3.0) * CYLINDER_HEIGHT
}

/// The solid cylinder with a periodic quadratic spline in place of each circle
/// and of the side, whose boundary starts at the parameter `from`.
fn tube(from: f64, normal_reversed: bool) -> CadIr {
    let mut ir = solid_cylinder();
    let half = PI / PERIOD;
    let ring = |z: f64| {
        (0..10).map(move |index| {
            let angle = f64::from(2 * index - 1) * half;
            let reach = CYLINDER_RADIUS / half.cos();
            let point = Point3::new(reach * angle.cos(), reach * angle.sin(), z);
            FinitePoint3::new(point).expect("a pole")
        })
    };
    let knots = (-2..=10).map(f64::from).collect::<Vec<_>>();
    for curve in &mut ir.geometry.curves {
        let z = match curve.id.as_str().rsplit('#').next() {
            Some("bottom") => 0.0,
            Some("top") => CYLINDER_HEIGHT,
            _ => continue,
        };
        let spline =
            NurbsCurve::from_checked_lanes(2, knots.clone(), ring(z).collect(), None, true);
        curve.geometry =
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline.expect("a closed spline")));
    }
    for edge in &mut ir.geometry.edges {
        if !edge.id.as_str().ends_with("seam") {
            let curve = edge.curve().cloned();
            edge.carrier = EdgeCarrier::new(curve, Some([0.0, PERIOD])).expect("a period");
        }
    }
    let rows = ring(0.0).zip(ring(CYLINDER_HEIGHT));
    let poles = rows.map(|(low, high)| vec![low, high]).collect();
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, knots, true),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, CYLINDER_HEIGHT, CYLINDER_HEIGHT], false),
        NurbsPoleGrid::from_lanes(poles, None).expect("a grid"),
        normal_reversed,
    );
    let surface = SolvedSurfaceGeometry::Nurbs(surface.expect("a closed surface"));
    let side = side(&ir);
    if normal_reversed {
        ir.geometry.faces[side].sense = Sense::Reversed;
    }
    let id = ir.geometry.faces[side].surface.clone();
    for carrier in &mut ir.geometry.surfaces {
        if carrier.id == id {
            carrier.geometry = SurfaceGeometry::Solved(surface.clone());
        }
    }
    for (key, origin, direction, end) in [
        ("side-bottom", [from, 0.0], [1.0, 0.0], PERIOD),
        ("side-top", [from, CYLINDER_HEIGHT], [1.0, 0.0], PERIOD),
        (
            "side-seam-up",
            [from + PERIOD, 0.0],
            [0.0, 1.0],
            CYLINDER_HEIGHT,
        ),
        ("side-seam-down", [from, 0.0], [0.0, 1.0], CYLINDER_HEIGHT),
    ] {
        let line = LinePcurve::try_new(origin.into(), direction.into()).expect("a line");
        let id: PcurveId = format!("test:model:pcurve#{key}")
            .try_into()
            .expect("a pcurve id");
        ir.geometry.pcurves.push(Pcurve {
            id: id.clone(),
            geometry: PcurveGeometry::Line(line),
            metadata: PcurveMetadata::default(),
        });
        for coedge in &mut ir.geometry.coedges {
            if coedge.id.as_str().rsplit('#').next() == Some(key) {
                let against = coedge.sense == Sense::Reversed;
                let pcurve = PcurveUse::over(id.clone(), [0.0, end], against);
                coedge.pcurves = vec![pcurve.expect("a use")];
            }
        }
    }
    ir
}

/// The solid cylinder on four rational arcs, each with its own end poles and
/// twice the weights of the arc before it. The last join has one more pole, which belongs to no span. The last three arcs
/// of the side have `reach` times the radius of the first. The lower curve in
/// the parameters of the side has two knots that the interval of the edge does
/// not tell apart.
fn joined_tube(reach: f64) -> CadIr {
    let mut ir = tube(0.0, false);
    let knots = [(0.0, 3), (2.0, 3), (4.0, 3), (6.0, 4), (8.0, 3)];
    let knots = (knots.into_iter())
        .flat_map(|(knot, count)| std::iter::repeat_n(knot, count))
        .collect::<Vec<f64>>();
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let ring = |z: f64, reach: f64| {
        let mut poles = Vec::new();
        for arc in 0..4_u8 {
            if arc == 3 {
                poles.push((Point3::new(0.0, 0.0, z), 1.0));
            }
            let radius = CYLINDER_RADIUS * if arc == 0 { 1.0 } else { reach };
            let factor = f64::from(1_u8 << arc);
            for (step, weight) in [(0.0, 1.0), (0.5, half), (1.0, 1.0)] {
                let (sin, cos) = ((f64::from(arc) + step) * PI / 2.0).sin_cos();
                let out = radius / weight;
                poles.push((Point3::new(out * cos, out * sin, z), weight * factor));
            }
        }
        poles
    };
    for curve in &mut ir.geometry.curves {
        let z = match curve.id.as_str().rsplit('#').next() {
            Some("bottom") => 0.0,
            Some("top") => CYLINDER_HEIGHT,
            _ => continue,
        };
        let (points, weights): (Vec<_>, Vec<_>) = ring(z, 1.0).into_iter().unzip();
        let spline = NurbsCurve::from_lanes(2, knots.clone(), points, Some(weights), false);
        curve.geometry =
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline.expect("joined arcs")));
    }
    let rows = ring(0.0, reach)
        .into_iter()
        .zip(ring(CYLINDER_HEIGHT, reach));
    let (poles, weights) = rows
        .map(|((low, weight), (high, _))| (vec![low, high], vec![weight; 2]))
        .unzip();
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, knots, false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, CYLINDER_HEIGHT, CYLINDER_HEIGHT], false),
        NurbsPoleGrid::from_lanes(poles, Some(weights)).expect("a grid"),
        false,
    );
    let id = ir.geometry.faces[side(&ir)].surface.clone();
    let carrier = ir.geometry.surfaces.iter_mut().find(|s| s.id == id);
    carrier.expect("the side").geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.expect("joined rows")));
    let near = -1.0e-17;
    let knots = vec![-8.0, -8.0, -4.0, -4.0, near, near, 0.0, 0.0];
    let poles = [0.0, 4.0, 4.0, 8.0, 8.0, 8.0].map(|u| Point2::new(u, 0.0));
    set_lower_curve(&mut ir, knots, poles.to_vec(), 1);
    ir
}

fn placed(mut ir: CadIr, factors: [f64; 3]) -> CadIr {
    let [x, y, z] = factors;
    ir.geometry.bodies[0].transform =
        Transform::affine([[x, 0.0, 0.0, 5.0], [0.0, y, 0.0, 0.0], [0.0, 0.0, z, 0.0]]);
    ir
}

/// Solids, each with its volume.
fn solids() -> Vec<(&'static str, CadIr, f64)> {
    let (r, h) = (CYLINDER_RADIUS, CYLINDER_HEIGHT);
    let cylinder = PI * r * r * h;
    let ball = 2.0 / 3.0 * PI * r.powi(3);
    vec![
        ("cylinder", solid_cylinder(), cylinder),
        ("seamless cylinder", seamless_cylinder(), cylinder),
        ("cone", cone(false), cylinder / 3.0),
        ("cone with an apex", cone(true), cylinder / 3.0),
        ("hemisphere", hemisphere(false), ball),
        ("hemisphere with a pole", hemisphere(true), ball),
        ("tube", tube(0.0, false), tube_volume()),
        (
            "tube from its second period",
            tube(PERIOD, false),
            tube_volume(),
        ),
        (
            "tube with a reversed normal",
            tube(0.0, true),
            tube_volume(),
        ),
        ("tube of joined arcs", joined_tube(1.0), cylinder),
        (
            "half size",
            placed(solid_cylinder(), [0.5; 3]),
            cylinder / 8.0,
        ),
        (
            "mirrored",
            placed(cone(true), [-1.0, 1.0, 1.0]),
            cylinder / 3.0,
        ),
        (
            "mirrored hemisphere",
            placed(hemisphere(true), [2.0, 2.0, -2.0]),
            8.0 * ball,
        ),
    ]
}

fn assert_trims_end_at_their_vertices(name: &str, geometry: &Topology) {
    let mut ir = CadIr::empty();
    ir.geometry = geometry.clone();
    let index = ModelIndex::new_model_only(&ir);
    let mut checked = 0;
    for face in &geometry.faces {
        let surface = geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .expect("the surface");
        if matches!(
            surface.geometry.solved(),
            Some(SolvedSurfaceGeometry::Plane(_))
        ) {
            continue;
        }
        let owned = |owner: &LoopId| face.loops.stated().any(|id| id == owner);
        for coedge in geometry.coedges.iter().filter(|c| owned(&c.owner_loop)) {
            let [use_] = &coedge.pcurves[..] else {
                panic!("{name}: {} has no parameter curve", coedge.id)
            };
            let pcurve = geometry.pcurves.iter().find(|p| p.id == use_.pcurve);
            let pcurve = pcurve.expect("the parameter curve");
            let edge = geometry.edges.iter().find(|e| e.id == coedge.edge);
            let ends = edge.and_then(|edge| edge.ends.as_ref()).expect("the ends");
            let range = pcurve.parameter_range().expect("a range").get();
            for (at, vertex) in range.into_iter().zip([&ends.start, &ends.end]) {
                let uv = pcurve_uv(Standard, &pcurve.geometry, at).expect("a parameter");
                let uv = uv.get();
                let found = model_surface_point_by_id(Standard, &index, &surface.id, uv.u, uv.v)
                    .expect("a surface point")
                    .get();
                let (expected, _) = index
                    .vertex_position(vertex.as_str())
                    .expect("the vertex position");
                assert!(
                    found.distance(*expected) < 1.0e-9,
                    "{name}: {found:?} is not {expected:?}"
                );
                checked += 1;
            }
        }
    }
    assert!(checked > 0, "{name}");
}

#[test]
fn each_edge_of_a_curved_face_has_a_curve_in_its_parameters() {
    for (name, ir, _) in solids() {
        let read = read_back(&ir);
        assert_eq!(read.faces.len(), ir.geometry.faces.len(), "{name}");
        assert_eq!(read.bodies[0].kind, ir.geometry.bodies[0].kind, "{name}");
        assert_eq!(read.bodies[0].transform, None, "{name}");
        assert_trims_end_at_their_vertices(name, &read);
    }
}

#[test]
fn a_join_of_two_arcs_is_written_with_one_pole() {
    let read = read_back(&joined_tube(1.0));
    let splines = read.curves.iter().filter_map(|curve| {
        let SolvedCurveGeometry::Nurbs(spline) = curve.geometry.solved()? else {
            return None;
        };
        Some((
            spline.control_points().len(),
            spline.knots().as_slice().to_vec(),
        ))
    });
    let knots = vec![0.0, 0.0, 0.0, 2.0, 2.0, 4.0, 4.0, 6.0, 6.0, 8.0, 8.0, 8.0];
    assert_eq!(splines.collect::<Vec<_>>(), vec![(9, knots); 2]);
}

#[test]
fn a_surface_with_a_jump_leaves_out_its_face_alone() {
    let read = read_back(&joined_tube(1.5));
    assert_eq!(read.faces.len(), 2);
    assert!(read.faces.iter().all(|face| {
        let surface = read.surfaces.iter().find(|s| s.id == face.surface);
        let surface = surface.and_then(|surface| surface.geometry.solved());
        matches!(surface, Some(SolvedSurfaceGeometry::Plane(_)))
    }));
}

#[test]
fn a_surface_with_a_weight_that_is_not_positive_leaves_out_its_face_alone() {
    let mut ir = joined_tube(1.0);
    let id = ir.geometry.faces[side(&ir)].surface.clone();
    let carrier = ir.geometry.surfaces.iter_mut().find(|s| s.id == id);
    let carrier = carrier.expect("the side");
    let Some(SolvedSurfaceGeometry::Nurbs(spline)) = carrier.geometry.solved() else {
        panic!("the side is a spline")
    };
    let rows = |value: &dyn Fn(usize, usize) -> f64| -> Vec<Vec<f64>> {
        let row = |u| (0..spline.v_count()).map(|v| value(u, v)).collect();
        (0..spline.u_count()).map(row).collect()
    };
    let poles = (0..spline.u_count()).map(|u| {
        let row = (0..spline.v_count()).map(|v| spline.pole(u, v).expect("a pole"));
        row.collect()
    });
    let weights = rows(&|u, v| {
        let weight = spline.weight(u, v).expect("a weight").get();
        if u == 1 {
            -weight
        } else {
            weight
        }
    });
    let surface = NurbsSurface::new(
        NurbsSurfaceAxis::new(2, spline.u_knots().to_vec(), false),
        NurbsSurfaceAxis::new(1, spline.v_knots().to_vec(), false),
        NurbsPoleGrid::from_lanes(poles.collect(), Some(weights)).expect("a grid"),
        false,
    );
    carrier.geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(surface.expect("a surface")));
    assert_eq!(read_back(&ir).faces.len(), 2);
}

#[test]
fn a_face_at_a_pole_reads_back_and_is_written_again() {
    for (name, ir, _) in solids() {
        let read = read_back(&ir);
        let mut again = CadIr::empty();
        again.geometry = read.clone();
        let again = read_back(&again);
        assert_eq!(again.faces.len(), read.faces.len(), "{name}");
        assert_eq!(again.edges.len(), read.edges.len(), "{name}");
        assert_trims_end_at_their_vertices(name, &again);
    }
}

#[test]
fn a_body_of_an_edge_and_a_vertex_is_written() {
    let mut ir = solid_cylinder();
    ir.geometry.faces.clear();
    ir.geometry.loops.clear();
    ir.geometry.coedges.clear();
    let edge: &Edge = &ir.geometry.edges[0];
    let members = vec![
        ShellMember::WireEdge {
            id: edge.id.clone(),
        },
        ShellMember::FreeVertex {
            id: ir.geometry.vertices[1].id.clone(),
        },
    ];
    ir.geometry.shells[0].members = members;
    let read = read_back(&ir);
    let kept = |member: fn(&ShellMember) -> bool| {
        let members = read.shells.iter().flat_map(|shell| &shell.members);
        members.filter(|found| member(found)).count()
    };
    assert_eq!(
        kept(|member| matches!(member, ShellMember::WireEdge { .. })),
        1
    );
    assert_eq!(
        kept(|member| matches!(member, ShellMember::FreeVertex { .. })),
        1
    );
}

#[test]
fn an_edge_without_a_curve_takes_it_from_its_faces() {
    let read = read_back(&solid_cylinder());
    let mut ir = CadIr::empty();
    ir.geometry = read;
    let seam = ir
        .geometry
        .edges
        .iter_mut()
        .find(|edge| {
            let ends: &EdgeEnds = edge.ends.as_ref().expect("the ends");
            ends.start != ends.end
        })
        .expect("the seam");
    seam.carrier = EdgeCarrier::Free;
    let again = read_back(&ir);
    assert_eq!(again.faces.len(), ir.geometry.faces.len());
    assert!(again.edges.iter().all(|edge| edge.curve().is_some()));
    let sampled = |ir: &CadIr| {
        let plan = FcstdCodec.plan(EncodeInput::new(ir, None)).expect("a plan");
        let losses = plan.report().losses.iter();
        losses
            .map(|loss| loss.code.local_code().to_owned())
            .filter(|code| code.starts_with("geometry.edge-pcurve"))
            .collect::<Vec<_>>()
    };
    let agreement = "geometry.edge-pcurve-agreement-sampled";
    assert_eq!(sampled(&ir), [agreement]);
    for pcurve in &mut ir.geometry.pcurves {
        let basis = Box::new(pcurve.geometry.clone());
        let placed = PlacedPcurve::try_new(basis, Transform2::identity()).expect("a placement");
        pcurve.geometry = PcurveGeometry::Transformed(placed);
    }
    let fitted = "geometry.edge-pcurve-sampled-to-bspline";
    assert_eq!(sampled(&ir), [agreement, fitted]);
}

#[test]
fn live_freecad_finds_the_volume_of_each_solid() {
    let Some(cli) = freecad_cli_path().expect("valid FreeCAD CLI selection") else {
        return;
    };
    let directory = output_directory("trims");
    let solids = solids();
    for (index, (_, ir, _)) in solids.iter().enumerate() {
        fs::write(directory.join(format!("{index}.FCStd")), archive_of(ir)).expect("a document");
    }
    let output = run_script(
        &cli,
        &directory,
        r#"import FreeCAD as App
import os

directory = os.environ["CADMPEG_FREECAD_DIRECTORY"]
index = 0
while os.path.exists(os.path.join(directory, f"{index}.FCStd")):
    document = App.openDocument(os.path.join(directory, f"{index}.FCStd"))
    shape = document.getObject("Body0").Shape
    points, triangles = shape.tessellate(0.01)
    meshed = sum(points[a].dot(points[b].cross(points[c])) for a, b, c in triangles) / 6
    print("\nSOLID", shape.isValid(), shape.ShapeType, shape.Volume, meshed, flush=True)
    App.closeDocument(document.Name)
    index += 1
"#,
    );
    let found = output
        .lines()
        .filter_map(|line| line.strip_prefix("SOLID "))
        .collect::<Vec<_>>();
    assert_eq!(found.len(), solids.len(), "{output}");
    let mut wrong = Vec::new();
    for ((name, _, volume), line) in solids.iter().zip(found) {
        let words = line.split(' ').collect::<Vec<_>>();
        // FreeCAD integrates over a spline without a split at its knots.
        let (word, tolerance) = if name.starts_with("tube") {
            (words[3], 2.0e-4)
        } else {
            (words[2], 1.0e-6)
        };
        let computed: f64 = word.parse().expect("a number");
        if words[..2] != ["True", "Solid"] || (computed - volume).abs() > tolerance * volume {
            wrong.push(format!("{name}: {line}, expected {volume}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The parameter curve of the edge along the lower side of [`tube`].
fn set_lower_curve(ir: &mut CadIr, knots: Vec<f64>, poles: Vec<Point2>, degree: u32) {
    let mut pcurves = ir.geometry.pcurves.iter_mut();
    let lower = pcurves.find(|p| p.id.as_str().ends_with("side-bottom"));
    let lower = lower.expect("the lower curve");
    let range = [knots[0], knots[knots.len() - 1]];
    let nurbs = PcurveNurbs::from_lanes(degree, knots, poles, None, false).expect("a spline");
    lower.geometry = PcurveGeometry::Nurbs { nurbs };
    let use_ = PcurveUse::over(lower.id.clone(), range, false).expect("a use");
    let mut coedges = ir.geometry.coedges.iter_mut();
    let coedge = coedges.find(|c| c.id.as_str().ends_with("side-bottom"));
    coedge.expect("the lower use").pcurves = vec![use_];
}

/// A sheet on the side of [`tube`]. Its boundary is one closed spline from the
/// middle of the range of the side to `reach` below it.
fn patch(reach: f64) -> CadIr {
    let mut ir = tube(0.0, false);
    let side = side(&ir);
    let face = ir.geometry.faces.swap_remove(side);
    ir.geometry.faces = vec![face];
    let ring_id = ir.geometry.faces[0].loops.stated().next();
    let ring_id = ring_id.expect("the ring").clone();
    ir.geometry.loops.retain(|loop_| loop_.id == ring_id);
    ir.geometry.loops[0].boundary = ring(&["side-bottom"]);
    let lower = |id: &str| id.ends_with("side-bottom");
    ir.geometry.coedges.retain(|c| lower(c.id.as_str()));
    ir.geometry.coedges[0].radial_next = ir.geometry.coedges[0].id.clone();
    let edge = ir.geometry.coedges[0].edge.clone();
    ir.geometry.edges.retain(|found| found.id == edge);
    ir.geometry.bodies[0].kind = BodyKind::Sheet;
    let (from, middle, half) = (PERIOD / 2.0, CYLINDER_HEIGHT / 2.0, CYLINDER_HEIGHT / 6.0);
    let [near, far] = [from, from - reach];
    let poles = [
        (near, middle),
        (near, middle + half),
        (far, middle + half),
        (far, middle - half),
        (near, middle - half),
        (near, middle),
    ];
    let knots = vec![0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 4.0, 4.0];
    let poles = poles.map(|(u, v)| Point2::new(u, v)).to_vec();
    set_lower_curve(&mut ir, knots, poles, 2);
    let points = (0..=256_u32)
        .map(|step| side_point(&ir, f64::from(step) / 64.0))
        .collect::<Vec<_>>();
    let mut knots = (0..=256_u32)
        .map(|step| f64::from(step) / 64.0)
        .collect::<Vec<_>>();
    knots.insert(0, 0.0);
    knots.push(4.0);
    let start = ir.geometry.edges[0].ends.as_ref().expect("the ends");
    let vertex = ir.geometry.vertices.iter().find(|v| v.id == start.start);
    let point = vertex.expect("the vertex").point.clone();
    let id = ir.geometry.edges[0].curve().expect("the curve").clone();
    for found in &mut ir.geometry.points {
        if found.id == point {
            let at = FinitePoint3::new(points[0]).expect("a point");
            *found = Point::new(point.clone(), at, None);
        }
    }
    let spline = NurbsCurve::from_lanes(1, knots, points, None, false).expect("a polygon");
    for curve in &mut ir.geometry.curves {
        if curve.id == id {
            curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(spline.clone()));
        }
    }
    ir.geometry.edges[0].carrier = EdgeCarrier::new(Some(id), Some([0.0, 4.0])).expect("a range");
    ir
}

/// The point of the side where the only edge of its sheet has the parameter
/// `at`.
fn side_point(ir: &CadIr, at: f64) -> Point3 {
    let use_ = &ir.geometry.coedges[0].pcurves[0];
    let pcurve = ir.geometry.pcurves.iter().find(|p| p.id == use_.pcurve);
    let pcurve = &pcurve.expect("the parameter curve").geometry;
    let uv = pcurve_uv(Standard, pcurve, at).expect("a parameter").get();
    let index = ModelIndex::new_model_only(ir);
    let surface = &ir.geometry.faces[0].surface;
    let point = model_surface_point_by_id(Standard, &index, surface, uv.u, uv.v);
    point.expect("a point").get()
}

/// The first parameters of the spline surface of `geometry`.
fn spline_range(geometry: &Topology) -> [f64; 2] {
    let mut found = geometry.surfaces.iter().filter_map(|surface| {
        let SolvedSurfaceGeometry::Nurbs(spline) = surface.geometry.solved()? else {
            return None;
        };
        let knots = spline.u_knots().as_slice();
        Some([knots[0], knots[knots.len() - 1]])
    });
    found.next().expect("the spline surface")
}

#[test]
fn a_boundary_below_its_ends_lies_in_the_knots_of_its_surface() {
    let patch = patch(3.0);
    let read = read_back(&patch);
    let [low, high] = spline_range(&read);
    let mut again = CadIr::empty();
    again.geometry = read;
    let pcurve = &again.geometry.pcurves[0].geometry;
    for step in 0..=64_u32 {
        let at = f64::from(step) / 16.0;
        let uv = pcurve_uv(Standard, pcurve, at).expect("a parameter").get();
        assert!(
            (low - 1.0e-6..=high).contains(&uv.u),
            "{uv:?} leaves {low}..{high}"
        );
        let (found, expected) = (side_point(&again, at), side_point(&patch, at));
        assert!(
            found.distance(expected) < 1.0e-5,
            "{found:?} is not {expected:?}"
        );
    }
}

#[test]
fn a_pole_below_its_curve_does_not_move_the_period_of_a_surface() {
    let mut ir = tube(0.0, false);
    let poles = [0.0, 4.0, -0.5, PERIOD, PERIOD].map(|u| Point2::new(u, 0.0));
    let knots = vec![0.0, 0.0, 0.0, 2.0, 4.0, 8.0, 8.0, 8.0];
    set_lower_curve(&mut ir, knots, poles.to_vec(), 2);
    let [low, high] = spline_range(&read_back(&ir));
    assert!(low.abs() < 1.0e-6 && (high - PERIOD).abs() < 1.0e-6);
}

#[test]
fn a_boundary_longer_than_a_period_leaves_out_its_face_alone() {
    let mut ir = tube(0.0, false);
    let poles = [0.0, -12.0, -12.0, PERIOD, PERIOD].map(|u| Point2::new(u, 0.0));
    let knots = vec![0.0, 0.0, 0.0, 2.0, 4.0, 8.0, 8.0, 8.0];
    set_lower_curve(&mut ir, knots, poles.to_vec(), 2);
    let side = ir.geometry.faces[side(&ir)].id.as_str();
    let plan = FcstdCodec.plan(EncodeInput::new(&ir, None));
    let plan = plan.expect("the other faces are written");
    let named = plan.report().losses.iter();
    let named = named.filter(|loss| loss.message.contains(side));
    let codes = named.map(|loss| loss.code.local_code().to_owned());
    assert_eq!(codes.collect::<Vec<_>>(), ["writer.record-omitted"]);
    assert_eq!(read_back(&ir).faces.len(), 2);
}

#[test]
fn a_reversed_side_turns_its_boundary() {
    let mut ir = seamless_cylinder();
    let side = side(&ir);
    ir.geometry.faces[side].sense = Sense::Reversed;
    for coedge in &mut ir.geometry.coedges {
        coedge.sense = coedge.sense.reversed();
    }
    for face in &mut ir.geometry.faces {
        if face.name.as_deref() != Some("side") {
            face.sense = face.sense.reversed();
        }
    }
    assert_trims_end_at_their_vertices("inside out", &read_back(&ir));
}
