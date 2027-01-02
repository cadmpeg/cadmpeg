// SPDX-License-Identifier: Apache-2.0
//! Closed bodies bounded by a constant-radius rolling-ball blend, its two
//! supports and two section caps, with closed-form areas and volumes: the
//! fillet of the corner between two planes, and the quarter-torus fillet
//! between a floor and the inside of a cylinder wall. Variants place the
//! spine off the curve of ball centres, which leaves the surface unchanged,
//! and state a support as an equal NURBS surface.

use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, PI};

use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsPoles3};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::select::Selection;
use crate::test_support::builders::{add_curve, assert_measured, measure, Builder, Circle, Frame};

const BALL: f64 = 3.0;
const LENGTH: f64 = 20.0;
const RADIUS: f64 = 10.0;

fn make_blend(
    ir: &mut CadIr,
    surface: &SurfaceId,
    supports: [(&SurfaceId, bool); 2],
    spine: &CurveId,
) {
    let definition: ProceduralSurfaceDefinition =
        cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({
            "kind": "blend",
            "supports": [
                {"surface": supports[0].0.as_str(), "reversed": supports[0].1},
                {"surface": supports[1].0.as_str(), "reversed": supports[1].1},
            ],
            "spine": spine.as_str(),
            "radius": {"kind": "constant", "signed_radius": BALL},
            "cross_section": "circular",
        }))
        .unwrap();
    let construction =
        ProceduralSurfaceId::mint("test:model:surface-construction#blend".to_owned()).unwrap();
    ir.geometry.procedural_surfaces.push(ProceduralSurface::new(
        construction.clone(),
        definition,
        None,
    ));
    ir.geometry
        .surfaces
        .iter_mut()
        .find(|item| item.id == *surface)
        .unwrap()
        .geometry = SurfaceGeometry::Procedural {
        construction,
        cache: None,
    };
}

