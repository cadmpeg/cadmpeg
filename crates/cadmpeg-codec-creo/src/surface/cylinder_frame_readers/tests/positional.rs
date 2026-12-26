// SPDX-License-Identifier: Apache-2.0

use crate::test_support::positional_cylinder_frame;
use cadmpeg_ir::scalar::PositiveLength;

use crate::surface::cylinder_frame_readers::unique_positional_cylinder_frame;
use crate::surface::PositionalCylinderFrame;

#[test]
fn positional_cylinder_frame_rejects_nonfinite_or_nonpositive_components() {
    let valid = positional_cylinder_frame(
        [0.0, 1.0, 2.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        3.0,
        Some(4.0),
    );

    assert!(PositionalCylinderFrame::new(
        {
            let mut value = valid.frame().origin();
            value[1] = f64::NAN;
            value
        },
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        f64::INFINITY,
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, 2.0],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, f64::NAN],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        [0.0, 0.0, f64::INFINITY],
        valid.frame().ref_direction(),
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [0.0, 1.0, 1.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [f64::NAN, 0.0, 0.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        [f64::NEG_INFINITY, 0.0, 0.0],
        valid.radius.get(),
        valid.length.map(PositiveLength::get)
    )
    .is_none());

    assert!(PositionalCylinderFrame::new(
        valid.frame().origin(),
        valid.frame().axis(),
        valid.frame().ref_direction(),
        valid.radius.get(),
        Some(0.0)
    )
    .is_none());
}

#[test]
fn positional_cylinder_frame_rejects_conflicting_grammar_candidates() {
    let first = positional_cylinder_frame(
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 0.0],
        2.0,
        Some(8.0),
    );
    assert_eq!(
        unique_positional_cylinder_frame([first, first]),
        Some(first)
    );

    let conflicting = positional_cylinder_frame(
        first.frame().origin(),
        first.frame().axis(),
        first.frame().ref_direction(),
        3.0,
        first.length().map(PositiveLength::get),
    );
    assert_eq!(unique_positional_cylinder_frame([first, conflicting]), None);
}
