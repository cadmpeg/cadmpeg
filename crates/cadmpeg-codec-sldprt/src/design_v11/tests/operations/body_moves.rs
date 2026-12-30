// SPDX-License-Identifier: Apache-2.0
//! The motion of moves and copies of bodies.

use crate::test_support::carchive::walk_of;
use cadmpeg_ir::design::feature::FeatureOperation as Operation;
use cadmpeg_ir::design::ops::body::{TransformBodies, TransformMode, TransformStep};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;

use super::*;
use crate::carchive::reader::{
    BodyMotion, TurnReference, WalkedBodyMove, WalkedEntity, WalkedMate,
};
use crate::resolved_features::profiles::ExactProfiles;

const QUARTER: f64 = std::f64::consts::FRAC_PI_2;

/// The motion of a body that neither turns nor moves, with its center at (1, 2, 3)
/// metres.
fn rest() -> BodyMotion {
    BodyMotion {
        rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        shift_m: [0.0; 3],
        center_m: [1.0, 2.0, 3.0],
        angles: [0.0; 3],
        delta_m: [0.0; 3],
        copies: None,
        reference: None,
        bodies: 1,
        mates: Vec::new(),
    }
}

/// The operation of a feature whose object states `motion`, whether a loss names
/// `clause` as unread, and whether the angles of a feature differ from its
/// transform.
fn moved(motion: BodyMotion, clause: &str) -> (TransformBodies, bool, bool) {
    let (operation, notes) = moved_with(motion, "");
    let unread = SldprtLossCode::DesignOperandUnread.kind();
    let differ = SldprtLossCode::DesignBodyMoveAnglesDiffer.kind();
    let noted = |note: &LossNote| note.code == unread && note.message.contains(clause);
    let differs = notes.iter().any(|note| note.code == differ);
    (operation, notes.iter().any(noted), differs)
}

/// The operation of a feature whose object states `motion` and whose record has
/// the attributes `properties`, and its notes.
fn moved_with(motion: BodyMotion, properties: &str) -> (TransformBodies, Vec<LossNote>) {
    let keywords = format!(
        r#"<Keywords Name="Part"><Feature Name="Axis1" id="5"/><Feature Name="Move1" id="9"{properties}><Dimension Name="D1">0mm</Dimension><Dimension Name="D2">270mm</Dimension><Dimension Name="D3">20mm</Dimension></Feature></Keywords>"#
    );
    let ir = part_with_history(
        keywords.as_bytes(),
        &[
            ("moRefAxis_c", "Axis1", 5),
            ("moMoveCopyBody_c", "Move1", 9),
        ],
    );
    let native = crate::test_support::native::sldprt_native(&ir);
    let lane = &native.feature_input_lanes[0];
    let name = lane.names.iter().find(|name| name.value == "Move1");
    let at = usize::try_from(name.unwrap().offset).unwrap();
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, &lane.id).body_moves = vec![WalkedBodyMove { at, motion }];
    let mut objects = super::super::objects(&native.feature_histories, &native.feature_input_lanes);
    objects.witnessed.exact_profiles = &exact;
    let (timeline, _, typed) = typed_timeline_with(&ir, &native, None, objects);
    let feature = timeline_feature(&timeline, "Move1");
    let Operation::TransformBodies(operation) = &feature.definition.operation else {
        panic!("a move of bodies")
    };
    ((**operation).clone(), typed.operations.clone())
}

/// The dimensions show the distances without their signs.
#[test]
fn a_translation_binds_the_dimensions_that_hold_its_distances() {
    let (operation, unread, _) = moved(
        BodyMotion {
            shift_m: [0.0, -0.27, 0.03],
            delta_m: [0.0, -0.27, 0.03],
            ..rest()
        },
        "the motion of a body move",
    );
    assert!(!unread);
    assert_eq!(operation.mode, Some(TransformMode::Move));
    let [TransformStep::Components { frame: None, delta }] = &operation.transformation.steps[..]
    else {
        panic!("one translation")
    };
    assert!(matches!(
        delta,
        [
            Some(Dimension::Parameter(_)),
            Some(Dimension::Negated(_)),
            // The dimension holds another distance.
            Some(Dimension::Literal(length)),
        ] if (length.get() - 30.0).abs() < 1.0e-9
    ));
}

