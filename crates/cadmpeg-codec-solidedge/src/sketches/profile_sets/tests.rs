// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use std::f64::consts::PI;

use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::dressup::HolePositions;
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::report::Severity;

use crate::test_support::{
    cluster_and_map, cluster_table, decode, document, messages, navigator_body, profile_2d_body,
    profile_body, second_member_table, type_table, HoleProps, Object, ProfileFrame,
};

const CLASSES: &[&str] = &[
    "ReferencePlaneObject",
    "CLSID_JMPart",
    "CLSID_JMPartOwner",
    "FeatureNavigatorObject",
    "CLSID_JProfileSet",
    "CLSID_JProfile",
    "CLSID_JProfile2d",
    "CLSID_JLine2d",
    "CLSID_JCircle2d",
    "CLSID_JArc2d",
    "CLSID_JKeyPoint2d",
    "Double Value Object",
    "CLSID_JHole2d",
    "CLSID_JMHolePropData",
    "ProfileSet Object",
    "Profile Object",
    "Profile2d Object",
];

const XY: ProfileFrame = ProfileFrame {
    origin: [0.0, 0.0, 0.0],
    normal: [0.0, 0.0, 1.0],
    x_axis: [1.0, 0.0, 0.0],
};

const T2_MARKER: [u8; 17] = [
    0x01, 0x50, 0x6d, 0xf6, 0x44, 0xd1, 0x4d, 0xce, 0x11, 0xbf, 0x4e, 0x08, 0x00, 0x36, 0x01, 0xc7,
    0x2a,
];
const TRAILER: [u8; 20] = [
    0x01, 0x00, 0x00, 0x00, 0x40, 0x11, 0x7d, 0xba, 0x44, 0x76, 0x1b, 0x10, 0xac, 0x07, 0x08, 0x00,
    0x36, 0x01, 0xb1, 0x4e,
];

fn form(name: &str) -> u16 {
    u16::try_from(CLASSES.iter().position(|c| *c == name).unwrap()).unwrap()
}

fn obj(id: u32, class: &str, body: Vec<u8>) -> Object {
    Object {
        id,
        form: form(class),
        flags: 0,
        body,
    }
}

fn profile_set_body(first: &[u32], second: &[u32], with_zero: bool) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&T2_MARKER);
    b.extend_from_slice(&u32::try_from(first.len()).unwrap().to_le_bytes());
    for id in first {
        b.extend_from_slice(&id.to_le_bytes());
    }
    b.extend_from_slice(&u32::try_from(second.len()).unwrap().to_le_bytes());
    for id in second {
        b.extend_from_slice(&id.to_le_bytes());
    }
    if with_zero {
        b.extend_from_slice(&0_u32.to_le_bytes());
    }
    b.extend_from_slice(&TRAILER);
    b
}

fn profile_2d(members: &[u32]) -> Vec<u8> {
    let mut body = profile_2d_body(members);
    body.extend(second_member_table(members, 1));
    body
}

fn line_body(x0: f64, y0: f64, x1: f64, y1: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 2];
    for v in [x0, y0, x1, y1] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&0x8000_0001_u32.to_le_bytes());
    b
}

fn arc_body(cx: f64, cy: f64, r: f64, start: f64, end: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 2];
    for v in [cx, cy, r] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.push(1);
    b.extend_from_slice(&start.to_le_bytes());
    b.extend_from_slice(&end.to_le_bytes());
    b.extend_from_slice(&0x8000_0001_u32.to_le_bytes());
    b
}

fn circle_body(cx: f64, cy: f64, r: f64) -> Vec<u8> {
    let mut b = vec![0_u8; 2];
    for v in [cx, cy, r] {
        b.extend_from_slice(&v.to_le_bytes());
    }
    b.extend_from_slice(&0.0_f64.to_le_bytes());
    b.extend_from_slice(&1.0_f64.to_le_bytes());
    b.push(0);
    b.extend_from_slice(&0x8000_0001_u32.to_le_bytes());
    b
}

fn hole_2d_body(x: f64, y: f64) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&x.to_le_bytes());
    b.extend_from_slice(&y.to_le_bytes());
    b.extend_from_slice(&0x8000_0001_u32.to_le_bytes());
    b
}

fn keypoint_body(first: u32, second: u32, sel_a: u32, sel_b: u32) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&first.to_le_bytes());
    b.extend_from_slice(&second.to_le_bytes());
    b.extend_from_slice(&[0_u8; 18]);
    b.extend_from_slice(&sel_a.to_le_bytes());
    b.extend_from_slice(&0_u32.to_le_bytes());
    b.extend_from_slice(&sel_b.to_le_bytes());
    b
}

