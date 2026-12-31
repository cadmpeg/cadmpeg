// SPDX-License-Identifier: Apache-2.0

use std::f64::consts::{FRAC_PI_2, PI};

use crate::surface::{PositionalRuledRail, SurfaceBodyBoundary};
use crate::test_support::ruled_rows::{surface_row, Rail};

#[test]
fn mixed_rails_read_in_both_orders_and_both_framings_with_signed_flip() {
    for labelled in [false, true] {
        for line_first in [false, true] {
            for flip in [0x01, 0xf6] {
                let mut rails = [Rail::lower_line(flip), Rail::upper_arc()];
                if !line_first {
                    rails.reverse();
                }
                let records = super::parameter_records(&surface_row(7, labelled, &rails));
                let [record] = records.as_slice() else {
                    panic!("one surface row");
                };
                assert_eq!(
                    record.boundary,
                    if labelled {
                        SurfaceBodyBoundary::NamedRecord
                    } else {
                        SurfaceBodyBoundary::CompoundClose
                    }
                );
                let frame = record.ruled_arc_z_frame().expect("mixed ruled frame");
                assert_eq!(frame.parameter_range(), Some([0.0, FRAC_PI_2]));
                let (line, arc) = if line_first {
                    (frame.first, frame.second)
                } else {
                    (frame.second, frame.first)
                };
                let PositionalRuledRail::Line(line) = line else {
                    panic!("line rail");
                };
                assert_eq!(<[f64; 3]>::from(line.start.get()), [4.0, 0.0, 0.0]);
                assert_eq!(<[f64; 3]>::from(line.end.get()), [0.0, 4.0, 0.0]);
                let arc = arc.arc_z().expect("arc_z rail");
                assert_eq!(<[f64; 3]>::from(arc.center.get()), [0.0, 0.0, 6.0]);
                assert_eq!(arc.radius.get(), 2.0);
                assert!(!arc.end_bound_assumed);
            }
        }
    }
}

#[test]
fn positional_rails_read_without_optional_close_separators() {
    for line_first in [true, false] {
        let mut rails = [
            Rail::Line {
                ends: [[4.0, 0.0, 1.0], [0.0, 4.0, 1.0]],
                flip: 1,
            },
            Rail::upper_arc(),
        ];
        if !line_first {
            rails.reverse();
        }
        let mut row = surface_row(7, false, &rails);
        row.retain(|byte| *byte != 0xe3);
        let records = super::parameter_records(&row);
        let [record] = records.as_slice() else {
            panic!("one surface row")
        };
        let frame = record
            .ruled_arc_z_frame()
            .expect("ruled frame without separators");
        assert_eq!(frame.parameter_range(), Some([0.0, FRAC_PI_2]));
    }
}

#[test]
fn two_lines_and_incomplete_second_rails_remain_unread() {
    for labelled in [false, true] {
        let records = super::parameter_records(&surface_row(
            7,
            labelled,
            &[Rail::lower_line(1), Rail::lower_line(1)],
        ));
        assert_eq!(records.len(), 1);
        assert!(records
            .iter()
            .all(|record| record.ruled_arc_z_frame().is_none()));
        for rails in [
            [Rail::lower_line(1), Rail::upper_arc()],
            [Rail::upper_arc(), Rail::lower_line(1)],
        ] {
            let row = surface_row(7, labelled, &rails);
            let incomplete = row
                .get(..row.len().checked_sub(3).expect("rail body"))
                .expect("truncated row");
            let records = super::parameter_records(incomplete);
            assert!(records
                .iter()
                .all(|record| record.ruled_arc_z_frame().is_none()));
        }
    }
}

#[test]
fn modified_angle_constants_keep_the_stored_bound() {
    for labelled in [false, true] {
        let mut arc = Rail::upper_arc();
        let Rail::Arc { bounds, .. } = &mut arc else {
            panic!("expected an arc rail");
        };
        *bounds = [vec![0x18], vec![0x00, 0x12, 0x1a]];
        let records =
            super::parameter_records(&surface_row(7, labelled, &[Rail::lower_line(1), arc]));
        let [record] = records.as_slice() else {
            panic!("one row")
        };
        let frame = record.ruled_arc_z_frame().expect("modified-constant bound");
        let arc = frame.second.arc_z().expect("arc rail");
        let mut expected = FRAC_PI_2.to_be_bytes();
        expected[7] = 0x1a;
        assert_eq!(arc.t1, f64::from_be_bytes(expected));
        assert!(!arc.end_bound_assumed);
    }
}

#[test]
fn half_turn_end_bound_assumption_has_its_own_loss_only_on_the_inferred_path() {
    for labelled in [false, true] {
        for inferred in [false, true] {
            let arc = Rail::Arc {
                center: [0.0, 0.0, 6.0],
                radius: 2.0,
                ends: [[2.0, 0.0, 6.0], [-2.0, 0.0, 6.0]],
                bounds: [vec![0x12], if inferred { vec![0x11] } else { vec![0x14] }],
                flip: 1,
            };
            let row = surface_row(7, labelled, &[Rail::lower_line(1), arc]);
            let mut losses = Vec::new();
            let records = super::with_decode_ctx(&row, |ctx| {
                crate::surface::parameter_records_with_losses(ctx, &row, &mut losses)
            });
            let [record] = records.as_slice() else {
                panic!("one row")
            };
            let frame = record.ruled_arc_z_frame().expect("half-turn carrier");
            let arc = frame.second.arc_z().expect("arc rail");
            assert!((arc.t1 - (FRAC_PI_2 + PI)).abs() <= 1.0e-12);
            assert_eq!(arc.end_bound_assumed, inferred);
            assert_eq!(
                losses
                    .iter()
                    .filter(|loss| loss.code
                        == crate::loss::CreoLossCode::RuledArcEndBoundAssumed.kind())
                    .count(),
                usize::from(inferred)
            );
        }
    }
}

#[test]
fn decode_ruled_arc_z_body_ignores_e0_in_scalar_tail_before_first_close() {
    let row = surface_row(7, false, &[Rail::lower_line(1), Rail::upper_arc()]);
    // Insert a prefix containing a scalar tail byte 0xe0 before the first 0xe3 close.
    let mut body = vec![0x46, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xe0, 0xe3];
    body.extend_from_slice(&row[6..]);
    let cache = crate::scalar::ScalarCache::default();
    assert!(
        crate::surface::ruled_arc_z::decode_ruled_arc_z_body(&body, &cache).is_some(),
        "0xe0 scalar tail byte before first 0xe3 must not trigger named-record bailout"
    );
}
