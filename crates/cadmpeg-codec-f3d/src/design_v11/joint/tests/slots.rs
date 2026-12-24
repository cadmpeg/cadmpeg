// SPDX-License-Identifier: Apache-2.0
//! The motion and the limits that a joint states from the six freedom slots of
//! its joint record and its motion record.

use std::f64::consts::PI;
use std::io::{Cursor, Write};

use super::*;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::joint_motion::DesignJointActivation;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::ReferenceRun;
use crate::test_support::{indexed_header, lp_utf16, push_reference_u64};

const JOINT_TYPE: &str = "7F5A0426-1D2A-4DC4-9F06-58631F69D2F5";
const MOTION_TYPE: &str = "8C188F11-5D1B-4E1C-8E87-AF7214CA3C83";
const JOINT: u32 = 10;
const SCOPE: u32 = 11;
const MOTION: u32 = 20;
/// The freedom codes of each slot: the second is that of a ball joint.
const CODES: [&[u32]; 6] = [&[0, 3], &[1, 4], &[2, 5], &[6], &[7], &[8]];

/// One freedom, with values in radians or centimetres.
#[derive(Debug, Clone, Copy, Default)]
struct Freedom {
    code: u32,
    /// The minimum, the maximum and the rest of an enabled range.
    range: Option<[f64; 3]>,
    /// The two limit flags and the rest flag, where they are not those of
    /// `range`.
    flags: Option<[u8; 3]>,
    /// The expression that drives the freedom, and its value.
    driven: Option<(&'static str, f64)>,
}

fn free(code: u32) -> Freedom {
    Freedom {
        code,
        ..Freedom::default()
    }
}

/// The parent run with one parent, and an absent property block.
fn parents(out: &mut Vec<u8>, parent: u32) {
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&1_u32.to_le_bytes());
    push_reference_u64(out, u64::from(parent));
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.push(0);
}

/// The six slots, where `lane` writes the content of a filled slot.
fn slots(out: &mut Vec<u8>, freedoms: &[Freedom], lane: impl Fn(&mut Vec<u8>, Freedom)) {
    for codes in CODES {
        let freedom = freedoms
            .iter()
            .find(|freedom| codes.contains(&freedom.code));
        out.extend_from_slice(&u32::from(freedom.is_some()).to_le_bytes());
        if let Some(freedom) = freedom {
            lane(out, *freedom);
        }
    }
}

/// The version-5 joint record of `docs/formats/f3d.md`, "Joint freedoms".
fn joint_record(out: &mut Vec<u8>, freedoms: &[Freedom]) {
    indexed_header(out, *b"331", JOINT);
    parents(out, SCOPE);
    slots(out, freedoms, |out, freedom| {
        push_reference_u64(out, u64::from(JOINT));
        let enabled = u8::from(freedom.range.is_some());
        out.extend_from_slice(&freedom.flags.unwrap_or([enabled; 3]));
        out.extend_from_slice(&[0; 9]);
        let [minimum, maximum, rest] = freedom.range.unwrap_or_default();
        for value in [maximum, minimum, rest] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&freedom.code.to_le_bytes());
    });
}

