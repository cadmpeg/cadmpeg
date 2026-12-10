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
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::{BodyKind, Sense};
use cadmpeg_ir::CadIr;

use crate::select::Selection;
use crate::test_support::builders::{assert_measured, measure, Builder, Circle, Frame};

const BALL: f64 = 3.0;
const LENGTH: f64 = 20.0;
const RADIUS: f64 = 10.0;

fn add_curve(ir: &mut CadIr, name: &str, geometry: SolvedCurveGeometry) -> CurveId {
    let id = CurveId::mint(format!("test:model:curve#{name}")).unwrap();
    ir.geometry.curves.push(Curve {
        id: id.clone(),
        geometry: CurveGeometry::Solved(geometry),
        parameter_range: None,
        source_object: None,
    });
    id
}

/// Replace the geometry of `surface` by the blend of radius `BALL` between
/// `supports`, each with its reversal, along `spine`.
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

/// The corner material between the floor `z = 0`, the wall `x = 0` and the
/// fillet of radius `BALL` along `+y` over `[0, LENGTH]`, whose ball
/// centres run on `(BALL, y, BALL)`. The spine runs on
/// `(BALL + shift[0], y, BALL + shift[1])`; with `nurbs_floor` the floor
/// support is a bilinear NURBS patch.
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

/// The corner material over the quarter turn from `+x` to `+y` between the
/// floor `z = 0`, the inside of the wall of radius `RADIUS` about `+z` and
/// the fillet of radius `BALL`, whose ball centres run on the circle of
/// radius `RADIUS − BALL` at height `BALL`. The spine is the coaxial circle
/// of radius `RADIUS − BALL + shift[0]` at height `BALL + shift[1]`. With
/// `nurbs.support` the blend's wall support, and with `nurbs.face` the wall
/// face's carrier, is a rational NURBS quarter cylinder.
fn ring_corner(shift: [f64; 2], nurbs: NurbsWall) -> (CadIr, String) {
    let (b, r) = (BALL, RADIUS);
    let rho = r - b;
    let mut builder = Builder::new();
    let floor_start = builder.vertex([rho, 0.0, 0.0]);
    let floor_end = builder.vertex([0.0, rho, 0.0]);
    let wall_start = builder.vertex([r, 0.0, b]);
    let wall_end = builder.vertex([0.0, r, b]);
    let corner_start = builder.vertex([r, 0.0, 0.0]);
    let corner_end = builder.vertex([0.0, r, 0.0]);
    let quarter = [0.0, FRAC_PI_2];
    let floor_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0; 3]),
            radius: rho,
        },
        quarter,
        &floor_start,
        &floor_end,
    );
    let wall_rail = builder.arc(
        Circle {
            frame: Frame::z_up([0.0, 0.0, b]),
            radius: r,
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
            radius: b,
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
            radius: b,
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

/// Which of the ring corner's wall support and wall face is a NURBS quarter
/// cylinder.
#[derive(Clone, Copy)]
struct NurbsWall {
    support: bool,
    face: bool,
}

const ANALYTIC: NurbsWall = NurbsWall {
    support: false,
    face: false,
};

/// The fillet's area and the body's volume of the plane corner.
fn plane_corner_truth() -> (f64, f64) {
    let b = BALL;
    (FRAC_PI_2 * b * LENGTH, LENGTH * b * b * (1.0 - PI / 4.0))
}

/// The fillet's area and the body's volume of the ring corner: the
/// quarter-tube of the torus with major radius `RADIUS − BALL`, and the
/// quarter turn of the corner section by Pappus.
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

/// The area of face `fillet` and the body's volume of `ir`.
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

/// A fixture's name, its document with the blend face's ID, and its
/// closed-form `(area, volume)`.
type Fixture = (&'static str, (CadIr, String), (f64, f64));

/// Every fixture.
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
            ring_corner([0.0, 0.0], ANALYTIC),
            ring_corner_truth(),
        ),
        (
            "ring-shifted-spine",
            ring_corner([2.0, 1.0], ANALYTIC),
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
            ),
            ring_corner_truth(),
        ),
    ]
}

/// Writes every fixture as CADIR JSON into the directory named by
/// `CANAL_SOLIDS_DIR`, and prints each measured area and volume with its
/// stated error against the closed form.
#[test]
#[ignore = "writes evidence fixtures"]
fn canal_solid_evidence() {
    let dir = std::env::var("CANAL_SOLIDS_DIR").ok();
    if let Some(dir) = &dir {
        let rods = super::procedural::crossed_rod_round();
        let bytes = cadmpeg_core::serde_erase::to_json_vec(&rods).unwrap();
        std::fs::write(format!("{dir}/crossed-rods.cadir.json"), bytes).unwrap();
    }
    for (name, (ir, fillet), (area, volume)) in fixtures() {
        if let Some(dir) = &dir {
            let bytes = cadmpeg_core::serde_erase::to_json_vec(&ir).unwrap();
            std::fs::write(format!("{dir}/{name}.cadir.json"), bytes).unwrap();
        }
        let (measured_area, measured_volume) = fillet_and_volume(&ir, &fillet);
        for (what, quantity, truth) in [
            ("area", measured_area, area),
            ("volume", measured_volume, volume),
        ] {
            if quantity.measured().is_none() {
                println!("EVIDENCE {name} {what} unavailable {quantity:?}");
                continue;
            }
            let value = crate::test_support::builders::value(&quantity);
            let error = quantity
                .measured()
                .map_or(f64::NAN, |m| m.numeric_error().get());
            println!(
                "EVIDENCE {name} {what} value={value:.17e} truth={truth:.17e} rel={:.3e} stated_rel={:.3e}",
                (value - truth).abs() / truth,
                error / truth
            );
        }
    }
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
