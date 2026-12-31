// SPDX-License-Identifier: Apache-2.0
//! Circular patterns whose arc has each record length
//! (`docs/formats/solidedge.md` §5.2, §8.1).

use super::*;
use crate::test_support::arcs::ArcRecord;
use crate::test_support::pattern_tables::{table_document, table_objects};

const VALUES: [f64; 5] = [0.020, 0.015, 0.01, 0.0, TAU];
const SENSE: &str = "feature.pattern-sense-assumed";
const ASSUMED: &str = "sketch.arc-field-assumed";
const UNREAD: &str = "feature.pattern-unread";

fn circular(record: ArcRecord) -> DecodeResult {
    decode(pattern_document(&PatternSpec {
        frame: &XY,
        seed: 10,
        kind: 2,
        counts: [3, 0],
        steps: [FRAC_PI_6, 0.0],
        geometry: &[Member2d::ArcRecord(record)],
        guid: true,
    }))
}

fn has(result: &DecodeResult, code: &str) -> bool {
    codes(result).iter().any(|found| found == code)
}

fn assert_circular(result: &DecodeResult) {
    let PatternLayout::Circular(CircularLayout { axis, angular, .. }) = &pattern(result).layout
    else {
        panic!("expected a circular layout");
    };
    let origin = axis.resolved.as_ref().unwrap().origin.get();
    assert!(near3([origin.x, origin.y, origin.z], [20.0, 15.0, 0.0]));
    assert_angle_pitch(angular, 3, FRAC_PI_6);
}

#[test]
fn a_pattern_arc_reads_the_same_from_each_record_length() {
    for direction in [0, 1] {
        for record in [
            ArcRecord::without_flags(VALUES, direction),
            ArcRecord::short(VALUES, direction),
            ArcRecord::long(VALUES, direction),
        ] {
            let result = circular(record);
            assert_circular(&result);
            assert_eq!(has(&result, SENSE), direction == 0);
            assert!(!has(&result, ASSUMED));
            assert!(!has(&result, UNREAD));
        }
    }
}

#[test]
fn a_value_between_the_radius_and_the_direction_keeps_the_pattern() {
    let result = circular(ArcRecord {
        unidentified: Some(0.125),
        ..ArcRecord::long(VALUES, 0)
    });
    assert_circular(&result);
    assert!(has(&result, SENSE));
    assert!(has(&result, ASSUMED));
}

#[test]
fn a_pattern_arc_of_another_length_leaves_the_pattern_unresolved() {
    for len in [50, 56, 62, 64] {
        let result = circular(ArcRecord {
            len,
            ..ArcRecord::long(VALUES, 1)
        });
        assert!(unresolved(&result), "{len}");
        assert!(has(&result, UNREAD), "{len}");
    }
}

#[test]
fn a_skipped_instance_follows_the_direction_in_each_record_length() {
    let entries = [[0, 0, 0, 0], [1, 0, 1, 1], [2, 0, 0, 0]];
    for (direction, index) in [(1, 1), (0, 2)] {
        for record in [
            ArcRecord::without_flags(VALUES, direction),
            ArcRecord::short(VALUES, direction),
            ArcRecord::long(VALUES, direction),
        ] {
            let objects = table_objects(
                &PatternSpec {
                    frame: &XY,
                    seed: 13,
                    kind: 2,
                    counts: [3, 1],
                    steps: [TAU / 3.0, 0.0],
                    geometry: &[Member2d::ArcRecord(record)],
                    guid: true,
                },
                Some(&entries),
            );
            let result = decode(table_document(objects, &[10, 13, 11]));
            assert_eq!(
                pattern(&result).instances,
                PatternInstances::Implicit(vec![InstanceOverride {
                    index: InstanceIndex(vec![index]),
                    change: InstanceChange::Skipped,
                }]),
                "{direction}"
            );
        }
    }
}
