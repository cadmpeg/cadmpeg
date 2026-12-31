// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};

use super::{exact_range, instances, same_surface, samples, traces, Carriers};
use crate::brep::convert::nurbs_only;
use crate::brep::primitive::cube;
use crate::brep::solid::{decode, Packed};
use crate::brep::{
    AnalyticCurve, AnalyticSurface, Brep, Catalog, CurveKind, EdgeRecord, FaceRecord, Form, Frame,
    NurbsCurveRecord, OrientedEdgeRecord, ShellRecord, SolidRecord, SurfaceKind,
};

const TOLERANCE: f64 = 1e-9;

fn frame() -> Frame {
    Frame {
        position: [1.0, 2.0, 3.0],
        axis: [0.0, 0.6, 0.8],
        ref_direction: [1.0, 0.0, 0.0],
    }
}

fn curve(kind: CurveKind, params: &[f64]) -> AnalyticCurve {
    AnalyticCurve {
        kind,
        frame: frame(),
        params: params.to_vec(),
    }
}

/// The NURBS form of `range` of `curve`, with its edge.
fn arc(curve: &AnalyticCurve, range: [f64; 2]) -> (NurbsCurveRecord<3>, EdgeRecord) {
    let edge = EdgeRecord {
        vertices: [0, 1],
        curve: Some((Catalog::Analytic, 0)),
        range,
        same_sense: true,
        tolerance: None,
    };
    let brep = Brep {
        vertices: vec![[0.0; 3]; 2],
        edges: vec![edge],
        analytic_curves: vec![curve.clone()],
        angle_scale: 1.0,
        ..Brep::default()
    };
    let converted = nurbs_only(&brep).expect("NURBS form").brep;
    (
        converted.nurbs_curves[0].clone(),
        converted.edges[0].clone(),
    )
}

fn assert_near(read: [f64; 2], expected: [f64; 2]) {
    for (read, expected) in read.iter().zip(expected) {
        assert!((read - expected).abs() < 1e-9, "{read} {expected}");
    }
}

#[test]
fn each_conic_keeps_its_range() {
    for (kind, params, range) in [
        (CurveKind::Line, &[][..], [-2.0, 5.0]),
        (CurveKind::Circle, &[2.0], [0.5, 4.0]),
        (CurveKind::Circle, &[2.0], [0.0, TAU]),
        (CurveKind::Ellipse, &[3.0, 1.0], [5.0, 8.0]),
        (CurveKind::Parabola, &[0.5], [-1.0, 2.0]),
        (CurveKind::Hyperbola, &[2.0, 1.0], [-1.0, 0.5]),
    ] {
        let exact = curve(kind, params);
        let (nurbs, edge) = arc(&exact, range);
        let read = exact_range(&exact, &nurbs, &edge, TOLERANCE);
        assert_eq!(read, Some(edge.range), "{kind:?}");
        assert_near(edge.range, range);
    }
}

#[test]
fn a_range_that_is_not_the_exact_one_is_measured() {
    let exact = curve(CurveKind::Circle, &[2.0]);
    let (mut nurbs, mut edge) = arc(&exact, [0.5, 2.0]);
    nurbs.knots = nurbs.knots.iter().map(|knot| (knot - 0.5) / 1.5).collect();
    edge.range = [0.0, 1.0];
    let read = exact_range(&exact, &nurbs, &edge, TOLERANCE).expect("range");
    assert_near(read, [0.5, 2.0]);
}

#[test]
fn a_curve_that_runs_the_other_way_or_is_away_does_not_agree() {
    let exact = curve(CurveKind::Circle, &[2.0]);
    let (nurbs, edge) = arc(&exact, [0.5, 2.0]);
    let mut turned = exact.clone();
    turned.frame.axis = turned.frame.axis.map(|value| -value);
    assert_eq!(exact_range(&turned, &nurbs, &edge, TOLERANCE), None);
    let wide = curve(CurveKind::Circle, &[2.001]);
    assert_eq!(exact_range(&wide, &nurbs, &edge, TOLERANCE), None);
}

/// A bilinear patch or a surface of revolution about the axis of `frame()`
/// through the profile points `(radius, height)`, as one half turn.
fn half_turn(profile: &[([f64; 2], f64)], v_knots: Vec<f64>) -> crate::brep::NurbsSurfaceRecord {
    let frame = frame();
    let y = cadmpeg_ir::math::array::cross(frame.axis, frame.ref_direction);
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let ring = [
        ([1.0, 0.0], 1.0),
        ([1.0, 1.0], half),
        ([0.0, 1.0], 1.0),
        ([-1.0, 1.0], half),
        ([-1.0, 0.0], 1.0),
    ];
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (pole, weight) in ring {
        for ([radius, height], profile_weight) in profile {
            points.push(std::array::from_fn(|axis| {
                frame.position[axis]
                    + frame.ref_direction[axis] * pole[0] * radius
                    + y[axis] * pole[1] * radius
                    + frame.axis[axis] * height
            }));
            weights.push(weight * profile_weight);
        }
    }
    crate::brep::NurbsSurfaceRecord {
        u_order: 3,
        v_order: v_knots.len() - profile.len(),
        u_count: ring.len(),
        v_count: profile.len(),
        u_form: Form::Open,
        v_form: Form::Open,
        points,
        weights,
        u_knots: vec![0.0, 0.0, 0.0, FRAC_PI_2, FRAC_PI_2, PI, PI, PI],
        v_knots,
    }
}

