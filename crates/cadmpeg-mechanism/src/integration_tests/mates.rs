// SPDX-License-Identifier: Apache-2.0
//! The joints that mates leave. The geometry is stated in the coordinates of
//! the document, and each expected joint follows from it.

use cadmpeg_ir::design::construction::{AxisValue, Construction, PlaneValue, Relation};
use cadmpeg_ir::design::ops::shared::{AxisLimits, TangentContact};
use cadmpeg_ir::design::selection::{PickContext, Picks, Witness};
use cadmpeg_ir::geometry::analytic::{ConeSurface, CylinderSurface, SphereSurface};
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{
    Angle, Length, NonNegativeLength, NonZeroLength, OrthonormalFrame3, PositiveLength,
    PositiveReal, UnitVector3,
};

use cadmpeg_test_support::design::push_length;

use super::*;

type Triple = [f64; 3];

const X: Triple = [1.0, 0.0, 0.0];
const Y: Triple = [0.0, 1.0, 0.0];
const Z: Triple = [0.0, 0.0, 1.0];
const DOWN: Triple = [0.0, 0.0, -1.0];

#[derive(Clone, Copy)]
enum Shape {
    Plane(Triple, Triple),
    Axis(Triple, Triple),
    Point(Triple),
    /// A cylinder face about an axis, which the mate relates itself.
    Round(Triple, Triple),
    /// The axis of a cylinder face.
    Bore(Triple, Triple),
    /// A sphere face about a point, which the mate relates itself.
    Globe(Triple),
    /// A face about an axis whose surface the source does not state.
    Vague(Triple, Triple),
    /// The axis of a cone of 45 degrees with its apex at a point, whose face
    /// starts this far from the apex.
    Cone(Triple, f64),
    /// The axis of a cone of 0 degrees.
    Straight(Triple),
}
use Shape::{Axis, Bore, Cone, Globe, Plane, Point, Round, Straight, Vague};

fn point(at: Triple) -> Point3 {
    Point3::new(at[0], at[1], at[2])
}

