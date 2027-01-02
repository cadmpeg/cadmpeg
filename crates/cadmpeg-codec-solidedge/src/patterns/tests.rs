// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::{FRAC_PI_3, FRAC_PI_6, PI, TAU};

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::construction::ConstructionInput;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::names::InstanceIndex;
use cadmpeg_ir::design::ops::body::{
    InstanceChange, InstanceOverride, Pattern, PatternInstances, PatternSeeds,
};
use cadmpeg_ir::design::ops::shared::{
    CircularLayout, LinearLayout, MirrorLayout, PatternLayout, PatternRun, RunSides, Spacing,
};
use cadmpeg_ir::design::selection::{PickTarget, Picks};

use super::smart_pattern_instance_index;
use crate::feature_list::feature_id;
use crate::test_support::decode;
use crate::test_support::{
    mirror_copy_list_body, mirror_document, mirror_document_listing, mirror_of_mirror_document,
    older_pattern_document, pattern_document, Member2d, MirrorSpec, PatternSpec, ProfileFrame,
    FIRST_COPY, SECOND_MIRROR,
};

const EPS_VALUE: f64 = 1e-9;

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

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
fn circular_partial_turn_warns_only_when_clockwise() {
    use crate::loss::SolidEdgeLossCode;
    let sense_code = SolidEdgeLossCode::FeaturePatternSenseAssumed
        .note("")
        .code
        .local_code()
        .to_owned();
    let decode_directed = |count: u32, step: f64, dir: u8| {
        decode(pattern_document(&PatternSpec {
            frame: &XY,
            seed: 10,
            kind: 2,
            counts: [count, 0],
            steps: [step, 0.0],
            geometry: &[Member2d::DirectedArc([0.020, 0.015, 0.01, 0.0, TAU], dir)],
            guid: true,
        }))
    };

    for (count, step, dir, expect_note) in [
        (3, FRAC_PI_6, 0, true),
        (3, FRAC_PI_6, 1, false),
        (3, 5.0 * FRAC_PI_6, 0, true),
        (6, FRAC_PI_3, 0, false),
        (1, FRAC_PI_6, 0, false),
        (6, -FRAC_PI_3, 0, true),
    ] {
        let result = decode_directed(count, step, dir);
        let PatternLayout::Circular(CircularLayout { axis, angular, .. }) =
            &pattern(&result).layout
        else {
            panic!("expected a circular layout");
        };
        let direction = axis.resolved.as_ref().unwrap().direction.as_raw();
        assert!(near3(
            [direction.x, direction.y, direction.z],
            [0.0, 0.0, 1.0]
        ));
        assert_angle_pitch(angular, count, step);
        assert_eq!(
            codes(&result).contains(&sense_code),
            expect_note,
            "count={count} step={step} dir={dir}"
        );
    }
}