fn plane_corner(shift: [f64; 2], nurbs_floor: bool) -> (CadIr, String) {
    let b = BALL;
    let mut builder = Builder::new();
    let c0 = builder.vertex([0.0, 0.0, 0.0]);
    let c1 = builder.vertex([0.0, LENGTH, 0.0]);
    let f0 = builder.vertex([b, 0.0, 0.0]);
    let f1 = builder.vertex([b, LENGTH, 0.0]);
    let w0 = builder.vertex([0.0, 0.0, b]);
    let w1 = builder.vertex([0.0, LENGTH, b]);
    let arc_at = |y: f64| Circle {
        frame: Frame {
            origin: [b, y, b],
            axis: [0.0, 1.0, 0.0],
            reference: [0.0, 0.0, -1.0],
        },
        radius: b,
    };
    let floor_rail = builder.line(&f0, &f1);
    let end_arc = builder.arc(arc_at(LENGTH), [0.0, FRAC_PI_2], &f1, &w1);
    let wall_rail = builder.line(&w1, &w0);
    let start_arc = builder.arc(arc_at(0.0), [0.0, FRAC_PI_2], &f0, &w0);
    let corner = builder.line(&c0, &c1);
    let floor_start = builder.line(&c0, &f0);
    let floor_end = builder.line(&c1, &f1);
    let wall_start = builder.line(&c0, &w0);
    let wall_end = builder.line(&c1, &w1);
    let floor = if nurbs_floor {
        let pole = |x: f64, y: f64| ([x, y, 0.0], 1.0);
        builder.nurbs(
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            (1, vec![0.0, 0.0, 1.0, 1.0]),
            &[
                vec![pole(-5.0, -5.0), pole(-5.0, LENGTH + 5.0)],
                vec![pole(2.0 * b + 5.0, -5.0), pole(2.0 * b + 5.0, LENGTH + 5.0)],
            ],
        )
    } else {
        builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
    };
    let wall = builder.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let fillet = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let fillet_face = builder.face(
        &fillet,
        Sense::Reversed,
        &[vec![
            (floor_rail.clone(), Sense::Forward),
            (end_arc.clone(), Sense::Forward),
            (wall_rail.clone(), Sense::Forward),
            (start_arc.clone(), Sense::Reversed),
        ]],
        true,
    );
    builder.face(
        &floor,
        Sense::Reversed,
        &[vec![
            (corner.clone(), Sense::Forward),
            (floor_end.clone(), Sense::Forward),
            (floor_rail, Sense::Reversed),
            (floor_start.clone(), Sense::Reversed),
        ]],
        true,
    );
    builder.face(
        &wall,
        Sense::Reversed,
        &[vec![
            (wall_start.clone(), Sense::Forward),
            (wall_rail, Sense::Reversed),
            (wall_end.clone(), Sense::Reversed),
            (corner, Sense::Reversed),
        ]],
        true,
    );
    let start_cap = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &start_cap,
        Sense::Reversed,
        &[vec![
            (floor_start, Sense::Forward),
            (start_arc, Sense::Forward),
            (wall_start, Sense::Reversed),
        ]],
        true,
    );
    let end_cap = builder.plane([0.0, LENGTH, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &end_cap,
        Sense::Forward,
        &[vec![
            (wall_end, Sense::Forward),
            (end_arc, Sense::Reversed),
            (floor_end, Sense::Reversed),
        ]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Solid);
    let spine = add_curve(
        &mut ir,
        "spine",
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::from_lanes(
                    vec![
                        Point3::new(b + shift[0], 0.0, b + shift[1]),
                        Point3::new(b + shift[0], LENGTH, b + shift[1]),
                    ],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        ),
    );
    make_blend(&mut ir, &fillet, [(&floor, false), (&wall, false)], &spine);
    ir.finalize();
    (ir, fillet_face.as_str().to_owned())
}

fn ring_corner(shift: [f64; 2], nurbs: NurbsWall, lift: f64) -> (CadIr, String) {
    let (b, r) = (BALL, RADIUS);
    let rho = r - b;
    let mut builder = Builder::new();
    let floor_start = builder.vertex([rho, 0.0, -lift]);
    let floor_end = builder.vertex([0.0, rho, -lift]);
    let wall_start = builder.vertex([r + lift, 0.0, b]);
    let wall_end = builder.vertex([0.0, r + lift, b]);
    let corner_start = builder.vertex([r, 0.0, 0.0]);
    let corner_end = builder.vertex([0.0, r, 0.0]);
    let quarter = [0.0, FRAC_PI_2];
    let floor_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0, 0.0, -lift]),
            radius: rho,
        },
        quarter,
        &floor_start,
        &floor_end,
    );
    let wall_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0, 0.0, b]),
            radius: r + lift,
        },
        quarter,
        &wall_start,
        &wall_end,
    );
    let corner = builder.arc(
        Circle {
            frame: Frame::z_up([0.0; 3]),
            radius: r,
        },
        quarter,
        &corner_start,
        &corner_end,
    );
    let start_cap_arc = builder.arc(
        Circle {
            frame: Frame {
                origin: [rho, 0.0, b],
                axis: [0.0, -1.0, 0.0],
                reference: [0.0, 0.0, -1.0],
            },
            radius: b + lift,
        },
        quarter,
        &floor_start,
        &wall_start,
    );
    let end_cap_arc = builder.arc(
        Circle {
            frame: Frame {
                origin: [0.0, rho, b],
                axis: [1.0, 0.0, 0.0],
                reference: [0.0, 0.0, -1.0],
            },
            radius: b + lift,
        },
        quarter,
        &floor_end,
        &wall_end,
    );
    let start_floor = builder.line(&floor_start, &corner_start);
    let end_floor = builder.line(&floor_end, &corner_end);
    let start_wall = builder.line(&corner_start, &wall_start);
    let end_wall = builder.line(&corner_end, &wall_end);
    let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let weight = FRAC_1_SQRT_2;
    let column = |x: f64, y: f64, w: f64| vec![([x, y, -5.0], w), ([x, y, b + 5.0], w)];
    let nurbs_wall = builder.nurbs(
        (2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]),
        (1, vec![0.0, 0.0, 1.0, 1.0]),
        &[
            column(r, 0.0, 1.0),
            column(r, r, weight),
            column(0.0, r, 1.0),
        ],
    );
    let cylinder_wall = builder.cylinder(Frame::z_up([0.0; 3]), r);
    let pick = |nurbs: bool| {
        if nurbs {
            nurbs_wall.clone()
        } else {
            cylinder_wall.clone()
        }
    };
    let (support, wall) = (pick(nurbs.support), pick(nurbs.face));
    let fillet = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let fillet_face = builder.face(
        &fillet,
        Sense::Reversed,
        &[vec![
            (start_cap_arc.clone(), Sense::Forward),
            (wall_rail.clone(), Sense::Forward),
            (end_cap_arc.clone(), Sense::Reversed),
            (floor_rail.clone(), Sense::Reversed),
        ]],
        true,
    );
    builder.face(
        &floor,
        Sense::Reversed,
        &[vec![
            (floor_rail, Sense::Forward),
            (end_floor.clone(), Sense::Forward),
            (corner.clone(), Sense::Reversed),
            (start_floor.clone(), Sense::Reversed),
        ]],
        true,
    );
    builder.face(
        &wall,
        Sense::Forward,
        &[vec![
            (corner, Sense::Forward),
            (end_wall.clone(), Sense::Forward),
            (wall_rail, Sense::Reversed),
            (start_wall.clone(), Sense::Reversed),
        ]],
        true,
    );
    let start_cap = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    builder.face(
        &start_cap,
        Sense::Reversed,
        &[vec![
            (start_floor, Sense::Forward),
            (start_wall, Sense::Forward),
            (start_cap_arc, Sense::Reversed),
        ]],
        true,
    );
    let end_cap = builder.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    builder.face(
        &end_cap,
        Sense::Reversed,
        &[vec![
            (end_cap_arc, Sense::Forward),
            (end_wall, Sense::Reversed),
            (end_floor, Sense::Reversed),
        ]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Solid);
    let spine = add_curve(
        &mut ir,
        "spine",
        SolvedCurveGeometry::Circle(
            CircleCurve::try_new(
                Point3::new(0.0, 0.0, b + shift[1]),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                rho + shift[0],
            )
            .unwrap(),
        ),
    );
    make_blend(
        &mut ir,
        &fillet,
        [(&floor, false), (&support, true)],
        &spine,
    );
    ir.finalize();
    (ir, fillet_face.as_str().to_owned())
}