/// `shape` on the component `key`, `""` for the root definition.
fn connector(ir: &CadIr, key: &str, shape: Shape) -> JointConnector {
    let placement = ir
        .model
        .occurrences
        .iter()
        .find(|placed| !key.is_empty() && placed.id == occurrence(key))
        .map_or(Transform::identity(), |placed| placed.transform.unwrap());
    let inside = placement.try_inverse_affine().unwrap();
    let at = |at| inside.apply_point(point(at)).unwrap();
    let way = |way| {
        let way = inside.apply_vector(Vector3::from(way)).unwrap();
        UnitVector3::normalized(way.get()).unwrap()
    };
    let context =
        (!key.is_empty()).then(|| PickContext::Occurrence([occurrence(key)].into_iter().collect()));
    let (origin, direction) = match shape {
        Plane(at, along)
        | Axis(at, along)
        | Round(at, along)
        | Bore(at, along)
        | Vague(at, along) => (at, Some(way(along))),
        Point(at) | Globe(at) => (at, None),
        Cone([x, y, z], from) => ([x, y, z + from], Some(way(Z))),
        Straight(at) => (at, Some(way(Z))),
    };
    let framed =
        |axis: UnitVector3| OrthonormalFrame3::from_units(axis, axis.derived_reference()).unwrap();
    let cone = |axis, radius, half_angle| {
        InlineSurface::Cone(ConeSurface::new(
            at(origin),
            framed(axis),
            NonNegativeLength::new(radius).unwrap(),
            PositiveReal::ONE,
            Angle::new(half_angle).unwrap(),
        ))
    };
    let surface =
        match (shape, direction) {
            (Round(..) | Bore(..), Some(axis)) => Some(InlineSurface::Cylinder(
                CylinderSurface::new(at(origin), framed(axis), PositiveLength::new(2.0).unwrap()),
            )),
            (Cone(_, radius), Some(axis)) => Some(cone(axis, radius, std::f64::consts::FRAC_PI_4)),
            (Straight(_), Some(axis)) => Some(cone(axis, 1.0, 0.0)),
            (Globe(_), _) => Some(InlineSurface::Sphere(SphereSurface::new(
                at(origin),
                framed(UnitVector3::Z_AXIS),
                NonZeroLength::new(2.0).unwrap(),
            ))),
            _ => None,
        };
    let pick = Picked {
        context,
        witness: Some(Witness {
            point: Some(at(origin)),
            direction,
            surface,
            ..Witness::default()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    };
    let pick = OrderedSelection::one(Anchor::Current, pick);
    let on = Some(Relation::Coincident);
    let origin = at(origin);
    match (shape, direction) {
        (Plane(..), Some(normal)) => {
            let plane = PlaneValue {
                origin,
                normal,
                x_axis: normal.derived_reference(),
            };
            JointConnector::Plane(Construction::on_pick(on, pick, Some(plane)))
        }
        (Axis(..) | Bore(..) | Cone(..) | Straight(..), Some(direction)) => {
            let axis = AxisValue { origin, direction };
            JointConnector::Axis(Construction::on_pick(on, pick, Some(axis)))
        }
        (Point(_), _) => JointConnector::Point(Construction::on_pick(on, pick, Some(origin))),
        _ => JointConnector::Entity(pick),
    }
}

fn mate(ir: &mut CadIr, key: &str, kind: JointKind, sides: [(&str, Shape); 2]) {
    let sides = sides.map(|(on, shape)| connector(ir, on, shape));
    let joint = Joint::new(sides, kind);
    relate(ir, "", key, FeatureOperation::Joint(Box::new(joint)));
}

fn coincident() -> JointKind {
    JointKind::Coincident { offset: None }
}

fn concentric() -> JointKind {
    JointKind::Concentric
}

fn distance(value: Option<f64>) -> JointKind {
    JointKind::Distance {
        distance: value.map(|value| Dimension::Literal(Length::new(value).unwrap())),
        limits: None,
    }
}

fn tangent() -> JointKind {
    JointKind::Tangent { contact: None }
}

fn insert(offset: Option<f64>) -> JointKind {
    JointKind::Insert {
        offset: offset.map(|offset| Dimension::Literal(Length::new(offset).unwrap())),
    }
}

fn angle(degrees: f64) -> JointKind {
    JointKind::Angle {
        angle: Some(Dimension::Literal(
            Angle::new(degrees.to_radians()).unwrap(),
        )),
        limits: None,
    }
}

/// A joint that the crate adds: its motion, its limits, the keys of its two
/// components, and where each of its frames is in the document, which is one
/// place.
struct Found {
    motion: JointMotion,
    limits: Vec<AxisLimits>,
    on: [String; 2],
    frame: Transform,
}

fn found(ir: &CadIr) -> Vec<Found> {
    let place = |id: &OccurrenceId| {
        let mut placed = ir.model.occurrences.iter();
        placed.find(|placed| placed.id == *id)?.transform
    };
    ir.design
        .features
        .iter()
        .filter(|feature| feature.id.as_str().starts_with("mechanism:"))
        .map(|feature| {
            let FeatureOperation::Joint(joint) = &feature.definition.operation else {
                panic!("a joint");
            };
            let JointKind::Motion { motion, limits, .. } = &joint.kind else {
                panic!("a motion");
            };
            let [first, second] = joint.placed_frames(place).unwrap();
            assert!(first.agrees_with(second, 1e-9, 1e-9));
            let on = joint.connectors.each_ref().map(|connector| {
                let path = connector.component_path();
                let last = path.and_then(|path| path.last_occurrence_id());
                last.map_or("", |id| id.as_str().rsplit('#').next().unwrap())
                    .to_owned()
            });
            Found {
                motion: motion.clone(),
                limits: limits.clone(),
                on,
                frame: first,
            }
        })
        .collect()
}

/// Whether the line through the origin of `frame` along its z axis is the one
/// through `at` along `way`, in either sense.
fn on_line(frame: &Transform, at: Triple, way: Triple) -> bool {
    let axis = frame.linear_columns()[2].get();
    let origin = frame.apply_point(Point3::new(0.0, 0.0, 0.0)).unwrap();
    let way = Vector3::from(way);
    let off = origin.get().vector_from(point(at)).cross(way).norm();
    axis.cross(way).norm() < 1e-9 && off < 1e-9
}

/// The one joint that `mates` leave between the cubes `a` and `b`.
fn sole(mates: &[(JointKind, Shape, Shape)]) -> Found {
    let mut ir = pair();
    for (index, (kind, first, second)) in mates.iter().enumerate() {
        let key = format!("mate-{index}");
        mate(&mut ir, &key, kind.clone(), [("a", *first), ("b", *second)]);
    }
    assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
    let mut found = found(&ir);
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// The reports on `mates`, which leave no joint.
fn none(mates: &[(JointKind, Shape, Shape)]) -> Vec<String> {
    let mut ir = pair();
    for (index, (kind, first, second)) in mates.iter().enumerate() {
        let key = format!("mate-{index}");
        mate(&mut ir, &key, kind.clone(), [("a", *first), ("b", *second)]);
    }
    let losses = complete(&mut ir, Some(1000.0));
    assert!(found(&ir).is_empty());
    codes(&losses)
}

const PIN: Triple = [20.0, 5.0, 3.0];

fn pin() -> (JointKind, Shape, Shape) {
    let along = [20.0, 5.0, 40.0];
    (concentric(), Axis(PIN, Z), Axis(along, DOWN))
}

fn seat() -> (JointKind, Shape, Shape) {
    let far = [-7.0, 80.0, 13.0];
    (coincident(), Plane([1.0, 1.0, 13.0], Z), Plane(far, DOWN))
}

#[test]
fn a_plane_on_a_plane_leaves_a_planar_joint() {
    let joint = sole(&[seat()]);
    assert_eq!(joint.motion, JointMotion::Planar { axis: FrameAxis::Z });
    assert!(joint.limits.is_empty());
    assert_eq!(joint.on, ["a", "b"]);
    let normal = joint.frame.linear_columns()[2].get();
    assert!(normal.cross(Vector3::from(Z)).norm() < 1e-9);
}

#[test]
fn an_axis_on_an_axis_leaves_a_cylindrical_joint_about_it() {
    let joint = sole(&[pin()]);
    let motion = JointMotion::Cylindrical { axis: FrameAxis::Z };
    assert_eq!(joint.motion, motion);
    assert!(on_line(&joint.frame, PIN, Z));
}

#[test]
fn a_pin_with_a_seat_is_a_hinge() {
    for mates in [[pin(), seat()], [seat(), pin()]] {
        let joint = sole(&mates);
        assert_eq!(joint.motion, JointMotion::Revolute { axis: FrameAxis::Z });
        assert!(on_line(&joint.frame, PIN, Z));
    }
}

#[test]
fn an_insert_is_a_hinge() {
    let above = [PIN[0], PIN[1], PIN[2] + 4.0];
    for mate in [
        (insert(None), Axis(PIN, Z), Axis(PIN, DOWN)),
        (insert(Some(4.0)), Axis(PIN, Z), Axis(above, DOWN)),
    ] {
        let joint = sole(&[mate]);
        assert_eq!(joint.motion, JointMotion::Revolute { axis: FrameAxis::Z });
        assert!(on_line(&joint.frame, PIN, Z));
    }
}

#[test]
fn a_pin_that_cannot_turn_slides() {
    let slider = JointMotion::Slider { axis: FrameAxis::Z };
    let locked = JointKind::ConcentricLocked;
    let second = [28.0, 5.0, 0.0];
    let side = Plane(PIN, X);
    let turned = Plane(PIN, [0.5, 0.75_f64.sqrt(), 0.0]);
    for mates in [
        vec![(locked, Axis(PIN, Z), Axis(PIN, Z))],
        vec![pin(), (concentric(), Axis(second, Z), Axis(second, Z))],
        vec![pin(), (JointKind::Parallel, side, side)],
        vec![pin(), (angle(60.0), side, turned)],
    ] {
        let joint = sole(&mates);
        assert_eq!(joint.motion, slider);
        let along = joint.frame.linear_columns()[2].get();
        assert!(along.cross(Vector3::from(Z)).norm() < 1e-9);
    }
}

#[test]
fn a_point_on_a_point_and_a_sphere_in_a_sphere_are_balls() {
    for mate in [
        (coincident(), Point(PIN), Point(PIN)),
        (concentric(), Globe(PIN), Globe(PIN)),
    ] {
        let joint = sole(&[mate]);
        assert_eq!(joint.motion, JointMotion::Ball);
        assert!(on_line(&joint.frame, PIN, Z));
    }
}

#[test]
fn two_planes_leave_a_slide_along_both() {
    let wall = (coincident(), Plane(PIN, Y), Plane(PIN, Y));
    let joint = sole(&[seat(), wall]);
    assert_eq!(joint.motion, JointMotion::Slider { axis: FrameAxis::Z });
    let along = joint.frame.linear_columns()[2].get();
    assert!(along.cross(Vector3::from(X)).norm() < 1e-9);
}

#[test]
fn a_seat_with_a_parallel_side_slides_without_a_turn() {
    let side = Plane(PIN, Y);
    let joint = sole(&[seat(), (JointKind::Parallel, side, side)]);
    assert_eq!(joint.motion, JointMotion::Planar { axis: FrameAxis::Z });
    let still = Some(Dimension::Literal(Angle::new(0.0).unwrap()));
    let [AxisLimits::Rotation {
        axis: FrameAxis::Z,
        limits: Some(limits),
        ..
    }] = joint.limits.as_slice()
    else {
        panic!("{:?}", joint.limits);
    };
    assert_eq!([&limits.min, &limits.max], [&still, &still]);
}

#[test]
fn a_pin_between_two_walls_is_a_pin_in_a_slot_of_the_part_with_the_walls() {
    let walls = |ir: &CadIr| [2.0, 8.0].map(|y| connector(ir, "a", Plane([PIN[0], y, PIN[2]], Y)));
    for (exchanged, seated) in [(false, false), (true, false), (false, true)] {
        let mut ir = pair();
        let (kind, base, top) = seat();
        let mut sides = [("a", base), ("b", top)];
        if exchanged {
            sides.reverse();
        }
        if seated {
            mate(&mut ir, "seat", kind.clone(), sides);
        }
        let width = JointKind::Width {
            pair: Box::new(walls(&ir)),
            mode: None,
        };
        let walls = connector(&ir, "a", Round([PIN[0], 2.0, PIN[2]], Y));
        let pin = connector(&ir, "b", Round(PIN, Z));
        let joint = Joint::new([walls, pin], width);
        relate(
            &mut ir,
            "",
            "width",
            FeatureOperation::Joint(Box::new(joint)),
        );
        if !seated {
            mate(&mut ir, "seat", kind, sides);
        }
        assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
        let found = found(&ir);
        let [joint] = found.as_slice() else {
            panic!("one joint");
        };
        let motion = JointMotion::PinSlot {
            axis: FrameAxis::Z,
            slide: FrameAxis::X,
        };
        assert_eq!(joint.motion, motion);
        assert_eq!(joint.on, ["a", "b"]);
        assert!(on_line(&joint.frame, PIN, Z));
        let slide = joint.frame.linear_columns()[0].get();
        assert!(slide.cross(Vector3::from(X)).norm() < 1e-9);
    }
}

#[test]
fn a_slot_that_is_not_square_to_its_pin_has_a_square_frame() {
    // Each mate holds within 0.0001 radians.
    let tilted = [8e-5, 0.0, 1.0];
    for (seat, axis) in [(tilted, Z), (Z, tilted)] {
        let mut ir = pair();
        let floor = Plane(PIN, seat);
        mate(&mut ir, "seat", coincident(), [("a", floor), ("b", floor)]);
        let walls = [2.0, 8.0].map(|y| connector(&ir, "a", Plane([PIN[0], y, PIN[2]], Y)));
        let width = JointKind::Width {
            pair: Box::new(walls),
            mode: None,
        };
        let walls = connector(&ir, "a", Round([PIN[0], 2.0, PIN[2]], Y));
        let joint = Joint::new([walls, connector(&ir, "b", Round(PIN, axis))], width);
        relate(
            &mut ir,
            "",
            "width",
            FeatureOperation::Joint(Box::new(joint)),
        );
        complete(&mut ir, Some(1000.0));
        let found = found(&ir);
        let [joint] = found.as_slice() else {
            panic!("one joint");
        };
        assert!(matches!(joint.motion, JointMotion::PinSlot { .. }));
        let [x, _, z] = joint.frame.linear_columns();
        assert!(x.get().dot(z.get()).abs() < 1e-12);
    }
}

#[test]
fn a_round_face_on_a_plane_with_two_ends_held_slides_along_the_plane() {
    let floor = Plane([0.0, 0.0, 1.0], Z);
    let end = Plane(PIN, X);
    let joint = sole(&[
        (tangent(), floor, Round(PIN, X)),
        (coincident(), end, end),
        (JointKind::Parallel, Plane(PIN, Y), Plane(PIN, Y)),
    ]);
    assert_eq!(joint.motion, JointMotion::Slider { axis: FrameAxis::Z });
    let along = joint.frame.linear_columns()[2].get();
    assert!(along.cross(Vector3::from(Y)).norm() < 1e-9);
}

#[test]
fn parts_that_mates_hold_in_all_directions_are_one_rigid_body() {
    let wall = |normal| (coincident(), Plane(PIN, normal), Plane(PIN, normal));
    let joint = sole(&[seat(), wall(X), wall(Y)]);
    assert_eq!(joint.motion, JointMotion::Rigid);
}

#[test]
fn a_mate_on_the_root_definition_or_on_a_grounded_part_holds_to_the_world() {
    let (hinge, base, top) = pin();
    let (seat, floor, bottom) = seat();
    let mut ir = pair();
    ground(&mut ir, "", "a");
    mate(&mut ir, "pin", hinge, [("b", top), ("", base)]);
    mate(&mut ir, "seat", seat, [("a", floor), ("b", bottom)]);
    assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
    let hinges: Vec<_> = found(&ir)
        .into_iter()
        .filter(|joint| joint.motion != JointMotion::Rigid)
        .collect();
    let [joint] = hinges.as_slice() else {
        panic!("one joint");
    };
    assert_eq!(joint.motion, JointMotion::Revolute { axis: FrameAxis::Z });
    assert_eq!(joint.on[1], "b");
    assert!(on_line(&joint.frame, PIN, Z));
}

#[test]
fn a_part_on_two_parts_that_mates_hold_together_has_one_joint() {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(20.0, 0.0, 0.0)),
        ("", "c", "spare", translation(40.0, 0.0, 0.0)),
    ]);
    let (hinge, base, top) = pin();
    let (rest, floor, bottom) = seat();
    mate(&mut ir, "pin", hinge, [("a", base), ("c", top)]);
    mate(&mut ir, "seat", rest, [("b", floor), ("c", bottom)]);
    for (key, normal) in [("x", X), ("y", Y), ("z", Z)] {
        let plane = Plane(PIN, normal);
        mate(&mut ir, key, coincident(), [("a", plane), ("b", plane)]);
    }
    assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
    assert_eq!(rigid(&ir), [("a".to_owned(), "b".to_owned())]);
    let hinges = found(&ir)
        .into_iter()
        .filter(|joint| joint.motion == JointMotion::Revolute { axis: FrameAxis::Z });
    assert_eq!(hinges.count(), 1);
}