fn plane_of(result: &DecodeResult) -> ([f64; 3], [f64; 3]) {
    let PatternLayout::Mirror(MirrorLayout { plane, .. }) = &pattern(result).layout else {
        panic!("expected a mirror layout");
    };
    let plane = plane.resolved.as_ref().unwrap();
    let origin = plane.origin.get();
    let normal = plane.normal.as_raw();
    let x = plane.x_axis.as_raw();
    assert!(near(x.dot(*normal), 0.0));
    (
        [origin.x, origin.y, origin.z],
        [normal.x, normal.y, normal.z],
    )
}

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
        let datum = crate::selection::input_selection(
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
fn mirror_whose_seed_is_not_an_earlier_readable_feature_is_unread() {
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
fn fast_mirror_decodes_with_an_assumption() {
    let result = decode(crate::test_support::fast_mirror_document(10, 1, 0));
    let mut ir = result.ir().clone();
    ir.source = None;
    assert!(cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .is_ok());
    assert!(matches!(pattern(&result).layout, PatternLayout::Mirror(_)));
    assert!(codes(&result).contains(&"feature.mirror-layout-assumed".to_owned()));
    assert!(!codes(&result).contains(&"feature.pattern-unread".to_owned()));
}

#[test]
fn a_folder_seed_stands_for_its_members_and_all_copies_for_their_group() {
    use crate::feature_list::{Kind, Listed};
    use crate::psm::{Cluster, SpaceMap, TypeTable};
    use crate::test_support::{cluster_and_map, type_table};
    let (bytes, map) = cluster_and_map(&[]);
    let maps = [(0, SpaceMap::parse(&map).unwrap())];
    let cluster = Cluster::parse_many(&bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JMPart"], &[])).unwrap();
    let entry = |object, kind| Listed {
        object,
        kind,
        suppressed: Some(false),
    };
    let listed = [
        entry(1, Kind::Function(None)),
        entry(2, Kind::Function(None)),
        entry(3, Kind::Group),
        entry(4, Kind::Folder(Some(vec![1, 2]))),
        entry(5, Kind::Folder(Some(Vec::new()))),
        entry(9, Kind::Group),
    ];
    let mut prior = super::CopyIndex::new();
    prior.record(3, "mirror", [31, 32].into());
    let listed_ids = listed.iter().map(|entry| entry.object).collect();
    let seeds = super::Seeds {
        cluster: &cluster,
        types: &types,
        listed: &super::ListedIndex::from_listed(&listed),
        prior,
        listed_ids: &listed_ids,
        fast_patterns: std::collections::BTreeMap::default(),
    };
    assert_eq!(seeds.resolve(9, vec![32, 2, 4, 31, 2]).unwrap(), [3, 2, 1]);
    assert_eq!(seeds.resolve(9, vec![1, 5]).unwrap(), [1]);
    assert!(seeds.selection(9, vec![5]).is_err());
    assert!(seeds
        .resolve(9, vec![31, 4])
        .unwrap_err()
        .contains("not all seeds"));
}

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
    assert!(cadmpeg_check::validate::validate_neutral(&ir)
        .unwrap()
        .is_ok());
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

#[test]
fn malformed_dummy_fast_wrapper_does_not_fall_back_to_fixed_offsets() {
    use crate::layout::reference_plane;
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, part_body_with_profile, type_table,
        Object,
    };
    let mut wrapper = dummy_wrapper_body("GeometricOcc12", 12, 10);
    let marker = b"JMGroupDummyFastPatternFunction\0";
    let pos = wrapper
        .windows(marker.len())
        .position(|window| window == marker)
        .unwrap();
    let tag_at = pos + marker.len() + 32;
    wrapper[tag_at..tag_at + 4].copy_from_slice(&0_u32.to_le_bytes());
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

fn pattern_profile_objects(
    members: &[crate::test_support::Member2d],
    ref_ids: &[u32],
    pattern_kind: u32,
    count: u32,
    step: f64,
) -> Vec<crate::test_support::Object> {
    const PATTERN_GUID: [u8; 16] = [
        0xc0, 0xee, 0x45, 0x01, 0x02, 0x16, 0xce, 0x11, 0xb7, 0xee, 0x08, 0x00, 0x36, 0x01, 0xe5,
        0x3b,
    ];
    let mut objects = crate::test_support::profile_group(100, &XY, 1, 200, members);
    let mut p2d = vec![0_u8; 20];
    for &id in ref_ids {
        for word in [0x10_u32, 0x8000_0000, id] {
            p2d.extend_from_slice(&word.to_le_bytes());
        }
    }
    p2d.extend_from_slice(&PATTERN_GUID);
    let base = p2d.len();
    p2d.resize(base + 50, 0);
    p2d[base + 14..base + 18].copy_from_slice(&pattern_kind.to_le_bytes());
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

fn pattern_profile_for_doc(count: u32, step: f64) -> Vec<crate::test_support::Object> {
    use crate::test_support::Member2d;
    pattern_profile_objects(
        &[
            Member2d::Constraint,
            Member2d::Arc([0.020, 0.015, 0.01, 0.0, TAU]),
        ],
        &[201],
        2,
        count,
        step,
    )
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
fn a_wrapper_group_takes_the_place_of_its_carrier_in_the_predecessor_chain() {
    use crate::layout::{feature_predecessor, pattern_group};
    use crate::test_support::{
        cluster_and_map, document, part_body_with_profile, type_table, Object,
    };
    let object = |id, form, body| Object {
        id,
        form,
        flags: 0,
        body,
    };
    for carrier_fn in ["JMFastPatternFunction", "JMBodyPatternFunction"] {
        let mut wrapper = dummy_wrapper_body("Occ12", 12, 10);
        let slot = pattern_group::FAST_PATTERN_PART - 8;
        wrapper[slot..slot + 4].copy_from_slice(&12_u32.to_le_bytes());
        let mut carrier = part_body_with_profile(carrier_fn, 68, 101);
        let previous = carrier.len() - 72 + feature_predecessor::PREVIOUS;
        carrier[previous..previous + 4].copy_from_slice(&10_u32.to_le_bytes());
        let mut objects = vec![
            object(1, 0, vec![0; 8]),
            object(2, 0, vec![0; 8]),
            object(3, 0, vec![0; 8]),
            object(
                10,
                1,
                part_body_with_profile("JMProtrusionFunction", feature_predecessor::PREVIOUS, 0),
            ),
            object(11, 2, wrapper),
            object(12, 1, carrier),
        ];
        objects.extend(pattern_profile_for_doc(4, PI / 2.0));
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        let result = decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            (
                "PSMtypetable",
                type_table(&dressup_pattern_classes(""), &[]),
            ),
        ]));
        assert_seed(pattern(&result));
        let ids: Vec<_> = result
            .ir()
            .design
            .features
            .iter()
            .map(|feature| feature.id.clone())
            .collect();
        assert!(ids.contains(&feature_id(11)), "{carrier_fn}: {ids:?}");
        assert!(!ids.contains(&feature_id(12)), "{carrier_fn}: {ids:?}");
        let all_codes = codes(&result);
        assert!(all_codes.contains(&"feature.chain-assumed".to_owned()));
        assert!(!all_codes.contains(&"feature.pattern-unread".to_owned()));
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
        body: mirror_copy_list_body(&[(0, 40)]),
    });
    ok_extra.push(Object {
        id: 31,
        form: 2,
        flags: 0,
        body: mirror_copy_list_body(&[(0, 41)]),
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
    cadmpeg_test_support::losses::charged_local(&result.report().losses, code)
        .into_iter()
        .map(str::to_owned)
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
                body: mirror_copy_list_body(&[(0, 40)]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 41)]),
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

#[test]
fn malformed_pattern_feature_marks_unstated_members() {
    let result = older(99, "Rectangular Pattern Object");
    assert!(codes(&result).contains(&"feature.pattern-unread".to_owned()));
    let pat = result
        .ir()
        .design
        .features
        .iter()
        .find(|f| {
            matches!(
                f.definition.operation,
                FeatureOperation::Unresolved {
                    family: OperationFamily::Pattern,
                    ..
                }
            )
        })
        .expect("unresolved pattern feature");
    assert_eq!(pat.unstated, Some(cadmpeg_ir::topology::Unstated::Members));
}

fn curve_double_body(value: f64) -> Vec<u8> {
    let mut body = [0_u8; 20];
    body[8..16].copy_from_slice(&value.to_le_bytes());
    body[8..].to_vec()
}

fn curve_circle_proxy_body(radius_m: f64) -> Vec<u8> {
    // Minimal CLSID_JMTopologyProxy carrying a single full-circle edge (§7.6).
    let mut body = vec![0_u8; 32];
    body[16..20].copy_from_slice(&1_u32.to_le_bytes()); // record count at geometry_at - 25
    let class_at = body.len();
    body.extend_from_slice(&[
        0x92, 0xda, 0x66, 0x66, 0x16, 0x3a, 0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41,
        0x02,
    ]);
    assert_eq!(class_at + 16 - 25, 23);
    // Align record_count offset so record_count == at - 25 (at = class_at + 16 = 48 => 23).
    body[16..20].copy_from_slice(&0_u32.to_le_bytes());
    body[23..27].copy_from_slice(&1_u32.to_le_bytes());
    body.push(15); // GEOMETRY_CIRCLE
    let at = body.len() - 1;
    body.resize(at + 85, 0);
    // bend_arc offsets relative to kind byte: center=1, normal=25, radius_vector=49, one=73, trailer=81
    body[at + 25 + 16..at + 25 + 24].copy_from_slice(&(-1.0_f64).to_le_bytes()); // normal = (0, 0, -1)
    body[at + 49..at + 57].copy_from_slice(&radius_m.to_le_bytes()); // radial = (r, 0, 0)
    body[at + 73..at + 81].copy_from_slice(&1.0_f64.to_le_bytes()); // one = 1.0
    body[at + 81..at + 85].copy_from_slice(&0_u32.to_le_bytes()); // CIRCLE_TRAILER = 0
    body[8..].to_vec()
}

fn curve_driver_body(
    count: u32,
    pitch_m: f64,
    radius_m: f64,
    station_tag: u16,
    tangent_scale: f64,
    refs: [u32; 3],
) -> Vec<u8> {
    let [drive_id, count_id, pitch_id] = refs;
    let mut body = vec![0_u8; 98];
    body[36..40].copy_from_slice(&count.to_le_bytes());
    // Station 0: pt = (r, 0, 0), tan = (0, 1, 0) * tangent_scale
    body[50..58].copy_from_slice(&radius_m.to_le_bytes());
    body[50 + 32..50 + 40].copy_from_slice(&tangent_scale.to_le_bytes());
    for k in 1..count {
        let angle = f64::from(k) * pitch_m / radius_m;
        let mut row = [0_u8; 58];
        row[0..2].copy_from_slice(&station_tag.to_le_bytes());
        row[2..10].copy_from_slice(&(f64::from(k) * pitch_m).to_le_bytes());
        row[10..18].copy_from_slice(&(radius_m * angle.cos()).to_le_bytes());
        row[18..26].copy_from_slice(&(radius_m * angle.sin()).to_le_bytes());
        row[34..42].copy_from_slice(&(-angle.sin() * tangent_scale).to_le_bytes());
        row[42..50].copy_from_slice(&(angle.cos() * tangent_scale).to_le_bytes());
        body.extend_from_slice(&row);
    }
    let fn_name = b"JMPattern3dCurveAssocFunc\0";
    body.extend_from_slice(&u32::try_from(fn_name.len()).unwrap().to_le_bytes());
    body.extend_from_slice(fn_name);
    let name_end = body.len();
    body.resize(name_end + 268, 0);
    for (rel, id) in [(116, drive_id), (228, count_id), (256, pitch_id)] {
        body[name_end + rel..name_end + rel + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        body[name_end + rel + 4..name_end + rel + 8]
            .copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        body[name_end + rel + 8..name_end + rel + 12].copy_from_slice(&id.to_le_bytes());
    }
    body[8..].to_vec()
}

#[test]
fn smart_pattern_curve_driver_reads_path_layout_and_links_copies() {
    use crate::test_support::{
        cluster_and_map, document, navigator_body, part_body, type_table, Object,
    };
    let mut classes = dressup_pattern_classes("CLSID_JMPattern3dCurve");
    classes.push("CLSID_JMTopologyProxy");
    let proxy_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "CLSID_JMTopologyProxy")
            .unwrap(),
    )
    .unwrap();
    let double_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "Double Value Object")
            .unwrap(),
    )
    .unwrap();
    let curve_form = u16::try_from(
        classes
            .iter()
            .position(|&name| name == "CLSID_JMPattern3dCurve")
            .unwrap(),
    )
    .unwrap();
    let radius_m = 0.0115;
    let pitch_m = TAU * radius_m / 4.0;
    let build = |occs: &[&str],
                 results: &[(u32, &str)],
                 driver_body: Vec<u8>,
                 count_val: f64,
                 pitch_val: f64,
                 proxy_body: Vec<u8>| {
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
                body: smart_group_body(occs, &[10], results, 300),
            },
            Object {
                id: 30,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 40)]),
            },
            Object {
                id: 31,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 41)]),
            },
            Object {
                id: 32,
                form: 2,
                flags: 0,
                body: mirror_copy_list_body(&[(0, 42)]),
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
                id: 42,
                form: 1,
                flags: 0,
                body: part_body("JMProtrusionFunction"),
            },
            Object {
                id: 290,
                form: proxy_form,
                flags: 0,
                body: proxy_body,
            },
            Object {
                id: 291,
                form: double_form,
                flags: 0,
                body: curve_double_body(count_val),
            },
            Object {
                id: 292,
                form: double_form,
                flags: 0,
                body: curve_double_body(pitch_val),
            },
            Object {
                id: 300,
                form: curve_form,
                flags: 0,
                body: driver_body,
            },
            Object {
                id: 5000,
                form: 4,
                flags: 0,
                body: navigator_body([1, 2, 3], &[10, 11]),
            },
        ];
        objects.sort_by_key(|object| object.id);
        let (cluster, map) = cluster_and_map(&objects);
        decode(document(&[
            ("PSMcluster0", cluster),
            ("PSMspacemap/0x00000000", map),
            ("PSMclustertable", crate::test_support::cluster_table(&[0])),
            ("PSMtypetable", type_table(&classes, &[])),
        ]))
    };

    let ok = build(
        &["R0", "R1", "R2", "R3"],
        &[(30, "R1"), (31, "R2"), (32, "R3")],
        curve_driver_body(4, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
        4.0,
        pitch_m,
        curve_circle_proxy_body(radius_m),
    );
    let ok_codes = codes(&ok);
    assert!(!ok_codes.contains(&"feature.pattern-unread".to_owned()));
    assert!(ok_codes.contains(&"feature.pattern-curve-assumed".to_owned()));
    let pat = ok
        .ir()
        .design
        .features
        .iter()
        .find_map(|f| match &f.definition.operation {
            FeatureOperation::Pattern(pat) => Some(pat.as_ref()),
            _ => None,
        })
        .expect("curve smart pattern");
    let PatternLayout::Path {
        path,
        run,
        orientation,
    } = &pat.layout
    else {
        panic!("expected PatternLayout::Path, got {:?}", pat.layout);
    };
    assert!(matches!(path.picks, Picks::Named(_)));
    assert_eq!(*orientation, None);
    assert_eq!(run.sides, Some(RunSides::One));
    let Spacing::Pitch {
        count: Some(Dimension::Literal(4)),
        pitch: Some(Dimension::Literal(pitch_mm)),
    } = run.spacing
    else {
        panic!("expected pitch spacing of 4, got {:?}", run.spacing);
    };
    assert!(near(pitch_mm.get(), pitch_m * 1000.0));

    // Negative controls: each must fail closed with feature.pattern-unread.
    let cases = [
        (
            "scalar count mismatch",
            curve_driver_body(4, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
            5.0,
            pitch_m,
            curve_circle_proxy_body(radius_m),
        ),
        (
            "group count mismatch",
            curve_driver_body(3, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
            3.0,
            pitch_m,
            curve_circle_proxy_body(radius_m),
        ),
        (
            "non-uniform pitch",
            curve_driver_body(4, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
            4.0,
            pitch_m * 1.1,
            curve_circle_proxy_body(radius_m),
        ),
        (
            "bad station tag",
            curve_driver_body(4, pitch_m, radius_m, 0x0023, 1.0, [290, 291, 292]),
            4.0,
            pitch_m,
            curve_circle_proxy_body(radius_m),
        ),
        (
            "non-unit tangent",
            curve_driver_body(4, pitch_m, radius_m, 0x0022, 2.0, [290, 291, 292]),
            4.0,
            pitch_m,
            curve_circle_proxy_body(radius_m),
        ),
        (
            "unreadable drive proxy",
            curve_driver_body(4, pitch_m, radius_m, 0x0022, 1.0, [290, 291, 292]),
            4.0,
            pitch_m,
            vec![0; 16],
        ),
    ];
    for (label, drv, cnt_v, pit_v, prx) in cases {
        let res = build(
            &["R0", "R1", "R2", "R3"],
            &[(30, "R1"), (31, "R2"), (32, "R3")],
            drv,
            cnt_v,
            pit_v,
            prx,
        );
        let found = codes(&res);
        assert!(
            found.contains(&"feature.pattern-unread".to_owned()),
            "expected feature.pattern-unread for {label}, got {found:?}"
        );
    }

    // Verify smart_pattern_instance_index assigns copy indices [1..=3] for Path layout.
    let op = FeatureOperation::Pattern(Box::new(pat.clone()));
    for idx in 0..3 {
        assert_eq!(
            smart_pattern_instance_index(Some(&op), idx, None),
            Some(InstanceIndex(vec![i32::try_from(idx + 1).unwrap()]))
        );
    }
    assert_eq!(smart_pattern_instance_index(Some(&op), 3, None), None);

    // Skipped occurrence stays overridden and omitted from instance-index assignment.
    let mut skipped_pat = pat.clone();
    skipped_pat.instances = PatternInstances::Implicit(vec![InstanceOverride {
        index: InstanceIndex(vec![2]),
        change: InstanceChange::Skipped,
    }]);
    let skipped_op = FeatureOperation::Pattern(Box::new(skipped_pat));
    assert_eq!(
        smart_pattern_instance_index(Some(&skipped_op), 0, None),
        Some(InstanceIndex(vec![1]))
    );
    assert_eq!(
        smart_pattern_instance_index(Some(&skipped_op), 1, None),
        None
    );
    assert_eq!(
        smart_pattern_instance_index(Some(&skipped_op), 2, None),
        Some(InstanceIndex(vec![3]))
    );
}

#[test]
fn smart_pattern_seed_set_accepts_reordered_lists_and_rejects_mismatches() {
    assert!(super::same_seed_set(&[10, 20], &[10, 20]));
    assert!(super::same_seed_set(&[20, 10], &[10, 20]));
    assert!(!super::same_seed_set(&[10, 10], &[10, 20]));
    assert!(!super::same_seed_set(&[10], &[10, 20]));
    assert!(!super::same_seed_set(&[10, 30], &[10, 20]));
}

mod arc_records;
mod links;