#[test]
fn each_quadric_agrees_with_its_nurbs_form_on_one_side_only() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let line = || vec![0.0, 0.0, 1.0, 1.0];
    let arc = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    let slope = FRAC_PI_6.tan();
    for (kind, params, nurbs) in [
        (
            SurfaceKind::Cylinder,
            vec![2.0],
            half_turn(&[([2.0, -1.0], 1.0), ([2.0, 4.0], 1.0)], line()),
        ),
        (
            SurfaceKind::Cone,
            vec![2.0, FRAC_PI_6],
            half_turn(&[([2.0, 0.0], 1.0), ([2.0 + slope, 1.0], 1.0)], line()),
        ),
        (
            SurfaceKind::Sphere,
            vec![2.0],
            half_turn(
                &[([2.0, 0.0], 1.0), ([2.0, 2.0], half), ([0.0, 2.0], 1.0)],
                arc(),
            ),
        ),
        (
            SurfaceKind::Torus,
            vec![5.0, 2.0],
            half_turn(
                &[([7.0, 0.0], 1.0), ([7.0, 2.0], half), ([5.0, 2.0], 1.0)],
                arc(),
            ),
        ),
    ] {
        let exact = AnalyticSurface {
            kind,
            frame: frame(),
            params: params.clone(),
            profile: None,
        };
        assert_eq!(
            same_surface(&exact, &nurbs, TOLERANCE),
            Some(true),
            "{kind:?}"
        );
        let mut wide = exact.clone();
        wide.params[0] += 0.001;
        assert_eq!(
            same_surface(&wide, &nurbs, TOLERANCE),
            Some(false),
            "{kind:?}"
        );
        let mut inside_out = nurbs.clone();
        for row in inside_out.points.chunks_mut(nurbs.v_count) {
            row.reverse();
        }
        for row in inside_out.weights.chunks_mut(nurbs.v_count) {
            row.reverse();
        }
        assert_eq!(
            same_surface(&exact, &inside_out, TOLERANCE),
            Some(false),
            "{kind:?}"
        );
    }
}

/// The arrays of `brep` with its exact carriers.
fn packed(brep: &Brep) -> Packed {
    let converted = nurbs_only(brep).expect("convert");
    let mut packed = Packed::default();
    packed
        .push(&converted.brep, converted.trimmed)
        .expect("pack");
    packed.exact = Carriers {
        faces: (0..).zip(brep.analytic_surfaces.iter().cloned()).collect(),
        edges: (0..).zip(brep.analytic_curves.iter().cloned()).collect(),
        unread: 0,
    };
    packed
}

#[test]
fn a_cube_reads_with_its_planes_and_lines() {
    let brep = cube(2.0);
    let stated: Vec<(&str, usize)> = instances(&brep, &nurbs_only(&brep).expect("convert").brep)
        .iter()
        .map(|instance| (instance.name, instance.elements.len()))
        .collect();
    assert_eq!(stated, [("lines", 12), ("planes", 6)]);
    let decoded = decode(&packed(&brep)).expect("decode");
    let read = &decoded.breps[0];
    assert_eq!(decoded.carriers, 0);
    for (face, stated) in read.faces.iter().zip(&brep.faces) {
        let (Catalog::Analytic, surface) = face.surface else {
            panic!("an exact surface");
        };
        assert_eq!(
            read.analytic_surfaces[surface],
            brep.analytic_surfaces[stated.surface.1]
        );
    }
    assert!(read
        .edges
        .iter()
        .all(|edge| matches!(edge.curve, Some((Catalog::Analytic, _)))));
    assert!(read
        .oriented_edges
        .iter()
        .all(|oriented| oriented.pcurve.is_some()));
}

#[test]
fn a_carrier_that_does_not_agree_leaves_the_nurbs_form() {
    let mut packed = packed(&cube(2.0));
    let plane = packed.exact.faces.get_mut(&3).expect("plane");
    plane.frame.position = plane.frame.position.map(|value| value * 2.0 + 0.1);
    let decoded = decode(&packed).expect("decode");
    assert_eq!(decoded.carriers, 1);
    assert_eq!(decoded.breps[0].faces[3].surface.0, Catalog::Nurbs);
    assert_eq!(decoded.breps[0].faces[2].surface.0, Catalog::Analytic);
}

