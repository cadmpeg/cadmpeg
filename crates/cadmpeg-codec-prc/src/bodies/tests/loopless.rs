// SPDX-License-Identifier: Apache-2.0
//! Faces that state no loop, and the parameters of the surfaces they are on.

use super::super::curves::carrier_range;
use super::super::lift::{lift, Lifted, Support};
use super::*;
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

/// Assembles `input`, in metres, and returns the arenas and the losses.
fn assemble_in_metres(input: BodyInput) -> (Topology, Vec<LossNote>) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    let mut topo = Topology::default();
    let mut losses = Vec::new();
    let build = BodyBuildContext {
        stream_index: 0,
        file_structure_index: 0,
        context_index: 0,
        body_index: 0,
        unit_mm: 1.0,
        context_scale: 1000.0,
        context_tolerance: Some(1.0e-9),
    };
    assemble(&decode, &build, input, &mut topo, &mut losses)
        .expect("lower ok")
        .expect("body minted");
    (topo, losses)
}

fn on_surface(surface: Surface) -> PlainGeomTables {
    PlainGeomTables {
        surfaces: vec![surface],
        ..PlainGeomTables::default()
    }
}

fn uv(low: [f64; 2], high: [f64; 2]) -> UvParameterization {
    UvParameterization {
        swap_uv: false,
        domain: Domain {
            min: low,
            max: high,
        },
        u_coeff_a: 1.0,
        v_coeff_a: 1.0,
        u_coeff_b: 0.0,
        v_coeff_b: 0.0,
    }
}

fn plane(domain: Domain, u_coeff_a: f64) -> Surface {
    Surface::Plane(SurfacePlane {
        content: Default::default(),
        transform: Transform3d::default(),
        domain,
        u_coeff_a,
        v_coeff_a: 1.0,
        u_coeff_b: 0.0,
        v_coeff_b: 0.0,
    })
}

fn cylinder(low: [f64; 2], high: [f64; 2]) -> Surface {
    Surface::Cylinder {
        content: Default::default(),
        transform: None,
        uv: uv(low, high),
        radius: 1.0,
    }
}

fn sphere(low: [f64; 2], high: [f64; 2]) -> Surface {
    Surface::Sphere {
        content: Default::default(),
        transform: None,
        uv: uv(low, high),
        radius: 1.0,
    }
}

fn torus(high: [f64; 2]) -> Surface {
    Surface::Torus {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], high),
        major_radius: 5.0,
        minor_radius: 1.0,
    }
}

fn position(topo: &Topology, vertex: &VertexId) -> [f64; 3] {
    let vertex = topo.vertices.iter().find(|v| v.id == *vertex).unwrap();
    let point = topo.points.iter().find(|p| p.id == vertex.point).unwrap();
    let p = point.position().get();
    [p.x, p.y, p.z]
}

/// The coedges of a loop with their edges, in loop order.
fn ring<'a>(topo: &'a Topology, boundary: &LoopBoundary) -> Vec<(&'a Coedge, &'a Edge)> {
    let LoopBoundary::Ring(ring) = boundary else {
        return Vec::new();
    };
    ring.coedges()
        .iter()
        .map(|id| {
            let coedge = topo.coedges.iter().find(|c| c.id == *id).unwrap();
            let edge = topo.edges.iter().find(|e| e.id == coedge.edge).unwrap();
            (coedge, edge)
        })
        .collect()
}

/// The height, radius and turning direction about `z` of every loop that is
/// one circle.
fn circles(topo: &Topology) -> Vec<[f64; 3]> {
    let mut found = Vec::new();
    for boundary in &topo.loops {
        let ring = ring(topo, &boundary.boundary);
        let [(coedge, edge)] = ring[..] else {
            continue;
        };
        let curve = topo
            .curves
            .iter()
            .find(|c| Some(&c.id) == edge.curve())
            .unwrap();
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
            panic!("a circle");
        };
        let sense = if coedge.sense == Sense::Forward {
            1.0
        } else {
            -1.0
        };
        found.push([
            circle.center().get().z,
            circle.radius().get(),
            circle.frame().axis().as_raw().z * sense,
        ]);
    }
    found.sort_by(|a, b| a[0].total_cmp(&b[0]));
    found
}

/// The vertices a loop passes, in traversal order.
fn corners(topo: &Topology, boundary: &LoopBoundary) -> Vec<[f64; 3]> {
    ring(topo, boundary)
        .into_iter()
        .map(|(coedge, edge)| {
            let vertex = if coedge.sense == Sense::Forward {
                edge.start()
            } else {
                edge.end()
            };
            position(topo, vertex.unwrap())
        })
        .collect()
}

fn signed_area_xy(points: &[[f64; 3]]) -> f64 {
    let twice: f64 = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum();
    0.5 * twice
}

fn assert_close(actual: &[[f64; 3]], expected: &[[f64; 3]]) {
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for (a, e) in actual.iter().zip(expected) {
        for k in 0..3 {
            assert!((a[k] - e[k]).abs() < 1.0e-9, "{actual:?} {expected:?}");
        }
    }
}

fn assert_bounded(topo: &Topology, losses: &[LossNote]) {
    assert!(losses.is_empty(), "{losses:?}");
    assert!(topo.faces[0].loops.boundary().is_some());
    assert_eq!(geometry_findings(topo.clone()), Vec::<String>::new());
}

#[test]
fn a_cylinder_face_without_loops_is_bounded_by_the_circles_of_its_domain() {
    let tables = on_surface(cylinder([0.0, 0.0], [TAU, 2.0]));
    for (orientation, outward) in [(1, 1.0), (0, -1.0)] {
        let (topo, losses) = lower_loopless_faces(tables.clone(), None, &[orientation]);
        assert_bounded(&topo, &losses);
        assert_eq!((topo.loops.len(), topo.edges.len()), (2, 2));
        assert_close(
            &circles(&topo),
            &[[0.0, 10.0, outward], [20.0, 10.0, -outward]],
        );
    }
}

