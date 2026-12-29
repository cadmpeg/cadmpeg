// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_test_support::ids::mint;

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
