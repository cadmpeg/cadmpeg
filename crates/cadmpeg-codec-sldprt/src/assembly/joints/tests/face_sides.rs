// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::scalar::FiniteReal;

use super::super::face_connectors;
use super::{joints, occurrence_path, only, pick, tree, BUSH, SHAFT};
use crate::assembly::mates::sides::MateSide;
use crate::assembly::mates::{MateAlignment, MateRecord};

fn face_side(class: &str, instance: &str, surface: &str) -> MateSide {
    MateSide {
        class: Some(class.to_owned()),
        listed: true,
        instances: vec![instance.to_owned()],
        surfaces: vec![surface.to_owned()],
        features: Vec::new(),
    }
}

/// A mate of a face of `Shaft-1` and a face of `Bush-1`.
fn record(class: &str) -> MateRecord {
    MateRecord {
        sides: vec![
            face_side("moPlaneRef_w", "Shaft-1@Top", "face-a"),
            face_side("moPlaneRef_w", "Bush-1@Top", "face-b"),
        ],
        ..super::record(class, "Mate1", Some(MateAlignment::Aligned))
    }
}

fn kind_of(record: &MateRecord) -> JointKind {
    only(&joints(record, None)).1.kind.clone()
}

/// The occurrence path and the native name of a connector's pick.
fn picked(connector: &JointConnector) -> (Vec<String>, String) {
    let pick = pick(connector);
    let name = pick.native.as_ref().expect("a native name");
    (occurrence_path(pick), format!("{:?}", name.value))
}

#[test]
fn every_mate_of_two_faces_picks_them() {
    for class in [
        "moMateCoincident",
        "moMateConcentric",
        "moMateParallel",
        "moMatePerpendicular",
        "moMateTangent",
        "moMateDistanceDim_c",
        "moMateLimitDistanceDim_c",
        "moMatePlanarAngleDim_c",
        "moMateLimitPlanarAngleDim_c",
        "moMateCoordinate",
        "moMateInPlace",
        "moMateGearDim_c",
        "moMateLock",
    ] {
        let joints = joints(&record(class), None);
        let [first, second] = &only(&joints).1.connectors;
        for (connector, occurrence, surface) in [(first, SHAFT, "face-a"), (second, BUSH, "face-b")]
        {
            let (path, name) = picked(connector);
            assert_eq!(path, [occurrence], "{class}");
            assert!(name.contains(surface), "{class}: {name}");
        }
        assert_eq!(joints.faces_by_string, ["Mate1"], "{class}");
        assert!(joints.unresolved.is_empty(), "{class}");
    }
}

#[test]
fn a_mate_that_relates_more_than_two_entities_picks_its_components() {
    for class in ["moMateSymmetric", "moMateWidth"] {
        let joints = joints(&record(class), None);
        assert!(joints.faces_by_string.is_empty(), "{class}");
        assert_eq!(joints.unresolved.len(), 1, "{class}");
    }
}

#[test]
fn a_distance_and_an_angle_state_their_value_in_millimetres_and_radians() {
    let mut distance = record("moMateDistanceDim_c");
    distance.distance = FiniteReal::new(12.0);
    let JointKind::Distance {
        distance: Some(Dimension::Literal(length)),
        ..
    } = kind_of(&distance)
    else {
        panic!("a distance joint");
    };
    assert!((length.get() - 12.0).abs() < 1e-12);

    let mut angle = record("moMatePlanarAngleDim_c");
    angle.angle = FiniteReal::new(0.5);
    let JointKind::Angle {
        angle: Some(Dimension::Literal(value)),
        ..
    } = kind_of(&angle)
    else {
        panic!("an angle joint");
    };
    assert!((value.get() - 0.5).abs() < 1e-12);

    assert_eq!(
        kind_of(&record("moMateDistanceDim_c")),
        JointKind::Distance {
            distance: None,
            limits: None
        }
    );
    assert_eq!(
        kind_of(&record("moMatePlanarAngleDim_c")),
        JointKind::Angle {
            angle: None,
            limits: None
        }
    );
}

#[test]
fn the_flip_and_the_rotation_lock_are_native_options() {
    let mut concentric = record("moMateConcentric");
    concentric.lock_rotation = Some(true);
    concentric.dimension_flip = Some(false);
    let joints = joints(&concentric, None);
    let (_, joint) = only(&joints);
    assert_eq!(
        joint
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:lock_rotation")),
        Some(&NativeOption::Bool(Dimension::Literal(true)))
    );
    assert_eq!(
        joint
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:dimension_flip")),
        Some(&NativeOption::Bool(Dimension::Literal(false)))
    );
}

#[test]
fn the_stored_alignment_is_the_joint_alignment() {
    for (stored, alignment) in [
        (MateAlignment::Aligned, Some(Alignment::Aligned)),
        (MateAlignment::AntiAligned, Some(Alignment::Opposed)),
        (MateAlignment::None, None),
    ] {
        let mut mate = record("moMateCoincident");
        mate.alignment = Some(stored);
        assert_eq!(only(&joints(&mate, None)).1.alignment, alignment);
    }
    let mut unread = record("moMateCoincident");
    unread.alignment = None;
    assert_eq!(only(&joints(&unread, None)).1.alignment, None);
}

#[test]
fn a_mate_that_is_not_two_faces_of_two_components_picks_no_face() {
    let tree = tree();
    let mut edge = record("moMateCoincident");
    edge.sides[1].class = Some("moLineRef_w".to_owned());
    assert!(face_connectors(&edge, &tree).is_none());

    let mut unknown_class = record("moMateCoincident");
    unknown_class.sides[0].class = None;
    assert!(face_connectors(&unknown_class, &tree).is_none());

    let mut feature = record("moMateCoincident");
    feature.sides[0].features.push("Top Plane".to_owned());
    assert!(face_connectors(&feature, &tree).is_none());

    let mut extra = record("moMateCoincident");
    extra.sides.push(MateSide {
        class: Some("moPlaneRef_w".to_owned()),
        listed: false,
        instances: Vec::new(),
        surfaces: Vec::new(),
        features: Vec::new(),
    });
    assert!(face_connectors(&extra, &tree).is_none());

    let mut one_operand = record("moMateCoincident");
    one_operand.operand_count = Some(1);
    assert!(face_connectors(&one_operand, &tree).is_none());

    let mut two_faces = record("moMateCoincident");
    two_faces.sides[0].surfaces.push("face-c".to_owned());
    assert!(face_connectors(&two_faces, &tree).is_none());

    let mut unplaced = record("moMateCoincident");
    unplaced.components[1].occurrence = None;
    assert!(face_connectors(&unplaced, &tree).is_none());
}
