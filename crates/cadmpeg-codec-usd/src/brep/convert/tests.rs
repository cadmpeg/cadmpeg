// SPDX-License-Identifier: Apache-2.0

mod seam_turns;
mod seamless_bands;

use super::{
    elliptic_arc, evaluate, hyperbolic_arc, inverse, nurbs_only, on_pole_circle, project,
    projected_nurbs_pcurve, projected_pcurve, revolved, surface_domain, surface_point, traced,
    ParamMap, TraceTolerance, VertexGrid,
};
use crate::brep::{
    AnalyticSurface, Brep, Catalog, EdgeRecord, FaceRecord, Form, Frame, LoopRecord,
    NurbsCurveRecord, NurbsSurfaceRecord, OrientedEdgeRecord, ShellRecord, SurfaceKind,
};
use cadmpeg_ir::math::portable::Portable;

/// Distance within which an exact rational form reproduces its analytic
/// point.
const EXACT: f64 = 1e-12;

#[test]
fn an_arc_parameter_maps_to_its_angle() {
    let (arc, map) = elliptic_arc([0.0, 0.0], [2.0, 0.0], [0.0, 1.0], 0.3, 4.0).expect("arc");
    for theta in [0.3, 0.5, 1.0, 1.8, 2.5, 3.3, 4.0] {
        let point = evaluate(&arc, map.apply(theta)).expect("point");
        assert!((point[0] - 2.0 * theta.cos()).abs() < EXACT, "{theta}");
        assert!((point[1] - theta.sin()).abs() < EXACT, "{theta}");
    }
    assert_eq!(map.apply(0.3), 0.3);
    assert_eq!(map.apply(4.0), 4.0);
}

#[test]
fn a_hyperbolic_parameter_maps_to_its_parameter() {
    let (arc, map) =
        hyperbolic_arc([0.0; 3], [1.0, 0.0, 0.0], [0.0, 3.0, 0.0], -0.7, 1.2).expect("arc");
    for t in [-0.7, -0.2, 0.0, 0.6, 1.2] {
        let point = evaluate(&arc, map.apply(t)).expect("point");
        assert!((point[0] - t.cosh()).abs() < EXACT, "{t}");
        assert!((point[1] - 3.0 * t.sinh()).abs() < EXACT, "{t}");
    }
}

#[test]
fn a_revolved_arc_is_a_sphere() {
    let radius = 1.5;
    let (profile, latitude) =
        elliptic_arc([0.0; 3], [radius, 0.0, 0.0], [0.0, 0.0, radius], -1.0, 1.4).expect("arc");
    let (surface, longitude) =
        revolved(&profile, [0.0; 3], [0.0, 0.0, 1.0], -0.5, 5.0).expect("surface");
    for (u, v) in [
        (-0.5, -1.0),
        (0.0, 0.0),
        (2.0, 0.7),
        (4.4, 1.4),
        (5.0, -0.3),
    ] {
        let point =
            surface_point(&surface, [longitude.apply(u), latitude.apply(v)]).expect("point");
        let expected = [
            radius * v.cos() * u.cos(),
            radius * v.cos() * u.sin(),
            radius * v.sin(),
        ];
        for axis in 0..3 {
            assert!((point[axis] - expected[axis]).abs() < EXACT, "{u} {v}");
        }
    }
}

#[test]
fn a_traced_curve_is_within_its_tolerance() {
    let tolerance = 1e-9;
    let image = |t: f64| Some([t.cos(), 0.5 * t.sin()]);
    let curve = traced(&image, 0.0, 3.0, TraceTolerance::in_parameters(tolerance)).expect("trace");
    assert_eq!(curve.order, 4);
    assert_eq!(curve.points.first(), image(0.0).as_ref());
    assert_eq!(curve.points.last(), image(3.0).as_ref());
    let domain = [curve.knots[3], curve.knots[curve.points.len()]];
    for step in 0..=200 {
        let s = domain[0] + (domain[1] - domain[0]) * f64::from(step) / 200.0;
        let point = evaluate(&curve, s).expect("point");
        let exact = image(s).expect("image");
        let deviation = (exact[0] - point[0]).hypot(exact[1] - point[1]);
        assert!(deviation < 1e-7, "{s} {deviation}");
    }
}

