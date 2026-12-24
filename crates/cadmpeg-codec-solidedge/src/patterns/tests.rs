// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_3, FRAC_PI_6, PI, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, MirrorLayout, PatternLayout, PatternRun, Spacing,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use crate::features::feature_id;
use crate::test_support::decode;
use crate::test_support::{
    mirror_document, mirror_document_listing, mirror_of_mirror_document, older_pattern_document,
    pattern_document, Member2d, MirrorSpec, PatternSpec, ProfileFrame, FIRST_COPY, SECOND_MIRROR,
};

/// Agreement of a computed millimetre or radian value with the hand-computed
/// one.
const EPS_VALUE: f64 = 1e-9;

/// A profile on the XY plane with normal +Z.
const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

/// A profile on the XY plane whose local x axis is +Y, so that its local y
/// axis is -X.
const TURNED: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [0.0, 1.0, 0.0],
};

fn codes(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .map(|loss| loss.code.local_code().to_owned())
        .collect()
}

/// The operation of the group, which is object 11.
fn operation(result: &DecodeResult) -> &FeatureOperation {
    let id = feature_id(11);
    &result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == id)
        .unwrap()
        .definition
        .operation
}

fn pattern(result: &DecodeResult) -> &Pattern {
    match operation(result) {
        FeatureOperation::Pattern(pattern) => pattern,
        other => panic!("expected a pattern, found {other:?}"),
    }
}

fn unresolved(result: &DecodeResult) -> bool {
    operation(result) == &FeatureOperation::unresolved(OperationFamily::Pattern)
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_VALUE
}

fn rectangular(
    frame: &ProfileFrame,
    counts: [u32; 2],
    steps: [f64; 2],
    lines: [[f64; 4]; 2],
) -> DecodeResult {
    decode(pattern_document(&PatternSpec {
        frame,
        seed: 10,
        kind: 1,
        counts,
        steps,
        geometry: &[Member2d::Line(lines[0]), Member2d::Line(lines[1])],
        guid: true,
    }))
}

fn circular(counts: u32, step: f64, centre: [f64; 2]) -> DecodeResult {
    decode(pattern_document(&PatternSpec {
        frame: &XY,
        seed: 10,
        kind: 2,
        counts: [counts, 0],
        steps: [step, 0.0],
        geometry: &[Member2d::Arc([centre[0], centre[1], 0.01, 0.0, TAU])],
        guid: true,
    }))
}

/// The count and the pitch of a length run.
fn length_run(run: &PatternRun<cadmpeg_ir::scalar::Length>) -> (u32, f64) {
    match &run.spacing {
        Spacing::Pitch {
            count: Some(Dimension::Literal(count)),
            pitch: Some(Dimension::Literal(pitch)),
        } => (*count, pitch.get()),
        other => panic!("expected a literal pitch, found {other:?}"),
    }
}

#[track_caller]
fn assert_angle_pitch(run: &PatternRun<cadmpeg_ir::scalar::Angle>, count: u32, pitch: f64) {
    match &run.spacing {
        Spacing::Pitch {
            count: Some(Dimension::Literal(stored)),
            pitch: Some(Dimension::Literal(step)),
        } => {
            assert_eq!(*stored, count);
            assert!(near(step.get(), pitch));
        }
        other => panic!("expected a literal pitch, found {other:?}"),
    }
}

fn direction(
    construction: &cadmpeg_ir::design::construction::Construction<
        cadmpeg_ir::design::construction::kinds::Direction,
    >,
) -> [f64; 3] {
    let value = construction.resolved.as_ref().unwrap().as_raw();
    [value.x, value.y, value.z]
}

fn near3(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(a, b)| near(*a, b))
}

fn assert_seed(pattern: &Pattern) {
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(members) = &features.picks else {
        panic!("expected named picks");
    };
    let picks = members.as_slice();
    assert_eq!(picks.len(), 1);
    assert_eq!(picks[0].target, PickTarget::FeatureResult(feature_id(10)));
    assert_eq!(pattern.instances, PatternInstances::Implicit(Vec::new()));
}

#[test]
fn rectangular_three_by_two_along_x_and_y() {
    let result = rectangular(
        &XY,
        [3, 2],
        [0.010, 0.008],
        [[0.005, 0.005, 0.035, 0.005], [0.005, 0.005, 0.005, 0.021]],
    );
    let pattern = pattern(&result);
    assert_seed(pattern);
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        seed_only,
    }) = &pattern.layout
    else {
        panic!("expected two linear runs, found {:?}", pattern.layout);
    };
    assert_eq!(seed_only, &Some(Dimension::Literal(false)));
    assert!(near3(direction(&first.direction), [1.0, 0.0, 0.0]));
    assert!(near3(direction(&second.direction), [0.0, 1.0, 0.0]));
    let (count, pitch) = length_run(&first.run);
    assert_eq!(count, 3);
    assert!(near(pitch, 10.0));
    let (count, pitch) = length_run(&second.run);
    assert_eq!(count, 2);
    assert!(near(pitch, 8.0));
    assert!(!codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn a_rectangular_pattern_of_one_row_has_no_second_run() {
    let result = rectangular(
        &XY,
        [3, 1],
        [0.010, 0.0],
        [[0.005, 0.005, 0.025, 0.005], [0.005, 0.005, 0.005, 0.005]],
    );
    let pattern = pattern(&result);
    assert_seed(pattern);
    let PatternLayout::Linear(LinearLayout {
        first,
        second: None,
        seed_only: None,
    }) = &pattern.layout
    else {
        panic!("expected one linear run, found {:?}", pattern.layout);
    };
    assert!(near3(direction(&first.direction), [1.0, 0.0, 0.0]));
    let (count, pitch) = length_run(&first.run);
    assert_eq!(count, 3);
    assert!(near(pitch, 10.0));
    let mut ir = result.ir().clone();
    ir.source = None;
    assert!(cadmpeg_ir::validate::validate_neutral(&ir).unwrap().is_ok());
}

#[test]
fn rectangular_four_by_two_through_a_turned_frame() {
    let result = rectangular(
        &TURNED,
        [4, 2],
        [0.012, 0.006],
        [[0.0, 0.0, 0.036, 0.0], [0.0, 0.0, 0.0, 0.006]],
    );
    let pattern = pattern(&result);
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        ..
    }) = &pattern.layout
    else {
        panic!("expected two linear runs");
    };
    // Local x is +Y; local y is A x B = Z x Y = -X.
    assert!(near3(direction(&first.direction), [0.0, 1.0, 0.0]));
    assert!(near3(direction(&second.direction), [-1.0, 0.0, 0.0]));
    let (count, pitch) = length_run(&first.run);
    assert_eq!(count, 4);
    assert!(near(pitch, 12.0));
    let (count, pitch) = length_run(&second.run);
    assert_eq!(count, 2);
    assert!(near(pitch, 6.0));
}

