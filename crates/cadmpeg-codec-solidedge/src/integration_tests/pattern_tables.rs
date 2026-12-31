// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{PatternLayout, Spacing};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::feature_list::feature_id;
use crate::loss::SolidEdgeLossCode;
use crate::test_support::pattern_tables::*;
use crate::test_support::{decode, Member2d, PatternSpec, ProfileFrame};

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};
const LINES: [Member2d; 2] = [
    Member2d::Line([0.0, 0.0, 0.03, 0.0]),
    Member2d::Line([0.03, 0.0, 0.03, 0.02]),
];
const ACTIVE: [[u32; 4]; 3] = [[0, 0, 0, 0], [1, 0, 0, 0], [2, 0, 0, 0]];
const SKIPPED: [[u32; 4]; 3] = [[0, 0, 0, 0], [1, 0, 1, 1], [2, 0, 0, 0]];

fn spec() -> PatternSpec<'static> {
    PatternSpec {
        frame: &XY,
        seed: 13,
        kind: 1,
        counts: [3, 1],
        steps: [0.015, 0.0],
        geometry: &LINES,
        guid: true,
    }
}

fn operation(result: &DecodeResult, id: u32) -> &FeatureOperation {
    &result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == feature_id(id))
        .unwrap()
        .definition
        .operation
}

fn pattern(result: &DecodeResult, id: u32) -> &Pattern {
    let FeatureOperation::Pattern(pat) = operation(result, id) else {
        panic!("expected a pattern");
    };
    pat
}

fn seeds(pat: &Pattern) -> Vec<PickTarget> {
    let PatternSeeds::Features { features, .. } = &pat.seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(members) = &features.picks else {
        panic!("expected named feature seeds");
    };
    members
        .as_slice()
        .iter()
        .map(|pick| pick.target.clone())
        .collect()
}

fn has_loss(result: &DecodeResult, code: SolidEdgeLossCode) -> bool {
    let expected = code.note("").code;
    result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == expected)
}

fn skipped(indices: &[&[i32]]) -> PatternInstances {
    PatternInstances::Implicit(
        indices
            .iter()
            .map(|index| InstanceOverride {
                index: InstanceIndex(index.to_vec()),
                change: InstanceChange::Skipped,
            })
            .collect(),
    )
}

fn smart_objects(table: Option<&[[u32; 4]]>) -> Vec<crate::test_support::Object> {
    let mut objects = table_objects(&spec(), table);
    objects.retain(|object| object.id != 12);
    objects
        .iter_mut()
        .find(|object| object.id == 11)
        .unwrap()
        .body = smart_body([3, 1], &[0, 0, 1], &[10, 13], &[(30, 2)]);
    objects.push(object(30, 2, smart_results(&[40, 41])));
    objects.push(object(40, 1, chained("JMProtrusionFunction", 13)));
    objects.push(object(41, 1, chained("JMProtrusionFunction", 40)));
    objects
}

#[test]
fn pattern_tables_fast_patterns_keep_suppressed_positions_and_all_seeds() {
    let result = decode(table_document(
        table_objects(&spec(), Some(&SKIPPED)),
        &[10, 13, 11],
    ));
    let pat = pattern(&result, 11);
    assert_eq!(pat.instances, skipped(&[&[1]]));
    assert_eq!(
        seeds(pat),
        vec![
            PickTarget::FeatureResult(feature_id(10)),
            PickTarget::FeatureResult(feature_id(13))
        ]
    );
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
    let PatternLayout::Linear(linear) = &pat.layout else {
        panic!("expected linear layout");
    };
    assert!(matches!(
        linear.first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            ..
        }
    ));
    let Spacing::Pitch {
        count: Some(Dimension::Literal(count)),
        ..
    } = linear.first.run.spacing
    else {
        panic!("expected a count");
    };
    let PatternInstances::Implicit(skipped) = &pat.instances else {
        panic!("expected implicit instances");
    };
    let active_copies = usize::try_from(count).unwrap() - 1 - skipped.len();
    assert_eq!(
        active_copies,
        SKIPPED.iter().skip(1).filter(|entry| entry[2] == 0).count()
    );
}