#[test]
fn a_point_projects_to_its_surface_parameters() {
    let (profile, _) =
        elliptic_arc([0.0; 3], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0], -1.2, 1.2).expect("arc");
    let (surface, _) = revolved(&profile, [0.0; 3], [0.0, 0.0, 1.0], 0.0, 3.0).expect("surface");
    let target = [0.7, 0.4];
    let point = surface_point(&surface, target).expect("point");
    let found = project(&surface, point, [0.5, 0.2]).expect("projection");
    let reached = surface_point(&surface, found).expect("point");
    for axis in 0..3 {
        assert!((reached[axis] - point[axis]).abs() < 1e-10);
    }
}

#[test]
fn record_parameters_give_back_the_point_for_either_sign_of_a_radius() {
    let half_angle = std::f64::consts::FRAC_PI_4;
    let target = [0.7, 0.4];
    for (kind, params, uv) in [
        (SurfaceKind::Cone, vec![1.0, half_angle], target),
        (SurfaceKind::Cone, vec![1.0, half_angle], [0.7, -3.0]),
        (SurfaceKind::Cylinder, vec![-2.0], target),
        (SurfaceKind::Sphere, vec![-2.0], target),
        (SurfaceKind::Torus, vec![5.0, -2.0], target),
    ] {
        let surface = about_z(kind, params.clone());
        let [u, v] = uv;
        let (sin_u, cos_u) = u.portable_sin_cos();
        let (radius, height) = match kind {
            SurfaceKind::Cone => (params[0] + v * params[1].portable_tan(), v),
            SurfaceKind::Cylinder => (params[0], v),
            SurfaceKind::Sphere => (params[0] * v.portable_cos(), params[0] * v.portable_sin()),
            _ => (
                params[0] + params[1] * v.portable_cos(),
                params[1] * v.portable_sin(),
            ),
        };
        let point = [radius * cos_u, radius * sin_u, height];
        let found = inverse(&surface, point, uv).expect("a point off the axis");
        for axis in 0..2 {
            assert!((found[axis] - uv[axis]).abs() < 1e-12, "{kind:?} {found:?}");
        }
    }
}

#[test]
fn a_cube_converts_with_exact_planar_trims() {
    let cube = crate::brep::primitive::cube(2.0);
    let converted = nurbs_only(&cube).expect("convert");
    assert!(converted.trimmed);
    let brep = converted.brep;
    assert_eq!(brep.nurbs_surfaces.len(), cube.faces.len());
    assert_eq!(brep.nurbs_curves.len(), cube.edges.len());
    assert!(brep.analytic_surfaces.is_empty() && brep.analytic_curves.is_empty());
    for (index, edge) in brep.edges.iter().enumerate() {
        assert_eq!(edge.curve, Some((Catalog::Nurbs, index)));
        let curve = &brep.nurbs_curves[index];
        let start = evaluate(curve, edge.range[0]).expect("start");
        let end = evaluate(curve, edge.range[1]).expect("end");
        assert_eq!(start, brep.vertices[edge.vertices[0]]);
        assert_eq!(end, brep.vertices[edge.vertices[1]]);
    }
    for (index, oriented) in brep.oriented_edges.iter().enumerate() {
        assert_eq!(oriented.pcurve, Some((Catalog::Nurbs, index)));
        let face = brep
            .faces
            .iter()
            .position(|face| {
                face.loops
                    .iter()
                    .any(|loop_| brep.loops[*loop_].oriented_edges.contains(&index))
            })
            .expect("face");
        let pcurve: &NurbsCurveRecord<2> = &brep.nurbs_pcurves[index];
        let edge = &brep.edges[oriented.edge];
        let end = if oriented.orientation {
            edge.vertices[1]
        } else {
            edge.vertices[0]
        };
        let last = *pcurve.points.last().expect("point");
        let point = surface_point(&brep.nurbs_surfaces[face], last).expect("point");
        for (value, expected) in point.iter().zip(brep.vertices[end]) {
            assert!((value - expected).abs() < EXACT);
        }
    }
    assert_eq!(ParamMap::Identity.apply(1.25), 1.25);
}

