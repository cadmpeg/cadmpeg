// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::construction::Construction;
use crate::scalar::Length;

fn path(ids: &[&str]) -> OccurrencePath {
    ids.iter()
        .map(|id| OccurrenceId::try_from(*id).unwrap())
        .collect()
}

fn shifted(x: f64) -> Transform {
    Transform::affine([
        [0.0, -1.0, 0.0, x],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

#[test]
fn a_connector_on_a_component_reads_back_as_its_path_and_frame() {
    let path = path(&["test:model:occurrence#a", "test:model:occurrence#b"]);
    let on = JointConnector::on_component(Some(path.clone()), Anchor::Current, shifted(3.0));
    assert_eq!(on.component_frame(), Some((Some(&path), shifted(3.0))));
    let world = JointConnector::on_component(None, Anchor::Current, shifted(4.0));
    assert_eq!(world.component_frame(), Some((None, shifted(4.0))));
}

#[test]
fn the_steps_give_the_frame_of_a_whole_component_and_the_cache_is_not_read() {
    let path = path(&["test:model:occurrence#a"]);
    let mut on = JointConnector::on_component(Some(path.clone()), Anchor::Current, shifted(3.0));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    frame.resolved = None;
    frame.after.push(PostStep::Fixed(shifted(1.0)));
    let expected = shifted(3.0).compose(shifted(1.0)).unwrap();
    assert_eq!(on.component_frame(), Some((Some(&path), expected)));
}

#[test]
fn a_connector_on_an_element_reads_its_resolved_frame() {
    let path = path(&["test:model:occurrence#a"]);
    let mut on = JointConnector::on_component(Some(path.clone()), Anchor::Current, shifted(3.0));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    // The step is the offset from the element, which is not the frame.
    frame.inputs[0].role = None;
    frame.resolved = FrameValue::from_transform(&shifted(8.0));
    assert_eq!(on.component_frame(), Some((Some(&path), shifted(8.0))));
    let JointConnector::Frame(frame) = &mut on else {
        panic!("a frame connector")
    };
    frame.resolved = None;
    assert_eq!(on.component_frame(), None);
}

#[test]
fn a_connector_that_names_no_component_has_no_component_frame() {
    let mut pick = Picked::component(path(&["test:model:occurrence#a"]));
    pick.context = None;
    let resolved = FrameValue::from_transform(&shifted(1.0));
    let unnamed = JointConnector::Frame(Construction::new(
        vec![ConstructionInput::coincident(Selection::one(
            Anchor::Current,
            pick,
        ))],
        resolved.clone(),
    ));
    assert_eq!(unnamed.component_frame(), None);
    // With no inputs and no steps, the resolved frame is the definition.
    let world = JointConnector::Frame(Construction::new(Vec::new(), resolved));
    assert_eq!(world.component_frame(), Some((None, shifted(1.0))));
}

#[test]
fn the_sense_a_solver_keeps_follows_from_the_placed_frames() {
    let turned = Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, -1.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
    ])
    .unwrap();
    let on =
        |id: &str| JointConnector::on_component(Some(path(&[id])), Anchor::Current, shifted(1.0));
    let mut joint = Joint {
        connectors: [on("test:model:occurrence#a"), on("test:model:occurrence#b")],
        kind: crate::design::ops::shared::JointKind::Parallel,
        alignment: None,
        native_options: std::collections::BTreeMap::new(),
        source_settings: std::collections::BTreeMap::new(),
    };
    let over = |id: &OccurrenceId| {
        Some(if id.as_str().ends_with("#a") {
            Transform::identity()
        } else {
            turned
        })
    };
    let same = |_: &OccurrenceId| Some(turned);
    let unread = |_: &OccurrenceId| None;
    for (alignment, senses) in [
        (None, [false, false, false]),
        (Some(Alignment::Aligned), [false, false, false]),
        (Some(Alignment::Opposed), [true, true, true]),
        (Some(Alignment::Nearest), [true, false, false]),
    ] {
        joint.alignment = alignment;
        assert_eq!(
            [
                joint.opposed(over),
                joint.opposed(same),
                joint.opposed(unread)
            ],
            senses,
            "{:?}",
            joint.alignment
        );
    }
}

/// The freedoms of `motion` as translations then rotations, each in x y z.
fn left(motion: &JointMotion) -> [Option<bool>; 6] {
    DriveAxis::ALL.map(|freedom| motion.leaves(freedom))
}

#[test]
fn each_motion_leaves_the_freedoms_its_kind_names() {
    let (x, z) = (FrameAxis::X, FrameAxis::Z);
    let some = |free: [u8; 6]| free.map(|free| Some(free == 1));
    for (motion, free) in [
        (JointMotion::Rigid, [0, 0, 0, 0, 0, 0]),
        (JointMotion::Revolute { axis: z }, [0, 0, 0, 0, 0, 1]),
        (JointMotion::Slider { axis: x }, [1, 0, 0, 0, 0, 0]),
        (JointMotion::Cylindrical { axis: z }, [0, 0, 1, 0, 0, 1]),
        (JointMotion::Planar { axis: z }, [1, 1, 0, 0, 0, 1]),
        (JointMotion::Ball, [0, 0, 0, 1, 1, 1]),
        (
            JointMotion::PinSlot { axis: z, slide: x },
            [1, 0, 0, 0, 0, 1],
        ),
    ] {
        assert_eq!(left(&motion), some(free), "{motion:?}");
        assert_eq!(
            JointMotion::leaving(|freedom| motion.leaves(freedom) == Some(true)),
            Some(motion)
        );
    }
    let native = JointMotion::Native(cadmpeg_core::nonblank_const!("test:motion"));
    assert_eq!(left(&native), [None; 6]);
}

#[test]
fn a_set_of_freedoms_that_no_motion_leaves_has_no_motion() {
    assert_eq!(JointMotion::leaving(|_| true), None);
    // Two translations and the rotation about one of them.
    assert_eq!(
        JointMotion::leaving(|freedom| matches!(
            freedom,
            DriveAxis::Translation {
                axis: FrameAxis::X | FrameAxis::Y
            } | DriveAxis::Rotation { axis: FrameAxis::X }
        )),
        None
    );
}

#[test]
fn a_range_holds_a_bound_and_is_not_reversed() {
    let length = |value| Length::new(value).unwrap();
    assert_eq!(Bounds::<Length>::literal(None, None), Ok(None));
    assert_eq!(
        Bounds::literal(None, Some(length(2.0))),
        Ok(Some(Bounds {
            min: None,
            max: Some(Dimension::Literal(length(2.0))),
        }))
    );
    assert!(Bounds::literal(Some(length(2.0)), Some(length(2.0))).is_ok());
    assert_eq!(
        Bounds::literal(Some(length(3.0)), Some(length(2.0))),
        Err(Reversed)
    );
}