/// The version-3 motion record of the same section, with one child reference
/// for each filled slot.
fn motion_record(out: &mut Vec<u8>, freedoms: &[Freedom]) {
    indexed_header(out, *b"368", MOTION);
    parents(out, JOINT);
    out.extend_from_slice(&u32::try_from(freedoms.len()).unwrap().to_le_bytes());
    for child in (30_u64..).take(freedoms.len()) {
        push_reference_u64(out, child);
    }
    out.extend_from_slice(&[0; 4]);
    slots(out, freedoms, |out, freedom| {
        out.push(0);
        let (expression, value) = freedom.driven.unwrap_or_default();
        lp_utf16(out, expression);
        let maximum = match freedom.range {
            Some([_, maximum, _]) if freedom.code < 6 => maximum,
            _ => PI,
        };
        out.extend_from_slice(&maximum.to_le_bytes());
        let word: u32 = if freedom.driven.is_some() { 2 } else { 3 };
        out.extend_from_slice(&word.to_le_bytes());
        out.extend_from_slice(&freedom.code.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
    });
}

fn record_type(offset: u64, guid: &str, version: u32, entity: u32) -> SegmentType {
    SegmentType::try_new(
        format!("f3d:FusionAssetName[Active]/Design1/MetaStream.dat:design-type#{offset}"),
        SegmentTypeData {
            byte_offset: offset,
            type_guid: guid.to_owned().try_into().unwrap(),
            type_guid_offset: offset,
            base_type_guid: BaseTypeGuid::Absent,
            version,
            version_offset: offset,
            module: "Fusion".into(),
            entities: ReferenceRun::unlocated(vec![u64::from(entity)]),
        },
    )
    .unwrap()
}

/// The motions that the records of one joint of `freedoms` state.
fn motions(freedoms: &[Freedom]) -> Vec<DesignJointMotion> {
    let mut bulk = Vec::new();
    joint_record(&mut bulk, freedoms);
    indexed_header(&mut bulk, *b"285", SCOPE);
    bulk.extend_from_slice(&[0; 10]);
    push_reference_u64(&mut bulk, u64::from(JOINT));
    motion_record(&mut bulk, freedoms);

    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    crate::test_support::manifest_fixture::write_synthetic_manifests(&mut zip, options);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", options)
        .unwrap();
    zip.write_all(&bulk).unwrap();
    let archive = zip.finish().unwrap().into_inner();

    let scopes = [DesignParameterScope::empty(
        &scope(SCOPE),
        DesignFeatureKind::Assemble,
        SCOPE,
    )];
    let types = [
        record_type(0, JOINT_TYPE, 5, JOINT),
        record_type(1, MOTION_TYPE, 3, MOTION),
    ];
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::decode::joint_motion::decode_joint_motions(scan, &scopes, &types)
    })
    .unwrap()
    .motions
}

/// The motion and the limits that the joint feature states, with the losses.
fn projected(freedoms: &[Freedom]) -> (JointMotion, Vec<AxisLimits>, Vec<LossNote>) {
    let motions = motions(freedoms);
    let [motion] = motions.as_slice() else {
        panic!("one motion: {motions:?}")
    };
    let (kind, _, losses) = projected_from(motion);
    let JointKind::Motion { motion, limits, .. } = kind else {
        panic!("a motion")
    };
    (motion, limits, losses)
}

/// The kind and the native options that the joint feature of `motion` states,
/// with the losses.
fn projected_from(motion: &DesignJointMotion) -> (JointKind, NativeOptions, Vec<LossNote>) {
    projected_within(motion, None)
}

/// [`projected_from`] for a joint whose scope stores `limits`.
fn projected_within(
    motion: &DesignJointMotion,
    limits: Option<ScopeLimits>,
) -> (JointKind, NativeOptions, Vec<LossNote>) {
    let origin = |name: &str| {
        connector(
            Operand::occurrence(occurrence(name), format!("{name}-origin"), Vec::new()),
            STORED,
        )
    };
    let fixed = JointForm::Fixed {
        angle: finite(0.0),
        offset: [finite(0.0); 3],
        limits,
    };
    let joint = joint("slots", SCOPE, fixed, [origin("a"), origin("b")]);
    let mut features = [unresolved("slots", &joint)];
    let losses = restate(
        &mut features,
        &[joint],
        &[(
            SCOPE,
            Source {
                motion: Some(motion),
                ..Source::default()
            },
        )],
    );
    let joint = the_joint(&features[0]);
    (joint.kind.clone(), joint.native_options.clone(), losses)
}

/// The motion and the limits of a joint that charges no loss.
fn stated(freedoms: &[Freedom]) -> (JointMotion, Vec<AxisLimits>) {
    let (motion, limits, losses) = projected(freedoms);
    assert!(losses.is_empty(), "{losses:?}");
    (motion, limits)
}

fn rotation(axis: FrameAxis, minimum: f64, maximum: f64, rest: f64) -> AxisLimits {
    let angle = |value| Some(Dimension::Literal(Angle::new(value).unwrap()));
    AxisLimits::Rotation {
        axis,
        limits: Some(Bounds {
            min: angle(minimum),
            max: angle(maximum),
        }),
        rest: angle(rest),
    }
}

/// `values` in millimetres.
fn translation(axis: FrameAxis, minimum: f64, maximum: f64, rest: f64) -> AxisLimits {
    let length = |value| Some(Dimension::Literal(Length::new(value).unwrap()));
    AxisLimits::Translation {
        axis,
        limits: Some(Bounds {
            min: length(minimum),
            max: length(maximum),
        }),
        rest: length(rest),
    }
}