#[test]
fn pattern_tables_two_runs_and_circular_patterns_keep_skipped_indices() {
    let mut two = spec();
    two.counts = [2, 2];
    two.steps[1] = 0.02;
    let entries = [[1, 1, 0, 0], [0, 0, 0, 0], [1, 0, 1, 1], [0, 1, 1, 1]];
    let result = decode(table_document(
        table_objects(&two, Some(&entries)),
        &[10, 13, 11],
    ));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[0, 1], &[1, 0]]));
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
    let arc = [Member2d::DirectedArc(
        [0.0, 0.0, 0.01, 0.0, std::f64::consts::TAU],
        1,
    )];
    let mut circular = spec();
    circular.kind = 2;
    circular.geometry = &arc;
    circular.steps[0] = std::f64::consts::TAU / 3.0;
    let result = decode(table_document(
        table_objects(&circular, Some(&SKIPPED)),
        &[10, 13, 11],
    ));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[1]]));
}

#[test]
fn pattern_tables_three_by_two_has_five_positions_with_the_seed() {
    let rectangular = PatternSpec {
        counts: [3, 2],
        steps: [0.01, 0.015],
        ..spec()
    };
    let entries = [
        [0, 0, 0, 0],
        [0, 1, 0, 0],
        [1, 0, 0, 0],
        [1, 1, 1, 1],
        [2, 0, 0, 0],
        [2, 1, 0, 0],
    ];
    let result = decode(table_document(
        table_objects(&rectangular, Some(&entries)),
        &[10, 13, 11],
    ));
    let pat = pattern(&result, 11);
    assert_eq!(pat.instances, skipped(&[&[1, 1]]));
    assert_eq!(
        seeds(pat),
        vec![
            PickTarget::FeatureResult(feature_id(10)),
            PickTarget::FeatureResult(feature_id(13))
        ]
    );
    let PatternLayout::Linear(linear) = &pat.layout else {
        panic!("expected a linear layout");
    };
    let second = linear.second.as_ref().unwrap();
    let mut runs = Vec::new();
    for run in [&linear.first, second] {
        let Spacing::Pitch {
            count: Some(Dimension::Literal(count)),
            pitch: Some(Dimension::Literal(pitch)),
        } = run.run.spacing
        else {
            panic!("expected literal spacing");
        };
        runs.push((count, pitch.get(), run.direction.resolved.unwrap()));
    }
    let PatternInstances::Implicit(skipped) = &pat.instances else {
        panic!("expected implicit instances");
    };
    let mut positions = Vec::new();
    for first in 0..runs[0].0 {
        for second in 0..runs[1].0 {
            let index = InstanceIndex(vec![
                i32::try_from(first).unwrap(),
                i32::try_from(second).unwrap(),
            ]);
            if skipped.iter().any(|instance| {
                instance.index == index && matches!(instance.change, InstanceChange::Skipped)
            }) {
                continue;
            }
            let first_step = f64::from(first) * runs[0].1;
            let second_step = f64::from(second) * runs[1].1;
            let first_direction = runs[0].2.as_raw();
            let second_direction = runs[1].2.as_raw();
            positions.push([
                first_step * first_direction.x + second_step * second_direction.x,
                first_step * first_direction.y + second_step * second_direction.y,
                first_step * first_direction.z + second_step * second_direction.z,
            ]);
        }
    }
    let expected = [
        [0.0, 0.0, 0.0],
        [0.0, 15.0, 0.0],
        [10.0, 0.0, 0.0],
        [20.0, 0.0, 0.0],
        [20.0, 15.0, 0.0],
    ];
    assert_eq!(positions.len(), expected.len());
    for (position, expected) in positions.iter().zip(expected) {
        for (coordinate, expected) in position.iter().zip(expected) {
            assert!((coordinate - expected).abs() < 1e-9);
        }
    }
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
}