fn double_body(value: f64) -> Vec<u8> {
    value.to_le_bytes().to_vec()
}

fn part_extrude(profiles: &[u32], kind: u32, side: u32, depth: u32) -> Vec<u8> {
    let mut part = vec![0_u8; 136 - 8];
    let name = b"JMProtrusionFunction\0";
    part.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(name);
    let end = part.len();
    let shift = 20 * (profiles.len() - 1);
    part.resize(end + shift + 220, 0);
    for (idx, pid) in profiles.iter().enumerate() {
        let at = end + 72 + 20 * idx;
        part[at..at + 4].copy_from_slice(&pid.to_le_bytes());
    }
    part[end + shift + 100..end + shift + 104].copy_from_slice(&kind.to_le_bytes());
    part[end + shift + 128..end + shift + 132].copy_from_slice(&side.to_le_bytes());
    part[end + shift + 184..end + shift + 188].copy_from_slice(&depth.to_le_bytes());
    part
}

fn part_hole(profile: u32, prop: u32, kind: u32, side: u32) -> Vec<u8> {
    let mut part = vec![0_u8; 136 - 8];
    let name = b"JMHoleFunction\0";
    part.extend_from_slice(&u32::try_from(name.len()).unwrap().to_le_bytes());
    part.extend_from_slice(name);
    let end = part.len();
    part.resize(end + 524, 0);
    part[end + 68..end + 72].copy_from_slice(&profile.to_le_bytes());
    part[end + 96..end + 100].copy_from_slice(&prop.to_le_bytes());
    part[end + 208..end + 212].copy_from_slice(&kind.to_le_bytes());
    part[end + 236..end + 240].copy_from_slice(&side.to_le_bytes());
    part
}

fn hole_prop_body(props: HoleProps) -> Vec<u8> {
    let mut b = vec![0_u8; 120];
    b[0..12 - 8].copy_from_slice(&props.kind.to_le_bytes());
    b[12 - 8..20 - 8].copy_from_slice(&(props.diameter / 1000.0).to_le_bytes());
    b[20 - 8..28 - 8].copy_from_slice(&(props.head_diameter / 1000.0).to_le_bytes());
    b[28 - 8..36 - 8].copy_from_slice(&(props.head_depth / 1000.0).to_le_bytes());
    b[36 - 8..44 - 8].copy_from_slice(&props.sink_degrees.to_le_bytes());
    b[72 - 8..80 - 8].copy_from_slice(&(props.depth / 1000.0).to_le_bytes());
    b[92 - 8..100 - 8].copy_from_slice(&(props.thread_depth / 1000.0).to_le_bytes());
    b
}

fn build_doc(features: &[u32], mut extra: Vec<Object>) -> Vec<u8> {
    let mut owner = vec![0_u8; 40];
    owner.extend_from_slice(b"JMTransmigrateAssocFunction\0");
    owner.extend_from_slice(&[0_u8; 80]);
    extra.push(obj(1, "ReferencePlaneObject", vec![0_u8; 16]));
    extra.push(obj(2, "ReferencePlaneObject", vec![0_u8; 16]));
    extra.push(obj(3, "ReferencePlaneObject", vec![0_u8; 16]));
    extra.push(obj(4, "CLSID_JMPartOwner", owner));
    extra.push(obj(
        5,
        "FeatureNavigatorObject",
        navigator_body([1, 2, 3], features),
    ));
    extra.sort_by_key(|o| o.id);
    let (cluster, map) = cluster_and_map(&extra);
    document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(CLASSES, &[])),
    ])
}

fn assert_valid(result: &DecodeResult) {
    let mut ir = result.ir().clone();
    ir.source = None;
    let errors = cadmpeg_ir::validate::validate_neutral(&ir)
        .expect("validation runs")
        .findings
        .into_iter()
        .filter(|finding| finding.severity >= Severity::Error)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert_eq!(errors, Vec::<String>::new());
}

fn pick_targets(selection: &cadmpeg_ir::design::selection::OrderedSelection) -> Vec<PickTarget> {
    let Picks::Named(members) = &selection.picks else {
        panic!("expected named picks");
    };
    members
        .as_slice()
        .iter()
        .map(|p| p.target.clone())
        .collect()
}