#[test]
fn turned_and_scaled_components_keep_the_joint_where_the_mates_are() {
    let turned = quarter_turn_z(4.0, 5.0, 6.0);
    let mut ir = assembly(&[
        ("", "a", "cube", turned),
        ("", "b", "spare", scale_xyz(2.0, 2.0, 2.0)),
    ]);
    let (hinge, base, top) = pin();
    let (rest, floor, bottom) = seat();
    mate(&mut ir, "pin", hinge, [("a", base), ("b", top)]);
    mate(&mut ir, "seat", rest, [("a", floor), ("b", bottom)]);
    complete(&mut ir, Some(1000.0));
    let sides = cadmpeg_ir::queries::joint_sides::JointSides::new(&ir);
    let mut features = ir.design.features.iter();
    let feature = features
        .find(|feature| feature.id.as_str().starts_with("mechanism:"))
        .expect("a joint");
    let FeatureOperation::Joint(joint) = &feature.definition.operation else {
        panic!("a joint");
    };
    let pair = sides.of(feature, joint).expect("two sides");
    for side in &pair {
        let placed = sides.placement(side.component).unwrap();
        let frame = placed.compose(side.frame).unwrap();
        let origin = frame.apply_point(point([0.0; 3])).unwrap().get();
        assert!((origin.x - PIN[0]).abs() < 1e-9 && (origin.y - PIN[1]).abs() < 1e-9);
    }
}

