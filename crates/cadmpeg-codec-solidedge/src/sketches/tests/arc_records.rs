// SPDX-License-Identifier: Apache-2.0
//! The record lengths of an arc member (`docs/formats/solidedge.md` §5.2).

use std::f64::consts::{FRAC_PI_2, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::topology::Unstated;

use super::{codes, curves, decode, messages, with_members, EPS_MM, EXTRUDE, SET, XY};
use crate::feature_list::feature_id;
use crate::test_support::arcs::ArcRecord;
use crate::test_support::{profile_group, sketch_document_with_classes, Member2d, SKETCH_CLASSES};

const ASSUMED: &str = "sketch.arc-field-assumed";
const UNREAD: &str = "sketch.unread";

fn arc_values([start, end]: [f64; 2]) -> [f64; 5] {
    [0.034, 0.024, 0.006, start, end]
}

fn assert_arc(result: &DecodeResult, ends: [f64; 2]) {
    let [PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    }] = curves(result)[..]
    else {
        panic!("expected one arc");
    };
    assert!((center.get().u - 34.0).abs() <= EPS_MM);
    assert!((center.get().v - 24.0).abs() <= EPS_MM);
    assert!((radius.get() - 6.0).abs() <= EPS_MM);
    assert!((start.get() - ends[0]).abs() <= EPS_MM, "{start:?}");
    assert!((end.get() - ends[1]).abs() <= EPS_MM, "{end:?}");
}

#[test]
fn an_arc_reads_the_same_from_each_record_length_and_class_names() {
    let older = SKETCH_CLASSES.map(|class| match class {
        "CLSID_JArc2d" => "Arc Object",
        other => other,
    });
    for (stored, direction, ends) in [
        ([0.25, 2.0], 1, [0.25, 2.0]),
        ([2.0, 0.25], 0, [0.25, 2.0]),
        ([0.25, 2.0], 0, [2.0 - TAU, 0.25]),
        ([0.5, 5.0], 1, [0.5, 5.0]),
        ([5.0, 0.5], 0, [0.5, 5.0]),
    ] {
        let values = arc_values(stored);
        for record in [
            ArcRecord::without_flags(values, direction),
            ArcRecord::short(values, direction),
            ArcRecord::long(values, direction),
        ] {
            for classes in [&SKETCH_CLASSES, &older] {
                let members = [Member2d::ArcRecord(record)];
                let result = decode(sketch_document_with_classes(
                    EXTRUDE,
                    72,
                    SET + 1,
                    vec![profile_group(SET, &XY, 1, 200, &members)],
                    classes,
                ));
                assert_arc(&result, ends);
                assert!(!codes(&result)
                    .iter()
                    .any(|code| code.starts_with("sketch.")));
            }
        }
    }
}

#[test]
fn the_ends_of_an_arc_meet_its_neighbouring_lines_in_each_record_length() {
    for (stored, direction) in [([0.0, FRAC_PI_2], 1), ([FRAC_PI_2, 0.0], 0)] {
        let values = [0.01, 0.0, 0.005, stored[0], stored[1]];
        for record in [
            ArcRecord::without_flags(values, direction),
            ArcRecord::short(values, direction),
            ArcRecord::long(values, direction),
        ] {
            let result = with_members(
                &XY,
                &[
                    Member2d::Line([0.01, 0.0, 0.015, 0.0]),
                    Member2d::ArcRecord(record),
                    Member2d::Line([0.01, 0.005, 0.01, 0.0]),
                ],
            );
            let [PlanarCurve::Line { end: before, .. }, PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            }, PlanarCurve::Line { start: after, .. }] = curves(&result)[..]
            else {
                panic!("expected an arc between two lines");
            };
            for (angle, line_end) in [(start, before), (end, after)] {
                let (sin, cos) = angle.get().sin_cos();
                let u = center.get().u + radius.get() * cos;
                let v = center.get().v + radius.get() * sin;
                assert!((u - line_end.get().u).abs() <= EPS_MM);
                assert!((v - line_end.get().v).abs() <= EPS_MM);
            }
        }
    }
}

#[test]
fn a_long_arc_record_keeps_the_assumption_for_an_unknown_direction() {
    let record = ArcRecord::long(arc_values([0.25, 2.0]), 2);
    let result = with_members(&XY, &[Member2d::ArcRecord(record)]);
    assert_arc(&result, [0.25, 2.0]);
    assert_eq!(messages(&result, "sketch.arc-direction-assumed").len(), 1);
}

#[test]
fn a_long_arc_record_ends_in_its_role_word() {
    for (flags, construction, centerline) in [
        (0, Some(false), None),
        (0x8000_0016, Some(true), None),
        (0x8000_0018, Some(true), Some(true)),
    ] {
        let record = ArcRecord {
            flags,
            ..ArcRecord::long(arc_values([0.25, 2.0]), 1)
        };
        let result = with_members(&XY, &[Member2d::ArcRecord(record)]);
        assert_arc(&result, [0.25, 2.0]);
        let [entity] = &result.ir().design.sketch_entities[..] else {
            panic!("expected one entity");
        };
        assert_eq!(entity.construction, construction, "{flags:#x}");
        assert_eq!(entity.centerline, centerline, "{flags:#x}");
    }
}

#[test]
fn an_arc_record_without_role_flags_states_no_role() {
    let record = ArcRecord {
        flags: 0x8000_0016,
        ..ArcRecord::without_flags(arc_values([0.25, 2.0]), 1)
    };
    let result = with_members(&XY, &[Member2d::ArcRecord(record)]);
    assert_arc(&result, [0.25, 2.0]);
    assert!(messages(&result, UNREAD).is_empty());
    let [entity] = &result.ir().design.sketch_entities[..] else {
        panic!("expected one entity");
    };
    assert_eq!((entity.construction, entity.centerline), (None, None));
}

#[test]
fn a_value_between_the_radius_and_the_direction_keeps_the_arc() {
    for (value, losses) in [(0.0, 0), (-0.0, 0), (0.125, 1), (-3.0, 1), (f64::NAN, 1)] {
        let record = ArcRecord {
            unidentified: Some(value),
            ..ArcRecord::long(arc_values([2.0, 0.25]), 0)
        };
        let result = with_members(&XY, &[Member2d::ArcRecord(record)]);
        assert_arc(&result, [0.25, 2.0]);
        assert_eq!(messages(&result, ASSUMED).len(), losses, "{value}");
        assert!(messages(&result, UNREAD).is_empty());
    }
}

#[test]
fn an_arc_record_of_another_length_is_unread() {
    let values = arc_values([0.25, 2.0]);
    for record in [ArcRecord::short(values, 1), ArcRecord::long(values, 1)] {
        for len in [34, 50, 52, 54, 56, 62, 64, 71] {
            let members = [
                Member2d::Line([0.0, 0.0, 0.01, 0.0]),
                Member2d::ArcRecord(ArcRecord { len, ..record }),
            ];
            let result = with_members(&XY, &members);
            assert!(
                matches!(curves(&result)[..], [PlanarCurve::Line { .. }]),
                "{len}"
            );
            assert_eq!(messages(&result, UNREAD).len(), 1, "{len}");
            assert!(messages(&result, ASSUMED).is_empty(), "{len}");
            let feature = result
                .ir()
                .design
                .features
                .iter()
                .find(|feature| feature.id == feature_id(10))
                .unwrap();
            assert_eq!(feature.unstated, Some(Unstated::Members), "{len}");
        }
    }
}
