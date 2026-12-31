// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_ir::design::evaluation::HeldState;
use cadmpeg_ir::design::feature::Feature;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{NameEntry, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Picks, SketchRegion};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::scalar::{FinitePoint2, UnitVector3};
use cadmpeg_ir::topology::LoopBoundary;
use cadmpeg_test_support::design::{
    circle, cube, feature_id, frame, line, polygon, push_extrusion, push_sketch,
};

use super::Caps;

fn faces_at(ir: &CadIr, z: f64) -> Vec<FaceId> {
    let geometry = &ir.geometry;
    let points = geometry
        .points
        .iter()
        .map(|point| (&point.id, point.position().get()))
        .collect::<HashMap<_, _>>();
    let vertex_z = geometry
        .vertices
        .iter()
        .map(|vertex| (&vertex.id, points[&vertex.point].z))
        .collect::<HashMap<_, _>>();
    let edges = geometry
        .edges
        .iter()
        .map(|edge| (&edge.id, edge))
        .collect::<HashMap<_, _>>();
    let coedges = geometry
        .coedges
        .iter()
        .map(|coedge| (&coedge.id, &coedge.edge))
        .collect::<HashMap<_, _>>();
    let mut at = HashSet::new();
    let mut off = HashSet::new();
    for record in &geometry.loops {
        let LoopBoundary::Ring(ring) = &record.boundary else {
            continue;
        };
        for coedge in ring.coedges() {
            let ends = edges[coedges[coedge]]
                .ends
                .as_ref()
                .expect("cube edges end");
            for vertex in [&ends.start, &ends.end] {
                if (vertex_z[vertex] - z).abs() < 1e-9 {
                    at.insert(record.face.clone());
                } else {
                    off.insert(record.face.clone());
                }
            }
        }
    }
    at.difference(&off).cloned().collect()
}

fn end_face(producer: i64, end: i64) -> NameEntry {
    NameEntry {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Integers(vec![40, producer, 1, 0, end, 100_000]),
        }),
        ..NameEntry::new()
    }
}

fn extruded_cube(curves: Vec<PlanarCurve>) -> CadIr {
    let mut ir = cube();
    push_sketch(&mut ir, "Profile", frame(UnitVector3::Z_AXIS), curves);
    push_extrusion(&mut ir, "Boss", "Profile", Boolean::NewBody, 10.0);
    ir
}

fn side_faces(ir: &CadIr, caps_faces: &[FaceId]) -> Vec<FaceId> {
    ir.geometry
        .faces
        .iter()
        .map(|face| face.id.clone())
        .filter(|face| !caps_faces.contains(face))
        .collect()
}

fn named_side_faces(sides: &[FaceId]) -> BTreeMap<EntityRef, NameEntry> {
    sides
        .iter()
        .zip(1..)
        .map(|(face, local)| (EntityRef::Face(face.clone()), side_face(7, local)))
        .collect()
}

fn held(ir: &CadIr, names: BTreeMap<EntityRef, NameEntry>) -> HeldState {
    HeldState {
        names,
        ..HeldState::new(ir.geometry.clone())
    }
}

fn square_generators(ir: &CadIr) -> HashMap<(u32, u32), SketchEntityId> {
    (1..=4_u32)
        .zip(ir.design.sketch_entities.iter().take(4))
        .map(|(local, entity)| ((7, local), entity.id.clone()))
        .collect()
}

fn caps_of<'a>(ir: &'a CadIr, generators: &'a HashMap<(u32, u32), SketchEntityId>) -> Caps<'a> {
    Caps {
        sketches: &ir.design.sketches,
        entities: &ir.design.sketch_entities,
        producers: HashMap::from([(feature_id("Boss"), 7)]),
        generators,
        evaluated_ends: NO_ENDS.get_or_init(HashMap::new),
    }
}

static NO_ENDS: std::sync::OnceLock<HashMap<SketchEntityId, [FinitePoint2; 2]>> =
    std::sync::OnceLock::new();

fn boss(ir: &CadIr) -> &Feature {
    ir.design
        .features
        .iter()
        .find(|feature| feature.id == feature_id("Boss"))
        .unwrap()
}