/// A bilinear patch whose `v = 1` side collapses to an apex, bounded by
/// three line edges and an edge with no curve at the apex whose pcurve is
/// `apex_pcurve`.
fn apex_patch(apex_pcurve: Option<[[f64; 2]; 2]>) -> Brep {
    let [origin, corner, apex] = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.5, 1.0, 0.0]];
    let line = |points: Vec<[f64; 3]>| NurbsCurveRecord {
        order: 2,
        points,
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    let pcurve = |points: Vec<[f64; 2]>| NurbsCurveRecord {
        order: 2,
        points,
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    let edge = |vertices: [usize; 2], curve: Option<usize>| EdgeRecord {
        vertices,
        curve: curve.map(|curve| (Catalog::Nurbs, curve)),
        range: if curve.is_some() {
            [0.0, 1.0]
        } else {
            [0.0, 0.0]
        },
        same_sense: true,
        tolerance: None,
    };
    let mut nurbs_pcurves = vec![
        pcurve(vec![[0.0, 0.0], [1.0, 0.0]]),
        pcurve(vec![[1.0, 0.0], [1.0, 1.0]]),
        pcurve(vec![[0.0, 1.0], [0.0, 0.0]]),
    ];
    let apex_use = apex_pcurve.map(|points| {
        nurbs_pcurves.push(pcurve(points.to_vec()));
        (Catalog::Nurbs, nurbs_pcurves.len() - 1)
    });
    let oriented = |edge: usize, pcurve: Option<usize>| OrientedEdgeRecord {
        edge,
        orientation: true,
        pcurve: pcurve.map(|pcurve| (Catalog::Nurbs, pcurve)),
    };
    Brep {
        vertices: vec![origin, corner, apex],
        edges: vec![
            edge([0, 1], Some(0)),
            edge([1, 2], Some(1)),
            edge([2, 2], None),
            edge([2, 0], Some(2)),
        ],
        oriented_edges: vec![
            oriented(0, Some(0)),
            oriented(1, Some(1)),
            OrientedEdgeRecord {
                edge: 2,
                orientation: true,
                pcurve: apex_use,
            },
            oriented(3, Some(2)),
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2, 3],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Nurbs, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        nurbs_surfaces: vec![NurbsSurfaceRecord {
            u_order: 2,
            v_order: 2,
            u_count: 2,
            v_count: 2,
            u_form: Form::Open,
            v_form: Form::Open,
            points: vec![origin, apex, corner, apex],
            weights: vec![1.0; 4],
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
        }],
        nurbs_curves: vec![
            line(vec![origin, corner]),
            line(vec![corner, apex]),
            line(vec![apex, origin]),
        ],
        nurbs_pcurves,
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    }
}

#[test]
fn an_edge_with_no_curve_whose_pcurve_stays_at_its_vertex_is_degenerate() {
    let converted = nurbs_only(&apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]))).expect("convert");
    let edge = &converted.brep.edges[2];
    assert_eq!(edge.vertices, [2, 2]);
    assert_eq!(edge.curve, Some((Catalog::Nurbs, 2)));
    assert_eq!(edge.range, [0.0, 1.0]);
    assert_eq!(
        converted.brep.nurbs_curves[2].points,
        vec![[0.5, 1.0, 0.0], [0.5, 1.0, 0.0]]
    );
    assert!(converted.trimmed);
}

#[test]
fn an_edge_with_no_curve_whose_pcurve_leaves_its_vertex_is_refused() {
    assert_no_curve(&apex_patch(Some([[1.0, 0.5], [0.0, 0.5]])));
}

#[test]
fn an_edge_with_no_curve_and_no_pcurve_is_refused() {
    assert_no_curve(&apex_patch(None));
}

