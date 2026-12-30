// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::second_extents::{two_extent_document, two_extent_document_with_header};

fn limits(extrude: &Extrude) -> [&Limit<cadmpeg_ir::scalar::Length>; 2] {
    match extrude.span.as_ref().unwrap() {
        Span::Between { start, end } => [start, end],
        other @ Span::Symmetric { .. } => panic!("expected two limits, found {other:?}"),
    }
}

fn expected(kind: f64, depth: f64) -> Limit<cadmpeg_ir::scalar::Length> {
    match kind {
        13.0 => Limit::Amount(Dimension::Literal(
            cadmpeg_ir::scalar::Length::new(depth).unwrap(),
        )),
        14.0 => Limit::Next,
        16.0 => Limit::ThroughAll,
        other => panic!("unexpected test kind {other}"),
    }
}

#[test]
fn two_extents_keep_each_limit_depth_and_direction_with_profile_shifts() {
    for function in [EXTRUDE, CUTOUT] {
        for first in [13.0, 14.0, 16.0] {
            for second in [13.0, 14.0, 16.0] {
                for (side, opposite) in [(1.0, 2.0), (2.0, 1.0)] {
                    for count in [1, 2] {
                        let result = decode(two_extent_document(
                            function,
                            &XY,
                            &[
                                (Slot::Double(first), Slot::Double(side), Slot::Dim(0.007)),
                                (
                                    Slot::Double(second),
                                    Slot::Double(opposite),
                                    Slot::Double(0.003),
                                ),
                            ],
                            count,
                        ));
                        let extrude = extrude_of(&result);
                        assert_eq!(reversed(extrude), side == 1.0);
                        let [start, end] = limits(extrude);
                        assert_eq!(*start, expected(second, 3.0));
                        assert_eq!(*end, expected(first, 7.0));
                        assert_eq!(
                            codes(&result).contains(&"feature.second-extent-assumed".to_owned()),
                            function == EXTRUDE
                        );
                        assert_eq!(design_errors(&result), Vec::<String>::new());
                    }
                }
            }
        }
    }
}

#[test]
fn an_unread_second_extent_keeps_the_first_and_leaves_members_unstated() {
    let cases = [
        (Slot::Double(13.0), Slot::Double(2.0), Slot::Dim(0.003)),
        (Slot::Double(13.0), Slot::Empty, Slot::Dim(0.003)),
        (Slot::Double(13.0), Slot::Dim(1.0), Slot::Dim(0.003)),
        (Slot::Double(13.0), Slot::Double(1.0), Slot::Empty),
        (Slot::Double(13.0), Slot::Double(1.0), Slot::Dim(0.0)),
        (Slot::Double(13.0), Slot::Double(1.0), Slot::Double(-0.003)),
        (
            Slot::Double(13.0),
            Slot::Double(1.0),
            Slot::Double(f64::NAN),
        ),
        (
            Slot::Double(13.0),
            Slot::Double(1.0),
            Slot::Double(f64::INFINITY),
        ),
        (Slot::Double(15.0), Slot::Double(1.0), Slot::Empty),
        (Slot::Double(72.0), Slot::Double(1.0), Slot::Empty),
    ];
    for function in [EXTRUDE, CUTOUT] {
        for second in cases {
            let result = decode(two_extent_document(
                function,
                &XY,
                &[(Slot::Double(14.0), Slot::Double(2.0), Slot::Empty), second],
                1,
            ));
            assert_eq!(one_sided(extrude_of(&result)), &Limit::Next);
            assert_eq!(
                result.ir().design.features[0].unstated,
                Some(cadmpeg_ir::topology::Unstated::Members)
            );
            assert!(codes(&result).contains(&"feature.extent-unread".to_owned()));
        }
    }
}

#[test]
fn absent_or_unrecognized_second_kind_keeps_the_first_extent() {
    for second_kind in [
        Slot::Empty,
        Slot::Dim(13.0),
        Slot::Double(181.0),
        Slot::Double(f64::NAN),
    ] {
        let result = decode(two_extent_document(
            CUTOUT,
            &XY,
            &[
                (Slot::Double(13.0), Slot::Double(2.0), Slot::Dim(0.007)),
                (second_kind, Slot::Empty, Slot::Empty),
            ],
            1,
        ));
        assert_eq!(one_sided(extrude_of(&result)), &expected(13.0, 7.0));
        assert!(!codes(&result).contains(&"feature.second-extent-assumed".to_owned()));
    }
}

#[test]
fn a_slot_header_makes_an_unknown_second_kind_a_loss() {
    for (second_kind, unread) in [
        (Slot::Empty, false),
        (Slot::Dim(13.0), true),
        (Slot::Double(181.0), true),
        (Slot::Double(f64::NAN), true),
    ] {
        let result = decode(two_extent_document_with_header(
            CUTOUT,
            &XY,
            &[
                (Slot::Double(13.0), Slot::Double(2.0), Slot::Dim(0.007)),
                (second_kind, Slot::Empty, Slot::Empty),
            ],
            1,
            true,
        ));
        assert_eq!(one_sided(extrude_of(&result)), &expected(13.0, 7.0));
        assert_eq!(
            codes(&result).contains(&"feature.extent-unread".to_owned()),
            unread
        );
        assert_eq!(
            result.ir().design.features[0].unstated,
            unread.then_some(cadmpeg_ir::topology::Unstated::Members)
        );
    }
}

#[test]
fn symmetric_first_extent_keeps_its_total_measure() {
    let result = decode(two_extent_document(
        CUTOUT,
        &XY,
        &[
            (Slot::Double(13.0), Slot::Double(3.0), Slot::Dim(0.007)),
            (Slot::Double(13.0), Slot::Double(1.0), Slot::Dim(0.003)),
        ],
        1,
    ));
    assert!(matches!(
        extrude_of(&result).span.as_ref(),
        Some(Span::Symmetric {
            amount: Some(Dimension::Literal(amount)),
            measure: Some(SymmetricMeasure::Total),
            ..
        }) if (amount.get() - 7.0).abs() <= EPS_VALUE
    ));
}

#[test]
fn sheet_cut_option_is_not_a_second_extent_even_when_it_matches_a_kind() {
    use crate::test_support::sheet_cutout::sheet_cutout_document;
    let result = decode(sheet_cutout_document(
        crate::feature_list::SHEET_CUTOUT_FUNCTION,
        1,
        Slot::Double(13.0),
        None,
    ));
    let extrude = extrude_of(&result);
    assert_eq!(one_sided(extrude), &Limit::ThroughAll);
    assert!(matches!(
        extrude.native_options.get("solidedge:sheet-cutout-option"),
        Some(NativeOption::Real(Dimension::Literal(value))) if (value.get() - 13.0).abs() <= EPS_VALUE
    ));
    assert!(!codes(&result).contains(&"feature.extent-unread".to_owned()));
}
