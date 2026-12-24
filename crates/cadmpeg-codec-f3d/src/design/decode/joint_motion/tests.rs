// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

use super::{
    AsBuiltJoints, FREEDOM_ENTRY_PREFIX, JOINT_TYPE_GUID, LOCKED_FREEDOM_ENTRY_PREFIX,
    MOTION_TYPE_GUID, OCCURRENCE_TYPE_GUID, ZERO_LANE_FREEDOM_ENTRY_PREFIX,
};
use cadmpeg_ir::design::ops::shared::JointMotion;

fn decode_stream(
    bytes: &[u8],
    stream: &str,
    scopes: &HashMap<u32, bool>,
) -> Vec<super::DesignJointMotion> {
    let records = crate::metastream::IndexedRecordOffsets::build(bytes);
    super::decode_stream(bytes, stream, &records, scopes, &AsBuiltJoints::default()).motions
}

fn header(out: &mut Vec<u8>, class_tag: [u8; 3], record_index: u32) {
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&class_tag);
    out.extend_from_slice(&record_index.to_le_bytes());
}

fn reference(out: &mut Vec<u8>, target: u32) {
    out.push(1);
    out.extend_from_slice(&target.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
}

fn freedom(out: &mut Vec<u8>, code: u32) {
    out.extend_from_slice(&FREEDOM_ENTRY_PREFIX);
    out.extend_from_slice(&3u32.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
}

/// Joint record `index`: twenty bytes, its self-reference, the two limit
/// flags, ten bytes, then the maximum and the minimum.
fn joint(out: &mut Vec<u8>, index: u32, limits: Option<(f64, f64)>) {
    header(out, *b"331", index);
    out.extend_from_slice(&[0; 20]);
    reference(out, index);
    match limits {
        Some(_) => out.extend_from_slice(&[1, 1]),
        None => out.extend_from_slice(&[0, 0]),
    }
    out.extend_from_slice(&[0; 10]);
    let (maximum, minimum) = limits.unwrap_or((0.0, 0.0));
    out.extend_from_slice(&maximum.to_le_bytes());
    out.extend_from_slice(&minimum.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
}

/// Scope record `index` referencing joint record `joint`.
fn scope(out: &mut Vec<u8>, index: u32, joint: u32) {
    header(out, *b"285", index);
    out.extend_from_slice(&[0; 10]);
    reference(out, joint);
    out.extend_from_slice(&[0; 8]);
}

/// Current-generation motion record `index` naming `joint` at offset 24.
fn motion(out: &mut Vec<u8>, class_tag: [u8; 3], index: u32, joint: u32, codes: &[u32]) {
    header(out, class_tag, index);
    out.extend_from_slice(&[0; 13]);
    reference(out, joint);
    out.extend_from_slice(&[0; 9]);
    for code in codes {
        freedom(out, *code);
        out.extend_from_slice(&[0; 4]);
    }
    out.extend_from_slice(&[0; 8]);
}

fn codes(bytes: &[u8], scopes: &HashMap<u32, bool>) -> Vec<(u32, u32, Vec<u32>)> {
    decode_stream(bytes, "Design/BulkStream.dat", scopes)
        .into_iter()
        .map(|motion| {
            (
                motion.joint_record_index,
                motion.motion_record_index,
                motion
                    .freedoms
                    .iter()
                    .map(|freedom| freedom.value)
                    .collect(),
            )
        })
        .collect()
}

#[test]
fn the_version_of_a_joint_record_is_that_of_its_own_stream() {
    use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
    use crate::records::identity::{Located, ReferenceRun};
    let row = |stream: &str, guid: &str, version: u32| {
        SegmentType::try_new(
            format!("f3d:{stream}/MetaStream.dat:design-type#200"),
            SegmentTypeData {
                byte_offset: 200,
                type_guid: guid.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Absent,
                version,
                version_offset: 0,
                module: "Component".to_owned(),
                entities: ReferenceRun::located(vec![Located {
                    value: 99,
                    offset: 0,
                }]),
            },
        )
        .unwrap()
    };
    let joint = JOINT_TYPE_GUID;
    let scope = |record| {
        crate::records::feature::scope::DesignParameterScope::empty(
            "f3d:Design1/BulkStream.dat:design-parameter-scope#100",
            crate::records::feature::scope::DesignFeatureKind::AsBuilt,
            record,
        )
    };
    let types = [
        row("Design2", joint, 4),
        row("Design1", "0F1E2D3C-4B5A-4978-8695-A4B3C2D1E0F0", 5),
        row("Design1", &joint.to_lowercase(), 3),
    ];
    assert_eq!(super::joint_record_version(&scope(100), &types), Some(3));
    assert_eq!(super::joint_record_version(&scope(101), &types), None);
    assert_eq!(super::joint_record_version(&scope(100), &types[..2]), None);
}

#[test]
fn as_built_motion_binds_the_registered_joint_after_occurrence_parents() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, Some((2.0, -1.0)));
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"271", 12);
    header(&mut bytes, *b"271", 13);
    header(&mut bytes, *b"368", 20);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    for (parent, role) in [(12, 4_u32), (13, 5), (10, 0)] {
        reference(&mut bytes, parent);
        bytes.extend_from_slice(&role.to_le_bytes());
    }
    freedom(&mut bytes, 8);
    let mut as_built = AsBuiltJoints {
        types: crate::design::decode::meta::StreamTypes::from_iter([
            (10, (JOINT_TYPE_GUID, 5)),
            (12, (OCCURRENCE_TYPE_GUID, 2)),
            (13, (OCCURRENCE_TYPE_GUID, 2)),
            (20, (MOTION_TYPE_GUID, 3)),
        ]),
        joints: [10].into(),
        ..AsBuiltJoints::default()
    };
    let scopes = HashMap::from([(11, true)]);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let read = |as_built: &AsBuiltJoints<'_>| {
        super::decode_stream(&bytes, "Design/BulkStream.dat", &records, &scopes, as_built).motions
    };
    let [motion]: [_; 1] = read(&as_built).try_into().unwrap();
    assert_eq!(motion.joint_record_index, 10);
    assert_eq!(motion.freedoms[0].value, 8);
    let limits = motion.limits.expect("limits from the registered joint");
    assert!((limits.minimum + 1.0).abs() < f64::EPSILON);
    assert!((limits.maximum - 2.0).abs() < f64::EPSILON);

    as_built.types.insert(20, (MOTION_TYPE_GUID, 2));
    assert!(read(&as_built).is_empty());

    as_built.types.insert(10, (JOINT_TYPE_GUID, 4));
    let [motion]: [_; 1] = read(&as_built).try_into().unwrap();
    assert_eq!(motion.joint_record_index, 10);
    assert_eq!(motion.freedoms[0].value, 8);

    as_built.types.insert(13, (JOINT_TYPE_GUID, 5));
    assert!(read(&as_built).is_empty());
}