/// A rotation about z from -0.5 to 1.25 radians, at rest at 0.25.
const LIMITED_ROTATION: Freedom = Freedom {
    code: 2,
    range: Some([-0.5, 1.25, 0.25]),
    flags: None,
    driven: None,
};

/// A translation from -2.5 to 7.5 mm, at rest at 5 mm.
fn limited_translation(code: u32) -> Freedom {
    Freedom {
        range: Some([-0.25, 0.75, 0.5]),
        ..free(code)
    }
}

#[test]
fn a_cylindrical_joint_with_two_ranges_states_both() {
    assert_eq!(
        stated(&[LIMITED_ROTATION, limited_translation(8)]),
        (
            JointMotion::Cylindrical { axis: FrameAxis::Z },
            vec![
                rotation(FrameAxis::Z, -0.5, 1.25, 0.25),
                translation(FrameAxis::Z, -2.5, 7.5, 5.0),
            ]
        )
    );
}

#[test]
fn a_pin_slot_joint_with_two_ranges_states_both() {
    assert_eq!(
        stated(&[LIMITED_ROTATION, limited_translation(6)]),
        (
            JointMotion::PinSlot {
                axis: FrameAxis::Z,
                slide: FrameAxis::X,
            },
            vec![
                rotation(FrameAxis::Z, -0.5, 1.25, 0.25),
                translation(FrameAxis::X, -2.5, 7.5, 5.0),
            ]
        )
    );
}

#[test]
fn a_planar_joint_keeps_its_kind_where_two_of_its_freedoms_are_driven() {
    let driven = |code, expression, value| Freedom {
        driven: Some((expression, value)),
        ..free(code)
    };
    let motions = motions(&[driven(2, "0.5 rad", 0.5), free(6), driven(7, "3 mm", 0.3)]);
    let [motion] = motions.as_slice() else {
        panic!("one motion: {motions:?}")
    };
    let expressions = motion
        .entry_words
        .iter()
        .map(|entry| entry.expression.as_ref().map(NonBlankString::as_str))
        .collect::<Vec<_>>();
    assert_eq!(expressions, [Some("0.5 rad"), None, Some("3 mm")]);
    let (kind, options, losses) = projected_from(motion);
    let JointKind::Motion { motion, limits, .. } = kind else {
        panic!("a motion")
    };
    assert_eq!(motion, JointMotion::Planar { axis: FrameAxis::Z });
    assert!(limits.is_empty());
    let option = |name| options.get(&codec_name(name).unwrap());
    assert_eq!(
        option("freedom_2_driven_value"),
        Some(&NativeOption::Angle(Dimension::Literal(
            Angle::new(0.5).unwrap()
        )))
    );
    assert_eq!(option("freedom_6_driven_value"), None);
    assert_eq!(
        option("freedom_7_driven_value"),
        Some(&NativeOption::Length(Dimension::Literal(
            Length::new(0.3 * MM_PER_CM).unwrap()
        )))
    );
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointDriveNative.kind()]
    );
}

#[test]
fn a_locked_joint_and_a_joint_without_its_light_bulb_state_it_and_charge_it() {
    let flag = |value| Located { value, offset: 0 };
    let mut motions = motions(&[free(2)]);
    let [motion] = motions.as_mut_slice() else {
        panic!("one motion")
    };
    // The feature states the suppression itself.
    for (suppressed, locked, light_bulb) in [
        (false, Some(false), true),
        (true, Some(false), true),
        (false, None, true),
        (false, Some(true), true),
        (false, Some(false), false),
        (false, None, false),
        (true, Some(true), false),
    ] {
        motion.activation = Some(DesignJointActivation {
            locked: locked.map(flag),
            suppressed: flag(suppressed),
            light_bulb: flag(light_bulb),
        });
        let (kind, options, losses) = projected_from(motion);
        let JointKind::Motion { motion: stated, .. } = kind else {
            panic!("a motion")
        };
        assert_eq!(stated, JointMotion::Revolute { axis: FrameAxis::Z });
        let locked = locked == Some(true);
        let option = |name| options.get(&codec_name(name).unwrap());
        let literal = |value| NativeOption::Bool(Dimension::Literal(value));
        assert_eq!(
            option("joint_locked"),
            locked.then(|| literal(true)).as_ref()
        );
        assert_eq!(
            option("joint_light_bulb"),
            (!light_bulb).then(|| literal(false)).as_ref()
        );
        let charged = if locked || !light_bulb {
            vec![F3dLossCode::AssemblyJointStateNative.kind()]
        } else {
            Vec::new()
        };
        assert_eq!(crate::test_support::loss_codes(&losses), charged);
    }
}

