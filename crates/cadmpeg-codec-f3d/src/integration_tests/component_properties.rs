// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion saves whose component aggregates store part numbers and
//! descriptions.

use crate::loss::F3dLossCode;

/// The part number and the description of each definition of a decode that
/// states one, in the order of the part numbers.
fn stated(bytes: &[u8]) -> Vec<(Option<String>, Option<String>)> {
    let result = crate::test_support::native_fixture::decode_full(bytes);
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    for code in [
        F3dLossCode::ComponentPropertiesUnread,
        F3dLossCode::ComponentPropertyUnassigned,
        F3dLossCode::ComponentPropertiesUnplaced,
    ] {
        assert!(result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code != code.kind()));
    }
    let mut stated = result
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.part_number.is_some() || definition.description.is_some())
        .map(|definition| {
            (
                definition.part_number.clone(),
                definition.description.clone(),
            )
        })
        .collect::<Vec<_>>();
    stated.sort();
    stated
}

fn part_number(text: &str) -> (Option<String>, Option<String>) {
    (Some(text.to_owned()), None)
}

#[test]
fn a_single_part_states_the_part_number_on_the_file_root() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_two_sided_signs.f3d");
    let result = crate::test_support::native_fixture::decode_full(bytes);
    let root = result
        .ir()
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .unwrap();
    assert_eq!(root.part_number.as_deref(), Some("2026-11-27-17-40-53-296"));
    assert_eq!(stated(bytes), [part_number("2026-11-27-17-40-53-296")]);
}

#[test]
fn each_component_states_its_own_part_number() {
    assert_eq!(
        stated(include_bytes!(
            "../../../../corpus/f3d/joint_revolute_limits.f3d"
        )),
        [
            part_number("2026-11-27-13-06-07-349"),
            part_number("2026-11-27-13-09-57-152"),
        ]
    );
}

#[test]
fn an_archive_member_keeps_its_part_number_and_its_description() {
    assert_eq!(
        stated(include_bytes!(
            "../../../../corpus/f3d/component_insert_moved_by_joint.f3z"
        )),
        [
            part_number("2026-11-25-20-00-51-726"),
            part_number("2026-11-25-20-05-33-043"),
            (
                Some("DIN 912 - M3 x 0.5 x 12 Steel 4.6 Plain".to_owned()),
                Some("Hexagon Socket Head Cap Screw DIN 912 - M3 x 0.5 x 12".to_owned()),
            ),
        ]
    );
}