#[derive(Clone, Copy)]
struct NurbsWall {
    support: bool,
    face: bool,
}

const ANALYTIC: NurbsWall = NurbsWall {
    support: false,
    face: false,
};

fn plane_corner_truth() -> (f64, f64) {
    let b = BALL;
    (FRAC_PI_2 * b * LENGTH, LENGTH * b * b * (1.0 - PI / 4.0))
}

fn ring_corner_truth() -> (f64, f64) {
    let (b, r) = (BALL, RADIUS);
    let area = FRAC_PI_2 * b * ((r - b) * FRAC_PI_2 + b);
    let moment = b * b * (r - b / 2.0) - PI * b * b / 4.0 * (r - b) - b * b * b / 3.0;
    (area, FRAC_PI_2 * moment)
}

fn all_faces() -> Selection {
    Selection {
        all_faces: true,
        ..Selection::default()
    }
}

type Scalar = crate::value::Quantity<crate::value::Scalar>;

fn fillet_and_volume(ir: &CadIr, fillet: &str) -> (Scalar, Scalar) {
    let faces = measure(ir, &all_faces());
    let area = faces
        .faces()
        .iter()
        .find(|face| face.face == fillet)
        .map(|face| face.measures().area().clone())
        .expect("the fillet row");
    let bodies = measure(ir, &Selection::default());
    let volume = bodies.bodies()[0].volume().clone().expect("a volume row");
    (area, volume)
}