#[test]
fn circular_full_turn_has_no_sense_note() {
    let result = circular(6, FRAC_PI_3, [0.020, 0.015]);
    let pattern = pattern(&result);
    assert_seed(pattern);
    let PatternLayout::Circular(CircularLayout { axis, angular, .. }) = &pattern.layout else {
        panic!("expected a circular layout, found {:?}", pattern.layout);
    };
    let axis = axis.resolved.as_ref().unwrap();
    let origin = axis.origin.get();
    assert!(near(origin.x, 20.0) && near(origin.y, 15.0) && near(origin.z, 0.0));
    let direction = axis.direction.as_raw();
    assert!(near3(
        [direction.x, direction.y, direction.z],
        [0.0, 0.0, 1.0]
    ));
    assert_angle_pitch(angular, 6, FRAC_PI_3);
    assert!(!codes(&result).contains(&"feature.pattern-sense-unread".to_owned()));
}

#[test]
fn circular_partial_turn_has_no_sense_note() {
    let result = circular(3, FRAC_PI_6, [0.020, 0.015]);
    let PatternLayout::Circular(CircularLayout { axis, angular, .. }) = &pattern(&result).layout
    else {
        panic!("expected a circular layout");
    };
    // Instances turn counter-clockwise about the profile normal, which is a
    // positive step about the axis direction +Z.
    let direction = axis.resolved.as_ref().unwrap().direction.as_raw();
    assert!(near3(
        [direction.x, direction.y, direction.z],
        [0.0, 0.0, 1.0]
    ));
    assert_angle_pitch(angular, 3, FRAC_PI_6);
    assert!(!codes(&result).contains(&"feature.pattern-sense-unread".to_owned()));
}

fn plane_of(result: &DecodeResult) -> ([f64; 3], [f64; 3]) {
    let PatternLayout::Mirror(MirrorLayout { plane, .. }) = &pattern(result).layout else {
        panic!("expected a mirror layout");
    };
    let plane = plane.resolved.as_ref().unwrap();
    let origin = plane.origin.get();
    let normal = plane.normal.as_raw();
    // The in-plane axis is a unit vector perpendicular to the normal.
    let x = plane.x_axis.as_raw();
    assert!(near(x.dot(*normal), 0.0));
    (
        [origin.x, origin.y, origin.z],
        [normal.x, normal.y, normal.z],
    )
}

#[test]
fn mirror_about_x_20() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 1,
        seeds: &[10],
        plane: Some(([0.020, 0.0, 0.0], [1.0, 0.0, 0.0])),
    }));
    assert_seed(pattern(&result));
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id == feature_id(20))
        .unwrap();
    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
        panic!("expected datum plane")
    };
    let cadmpeg_ir::design::ops::datum::DatumElement::Plane(plane) = &datum.element else {
        panic!("expected plane")
    };
    assert_eq!(plane.resolved.as_ref().unwrap().origin.get().x, 20.0);
    let (origin, normal) = plane_of(&result);
    assert!(near3(origin, [20.0, 0.0, 0.0]));
    assert!(near3(normal, [1.0, 0.0, 0.0]));
}

#[test]
fn mirror_about_y_15_with_negative_normal() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 1,
        seeds: &[10],
        plane: Some(([0.0, 0.015, 0.0], [0.0, -1.0, 0.0])),
    }));
    let (origin, normal) = plane_of(&result);
    assert!(near3(origin, [0.0, 15.0, 0.0]));
    assert!(near3(normal, [0.0, -1.0, 0.0]));
}

#[test]
fn mirror_of_two_seeds_reads_the_plane_at_333() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 2,
        seeds: &[10, 13],
        plane: Some(([0.0, 0.0, 0.025], [0.0, 0.0, 1.0])),
    }));
    let PatternSeeds::Features { features, .. } = &pattern(&result).seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(members) = &features.picks else {
        panic!("expected named picks");
    };
    let targets: Vec<_> = members.as_slice().iter().map(|pick| &pick.target).collect();
    assert_eq!(
        targets,
        [
            &PickTarget::FeatureResult(feature_id(10)),
            &PickTarget::FeatureResult(feature_id(13))
        ]
    );
    let (origin, normal) = plane_of(&result);
    assert!(near3(origin, [0.0, 0.0, 25.0]));
    assert!(near3(normal, [0.0, 0.0, 1.0]));
}

#[test]
fn mirror_without_a_seed_is_unread() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 0,
        seeds: &[],
        plane: Some(([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
    }));
    assert!(unresolved(&result));
    assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn fast_mirror_reads_the_group_seed_and_function_plane() {
    use crate::features::{Kind, Listed};
    use crate::layout::{pattern_group, reference_plane};
    use crate::psm::{Cluster, SpaceMap, TypeTable};
    use crate::test_support::{cluster_and_map, part_body_with_profile, type_table, Object};
    let mut group = vec![0; pattern_group::SEED + 4 - 8];
    group[pattern_group::SEED - 8..pattern_group::SEED - 4].copy_from_slice(&10_u32.to_le_bytes());
    let mut plane = vec![0; reference_plane::NORMAL + 24 - 8];
    plane[reference_plane::POINT - 8..reference_plane::POINT]
        .copy_from_slice(&0.02_f64.to_le_bytes());
    plane[reference_plane::NORMAL - 8..reference_plane::NORMAL]
        .copy_from_slice(&1.0_f64.to_le_bytes());
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: group,
        },
        Object {
            id: 2,
            form: 1,
            flags: 0,
            body: part_body_with_profile("JMFastMirrorFunction", 68, 3),
        },
        Object {
            id: 3,
            form: 2,
            flags: 0,
            body: plane,
        },
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(
        &["CLSID_JMGroup", "CLSID_JMPart", "ReferencePlaneObject"],
        &[],
    ))
    .unwrap();
    let listed = [Listed {
        object: 10,
        kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
        suppressed: Some(false),
    }];
    let part = cluster.object(2).unwrap();
    let (_, end) = crate::features::function_span(&part).unwrap();
    let operation = super::read_fast_mirror(
        &cluster,
        &types,
        &listed,
        &cluster.object(1).unwrap(),
        &part,
        end,
        None,
    )
    .unwrap();
    let FeatureOperation::Pattern(pattern) = operation else {
        panic!("expected a pattern")
    };
    assert_seed(&pattern);
    let PatternLayout::Mirror(layout) = pattern.layout else {
        panic!("expected a mirror")
    };
    let plane = layout.plane.resolved.unwrap();
    assert!(near3(
        [
            plane.origin.get().x,
            plane.origin.get().y,
            plane.origin.get().z
        ],
        [20.0, 0.0, 0.0]
    ));
}