#[test]
fn the_trim_domain_of_a_face_without_loops_bounds_it() {
    let own = Domain {
        min: [0.0, 0.0],
        max: [9.0, 9.0],
    };
    let trim = Domain {
        min: [1.0, 2.0],
        max: [3.0, 5.0],
    };
    // A negative coefficient mirrors the parameters and turns the normal.
    for (u_coeff_a, x) in [(1.0, [10.0, 30.0]), (-1.0, [-30.0, -10.0])] {
        for (orientation, turn) in [(1, 1.0), (0, -1.0)] {
            let tables = on_surface(plane(own, u_coeff_a));
            let (topo, losses) = lower_loopless_faces(tables, Some(trim), &[orientation]);
            assert_bounded(&topo, &losses);
            assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
            assert!(topo.curves.iter().all(|c| matches!(
                c.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            )));
            let passed = corners(&topo, &topo.loops[0].boundary);
            let area = signed_area_xy(&passed);
            assert!((area - turn * u_coeff_a * 600.0).abs() < 1.0e-9, "{area}");
            let mut sorted = passed;
            sorted.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
            assert_close(
                &sorted,
                &[
                    [x[0], 20.0, 0.0],
                    [x[0], 50.0, 0.0],
                    [x[1], 20.0, 0.0],
                    [x[1], 50.0, 0.0],
                ],
            );
        }
    }
}

/// The positions of the loops that are one vertex.
fn poles(topo: &Topology) -> Vec<[f64; 3]> {
    topo.loops
        .iter()
        .filter_map(|l| match &l.boundary {
            LoopBoundary::Vertex { vertex, .. } => Some(position(topo, vertex)),
            LoopBoundary::Ring(_) => None,
        })
        .collect()
}

#[test]
fn a_side_of_a_band_that_is_one_point_is_a_vertex_loop() {
    // The radius is 10 mm at the base and falls to zero at a height of 10 mm.
    let cone = Surface::Cone {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [TAU, 1.0]),
        bottom_radius: 1.0,
        semi_angle: -FRAC_PI_4,
    };
    let (topo, losses) = lower_one_face(on_surface(cone));
    assert_bounded(&topo, &losses);
    assert_close(&circles(&topo), &[[0.0, 10.0, 1.0]]);
    assert_close(&poles(&topo), &[[0.0, 0.0, 10.0]]);

    let (topo, losses) = lower_one_face(on_surface(sphere([0.0, 0.0], [TAU, FRAC_PI_2])));
    assert_bounded(&topo, &losses);
    assert_close(&circles(&topo), &[[0.0, 10.0, 1.0]]);
    assert_close(&poles(&topo), &[[0.0, 0.0, 10.0]]);
}

#[test]
fn a_face_without_loops_over_a_whole_sphere_or_torus_needs_none() {
    for surface in [
        sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]),
        torus([TAU, TAU]),
    ] {
        let (topo, losses) = lower_one_face(on_surface(surface));
        assert_bounded(&topo, &losses);
        assert!(topo.loops.is_empty() && topo.vertices.is_empty());
    }
}

#[test]
fn a_part_of_a_sphere_or_torus_is_bounded_by_arcs() {
    let (topo, losses) = lower_one_face(on_surface(torus([TAU, PI])));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (2, 2));

    let (topo, losses) = lower_one_face(on_surface(torus([PI, FRAC_PI_2])));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));

    // A lune of a sphere: two meridians between the poles.
    let lune = sphere([0.0, -FRAC_PI_2], [FRAC_PI_2, FRAC_PI_2]);
    let (topo, losses) = lower_one_face(on_surface(lune));
    assert_bounded(&topo, &losses);
    assert_eq!(
        (topo.loops.len(), topo.edges.len(), topo.vertices.len()),
        (1, 2, 2)
    );
}

#[test]
fn a_part_of_a_spline_surface_is_bounded_by_its_isoparameters() {
    let flat = Surface::Nurbs {
        content: Default::default(),
        is_rational: false,
        degree_u: 1,
        degree_v: 1,
        count_u: 2,
        count_v: 2,
        control_points: vec![
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 4.0, 0.0, 1.0],
            [4.0, 0.0, 0.0, 1.0],
            [4.0, 4.0, 0.0, 1.0],
        ],
        knots_u: vec![0.0, 0.0, 4.0, 4.0],
        knots_v: vec![0.0, 0.0, 4.0, 4.0],
        knot_type: 0,
        surface_form: 0,
    };
    let (topo, losses) = lower_one_face(on_surface(flat.clone()));
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);

    let trim = Domain {
        min: [1.0, 1.0],
        max: [2.0, 3.0],
    };
    let (topo, losses) = lower_loopless_faces(on_surface(flat), Some(trim), &[1]);
    assert_bounded(&topo, &losses);
    assert_eq!((topo.loops.len(), topo.edges.len()), (1, 4));
    let area = signed_area_xy(&corners(&topo, &topo.loops[0].boundary));
    assert!((area - 200.0).abs() < 1.0e-9, "{area}");
}

#[test]
fn a_rectangle_with_no_buildable_boundary_stays_a_loss() {
    let open = on_surface(cylinder([0.0, -12_345.0], [TAU, 12_345.0]));
    let ball = PlainGeomTables {
        curves: vec![
            polyline_spline([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]]),
            polyline_spline([[0.0, 0.0, 2.0], [1.0, 0.0, 2.0], [3.0, 2.0, 0.0]]),
        ],
        surfaces: vec![Surface::Blend01 {
            content: Default::default(),
            transform: None,
            uv: UvParameterization::default(),
            center_curve: Some(1),
            origin_curve: Some(2),
            tangent_curve: None,
        }],
        ..PlainGeomTables::default()
    };
    let trim = Domain {
        min: [0.0, 0.0],
        max: [1.0, 1.0],
    };
    for (tables, trim) in [(open, None), (ball, Some(trim))] {
        let (topo, losses) = lower_loopless_faces(tables, trim, &[1]);
        assert!(topo.loops.is_empty());
        assert_eq!(
            losses
                .iter()
                .filter(|n| PrcLossCode::GeometryFaceIncomplete.matches(n))
                .count(),
            1,
            "{losses:?}"
        );
    }
}

