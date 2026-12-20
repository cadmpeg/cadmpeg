// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickContext, StepRef};
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::scalar::FiniteReal;

use super::super::stated;
use crate::assembly::mates::sides::MateSide;
use crate::assembly::mates::{MateAlignment, MateComponent, MateRecord};

fn occurrence(key: &str) -> OccurrenceId {
    format!("sldprt:assembly:occurrence#{key}")
        .try_into()
        .expect("an occurrence id")
}

fn face_side(class: &str, instance: &str, surface: &str) -> MateSide {
    MateSide {
        class: Some(class.to_owned()),
        listed: true,
        instances: vec![instance.to_owned()],
        surfaces: vec![surface.to_owned()],
        features: Vec::new(),
    }
}

fn record(class: &str) -> MateRecord {
    MateRecord {
        id: "sldprt:assembly:mate#0-0".to_owned(),
        configuration: 0,
        ordinal: 0,
        source_id: 30,
        name: "Mate1".to_owned(),
        class: Some(class.to_owned()),
        suppressed: Some(false),
        alignment: Some(MateAlignment::Aligned),
        operand_count: Some(2),
        components: vec![
            MateComponent {
                instance: "left-1@top".to_owned(),
                occurrence: Some(occurrence("4")),
            },
            MateComponent {
                instance: "right-1@top".to_owned(),
                occurrence: Some(occurrence("7")),
            },
        ],
        distance: None,
        angle: None,
        dimension_flip: None,
        lock_rotation: None,
        sides: vec![
            face_side("moPlaneRef_w", "left-1@top", "face-a"),
            face_side("moPlaneRef_w", "right-1@top", "face-b"),
        ],
    }
}

fn kind_of(record: &MateRecord) -> Option<JointKind> {
    stated(record).map(|stated| stated.joint.kind)
}

#[test]
fn each_mate_class_with_a_joint_kind_states_it() {
    for (class, kind) in [
        ("moMateCoincident", JointKind::Coincident { offset: None }),
        ("moMateConcentric", JointKind::Concentric),
        ("moMateParallel", JointKind::Parallel),
        ("moMatePerpendicular", JointKind::Perpendicular),
        ("moMateTangent", JointKind::Tangent { contact: None }),
    ] {
        assert_eq!(kind_of(&record(class)), Some(kind), "{class}");
    }
    for class in ["moMateSymmetric", "moMateWidth", "moMateCoordinate"] {
        assert_eq!(kind_of(&record(class)), None, "{class}");
    }
}

#[test]
fn a_distance_and_an_angle_state_their_value_in_millimetres_and_radians() {
    let mut distance = record("moMateDistanceDim_c");
    distance.distance = FiniteReal::new(12.0);
    let Some(JointKind::Distance {
        distance: Some(Dimension::Literal(length)),
        ..
    }) = kind_of(&distance)
    else {
        panic!("a distance joint");
    };
    assert!((length.get() - 12.0).abs() < 1e-12);

    let mut angle = record("moMatePlanarAngleDim_c");
    angle.angle = FiniteReal::new(0.5);
    let Some(JointKind::Angle {
        angle: Some(Dimension::Literal(value)),
        ..
    }) = kind_of(&angle)
    else {
        panic!("an angle joint");
    };
    assert!((value.get() - 0.5).abs() < 1e-12);

    assert_eq!(
        kind_of(&record("moMateDistanceDim_c")),
        Some(JointKind::Distance {
            distance: None,
            limits: None
        })
    );
    assert_eq!(
        kind_of(&record("moMatePlanarAngleDim_c")),
        Some(JointKind::Angle {
            angle: None,
            limits: None
        })
    );
}

#[test]
fn the_flip_and_the_rotation_lock_are_native_options() {
    let mut concentric = record("moMateConcentric");
    concentric.lock_rotation = Some(true);
    concentric.dimension_flip = Some(false);
    let joint = stated(&concentric).expect("a joint").joint;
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
        assert_eq!(stated(&mate).expect("a joint").joint.alignment, alignment);
    }
    let mut unread = record("moMateCoincident");
    unread.alignment = None;
    let joint = stated(&unread).expect("a joint").joint;
    assert_eq!(joint.alignment, None);
    assert!(matches!(
        joint.connectors,
        [JointConnector::Entity(_), JointConnector::Entity(_)]
    ));
}

#[test]
fn a_connector_picks_the_face_string_in_the_occurrence_of_its_component() {
    let joint = stated(&record("moMateCoincident")).expect("a joint").joint;
    let [JointConnector::Entity(first), JointConnector::Entity(second)] = &joint.connectors else {
        panic!("two entity connectors");
    };
    for (selection, key, surface) in [(first, "4", "face-a"), (second, "7", "face-b")] {
        let cadmpeg_ir::design::selection::Picks::Named(picks) = &selection.picks else {
            panic!("named picks");
        };
        let [pick] = picks.as_slice() else {
            panic!("one pick");
        };
        let Some(PickContext::Occurrence(path)) = &pick.context else {
            panic!("an occurrence context");
        };
        assert_eq!(
            path.0
                .iter()
                .map(|step| &step.occurrence)
                .collect::<Vec<_>>(),
            [&StepRef::Occurrence(occurrence(key))]
        );
        let Some(name) = &pick.native else {
            panic!("a native name");
        };
        assert!(
            format!("{:?}", name.value).contains(surface),
            "{:?}",
            name.value
        );
    }
}

#[test]
fn a_mate_that_is_not_two_faces_of_two_components_states_no_joint() {
    let mut edge = record("moMateCoincident");
    edge.sides[1].class = Some("moLineRef_w".to_owned());
    assert!(stated(&edge).is_none());

    let mut unknown_class = record("moMateCoincident");
    unknown_class.sides[0].class = None;
    assert!(stated(&unknown_class).is_none());

    let mut feature = record("moMateCoincident");
    feature.sides[0].features.push("Top Plane".to_owned());
    assert!(stated(&feature).is_none());

    let mut extra = record("moMateCoincident");
    extra.sides.push(MateSide {
        class: Some("moPlaneRef_w".to_owned()),
        listed: false,
        instances: Vec::new(),
        surfaces: Vec::new(),
        features: Vec::new(),
    });
    assert!(stated(&extra).is_none());

    let mut one_operand = record("moMateCoincident");
    one_operand.operand_count = Some(1);
    assert!(stated(&one_operand).is_none());

    let mut two_faces = record("moMateCoincident");
    two_faces.sides[0].surfaces.push("face-c".to_owned());
    assert!(stated(&two_faces).is_none());

    let mut unplaced = record("moMateCoincident");
    unplaced.components[1].occurrence = None;
    assert!(stated(&unplaced).is_none());
}