/// A revolute joint and a rigid joint of the current generation: the motion
/// record names its joint at offset 24 and the `Assemble` scope follows the
/// joint record. A partner record repeating the entry names the scope, not the
/// joint, and is not a motion record. The rigid joint has no entry.
#[test]
fn current_generation_motion_names_its_joint_and_limits() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, Some((1.5, -1.5)));
    scope(&mut bytes, 11, 10);
    joint(&mut bytes, 12, None);
    scope(&mut bytes, 13, 12);
    motion(&mut bytes, *b"368", 20, 10, &[2]);
    motion(&mut bytes, *b"395", 21, 11, &[2]);
    let scopes = HashMap::from([(11, true), (13, true)]);
    assert_eq!(codes(&bytes, &scopes), [(10, 20, vec![2])]);
    let [motion] = decode_stream(&bytes, "Design/BulkStream.dat", &scopes)
        .try_into()
        .unwrap();
    let limits = motion.limits.expect("limit lanes");
    assert_eq!((limits.first_flag, limits.second_flag), (1, 1));
    assert_eq!((limits.maximum, limits.minimum), (1.5, -1.5));

    // The record after the joint is a decoded scope of another family.
    let scopes = HashMap::from([(11, false), (13, true)]);
    assert!(codes(&bytes, &scopes).is_empty());
}

/// A word-`1` entry stores an f64 after its code; the motion keeps the word
/// and the value. Another word is no freedom entry.
#[test]
fn a_word_one_freedom_entry_keeps_its_word_and_value() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, None);
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"309", 20);
    bytes.extend_from_slice(&[0; 13]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 9]);
    for word in [1_u32, 2] {
        bytes.extend_from_slice(&FREEDOM_ENTRY_PREFIX);
        bytes.extend_from_slice(&word.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&std::f64::consts::TAU.to_le_bytes());
    }
    bytes.extend_from_slice(&[0; 8]);
    let scopes = HashMap::from([(11, true)]);
    let [read] = decode_stream(&bytes, "Design/BulkStream.dat", &scopes)
        .try_into()
        .unwrap();
    assert_eq!(
        read.freedoms
            .iter()
            .map(|freedom| freedom.value)
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(
        read.entry_words,
        [
            crate::records::feature::joint_motion::DesignJointFreedomWord {
                word: 1,
                maximum: None,
                value: Some(std::f64::consts::TAU),
                expression: None,
            }
        ]
    );

    // Word-`3` entries keep no words.
    let mut usual = Vec::new();
    joint(&mut usual, 10, None);
    scope(&mut usual, 11, 10);
    motion(&mut usual, *b"368", 20, 10, &[2]);
    let [read] = decode_stream(&usual, "Design/BulkStream.dat", &scopes)
        .try_into()
        .unwrap();
    assert!(read.entry_words.is_empty());
}