#[test]
fn mates_that_leave_a_motion_of_no_joint_are_reported() {
    let far = [32.0, 5.0, 3.0];
    let crank = (distance(Some(12.0)), Axis(PIN, Z), Axis(far, Z));
    let turned = [0.0, 0.5, 0.75_f64.sqrt()];
    for mates in [
        // A roller that turns and rolls about another one.
        vec![crank, seat()],
        // Two slides and two turns.
        vec![(coincident(), Plane(PIN, Z), Point(PIN))],
        vec![(angle(30.0), Plane(PIN, Z), Plane(PIN, turned))],
    ] {
        let expected = vec!["mechanism/mates.without-joint"; mates.len()];
        assert_eq!(none(&mates), expected[..1]);
    }
}

#[test]
fn a_distance_without_a_value_holds_the_direction_alone() {
    let mut ir = pair();
    let (hinge, base, top) = pin();
    mate(&mut ir, "pin", hinge, [("a", base), ("b", top)]);
    let planes = [("a", Plane(PIN, Z)), ("b", Plane([0.0; 3], Z))];
    mate(&mut ir, "range", distance(None), planes);
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/mate.open"]);
    let found = found(&ir);
    assert_eq!(found.len(), 1);
    let motion = JointMotion::Cylindrical { axis: FrameAxis::Z };
    assert_eq!(found[0].motion, motion);
}

#[test]
fn a_mate_that_does_not_hold_where_the_components_are_is_reported() {
    let beside = [21.0, 5.0, 3.0];
    let leaning = [0.0, 0.1, 1.0];
    let above = [20.0, 5.0, 8.0];
    let offset = JointKind::Coincident {
        offset: Some(Dimension::Literal(Length::new(4.0).unwrap())),
    };
    for (kind, first, second) in [
        (concentric(), Axis(PIN, Z), Axis(beside, Z)),
        (concentric(), Axis(PIN, Z), Axis(PIN, leaning)),
        (coincident(), Plane(PIN, Z), Plane([0.0; 3], Z)),
        (JointKind::Perpendicular, Plane(PIN, Z), Plane(PIN, leaning)),
        (distance(Some(4.0)), Plane(PIN, Z), Plane(above, Z)),
        (distance(Some(4.0)), Point(PIN), Point(above)),
        (offset, Plane(PIN, Z), Plane(above, Z)),
        (angle(30.0), Plane(PIN, X), Plane(PIN, Y)),
        // A cylinder of radius 2 with its axis 5 above the plane, and 8 beside
        // another one.
        (tangent(), Plane([0.0, 0.0, -2.0], Z), Round(PIN, X)),
        (tangent(), Round(PIN, X), Round([20.0, 13.0, 3.0], X)),
        // A pin that starts 5 above the hole.
        (insert(Some(4.0)), Axis(PIN, Z), Axis(above, Z)),
        (insert(Some(-5.0)), Axis(PIN, Z), Axis(above, Z)),
        // Cones with their apexes 5 apart, and a cone on an edge.
        (coincident(), Cone(PIN, 1.0), Cone(above, 1.0)),
        (coincident(), Cone(PIN, 1.0), Axis(PIN, Z)),
    ] {
        let expected = ["mechanism/joint.without-motion"];
        assert_eq!(none(&[(kind, first, second)]), expected);
    }
}

