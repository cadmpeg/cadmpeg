// SPDX-License-Identifier: Apache-2.0

use super::*;

fn path(radius: f64, pitch: f64, hand: Hand) -> HelicalPath {
    HelicalPath {
        line: None,
        radius,
        pitch,
        hand,
    }
}

fn modeled_internal() -> DesignThreadConstruction {
    let mut construction = super::super::tests::construction();
    construction.extended = None;
    construction
}

#[test]
fn matching_helices_that_agree_state_the_hand() {
    let construction = modeled_internal();
    let paths = [
        path(4.2, 1.5, Hand::Left),
        path(5.4, 1.5, Hand::Left),
        path(4.2, 2.0, Hand::Right),
        path(9.0, 1.5, Hand::Right),
    ];
    assert_eq!(
        hand(&paths, &[], &construction),
        HelixHand::Read(Hand::Left)
    );
}

#[test]
fn matching_helices_that_disagree_state_no_hand() {
    let construction = modeled_internal();
    let paths = [path(4.2, 1.5, Hand::Left), path(5.4, 1.5, Hand::Right)];
    assert_eq!(hand(&paths, &[], &construction), HelixHand::Unread);
}