#[test]
fn mirror_with_an_unlisted_seed_is_unread() {
    let result = decode(mirror_document(&MirrorSpec {
        count: 1,
        seeds: &[999],
        plane: Some(([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
    }));
    assert!(unresolved(&result));
    assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn mirror_whose_seed_is_not_an_earlier_readable_feature_is_unread() {
    // An unreadable entry, the group itself, and a feature listed after it.
    for (seed, listed) in [
        (999, [999, 10, 11]),
        (11, [10, 11, 999]),
        (10, [999, 11, 10]),
    ] {
        let result = decode(mirror_document_listing(
            &MirrorSpec {
                count: 1,
                seeds: &[seed],
                plane: Some(([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])),
            },
            &listed,
        ));
        assert!(unresolved(&result), "seed {seed}");
        assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
    }
}

#[test]
fn pattern_without_the_parameter_guid_is_unread() {
    let result = decode(pattern_document(&PatternSpec {
        frame: &XY,
        seed: 10,
        kind: 2,
        counts: [6, 0],
        steps: [PI / 3.0, 0.0],
        geometry: &[Member2d::Arc([0.0, 0.0, 0.01, 0.0, TAU])],
        guid: false,
    }));
    assert!(unresolved(&result));
    assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn circular_over_one_turn_has_no_sense_note() {
    let result = circular(3, 5.0 * FRAC_PI_6, [0.020, 0.015]);
    assert!(matches!(
        pattern(&result).layout,
        PatternLayout::Circular(_)
    ));
    assert!(!codes(&result).contains(&"feature.pattern-sense-unread".to_owned()));
}

#[test]
fn fast_mirror_decodes_with_an_assumption() {
    let result = decode(crate::test_support::fast_mirror_document(10, 1, 0));
    let mut ir = result.ir().clone();
    ir.source = None;
    assert!(cadmpeg_ir::validate::validate_neutral(&ir).unwrap().is_ok());
    assert!(matches!(pattern(&result).layout, PatternLayout::Mirror(_)));
    assert!(codes(&result).contains(&"feature.mirror-layout-assumed".to_owned()));
    assert!(!codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn fast_mirror_wrong_slot_classes_stay_unresolved() {
    for (part_form, plane_form) in [(0, 0), (1, 1)] {
        let result = decode(crate::test_support::fast_mirror_document(
            10, part_form, plane_form,
        ));
        assert!(unresolved(&result));
        assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
    }
}

#[test]
fn fast_mirror_unlisted_seed_stays_unresolved() {
    let result = decode(crate::test_support::fast_mirror_document(999, 1, 0));
    assert!(unresolved(&result));
    assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn an_unlisted_seed_is_refused_with_its_class() {
    use crate::features::{Kind, Listed};
    use crate::psm::{Cluster, SpaceMap, TypeTable};
    use crate::test_support::{cluster_and_map, type_table, Object};
    let objects = [
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![],
        },
        Object {
            id: 2,
            form: 1,
            flags: 0,
            body: vec![],
        },
    ];
    let (bytes, map) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types =
        TypeTable::parse(&type_table(&["CLSID_JMPart", "ReferencePlaneObject"], &[])).unwrap();
    let listed = [Listed {
        object: 1,
        kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
        suppressed: Some(false),
    }];
    assert_eq!(super::seed_of(&cluster, &types, &listed, 9, 1).unwrap(), 1);
    assert!(super::seed_of(&cluster, &types, &[], 9, 1)
        .unwrap_err()
        .contains("CLSID_JMPart"));
    assert!(super::seed_of(&cluster, &types, &listed, 9, 2)
        .unwrap_err()
        .contains("ReferencePlaneObject"));
    assert!(super::seed_of(&cluster, &types, &listed, 9, 3).is_err());
}

/// The older form of a pattern of `kind` with four instances at 30 degrees.
fn older(kind: u32, class: &str) -> DecodeResult {
    decode(older_pattern_document(
        &PatternSpec {
            frame: &XY,
            seed: 10,
            kind,
            counts: [4, 1],
            steps: [FRAC_PI_6, 0.0],
            geometry: &[Member2d::Arc([0.020, 0.015, 0.01, 0.0, TAU])],
            guid: true,
        },
        class,
    ))
}

#[test]
fn an_older_group_and_pattern_object_store_a_circular_pattern() {
    let result = older(2, "Rectangular Pattern Object");
    let pattern = pattern(&result);
    assert_seed(pattern);
    let PatternLayout::Circular(CircularLayout { axis, angular, .. }) = &pattern.layout else {
        panic!("expected a circular layout, found {:?}", pattern.layout);
    };
    let origin = axis.resolved.as_ref().unwrap().origin.get();
    assert!(near(origin.x, 20.0) && near(origin.y, 15.0) && near(origin.z, 0.0));
    let Spacing::Pitch {
        count: Some(Dimension::Literal(count)),
        pitch: Some(Dimension::Literal(step)),
    } = &angular.spacing
    else {
        panic!("expected a literal pitch");
    };
    assert_eq!(*count, 4);
    assert!(near(step.get(), FRAC_PI_6));
    assert!(codes(&result).contains(&"feature.legacy-operands-assumed".to_owned()));
}

#[test]
fn earlier_pattern_parameters_need_the_older_class_and_the_circular_kind() {
    for (kind, class) in [
        (2, "CLSID_JPattern2d"),
        (1, "Rectangular Pattern Object"),
        (3, "Rectangular Pattern Object"),
    ] {
        let result = older(kind, class);
        assert!(unresolved(&result), "{class} {kind}");
        assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
    }
}

/// The features that the second mirror of a two-mirror document repeats, or
/// `None` when that mirror stays unresolved.
fn second_mirror_seeds(result: &DecodeResult) -> Option<Vec<PickTarget>> {
    let id = feature_id(SECOND_MIRROR);
    let feature = result
        .ir()
        .design
        .features
        .iter()
        .find(|feature| feature.id == id)
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        assert_eq!(
            feature.definition.operation,
            FeatureOperation::unresolved(OperationFamily::Pattern)
        );
        assert!(codes(result).contains(&"feature.pattern-unread".to_owned()));
        return None;
    };
    assert!(matches!(pattern.layout, PatternLayout::Mirror(_)));
    let PatternSeeds::Features { features, .. } = &pattern.seeds else {
        panic!("expected feature seeds");
    };
    let Picks::Named(members) = &features.picks else {
        panic!("expected named picks");
    };
    Some(
        members
            .as_slice()
            .iter()
            .map(|pick| pick.target.clone())
            .collect(),
    )
}

#[test]
fn a_seed_that_is_the_copy_of_an_earlier_mirror_is_that_mirror() {
    let result = decode(mirror_of_mirror_document(
        &[10],
        &[10, FIRST_COPY],
        2,
        &[10, 11, SECOND_MIRROR],
    ));
    assert_eq!(
        second_mirror_seeds(&result).unwrap(),
        [10, 11].map(|id| PickTarget::FeatureResult(feature_id(id)))
    );
    assert!(!codes(&result).contains(&"feature.pattern-unread".to_owned()));
    let mut ir = result.ir().clone();
    ir.source = None;
    assert!(cadmpeg_ir::validate::validate_neutral(&ir).unwrap().is_ok());
}

#[test]
fn all_copies_of_a_mirror_of_two_seeds_are_that_mirror_once() {
    let result = decode(mirror_of_mirror_document(
        &[10, 13],
        &[FIRST_COPY + 1, FIRST_COPY],
        2,
        &[10, 13, 11, SECOND_MIRROR],
    ));
    assert_eq!(
        second_mirror_seeds(&result).unwrap(),
        [PickTarget::FeatureResult(feature_id(11))]
    );
}

#[test]
fn one_of_two_copies_of_a_mirror_leaves_the_seed_unread() {
    let result = decode(mirror_of_mirror_document(
        &[10, 13],
        &[FIRST_COPY],
        2,
        &[10, 13, 11, SECOND_MIRROR],
    ));
    assert_eq!(second_mirror_seeds(&result), None);
}

#[test]
fn a_copy_of_a_later_mirror_or_of_another_list_class_is_unread() {
    for (list_form, listed) in [(2, [10, SECOND_MIRROR, 11]), (1, [10, 11, SECOND_MIRROR])] {
        let result = decode(mirror_of_mirror_document(
            &[10],
            &[10, FIRST_COPY],
            list_form,
            &listed,
        ));
        assert_eq!(second_mirror_seeds(&result), None);
    }
}

fn counted(body: &mut Vec<u8>, bytes: &[u8]) {
    body.extend_from_slice(&u32::try_from(bytes.len()).unwrap().to_le_bytes());
    body.extend_from_slice(bytes);
}

fn push_triple(body: &mut Vec<u8>, id: u32) {
    for word in [0x10_u32, 0x8000_0000, id] {
        body.extend_from_slice(&word.to_le_bytes());
    }
    body.extend_from_slice(&[0; 16]);
}

/// Build a `JMGroupDummyFastPatternFunction` wrapper object whose variable
/// ASCII occurrence label shifts fixed offsets after it.
fn dummy_wrapper_body(occ_label: &str, carrier: u32, seed: u32) -> Vec<u8> {
    let mut object = vec![0_u8; 80];
    counted(&mut object, format!("{occ_label}\0").as_bytes());
    object.resize(object.len() + 120, 0);
    counted(&mut object, b"JMGroupDummyFastPatternFunction\0");
    object.extend_from_slice(&[0; 32]);
    push_triple(&mut object, carrier);
    push_triple(&mut object, seed);
    object.split_off(8)
}

fn dummy_fast_doc(
    occ_label: &str,
    carrier_fn: &str,
    plane_or_profile: u32,
    extra: Vec<crate::test_support::Object>,
) -> Vec<u8> {
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, part_body_with_profile, type_table,
        Object,
    };
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
        "CLSID_JProfile",
        "CLSID_JProfile2d",
        "CLSID_JPattern2d",
        "CLSID_JArc2d",
        "CLSID_JLine2d",
    ];
    let mut objects = vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: dummy_wrapper_body(occ_label, 12, 10),
        },
        Object {
            id: 12,
            form: 1,
            flags: 0,
            body: part_body_with_profile(carrier_fn, 68, plane_or_profile),
        },
        Object {
            id: 5000,
            form: 3,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10, 11]),
        },
    ];
    objects.extend(extra);
    objects.sort_by_key(|object| object.id);
    let (cluster, map) = cluster_and_map(&objects);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ])
}

