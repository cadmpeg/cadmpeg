// SPDX-License-Identifier: Apache-2.0

use super::{read_row, ControlPointRow};
use crate::test_support::tab_cyl_rows::{scalars, TabCylRow};

fn default_row() -> ControlPointRow {
    ControlPointRow {
        u_range: [0.0, 1.0],
        v_range: [-5.0, 2.0],
        corners: [[10.0, 15.0, 27.0], [18.0, 22.0, 30.0]],
        controls: [
            [10.0, 20.0, 30.0],
            [10.0, 20.0, 26.0],
            [18.0, 20.0, 26.0],
            [18.0, 20.0, 30.0],
        ],
        axis: [0.0, 1.0, 0.0],
    }
}

#[test]
fn named_and_positional_structures_state_one_row() {
    for named in [[true; 2], [false, true], [false; 2]] {
        for color in [false, true] {
            let body = TabCylRow {
                named,
                color,
                ..TabCylRow::default()
            }
            .body();
            assert_eq!(read_row(&body), Some(default_row()));
            for end in 0..body.len() {
                assert_eq!(read_row(body.get(..end).expect("prefix")), None);
            }
        }
    }
}

#[test]
fn an_entity_reference_can_precede_the_frame() {
    let mut body = TabCylRow::default().body();
    body.splice(90..90, [0xf7, 32]);
    assert_eq!(read_row(&body), Some(default_row()));
}

#[test]
fn a_control_point_out_of_the_profile_plane_keeps_its_third_coordinate() {
    let mut row = TabCylRow::default();
    row.points[1][2] = 1.5;
    let read = read_row(&row.body()).expect("complete row");
    assert_eq!(read.controls[1], [10.0, 21.5, 26.0]);
}

#[test]
fn frames_that_are_not_right_handed_and_orthonormal_are_refused() {
    let frame = TabCylRow::default().local_system;
    for (slot, value) in [(0, 0.0), (0, 2.0), (0, -1.0), (5, 0.5), (1, 0.1)] {
        let mut local_system = frame;
        local_system[slot] = value;
        let body = TabCylRow {
            local_system,
            ..TabCylRow::default()
        }
        .body();
        assert_eq!(read_row(&body), None, "slot {slot} is {value}");
    }
}

#[test]
fn other_curve_productions_are_refused() {
    let base = TabCylRow::default;
    for named in [[true; 2], [false; 2]] {
        for (what, row) in [
            (
                "reversed curve",
                TabCylRow {
                    flip: 0xf6,
                    ..base()
                },
            ),
            (
                "falling knots",
                TabCylRow {
                    params: [0x0f, 0xe6, 0x18, 0xe6],
                    ..base()
                },
            ),
            (
                "interior knot",
                TabCylRow {
                    params: [0x18, 0xe5, 0x0f, 0xe6],
                    ..base()
                },
            ),
            (
                "five points",
                TabCylRow {
                    count: vec![5],
                    ..base()
                },
            ),
            (
                "a count past the row",
                TabCylRow {
                    count: vec![0xdf, 0xff, 0xff, 0xff, 0xff],
                    ..base()
                },
            ),
            (
                "another point list",
                TabCylRow {
                    repeated_reference: 41,
                    ..base()
                },
            ),
            (
                "values after the points",
                TabCylRow {
                    after_points: scalars([1.0, 0.5, 0.5, 1.0]),
                    ..base()
                },
            ),
        ] {
            let body = TabCylRow { named, ..row }.body();
            assert_eq!(read_row(&body), None, "{what}, names {named:?}");
        }
    }
}
