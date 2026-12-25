// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_test_support::ids::mint;

#[test]
fn shell_keeps_empty_removed_faces_and_unknown_side() {
    let (FeatureOperation::Shell(value), None) = marked(&operation::Operation::Shell {
        direction: None,
        overrides: Vec::new(),
        removed: operands::FaceRead::Empty,
        thickness: positive(2.0),
    }) else {
        panic!("shell");
    };
    assert!(
        matches!(value.removed.picks, cadmpeg_ir::design::selection::Picks::Named(members) if members.as_slice().is_empty())
    );
    assert_eq!(
        value.thickness,
        Some(cadmpeg_ir::design::options::Thickness::OneSide {
            value: Some(Dimension::Literal(positive(2.0))),
            side: None
        })
    );
}

#[test]
fn shell_wall_and_thicken_bind_their_thickness() {
    use cadmpeg_ir::design::options::Thickness;
    let id = mint::<cadmpeg_ir::design::ids::ParameterId>("inventor:design:parameter#thickness");
    let bound = |recorded: &operation::Operation, thickness_slot| {
        let (mut stated, _, _) = recorded::stated(recorded, selections::SketchData::default());
        bind_operands(&mut stated, recorded, &|slot| {
            (slot == thickness_slot).then(|| id.clone())
        });
        stated
    };
    let shell = operation::Operation::Shell {
        direction: None,
        overrides: Vec::new(),
        removed: operands::FaceRead::Empty,
        thickness: positive(2.0),
    };
    let FeatureOperation::Shell(shell) = bound(&shell, 3) else {
        panic!("shell")
    };
    assert!(
        matches!(shell.thickness, Some(Thickness::OneSide { value: Some(Dimension::Parameter(ref p)), .. }) if p == &id)
    );
    let FeatureOperation::SheetMetal(wall) = bound(&wall_record(), 3) else {
        panic!("wall")
    };
    assert!(
        matches!(wall.kind, SheetMetalKind::Wall { thickness: Some(Dimension::Parameter(ref p)), .. } if p == &id)
    );
    let plate = operation::Operation::AttachedPlate {
        profile: native_profile(PROFILE_NAME),
        thickness: positive(2.0),
        side: operands::PlateSide::Forward,
        attachment: edges(SELECTION),
    };
    let FeatureOperation::SheetMetal(plate) = bound(&plate, 3) else {
        panic!("attached plate")
    };
    assert!(
        matches!(plate.kind, SheetMetalKind::Wall { thickness: Some(Dimension::Parameter(ref p)), .. } if p == &id)
    );
    let thicken = operation::Operation::Thicken {
        controls: None,
        faces: faces(),
        thickness: positive(2.0),
    };
    let FeatureOperation::Thicken(thicken) = bound(&thicken, 6) else {
        panic!("thicken")
    };
    assert!(
        matches!(thicken.thickness, Some(Thickness::OneSide { value: Some(Dimension::Parameter(ref p)), .. }) if p == &id)
    );
}

#[test]
fn shell_projects_direction_and_override_dimensions() {
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    let faces = operands::FaceRead::Native("inventor:faces#override".into());
    for direction in 0..=2 {
        let (FeatureOperation::Shell(shell), None) = marked(&operation::Operation::Shell {
            direction: Some(direction),
            overrides: vec![(faces.clone(), positive(7.0), String::new())],
            removed: operands::FaceRead::Empty,
            thickness: positive(5.0),
        }) else {
            panic!("Shell");
        };
        assert_eq!(
            shell.faces[0].thickness,
            Some(Dimension::Literal(positive(7.0)))
        );
        assert_eq!(
            shell.thickness,
            Some(match direction {
                0 | 1 => Thickness::OneSide {
                    value: Some(Dimension::Literal(positive(5.0))),
                    side: Some(if direction == 0 {
                        WallSide::Inside
                    } else {
                        WallSide::Outside
                    })
                },
                _ => Thickness::Symmetric(Dimension::Literal(positive(5.0))),
            })
        );
    }
}