#[test]
fn a_second_run_adds_no_joint_to_mates() {
    let mut ir = pair();
    let (hinge, base, top) = pin();
    mate(&mut ir, "pin", hinge, [("a", base), ("b", top)]);
    complete(&mut ir, Some(1000.0));
    let first = ir.clone();
    complete(&mut ir, Some(1000.0));
    assert_eq!(ir, first);
    let trees = joint_trees(&ir);
    assert_eq!(trees.len(), 1);
    assert_eq!(trees[0].joints.len(), 1);
}

#[test]
fn a_stated_value_counts_in_either_sense() {
    let above = [20.0, 5.0, 8.0];
    let turned = [0.0, 0.5, 0.75_f64.sqrt()];
    for value in [5.0, -5.0] {
        let joint = sole(&[(distance(Some(value)), Plane(PIN, Z), Plane(above, DOWN))]);
        assert_eq!(joint.motion, JointMotion::Planar { axis: FrameAxis::Z });
    }
    for degrees in [30.0, 150.0, -30.0, 330.0] {
        let along = (coincident(), Plane(PIN, X), Plane(PIN, X));
        let joint = sole(&[along, (angle(degrees), Plane(PIN, Z), Plane(PIN, turned))]);
        assert_eq!(joint.limits.len(), 1);
    }
}

#[test]
fn a_range_from_an_element_that_touches_holds_nothing_together() {
    let mut ir = pair();
    let (rest, floor, bottom) = seat();
    mate(&mut ir, "seat", rest, [("a", floor), ("b", bottom)]);
    let ends = [("a", Point(PIN)), ("b", Point(PIN))];
    mate(&mut ir, "range", distance(None), ends);
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/mate.open"]);
    let motion = JointMotion::Planar { axis: FrameAxis::Z };
    assert_eq!(found(&ir)[0].motion, motion);
}

#[test]
fn a_picked_face_without_a_stated_surface_is_reported() {
    let floor = Plane([0.0, 0.0, 1.0], Z);
    assert_eq!(
        none(&[(tangent(), floor, Vague(PIN, X))]),
        ["mechanism/joint.without-motion"]
    );
}

#[test]
fn a_joint_starts_on_the_side_nearer_to_the_ground() {
    for turned in [false, true] {
        let mut ir = assembly(&[
            ("", "a", "cube", translation(0.0, 0.0, 0.0)),
            ("", "b", "spare", translation(20.0, 0.0, 0.0)),
            ("", "c", "spare", translation(40.0, 0.0, 0.0)),
        ]);
        ground(&mut ir, "", "c");
        for (key, base, top) in [("lower", "c", "b"), ("upper", "b", "a")] {
            let (rest, floor, bottom) = seat();
            let mut sides = [(base, floor), (top, bottom)];
            if turned {
                sides.reverse();
            }
            mate(&mut ir, key, rest, sides);
        }
        assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
        let on: Vec<_> = found(&ir)
            .into_iter()
            .filter(|joint| joint.motion != JointMotion::Rigid)
            .map(|joint| joint.on)
            .collect();
        assert_eq!(on.len(), 2);
        assert!(on.contains(&["c".to_owned(), "b".to_owned()]));
        assert!(on.contains(&["b".to_owned(), "a".to_owned()]));
    }
}

#[test]
fn mates_add_no_joint_beside_a_motion_joint_of_the_source() {
    let mut ir = pair();
    hinge(&mut ir, "", "stated", [&["a"], &["b"]]);
    let (kind, base, top) = pin();
    mate(&mut ir, "pin", kind, [("a", base), ("b", top)]);
    assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
    assert!(found(&ir).is_empty());
}

#[test]
fn two_pins_that_are_close_together_on_a_large_part_are_no_hinge() {
    let beside = [PIN[0] + 2.0, PIN[1], PIN[2]];
    let far = [3000.0, 5.0, 13.0];
    let floor = (coincident(), Plane(far, Z), Plane(far, Z));
    let pins = [PIN, beside].map(|at| (concentric(), Axis(at, Z), Axis(at, Z)));
    let [first, second] = pins;
    assert_eq!(
        none(&[floor, first, second]),
        ["mechanism/mates.without-joint"; 3][..1]
    );
}

#[test]
fn a_cone_in_a_cone_turns_and_does_not_slide() {
    let joint = sole(&[(coincident(), Cone(PIN, 1.0), Cone(PIN, 3.0))]);
    assert_eq!(joint.motion, JointMotion::Revolute { axis: FrameAxis::Z });
    assert!(on_line(&joint.frame, PIN, Z));
    let joint = sole(&[(concentric(), Cone(PIN, 1.0), Cone(PIN, 3.0))]);
    let motion = JointMotion::Cylindrical { axis: FrameAxis::Z };
    assert_eq!(joint.motion, motion);
}

#[test]
fn a_distance_to_a_round_face_is_that_of_its_axis_or_of_a_side() {
    // The axis is 10 above the plane, and the radius is 2.
    let floor = Plane([0.0, 0.0, -7.0], Z);
    for (value, holds) in [(8.0, true), (10.0, true), (12.0, true), (9.0, false)] {
        let mut ir = pair();
        let height = distance(Some(value));
        mate(
            &mut ir,
            "height",
            height,
            [("a", floor), ("b", Bore(PIN, X))],
        );
        let losses = codes(&complete(&mut ir, Some(1000.0)));
        let unread = losses.contains(&"mechanism/joint.without-motion".to_owned());
        assert_eq!(unread, !holds, "{value}: {losses:?}");
    }
}