#[test]
fn malformed_dummy_fast_wrapper_does_not_fall_back_to_fixed_offsets() {
    use crate::layout::reference_plane;
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, part_body_with_profile, type_table,
        Object,
    };
    let mut wrapper = dummy_wrapper_body("GeometricOcc12", 12, 10);
    // Corrupt the reference tag at name_end + 32 so wrapper parsing fails.
    let marker = b"JMGroupDummyFastPatternFunction\0";
    let pos = wrapper
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    let tag_at = pos + marker.len() + 32;
    wrapper[tag_at..tag_at + 4].copy_from_slice(&0_u32.to_le_bytes());
    // Put valid fixed-offset slots at 106 and 337 (minus 8-byte frame) to prove
    // they are not consulted as a fallback.
    if wrapper.len() < 341 - 8 {
        wrapper.resize(341 - 8, 0);
    }
    wrapper[106 - 8..106 - 4].copy_from_slice(&12_u32.to_le_bytes());
    wrapper[337 - 8..337 - 4].copy_from_slice(&10_u32.to_le_bytes());

    let mut plane = vec![0; reference_plane::NORMAL + 24 - 8];
    plane[reference_plane::POINT - 8..reference_plane::POINT]
        .copy_from_slice(&0.015_f64.to_le_bytes());
    plane[reference_plane::NORMAL - 8..reference_plane::NORMAL]
        .copy_from_slice(&1.0_f64.to_le_bytes());
    let objects = vec![
        Object {
            id: 1,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 2,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 3,
            form: 0,
            flags: 0,
            body: vec![0; 8],
        },
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: wrapper,
        },
        Object {
            id: 12,
            form: 1,
            flags: 0,
            body: part_body_with_profile("JMFastMirrorFunction", 68, 20),
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane,
        },
        Object {
            id: 5000,
            form: 3,
            flags: 0,
            body: navigator_body([1, 2, 3], &[10, 11]),
        },
    ];
    let classes = [
        "ReferencePlaneObject",
        "CLSID_JMPart",
        "CLSID_JMGroup",
        "FeatureNavigatorObject",
    ];
    let (cluster, map) = cluster_and_map(&objects);
    let result = decode(document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", crate::test_support::cluster_table(&[0])),
        ("PSMtypetable", type_table(&classes, &[])),
    ]));
    assert!(unresolved(&result));
    let unread = result_messages(&result, "feature.pattern-unread");
    assert!(unread
        .iter()
        .any(|msg| msg.contains("JMGroupDummyFastPatternFunction")));
}