/// Two occurrences of a component each have a motion record of one joint.
#[test]
fn a_further_occurrence_of_a_joint_keeps_its_own_values() {
    let record = |bytes: &mut Vec<u8>, index: u32, value: f64| {
        header(bytes, *b"309", index);
        bytes.extend_from_slice(&[0; 13]);
        reference(bytes, 10);
        bytes.extend_from_slice(&[0; 9]);
        bytes.extend_from_slice(&FREEDOM_ENTRY_PREFIX);
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&value.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
    };
    let read = |second: f64| {
        let mut bytes = Vec::new();
        joint(&mut bytes, 10, None);
        scope(&mut bytes, 11, 10);
        record(&mut bytes, 20, 0.25);
        record(&mut bytes, 21, second);
        let [motion]: [_; 1] = decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &HashMap::from([(11, true)]),
        )
        .try_into()
        .unwrap();
        assert_eq!(motion.motion_record_index, 20);
        assert_eq!(motion.entry_words[0].value, Some(0.25));
        motion
    };
    assert!(read(0.25).instances.is_empty());
    let motion = read(0.5);
    let [instance] = motion.instances.as_slice() else {
        panic!("one other occurrence: {:?}", motion.instances)
    };
    assert_eq!(instance.motion_record_index, 21);
    assert_eq!(instance.entry_words[0].value, Some(0.5));
    let stored = json::to_value(&motion).unwrap();
    assert_eq!(
        json::from_value::<super::DesignJointMotion>(stored).unwrap(),
        motion
    );
}

/// A word-`1` entry can store `0` where other entries store π; such an entry
/// is read only in a record without π entries, and only with word `1`. The
/// joint record's rest flag follows its limit flags and its rest value
/// follows the minimum.
#[test]
fn a_zero_lane_entry_and_a_rest_position_are_read() {
    let zero_lane = |out: &mut Vec<u8>, word: u32, code: u32| {
        out.extend_from_slice(&ZERO_LANE_FREEDOM_ENTRY_PREFIX);
        out.extend_from_slice(&word.to_le_bytes());
        out.extend_from_slice(&code.to_le_bytes());
        out.extend_from_slice(&0f64.to_le_bytes());
    };
    let mut bytes = Vec::new();
    header(&mut bytes, *b"331", 10);
    bytes.extend_from_slice(&[0; 20]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[1, 1, 1]);
    bytes.extend_from_slice(&[0; 9]);
    for value in [1.6_f64, -0.5, 0.25] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"309", 20);
    bytes.extend_from_slice(&[0; 13]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 9]);
    zero_lane(&mut bytes, 3, 8);
    zero_lane(&mut bytes, 1, 2);
    bytes.extend_from_slice(&[0; 8]);
    let scopes = HashMap::from([(11, true)]);
    let [read] = decode_stream(&bytes, "Design/BulkStream.dat", &scopes)
        .try_into()
        .unwrap();
    assert_eq!(
        read.freedoms
            .iter()
            .map(|freedom| freedom.value)
            .collect::<Vec<_>>(),
        [2]
    );
    assert_eq!(read.entry_words[0].maximum, Some(0.0));
    let limits = read.limits.expect("limit lanes");
    assert_eq!((limits.maximum, limits.minimum), (1.6, -0.5));
    assert_eq!(
        limits.rest,
        Some(crate::records::feature::joint_motion::DesignJointRest {
            flag: 1,
            value: 0.25
        })
    );

    // Beside a π entry, a zero-lane match is not an entry.
    let mut mixed = Vec::new();
    joint(&mut mixed, 10, None);
    scope(&mut mixed, 11, 10);
    header(&mut mixed, *b"309", 20);
    mixed.extend_from_slice(&[0; 13]);
    reference(&mut mixed, 10);
    mixed.extend_from_slice(&[0; 9]);
    freedom(&mut mixed, 8);
    mixed.extend_from_slice(&[0; 4]);
    zero_lane(&mut mixed, 1, 2);
    mixed.extend_from_slice(&[0; 8]);
    assert_eq!(codes(&mixed, &scopes), [(10, 20, vec![8])]);
}

/// Older generation: the motion record follows its joint record and
/// references it anywhere in its body.
#[test]
fn older_generation_motion_follows_its_joint_record() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 30, None);
    header(&mut bytes, *b"357", 31);
    bytes.extend_from_slice(&[0; 30]);
    reference(&mut bytes, 30);
    freedom(&mut bytes, 1);
    bytes.extend_from_slice(&[0; 8]);
    assert_eq!(codes(&bytes, &HashMap::new()), [(30, 31, vec![1])]);
}

/// A freedom entry in a record that names no joint is not a joint motion.
#[test]
fn a_freedom_entry_outside_a_motion_record_is_ignored() {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"300", 40);
    bytes.extend_from_slice(&[0; 20]);
    freedom(&mut bytes, 8);
    bytes.extend_from_slice(&[0; 8]);
    assert!(codes(&bytes, &HashMap::new()).is_empty());
}