/// The reports on a tab of `b` at `at` between a wall of `on` at y = 2 and one
/// of `other` at y = 8. Walls of the definition itself have a first connector
/// that is not read.
fn width([on, other]: [&str; 2], at: f64) -> Vec<String> {
    let mut ir = assembly(&[
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(20.0, 0.0, 0.0)),
        ("", "c", "spare", translation(40.0, 0.0, 0.0)),
    ]);
    let walls = [(on, 2.0), (other, 8.0)];
    let walls = walls.map(|(on, y)| connector(&ir, on, Plane([PIN[0], y, PIN[2]], Y)));
    let first = if on.is_empty() {
        JointConnector::Entity(OrderedSelection::new(Anchor::Current, Picks::Unread))
    } else {
        connector(&ir, on, Round([PIN[0], 2.0, PIN[2]], Y))
    };
    let tab = connector(&ir, "b", Round([PIN[0], at, PIN[2]], Z));
    let kind = JointKind::Width {
        pair: Box::new(walls),
        mode: None,
    };
    let joint = Box::new(Joint::new([first, tab], kind));
    relate(&mut ir, "", "width", FeatureOperation::Joint(joint));
    let (kind, base, top) = seat();
    mate(&mut ir, "seat", kind, [(on, base), ("b", top)]);
    codes(&complete(&mut ir, Some(1000.0)))
}

#[test]
fn a_tab_that_is_not_midway_or_between_walls_of_two_components_is_reported() {
    let unread = ["mechanism/joint.without-motion"];
    for on in ["a", ""] {
        assert!(width([on, on], 5.0).is_empty());
        assert_eq!(width([on, on], 5.4), unread);
    }
    assert_eq!(width(["a", "c"], 5.0), unread);
}

#[test]
fn a_mate_that_names_no_component_is_reported() {
    let mut ir = pair();
    let unread = || JointConnector::Entity(OrderedSelection::new(Anchor::Current, Picks::Unread));
    let joint = Box::new(Joint::new([unread(), unread()], coincident()));
    relate(&mut ir, "", "lost", FeatureOperation::Joint(joint));
    let losses = complete(&mut ir, Some(1000.0));
    assert_eq!(codes(&losses), ["mechanism/joint.without-motion"]);
}

/// The reports on one mate between `a` and `b`, or the definition itself for
/// `""`.
fn reports(ir: &mut CadIr, kind: JointKind, sides: [(&str, Shape); 2]) -> Vec<String> {
    mate(ir, "mate", kind, sides);
    codes(&complete(ir, Some(1000.0)))
}

const UNREAD: [&str; 1] = ["mechanism/joint.without-motion"];

#[test]
fn a_point_at_a_distance_from_an_axis_is_at_that_distance() {
    let beside = Point([24.0, 5.0, 30.0]);
    for (value, holds) in [(4.0, true), (-4.0, true), (3.0, false)] {
        let kind = JointKind::PointOnAxis {
            distance: Some(Dimension::Literal(Length::new(value).unwrap())),
        };
        let losses = reports(&mut pair(), kind, [("a", Axis(PIN, Z)), ("b", beside)]);
        assert_eq!(losses != UNREAD, holds, "{value}: {losses:?}");
    }
}

#[test]
fn a_value_that_a_parameter_drives_is_compared() {
    let above = Plane([20.0, 5.0, 8.0], Z);
    for (value, holds) in [(5.0, true), (4.0, false)] {
        let mut ir = pair();
        let sides = [("a", Plane(PIN, Z)), ("b", above)];
        mate(&mut ir, "side", JointKind::Parallel, sides);
        let kind = JointKind::Distance {
            distance: Some(push_length(&mut ir, "side", "height", value)),
            limits: None,
        };
        let losses = reports(&mut ir, kind, sides);
        assert_eq!(losses.is_empty(), holds, "{value}: {losses:?}");
        let unread = losses.iter().any(|code| code == UNREAD[0]);
        assert_eq!(unread, !holds, "{value}: {losses:?}");
    }
}

#[test]
fn a_length_in_a_scaled_subassembly_is_one_of_that_subassembly() {
    let above = Plane([20.0, 5.0, 8.0], Z);
    for (value, holds) in [(5.0, true), (10.0, false)] {
        let mut ir = assembly(&[
            ("", "sub", "frame", scale_xyz(2.0, 2.0, 2.0)),
            ("frame", "a", "cube", translation(0.0, 0.0, 0.0)),
            ("frame", "b", "spare", translation(20.0, 0.0, 0.0)),
        ]);
        let sides = [("a", Plane(PIN, Z)), ("b", above)];
        let sides = sides.map(|(on, shape)| connector(&ir, on, shape));
        let joint = Box::new(Joint::new(sides, distance(Some(value))));
        relate(&mut ir, "frame", "mate", FeatureOperation::Joint(joint));
        let losses = codes(&complete(&mut ir, Some(1000.0)));
        assert_eq!(losses != UNREAD, holds, "{value}: {losses:?}");
    }
}

#[test]
fn a_part_that_touches_a_face_of_the_definition_itself_is_read() {
    let floor = Plane([0.0, 0.0, 1.0], Z);
    for sides in [
        [("a", floor), ("", Round(PIN, X))],
        [("", floor), ("b", Round(PIN, X))],
    ] {
        let losses = reports(&mut pair(), tangent(), sides);
        assert_ne!(losses, UNREAD);
    }
}

#[test]
fn a_cone_that_does_not_narrow_has_no_apex_that_stops_a_slide() {
    let joint = sole(&[(coincident(), Straight(PIN), Straight(PIN))]);
    let motion = JointMotion::Cylindrical { axis: FrameAxis::Z };
    assert_eq!(joint.motion, motion);
}

#[test]
fn round_faces_touch_from_the_side_that_the_source_states() {
    // The radii are 2, so the axes are 4 apart from outside and at one place
    // from inside.
    let beside = [20.0, 9.0, 3.0];
    let (outside, inside) = (TangentContact::Outside, TangentContact::Inside);
    for (contact, at, holds) in [
        (Some(outside), beside, true),
        (Some(inside), beside, false),
        (Some(outside), PIN, false),
        (Some(inside), PIN, true),
        (None, beside, true),
        (None, PIN, true),
    ] {
        let sides = [("a", Round(PIN, X)), ("b", Round(at, X))];
        let losses = reports(&mut pair(), JointKind::Tangent { contact }, sides);
        assert_eq!(losses != UNREAD, holds, "{contact:?} {at:?}: {losses:?}");
    }
}