#[test]
fn an_edge_with_no_curve_between_two_vertices_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    brep.edges[2].vertices = [1, 2];
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_whose_pcurve_leaves_its_side_between_samples_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    let last = brep.nurbs_pcurves.len() - 1;
    brep.nurbs_pcurves[last] = NurbsCurveRecord {
        order: 2,
        points: vec![[1.0, 1.0], [0.97, 0.5], [0.94, 1.0], [0.0, 1.0]],
        weights: vec![1.0; 4],
        knots: vec![0.0, 0.0, 0.01, 0.02, 1.0, 1.0],
        form: Form::Open,
    };
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_on_a_side_that_does_not_collapse_is_refused() {
    let mut brep = apex_patch(Some([[0.5, 0.0], [0.5, 0.0]]));
    brep.vertices[2] = [0.5, 0.0, 0.0];
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_and_no_oriented_edge_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    brep.oriented_edges[2].edge = 0;
    brep.loops[0].oriented_edges = vec![0, 1, 3];
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_whose_oriented_edge_is_in_no_loop_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    brep.loops[0].oriented_edges = vec![0, 1, 3];
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_and_one_use_that_leaves_its_vertex_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    brep.nurbs_pcurves.push(NurbsCurveRecord {
        order: 2,
        points: vec![[1.0, 0.5], [0.0, 0.5]],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    });
    brep.oriented_edges.push(OrientedEdgeRecord {
        edge: 2,
        orientation: true,
        pcurve: Some((Catalog::Nurbs, brep.nurbs_pcurves.len() - 1)),
    });
    brep.loops[0].oriented_edges.push(4);
    assert_no_curve(&brep);
}

#[test]
fn an_edge_with_no_curve_in_a_brep_with_no_trim_curves_is_refused() {
    let mut brep = apex_patch(Some([[1.0, 1.0], [0.0, 1.0]]));
    brep.oriented_edges[0].pcurve = None;
    let refused = nurbs_only(&brep);
    assert_eq!(
        refused.err().as_deref(),
        Some("oriented edge 0 of edge 0 has no trim curve, so the degenerate edge 2 has no pole")
    );
}

/// A line pcurve between two record-parameter points.
pub(super) fn line_pcurve(from: [f64; 2], to: [f64; 2]) -> NurbsCurveRecord<2> {
    NurbsCurveRecord {
        order: 2,
        points: vec![from, to],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    }
}

/// A surface of `kind` about +Z through the origin.
pub(super) fn about_z(kind: SurfaceKind, params: Vec<f64>) -> AnalyticSurface {
    AnalyticSurface {
        kind,
        frame: Frame {
            position: [0.0; 3],
            axis: [0.0, 0.0, 1.0],
            ref_direction: [1.0, 0.0, 0.0],
        },
        params,
        profile: None,
    }
}

/// A cone about +Z through the origin, of radius 1 at `v = 0` and half
/// angle 45 degrees: its apex is at `v = -1`, the point `(0, 0, -1)`.
pub(super) fn unit_cone() -> AnalyticSurface {
    about_z(SurfaceKind::Cone, vec![1.0, std::f64::consts::FRAC_PI_4])
}

/// A cylinder of radius 1 about +Z.
pub(super) fn unit_cylinder() -> AnalyticSurface {
    about_z(SurfaceKind::Cylinder, vec![1.0])
}

/// A sphere of radius 2 about the origin with its poles on Z.
pub(super) fn sphere_of_two() -> AnalyticSurface {
    about_z(SurfaceKind::Sphere, vec![2.0])
}

/// The full circle of `radius` about +Z at `height`.
pub(super) fn ring(radius: f64, height: f64) -> NurbsCurveRecord<3> {
    elliptic_arc(
        [0.0, 0.0, height],
        [radius, 0.0, 0.0],
        [0.0, radius, 0.0],
        0.0,
        std::f64::consts::TAU,
    )
    .expect("arc")
    .0
}

/// An edge along NURBS curve `curve`.
pub(super) fn edge(vertices: [usize; 2], curve: usize, range: [f64; 2]) -> EdgeRecord {
    EdgeRecord {
        vertices,
        curve: Some((Catalog::Nurbs, curve)),
        range,
        same_sense: true,
        tolerance: None,
    }
}

/// A use of `edge` with NURBS pcurve `pcurve`.
pub(super) fn edge_use(edge: usize, orientation: bool, pcurve: usize) -> OrientedEdgeRecord {
    OrientedEdgeRecord {
        edge,
        orientation,
        pcurve: Some((Catalog::Nurbs, pcurve)),
    }
}

/// A loop of the oriented edges `uses`.
pub(super) fn loop_of(uses: Vec<usize>) -> LoopRecord {
    LoopRecord {
        oriented_edges: uses,
        vertex: None,
        poles: Vec::new(),
    }
}