#[test]
fn pattern_tables_invalid_tables_keep_the_layout_and_charge_the_loss() {
    let cases: Vec<Vec<[u32; 4]>> = vec![
        vec![],
        ACTIVE[..2].to_vec(),
        vec![ACTIVE[0], ACTIVE[1], ACTIVE[1]],
        vec![ACTIVE[0], [3, 0, 0, 0], ACTIVE[2]],
        vec![ACTIVE[0], [1, 1, 0, 0], ACTIVE[2]],
        vec![[0, 0, 1, 1], ACTIVE[1], ACTIVE[2]],
        vec![ACTIVE[0], [1, 0, 2, 2], ACTIVE[2]],
        vec![ACTIVE[0], [1, 0, 1, 0], ACTIVE[2]],
        vec![ACTIVE[0], [1, 0, 0, 1], ACTIVE[2]],
    ];
    for entries in cases {
        let result = decode(table_document(
            table_objects(&spec(), Some(&entries)),
            &[10, 13, 11],
        ));
        assert_eq!(pattern(&result, 11).instances, skipped(&[]));
        assert!(
            has_loss(&result, SolidEdgeLossCode::FeaturePatternOccurrencesUnread),
            "{entries:?}"
        );
    }
    for table in [false, true] {
        let mut objects = table_objects(&spec(), table.then_some(&ACTIVE));
        if table {
            objects
                .iter_mut()
                .find(|object| object.id == 200)
                .unwrap()
                .body
                .pop();
        }
        let result = decode(table_document(objects, &[10, 13, 11]));
        assert_eq!(pattern(&result, 11).instances, skipped(&[]));
        assert!(has_loss(
            &result,
            SolidEdgeLossCode::FeaturePatternOccurrencesUnread
        ));
    }
}

#[test]
fn pattern_tables_smart_patterns_use_group_suppression_when_the_table_is_unread() {
    for table in [None, Some(SKIPPED.as_slice())] {
        let mut objects = smart_objects(table);
        objects.push(object(15, 1, chained("JMProtrusionFunction", 41)));
        let result = decode(table_document(objects, &[10, 13, 11, 15]));
        assert_eq!(pattern(&result, 11).instances, skipped(&[&[1]]));
        assert!(!has_loss(
            &result,
            SolidEdgeLossCode::FeaturePatternOccurrencesUnread
        ));
        assert!(!has_loss(&result, SolidEdgeLossCode::FeatureUnlisted));
        let cadmpeg_ir::design::container::Container::Ordered { members, .. } =
            &result.ir().design.containers[0]
        else {
            panic!("expected timeline");
        };
        assert_eq!(
            members,
            &vec![
                Member::Feature(feature_id(10)),
                Member::Feature(feature_id(13)),
                Member::Feature(feature_id(11)),
                Member::Feature(feature_id(15))
            ]
        );
    }
}