/// Complete stated mass on the `cube` prototype so mate-solver tests isolate
/// mate work from volume measurement.
fn state_cube_mass(ir: &mut CadIr) {
    state(ir, of("cube"), |record| {
        let moment = NonNegativeReal::new(CUBE_MASS * 200.0 / 12.0).unwrap();
        record.mass = PositiveReal::new(CUBE_MASS);
        record.center_of_mass = FinitePoint3::new(Point3::new(5.0, 5.0, 5.0));
        record.inertia = Some(cadmpeg_ir::physics::PrincipalInertia::new([
            moment, moment, moment,
        ]));
    });
}

/// A stack of `count` cubes along z, with `b0` grounded and three plane mates
/// per box. When `skip` holds, the third mate of box `i > 1` reaches box
/// `i - 2`, so box `i` fixes only after box `i - 1` fixes.
fn stacked_boxes(count: usize, skip: bool) -> CadIr {
    let names: Vec<String> = (0..count).map(|index| format!("b{index}")).collect();
    let rows: Vec<(&str, &str, &str, Transform)> = names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            let z = 10.0 * f64::from(u32::try_from(index).unwrap());
            ("", name.as_str(), "cube", translation(0.0, 0.0, z))
        })
        .collect();
    let mut ir = assembly(&rows);
    state_cube_mass(&mut ir);
    ground(&mut ir, "", &names[0]);
    let normals = [Z, X, Y];
    let mut features = Vec::new();
    for index in 1..count {
        let z = 10.0 * f64::from(u32::try_from(index).unwrap());
        for (axis, normal) in normals.into_iter().enumerate() {
            let below = if skip && axis == 2 && index > 1 {
                index - 2
            } else {
                index - 1
            };
            let plane = Plane([0.0, 0.0, z], normal);
            let sides = [
                connector(&ir, &names[index], plane),
                connector(&ir, &names[below], plane),
            ];
            let joint = Joint::new(sides, coincident());
            features.push(bare_feature(
                feature_id(&format!("m-{index}-{axis}")),
                FeatureOperation::Joint(Box::new(joint)),
            ));
        }
    }
    let root = owner(&ir, "");
    let group = ContainerId::mint("test:design:container#mates".to_owned()).unwrap();
    ir.add_scope_group(&root, group, features);
    ir.finalize();
    ir
}

fn complete_under_entity_limit(
    ir: &mut CadIr,
    max_entities: u64,
) -> (
    Result<Vec<LossNote>, crate::MechanismError>,
    Result<(), cadmpeg_core::CodecError>,
) {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = max_entities;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(b"", &arena, &policy)
        .expect("empty root admitted");
    let outcome = crate::complete(&ctx, ir, Some(Density::new(1000.0).unwrap()));
    let finished = ctx.finish_session();
    (outcome, finished)
}

#[test]
fn a_small_limit_stops_mate_grouping_and_equation_solving() {
    use cadmpeg_core::decode::{ResourceDimension, ResourceFailure};
    use cadmpeg_core::CodecError;

    let mut base = pair();
    state_cube_mass(&mut base);
    let wall = |normal| (coincident(), Plane(PIN, normal), Plane(PIN, normal));
    for (index, (kind, first, second)) in [seat(), wall(X), wall(Y)].into_iter().enumerate() {
        mate(
            &mut base,
            &format!("mate-{index}"),
            kind,
            [("a", first), ("b", second)],
        );
    }

    // Fewer than 3 units stops while grouping mates.
    let mut grouped = base.clone();
    let (outcome, finished) = complete_under_entity_limit(&mut grouped, 2);
    let Err(crate::MechanismError::Codec(CodecError::ResourceLimit(limit))) = outcome else {
        panic!("expected mate grouping limit refusal, got {outcome:?}");
    };
    assert_eq!(limit.dimension, ResourceDimension::Entities);
    assert_eq!(limit.reason, ResourceFailure::BudgetExceeded);
    assert_eq!(limit.operation, "group assembly mate");
    assert!(matches!(
        finished,
        Err(CodecError::ResourceLimit(refused)) if refused == limit
    ));
    assert_eq!(grouped, base);

    // 3 mates group (3 units), then freedom::left solves 9 equations and refuses at limit 5.
    let mut solved = base.clone();
    let (outcome, finished) = complete_under_entity_limit(&mut solved, 5);
    let Err(crate::MechanismError::Codec(CodecError::ResourceLimit(limit))) = outcome else {
        panic!("expected equation solve limit refusal, got {outcome:?}");
    };
    assert_eq!(limit.dimension, ResourceDimension::Entities);
    assert_eq!(limit.reason, ResourceFailure::BudgetExceeded);
    assert_eq!(limit.operation, "solve mate equations");
    assert!(matches!(
        finished,
        Err(CodecError::ResourceLimit(refused)) if refused == limit
    ));
    assert_eq!(solved, base);

    // Multi-wave skip chain refuses cleanly at one unit below its exact mate budget.
    let chain = stacked_boxes(6, true);
    let mut ample = chain.clone();
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    crate::complete(&ctx, &mut ample, Some(Density::new(1000.0).unwrap())).expect("ample limit");
    let needed = ctx.usage().entities;
    assert!(needed > 12);

    let mut tight = chain.clone();
    let (outcome, finished) = complete_under_entity_limit(&mut tight, needed - 1);
    let Err(crate::MechanismError::Codec(CodecError::ResourceLimit(limit))) = outcome else {
        panic!("expected multi-wave limit refusal, got {outcome:?}");
    };
    assert_eq!(limit.dimension, ResourceDimension::Entities);
    assert_eq!(limit.reason, ResourceFailure::BudgetExceeded);
    assert!(matches!(
        finished,
        Err(CodecError::ResourceLimit(refused)) if refused == limit
    ));
    assert_eq!(tight, chain);
}

