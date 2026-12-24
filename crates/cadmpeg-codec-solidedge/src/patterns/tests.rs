// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_3, FRAC_PI_6, PI, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::ConstructionInput;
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

/// A mirror can follow only a plane that the navigator lists before it.
#[test]
fn a_mirror_names_its_plane_when_the_plane_is_listed_before_it() {
    for (listed, linked) in [([10, 20, 11], true), ([10, 11, 20], false)] {
        let result = decode(mirror_document_listing(
            &MirrorSpec {
                count: 1,
                seeds: &[10],
                plane: Some(([0.020, 0.0, 0.0], [1.0, 0.0, 0.0])),
            },
            &listed,
        ));
        let PatternLayout::Mirror(MirrorLayout { plane, .. }) = &pattern(&result).layout else {
            panic!("expected a mirror layout");
        };
        let datum = crate::extents::input_selection(
            std::iter::once(PickTarget::Datum {
                feature: feature_id(20),
                part: None,
            }),
            "a selection",
        )
        .unwrap();
        let expected = linked.then(|| ConstructionInput::coincident(datum));
        assert_eq!(plane.inputs, expected.into_iter().collect::<Vec<_>>());
        let (origin, _) = plane_of(&result);
        assert!(near3(origin, [20.0, 0.0, 0.0]));
    }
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
    let cluster = Cluster::parse(&bytes, &map).unwrap();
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
    let cluster = Cluster::parse(&bytes, &map).unwrap();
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