#[test]
fn an_as_built_joint_and_a_rigid_group_state_the_state_of_their_motion_record() {
    let flag = |value| Located { value, offset: 0 };
    for (group, locked, light_bulb) in [
        (false, None, true),
        (false, Some(true), true),
        (false, None, false),
        (true, None, true),
        (true, None, false),
    ] {
        let unlimited = locked.map(|_| lanes((0, 0), 0.0, 0.0, None));
        let codes: &[u32] = if locked.is_some() { &[2] } else { &[] };
        let mut motion = motion(SCOPE, codes, unlimited);
        motion.activation = Some(DesignJointActivation {
            locked: locked.map(flag),
            suppressed: flag(false),
            light_bulb: flag(light_bulb),
        });
        let pair = joint(
            "state",
            SCOPE,
            fixed(),
            [connector(on("a"), STORED), connector(on("b"), STORED)],
        );
        let mut features = [unresolved("state", &pair)];
        let losses = restate(
            &mut features,
            &[pair],
            &[(
                SCOPE,
                Source {
                    as_built: !group,
                    group,
                    motion: Some(&motion),
                    ..Source::default()
                },
            )],
        );
        let options = if group {
            &rigid_group(&features[0]).native_options
        } else {
            &the_joint(&features[0]).native_options
        };
        let option = |name| options.get(&codec_name(name).unwrap());
        let literal = |value| NativeOption::Bool(Dimension::Literal(value));
        assert_eq!(
            option("joint_locked"),
            locked.map(literal).as_ref(),
            "{group}"
        );
        assert_eq!(
            option("joint_light_bulb"),
            (!light_bulb).then(|| literal(false)).as_ref(),
            "{group}"
        );
        let mut charged = Vec::new();
        if locked.is_some() || !light_bulb {
            charged.push(F3dLossCode::AssemblyJointStateNative.kind());
        }
        // The light-bulb byte is that of a joint.
        if group && !light_bulb {
            charged.push(F3dLossCode::AssemblyRigidGroupLightBulbAssumed.kind());
        }
        assert_eq!(crate::test_support::loss_codes(&losses), charged);
    }
}

/// The maximum in the entry of the rotation and that of its lane differ; the
/// range is that of the lane.
#[test]
fn a_range_with_two_maxima_charges_that_the_joint_record_gives_it() {
    let mut motions = motions(&[LIMITED_ROTATION, limited_translation(8)]);
    let [motion] = motions.as_mut_slice() else {
        panic!("one motion")
    };
    assert_eq!(motion.entry_words[0].maximum, Some(1.25));
    assert!(projected_from(motion).2.is_empty());
    motion.entry_words[0].maximum = Some(1.0);
    let (kind, _, losses) = projected_from(motion);
    let JointKind::Motion { limits, .. } = kind else {
        panic!("a motion")
    };
    assert_eq!(limits[0], rotation(FrameAxis::Z, -0.5, 1.25, 0.25));
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointLimitsAssumed.kind()]
    );

    // The motion record of another occurrence stores the other maximum.
    let entry_words = motion.entry_words.clone();
    motion.entry_words[0].maximum = Some(1.25);
    motion.instances = vec![crate::records::feature::joint_motion::DesignJointInstance {
        motion_record_index: MOTION + 1,
        motion_byte_offset: 0,
        entry_words,
    }];
    assert_eq!(
        crate::test_support::loss_codes(&projected_from(motion).2),
        [F3dLossCode::AssemblyJointLimitsAssumed.kind()]
    );
}