#[test]
fn pattern_tables_the_parameter_table_prevails_over_smart_group_entries() {
    let result = decode(table_document(smart_objects(Some(&ACTIVE)), &[10, 13, 11]));
    assert_eq!(pattern(&result, 11).instances, skipped(&[]));
    assert!(has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
}

#[test]
fn pattern_tables_mirror_of_smart_pattern_states_each_active_copy_once() {
    let mut objects = smart_objects(Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[40, 41],
        &[10, 13],
        ([0.0; 3], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    let mirror = pattern(&result, 14);
    assert!(matches!(mirror.layout, PatternLayout::Mirror(_)));
    assert_eq!(
        seeds(mirror),
        vec![PickTarget::FeatureResult(feature_id(11))]
    );
    assert_eq!(mirror.instances, skipped(&[]));
    assert!(!has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
    assert!(!result
        .ir()
        .design
        .features
        .iter()
        .any(|feature| [40, 41, 60, 61]
            .iter()
            .any(|&id| feature.id == feature_id(id))));
    let mut objects = smart_objects(Some(&SKIPPED));
    objects.extend(mirror_objects(&[40], &[10], ([0.0; 3], [1.0, 0.0, 0.0])));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    assert_eq!(
        operation(&result, 14),
        &FeatureOperation::unresolved(OperationFamily::Pattern)
    );
    assert!(has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
}

#[test]
fn pattern_tables_mirror_of_only_fast_pattern_reflects_runs_and_keeps_suppression() {
    let mut objects = table_objects(&spec(), Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[12],
        &[10, 13],
        ([0.0; 3], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    let pat = pattern(&result, 14);
    assert_eq!(
        seeds(pat),
        vec![
            PickTarget::FeatureResult(feature_id(10)),
            PickTarget::FeatureResult(feature_id(13))
        ]
    );
    assert_eq!(pat.instances, skipped(&[&[1]]));
    let PatternLayout::Linear(linear) = &pat.layout else {
        panic!("expected reflected linear layout");
    };
    let direction = linear.first.direction.resolved.unwrap();
    assert!((direction.as_raw().x + 1.0).abs() < 1e-9);
    assert!(
        matches!(linear.first.run.spacing, Spacing::Pitch { count: Some(Dimension::Literal(3)), pitch: Some(Dimension::Literal(pitch)) } if (pitch.get() - 15.0).abs() < 1e-9)
    );
    assert!(!has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
}

#[test]
fn pattern_tables_mirror_of_fast_pattern_with_its_seeds_is_a_single_mirror() {
    let mut objects = table_objects(&spec(), Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[10, 13, 12],
        &[60, 61],
        ([0.0; 3], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    let pat = pattern(&result, 14);
    assert!(matches!(pat.layout, PatternLayout::Mirror(_)));
    assert_eq!(
        seeds(pat),
        vec![
            PickTarget::FeatureResult(feature_id(10)),
            PickTarget::FeatureResult(feature_id(13)),
            PickTarget::FeatureResult(feature_id(11))
        ]
    );
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeatureMirrorLayoutAssumed
    ));
}

#[test]
fn pattern_tables_circular_mirror_reverses_pitch_about_the_same_axis() {
    let arc = [Member2d::DirectedArc(
        [0.0, 0.0, 0.01, 0.0, std::f64::consts::TAU],
        1,
    )];
    let mut circular = spec();
    circular.kind = 2;
    circular.steps[0] = std::f64::consts::TAU / 3.0;
    circular.geometry = &arc;
    let mut objects = table_objects(&circular, Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[12],
        &[10, 13],
        ([0.0; 3], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    let PatternLayout::Circular(layout) = &pattern(&result, 14).layout else {
        panic!("expected circular layout");
    };
    assert!(
        matches!(layout.angular.spacing, Spacing::Pitch { count: Some(Dimension::Literal(3)), pitch: Some(Dimension::Literal(pitch)) } if (pitch.get() + std::f64::consts::TAU / 3.0).abs() < 1e-9)
    );
    assert_eq!(
        layout.axis,
        match &pattern(&result, 11).layout {
            PatternLayout::Circular(layout) => layout.axis.clone(),
            _ => panic!("expected circular source"),
        }
    );
    assert_eq!(pattern(&result, 14).instances, skipped(&[&[1]]));
}

#[test]
fn pattern_tables_fast_pattern_mirror_refusals() {
    for (stored, starts, normal, missing_list) in [
        (vec![12], vec![10, 13], [0.0, 0.0, 1.0], false),
        (vec![10, 12], vec![10, 13], [1.0, 0.0, 0.0], false),
        (vec![12], vec![13, 10], [1.0, 0.0, 0.0], false),
        (vec![12], vec![], [1.0, 0.0, 0.0], false),
        (vec![12], vec![10, 13], [1.0, 0.0, 0.0], true),
    ] {
        let mut objects = table_objects(&spec(), Some(&SKIPPED));
        objects.extend(mirror_objects(&stored, &starts, ([0.0; 3], normal)));
        if missing_list {
            objects.retain(|object| object.id != 50);
        }
        let result = decode(table_document(objects, &[10, 13, 11, 14]));
        assert_eq!(
            operation(&result, 14),
            &FeatureOperation::unresolved(OperationFamily::Pattern)
        );
        assert!(has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
    }
}

#[test]
fn pattern_tables_smart_group_refusals() {
    for (counts, made, seeds_before, seeds_after) in [
        ([3, 1], vec![1, 0, 1], vec![10, 13], vec![10, 13]),
        ([3, 1], vec![0, 2, 1], vec![10, 13], vec![10, 13]),
        ([4, 1], vec![0, 0, 1, 1], vec![10, 13], vec![10, 13]),
        ([3, 1], vec![0, 0, 1], vec![], vec![]),
        ([0, 1], vec![], vec![10, 13], vec![10, 13]),
    ] {
        let mut objects = smart_objects(Some(&SKIPPED));
        let mut body = smart_body(counts, &made, &seeds_before, &[(30, 2)]);
        let end = body
            .windows(b"JMSmartPatternFunction\0".len())
            .position(|bytes| bytes == b"JMSmartPatternFunction\0")
            .unwrap()
            + b"JMSmartPatternFunction\0".len();
        seed_list(&mut body, end, &seeds_after);
        objects
            .iter_mut()
            .find(|object| object.id == 11)
            .unwrap()
            .body = body;
        let result = decode(table_document(objects, &[10, 13, 11]));
        assert_eq!(
            operation(&result, 11),
            &FeatureOperation::unresolved(OperationFamily::Pattern)
        );
        assert!(has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
    }
}

#[test]
fn pattern_tables_clockwise_full_turn_maps_skipped_indices_into_the_layout() {
    let arc = [Member2d::DirectedArc(
        [0.0, 0.0, 0.01, 0.0, std::f64::consts::TAU],
        0,
    )];
    let circular = PatternSpec {
        kind: 2,
        steps: [std::f64::consts::TAU / 3.0, 0.0],
        geometry: &arc,
        ..spec()
    };
    let result = decode(table_document(
        table_objects(&circular, Some(&SKIPPED)),
        &[10, 13, 11],
    ));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[2]]));
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
}

#[test]
fn pattern_tables_smart_two_runs_and_all_suppressed_copies() {
    let two = PatternSpec {
        counts: [2, 2],
        steps: [0.015, 0.02],
        ..spec()
    };
    let entries = [[0, 0, 0, 0], [0, 1, 1, 1], [1, 0, 0, 0], [1, 1, 0, 0]];
    let mut objects = table_objects(&two, Some(&entries));
    objects.retain(|object| object.id != 12);
    objects
        .iter_mut()
        .find(|object| object.id == 11)
        .unwrap()
        .body = smart_body([2, 2], &[0, 0, 1, 1], &[10, 13], &[(30, 2), (31, 3)]);
    for (id, parts, previous) in [(30, [40, 41], 13), (31, [42, 43], 41)] {
        objects.push(object(id, 2, smart_results(&parts)));
        objects.push(object(
            parts[0],
            1,
            chained("JMProtrusionFunction", previous),
        ));
        objects.push(object(
            parts[1],
            1,
            chained("JMProtrusionFunction", parts[0]),
        ));
    }
    let result = decode(table_document(objects, &[10, 13, 11]));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[0, 1]]));
    assert!(!has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
    assert!(!has_loss(&result, SolidEdgeLossCode::FeatureUnlisted));

    let mut objects = smart_objects(None);
    objects.retain(|object| ![30, 40, 41].contains(&object.id));
    objects
        .iter_mut()
        .find(|object| object.id == 11)
        .unwrap()
        .body = smart_body([3, 1], &[0, 0, 0], &[10, 13], &[]);
    let result = decode(table_document(objects, &[10, 13, 11]));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[1], &[2]]));
    assert!(!has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
}

#[test]
fn pattern_tables_unread_result_list_keeps_the_layout_and_reports_unowned_parts() {
    let mut objects = smart_objects(Some(&SKIPPED));
    let body = &mut objects
        .iter_mut()
        .find(|object| object.id == 11)
        .unwrap()
        .body;
    let marker = body
        .windows(5)
        .position(|window| window == [3, 1, 0, 0, 0])
        .unwrap();
    body[marker] = 0;
    let result = decode(table_document(objects, &[10, 13, 11]));
    assert_eq!(pattern(&result, 11).instances, skipped(&[&[1]]));
    assert!(has_loss(&result, SolidEdgeLossCode::FeatureUnlisted));
    assert!(has_loss(
        &result,
        SolidEdgeLossCode::FeaturePatternOccurrencesUnread
    ));
}

#[test]
fn pattern_tables_circular_axis_outside_the_mirror_plane_is_refused() {
    let arc = [Member2d::DirectedArc(
        [0.0, 0.0, 0.01, 0.0, std::f64::consts::TAU],
        1,
    )];
    let circular = PatternSpec {
        kind: 2,
        steps: [std::f64::consts::TAU / 3.0, 0.0],
        geometry: &arc,
        ..spec()
    };
    let mut objects = table_objects(&circular, Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[12],
        &[10, 13],
        ([0.01, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    assert_eq!(
        operation(&result, 14),
        &FeatureOperation::unresolved(OperationFamily::Pattern)
    );
    assert!(has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));

    let mut objects = table_objects(&circular, Some(&SKIPPED));
    objects.extend(mirror_objects(
        &[10, 13, 12],
        &[60, 61],
        ([0.01, 0.0, 0.0], [1.0, 0.0, 0.0]),
    ));
    let result = decode(table_document(objects, &[10, 13, 11, 14]));
    assert!(matches!(
        pattern(&result, 14).layout,
        PatternLayout::Mirror(_)
    ));
    assert!(has_loss(
        &result,
        SolidEdgeLossCode::FeatureMirrorLayoutAssumed
    ));
}

#[test]
fn pattern_tables_mirror_copy_list_refusals() {
    for case in [
        "missing-copy",
        "wrong-class",
        "wrong-function",
        "wrong-count",
        "absent-seeds",
        "truncated-seeds",
        "absent-original-seeds",
        "repeated-copy",
        "repeated-pattern",
    ] {
        let mut objects = table_objects(&spec(), Some(&SKIPPED));
        let stored: &[u32] = match case {
            "repeated-copy" => &[10, 12],
            "repeated-pattern" => &[12, 12],
            _ => &[12],
        };
        objects.extend(mirror_objects(
            stored,
            &[10, 13],
            ([0.0; 3], [1.0, 0.0, 0.0]),
        ));
        match case {
            "missing-copy" => objects.retain(|object| object.id != 60),
            "wrong-class" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 60)
                    .unwrap()
                    .form = 2;
            }
            "wrong-function" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 60)
                    .unwrap()
                    .body = chained("JMProtrusionFunction", 12);
            }
            "wrong-count" => objects
                .iter_mut()
                .find(|object| object.id == 50)
                .unwrap()
                .body[32..36]
                .copy_from_slice(&2_u32.to_le_bytes()),
            "absent-seeds" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 60)
                    .unwrap()
                    .body =
                    crate::test_support::part_body_with_profile("JMFastPatternFunction", 68, 101);
            }
            "truncated-seeds" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 60)
                    .unwrap()
                    .body
                    .pop();
            }
            "absent-original-seeds" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 12)
                    .unwrap()
                    .body =
                    crate::test_support::part_body_with_profile("JMFastPatternFunction", 68, 101);
            }
            "repeated-copy" => {
                objects
                    .iter_mut()
                    .find(|object| object.id == 50)
                    .unwrap()
                    .body = crate::test_support::mirror_copy_list_body(&[(10, 60), (12, 60)]);
            }
            "repeated-pattern" => {}
            other => panic!("unknown case {other}"),
        }
        let result = decode(table_document(objects, &[10, 13, 11, 14]));
        assert_eq!(
            operation(&result, 14),
            &FeatureOperation::unresolved(OperationFamily::Pattern),
            "{case}"
        );
        assert!(
            has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread),
            "{case}"
        );
    }
}