#[test]
fn dummy_fast_mirror_reads_name_relative_slots_across_digit_lengths() {
    use crate::layout::reference_plane;
    use crate::test_support::Object;
    for label in [
        "GeometricOcc672",
        "GeometricOcc2393",
        "GeometricOcc25696",
        "GeometricOcc103131",
    ] {
        let mut plane = vec![0; reference_plane::NORMAL + 24 - 8];
        plane[reference_plane::POINT - 8..reference_plane::POINT]
            .copy_from_slice(&0.015_f64.to_le_bytes());
        plane[reference_plane::NORMAL - 8..reference_plane::NORMAL]
            .copy_from_slice(&1.0_f64.to_le_bytes());
        let doc = dummy_fast_doc(
            label,
            "JMFastMirrorFunction",
            20,
            vec![Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane,
            }],
        );
        let result = decode(doc);
        assert_seed(pattern(&result));
        let (origin, normal) = plane_of(&result);
        assert!(near3(origin, [15.0, 0.0, 0.0]), "{label}");
        assert!(near3(normal, [1.0, 0.0, 0.0]), "{label}");
        assert!(
            !codes(&result).contains(&"feature.mirror-layout-assumed".to_owned()),
            "{label}"
        );
        assert!(
            !codes(&result).contains(&"feature.pattern-unread".to_owned()),
            "{label}"
        );
    }
}

fn smart_group_body(
    occurrences: &[&str],
    seeds: &[u32],
    results: &[(u32, &str)],
    driver: u32,
) -> Vec<u8> {
    let mut object = vec![0_u8; 48];
    object[32..36].copy_from_slice(&u32::try_from(occurrences.len()).unwrap().to_le_bytes());
    object[36..40].copy_from_slice(&1_u32.to_le_bytes());
    object[40..44].copy_from_slice(&0_u32.to_le_bytes());
    object[44..48].copy_from_slice(&1_u32.to_le_bytes());
    for (index, name) in occurrences.iter().enumerate() {
        counted(&mut object, format!("{name}\0").as_bytes());
        if index + 1 < occurrences.len() {
            object.extend_from_slice(&1_u32.to_le_bytes());
            object.extend_from_slice(&1_u32.to_le_bytes());
        } else {
            object.extend_from_slice(&0_u32.to_le_bytes());
        }
    }
    object.extend_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
    for &seed in seeds {
        object.extend_from_slice(&seed.to_le_bytes());
    }
    object.extend_from_slice(&1_u32.to_le_bytes());
    object.push(3);
    object.extend_from_slice(&u32::try_from(results.len()).unwrap().to_le_bytes());
    object.resize(object.len() + results.len().div_ceil(8), 0);
    for (id, name) in results {
        object.extend_from_slice(&id.to_le_bytes());
        object.push(u8::try_from(4 * (name.len() + 1)).unwrap());
        object.extend_from_slice(name.as_bytes());
        object.push(0);
    }
    object.extend_from_slice(&[0; 24]);
    counted(&mut object, b"JMSmartPatternFunction\0");
    object.extend_from_slice(&[0; 68]);
    object.extend_from_slice(&driver.to_le_bytes());
    object
}

fn smart_result_group_body(parts: &[u32]) -> Vec<u8> {
    let mut object = vec![0_u8; 48];
    object[32..36].copy_from_slice(&u32::try_from(parts.len()).unwrap().to_le_bytes());
    for word in [36, 40, 44] {
        object[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
    }
    for index in 0..parts.len() {
        counted(&mut object, format!("OccFor{index}\0").as_bytes());
        if index + 1 < parts.len() {
            object.extend_from_slice(&1_u32.to_le_bytes());
            object.extend_from_slice(&1_u32.to_le_bytes());
        } else {
            object.extend_from_slice(&1_u32.to_le_bytes());
        }
    }
    object.push(3);
    object.extend_from_slice(&u32::try_from(parts.len()).unwrap().to_le_bytes());
    object.resize(object.len() + parts.len().div_ceil(8), 0);
    for &part in parts {
        object.extend_from_slice(&part.to_le_bytes());
        object.push(4);
        object.push(0);
    }
    object
}

/// Build a `CLSID_JProfile` (id 101), `CLSID_JProfile2d` (id 100),
/// `CLSID_JPattern2d` (id 200), and its referenced arc (id 201) using
/// `test_support::profile_group`.
fn pattern_profile_for_doc(count: u32, step: f64) -> Vec<crate::test_support::Object> {
    use crate::test_support::{profile_group, Member2d};
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = profile_group(
        100,
        &XY,
        1,
        200,
        &[
            Member2d::Constraint,
            Member2d::Arc([0.020, 0.015, 0.01, 0.0, TAU]),
        ],
    );
    let mut p2d = vec![0_u8; 20];
    for word in [0x10_u32, 0x8000_0000, 201] {
        p2d.extend_from_slice(&word.to_le_bytes());
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&2_u32.to_le_bytes());
    p2d[base + 26..base + 30].copy_from_slice(&count.to_le_bytes());
    p2d[base + 30..base + 34].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 34..base + 42].copy_from_slice(&step.to_le_bytes());
    for object in &mut objects {
        if object.id == 200 {
            object.form = 20;
            object.body = p2d.clone();
        }
    }
    objects
}

fn dressup_pattern_classes(extra: &str) -> Vec<&str> {
    let mut classes = crate::test_support::DRESSUP_CLASSES.to_vec();
    classes.push("CLSID_JPattern2d");
    if !extra.is_empty() {
        classes.push(extra);
    }
    classes
}

#[test]
fn dummy_fast_pattern_and_body_pattern_read_name_relative_slots() {
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, part_body_with_profile, type_table,
        Object,
    };
    let classes = dressup_pattern_classes("");
    for (carrier_fn, occ_label, expect_body_loss) in [
        ("JMFastPatternFunction", "GeometricOcc25696", false),
        ("JMBodyPatternFunction", "GeometricOcc398", true),
    ] {
        let mut objects = vec![
            Object {
                id: 1,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 2,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 3,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body(occ_label, 12, 10),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: part_body_with_profile(carrier_fn, 68, 101),
            },
            Object {
                id: 5000,
                form: 4,
                flags: 0,
                body: navigator_body([1, 2, 3], &[10, 11]),
            },
        ];
        objects.extend(pattern_profile_for_doc(4, PI / 2.0));
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        let result = decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
        ]));
        let pat = pattern(&result);
        assert_seed(pat);
        let PatternLayout::Circular(CircularLayout { angular, .. }) = &pat.layout else {
            panic!("expected circular layout for {carrier_fn}");
        };
        assert_angle_pitch(angular, 4, PI / 2.0);
        let all_codes = codes(&result);
        assert!(!all_codes.contains(&"feature.pattern-unread".to_owned()));
        assert_eq!(
            all_codes.contains(&"feature.body-pattern-assumed".to_owned()),
            expect_body_loss
        );
    }
}