type Fixture = (&'static str, (CadIr, String), (f64, f64));

fn fixtures() -> Vec<Fixture> {
    vec![
        (
            "plane",
            plane_corner([0.0, 0.0], false),
            plane_corner_truth(),
        ),
        (
            "plane-shifted-spine",
            plane_corner([1.0, -0.5], false),
            plane_corner_truth(),
        ),
        (
            "plane-nurbs-floor",
            plane_corner([0.0, 0.0], true),
            plane_corner_truth(),
        ),
        (
            "ring",
            ring_corner([0.0, 0.0], ANALYTIC, 0.0),
            ring_corner_truth(),
        ),
        (
            "ring-shifted-spine",
            ring_corner([2.0, 1.0], ANALYTIC, 0.0),
            ring_corner_truth(),
        ),
        (
            "ring-nurbs-wall",
            ring_corner(
                [0.0, 0.0],
                NurbsWall {
                    support: true,
                    face: true,
                },
                0.0,
            ),
            ring_corner_truth(),
        ),
        (
            "ring-nurbs-support",
            ring_corner(
                [0.0, 0.0],
                NurbsWall {
                    support: true,
                    face: false,
                },
                0.0,
            ),
            ring_corner_truth(),
        ),
        (
            "ring-nurbs-wall-face",
            ring_corner(
                [0.0, 0.0],
                NurbsWall {
                    support: false,
                    face: true,
                },
                0.0,
            ),
            ring_corner_truth(),
        ),
    ]
}

#[test]
fn canal_solids_measure_their_closed_form_area_and_volume() {
    for (name, (ir, fillet), (area, volume)) in fixtures() {
        let (measured_area, measured_volume) = fillet_and_volume(&ir, &fillet);
        println!("{name}");
        assert_measured(&measured_area, area, area);
        assert_measured(&measured_volume, volume, volume);
    }
}

#[test]
fn a_canal_face_whose_edges_lie_off_it_measures_the_area_their_foot_points_bound() {
    const LIFT: f64 = 0.02;
    for nurbs in [
        ANALYTIC,
        NurbsWall {
            support: true,
            face: true,
        },
    ] {
        let (mut ir, fillet) = ring_corner([0.0, 0.0], nurbs, LIFT);
        for edge in &mut ir.geometry.edges {
            edge.tolerance = cadmpeg_ir::scalar::PositiveLength::new(2.0 * LIFT);
        }
        let faces = measure(&ir, &all_faces());
        let area = faces
            .faces()
            .iter()
            .find(|face| face.face == fillet)
            .map(|face| face.measures().area().clone())
            .expect("the fillet row");
        let (expected, _) = ring_corner_truth();
        assert_measured(&area, expected, expected);
    }
}

#[test]
fn a_canal_face_takes_its_normal_sign_from_its_boundary_without_extent_search() {
    use crate::boundary::FaceFrame;
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::surface::Chart;
    use crate::canonical::Carrier;
    use crate::context::{Eval, Work};
    use crate::edges::measure_edge;
    use crate::extent::boundary_parameter_ranges;
    use crate::owners::Owners;
    use crate::report::NormalReading;
    use crate::test_support::builders::service_context;
    use crate::tolerance::allowance;

    let (mut ir, fillet) = plane_corner([0.0, 0.0], false);
    let spine = ir
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id.as_str().contains("spine"))
        .expect("spine curve");
    spine.geometry = cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(
        NurbsCurve::new(
            3,
            vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            NurbsPoles3::from_lanes(
                vec![
                    Point3::new(BALL, 0.0, BALL),
                    Point3::new(BALL, 150.0, BALL),
                    Point3::new(BALL, 50.0, BALL),
                    Point3::new(BALL, 30.0, BALL),
                ],
                None,
            )
            .unwrap(),
            false,
        )
        .unwrap(),
    ));
    ir.finalize();

    let ctx = service_context();
    let owners = Owners::new(&ir);
    let face = owners.face(&fillet).expect("fillet face");
    let surface = owners.surface(face.surface.as_str()).expect("surface");
    let placement = Placement::identity();
    let carrier = Carrier::resolve_in(&owners, surface, placement).expect("carrier");
    let raw_chart = carrier.chart().expect("chart").clone();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let Chart::Canal(spine_settled) = raw_chart.clone().settled(&eval).expect("settled") else {
        panic!("expected canal chart");
    };
    assert!(
        !spine_settled.normal_reversed,
        "spine midpoint turns back and has negative blend angle"
    );

    let mut edges = crate::fast_map();
    for edge in &ir.geometry.edges {
        let edge_slice = pass.edge_slice();
        let edge_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &edge_slice,
        };
        let geom = measure_edge(&edge_eval, &owners, edge, &Ok(placement), Work::Row).unwrap();
        edges.insert(edge.id.as_str(), geom);
    }
    let frame = FaceFrame {
        owners: &owners,
        edges: &edges,
        face,
        chart: &raw_chart,
        body: placement,
        alpha: allowance(ir.tolerances.linear.get(), []),
    };
    let resolved = frame.resolve(&eval).expect("resolved boundary");

    let [fast_pass, slow_pass] = [PassAllowance::new(1 << 24), PassAllowance::new(1 << 24)];
    let [fast_slice, slow_slice] = [fast_pass.face_slice(), slow_pass.face_slice()];
    let mid = crate::face::boundary_u_midpoint(
        &Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &fast_slice,
        },
        &raw_chart,
        &resolved,
    )
    .expect("midpoint")
    .expect("non-empty boundary");
    let [range_u, _] = boundary_parameter_ranges(
        &Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &slow_slice,
        },
        &raw_chart,
        &resolved,
    )
    .expect("ranges");
    assert!((mid - 0.5 * (range_u.min + range_u.max)).abs() < 1.0e-9);
    assert!(
        fast_pass.used() < slow_pass.used(),
        "endpoint midpoint work {} should be strictly below extent search work {}",
        fast_pass.used(),
        slow_pass.used()
    );

    let faces = measure(&ir, &all_faces());
    let row = faces
        .faces()
        .iter()
        .find(|row| row.face == fillet)
        .expect("fillet row");
    assert_eq!(row.orientation.declared_normal, NormalReading::Surface);
    assert_eq!(row.orientation.consistent, Some(true));
    let bodies = measure(&ir, &Selection::default());
    let volume = bodies.bodies()[0].volume().clone().expect("a volume row");
    let expected_volume = LENGTH * BALL * BALL * (1.0 - PI / 4.0);
    assert_measured(&volume, expected_volume, expected_volume);
    ctx.finish_session().expect("session");
}