#[test]
fn two_profiles_in_one_set_merge_and_resolve_cross_profile_keypoint() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x2, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    let sketch = &design.sketches[0];
    let codec = cadmpeg_ir::codec_id!("solidedge");
    assert_eq!(
        sketch
            .native_options
            .get(&CodecName::new(&codec, "profile-set-object").unwrap()),
        Some(&NativeOption::Integer(Dimension::Literal(100)))
    );
    assert_eq!(
        sketch
            .native_options
            .get(&CodecName::new(&codec, "profile-set-profiles").unwrap()),
        Some(&NativeOption::List(vec![
            NativeOption::Integer(Dimension::Literal(101)),
            NativeOption::Integer(Dimension::Literal(111)),
        ]))
    );
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    assert!(design
        .sketch_constraints
        .iter()
        .any(|c| matches!(c.relation, SketchRelation::Coincident { .. })));
    let FeatureOperation::Extrude(extrude) = &design.features[0].definition.operation else {
        panic!("expected extrude");
    };
    assert_eq!(
        pick_targets(&extrude.profile),
        vec![PickTarget::Sketch(sketch.id.clone())]
    );
}

#[test]
fn feature_using_one_of_two_profiles_in_a_set_selects_only_its_own_entities() {
    let props = HoleProps {
        kind: 0,
        diameter: 4.0,
        head_diameter: 0.0,
        head_depth: 0.0,
        sink_degrees: 0.0,
        depth: 10.0,
        thread_depth: 0.0,
        thread: None,
    };
    let doc = build_doc(
        &[10, 11],
        vec![
            obj(10, "CLSID_JMPart", part_hole(101, 30, 20, 21)),
            obj(11, "CLSID_JMPart", part_hole(111, 30, 20, 21)),
            obj(20, "Double Value Object", double_body(16.0)),
            obj(21, "Double Value Object", double_body(1.0)),
            obj(30, "CLSID_JMHolePropData", hole_prop_body(props)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JHole2d", hole_2d_body(0.0, 0.0)),
            obj(201, "CLSID_JHole2d", hole_2d_body(0.02, 0.0)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x4, 0x4)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    let design = &result.ir().design;
    assert_eq!(design.sketches.len(), 1);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    let hole_picks = |id: u32| {
        let fid = format!("solidedge:model:feature#{id}");
        let feature = design
            .features
            .iter()
            .find(|f| f.id.as_str() == fid)
            .expect("hole feature present");
        match &feature.definition.operation {
            FeatureOperation::Hole(hole) => match &hole.positions {
                HolePositions::Points { points, centers } => {
                    assert_eq!(*centers, None);
                    pick_targets(points)
                }
                other => panic!("expected point positions, got {other:?}"),
            },
            other => panic!("expected hole, got {other:?}"),
        }
    };
    assert_eq!(
        design.sketches[0].owner.as_str(),
        "solidedge:model:feature#100"
    );
    let p0 = hole_picks(10);
    let p1 = hole_picks(11);
    assert_eq!(p0.len(), 1);
    assert_eq!(p1.len(), 1);
    assert_ne!(p0, p1);
    assert!(matches!(p0[0], PickTarget::SketchEntity(_)));
    assert!(matches!(p1[0], PickTarget::SketchEntity(_)));

    // An extrude that names one of two non-empty profiles in a set selects
    // only the named profile's curve entity.
    let doc_ext = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
            obj(201, "CLSID_JCircle2d", circle_body(0.02, 0.0, 0.004)),
        ],
    );
    let ext = decode(doc_ext);
    assert_valid(&ext);
    let FeatureOperation::Extrude(extrude) = &ext
        .ir()
        .design
        .features
        .iter()
        .find(|f| f.id.as_str() == "solidedge:model:feature#10")
        .expect("extrude feature present")
        .definition
        .operation
    else {
        panic!("expected extrude");
    };
    let picks = pick_targets(&extrude.profile);
    assert_eq!(picks.len(), 1);
    let PickTarget::SketchEntity(chosen) = &picks[0] else {
        panic!("expected entity pick for subset of profile set, got {picks:?}");
    };
    assert!(chosen.as_str().ends_with("#200"));
}

#[test]
fn profiles_in_one_set_with_different_frames_stay_separate() {
    let raised = ProfileFrame {
        origin: [0.0, 0.0, 0.005],
        ..XY
    };
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(111, "CLSID_JProfile", profile_body(&raised, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x2, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 2);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert!(!messages(&result, "sketch.relations-unread").is_empty());
    let FeatureOperation::Extrude(extrude) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected extrude");
    };
    assert_eq!(pick_targets(&extrude.profile).len(), 2);
}

#[test]
fn missing_profile_in_set_is_reported_and_readable_siblings_still_merge() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 999, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x2, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(messages(&result, "sketch.unread").len(), 1);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
}