#[test]
fn smart_pattern_reads_profile_driver_and_rejects_mismatch_or_curve_driver() {
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, type_table, Object,
    };
    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let build = |occs: &[&str], results: &[(u32, &str)], driver: u32, extra: Vec<Object>| {
        let mut objects = vec![
            Object {
                id: 1,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 2,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 3,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: smart_group_body(occs, &[10], results, driver),
            },
            Object {
                id: 5000,
                form: 4,
                flags: 0,
                body: navigator_body([1, 2, 3], &[10, 11]),
            },
        ];
        objects.extend(extra);
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
        ]))
    };

    let mut ok_extra = pattern_profile_for_doc(3, TAU / 3.0);
    ok_extra.push(Object {
        id: 30,
        form: 2,
        flags: 0,
        body: smart_result_group_body(&[40]),
    });
    ok_extra.push(Object {
        id: 31,
        form: 2,
        flags: 0,
        body: smart_result_group_body(&[41]),
    });
    let ok = build(
        &["R0", "R1", "R2"],
        &[(30, "R1"), (31, "R2")],
        101,
        ok_extra,
    );
    assert_seed(pattern(&ok));
    let PatternLayout::Circular(CircularLayout { angular, .. }) = &pattern(&ok).layout else {
        panic!("expected circular smart pattern");
    };
    assert_angle_pitch(angular, 3, TAU / 3.0);
    assert!(!codes(&ok).contains(&"feature.pattern-unread".to_owned()));

    let mismatch_extra = pattern_profile_for_doc(4, TAU / 4.0);
    let mismatch = build(
        &["R0", "R1", "R2"],
        &[(30, "R1"), (31, "R2")],
        101,
        mismatch_extra,
    );
    assert!(unresolved(&mismatch));
    assert!(codes(&mismatch).contains(&"feature.pattern-unread".to_owned()));

    let curve = build(
        &["R0", "R1"],
        &[(30, "R1")],
        300,
        vec![Object {
            id: 300,
            form: 21,
            flags: 0,
            body: vec![0; 16],
        }],
    );
    assert!(unresolved(&curve));
    let unread = result_messages(&curve, "feature.pattern-unread");
    assert!(unread
        .iter()
        .any(|msg| msg.contains("CLSID_JMPattern3dCurve")));
}

fn result_messages(result: &DecodeResult, code: &str) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code.local_code() == code)
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn mirror_collapses_all_copies_of_an_earlier_smart_pattern() {
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, type_table, Object,
    };
    let put_words = |body: &mut [u8], at: usize, values: &[u32]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 4;
            body[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    };
    let put_reals = |body: &mut [u8], at: usize, values: &[f64]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 8;
            body[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };
    let classes = dressup_pattern_classes("");
    let mirror_body = |seeds: &[u32]| {
        let mut body = vec![0_u8; 341 - 8];
        let shift = 4 * seeds.len();
        put_words(&mut body, 92, &[u32::try_from(seeds.len()).unwrap()]);
        put_words(&mut body, 96, seeds);
        put_words(&mut body, 325 + shift, &[20]);
        body
    };
    let mut plane = vec![0_u8; 61 - 8];
    put_reals(&mut plane, 13, &[0.02, 0.0, 0.0]);
    put_reals(&mut plane, 37, &[1.0, 0.0, 0.0]);

    for (mirror_seeds, expect_resolved) in [(&[40_u32, 41][..], true), (&[40_u32][..], false)] {
        let mut objects = vec![
            Object {
                id: 1,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 2,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 3,
                form: 0,
                flags: 0,
                body: vec![0; 8],
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: smart_group_body(&["R0", "R1", "R2"], &[10], &[(30, "R1"), (31, "R2")], 101),
            },
            Object {
                id: 14,
                form: 2,
                flags: 0,
                body: mirror_body(mirror_seeds),
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
            Object {
                id: 30,
                form: 2,
                flags: 0,
                body: smart_result_group_body(&[40]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: smart_result_group_body(&[41]),
            },
            Object {
                id: 40,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 41,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 5000,
                form: 4,
                flags: 0,
                body: navigator_body([1, 2, 3], &[10, 11, 14, 20]),
            },
        ];
        objects.extend(pattern_profile_for_doc(3, TAU / 3.0));
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        let result = decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
        ]));
        let mirror = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.id == feature_id(14))
            .unwrap();
        if expect_resolved {
            let FeatureOperation::Pattern(pat) = &mirror.definition.operation else {
                panic!("expected mirror pattern");
            };
            let PatternSeeds::Features { features, .. } = &pat.seeds else {
                panic!("expected feature seeds");
            };
            let Picks::Named(members) = &features.picks else {
                panic!("expected named picks");
            };
            assert_eq!(
                members.as_slice()[0].target,
                PickTarget::FeatureResult(feature_id(11))
            );
            assert!(!codes(&result).contains(&"feature.pattern-unread".to_owned()));
        } else {
            assert_eq!(
                mirror.definition.operation,
                FeatureOperation::unresolved(OperationFamily::Pattern)
            );
            assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
        }
    }
}

fn project_links(
    classes: &[&str],
    objects: &[crate::test_support::Object],
    listed: &[crate::features::Listed],
) -> crate::face_names::ProducerLinks {
    use crate::features::Kind;
    use crate::psm::{Cluster, SpaceMap, TypeTable};
    use crate::test_support::{cluster_and_map, type_table};
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition};
    use cadmpeg_ir::CadIr;

    let (bytes, map) = cluster_and_map(objects);
    let map = SpaceMap::parse(&map).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(classes, &[])).unwrap();
    let mut ir = CadIr::empty();
    for entry in listed {
        let operation = match entry.kind {
            Kind::Group => FeatureOperation::unresolved(OperationFamily::Pattern),
            Kind::Function(_) => FeatureOperation::unresolved(OperationFamily::Extrude),
            Kind::Construction(_) => FeatureOperation::unresolved(OperationFamily::Datum),
            Kind::Folder(_) | Kind::Other(_) | Kind::Unreadable => continue,
        };
        ir.design.features.push(Feature {
            id: feature_id(entry.object),
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation,
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: None,
        });
    }
    let mut losses = Vec::new();
    super::project(&cluster, &types, listed, &mut ir, &mut losses)
}

fn pattern_profile_directed(
    count: u32,
    step: f64,
    direction: u8,
) -> Vec<crate::test_support::Object> {
    use crate::test_support::{profile_group, Member2d};
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = profile_group(
        100,
        &XY,
        1,
        200,
        &[
            Member2d::Constraint,
            Member2d::DirectedArc([0.020, 0.015, 0.01, 0.0, TAU], direction),
        ],
    );
    let mut p2d = vec![0_u8; 20];
    for word in [0x10_u32, 0x8000_0000, 201] {
        p2d.extend_from_slice(&word.to_le_bytes());
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&2_u32.to_le_bytes());
    p2d[base + 26..base + 30].copy_from_slice(&count.to_le_bytes());
    p2d[base + 30..base + 34].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 34..base + 42].copy_from_slice(&step.to_le_bytes());
    for object in &mut objects {
        if object.id == 200 {
            object.form = 20;
            object.body = p2d.clone();
        }
    }
    objects
}