/// An open shell of one forward face on the analytic `surface`, bounded by
/// `loops`.
pub(super) fn open_face(surface: AnalyticSurface, loops: Vec<LoopRecord>) -> Brep {
    Brep {
        faces: vec![FaceRecord {
            loops: (0..loops.len()).collect(),
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        loops,
        analytic_surfaces: vec![surface],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    }
}

/// One edge of a loop: its curve, its range, the record pcurve in the
/// direction of the oriented edge, and the orientation.
pub(super) struct Piece {
    pub(super) curve: NurbsCurveRecord<3>,
    pub(super) range: [f64; 2],
    pub(super) pcurve: NurbsCurveRecord<2>,
    pub(super) orientation: bool,
}

/// One face on analytic surface 0 with the given loops of pieces, as a B-rep
/// that is also its own converted form.
pub(super) fn pieces_face(same_sense: bool, loops: Vec<Vec<Piece>>) -> Brep {
    let mut brep = Brep {
        faces: vec![FaceRecord {
            loops: (0..loops.len()).collect(),
            surface: (Catalog::Analytic, 0),
            same_sense,
            id: 0,
        }],
        ..Brep::default()
    };
    for pieces in loops {
        let mut uses = Vec::new();
        for piece in pieces {
            let index = brep.edges.len();
            brep.edges.push(edge([0, 0], index, piece.range));
            brep.nurbs_curves.push(piece.curve);
            brep.nurbs_pcurves.push(piece.pcurve);
            brep.oriented_edges
                .push(edge_use(index, piece.orientation, index));
            uses.push(index);
        }
        brep.loops.push(loop_of(uses));
    }
    brep
}

/// Every pcurve control point lies within `domain` on `axis`, to `fit`.
#[track_caller]
pub(super) fn assert_pcurves_within(brep: &Brep, axis: usize, domain: [f64; 2], fit: f64) {
    for pcurve in &brep.nurbs_pcurves {
        for point in &pcurve.points {
            assert!(
                point[axis] >= domain[0] - fit && point[axis] <= domain[1] + fit,
                "{point:?} {domain:?}"
            );
        }
    }
}

#[track_caller]
fn assert_no_curve(brep: &Brep) {
    let refused = nurbs_only(brep);
    assert_eq!(refused.err().as_deref(), Some("edge 2 has no curve"));
}

#[test]
fn a_pcurve_at_the_apex_of_a_cone_stays_at_the_apex() {
    let tau = std::f64::consts::TAU;
    let apex = line_pcurve([tau, -1.0], [0.0, -1.0]);
    assert!(on_pole_circle(&unit_cone(), &apex, [0.0, 0.0, -1.0], 1e-9));
    let below = line_pcurve([tau, -0.5], [0.0, -0.5]);
    assert!(!on_pole_circle(
        &unit_cone(),
        &below,
        [0.0, 0.0, -1.0],
        1e-9
    ));
    let slanted = line_pcurve([tau, -1.0], [0.0, -0.9]);
    assert!(!on_pole_circle(
        &unit_cone(),
        &slanted,
        [0.0, 0.0, -1.0],
        1e-9
    ));
    assert!(!on_pole_circle(&unit_cone(), &apex, [0.0, 0.0, -0.9], 1e-9));
}

#[test]
fn a_pcurve_at_the_pole_of_a_sphere_stays_at_the_pole() {
    let (tau, quarter) = (std::f64::consts::TAU, std::f64::consts::FRAC_PI_2);
    let pole = line_pcurve([0.0, quarter], [tau, quarter]);
    assert!(on_pole_circle(
        &sphere_of_two(),
        &pole,
        [0.0, 0.0, 2.0],
        1e-9
    ));
    let south = line_pcurve([0.0, -quarter], [tau, -quarter]);
    assert!(on_pole_circle(
        &sphere_of_two(),
        &south,
        [0.0, 0.0, -2.0],
        1e-9
    ));
    let latitude = line_pcurve([0.0, 1.5], [tau, 1.5]);
    assert!(!on_pole_circle(
        &sphere_of_two(),
        &latitude,
        [0.0, 0.0, 2.0],
        1e-9
    ));
}

#[test]
fn a_record_pcurve_with_a_stray_end_point_keeps_its_projection_on_one_branch() {
    let pi = std::f64::consts::PI;
    let on_sphere = |u: f64, v: f64| {
        [
            2.0 * v.cos() * u.cos(),
            2.0 * v.cos() * u.sin(),
            2.0 * v.sin(),
        ]
    };
    let edge = NurbsCurveRecord {
        order: 2,
        points: vec![on_sphere(-0.5, 0.3), on_sphere(0.5, 0.3)],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    // The first point is the antipode of the edge's start: half a turn
    // round and the latitude negated.
    let guide = NurbsCurveRecord {
        order: 2,
        points: vec![[pi - 0.5, -0.3], [-0.5, 0.3], [0.5, 0.3]],
        weights: vec![1.0; 3],
        knots: vec![0.0, 0.0, 1e-3, 1.0, 1.0],
        form: Form::Open,
    };
    let identity = [ParamMap::Identity, ParamMap::Identity];
    let pcurve = projected_pcurve(
        &sphere_of_two(),
        &guide,
        &edge,
        [0.0, 1.0],
        true,
        &identity,
        TraceTolerance::in_parameters(1e-9),
    )
    .expect("pcurve");
    for point in &pcurve.points {
        assert!((-0.5 - 1e-6..=0.5 + 1e-6).contains(&point[0]), "{point:?}");
    }
    let start = evaluate(&pcurve, 0.0).expect("start");
    assert!((start[0] + 0.5).abs() < 1e-9, "{start:?}");
}

#[test]
fn the_pcurves_of_a_loop_whose_record_pcurves_sit_a_turn_apart_join() {
    let tau = std::f64::consts::TAU;
    let on_sphere = |u: f64, v: f64| {
        [
            2.0 * v.cos() * u.cos(),
            2.0 * v.cos() * u.sin(),
            2.0 * v.sin(),
        ]
    };
    let vertices = vec![
        on_sphere(-0.5, 0.3),
        on_sphere(0.5, 0.3),
        on_sphere(0.0, -0.3),
    ];
    let line = |from: usize, to: usize| NurbsCurveRecord {
        order: 2,
        points: vec![vertices[from], vertices[to]],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    let edge = |from: usize, to: usize, curve: usize| EdgeRecord {
        vertices: [from, to],
        curve: Some((Catalog::Nurbs, curve)),
        range: [0.0, 1.0],
        same_sense: true,
        tolerance: None,
    };
    let oriented = |edge: usize| OrientedEdgeRecord {
        edge,
        orientation: true,
        pcurve: Some((Catalog::Nurbs, edge)),
    };
    // The third record pcurve lies one turn round from the other two.
    let brep = Brep {
        nurbs_curves: vec![line(0, 1), line(1, 2), line(2, 0)],
        edges: vec![edge(0, 1, 0), edge(1, 2, 1), edge(2, 0, 2)],
        vertices,
        oriented_edges: vec![oriented(0), oriented(1), oriented(2)],
        nurbs_pcurves: vec![
            line_pcurve([-0.5, 0.3], [0.5, 0.3]),
            line_pcurve([0.5, 0.3], [0.0, -0.3]),
            line_pcurve([tau, -0.3], [tau - 0.5, 0.3]),
        ],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1, 2],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Analytic, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        analytic_surfaces: vec![sphere_of_two()],
        tolerance: 1e-7,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    let out = converted.brep;
    let knots = &out.nurbs_surfaces[0].u_knots;
    let width = knots.last().expect("knot") - knots.first().expect("knot");
    assert!(width < 1.1, "the surface spans {width} in U");
    for (before, after) in [(0, 1), (1, 2), (2, 0)] {
        let end = *out.nurbs_pcurves[before].points.last().expect("point");
        let start = out.nurbs_pcurves[after].points[0];
        assert!(
            (end[0] - start[0]).abs() < 1e-6 && (end[1] - start[1]).abs() < 1e-6,
            "pcurve {before} ends at {end:?}, pcurve {after} starts at {start:?}"
        );
    }
}

/// The parameters of the patch run ten million times as fast as its points,
/// so a deviation that is small in the parameters is not small on it.
#[test]
fn a_projected_pcurve_follows_its_edge_on_a_patch_with_a_small_domain() {
    let size = 1e-6;
    let radius = 5.0;
    let quarter = std::f64::consts::FRAC_PI_2;
    let patch = NurbsSurfaceRecord {
        u_order: 2,
        v_order: 2,
        u_count: 2,
        v_count: 2,
        u_knots: vec![0.0, 0.0, size, size],
        v_knots: vec![0.0, 0.0, size, size],
        points: vec![
            [0.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [10.0, 0.0, 0.0],
            [10.0, 10.0, 0.0],
        ],
        weights: vec![1.0; 4],
        u_form: Form::Open,
        v_form: Form::Open,
    };
    let (arc, _) = elliptic_arc(
        [0.0; 3],
        [radius, 0.0, 0.0],
        [0.0, radius, 0.0],
        0.0,
        quarter,
    )
    .expect("an arc");
    let vertices = vec![[radius, 0.0, 0.0], [0.0, radius, 0.0]];
    let chord = NurbsCurveRecord {
        order: 2,
        points: vec![vertices[1], vertices[0]],
        weights: vec![1.0, 1.0],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    let edge = |index: usize, end: f64| EdgeRecord {
        vertices: [index, 1 - index],
        curve: Some((Catalog::Nurbs, index)),
        range: [0.0, end],
        same_sense: true,
        tolerance: None,
    };
    let oriented = |edge: usize| OrientedEdgeRecord {
        edge,
        orientation: true,
        pcurve: Some((Catalog::Nurbs, edge)),
    };
    let ends = [[0.5 * size, 0.0], [0.0, 0.5 * size]];
    let brep = Brep {
        nurbs_curves: vec![arc, chord],
        edges: vec![edge(0, quarter), edge(1, 1.0)],
        vertices,
        oriented_edges: vec![oriented(0), oriented(1)],
        nurbs_pcurves: vec![line_pcurve(ends[0], ends[1]), line_pcurve(ends[1], ends[0])],
        loops: vec![LoopRecord {
            oriented_edges: vec![0, 1],
            vertex: None,
            poles: Vec::new(),
        }],
        faces: vec![FaceRecord {
            loops: vec![0],
            surface: (Catalog::Nurbs, 0),
            same_sense: true,
            id: 0,
        }],
        shells: vec![ShellRecord {
            faces: vec![0],
            closed: false,
        }],
        nurbs_surfaces: vec![patch.clone()],
        tolerance: 1e-6,
        angle_scale: 1.0,
        valid: true,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("convert");
    assert!(converted.trimmed);
    let pcurve = &converted.brep.nurbs_pcurves[0];
    let low = pcurve.knots[pcurve.order - 1];
    let high = pcurve.knots[pcurve.points.len()];
    for step in 0..=256 {
        let t = low + (high - low) * f64::from(step) / 256.0;
        let uv = evaluate(pcurve, t).expect("pcurve point");
        let [x, y, _] = surface_point(&patch, uv).expect("surface point");
        let off = (x.portable_hypot(y) - radius).abs();
        assert!(off <= 2.0 * brep.tolerance, "{t}: {off}");
    }
}

#[test]
fn a_guide_a_period_outside_a_periodic_surface_projects_inside_its_domain() {
    let profile = NurbsCurveRecord {
        order: 2,
        points: vec![[1.0, 0.0, 0.0], [1.0, 0.0, 1.0]],
        weights: vec![1.0; 2],
        knots: vec![0.0, 0.0, 1.0, 1.0],
        form: Form::Open,
    };
    let (mut surface, _) = revolved(
        &profile,
        [0.0; 3],
        [0.0, 0.0, 1.0],
        0.0,
        std::f64::consts::TAU,
    )
    .expect("surface");
    surface.u_form = Form::Periodic;
    let domain = surface_domain(&surface).expect("domain");
    let period = domain[0][1] - domain[0][0];
    let (start, end) = (std::f64::consts::TAU - 0.5, std::f64::consts::TAU - 0.3);
    let (edge, _) = elliptic_arc(
        [0.0, 0.0, 0.5],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        start,
        end,
    )
    .expect("arc");
    let range = [edge.knots[edge.order - 1], edge.knots[edge.points.len()]];
    let ends = [range[0], range[1]].map(|t| {
        let point = evaluate(&edge, t).expect("edge point");
        let near = [domain[0][1], 0.5];
        let [u, v] = project(&surface, point, near).expect("projection");
        [u - period, v]
    });
    let guide = line_pcurve(ends[0], ends[1]);
    let tolerance = TraceTolerance::in_parameters(1e-9);
    let pcurve = projected_nurbs_pcurve(&surface, &guide, &edge, range, true, tolerance)
        .expect("projected pcurve");
    for point in &pcurve.points {
        assert!(
            (domain[0][0]..=domain[0][1]).contains(&point[0]),
            "{point:?} leaves {domain:?}"
        );
    }
    let low = pcurve.knots[pcurve.order - 1];
    let high = pcurve.knots[pcurve.points.len()];
    for step in 0..=64 {
        let s = low + (high - low) * f64::from(step) / 64.0;
        let uv = evaluate(&pcurve, s).expect("pcurve point");
        let on = surface_point(&surface, uv).expect("surface point");
        let angle = on[1].atan2(on[0]).rem_euclid(std::f64::consts::TAU);
        assert!((on[2] - 0.5).abs() < 1e-6, "{on:?}");
        assert!(
            (start - 1e-6..=end + 1e-6).contains(&angle),
            "{angle} outside the edge"
        );
    }
}

#[test]
fn project_recovers_from_singular_boundary_partial() {
    // Quadratic surface S(u, v) = (u, v^2, 0): repeated v-pole at v = 0 makes
    // the exact analytical v-partial vanish at v = 0 (determinant == 0), while
    // the secant fallback steps off the boundary and converges to the target.
    let surface = NurbsSurfaceRecord {
        u_order: 2,
        v_order: 3,
        u_count: 2,
        v_count: 3,
        u_knots: vec![0.0, 0.0, 1.0, 1.0],
        v_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        points: vec![
            [0.0, 0.0, 0.0],
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ],
        weights: vec![1.0; 6],
        u_form: Form::Open,
        v_form: Form::Open,
    };
    let target = [0.5, 0.25, 0.0];
    let uv = project(&surface, target, [0.5, 0.0]).expect("secant fallback recovers from pole");
    let got = surface_point(&surface, uv).expect("surface point");
    let err = super::sub(got, target);
    assert!(super::dot(err, err).sqrt() < 1e-9, "got {got:?}, uv={uv:?}");
}

/// The grid names the vertex that a scan of the arena in order names first,
/// also across cell borders, at a distance of the whole tolerance, and for
/// coordinates that no cell holds.
#[test]
fn a_vertex_grid_finds_the_first_vertex_of_a_scan() {
    for tolerance in [0.5, 1e-6, 0.0] {
        let steps = [-2.0, -1.0, -0.5, -0.0, 0.0, 0.5, 1.0, 2.0, 3.0];
        let mut points = Vec::new();
        for x in steps {
            for y in steps {
                points.push([x * tolerance, y * tolerance, -x * tolerance]);
            }
        }
        points.push([1e300, 0.0, 0.0]);
        points.push([f64::INFINITY, 0.0, 0.0]);
        points.extend(points.clone());
        let mut grid = VertexGrid::new(tolerance);
        let mut vertices: Vec<[f64; 3]> = Vec::new();
        for point in points {
            let scanned = vertices.iter().position(|known| {
                (0..3)
                    .map(|axis| (known[axis] - point[axis]).powi(2))
                    .sum::<f64>()
                    .sqrt()
                    <= tolerance
            });
            assert_eq!(grid.first_near(&vertices, point), scanned, "{point:?}");
            vertices.push(point);
        }
    }
}

/// The two arcs share a control polygon and part by 1.25 at their middles.
#[test]
fn two_sides_with_one_polygon_and_other_weights_are_not_one_seam() {
    let side = |weights: [f64; 3]| NurbsCurveRecord {
        order: 3,
        points: vec![[0.0, 0.0, 0.0], [5.0, 5.0, 0.0], [10.0, 0.0, 0.0]],
        weights: weights.to_vec(),
        knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        form: Form::Open,
    };
    let plain = side([1.0; 3]);
    assert!(plain.same_side(&side([2.0; 3]), 1.0e-6));
    assert!(!plain.same_side(&side([1.0, 3.0, 1.0]), 1.0e-6));
}