/// The first motion record of a revolute joint agrees with the joint record,
/// and that of another occurrence does not.
#[test]
fn a_sole_rotation_charges_the_other_maximum_of_another_occurrence() {
    let mut motions = motions(&[LIMITED_ROTATION]);
    let [motion] = motions.as_mut_slice() else {
        panic!("one motion")
    };
    let mut instance = crate::records::feature::joint_motion::DesignJointInstance {
        motion_record_index: MOTION + 1,
        motion_byte_offset: 0,
        entry_words: motion.entry_words.clone(),
    };
    for (maximum, expected) in [
        (Some(1.25), None),
        (None, None),
        (Some(1.0), Some(F3dLossCode::AssemblyJointLimitsAssumed)),
    ] {
        instance.entry_words[0].maximum = maximum;
        motion.instances = vec![instance.clone()];
        let (kind, _, losses) = projected_from(motion);
        let JointKind::Motion { limits, .. } = kind else {
            panic!("a motion")
        };
        assert_eq!(limits, [rotation(FrameAxis::Z, -0.5, 1.25, 0.25)]);
        assert_eq!(
            crate::test_support::loss_codes(&losses),
            expected
                .into_iter()
                .map(F3dLossCode::kind)
                .collect::<Vec<_>>(),
            "{maximum:?}"
        );
    }
}

#[test]
fn a_joint_record_without_a_lane_charges_the_unread_range() {
    for (freedoms, keeps_limits, unread) in [
        (vec![free(2)], true, false),
        (vec![free(2)], false, true),
        (vec![free(2), free(8)], true, true),
        (vec![free(2), free(8)], false, true),
    ] {
        let mut motions = motions(&freedoms);
        let [motion] = motions.as_mut_slice() else {
            panic!("one motion")
        };
        motion.lanes.clear();
        if !keeps_limits {
            motion.limits = None;
        }
        let expected = unread.then(|| F3dLossCode::AssemblyJointLimitsUnread.kind());
        assert_eq!(
            crate::test_support::loss_codes(&projected_from(motion).2),
            expected.into_iter().collect::<Vec<_>>()
        );
    }
}

#[test]
fn a_range_from_the_scope_is_not_unread_without_a_lane() {
    let scope_limits = || {
        Some(ScopeLimits {
            kind: DesignAssemblyLimitKind::Angular,
            minimum: finite(-0.5),
            maximum: finite(1.25),
        })
    };
    // The scope gives the range of the rotation, and none of the slide or of
    // one of two freedoms.
    for (freedoms, stated) in [
        (vec![free(2)], true),
        (vec![free(8)], false),
        (vec![free(2), free(8)], false),
    ] {
        for lanes in [Vec::new(), vec![None; freedoms.len()]] {
            let mut motions = motions(&freedoms);
            let [motion] = motions.as_mut_slice() else {
                panic!("one motion")
            };
            motion.lanes = lanes;
            motion.limits = None;
            let (kind, _, losses) = projected_within(motion, scope_limits());
            let JointKind::Motion { limits, .. } = kind else {
                panic!("a motion")
            };
            let unread = F3dLossCode::AssemblyJointLimitsUnread.kind();
            assert_eq!(!limits.is_empty(), stated, "{freedoms:?}");
            assert_eq!(
                crate::test_support::loss_codes(&losses).contains(&unread),
                !stated,
                "{freedoms:?}"
            );
        }
    }
}

#[test]
fn a_joint_with_one_freedom_names_its_axis() {
    for (code, motion) in [
        (0, JointMotion::Revolute { axis: FrameAxis::X }),
        (1, JointMotion::Revolute { axis: FrameAxis::Y }),
        (2, JointMotion::Revolute { axis: FrameAxis::Z }),
        (6, JointMotion::Slider { axis: FrameAxis::X }),
        (7, JointMotion::Slider { axis: FrameAxis::Y }),
        (8, JointMotion::Slider { axis: FrameAxis::Z }),
    ] {
        assert_eq!(stated(&[free(code)]), (motion, Vec::new()), "code {code}");
    }
}

#[test]
fn a_refused_rest_keeps_the_kind_and_the_range_of_a_slider() {
    let slider = limited_translation(8);
    let AxisLimits::Translation { limits, .. } = translation(FrameAxis::Z, -2.5, 7.5, 0.0) else {
        panic!("a translation")
    };
    for refused in [
        Freedom {
            flags: Some([1, 1, 2]),
            ..slider
        },
        Freedom {
            range: Some([-0.25, 0.75, f64::NAN]),
            ..slider
        },
    ] {
        let [motion]: [_; 1] = motions(&[refused]).try_into().unwrap();
        assert!(motion.limits.unwrap().rest_malformed);
        assert_eq!(
            stated(&[refused]),
            (
                JointMotion::Slider { axis: FrameAxis::Z },
                vec![AxisLimits::Translation {
                    axis: FrameAxis::Z,
                    limits: limits.clone(),
                    rest: None,
                }]
            )
        );
    }
}