#[test]
fn malformed_rest_lanes_keep_limits() {
    use crate::records::feature::{
        assembly::{
            DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyAxialOperandTarget,
            DesignAssemblyOperandFrame, DesignAssemblyOperandQualifier,
        },
        scope::{DesignFeatureKind, DesignParameterScope, DesignScopePayload},
    };
    let first_limits =
        |bytes: &[u8], end| super::JointRecord::read(bytes, 0, end, 10).first_limits();
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, Some((1.5, -1.5)));
    let end = bytes.len();
    let valid = first_limits(&bytes, end).unwrap();
    assert!(!valid.rest_malformed);
    assert!(json::to_value(&valid)
        .unwrap()
        .get("rest_malformed")
        .is_none());
    let flag_at = 31 + super::REST_FLAG_AFTER_SELF_REFERENCE;
    let value_at = 31 + super::REST_VALUE_AFTER_SELF_REFERENCE;
    let cases = [
        (2, 0.25, end),
        (1, f64::NAN, end),
        (1, f64::INFINITY, end),
        (1, f64::NEG_INFINITY, end),
        (1, 0.25, value_at + 7),
    ];
    for (flag, value, joint_end) in cases {
        bytes[flag_at] = flag;
        bytes[value_at..value_at + 8].copy_from_slice(&value.to_le_bytes());
        let lanes = first_limits(&bytes, joint_end).unwrap();
        assert_eq!((lanes.first_flag, lanes.second_flag), (1, 1));
        assert_eq!((lanes.minimum, lanes.maximum), (-1.5, 1.5));
        assert_eq!(lanes.flags_offset, valid.flags_offset);
        assert_eq!(lanes.values_offset, valid.values_offset);
        assert!(lanes.rest.is_none());
        assert!(lanes.rest_malformed);
        let stored = json::to_value(&lanes).unwrap();
        assert_eq!(stored["rest_malformed"], true);
        assert_eq!(
            json::from_value::<crate::records::feature::joint_motion::DesignJointLimitLanes>(
                stored
            )
            .unwrap(),
            lanes
        );
        let mut scopes = Vec::new();
        for index in [1, 2] {
            let mut scope = DesignParameterScope::empty(
                &format!("f3d:Design/BulkStream.dat:design-parameter-scope#{index}"),
                DesignFeatureKind::JointOrigin,
                index,
            );
            scope.with_joint_origin_transform(
                crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
            );
            scopes.push(scope);
        }
        let mut scope = DesignParameterScope::empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#11",
            DesignFeatureKind::Assemble,
            11,
        );
        scope.try_edit(|draft| {
            draft.payload = DesignScopePayload::Assemble(Some(
                DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), Some(
                    DesignAssemblyAlignmentForm::qualified(
                        [1, 2].map(|index| DesignAssemblyOperandFrame {
                            reference_record_index: index, reference_offset: 0,
                            transform: crate::records::sketch_placement::SketchPlacementMatrix::IDENTITY,
                            transform_offset: 0,
                        }),
                        [1, 2].map(|scope_record_index| DesignAssemblyOperandQualifier::AxialTarget {
                            target: DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin { scope_record_index },
                        }),
                    ),
                )).unwrap(),
            ));
        }).unwrap();
        scopes.push(scope);
        for code in [2, 8] {
            let motion = crate::records::feature::joint_motion::DesignJointMotion {
                id: "f3d:Design/BulkStream.dat:design-joint-motion#12".into(),
                activation: None,
                joint_record_index: 10,
                joint_byte_offset: 0,
                motion_record_index: 12,
                motion_byte_offset: cadmpeg_core::decode::u64_from_index(end),
                freedoms: vec![crate::records::identity::Located {
                    value: code,
                    offset: 0,
                }],
                entry_words: Vec::new(),
                lanes: Vec::new(),
                lanes_malformed: false,
                instances: Vec::new(),
                limits: Some(lanes.clone()),
            };
            let projection = crate::design::assembly::project_assembly_joints(
                &scopes,
                &[],
                &crate::design::components::ComponentInserts::default(),
                &[motion],
            );
            assert_eq!(projection.joints.len(), 1);
            assert!(matches!(
                (code, &projection.joints[0].motion().kind),
                (2, JointMotion::Revolute { .. }) | (8, JointMotion::Slider { .. })
            ));
            assert_eq!(
                crate::test_support::loss_codes(&projection.losses),
                [
                    crate::loss::F3dLossCode::AssemblyJointRestUnprojected.kind(),
                    crate::loss::F3dLossCode::AssemblyJointActivationAssumed.kind(),
                ]
            );
            assert!(projection.losses[0]
                .message
                .contains("stored rest that is malformed"));
        }
    }
    assert!(first_limits(&bytes, flag_at).is_none());
}

/// Joint record `index` that stores its freedoms in lanes: each lane is u32
/// `1`, the marked self-reference, the three flags, the three values, and the
/// code, after eight zero bytes.
fn lane_joint(out: &mut Vec<u8>, index: u32, lanes: &[([u8; 3], u32)]) {
    header(out, *b"331", index);
    for (flags, code) in lanes {
        out.extend_from_slice(&[0; 8]);
        out.extend_from_slice(&1u32.to_le_bytes());
        reference(out, index);
        out.extend_from_slice(flags);
        out.extend_from_slice(&[0; 9]);
        out.extend_from_slice(&[0; 24]);
        out.extend_from_slice(&code.to_le_bytes());
    }
    out.extend_from_slice(&[0; 8]);
}

/// A self-reference that opens no lane does not state limits where another
/// self-reference opens one.
#[test]
fn the_limits_are_those_of_a_lane() {
    let mut bytes = Vec::new();
    header(&mut bytes, *b"331", 10);
    bytes.extend_from_slice(&[0; 20]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 60]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[1, 1, 0]);
    bytes.extend_from_slice(&[0; 9]);
    for value in [1.5_f64, -1.5, 0.0] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes.extend_from_slice(&2u32.to_le_bytes());
    let joint = super::JointRecord::read(&bytes, 0, bytes.len(), 10);
    let limits = joint.first_limits().expect("the limits of the lane");
    assert_eq!((limits.maximum, limits.minimum), (1.5, -1.5));
}

