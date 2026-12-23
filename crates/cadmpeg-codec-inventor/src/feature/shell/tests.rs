// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::operation::operands::FaceRead;
use cadmpeg_ir::scalar::PositiveLength;

fn shell(direction: Option<u16>) -> Operation {
    Operation::Shell {
        direction,
        overrides: Vec::new(),
        removed: FaceRead::Empty,
        thickness: PositiveLength::new(5.0).expect("positive"),
    }
}

#[test]
fn shell_direction_values_charge_the_assumption_code() {
    for direction in 0..=2u16 {
        let operations = [shell(Some(direction))];
        let losses = direction_losses(&operations);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            "feature.shell-direction-assumed"
        );
        let expected = if direction == 2 {
            "0 one-sided"
        } else {
            "1 one-sided"
        };
        assert!(losses[0].message.contains(expected));
    }
}

#[test]
fn shell_without_a_direction_charges_no_assumption() {
    assert!(direction_losses(&[shell(None)]).is_empty());
    assert!(direction_losses(&[]).is_empty());
}

#[test]
fn a_shell_extension_that_is_not_null_charges_its_own_loss() {
    use crate::feature::operation::Operations;
    use crate::feature::tests::test_feature;
    let ten = test_feature(100, 10, &[(1, 1)]);
    let null = test_feature(101, 11, &[(1, 1)]);
    let extended = test_feature(102, 11, &[(1, 1), (10, 5)]);
    let other = test_feature(103, 11, &[(1, 1), (10, 5)]);
    let operations = Operations::from([
        (ten.id(), shell(None)),
        (null.id(), shell(None)),
        (extended.id(), shell(None)),
    ]);
    let id = extended.id();
    let losses = extension_losses(&[ten, null, extended, other], &operations);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.shell-extension-native"
    );
    assert!(losses[0].message.contains(&id));
}
