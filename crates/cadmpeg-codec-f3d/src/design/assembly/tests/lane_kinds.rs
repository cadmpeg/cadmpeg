// SPDX-License-Identifier: Apache-2.0

/// Joint-record lanes confirm a cylindrical or ball joint only when no
/// lane is limited: limits are read for single-lane joints only, and a
/// motion record, which has no lanes, does not confirm either kind.
#[test]
fn lane_kinds_need_lanes_without_limits() {
    use crate::records::feature::joint_motion::{DesignJointLimitLanes, DesignJointMotion};
    let motion = |codes: &[u32], lanes: &[bool], flags: u8| DesignJointMotion {
        id: "f3d:Design/BulkStream.dat:design-joint-motion#800".into(),
        joint_record_index: 9,
        joint_byte_offset: 800,
        motion_record_index: 9,
        motion_byte_offset: 800,
        freedoms: codes
            .iter()
            .map(|code| crate::records::identity::Located {
                value: *code,
                offset: 850,
            })
            .collect(),
        entry_words: Vec::new(),
        lanes: lanes
            .iter()
            .map(|limited| {
                Some(DesignJointLimitLanes {
                    flags_offset: 811,
                    first_flag: u8::from(*limited),
                    second_flag: u8::from(*limited),
                    maximum: 0.5,
                    minimum: -0.25,
                    values_offset: 823,
                    rest: None,
                    rest_malformed: false,
                })
            })
            .collect(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: Some(DesignJointLimitLanes {
            flags_offset: 811,
            first_flag: flags,
            second_flag: flags,
            maximum: 0.5,
            minimum: -0.25,
            values_offset: 823,
            rest: None,
            rest_malformed: false,
        }),
        activation: None,
    };
    let kind = |codes: &[u32], lanes: &[bool], flags: u8| {
        crate::design::assembly::joint_motion_kind(&motion(codes, lanes, flags))
    };
    assert!(matches!(
        kind(&[2, 8], &[false, false], 0),
        Ok(crate::design::assembly::JointMotionKind::Cylindrical)
    ));
    // A limited first lane of a cylindrical joint, as well as a limited
    // second one, is not projected.
    assert!(kind(&[2, 8], &[true, false], 1).is_err());
    assert!(kind(&[2, 8], &[false, true], 0).is_err());
    assert!(kind(&[2, 8], &[], 0).is_err());
    assert!(matches!(
        kind(&[3, 4, 5], &[false; 3], 0),
        Ok(crate::design::assembly::JointMotionKind::Ball)
    ));
    assert!(kind(&[3, 4, 5], &[true, false, false], 1).is_err());
    assert!(kind(&[3, 4, 5], &[], 0).is_err());
    // A lane states the code that a motion record states, so one lane of
    // code `6` is a slider along the joint's local x axis.
    assert!(matches!(
        kind(&[6], &[false], 0),
        Ok(crate::design::assembly::JointMotionKind::Slider { turn_x_to_z: true })
    ));
}