/// A lane that fails a gate leaves the lanes that read, and the record is
/// marked malformed; the projection charges the joint as an undecoded motion.
#[test]
fn a_malformed_lane_keeps_the_lanes_that_read() {
    let scopes = HashMap::from([(5, true)]);
    let decoded = |third: ([u8; 3], u32)| {
        let mut bytes = Vec::new();
        lane_joint(&mut bytes, 4, &[([0; 3], 2), ([0; 3], 8), third]);
        scope(&mut bytes, 5, 4);
        decode_stream(&bytes, "Design/BulkStream.dat", &scopes)
    };
    let valid = decoded(([0; 3], 3));
    assert_eq!(valid.len(), 1);
    assert!(!valid[0].lanes_malformed);
    for third in [([2, 0, 0], 3), ([0; 3], 9)] {
        let motions = decoded(third);
        assert_eq!(motions.len(), 1);
        let motion = &motions[0];
        assert_eq!(
            motion
                .freedoms
                .iter()
                .map(|code| code.value)
                .collect::<Vec<_>>(),
            [2, 8]
        );
        assert_eq!(motion.lanes.len(), 2);
        assert!(motion.lanes.iter().flatten().all(|lane| !lane.is_set()));
        assert!(motion.lanes_malformed);
        assert_eq!(json::to_value(motion).unwrap()["lanes_malformed"], true);
    }
}

#[test]
fn zero_lane_match_in_a_partner_record_is_not_a_freedom() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, None);
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"395", 21);
    bytes.extend_from_slice(&[0; 13]);
    reference(&mut bytes, 11);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&ZERO_LANE_FREEDOM_ENTRY_PREFIX);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&0f64.to_le_bytes());
    assert!(codes(&bytes, &HashMap::from([(11, true)])).is_empty());
}

#[test]
fn only_an_aligned_scope_of_the_stream_without_a_motion_takes_its_kinds_motion() {
    use crate::records::feature::assembly::DesignAssemblyAlignment;
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    let stream = "f3d:Design/BulkStream.dat";
    let scope = |stream: &str, record_index: u32, aligned: bool| {
        let mut scope = DesignParameterScope::empty(
            &format!("{stream}:design-parameter-scope#{record_index}"),
            DesignFeatureKind::Assemble,
            record_index,
        );
        if aligned {
            scope
                .try_edit(|draft| {
                    draft.payload = DesignScopePayload::Assemble(Some(
                        DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), None).unwrap(),
                    ));
                })
                .unwrap();
        }
        scope
    };
    let scopes = [
        scope(stream, 3, true),
        scope(stream, 5, true),
        scope(stream, 7, false),
        scope("f3d:Design/Other.dat", 9, true),
    ];
    let motion = super::DesignJointMotion {
        id: format!("{stream}:design-joint-motion#0"),
        activation: None,
        joint_record_index: 4,
        joint_byte_offset: 0,
        motion_record_index: 6,
        motion_byte_offset: 0,
        freedoms: Vec::new(),
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: None,
    };
    assert_eq!(
        super::scopes_without_motion(&scopes, stream, &[motion]),
        [scopes[0].id.as_str()]
    );
}

#[test]
fn a_record_of_freedom_entries_that_binds_no_joint_or_scope_is_unbound() {
    let mut bytes = Vec::new();
    motion(&mut bytes, *b"395", 21, 11, &[2]);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let unbound = |scopes: &HashMap<u32, bool>| {
        super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &records,
            scopes,
            &AsBuiltJoints::default(),
        )
        .unbound
    };
    assert_eq!(unbound(&HashMap::new()), [21]);
    assert!(unbound(&HashMap::from([(11, true)])).is_empty());
}

/// A partner record of freedom entries: the scope twice, then the motion
/// record, after leading bytes; `names_motion` states the last reference.
fn partner(out: &mut Vec<u8>, index: u32, scope: u32, motion: u32, names_motion: bool) {
    header(out, *b"432", index);
    out.extend_from_slice(&[0; 60]);
    reference(out, scope);
    reference(out, scope);
    reference(out, if names_motion { motion } else { 0 });
    out.extend_from_slice(&[0; 9]);
    freedom(out, 2);
    out.extend_from_slice(&[0; 8]);
}

#[test]
fn a_partner_of_a_bound_motion_record_is_not_unbound_wherever_it_stands() {
    let unbound = |names_motion: bool, partner_first: bool| {
        let mut bytes = Vec::new();
        joint(&mut bytes, 10, None);
        scope(&mut bytes, 11, 10);
        if partner_first {
            partner(&mut bytes, 30, 11, 21, names_motion);
        }
        motion(&mut bytes, *b"395", 21, 10, &[2]);
        if !partner_first {
            partner(&mut bytes, 30, 11, 21, names_motion);
        }
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let super::StreamMotions {
            motions, unbound, ..
        } = super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &records,
            &HashMap::from([(11, true)]),
            &AsBuiltJoints::default(),
        );
        assert_eq!(motions.len(), 1);
        unbound
    };
    for partner_first in [false, true] {
        assert!(unbound(true, partner_first).is_empty());
        assert_eq!(unbound(false, partner_first), [30]);
    }
}