#[test]
fn a_skip_chain_solves_in_linear_work() {
    use cadmpeg_core::decode::test_support::charged_at;
    use cadmpeg_core::decode::ResourceDimension;

    let measure = |count: usize, skip: bool| {
        let base = stacked_boxes(count, skip);
        let mut ir = base.clone();
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let ((), group_work) =
            charged_at(ResourceDimension::Entities, "group assembly mate", || {
                let losses = crate::complete(&ctx, &mut ir, Some(Density::new(1000.0).unwrap()))
                    .expect("complete");
                assert!(losses.is_empty(), "{losses:?}");
            });
        let mut ir_solve = base;
        let ctx_solve = cadmpeg_core::decode::test_support::service_decode_context();
        let ((), solve_work) =
            charged_at(ResourceDimension::Entities, "solve mate equations", || {
                let losses = crate::complete(
                    &ctx_solve,
                    &mut ir_solve,
                    Some(Density::new(1000.0).unwrap()),
                )
                .expect("complete");
                assert!(losses.is_empty(), "{losses:?}");
            });
        assert_eq!(ctx.usage().entities, ctx_solve.usage().entities);
        assert_eq!(rigid(&ir), rigid(&ir_solve));
        (rigid(&ir), group_work, solve_work, ctx.usage().entities)
    };

    let (below_40, _, _, _) = measure(40, false);
    let (skip_40, group_40, solve_40, total_40) = measure(40, true);
    assert_eq!(skip_40, below_40);
    assert_eq!(skip_40.len(), 40);

    let (below_200, _, _, _) = measure(200, false);
    let (skip_200, group_200, solve_200, total_200) = measure(200, true);
    assert_eq!(skip_200, below_200);
    assert_eq!(skip_200.len(), 200);

    // 5x as many boxes must scale linearly, not quadratically (25x).
    assert!(
        group_200 <= group_40 * 6,
        "group work grew super-linearly: 40 -> {group_40}, 200 -> {group_200}"
    );
    assert!(
        solve_200 <= solve_40 * 6,
        "equation work grew super-linearly: 40 -> {solve_40}, 200 -> {solve_200}"
    );
    assert_eq!(group_40 + solve_40, total_40);
    assert_eq!(group_200 + solve_200, total_200);
    assert!(group_200 <= 200 * 10, "group_200 = {group_200}");
    assert!(solve_200 <= 200 * 25, "solve_200 = {solve_200}");
}

#[test]
fn merging_groups_keeps_flipped_pin_slot_and_stated_motion_joints() {
    // 1. A PinSlot between `b` (1) and `d` (3) flips canonical order to [0, 1]
    //    when `d` merges with `a` (0), and must still keep `d` as the slot side.
    let mut ir = assembly(&[
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(20.0, 0.0, 0.0)),
        ("", "c", "spare", translation(40.0, 0.0, 0.0)),
        ("", "d", "spare", translation(60.0, 0.0, 0.0)),
    ]);
    let walls = [2.0, 8.0].map(|y| connector(&ir, "d", Plane([PIN[0], y, PIN[2]], Y)));
    let width = JointKind::Width {
        pair: Box::new(walls),
        mode: None,
    };
    let walls_side = connector(&ir, "d", Round([PIN[0], 2.0, PIN[2]], Y));
    let pin_side = connector(&ir, "b", Round(PIN, Z));
    relate(
        &mut ir,
        "",
        "width",
        FeatureOperation::Joint(Box::new(Joint::new([walls_side, pin_side], width))),
    );
    let (seat_kind, floor, bottom) = seat();
    mate(&mut ir, "seat", seat_kind, [("d", floor), ("b", bottom)]);
    for (key, normal) in [("x", X), ("y", Y), ("z", Z)] {
        let plane = Plane(PIN, normal);
        mate(&mut ir, key, coincident(), [("a", plane), ("d", plane)]);
    }
    assert!(codes(&complete(&mut ir, Some(1000.0))).is_empty());
    let slots: Vec<_> = found(&ir)
        .into_iter()
        .filter(|joint| matches!(joint.motion, JointMotion::PinSlot { .. }))
        .collect();
    let [slot] = slots.as_slice() else {
        panic!("expected one pin-slot joint");
    };
    assert_eq!(slot.on, ["d", "b"]);
    assert!(on_line(&slot.frame, PIN, Z));
    let slide = slot.frame.linear_columns()[0].get();
    assert!(slide.cross(Vector3::from(X)).norm() < 1e-9);

    // 2. When `a` and `b` merge rigidly, a stated hinge between `a` and `c`
    //    covers the newly merged pair `(ab, c)` so mates between `b` and `c`
    //    add no second joint.
    let mut with_hinge = assembly(&[
        ("", "a", "cube", translation(0.0, 0.0, 0.0)),
        ("", "b", "spare", translation(20.0, 0.0, 0.0)),
        ("", "c", "spare", translation(40.0, 0.0, 0.0)),
    ]);
    hinge(&mut with_hinge, "", "stated", [&["a"], &["c"]]);
    for (key, normal) in [("x", X), ("y", Y), ("z", Z)] {
        let plane = Plane(PIN, normal);
        mate(
            &mut with_hinge,
            key,
            coincident(),
            [("a", plane), ("b", plane)],
        );
    }
    let (seat_kind, floor, bottom) = seat();
    mate(
        &mut with_hinge,
        "bc-seat",
        seat_kind,
        [("b", floor), ("c", bottom)],
    );
    assert!(codes(&complete(&mut with_hinge, Some(1000.0))).is_empty());
    let moving_found: Vec<_> = found(&with_hinge)
        .into_iter()
        .filter(|joint| joint.motion != JointMotion::Rigid)
        .collect();
    assert!(moving_found.is_empty());
    assert_eq!(rigid(&with_hinge), [("a".to_owned(), "b".to_owned())]);
}