#[test]
fn a_pcurve_with_the_parameters_of_the_exact_surface_stays() {
    for (from, kept) in [([0.0, 0.5], true), ([0.1, 0.5], false)] {
        let exact = AnalyticSurface {
            kind: SurfaceKind::Cylinder,
            frame: frame(),
            params: vec![2.0],
            profile: None,
        };
        let mut ring = curve(CurveKind::Circle, &[2.0]);
        ring.frame.position =
            std::array::from_fn(|axis| ring.frame.position[axis] + 0.5 * ring.frame.axis[axis]);
        let mut brep = Brep {
            edges: vec![arc(&ring, [0.0, 2.0]).1],
            analytic_curves: vec![ring],
            oriented_edges: vec![OrientedEdgeRecord {
                edge: 0,
                orientation: true,
                pcurve: Some((Catalog::Nurbs, 0)),
            }],
            nurbs_pcurves: vec![NurbsCurveRecord {
                order: 2,
                points: vec![from, [2.0, 0.5]],
                weights: vec![1.0; 2],
                knots: vec![0.0, 0.0, 2.0, 2.0],
                form: Form::Open,
            }],
            tolerance: TOLERANCE,
            ..Brep::default()
        };
        brep.edges[0].curve = Some((Catalog::Analytic, 0));
        assert_eq!(traces(&brep, &exact, 0), Some(kept));
    }
}

#[test]
fn the_domain_edges_of_a_face_with_no_loop_have_exact_carriers() {
    for (kind, params, stated) in [
        (
            SurfaceKind::Sphere,
            vec![2.0],
            vec![("circles", 1), ("spheres", 1)],
        ),
        (
            SurfaceKind::Torus,
            vec![5.0, 2.0],
            vec![("circles", 2), ("tori", 1)],
        ),
    ] {
        let brep = Brep {
            faces: vec![FaceRecord {
                loops: Vec::new(),
                surface: (Catalog::Analytic, 0),
                same_sense: true,
                id: 0,
            }],
            shells: vec![ShellRecord {
                faces: vec![0],
                closed: true,
            }],
            solids: vec![SolidRecord {
                outer: 0,
                voids: Vec::new(),
            }],
            analytic_surfaces: vec![AnalyticSurface {
                kind,
                frame: frame(),
                params,
                profile: None,
            }],
            tolerance: TOLERANCE,
            angle_scale: 1.0,
            ..Brep::default()
        };
        let form = nurbs_only(&brep).expect("convert").brep;
        let carriers = instances(&brep, &form);
        let counts: Vec<(&str, usize)> = carriers
            .iter()
            .map(|instance| (instance.name, instance.elements.len()))
            .collect();
        assert_eq!(counts, stated);
        let circles = &carriers[0];
        for (at, edge) in circles.elements.iter().enumerate() {
            let edge = &form.edges[usize::try_from(*edge).expect("index")];
            let (_, nurbs) = edge.curve.expect("curve");
            let exact = AnalyticCurve {
                kind: CurveKind::Circle,
                frame: Frame {
                    position: circles.origin[at],
                    axis: circles.axis[at],
                    ref_direction: circles.reference[at],
                },
                params: vec![circles.radius[at]],
            };
            let range = exact_range(&exact, &form.nurbs_curves[nurbs], edge, TOLERANCE);
            let range = range.expect("the form lies on the circle");
            let turn = if kind == SurfaceKind::Sphere { PI } else { TAU };
            assert!((range[1] - range[0] - turn).abs() < 1e-9, "{range:?}");
        }
    }
}

#[test]
fn carriers_are_counted_refused_only_where_the_file_has_no_face_or_edge() {
    let brep = cube(2.0);
    let converted = nurbs_only(&brep).expect("convert");
    let mut packed = Packed::default();
    for _ in 0..2 {
        packed
            .push(&converted.brep, converted.trimmed)
            .expect("pack");
    }
    let planes = &brep.analytic_surfaces;
    let lines = &brep.analytic_curves;
    packed.exact = Carriers {
        faces: (0..).zip(planes.iter().chain(planes).cloned()).collect(),
        edges: (0..).zip(lines.iter().chain(lines).cloned()).collect(),
        unread: 0,
    };
    assert_eq!(decode(&packed).expect("decode").carriers, 0);
    packed.exact.faces.insert(12, planes[0].clone());
    assert_eq!(decode(&packed).expect("decode").carriers, 1);
}

#[test]
fn the_samples_of_a_span_wider_than_the_real_range_are_finite() {
    let range = [-1e308, 1e308];
    let found = samples(&range, range);
    assert!(found.iter().all(|t| t.is_finite()), "{found:?}");
    assert_eq!(found.first(), Some(&range[0]));
    assert_eq!(found.last(), Some(&range[1]));
}