#[test]
fn a_registered_motion_record_outside_the_grammar_is_named_by_a_loss() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, None);
    scope(&mut bytes, 11, 10);
    motion(&mut bytes, *b"395", 21, 10, &[2]);
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let read = |types| {
        super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &records,
            &HashMap::from([(11, true)]),
            &AsBuiltJoints {
                types,
                ..AsBuiltJoints::default()
            },
        )
    };
    let decoded = read(crate::design::decode::meta::StreamTypes::from_iter([(
        21,
        (MOTION_TYPE_GUID, 3),
    )]));
    assert_eq!(decoded.motions.len(), 1);
    assert_eq!(decoded.ungrammatical, [21]);
    assert!(read(crate::design::decode::meta::StreamTypes::default())
        .ungrammatical
        .is_empty());

    let skipped = [super::SkippedMotion {
        stream: "f3d:Design/BulkStream.dat".to_owned(),
        record_index: 21,
    }];
    let loss = super::motion_record_loss(&skipped).expect("the record is named");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::AssemblyJointMotionRecordAssumed.kind()
    );
    assert!(loss.message.ends_with(": f3d:Design/BulkStream.dat#21"));
    assert!(super::motion_record_loss(&[]).is_none());
}

#[test]
fn a_bare_reference_to_a_bound_motion_record_is_not_a_partner() {
    let unbound = |first: u32, second: u32| {
        let mut bytes = Vec::new();
        joint(&mut bytes, 10, None);
        scope(&mut bytes, 11, 10);
        motion(&mut bytes, *b"395", 21, 10, &[2]);
        header(&mut bytes, *b"432", 30);
        bytes.extend_from_slice(&[0; 60]);
        reference(&mut bytes, first);
        reference(&mut bytes, second);
        reference(&mut bytes, 21);
        bytes.extend_from_slice(&[0; 9]);
        freedom(&mut bytes, 2);
        bytes.extend_from_slice(&[0; 8]);
        let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
        let super::StreamMotions {
            motions, unbound, ..
        } = super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &records,
            &HashMap::from([(11, true), (12, true), (13, false)]),
            &AsBuiltJoints::default(),
        );
        assert_eq!(motions.len(), 1);
        unbound
    };
    assert!(unbound(11, 11).is_empty());
    assert_eq!(unbound(11, 12), [30]);
    assert_eq!(unbound(13, 13), [30]);
    assert_eq!(unbound(0, 21), [30]);
}

#[test]
fn the_assumed_motion_loss_names_the_scopes_that_project_a_joint() {
    use crate::records::feature::assembly::DesignAssemblyAlignment;
    use crate::records::feature::scope::{
        DesignFeatureKind, DesignParameterScope, DesignScopePayload,
    };
    use crate::records::feature::scope_joint::{Operand, ScopeJoint};
    let stream = "f3d:Design/BulkStream.dat";
    let scope = |record_index: u32| {
        let mut scope = DesignParameterScope::empty(
            &format!("{stream}:design-parameter-scope#{record_index}"),
            DesignFeatureKind::Assemble,
            record_index,
        );
        scope
            .try_edit(|draft| {
                draft.payload = DesignScopePayload::Assemble(Some(
                    DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), None).unwrap(),
                ));
            })
            .unwrap();
        scope
    };
    let scopes = [scope(3), scope(5)];
    let projected = |scope: &DesignParameterScope| {
        ScopeJoint::fixed(
            "f3d:model:joint#a",
            &scope.id,
            ["origin", "pin"].map(|object| Operand::root(object.to_owned(), Vec::new())),
        )
    };
    let unbound = [super::SkippedMotion {
        stream: stream.to_owned(),
        record_index: 21,
    }];
    let loss = super::assumed_motion_loss(&scopes, &[], &unbound, &[projected(&scopes[1])])
        .expect("a projected scope without a motion is charged");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::AssemblyJointMotionAssumedRigid.kind()
    );
    assert!(loss
        .message
        .ends_with(&format!(": {}; {stream}#21", scopes[1].id)));
    assert!(super::assumed_motion_loss(&scopes, &[], &unbound, &[]).is_none());
}