#[test]
fn faces_of_unstated_orientation_are_counted_once_for_their_body() {
    let whole = on_surface(sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]));
    let (topo, losses) = lower_loopless_faces(whole, None, &[2, 2]);
    assert_eq!(topo.faces.len(), 2);
    assert!(topo.faces.iter().all(|f| f.sense == Sense::Forward));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(PrcLossCode::GeometryFaceOrientationUnstated.matches(&losses[0]));
}

#[test]
fn surfaces_and_curves_referred_past_the_limit_are_left_out() {
    // Surface n is the offset of surface n - 1, and curve n likewise.
    let mut offsets = PlainGeomTables::default();
    offsets.surfaces = (0u32..70)
        .map(|below| Surface::Offset {
            content: Default::default(),
            transform: None,
            uv: UvParameterization::default(),
            base_surface: (below > 0).then_some(below),
            offset_distance: 1.0,
        })
        .collect();
    let (_, losses) = lower_one_face(offsets);
    assert!(losses
        .iter()
        .any(|n| PrcLossCode::GeometrySurfaceUnsupported.matches(n)));

    let mut swept = PlainGeomTables::default();
    swept.curves = (0u32..70)
        .map(|below| Curve::Transform {
            content: Default::default(),
            transform: None,
            param: Default::default(),
            base_curve: (below > 0).then_some(below),
            math_fn: MathFn3d::Root,
        })
        .collect();
    swept.surfaces = vec![Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: UvParameterization::default(),
        sweep_vector: [0.0, 0.0, 1.0],
        base_curve: Some(70),
    }];
    let (_, losses) = lower_one_face(swept);
    assert!(losses
        .iter()
        .any(|n| PrcLossCode::GeometryCurveUnsupported.matches(n)));
}

/// The nine poles of a unit circle about the origin, as `(x, y, weight)` over
/// the knots of [`circle_knots`].
fn circle_poles() -> [[f64; 3]; 9] {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    [
        [1.0, 0.0, 1.0],
        [1.0, 1.0, w],
        [0.0, 1.0, 1.0],
        [-1.0, 1.0, w],
        [-1.0, 0.0, 1.0],
        [-1.0, -1.0, w],
        [0.0, -1.0, 1.0],
        [1.0, -1.0, w],
        [1.0, 0.0, 1.0],
    ]
}

fn circle_knots() -> Vec<f64> {
    vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0]
}

/// A rational spline surface whose poles are `rows` along `u`, each a
/// position and its weight.
fn spline(
    degree: [u32; 2],
    knots_u: Vec<f64>,
    knots_v: Vec<f64>,
    rows: &[Vec<[f64; 4]>],
) -> Surface {
    Surface::Nurbs {
        content: Default::default(),
        is_rational: true,
        degree_u: degree[0],
        degree_v: degree[1],
        count_u: rows.len(),
        count_v: rows[0].len(),
        control_points: rows
            .iter()
            .flatten()
            .map(|&[x, y, z, w]| [x * w, y * w, z * w, w])
            .collect(),
        knots_u,
        knots_v,
        knot_type: 0,
        surface_form: 0,
    }
}

/// The pole rows of a surface of revolution about `z` whose profile poles are
/// `(radius, height, weight)`.
fn turned_rows(profile: &[[f64; 3]]) -> Vec<Vec<[f64; 4]>> {
    circle_poles()
        .iter()
        .map(|&[x, y, wu]| {
            profile
                .iter()
                .map(|&[r, z, wv]| [x * r, y * r, z, wu * wv])
                .collect()
        })
        .collect()
}

/// The surface of revolution of `profile`.
fn turned(degree_v: u32, knots_v: Vec<f64>, profile: &[[f64; 3]]) -> Surface {
    let rows = turned_rows(profile);
    spline([2, degree_v], circle_knots(), knots_v, &rows)
}

/// The loops, edges and vertex loops of the one face, and the body kind.
fn shape(topo: &Topology) -> (usize, usize, usize, BodyKind) {
    let points = topo
        .loops
        .iter()
        .filter(|l| matches!(l.boundary, LoopBoundary::Vertex { .. }))
        .count();
    (
        topo.loops.len(),
        topo.edges.len(),
        points,
        topo.bodies[0].kind,
    )
}

fn shape_of(tables: PlainGeomTables) -> (usize, usize, usize, BodyKind) {
    let (topo, losses) = lower_one_face(tables);
    assert_bounded(&topo, &losses);
    shape(&topo)
}