#[test]
fn open_chains_closing_together_in_one_set_have_no_open_profile_side() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 201, 202])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[203])),
            obj(200, "CLSID_JLine2d", line_body(0.01, 0.0, 0.0, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.0, 0.0, 0.0, 0.01)),
            obj(202, "CLSID_JLine2d", line_body(0.0, 0.01, 0.01, 0.01)),
            obj(
                203,
                "CLSID_JArc2d",
                arc_body(0.01, 0.005, 0.005, -PI / 2.0, PI / 2.0),
            ),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert!(messages(&result, "feature.open-profile-side-unread").is_empty());
    assert!(messages(&result, "feature.open-profile-side-assumed").is_empty());
    let FeatureOperation::Extrude(extrude) = &result.ir().design.features[0].definition.operation
    else {
        panic!("expected extrude");
    };
    assert!(!extrude
        .native_options
        .keys()
        .any(|k| k.as_str().ends_with("open-profile-side")));
}

#[test]
fn legacy_profile_set_merges_both_lists_without_optional_zero() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "ProfileSet Object",
                profile_set_body(&[101], &[111], false),
            ),
            obj(101, "Profile Object", profile_body(&XY, 102, 1)),
            obj(102, "Profile2d Object", profile_2d(&[200, 300])),
            obj(111, "Profile Object", profile_body(&XY, 112, 1)),
            obj(112, "Profile2d Object", profile_2d(&[201])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x2, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert!(messages(&result, "sketch.relations-unread").is_empty());
    assert_eq!(
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|e| matches!(e.definition.solved_curve(), Some(PlanarCurve::Line { .. })))
            .count(),
        2
    );
}

#[test]
fn duplicate_curve_across_profiles_in_one_set_is_emitted_once() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[200, 201])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(201, "CLSID_JLine2d", line_body(0.01, 0.0, 0.01, 0.01)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(200, 201, 0x2, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 1);
    assert_eq!(
        result
            .ir()
            .design
            .sketch_entities
            .iter()
            .filter(|e| matches!(e.definition.solved_curve(), Some(PlanarCurve::Line { .. })))
            .count(),
        2
    );
    assert!(messages(&result, "id.repeated").is_empty());
    assert!(messages(&result, "sketch.relations-unread").is_empty());
}

#[test]
fn shared_profile_set_preserves_rollback_before_first_claimer() {
    use cadmpeg_ir::design::container::{Container, Rollback};
    use cadmpeg_ir::design::refs::Member;

    let mut owner = vec![0_u8; 40];
    owner.extend_from_slice(b"JMTransmigrateAssocFunction\0");
    let end = owner.len();
    owner.resize(end + 80, 0);
    owner[end + 60..end + 64].copy_from_slice(&16_u32.to_le_bytes());
    owner[end + 64..end + 68].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
    owner[end + 68..end + 72].copy_from_slice(&9_u32.to_le_bytes());

    let mut extra = vec![
        obj(9, "CLSID_JMPart", part_extrude(&[91], 20, 21, 22)),
        obj(10, "CLSID_JMPart", part_hole(101, 40, 30, 31)),
        obj(11, "CLSID_JMPart", part_hole(111, 40, 30, 31)),
        obj(20, "Double Value Object", double_body(13.0)),
        obj(21, "Double Value Object", double_body(2.0)),
        obj(22, "Double Value Object", double_body(0.01)),
        obj(30, "Double Value Object", double_body(16.0)),
        obj(31, "Double Value Object", double_body(1.0)),
        obj(
            40,
            "CLSID_JMHolePropData",
            hole_prop_body(HoleProps {
                kind: 0,
                diameter: 5.0,
                head_diameter: 0.0,
                head_depth: 0.0,
                sink_degrees: 0.0,
                depth: 10.0,
                thread_depth: 0.0,
                thread: None,
            }),
        ),
        obj(91, "CLSID_JProfile", profile_body(&XY, 92, 1)),
        obj(92, "CLSID_JProfile2d", profile_2d(&[199])),
        obj(199, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.01)),
        obj(
            100,
            "CLSID_JProfileSet",
            profile_set_body(&[101, 111], &[], true),
        ),
        obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
        obj(102, "CLSID_JProfile2d", profile_2d(&[200])),
        obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
        obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
        obj(200, "CLSID_JHole2d", hole_2d_body(0.0, 0.0)),
        obj(201, "CLSID_JHole2d", hole_2d_body(0.01, 0.0)),
        obj(1, "ReferencePlaneObject", vec![0_u8; 16]),
        obj(2, "ReferencePlaneObject", vec![0_u8; 16]),
        obj(3, "ReferencePlaneObject", vec![0_u8; 16]),
        obj(4, "CLSID_JMPartOwner", owner),
        obj(
            5,
            "FeatureNavigatorObject",
            crate::test_support::navigator_body_last([1, 2, 3], &[9, 10, 11], 9),
        ),
    ];
    extra.sort_by_key(|o| o.id);
    let (cluster, map) = cluster_and_map(&extra);
    let doc = document(&[
        ("PSMcluster0", cluster),
        ("PSMspacemap/0x00000000", map),
        ("PSMclustertable", cluster_table(&[0])),
        ("PSMtypetable", type_table(CLASSES, &[])),
    ]);
    let result = decode(doc);
    assert_valid(&result);
    let Container::Ordered { rollback, .. } = &result.ir().design.containers[0] else {
        panic!("expected ordered container");
    };
    assert_eq!(
        rollback,
        &Some(Rollback::Before(Member::Feature(
            crate::features::feature_id(100)
        )))
    );
}