/// The state of a registered motion record goes to the joint of an `Assemble`
/// or `As-built` scope. A rigid joint has a state and no freedom.
#[test]
fn a_rigid_joint_takes_the_state_of_its_registered_motion_record() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, Some((1.5, -1.5)));
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"368", 20);
    bytes.extend_from_slice(&[0; 8]);
    // One parent, no property, no child.
    bytes.push(1);
    bytes.extend_from_slice(&1_u32.to_le_bytes());
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 4]);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&[0; 24]);
    let state_at = u64::try_from(bytes.len()).unwrap();
    bytes.extend_from_slice(&[1, 2, 0, 0, 0, 0]);
    bytes.extend_from_slice(&[0; 58]);
    header(&mut bytes, *b"350", 21);

    let mut as_built = AsBuiltJoints {
        types: crate::design::decode::meta::StreamTypes::from_iter([
            (10, (JOINT_TYPE_GUID, 5)),
            (20, (MOTION_TYPE_GUID, 3)),
        ]),
        ..AsBuiltJoints::default()
    };
    let records = crate::metastream::IndexedRecordOffsets::build(&bytes);
    let read = |as_built: &AsBuiltJoints<'_>, scopes: HashMap<u32, bool>| {
        let [motion]: [_; 1] =
            super::decode_stream(&bytes, "Design/BulkStream.dat", &records, &scopes, as_built)
                .motions
                .try_into()
                .unwrap();
        motion
    };
    let motion = read(&as_built, HashMap::from([(11, true)]));
    assert_eq!(motion.joint_record_index, 10);
    assert!(motion.freedoms.is_empty());
    assert!(motion.limits.is_none());
    let state = motion.activation.expect("a state");
    assert!(state.locked.is_none());
    assert_eq!(
        (state.suppressed.value, state.suppressed.offset),
        (true, state_at)
    );
    assert_eq!(
        (state.light_bulb.value, state.light_bulb.offset),
        (false, state_at + 5)
    );
    assert!(read(&as_built, HashMap::from([(11, false)]))
        .activation
        .is_none());
    // The joint of a compact `As-built` scope.
    as_built.joints.insert(10);
    assert_eq!(read(&as_built, HashMap::from([(11, true)])), motion);
}

/// Registered version-3 motion record `index`: `parent`, a rotation about z, a
/// set lock, the light bulb, and the base level that names `joint`.
fn registered_motion(
    out: &mut Vec<u8>,
    index: u32,
    parent: Option<u32>,
    joint: u32,
    light_bulb: bool,
) {
    header(out, *b"368", index);
    out.extend_from_slice(&[0; 8]);
    out.push(1);
    out.extend_from_slice(&u32::from(parent.is_some()).to_le_bytes());
    if let Some(parent) = parent {
        reference(out, parent);
        out.extend_from_slice(&[0; 4]);
    }
    out.extend_from_slice(&[0; 9]);
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, 0, 0, 0]);
    out.extend_from_slice(&std::f64::consts::PI.to_le_bytes());
    out.extend_from_slice(&3_u32.to_le_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&[0, 1, 0, 0, 0, u8::from(light_bulb)]);
    out.extend_from_slice(&[0, 0, 0, 0, 3, 0, 0, 0, 0]);
    out.extend_from_slice(&[1, 2, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0]);
    reference(out, 3);
    reference(out, joint);
    out.extend_from_slice(&[0, 0]);
}

#[test]
fn a_motion_record_without_parents_gives_its_state_to_the_joint_of_its_base_level() {
    // Each copy is a record's index, its parent, and its light bulb.
    let decode = |copies: &[(u32, Option<u32>, bool)], named: u32, compact: bool| {
        let mut bytes = Vec::new();
        joint(&mut bytes, 10, None);
        scope(&mut bytes, 11, 10);
        for (index, parent, light_bulb) in copies {
            registered_motion(&mut bytes, *index, *parent, named, *light_bulb);
        }
        header(&mut bytes, *b"350", 40);
        let mut types =
            crate::design::decode::meta::StreamTypes::from_iter([(10, (JOINT_TYPE_GUID, 5))]);
        for (index, ..) in copies {
            types.insert(u64::from(*index), (MOTION_TYPE_GUID, 3));
        }
        let as_built = AsBuiltJoints {
            types,
            joints: compact.then_some(10).into_iter().collect(),
            ..AsBuiltJoints::default()
        };
        super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &crate::metastream::IndexedRecordOffsets::build(&bytes),
            &HashMap::from([(11, true)]),
            &as_built,
        )
    };
    for compact in [false, true] {
        let decoded = decode(&[(20, None, false)], 10, compact);
        assert!(decoded.unnamed.is_empty() && decoded.unbound.is_empty());
        let [motion] = decoded.motions.as_slice() else {
            panic!("one motion: {:?}", decoded.motions)
        };
        assert_eq!(
            (motion.joint_record_index, motion.motion_record_index),
            (10, 20)
        );
        assert_eq!(motion.freedoms.len(), 1);
        assert_eq!(motion.freedoms[0].value, 2);
        let state = motion.activation.expect("a state");
        assert!(state.locked.expect("a lock byte").value);
        assert!(!state.suppressed.value && !state.light_bulb.value);
    }
    // Two records of one joint that agree give their values.
    let decoded = decode(&[(20, None, false), (21, None, false)], 10, false);
    assert!(decoded.unnamed.is_empty());
    let [motion] = decoded.motions.as_slice() else {
        panic!("one motion: {:?}", decoded.motions)
    };
    assert!(!motion.activation.expect("a state").light_bulb.value);
    // A record with a joint parent stands for one without.
    let decoded = decode(&[(20, None, false), (21, Some(10), true)], 10, false);
    assert!(decoded.unnamed.is_empty());
    let [motion] = decoded.motions.as_slice() else {
        panic!("one motion: {:?}", decoded.motions)
    };
    assert_eq!(motion.motion_record_index, 21);
    assert!(motion.activation.expect("a state").light_bulb.value);
    // Two records that differ, and a base level that names no joint.
    let decoded = decode(&[(20, None, false), (21, None, true)], 10, false);
    assert!(decoded.motions.is_empty());
    assert_eq!(decoded.unnamed, [20, 21]);
    let decoded = decode(&[(20, None, false)], 11, false);
    assert!(decoded.motions.is_empty());
    assert_eq!(decoded.unnamed, [20]);

    let skipped = [super::SkippedMotion {
        stream: "f3d:Design/BulkStream.dat".to_owned(),
        record_index: 20,
    }];
    let loss = super::unnamed_motion_loss(&skipped).expect("the record is named");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::AssemblyJointMotionRecordUnbound.kind()
    );
    assert!(loss.message.ends_with(": f3d:Design/BulkStream.dat#20"));
    assert!(super::unnamed_motion_loss(&[]).is_none());
}