#[test]
fn a_spline_surface_without_loops_is_bounded_where_its_sides_do_not_meet() {
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let tube = turned(1, line.clone(), &[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    assert_eq!(
        shape_of(on_surface(tube.clone())),
        (2, 2, 0, BodyKind::Sheet)
    );

    let cone = turned(1, line, &[[1.0, 0.0, 1.0], [0.0, 2.0, 1.0]]);
    assert_eq!(shape_of(on_surface(cone)), (2, 1, 1, BodyKind::Sheet));

    let w = std::f64::consts::FRAC_1_SQRT_2;
    let ball = turned(
        2,
        vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 2.0],
        &[
            [0.0, -1.0, 1.0],
            [1.0, -1.0, w],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, w],
            [0.0, 1.0, 1.0],
        ],
    );
    assert_eq!(shape_of(on_surface(ball)), (0, 0, 0, BodyKind::Solid));

    // The first and last pole rows have the same positions, and weights in
    // two ratios, so their curves are not one curve of one parameter.
    let mut rows = turned_rows(&[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    rows[8][1][3] = 3.0;
    let parted = spline([2, 1], circle_knots(), vec![0.0, 0.0, 1.0, 1.0], &rows);
    let (topo, losses) = lower_one_face(on_surface(parted));
    assert!(losses.is_empty(), "{losses:?}");
    // The two rows end at the same points and part at each parameter between.
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
    assert_eq!(topo.loops.len(), 1);
}

#[test]
fn a_spline_closed_over_unclamped_knots_has_no_side_at_its_seam() {
    let square = [[1.0, 0.0], [0.0, 1.0], [-1.0, 0.0], [0.0, -1.0]];
    let rows: Vec<Vec<[f64; 4]>> = square
        .iter()
        .chain(&square[..2])
        .map(|&[x, y]| vec![[x, y, 0.0, 1.0], [x, y, 1.0, 1.0]])
        .collect();
    let knots = (0..9).map(f64::from).collect();
    let tube = spline([2, 1], knots, vec![0.0, 0.0, 1.0, 1.0], &rows);
    assert_eq!(shape_of(on_surface(tube)), (2, 2, 0, BodyKind::Sheet));
}

/// One face on a surface swept from the spline through `points`.
fn swept(points: [[f64; 3]; 3], surface: Surface) -> PlainGeomTables {
    PlainGeomTables {
        curves: vec![polyline_spline(points)],
        surfaces: vec![surface],
        ..PlainGeomTables::default()
    }
}

#[test]
fn a_constructed_surface_without_loops_is_bounded_like_any_other() {
    let bent = [[1.0, 0.0, 0.0], [2.0, 0.0, 0.0], [2.0, 0.0, 1.0]];
    let extrusion = Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: uv([1.0, 0.0], [3.0, 1.0]),
        sweep_vector: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    assert_eq!(shape_of(swept(bent, extrusion)), (1, 4, 0, BodyKind::Sheet));

    let revolution = Surface::Revolution {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 1.0], [TAU, 3.0]),
        tolerance: 0.0,
        origin: [0.0, 0.0, 0.0],
        x_dir: [1.0, 0.0, 0.0],
        y_dir: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    assert_eq!(
        shape_of(swept(bent, revolution)),
        (2, 2, 0, BodyKind::Sheet)
    );

    let replica = |base: Surface, high: [f64; 2]| PlainGeomTables {
        surfaces: vec![
            base,
            Surface::Transform {
                content: Default::default(),
                transform: None,
                uv: uv([0.0, 0.0], high),
                base_surface: Some(1),
                math_fn: MathFn3d::Linear {
                    matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    translation: [3.0, 0.0, 0.0],
                },
            },
        ],
        ..PlainGeomTables::default()
    };
    let ring = replica(torus([TAU, TAU]), [TAU, TAU]);
    assert_eq!(shape_of(ring), (0, 0, 0, BodyKind::Solid));
    let tube = replica(cylinder([0.0, 0.0], [TAU, 1.0]), [TAU, 1.0]);
    assert_eq!(shape_of(tube), (2, 2, 0, BodyKind::Sheet));
}

/// Asserts that the one face has no loop, that its body is a sheet, and that
/// one note reports the face.
fn assert_unknown_boundary(topo: &Topology, losses: &[LossNote]) {
    assert!(topo.loops.is_empty() && topo.edges.is_empty());
    assert!(topo.faces[0].loops.is_partial());
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
    let reported = losses
        .iter()
        .filter(|n| PrcLossCode::GeometryFaceIncomplete.matches(n))
        .count();
    assert_eq!(reported, 1, "{losses:?}");
}

#[test]
fn a_face_whose_listed_loops_cannot_be_read_gets_no_rectangle() {
    for surface in [
        cylinder([0.0, 0.0], [TAU, 1.0]),
        torus([TAU, TAU]),
        plane(uv([0.0, 0.0], [1.0, 1.0]).domain, 1.0),
    ] {
        let mut tables = on_surface(surface);
        tables.topo_items = vec![TopoItem::Face {
            base: BaseTopology::default(),
            surface: Some(1),
            trim_domain: None,
            tolerance: None,
            outer_loop_index: Some(0),
            loops: vec![None],
        }];
        let (topo, losses) = lower_listed_faces(tables, &[1]);
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn a_plane_whose_rectangle_cannot_be_evaluated_is_reported_once() {
    let huge = plane(uv([0.0, 0.0], [10.0, 10.0]).domain, 1.0e308);
    let (topo, losses) = lower_one_face(on_surface(huge));
    assert_unknown_boundary(&topo, &losses);
}

#[test]
fn a_rectangle_over_an_apex_or_a_pole_bounds_no_face() {
    let cone = Surface::Cone {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [TAU, 2.0]),
        bottom_radius: 1.0,
        semi_angle: -FRAC_PI_4,
    };
    for surface in [cone, sphere([0.0, 0.0], [TAU, 2.0])] {
        let (topo, losses) = lower_one_face(on_surface(surface));
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn an_unusable_trim_domain_leaves_the_boundary_unknown() {
    let line = vec![0.0, 0.0, 1.0, 1.0];
    let tube = turned(1, line, &[[1.0, 0.0, 1.0], [1.0, 2.0, 1.0]]);
    let inverted = Domain {
        min: [1.0, 1.0],
        max: [0.0, 0.0],
    };
    for surface in [sphere([0.0, -FRAC_PI_2], [TAU, FRAC_PI_2]), tube] {
        let (topo, losses) = lower_loopless_faces(on_surface(surface), Some(inverted), &[1]);
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn a_strip_or_a_point_of_a_spline_surface_encloses_nothing() {
    let knots = vec![0.0, 0.0, 1.0, 2.0, 2.0];
    let row = |middle: f64| {
        vec![
            [0.0, 0.0, 0.0, 1.0],
            [1.0, middle, 0.0, 1.0],
            [2.0, 0.0, 0.0, 1.0],
        ]
    };
    // Two sides are one segment, the other two are points, and the surface
    // between stays beside the segment.
    let strip = spline(
        [1, 1],
        knots.clone(),
        knots.clone(),
        &[row(0.0), row(1.0e-8), row(0.0)],
    );
    let speck = |x: f64, y: f64| [x * 1.0e-8, y * 1.0e-8, 0.0, 1.0];
    let point = spline(
        [1, 1],
        vec![0.0, 0.0, 1.0, 1.0],
        vec![0.0, 0.0, 1.0, 1.0],
        &[
            vec![speck(0.0, 0.0), speck(0.0, 1.0)],
            vec![speck(1.0, 0.0), speck(1.0, 1.0)],
        ],
    );
    for surface in [strip, point] {
        let (topo, losses) = lower_one_face(on_surface(surface));
        assert_unknown_boundary(&topo, &losses);
    }
}

#[test]
fn a_spline_surface_closed_in_both_directions_is_a_solid() {
    let w = std::f64::consts::FRAC_1_SQRT_2;
    // The circle of radius one about radius three, turned about `z`.
    let ring = turned(
        2,
        circle_knots(),
        &[
            [4.0, 0.0, 1.0],
            [4.0, 1.0, w],
            [3.0, 1.0, 1.0],
            [2.0, 1.0, w],
            [2.0, 0.0, 1.0],
            [2.0, -1.0, w],
            [3.0, -1.0, 1.0],
            [4.0, -1.0, w],
            [4.0, 0.0, 1.0],
        ],
    );
    assert_eq!(shape_of(on_surface(ring)), (0, 0, 0, BodyKind::Solid));
}

/// A line along `x` whose PRC parameter `t` is the implicit `a * t + b`.
fn line_at(a: f64, b: f64) -> Curve {
    Curve::Line {
        content: Default::default(),
        transform: None,
        param: Parameterization {
            interval: Interval {
                min: -100.0,
                max: 100.0,
            },
            coeff_a: a,
            coeff_b: b,
        },
    }
}

/// The positions of the vertices of `topo` are `expected`, in any order.
fn assert_vertices(topo: &Topology, expected: &[[f64; 3]]) {
    let actual: Vec<_> = topo
        .vertices
        .iter()
        .map(|vertex| position(topo, &vertex.id))
        .collect();
    let near = |a: &[f64; 3], b: &[f64; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1.0e-9);
    assert_eq!(actual.len(), expected.len(), "{actual:?}");
    for point in expected {
        assert!(
            actual.iter().any(|found| near(found, point)),
            "{point:?} in {actual:?}"
        );
    }
}

/// The face on `surface` swept from `curves`, bounded, with `assumed` notes of
/// an assumed parameterization and no other loss.
fn swept_from(curves: Vec<Curve>, surface: Surface, assumed: usize) -> Topology {
    let (topo, losses) = lower_one_face(PlainGeomTables {
        curves,
        surfaces: vec![surface],
        ..PlainGeomTables::default()
    });
    assert_eq!(losses.len(), assumed, "{losses:?}");
    assert!(losses
        .iter()
        .all(|n| PrcLossCode::GeometryParameterizationAssumed.matches(n)));
    assert_bounded(&topo, &[]);
    topo
}

#[test]
fn a_surface_swept_from_a_curve_runs_in_the_parameters_of_that_curve() {
    let extrusion = || Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: uv([1.0, 0.0], [3.0, 1.0]),
        sweep_vector: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    let corners = |low: f64, high: f64| {
        [
            [low, 0.0, 0.0],
            [high, 0.0, 0.0],
            [high, 10.0, 0.0],
            [low, 10.0, 0.0],
        ]
    };
    let topo = swept_from(vec![line_at(1.0, 0.0)], extrusion(), 0);
    assert_vertices(&topo, &corners(10.0, 30.0));
    let topo = swept_from(vec![line_at(2.0, 1.0)], extrusion(), 1);
    assert_vertices(&topo, &corners(30.0, 70.0));

    let revolution = |low: [f64; 2], high: [f64; 2]| Surface::Revolution {
        content: Default::default(),
        transform: None,
        uv: uv(low, high),
        tolerance: 0.0,
        origin: [0.0, 0.0, 0.0],
        x_dir: [1.0, 0.0, 0.0],
        y_dir: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    let annulus = revolution([0.0, 1.0], [TAU, 3.0]);
    let topo = swept_from(vec![line_at(1.0, 0.0)], annulus, 0);
    assert_vertices(&topo, &[[10.0, 0.0, 0.0], [30.0, 0.0, 0.0]]);
    // The parameter of a revolved curve with coefficients is settled.
    let scaled = revolution([0.0, 0.5], [TAU, 1.5]);
    let topo = swept_from(vec![line_at(2.0, 0.0)], scaled, 0);
    assert_vertices(&topo, &[[10.0, 0.0, 0.0], [30.0, 0.0, 0.0]]);

    // An ellipse whose second radius is the larger starts a quarter turn
    // before its major axis.
    let ellipse = Curve::Ellipse {
        content: Default::default(),
        transform: None,
        param: Parameterization {
            interval: Interval { min: 0.0, max: TAU },
            coeff_a: 1.0,
            coeff_b: 0.0,
        },
        radius_at_x: 1.0,
        radius_at_y: 2.0,
    };
    let quarter = revolution([0.0, 0.0], [FRAC_PI_2, FRAC_PI_2]);
    let topo = swept_from(vec![ellipse], quarter, 0);
    assert_vertices(
        &topo,
        &[
            [10.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
            [0.0, 10.0, 0.0],
            [-20.0, 0.0, 0.0],
        ],
    );

    // No one map takes the parameters of this surface to both of its lines.
    let ruled = Surface::Ruled {
        content: Default::default(),
        transform: None,
        uv: uv([1.0, 0.0], [3.0, 1.0]),
        first_curve: Some(1),
        second_curve: Some(2),
    };
    let (topo, losses) = lower_one_face(PlainGeomTables {
        curves: vec![line_at(1.0, 0.0), line_at(2.0, 0.0)],
        surfaces: vec![ruled],
        ..PlainGeomTables::default()
    });
    assert_unknown_boundary(&topo, &losses);
}

/// One face on a copy of `base` moved by 3 along `x`, over `low` to `high`.
fn copied(base: Surface, low: [f64; 2], high: [f64; 2]) -> PlainGeomTables {
    PlainGeomTables {
        surfaces: vec![
            base,
            Surface::Transform {
                content: Default::default(),
                transform: None,
                uv: uv(low, high),
                base_surface: Some(1),
                math_fn: MathFn3d::Linear {
                    matrix: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
                    translation: [3.0, 0.0, 0.0],
                },
            },
        ],
        ..PlainGeomTables::default()
    }
}

#[test]
fn a_copy_and_an_offset_run_in_the_parameters_of_their_surface() {
    let flat = plane(uv([0.0, 0.0], [1.0, 2.0]).domain, 1.0);
    let (topo, losses) = lower_one_face(copied(flat, [0.0, 0.0], [1.0, 2.0]));
    assert_bounded(&topo, &losses);
    assert_vertices(
        &topo,
        &[
            [30.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 20.0, 0.0],
            [30.0, 20.0, 0.0],
        ],
    );

    let (topo, losses) = lower_one_face(PlainGeomTables {
        surfaces: vec![
            cylinder([0.0, 0.0], [TAU, 1.0]),
            Surface::Offset {
                content: Default::default(),
                transform: None,
                uv: uv([0.0, 0.0], [TAU, 1.0]),
                base_surface: Some(1),
                offset_distance: 1.0,
            },
        ],
        ..PlainGeomTables::default()
    });
    assert_bounded(&topo, &losses);
    assert_vertices(&topo, &[[20.0, 0.0, 0.0], [20.0, 0.0, 10.0]]);
}

#[test]
fn a_copy_folds_and_turns_as_its_surface_does() {
    let cone = Surface::Cone {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [TAU, 2.0]),
        bottom_radius: 1.0,
        semi_angle: -FRAC_PI_4,
    };
    for base in [cone, sphere([0.0, 0.0], [TAU, 2.0])] {
        let (topo, losses) = lower_one_face(copied(base, [0.0, 0.0], [TAU, 2.0]));
        assert_unknown_boundary(&topo, &losses);
    }
    let longer = [1.5 * TAU, 1.0];
    let tables = copied(cylinder([0.0, 0.0], longer), [0.0, 0.0], longer);
    assert_eq!(shape_of(tables), (2, 2, 0, BodyKind::Sheet));
}

#[test]
fn a_stated_tolerance_does_not_close_a_surface_of_real_size() {
    let mut tables = on_surface(plane(uv([0.0, 0.0], [1.0, 1.0]).domain, 1.0));
    tables.topo_items = vec![TopoItem::Face {
        base: BaseTopology::default(),
        surface: Some(1),
        trim_domain: None,
        tolerance: Some(1.0e30),
        outer_loop_index: None,
        loops: Vec::new(),
    }];
    let (topo, losses) = lower_listed_faces(tables, &[1]);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(shape(&topo), (1, 4, 0, BodyKind::Sheet));
}

/// A circle whose implicit parameter is `a t + b`.
fn circle_at(radius: f64, a: f64, b: f64) -> Curve {
    Curve::Circle {
        content: Default::default(),
        transform: None,
        param: Parameterization {
            interval: Interval { min: 0.0, max: TAU },
            coeff_a: a,
            coeff_b: b,
        },
        radius,
    }
}

fn ruled_over_a_turn() -> Surface {
    Surface::Ruled {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, 0.0], [1.0, TAU]),
        first_curve: Some(1),
        second_curve: Some(2),
    }
}

#[test]
fn a_ruled_surface_runs_across_from_its_first_curve_and_closes_along_its_curves() {
    // The curves run with or against the carrier, and the PRC normal with them.
    for (a, sense, offset_z) in [(1.0, Sense::Reversed, -10.0), (-1.0, Sense::Forward, 10.0)] {
        let curves = || vec![circle_at(2.0, a, 0.0), circle_at(1.0, a, 0.0)];
        let topo = swept_from(curves(), ruled_over_a_turn(), 1);
        assert_eq!(topo.faces[0].sense, sense, "{a}");
        assert_eq!((topo.loops.len(), topo.edges.len()), (2, 2));
        assert_vertices(&topo, &[[20.0, 0.0, 0.0], [10.0, 0.0, 0.0]]);

        // An offset moves along the PRC normal.
        let (topo, _) = lower_one_face(PlainGeomTables {
            curves: curves(),
            surfaces: vec![
                ruled_over_a_turn(),
                Surface::Offset {
                    content: Default::default(),
                    transform: None,
                    uv: uv([0.0, 0.0], [1.0, TAU]),
                    base_surface: Some(1),
                    offset_distance: 1.0,
                },
            ],
            ..PlainGeomTables::default()
        });
        assert_eq!(topo.vertices.len(), 2);
        for vertex in &topo.vertices {
            let z = position(&topo, &vertex.id)[2];
            assert!((z - offset_z).abs() < 1.0e-9, "{a} {z}");
        }
    }
}

#[test]
fn the_side_of_a_ruled_surface_without_one_map_follows_the_direction_of_its_curves() {
    for (second, sense, known) in [(2.0, Sense::Reversed, true), (-1.0, Sense::Forward, false)] {
        let (topo, losses) = lower_one_face(PlainGeomTables {
            curves: vec![circle_at(2.0, 1.0, 0.0), circle_at(1.0, second, 0.0)],
            surfaces: vec![ruled_over_a_turn()],
            ..PlainGeomTables::default()
        });
        assert_eq!(topo.faces[0].sense, sense, "{second}");
        let reports = |code: PrcLossCode| losses.iter().any(|n| code.matches(n));
        assert!(reports(PrcLossCode::GeometryParameterizationAssumed));
        assert_eq!(
            reports(PrcLossCode::GeometryFaceOrientationUnstated),
            !known,
            "{losses:?}"
        );
    }
}

#[test]
fn a_mirrored_parameterization_turns_the_normal_of_its_surface() {
    let (topo, losses) =
        lower_one_face(on_surface(plane(uv([-2.0, 0.0], [-1.0, 1.0]).domain, -1.0)));
    assert_bounded(&topo, &losses);
    assert_eq!(topo.faces[0].sense, Sense::Reversed);

    // A profile that runs backwards mirrors the surface swept from it. Only the
    // extrusion rests on an assumption.
    let extrusion = Surface::Extrusion {
        content: Default::default(),
        transform: None,
        uv: uv([-3.0, 0.0], [-1.0, 1.0]),
        sweep_vector: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    let topo = swept_from(vec![line_at(-1.0, 0.0)], extrusion, 1);
    assert_eq!(topo.faces[0].sense, Sense::Reversed);
    let revolution = Surface::Revolution {
        content: Default::default(),
        transform: None,
        uv: uv([0.0, -3.0], [TAU, -1.0]),
        tolerance: 0.0,
        origin: [0.0, 0.0, 0.0],
        x_dir: [1.0, 0.0, 0.0],
        y_dir: [0.0, 1.0, 0.0],
        base_curve: Some(1),
    };
    let topo = swept_from(vec![line_at(-1.0, 0.0)], revolution, 0);
    assert_eq!(topo.faces[0].sense, Sense::Reversed);
}

#[test]
fn a_copy_of_a_surface_with_coefficients_is_assumed_to_run_in_its_parameters() {
    let flat = plane(uv([0.0, 0.0], [1.0, 2.0]).domain, 2.0);
    let (_, losses) = lower_one_face(copied(flat, [0.0, 0.0], [1.0, 2.0]));
    assert_eq!(losses.len(), 1, "{losses:?}");
    assert!(PrcLossCode::GeometryParameterizationAssumed.matches(&losses[0]));
}

#[test]
fn a_parameter_curve_of_several_segments_on_a_plane_is_not_read_as_a_line() {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
    // It ends at v = 1 after it has reached v = 2.
    let pcurve = PcurveGeometry::Nurbs {
        nurbs: PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            [[0.0, 0.0], [0.0, 2.0], [0.0, 1.0]]
                .iter()
                .map(|p| Point2::new(p[0], p[1]))
                .collect(),
            None,
            false,
        )
        .expect("a polyline"),
    };
    let surface = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
        PlaneSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("a plane"),
    ));
    let lifted = lift(&decode, &Support::Surface(&surface), &pcurve)
        .expect("within budget")
        .expect("lifted");
    assert!(matches!(
        lifted,
        Lifted::Solved {
            geometry: SolvedCurveGeometry::Nurbs(_),
            ..
        }
    ));
}

#[test]
fn a_parameter_curve_on_a_copy_runs_in_the_parameters_of_its_surface() {
    let mut input = box_body(0.01);
    input.pcurves.push(PcurveInput {
        transform2d: None,
        kind: PcurveInputKind::Nurbs {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: vec![[0.0, 0.0], [0.01, 0.0]],
            weights: None,
            closed: false,
        },
    });
    let base = input.faces[0].surface.expect("face 0 has a surface");
    let copy = input.surfaces.len();
    input.surfaces.push(SurfaceInput {
        transform: None,
        uv_param: None,
        kind: SurfaceInputKind::Transformed {
            base,
            affine: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            nonlinear: false,
        },
    });
    input.faces[0].surface = Some(copy);
    let coedge = input.faces[0].loops[0]
        .coedges
        .iter_mut()
        .find(|c| c.edge_index == 0)
        .expect("edge 0 on face 0");
    coedge.pcurve = Some(PcurveUseInput {
        pcurve: 0,
        same_sense: false,
        isoparametric: None,
        interval: None,
    });
    let topo = lower_valid(input);
    let PcurveGeometry::Nurbs { nurbs } = &topo.pcurves[0].geometry else {
        panic!("{:?}", topo.pcurves);
    };
    let ends: Vec<_> = (0..2)
        .filter_map(|i| nurbs.pole_rows().point_at(i))
        .map(|pole| (pole.get().u, pole.get().v))
        .collect();
    assert_eq!(ends, [(0.0, 0.0), (10.0, 0.0)]);
}

#[test]
fn a_closed_box_with_a_face_of_unknown_boundary_is_a_sheet() {
    let mut input = box_body(0.01);
    let mut extra = input.faces[0].clone();
    extra.loops.clear();
    extra.outer_loop = None;
    extra.lists_loops = true;
    input.faces.push(extra);
    let (topo, _) = assemble_in_metres(input);
    assert_eq!(topo.faces.len(), 7);
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
}

#[test]
fn faces_that_repeat_the_rows_of_a_very_long_spline_are_left_partial_past_a_limit() {
    let poles = 100_000;
    let rows: Vec<Vec<[f64; 4]>> = [0.0, 1.0]
        .iter()
        .map(|&x| (0..poles).map(|j| [x, f64::from(j), 0.0, 1.0]).collect())
        .collect();
    let knots_v = [0.0]
        .into_iter()
        .chain((0..poles).map(f64::from))
        .chain([f64::from(poles - 1)])
        .collect();
    let strip = spline([1, 1], vec![0.0, 0.0, 1.0, 1.0], knots_v, &rows);
    let (topo, losses) = lower_loopless_faces(on_surface(strip), None, &[1; 43]);
    let partial = topo.faces.iter().filter(|f| f.loops.is_partial()).count();
    assert_eq!((topo.faces.len(), partial), (43, 2));
    let reported = losses
        .iter()
        .filter(|n| PrcLossCode::GeometryFaceIncomplete.matches(n))
        .count();
    assert_eq!(reported, 2, "{losses:?}");
}

#[test]
fn each_declared_parameter_is_scaled_before_the_axes_are_exchanged() {
    // The first declared value is the height and the second the angle.
    let surface = Surface::Cylinder {
        content: Default::default(),
        transform: None,
        uv: UvParameterization {
            swap_uv: true,
            u_coeff_a: 2.0,
            u_coeff_b: 0.5,
            v_coeff_a: PI,
            v_coeff_b: FRAC_PI_2,
            ..uv([0.0, 0.0], [1.0, 0.5])
        },
        radius: 1.0,
    };
    let (topo, losses) = lower_one_face(on_surface(surface));
    assert_bounded(&topo, &losses);
    assert_vertices(
        &topo,
        &[
            [0.0, 10.0, 5.0],
            [-10.0, 0.0, 5.0],
            [-10.0, 0.0, 25.0],
            [0.0, 10.0, 25.0],
        ],
    );
}

#[test]
fn a_copy_of_a_spline_surface_ends_at_the_knots_taken_through_its_map() {
    let rows = [
        vec![[0.0, 0.0, 0.0, 1.0], [0.0, 1.0, 0.0, 1.0]],
        vec![[1.0, 0.0, 0.0, 1.0], [1.0, 1.0, 0.0, 1.0]],
    ];
    let knots = vec![0.0, 0.0, 1.0, 1.0];
    let patch = spline([1, 1], knots.clone(), knots, &rows);
    let mut tables = copied(patch, [0.0, 0.0], [3.0, 1.0]);
    let Surface::Transform { uv, .. } = &mut tables.surfaces[1] else {
        panic!("the second surface is the copy");
    };
    // The knots of `u` are 0 to 2 in the declared parameters of the copy.
    uv.u_coeff_a = 0.5;
    let (topo, losses) = lower_one_face(tables);
    assert_bounded(&topo, &losses);
    assert_vertices(
        &topo,
        &[
            [30.0, 0.0, 0.0],
            [40.0, 0.0, 0.0],
            [40.0, 10.0, 0.0],
            [30.0, 10.0, 0.0],
        ],
    );
}

fn line_input(coeff_a: f64, coeff_b: f64) -> CurveInput {
    CurveInput {
        transform: None,
        param: Some(CurveParam {
            interval: [0.0, 1.0],
            coeff_a,
            coeff_b,
        }),
        kind: CurveInputKind::Line,
    }
}

#[test]
fn an_edge_range_on_a_copy_of_a_line_is_in_millimetres() {
    let copy = CurveInput {
        transform: None,
        param: None,
        kind: CurveInputKind::Transformed {
            base: 0,
            affine: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ],
            nonlinear: false,
        },
    };
    let curves = [line_input(2.0, 1.0), copy];
    let range = carrier_range(&curves, 1, Some([1.0, 3.0]), 10.0);
    assert_eq!(range, Some([30.0, 70.0]));
}

#[test]
fn a_ruled_surface_between_two_parameterizations_gets_no_parameter_curve() {
    let mut input = box_body(0.01);
    input.pcurves.push(PcurveInput {
        transform2d: None,
        kind: PcurveInputKind::Nurbs {
            degree: 1,
            knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: vec![[0.0, 0.0], [0.01, 0.0]],
            weights: None,
            closed: false,
        },
    });
    let first = input.curves.len();
    input.curves.push(line_input(1.0, 0.0));
    input.curves.push(line_input(2.0, 0.0));
    let ruled = input.surfaces.len();
    input.surfaces.push(SurfaceInput {
        transform: None,
        uv_param: None,
        kind: SurfaceInputKind::Ruled {
            first,
            second: first + 1,
        },
    });
    input.faces[0].surface = Some(ruled);
    input.faces[0].loops[0].coedges[0].pcurve = Some(PcurveUseInput {
        pcurve: 0,
        same_sense: true,
        isoparametric: None,
        interval: None,
    });
    let (topo, losses) = assemble_in_metres(input);
    assert!(topo.pcurves.is_empty());
    let reported = losses
        .iter()
        .filter(|n| PrcLossCode::GeometryPcurveUnsupported.matches(n))
        .count();
    assert_eq!(reported, 1, "{losses:?}");
}

#[test]
fn a_closed_box_with_a_face_that_is_left_out_is_a_sheet() {
    let mut input = box_body(0.01);
    let mut extra = input.faces[0].clone();
    extra.surface = None;
    input.faces.push(extra);
    let (topo, _) = assemble_in_metres(input);
    assert_eq!(topo.faces.len(), 6);
    assert_eq!(topo.bodies[0].kind, BodyKind::Sheet);
}

/// A rolling ball of radius 2 on the two surfaces that follow `supports`,
/// each on the side that `sense` states.
fn blend_on(mut supports: Vec<Surface>, curves: Vec<Curve>, sense: bool) -> PlainGeomTables {
    let spine = polyline_spline([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [3.0, 0.0, 0.0]]);
    let mut all_curves = vec![spine];
    all_curves.extend(curves);
    supports.push(Surface::Blend02 {
        content: Default::default(),
        transform: None,
        uv: UvParameterization::default(),
        bound_surface_0: Some(1),
        bound_curve_0: None,
        bound_surface_1: Some(1),
        bound_curve_1: None,
        center_curve: Some(1),
        center_curve_sense: true,
        bound_surface_0_sense: sense,
        bound_surface_1_sense: sense,
        radius_0: 2.0,
        radius_1: 2.0,
        cliff_surface_0: None,
        cliff_surface_1: None,
        param_type: 0,
    });
    PlainGeomTables {
        curves: all_curves,
        surfaces: supports,
        ..PlainGeomTables::default()
    }
}

#[test]
fn a_blend_takes_the_side_of_a_support_from_its_declared_parameters() {
    // A mirrored support has the opposite normal, so the other flag states
    // the same side.
    for (u_coeff_a, sense, radius, reversed) in [
        (1.0, true, 20.0, false),
        (-1.0, false, 20.0, false),
        (1.0, false, -20.0, true),
        (-1.0, true, -20.0, true),
    ] {
        let support = Surface::Cylinder {
            content: Default::default(),
            transform: None,
            uv: UvParameterization {
                u_coeff_a,
                ..uv([0.0, 0.0], [TAU, 1.0])
            },
            radius: 5.0,
        };
        let (topo, _) = lower_one_face(blend_on(vec![support], Vec::new(), sense));
        assert_eq!(
            face_blend(&topo),
            Some((radius, [Some(reversed), Some(reversed)])),
            "{u_coeff_a} {sense}"
        );
    }
}

#[test]
fn a_blend_on_a_ruled_support_reports_what_its_side_rests_on() {
    for (second, known) in [(1.0, true), (-1.0, false)] {
        let curves = vec![circle_at(2.0, 1.0, 0.0), circle_at(1.0, second, 0.0)];
        // The curves of the ruled surface follow the spine of the blend.
        let support = Surface::Ruled {
            content: Default::default(),
            transform: None,
            uv: uv([0.0, 0.0], [1.0, TAU]),
            first_curve: Some(2),
            second_curve: Some(3),
        };
        let (_, losses) = lower_one_face(blend_on(vec![support], curves, true));
        let reports = |code: PrcLossCode| losses.iter().any(|n| code.matches(n));
        assert!(reports(PrcLossCode::GeometryParameterizationAssumed));
        assert_eq!(
            reports(PrcLossCode::GeometryFaceOrientationUnstated),
            !known,
            "{losses:?}"
        );
    }
}