#[track_caller]
fn sole_region<O: MemberOrder + std::fmt::Debug>(picks: &Picks<O>) -> &SketchRegion {
    let Picks::Named(picks) = picks else {
        panic!("named picks");
    };
    let [pick] = picks.as_slice() else {
        panic!("one region: {picks:?}");
    };
    let PickTarget::SketchRegion { region, .. } = &pick.target else {
        panic!("a region pick: {:?}", pick.target);
    };
    region
}

#[test]
fn the_caps_of_an_extrusion_in_its_state_pick_the_regions_they_bound() {
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend([
        line([10.0, 0.0], [14.0, 0.0]),
        line([14.0, 0.0], [14.0, 10.0]),
        line([14.0, 10.0], [10.0, 10.0]),
    ]);
    let ir = extruded_cube(curves);
    let mut names = BTreeMap::new();
    for (z, end) in [(0.0, 0), (10.0, 1)] {
        let faces = faces_at(&ir, z);
        let [face] = faces.as_slice() else {
            panic!("one face at {z}");
        };
        names.insert(EntityRef::Face(face.clone()), end_face(7, end));
    }
    let state = held(&ir, names);
    let generators = HashMap::new();
    let caps = caps_of(&ir, &generators);
    let boss = boss(&ir);

    let picks = caps
        .regions(boss, &state)
        .unwrap()
        .expect("the caps bound one region");
    let region = sole_region(&picks.picks);
    assert_eq!(region.outer.len(), 4);
    assert!(region.holes.is_empty());

    let other = Caps {
        producers: HashMap::from([(feature_id("Boss"), 8)]),
        ..caps
    };
    assert!(other.regions(boss, &state).unwrap().is_none());
}

fn side_face(producer: i64, local: i64) -> NameEntry {
    NameEntry {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("sldprt"),
            value: NativeNameValue::Integers(vec![74, producer, 1, 0, local]),
        }),
        ..NameEntry::new()
    }
}

#[test]
fn the_side_faces_of_an_extrusion_in_its_state_pick_the_regions_their_curves_bound() {
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend([
        line([10.0, 0.0], [14.0, 0.0]),
        line([14.0, 0.0], [14.0, 10.0]),
        line([14.0, 10.0], [10.0, 10.0]),
    ]);
    let ir = extruded_cube(curves);
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let sides = side_faces(&ir, &caps_faces);
    assert_eq!(sides.len(), 4);
    let names = named_side_faces(&sides);
    let state = held(&ir, names);
    let square = square_generators(&ir);
    let caps = caps_of(&ir, &square);
    let boss = boss(&ir);

    let picks = caps
        .regions(boss, &state)
        .unwrap()
        .expect("the side curves bound one region");
    let region = sole_region(&picks.picks);
    assert_eq!(region.outer.len(), 4);

    let elsewhere = square
        .keys()
        .map(|&(producer, local)| {
            (
                (producer, local + 10),
                ir.design.sketch_entities[0].id.clone(),
            )
        })
        .collect::<HashMap<_, _>>();
    let unnamed = Caps {
        generators: &elsewhere,
        ..caps
    };
    assert!(unnamed.regions(boss, &state).unwrap().is_none());
}

#[test]
fn a_separate_region_without_side_faces_does_not_show_the_extrusion_left_it_out() {
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.extend(polygon(&[
        [20.0, 0.0],
        [24.0, 0.0],
        [24.0, 4.0],
        [20.0, 4.0],
    ]));
    let ir = extruded_cube(curves);
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let names = named_side_faces(&side_faces(&ir, &caps_faces));
    let state = held(&ir, names);
    let square = square_generators(&ir);
    let caps = caps_of(&ir, &square);
    let boss = boss(&ir);
    assert!(caps.regions(boss, &state).unwrap().is_none());
}

#[test]
fn a_side_face_whose_curve_is_not_joined_leaves_the_side_curves_incomplete() {
    let mut curves = polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]);
    curves.push(circle([5.0, 5.0], 2.0));
    let ir = extruded_cube(curves);
    let caps_faces = [faces_at(&ir, 0.0), faces_at(&ir, 10.0)].concat();
    let sides = side_faces(&ir, &caps_faces);
    assert_eq!(sides.len(), 4);
    let mut names = named_side_faces(&sides);
    names.insert(EntityRef::Face(caps_faces[0].clone()), side_face(7, 5));
    let state = held(&ir, names);
    let square = square_generators(&ir);
    let caps = caps_of(&ir, &square);
    let boss = boss(&ir);
    assert!(caps.regions(boss, &state).unwrap().is_none());
}