#[test]
fn pattern_tables_smart_record_bounds_and_seed_refusals() {
    for case in [
        "huge-count",
        "separator",
        "empty-name",
        "huge-name",
        "truncated-name",
        "missing-seed",
        "self-seed",
        "unlisted-seed",
    ] {
        let mut objects = smart_objects(Some(&SKIPPED));
        let body = &mut objects
            .iter_mut()
            .find(|object| object.id == 11)
            .unwrap()
            .body;
        match case {
            "huge-count" => body[32..36].copy_from_slice(&u32::MAX.to_le_bytes()),
            "separator" => body[44..48].copy_from_slice(&0_u32.to_le_bytes()),
            "empty-name" => body[48..52].copy_from_slice(&0_u32.to_le_bytes()),
            "huge-name" => body[48..52].copy_from_slice(&u32::MAX.to_le_bytes()),
            "truncated-name" => body[48..52].copy_from_slice(&100_000_u32.to_le_bytes()),
            "missing-seed" => *body = smart_body([3, 1], &[0, 0, 1], &[999], &[(30, 2)]),
            "self-seed" => *body = smart_body([3, 1], &[0, 0, 1], &[11], &[(30, 2)]),
            "unlisted-seed" => *body = smart_body([3, 1], &[0, 0, 1], &[40], &[(30, 2)]),
            other => panic!("unknown case {other}"),
        }
        let result = decode(table_document(objects, &[10, 13, 11]));
        assert_eq!(
            operation(&result, 11),
            &FeatureOperation::unresolved(OperationFamily::Pattern),
            "{case}"
        );
        assert!(
            has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread),
            "{case}"
        );
    }
}