/// Turns about x and then z through the center of the bodies.
#[test]
fn the_turns_of_a_move_run_through_its_center_in_the_order_of_the_axes() {
    let (operation, unread, differ) = moved(
        BodyMotion {
            // x stays x and then goes to y; y goes to z; z goes to -y and then to x.
            rotation: [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
            // c - cR for the center (1, 2, 3).
            shift_m: [1.0 - 3.0, 2.0 - 1.0, 3.0 - 2.0],
            angles: [QUARTER, 0.0, QUARTER],
            copies: Some(1),
            ..rest()
        },
        "move",
    );
    assert!(!unread && !differ);
    let copy = TransformMode::Copy {
        count: Some(Dimension::Literal(1)),
        divisions: Some(Dimension::Literal(1)),
    };
    assert_eq!(operation.mode, Some(copy));
    let axes = operation.transformation.steps.iter().map(|step| {
        let TransformStep::Rotate { axis, angle } = step else {
            panic!("a turn")
        };
        assert_eq!(axis.inputs.len(), 1);
        assert!(matches!(angle, Some(Dimension::Literal(angle)) if angle.get() == QUARTER));
        let axis = axis.resolved.as_ref().expect("the axis");
        assert_eq!(axis.origin.get(), Point3::new(1000.0, 2000.0, 3000.0));
        let direction = axis.direction.as_raw();
        [direction.x, direction.y, direction.z]
    });
    let axes = axes.collect::<Vec<_>>();
    assert_eq!(axes, [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
}

/// A quarter turn about a line along z through (2, 0, 0), which the feature names.
#[test]
fn a_turn_about_a_named_line_takes_the_line_from_the_stored_transform() {
    let named = |entity| BodyMotion {
        rotation: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        shift_m: [2.0, -2.0, 0.0],
        // The first angle is that of the line, whatever its direction.
        angles: [QUARTER, 0.0, 0.0],
        reference: Some(TurnReference { line: true, entity }),
        ..rest()
    };
    let clause = "the point or the line that a body move turns about";
    for (entity, known) in [(Some(WalkedEntity::Datum(5)), true), (None, false)] {
        let (operation, unread, differ) = moved(named(entity), clause);
        assert_eq!((unread, differ), (!known, false));
        let [TransformStep::Rotate { axis, .. }] = &operation.transformation.steps[..] else {
            panic!("one turn")
        };
        assert_eq!(axis.inputs.len(), usize::from(known));
        let axis = axis.resolved.as_ref().expect("the axis");
        let origin = axis.origin.get();
        assert!((origin.x - 2000.0).abs() < 1.0e-9 && origin.y.abs() < 1.0e-9);
        assert!((axis.direction.as_raw().z - 1.0).abs() < 1.0e-12);
    }
}

#[test]
fn angles_that_do_not_make_the_stored_transform_leave_the_transform() {
    let (operation, _, differ) = moved(
        BodyMotion {
            rotation: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            shift_m: [3.0, 1.0, 0.0],
            angles: [0.0, 0.0, 1.0],
            ..rest()
        },
        "move",
    );
    assert!(differ);
    let transformation = &operation.transformation;
    let [TransformStep::Fixed(transform)] = &transformation.steps[..] else {
        panic!("the stored transform")
    };
    assert_eq!(transformation.resolved.as_ref(), Some(transform));
    let point = transform.apply_point(Point3::new(1.0, 0.0, 0.0)).unwrap();
    assert_eq!(point.get(), Point3::new(3000.0, 1001.0, 0.0));
}

/// A transform without angles and distances is where mates place the bodies.
#[test]
fn a_transform_without_a_motion_of_its_own_leaves_the_mates_unread() {
    let placed = BodyMotion {
        shift_m: [0.0, 0.0, 0.8],
        ..rest()
    };
    let (operation, unread, _) = moved(placed, "the mates of a body move");
    assert!(unread);
    assert!(operation.transformation.resolved.is_some());
    assert!(!moved(rest(), "the mates of a body move").1);
}

/// `docs/formats/sldprt.md` §2: a move that its mates place states them, with the entity on a
/// moved body first. A mate with a dimension, an entity that names nothing and an unknown
/// alignment leave the mates unread.
#[test]
fn the_mates_of_a_move_place_its_bodies() {
    use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};

    let mate = |class: &str, alignment, faces: [u32; 2]| WalkedMate {
        class: class.to_owned(),
        number: None,
        alignment: Some(alignment),
        entities: faces
            .map(|source| {
                let face = WalkedEntity::Face(vec![40, source, 7, 0, 1, 0]);
                ("moPlaneRef_w".to_owned(), Some(face))
            })
            .to_vec(),
    };
    let placed = |mates: Vec<WalkedMate>, bodies| BodyMotion {
        shift_m: [0.0, 0.0, 0.8],
        mates,
        bodies,
        ..rest()
    };
    let read = [
        mate("moMateCoincident", 2, [5, 5]),
        mate("moMateParallel", 1, [5, 5]),
        mate("moMatePerpendicular", 0, [5, 5]),
    ];
    let (operation, notes) = moved_with(placed(read.to_vec(), 0), "");
    let [TransformStep::Constrained { mates }] = &operation.transformation.steps[..] else {
        panic!("mates")
    };
    let read = mates.iter().map(|mate| {
        assert!(matches!(
            mate.connectors,
            [JointConnector::Plane(_), JointConnector::Plane(_)]
        ));
        (mate.kind.clone(), mate.alignment.clone())
    });
    let expected = [
        (
            JointKind::Coincident { offset: None },
            Some(Alignment::Opposed),
        ),
        (JointKind::Parallel, Some(Alignment::Aligned)),
        (JointKind::Perpendicular, None),
    ];
    assert_eq!(read.collect::<Vec<_>>(), expected);
    // The list of the feature holds no body.
    assert!(matches!(&operation.bodies.picks, Picks::Named(picks) if picks.as_slice().is_empty()));
    let assumed = SldprtLossCode::DesignBodyMateSideAssumed.kind();
    assert!(notes.iter().any(|note| note.code == assumed));
    let names = operation.native_options.keys().map(ToString::to_string);
    assert_eq!(
        names.collect::<Vec<_>>(),
        ["sldprt:D1", "sldprt:D2", "sldprt:D3"]
    );

    for unread in [
        mate("moMateDistanceDim_c", 1, [5, 5]),
        mate("moMateCoincident", 1, [5, 999]),
        mate("moMateCoincident", 3, [5, 5]),
    ] {
        assert!(moved(placed(vec![unread], 1), "the mates of a body move").1);
    }
}

/// The object of the feature states its copies. The record can repeat them.
#[test]
fn the_copies_of_a_move_come_from_its_object() {
    let clause = "how the motion of a body move is divided over its copies";
    for (copies, count, divided, properties) in [
        (Some(1), 1, true, " Copies=\"1\""),
        (Some(2), 2, false, " Copies=\"2\""),
        (Some(2), 2, false, ""),
        (Some(2), 2, false, " Copies=\"3\""),
    ] {
        let motion = BodyMotion {
            delta_m: [0.0, 0.27, 0.0],
            copies,
            ..rest()
        };
        let (operation, notes) = moved_with(motion, properties);
        let Some(TransformMode::Copy {
            count: stated,
            divisions,
        }) = operation.mode
        else {
            panic!("a copy")
        };
        assert_eq!(stated, Some(Dimension::Literal(count)));
        assert_eq!(divisions.is_some(), divided);
        let unread = notes
            .iter()
            .map(|note| note.message.matches(clause).count());
        assert_eq!(unread.sum::<usize>(), usize::from(!divided));
    }
}