#[test]
fn curve_through_respects_arc_sweep_and_supports_ellipse_and_nurbs() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::{Angle, FinitePoint2, PositiveLength, UnitVector2};
    use cadmpeg_test_support::ids::mint;

    let arc_id = mint::<SketchEntityId>("synthetic:test:entity#arc");
    let lower_arc = PlanarCurve::Arc {
        center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        radius: PositiveLength::new(10.0).unwrap(),
        start: Angle::new(std::f64::consts::PI).unwrap(),
        end: Angle::new(std::f64::consts::TAU).unwrap(),
    };
    let curves = HashMap::from([(&arc_id, &lower_arc)]);
    let upper = [
        std::f64::consts::FRAC_PI_4,
        std::f64::consts::FRAC_PI_2,
        3.0 * std::f64::consts::FRAC_PI_4,
    ]
    .into_iter()
    .map(|theta| (10.0 * theta.cos(), 10.0 * theta.sin(), 0.0));
    assert_eq!(super::curve_through(upper, &curves, &HashMap::new()), None);

    let ellipse_id = mint::<SketchEntityId>("synthetic:test:entity#ellipse");
    let ellipse = PlanarCurve::Ellipse {
        center: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [
            PositiveLength::new(10.0).unwrap(),
            PositiveLength::new(5.0).unwrap(),
        ],
        range: Some([
            Angle::new(0.0).unwrap(),
            Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
        ]),
    };
    let ellipse_curves = HashMap::from([(&ellipse_id, &ellipse)]);
    let on_ellipse = [0.0, 0.5, 1.0, std::f64::consts::FRAC_PI_2]
        .into_iter()
        .map(|t| (10.0 * t.cos(), 5.0 * t.sin(), 0.0));
    assert_eq!(
        super::curve_through(on_ellipse, &ellipse_curves, &HashMap::new()),
        Some(&ellipse_id)
    );

    let spline_id = mint::<SketchEntityId>("synthetic:test:entity#spline");
    let nurbs = PcurveNurbs::from_lanes(
        1,
        vec![0.0, 0.0, 1.0, 1.0],
        vec![Point2::new(0.0, 0.0), Point2::new(10.0, 10.0)],
        None,
        false,
    )
    .unwrap();
    let spline = PlanarCurve::Nurbs(nurbs);
    let spline_curves = HashMap::from([(&spline_id, &spline)]);
    let on_spline = [0.0, 0.5, 1.0]
        .into_iter()
        .map(|t| (10.0 * t, 10.0 * t, 0.0));
    assert_eq!(
        super::curve_through(on_spline, &spline_curves, &HashMap::new()),
        Some(&spline_id)
    );
}

#[test]
fn a_spline_without_end_knots_is_told_from_a_longer_line_by_its_ends() {
    use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FinitePoint2;
    use cadmpeg_test_support::ids::mint;

    let point = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
    let spline_id = mint::<SketchEntityId>("synthetic:test:entity#spline");
    let spline = PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            1,
            vec![0.0, 1.0, 2.0, 3.0],
            vec![Point2::new(0.0, 0.0), Point2::new(10.0, 10.0)],
            None,
            false,
        )
        .unwrap(),
    );
    let line_id = mint::<SketchEntityId>("synthetic:test:entity#line");
    let line = PlanarCurve::Line {
        start: point(0.0, 0.0),
        end: point(20.0, 20.0),
    };
    let curves = HashMap::from([(&spline_id, &spline), (&line_id, &line)]);
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let ends = spline.evaluated_ends(&ctx).unwrap().unwrap();
    let evaluated = HashMap::from([(spline_id.clone(), ends)]);
    let through = [(0.0, 0.0, 0.0), (10.0, 10.0, 0.0), (5.0, 5.0, 0.0)];
    assert_eq!(
        super::curve_through(through.into_iter(), &curves, &evaluated),
        Some(&spline_id)
    );
}