#[test]
fn pattern_tables_an_unread_second_seed_list_keeps_the_group_seeds() {
    for (second, damage, expect_assumed) in [
        ([13, 10], false, false),
        ([13, 99], false, true),
        ([13, 10], true, true),
    ] {
        let mut objects = smart_objects(Some(&SKIPPED));
        let mut body = smart_body([3, 1], &[0, 0, 1], &[10, 13], &[(30, 2)]);
        let name = b"JMSmartPatternFunction\0";
        let end = body
            .windows(name.len())
            .position(|bytes| bytes == name)
            .unwrap()
            + name.len();
        seed_list(&mut body, end, &second);
        if damage {
            body[end + 120..end + 124].copy_from_slice(&u32::MAX.to_le_bytes());
        }
        objects
            .iter_mut()
            .find(|object| object.id == 11)
            .unwrap()
            .body = body;
        let result = decode(table_document(objects, &[10, 13, 11]));
        assert_eq!(seeds(pattern(&result, 11)).len(), 2);
        assert_eq!(
            has_loss(&result, SolidEdgeLossCode::FeaturePatternSeedsAssumed),
            expect_assumed,
            "second={second:?} damage={damage}"
        );
        assert!(!has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
    }
}

#[test]
fn pattern_tables_equal_totals_with_different_run_counts_keep_the_layout() {
    let two = PatternSpec {
        counts: [3, 2],
        steps: [0.015, 0.02],
        ..spec()
    };
    let entries = [
        [0, 0, 0, 0],
        [0, 1, 0, 0],
        [1, 0, 0, 0],
        [1, 1, 1, 1],
        [2, 0, 0, 0],
        [2, 1, 0, 0],
    ];
    for with_table in [false, true] {
        let mut objects = table_objects(&two, with_table.then_some(entries.as_slice()));
        objects.retain(|object| object.id != 12);
        objects
            .iter_mut()
            .find(|object| object.id == 11)
            .unwrap()
            .body = smart_body(
            [2, 3],
            &[0, 1, 1, 0, 1, 1],
            &[10, 13],
            &[(30, 1), (31, 2), (32, 4), (33, 5)],
        );
        let result = decode(table_document(objects, &[10, 13, 11]));
        assert_eq!(
            pattern(&result, 11).instances,
            if with_table {
                skipped(&[&[1, 1]])
            } else {
                skipped(&[])
            }
        );
        assert!(has_loss(
            &result,
            SolidEdgeLossCode::FeaturePatternOccurrencesUnread
        ));
        assert!(!has_loss(&result, SolidEdgeLossCode::FeaturePatternUnread));
    }
}