fn linear_pattern_profile_for_doc(count: u32, step: f64) -> Vec<crate::test_support::Object> {
    use crate::test_support::{profile_group, Member2d};
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = profile_group(
        100,
        &XY,
        1,
        200,
        &[
            Member2d::Constraint,
            Member2d::Line([0.0, 0.0, step * f64::from(count - 1), 0.0]),
            Member2d::Line([0.0, 0.0, 0.0, 0.0]),
        ],
    );
    let mut p2d = vec![0_u8; 20];
    for id in [201_u32, 202] {
        for word in [0x10_u32, 0x8000_0000, id] {
            p2d.extend_from_slice(&word.to_le_bytes());
        }
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 26..base + 30].copy_from_slice(&count.to_le_bytes());
    p2d[base + 30..base + 34].copy_from_slice(&1_u32.to_le_bytes());
    p2d[base + 34..base + 42].copy_from_slice(&step.to_le_bytes());
    for object in &mut objects {
        if object.id == 200 {
            object.form = 20;
            object.body = p2d.clone();
        }
    }
    objects
}

#[test]
fn producer_links_cover_wrappers_mirrors_nested_copies_and_unowned_part() {
    use crate::face_names::ProducerLink;
    use crate::features::{Kind, Listed};
    use crate::test_support::{part_body, part_body_with_profile, Object};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};
    let put_words = |body: &mut [u8], at: usize, values: &[u32]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 4;
            body[start..start + 4].copy_from_slice(&value.to_le_bytes());
        }
    };
    let put_reals = |body: &mut [u8], at: usize, values: &[f64]| {
        for (index, &value) in values.iter().enumerate() {
            let start = at - 8 + index * 8;
            body[start..start + 8].copy_from_slice(&value.to_le_bytes());
        }
    };

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let seed_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(10),
        role: None,
        generator: None,
        index: None,
    };
    let listed_pair = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];

    for carrier_fn in ["JMFastPatternFunction", "JMBodyPatternFunction"] {
        let mut objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body("Occ1", 12, 10),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: part_body_with_profile(carrier_fn, 68, 101),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        objects.extend(pattern_profile_for_doc(4, PI / 2.0));
        objects.sort_by_key(|object| object.id);
        let links = project_links(&classes, &objects, &listed_pair);
        assert_eq!(
            links.get(12),
            Some(&ProducerLink::GroupFeature {
                group: feature_id(11)
            }),
            "{carrier_fn}"
        );
        assert_eq!(links.get(99), None, "{carrier_fn} unrelated part");
    }

    let mut plane = vec![0_u8; 61 - 8];
    put_reals(&mut plane, 13, &[0.02, 0.0, 0.0]);
    put_reals(&mut plane, 37, &[1.0, 0.0, 0.0]);
    let fast_mirror_carrier = |plane_id: u32, seeds: Option<&[u32]>| {
        let mut body = part_body_with_profile("JMFastMirrorFunction", 68, plane_id);
        let name_end = body.len() - 68 - 4;
        if let Some(seeds) = seeds {
            let hdr_at = name_end + 88;
            let needed = name_end + 100 + seeds.len() * 20;
            if body.len() < needed {
                body.resize(needed, 0);
            }
            body[hdr_at..hdr_at + 4].copy_from_slice(&0x8000_0010_u32.to_le_bytes());
            body[hdr_at + 4..hdr_at + 8]
                .copy_from_slice(&u32::try_from(seeds.len()).unwrap().to_le_bytes());
            let mark = if seeds.is_empty() {
                0x10_u32
            } else {
                0x8000_0000_u32
            };
            body[hdr_at + 8..hdr_at + 12].copy_from_slice(&mark.to_le_bytes());
            for (idx, &seed) in seeds.iter().enumerate() {
                let at = name_end + 100 + idx * 20;
                body[at..at + 4].copy_from_slice(&seed.to_le_bytes());
            }
        }
        body
    };
    let fast_mirror_objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: dummy_wrapper_body("Occ1", 12, 10),
        },
        Object {
            id: 12,
            form: 1,
            flags: 0,
            body: fast_mirror_carrier(20, Some(&[10])),
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane.clone(),
        },
        Object {
            id: 99,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let links = project_links(&classes, &fast_mirror_objects, &listed_pair);
    assert_eq!(
        links.get(12),
        Some(&ProducerLink::Instance {
            group: feature_id(11),
            instance: InstanceIndex(vec![1]),
            of: Box::new(seed_name.clone()),
        })
    );
    assert_eq!(links.get(99), None);

    // Multi-seed, empty-list, and single-seed-mismatch JMFastMirrorFunction carriers.
    let listed_triple = [
        Listed {
            object: 9,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let seed9_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(9),
        role: None,
        generator: None,
        index: None,
    };
    for (carrier_seeds, expected) in [
        (
            Some(&[9_u32][..]),
            ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![1]),
                of: Box::new(seed9_name),
            },
        ),
        (
            Some(&[9_u32, 10][..]),
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
        (
            Some(&[][..]),
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
        (
            None,
            ProducerLink::GroupFeature {
                group: feature_id(11),
            },
        ),
    ] {
        let objs = vec![
            Object {
                id: 9,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: dummy_wrapper_body("Occ1", 12, 10),
            },
            Object {
                id: 12,
                form: 1,
                flags: 0,
                body: fast_mirror_carrier(20, carrier_seeds),
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
        ];
        let links = project_links(&classes, &objs, &listed_triple);
        assert_eq!(links.get(12), Some(&expected), "{carrier_seeds:?}");
    }

    let mirror_body = |seeds: &[u32], copies: u32| {
        let mut group = vec![0_u8; 341 - 8];
        let shift = 4 * seeds.len();
        put_words(&mut group, 92, &[u32::try_from(seeds.len()).unwrap()]);
        put_words(&mut group, 96, seeds);
        put_words(&mut group, 106 + shift, &[copies]);
        let name = b"JMMirrorCopyFunction\0";
        put_words(
            &mut group,
            232 + shift,
            &[u32::try_from(name.len()).unwrap()],
        );
        let name_at = 232 + shift + 4 - 8;
        group[name_at..name_at + name.len()].copy_from_slice(name);
        put_words(&mut group, 325 + shift, &[20]);
        group
    };
    let mirror_copy_list = |entries: &[(u32, u32)]| {
        let mut object = vec![0_u8; 48];
        object[32..36].copy_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        for word in [36, 40, 44] {
            object[word..word + 4].copy_from_slice(&1_u32.to_le_bytes());
        }
        for (index, &(seed_id, _)) in entries.iter().enumerate() {
            counted(&mut object, format!("OccFor{seed_id}\0").as_bytes());
            object.extend_from_slice(&1_u32.to_le_bytes());
            if index + 1 < entries.len() {
                object.extend_from_slice(&1_u32.to_le_bytes());
            }
        }
        object.push(3);
        object.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_le_bytes());
        object.resize(object.len() + entries.len().div_ceil(8), 0);
        for &(_, copy_id) in entries {
            object.extend_from_slice(&copy_id.to_le_bytes());
            object.push(4);
            object.push(0);
        }
        object
    };
    let copy_list = mirror_copy_list(&[(10, 30)]);
    let listed_nested = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
        Listed {
            object: 14,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    for (copy_fn, expect_instance) in [("JMProtrusionFunction", true), ("JMCutoutFunction", false)]
    {
        let second_copy_list = mirror_copy_list(&[(30, 31)]);
        let objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: mirror_body(&[10], 15),
            },
            Object {
                id: 14,
                form: 2,
                flags: 0,
                body: mirror_body(&[30], 16),
            },
            Object {
                id: 15,
                form: 2,
                flags: 0,
                body: copy_list.clone(),
            },
            Object {
                id: 16,
                form: 2,
                flags: 0,
                body: second_copy_list,
            },
            Object {
                id: 20,
                form: 0,
                flags: 0,
                body: plane.clone(),
            },
            Object {
                id: 30,
                form: 1,
                flags: 0,
                body: part_body(copy_fn),
            },
            Object {
                id: 31,
                form: 1,
                flags: 0,
                body: part_body(copy_fn),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        let links = project_links(&classes, &objects, &listed_nested);
        if expect_instance {
            let first = ProducerLink::Instance {
                group: feature_id(11),
                instance: InstanceIndex(vec![1]),
                of: Box::new(seed_name.clone()),
            };
            assert_eq!(links.get(30), Some(&first));
            assert_eq!(
                links.get(31),
                Some(&ProducerLink::Instance {
                    group: feature_id(14),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(TopoName::Instance {
                        feature: feature_id(11),
                        instance: InstanceIndex(vec![1]),
                        of: Box::new(seed_name.clone()),
                    }),
                })
            );
        } else {
            assert_eq!(
                links.get(30),
                Some(&ProducerLink::GroupFeature {
                    group: feature_id(11)
                })
            );
            assert_eq!(
                links.get(31),
                Some(&ProducerLink::Instance {
                    group: feature_id(14),
                    instance: InstanceIndex(vec![1]),
                    of: Box::new(TopoName::Generated {
                        kind: NameKind::Face,
                        feature: feature_id(11),
                        role: None,
                        generator: None,
                        index: None,
                    }),
                })
            );
        }
        assert_eq!(links.get(99), None);
    }

    // Mismatched OccFor<seed_id> entry refuses to link the mirror copy list.
    let bad_objects = vec![
        Object {
            id: 10,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
        Object {
            id: 11,
            form: 2,
            flags: 0,
            body: mirror_body(&[10], 15),
        },
        Object {
            id: 15,
            form: 2,
            flags: 0,
            body: mirror_copy_list(&[(999, 30)]),
        },
        Object {
            id: 20,
            form: 0,
            flags: 0,
            body: plane.clone(),
        },
        Object {
            id: 30,
            form: 1,
            flags: 0,
            body: part_body("JMProtrusionFunction"),
        },
    ];
    let bad_links = project_links(&classes, &bad_objects, &listed_pair);
    assert_eq!(bad_links.get(30), None);
}

#[test]
fn producer_links_order_smart_pattern_copies_by_arc_direction_and_guard_ambiguous_cases() {
    use crate::face_names::ProducerLink;
    use crate::features::{Kind, Listed};
    use crate::test_support::{part_body, Object};
    use cadmpeg_ir::design::names::{InstanceIndex, NameKind, TopoName};

    let classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    let seed_name = TopoName::Generated {
        kind: NameKind::Face,
        feature: feature_id(10),
        role: None,
        generator: None,
        index: None,
    };
    let listed = [
        Listed {
            object: 10,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
        Listed {
            object: 11,
            kind: Kind::Group,
            suppressed: Some(false),
        },
    ];
    let build_links = |driver: u32, extra: Vec<Object>| {
        let mut objects = vec![
            Object {
                id: 10,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 11,
                form: 2,
                flags: 0,
                body: smart_group_body(
                    &["R0", "R1", "R2"],
                    &[10],
                    &[(30, "R1"), (31, "R2")],
                    driver,
                ),
            },
            Object {
                id: 30,
                form: 2,
                flags: 0,
                body: smart_result_group_body(&[40]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: smart_result_group_body(&[41]),
            },
            Object {
                id: 40,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 41,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 99,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
        ];
        objects.extend(extra);
        objects.sort_by_key(|object| object.id);
        project_links(&classes, &objects, &listed)
    };
    let inst = |k: i32| {
        Some(ProducerLink::Instance {
            group: feature_id(11),
            instance: InstanceIndex(vec![k]),
            of: Box::new(seed_name.clone()),
        })
    };
    let group_only = Some(ProducerLink::GroupFeature {
        group: feature_id(11),
    });

    let ccw = build_links(101, pattern_profile_directed(3, TAU / 3.0, 1));
    assert_eq!(ccw.get(40), inst(1).as_ref());
    assert_eq!(ccw.get(41), inst(2).as_ref());
    assert_eq!(ccw.get(99), None);

    let cw_full = build_links(101, pattern_profile_directed(3, TAU / 3.0, 0));
    assert_eq!(cw_full.get(40), inst(2).as_ref());
    assert_eq!(cw_full.get(41), inst(1).as_ref());
    assert_eq!(cw_full.get(99), None);

    let cw_partial = build_links(101, pattern_profile_directed(3, FRAC_PI_3, 0));
    assert_eq!(cw_partial.get(40), group_only.as_ref());
    assert_eq!(cw_partial.get(41), group_only.as_ref());
    assert_eq!(cw_partial.get(99), None);

    let linear = build_links(101, linear_pattern_profile_for_doc(3, 0.015));
    assert_eq!(linear.get(40), inst(1).as_ref());
    assert_eq!(linear.get(41), inst(2).as_ref());
    assert_eq!(linear.get(99), None);

    let curve = build_links(
        300,
        vec![Object {
            id: 300,
            form: 21,
            flags: 0,
            body: vec![0; 16],
        }],
    );
    assert_eq!(curve.get(40), group_only.as_ref());
    assert_eq!(curve.get(41), group_only.as_ref());
    assert_eq!(curve.get(99), None);
}