#[test]
fn a_refused_lane_keeps_the_kind_and_the_other_range() {
    let refused = Freedom {
        flags: Some([2, 1, 0]),
        ..limited_translation(8)
    };
    let (motion, limits, losses) = projected(&[LIMITED_ROTATION, refused]);
    assert_eq!(motion, JointMotion::Cylindrical { axis: FrameAxis::Z });
    assert_eq!(limits, [rotation(FrameAxis::Z, -0.5, 1.25, 0.25)]);
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointLimitsUnread.kind()]
    );
}

#[test]
fn a_ball_joint_with_ranges_charges_that_they_stay_native() {
    let ball = |range| {
        [3, 4, 5].map(|code| Freedom {
            range,
            ..free(code)
        })
    };
    let (motion, limits, losses) = projected(&ball(Some([-0.5, 0.5, 0.0])));
    assert_eq!(motion, JointMotion::Ball);
    assert!(limits.is_empty());
    assert_eq!(
        crate::test_support::loss_codes(&losses),
        [F3dLossCode::AssemblyJointAngularLimitsNative.kind()]
    );
    assert_eq!(stated(&ball(None)), (JointMotion::Ball, Vec::new()));
}

/// The scope after the joint record binds the motion, and a slide along x
/// turns the connector frames so that x becomes z.
#[test]
fn a_slide_along_x_binds_to_its_scope_and_turns_its_connector_frames() {
    use crate::records::feature::assembly::{
        DesignAssemblyAlignment, DesignAssemblyAlignmentForm, DesignAssemblyAxialOperandTarget,
        DesignAssemblyOperandFrame, DesignAssemblyOperandQualifier,
    };
    use crate::records::feature::scope::DesignScopePayload;
    use crate::records::sketch_placement::SketchPlacementMatrix;

    let matrix = SketchPlacementMatrix::try_from([
        [1.0, 0.0, 0.0, 1.0],
        [0.0, 1.0, 0.0, 2.0],
        [0.0, 0.0, 1.0, 3.0],
        [0.0, 0.0, 0.0, 1.0],
    ])
    .unwrap();
    let mut scopes = Vec::new();
    for index in [1, 2] {
        let mut origin =
            DesignParameterScope::empty(&scope(index), DesignFeatureKind::JointOrigin, index);
        origin.with_joint_origin_transform(matrix);
        scopes.push(origin);
    }
    let mut assemble =
        DesignParameterScope::empty(&scope(SCOPE), DesignFeatureKind::Assemble, SCOPE);
    assemble
        .try_edit(|draft| {
            let form = DesignAssemblyAlignmentForm::qualified(
                [1, 2].map(|index| DesignAssemblyOperandFrame {
                    reference_record_index: index,
                    reference_offset: 0,
                    transform: matrix,
                    transform_offset: 0,
                }),
                [1, 2].map(
                    |scope_record_index| DesignAssemblyOperandQualifier::AxialTarget {
                        target: DesignAssemblyAxialOperandTarget::DocumentRootJointOrigin {
                            scope_record_index,
                        },
                    },
                ),
            );
            draft.payload = DesignScopePayload::Assemble(Some(
                DesignAssemblyAlignment::try_new(0.0, [0.0; 3], Vec::new(), Some(form)).unwrap(),
            ));
        })
        .unwrap();
    scopes.push(assemble);
    let projection = crate::design::assembly::project_assembly_joints(
        &scopes,
        &[],
        &crate::design::components::ComponentInserts::default(),
        &motions(&[free(6)]),
    );
    let [joint] = projection.joints.as_slice() else {
        panic!("one joint: {:?}", projection.joints)
    };
    assert!(
        matches!(joint.form, JointForm::Slider { .. }),
        "{:?}",
        joint.form
    );
    let turned = frame([
        [0.0, 0.0, 1.0, 10.0],
        [1.0, 0.0, 0.0, 20.0],
        [0.0, 1.0, 0.0, 30.0],
    ]);
    for connector in &joint.connectors {
        assert_eq!(connector.frame, turned);
    }
}