#[test]
fn conflicting_and_malformed_profile_sets_report_sketch_unread() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101, 111], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(
                103,
                "CLSID_JProfileSet",
                profile_set_body(&[101], &[], true),
            ),
            obj(104, "CLSID_JProfileSet", vec![0_u8; 16]),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[201])),
            obj(200, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
            obj(201, "CLSID_JCircle2d", circle_body(0.02, 0.0, 0.004)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    assert_eq!(result.ir().design.sketches.len(), 2);
    let unread = messages(&result, "sketch.unread");
    assert_eq!(unread.len(), 3, "got {unread:?}");
}

#[test]
fn entity_pick_filter_handles_mixed_sketch_and_entity_picks() {
    use cadmpeg_ir::design::selection::{Anchor, Members, OrderedSelection, Picked};

    let doc = build_doc(
        &[10, 11],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101], 20, 21, 22)),
            obj(11, "CLSID_JMPart", part_extrude(&[201], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(
                100,
                "CLSID_JProfileSet",
                profile_set_body(&[101, 111], &[], true),
            ),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[300])),
            obj(111, "CLSID_JProfile", profile_body(&XY, 112, 1)),
            obj(112, "CLSID_JProfile2d", profile_2d(&[301])),
            obj(201, "CLSID_JProfile", profile_body(&XY, 202, 1)),
            obj(202, "CLSID_JProfile2d", profile_2d(&[302])),
            obj(300, "CLSID_JCircle2d", circle_body(0.0, 0.0, 0.005)),
            obj(301, "CLSID_JCircle2d", circle_body(0.02, 0.0, 0.004)),
            obj(302, "CLSID_JCircle2d", circle_body(0.04, 0.0, 0.004)),
        ],
    );
    let result = decode(doc);
    let ir = result.ir();
    let s1 = crate::sketches::sketch_id(101);
    let s2 = crate::sketches::sketch_id(201);
    let e300 = ir
        .design
        .sketch_entities
        .iter()
        .find(|e| e.id.as_str().ends_with("#300"))
        .unwrap()
        .id
        .clone();
    let pick = |target| Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    let mixed = OrderedSelection {
        at: Anchor::Input,
        picks: Picks::Named(
            Members::new(vec![
                pick(PickTarget::SketchEntity(e300.clone())),
                pick(PickTarget::Sketch(s2.clone())),
            ])
            .unwrap(),
        ),
        native: None,
    };
    let f1 = crate::extents::entity_pick_filter(ir, &s1, &mixed).unwrap();
    assert_eq!(f1.len(), 1);
    assert!(f1.contains(&e300));
    assert_eq!(crate::extents::entity_pick_filter(ir, &s2, &mixed), None);
}

#[test]
fn null_operand_reports_null_operand_reason() {
    let doc = build_doc(
        &[10],
        vec![
            obj(10, "CLSID_JMPart", part_extrude(&[101], 20, 21, 22)),
            obj(20, "Double Value Object", double_body(13.0)),
            obj(21, "Double Value Object", double_body(2.0)),
            obj(22, "Double Value Object", double_body(0.01)),
            obj(101, "CLSID_JProfile", profile_body(&XY, 102, 1)),
            obj(102, "CLSID_JProfile2d", profile_2d(&[200, 300])),
            obj(200, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
            obj(300, "CLSID_JKeyPoint2d", keypoint_body(0, 200, 0x1, 0x1)),
        ],
    );
    let result = decode(doc);
    assert_valid(&result);
    let msgs = messages(&result, "sketch.relations-unread");
    assert_eq!(
        msgs,
        vec!["1 profile member(s) of class CLSID_JKeyPoint2d are not read: null operand"]
    );
}