#[test]
fn a_single_closed_edge_on_a_canal_face_falls_back_to_interior_midpoint() {
    use crate::boundary::FaceFrame;
    use crate::budget::PassAllowance;
    use crate::cached_values::Placement;
    use crate::canonical::Carrier;
    use crate::context::{Eval, Work};
    use crate::edges::measure_edge;
    use crate::owners::Owners;
    use crate::test_support::builders::service_context;
    use crate::tolerance::allowance;
    use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds};

    let mut builder = Builder::new();
    let segments = 64_u32;
    let point_at = |i: u32| {
        let phi = 2.0 * PI * f64::from(i) / f64::from(segments);
        let t = 0.5 - 0.15 * phi.cos();
        let s = 0.5 + 0.2 * phi.sin();
        let theta = s * FRAC_PI_2;
        Point3::new(
            BALL * (1.0 - theta.sin()),
            LENGTH * t,
            BALL * (1.0 - theta.cos()),
        )
    };
    let start = point_at(0);
    let v0 = builder.vertex([start.x, start.y, start.z]);
    let v_tmp = builder.vertex([start.x + 1.0, start.y, start.z]);
    let mut knots = Vec::with_capacity(usize::try_from(segments).unwrap() + 3);
    knots.push(0.0);
    for i in 0..=segments {
        knots.push(f64::from(i) / f64::from(segments));
    }
    knots.push(1.0);
    let poles: Vec<Point3> = (0..segments)
        .map(point_at)
        .chain(std::iter::once(start))
        .collect();
    let edge = builder.line(&v0, &v_tmp);
    let floor = builder.plane([0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
    let wall = builder.plane([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let fillet = builder.plane([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
    let fillet_face = builder.face(
        &fillet,
        Sense::Reversed,
        &[vec![(edge.clone(), Sense::Forward)]],
        true,
    );
    let mut ir = builder.finish(BodyKind::Sheet);
    let loop_curve = add_curve(
        &mut ir,
        "closed_loop",
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                knots,
                NurbsPoles3::from_lanes(poles, None).unwrap(),
                false,
            )
            .unwrap(),
        ),
    );
    let edge_rec = ir
        .geometry
        .edges
        .iter_mut()
        .find(|e| e.id == edge)
        .expect("closed edge");
    let old_curve = match &edge_rec.carrier {
        EdgeCarrier::Curve(id) | EdgeCarrier::Bounded(id, _) => Some(id.clone()),
        _ => None,
    };
    edge_rec.carrier = EdgeCarrier::new(Some(loop_curve), Some([0.0, 1.0])).unwrap();
    edge_rec.ends = Some(EdgeEnds {
        start: v0.clone(),
        end: v0,
    });
    edge_rec.tolerance = cadmpeg_ir::scalar::PositiveLength::new(0.01);
    if let Some(old_curve) = old_curve {
        ir.geometry.curves.retain(|c| c.id != old_curve);
    }
    ir.geometry.vertices.retain(|v| v.id != v_tmp);
    let spine = add_curve(
        &mut ir,
        "spine",
        SolvedCurveGeometry::Nurbs(
            NurbsCurve::new(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                NurbsPoles3::from_lanes(
                    vec![
                        Point3::new(BALL, 0.0, BALL),
                        Point3::new(BALL, LENGTH, BALL),
                    ],
                    None,
                )
                .unwrap(),
                false,
            )
            .unwrap(),
        ),
    );
    make_blend(&mut ir, &fillet, [(&floor, false), (&wall, false)], &spine);
    ir.finalize();

    let ctx = service_context();
    let owners = Owners::new(&ir);
    let face = owners.face(fillet_face.as_str()).expect("fillet face");
    let surface = owners.surface(face.surface.as_str()).expect("surface");
    let placement = Placement::identity();
    let carrier = Carrier::resolve_in(&owners, surface, placement).expect("carrier");
    let raw_chart = carrier.chart().expect("chart").clone();
    let pass = PassAllowance::new(1 << 24);
    let slice = pass.face_slice();
    let eval = Eval {
        ctx: &ctx,
        index: &owners.index,
        work: &slice,
    };
    let mut edges = crate::fast_map();
    for edge in &ir.geometry.edges {
        let edge_slice = pass.edge_slice();
        let edge_eval = Eval {
            ctx: &ctx,
            index: &owners.index,
            work: &edge_slice,
        };
        let geom = measure_edge(&edge_eval, &owners, edge, &Ok(placement), Work::Row).unwrap();
        edges.insert(edge.id.as_str(), geom);
    }
    let frame = FaceFrame {
        owners: &owners,
        edges: &edges,
        face,
        chart: &raw_chart,
        body: placement,
        alpha: allowance(ir.tolerances.linear.get(), [0.01]),
    };
    let resolved = frame.resolve(&eval).expect("resolved boundary");
    let resolution = match &raw_chart {
        crate::canonical::surface::Chart::Canal(canal) => canal.parameter_resolution()[0],
        _ => panic!("expected canal chart"),
    };
    let pieces = &resolved.loops[0].outcome.as_ref().unwrap().pieces;
    assert!(
        pieces.iter().any(|piece| !piece.synthesized()),
        "expected the closed curve piece"
    );
    let mut bounds: Option<[f64; 2]> = None;
    for piece in pieces {
        for uv in [
            piece.start_uv(&eval, &raw_chart).expect("start_uv"),
            piece.end_uv(&eval, &raw_chart).expect("end_uv"),
        ] {
            bounds = Some(match bounds {
                Some([lo, hi]) => [lo.min(uv[0]), hi.max(uv[0])],
                None => [uv[0], uv[0]],
            });
        }
    }
    let [min_u, max_u] = bounds.expect("non-empty boundary");
    assert!(
        max_u - min_u <= resolution,
        "closed edge endpoints should stay within parameter resolution: {min_u}..{max_u} (res {resolution})"
    );
    let mid = crate::face::boundary_u_midpoint(&eval, &raw_chart, &resolved)
        .expect("midpoint")
        .expect("non-empty boundary");
    assert!(
        mid > 0.45 && mid < 0.55,
        "expected interior midpoint near 0.5 rather than edge vertex {min_u}, got {mid}"
    );
    ctx.finish_session().expect("session");
}