/// A motion record of a joint in another document binds no joint. It is named
/// where it stores a lock, a limit, a freedom value, or a state that is not that
/// of a shown and active joint.
#[test]
fn a_motion_record_of_a_joint_in_another_document_is_named_for_what_it_states() {
    let decode = |offset: usize, stored: &[u8]| {
        let mut bytes = Vec::new();
        joint(&mut bytes, 10, None);
        scope(&mut bytes, 11, 10);
        let start = bytes.len();
        registered_motion(&mut bytes, 20, Some(10), 10, true);
        let mut parent = vec![1, 10, 0, 0, 0, 0, 0, 0, 0, 1];
        parent.extend_from_slice(&[7; 8]);
        parent.push(0);
        parent.extend_from_slice(&36_u32.to_le_bytes());
        parent.extend_from_slice(JOINT_TYPE_GUID.as_bytes());
        parent.push(0);
        // The lock byte follows the parent entry, nine bytes, two empty slots,
        // and the count of the third one.
        let at = start + super::MOTION_JOINT_REFERENCE;
        let locked = at + 11 + 4 + 9 + 8 + 4;
        assert_eq!(bytes[locked], 1);
        bytes[locked] = 0;
        bytes[locked + offset..locked + offset + stored.len()].copy_from_slice(stored);
        bytes.splice(at..at + 11, parent);
        header(&mut bytes, *b"350", 40);
        super::decode_stream(
            &bytes,
            "Design/BulkStream.dat",
            &crate::metastream::IndexedRecordOffsets::build(&bytes),
            &HashMap::from([(11, true)]),
            &AsBuiltJoints {
                types: crate::design::decode::meta::StreamTypes::from_iter([
                    (10, (JOINT_TYPE_GUID, 5)),
                    (20, (MOTION_TYPE_GUID, 3)),
                ]),
                ..AsBuiltJoints::default()
            },
        )
    };
    // Offsets from the lock byte: the first f64 at 5, the word at 13, and the
    // state at 41, after the entry and three empty slots.
    let limit = 1.0_f64.to_le_bytes();
    for (offset, stored, external) in [
        (0, &[0][..], &[][..]),
        (0, &[1][..], &[20][..]),
        (5, &limit[..], &[20][..]),
        (13, &[1][..], &[20][..]),
        (41, &[1][..], &[20][..]),
        (41, &[2][..], &[20][..]),
        (46, &[0][..], &[20][..]),
    ] {
        let decoded = decode(offset, stored);
        assert!(decoded.motions.is_empty() && decoded.unnamed.is_empty());
        assert!(decoded.ungrammatical.is_empty());
        assert_eq!(decoded.external, external, "{offset} {stored:?}");
    }
    let named = [super::SkippedMotion {
        stream: "f3d:Design/BulkStream.dat".to_owned(),
        record_index: 20,
    }];
    let loss = super::external_motion_loss(&named).expect("the record is named");
    assert_eq!(
        loss.code,
        crate::loss::F3dLossCode::AssemblyJointMotionRecordUnbound.kind()
    );
    assert!(super::external_motion_loss(&[]).is_none());
}

/// A locked entry is read only in a registered motion record.
#[test]
fn a_locked_entry_found_by_its_bytes_is_not_a_freedom() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, None);
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"328", 20);
    bytes.extend_from_slice(&[0; 13]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&LOCKED_FREEDOM_ENTRY_PREFIX);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    bytes.extend_from_slice(&2_u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 84]);
    header(&mut bytes, *b"350", 21);
    assert!(codes(&bytes, &HashMap::from([(11, true)])).is_empty());
}

#[test]
fn a_freedom_entry_reads_its_word_and_code_inside_its_record() {
    let mut bytes = Vec::new();
    joint(&mut bytes, 10, None);
    scope(&mut bytes, 11, 10);
    header(&mut bytes, *b"328", 20);
    bytes.extend_from_slice(&[0; 13]);
    reference(&mut bytes, 10);
    bytes.extend_from_slice(&[0; 9]);
    bytes.extend_from_slice(&FREEDOM_ENTRY_PREFIX);
    bytes.extend_from_slice(&3_u32.to_le_bytes());
    header(&mut bytes, *b"350", 21);
    assert!(codes(&bytes, &HashMap::from([(11, true)])).is_empty());
}
