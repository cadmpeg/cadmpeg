// SPDX-License-Identifier: Apache-2.0
//! Joint motion activation offsets and freedom columns.

use crate::records::feature::joint_motion::{
    DesignJointActivation, DesignJointFreedomWord, DesignJointInstance, DesignJointMotion,
};
use crate::records::identity::Located;
use crate::validate::assembly::{joint_activation_offsets_hold, joint_freedom_columns_hold};

/// A revolute motion whose freedom code sits at 1021: its lock byte is at
/// 1004, its entry ends at 1025, and its suffix starts `suppressed` bytes in.
fn motion(locked: u64, suppressed: u64, light_bulb: u64) -> DesignJointMotion {
    let flag = |value, offset| Located { value, offset };
    DesignJointMotion {
        id: "f3d:Design/BulkStream.dat:design-joint-motion#20".into(),
        activation: Some(DesignJointActivation {
            locked: Some(flag(false, locked)),
            suppressed: flag(false, suppressed),
            light_bulb: flag(true, light_bulb),
        }),
        joint_record_index: 10,
        joint_byte_offset: 0,
        motion_record_index: 20,
        motion_byte_offset: 950,
        freedoms: vec![Located {
            value: 2,
            offset: 1021,
        }],
        entry_words: Vec::new(),
        lanes: Vec::new(),
        lanes_malformed: false,
        instances: Vec::new(),
        limits: None,
    }
}

#[test]
fn joint_activation_bytes_keep_their_record_layout() {
    assert!(joint_activation_offsets_hold(&motion(1004, 1045, 1050)));
    assert!(joint_activation_offsets_hold(&motion(1004, 1025, 1030)));
    let mut unstated = motion(0, 0, 0);
    unstated.activation = None;
    assert!(joint_activation_offsets_hold(&unstated));

    assert!(!joint_activation_offsets_hold(&motion(1005, 1045, 1050)));
    assert!(!joint_activation_offsets_hold(&motion(1004, 1045, 1049)));
    assert!(!joint_activation_offsets_hold(&motion(1004, 1024, 1029)));
    // A version-2 record stores its state before the slots.
    assert!(joint_activation_offsets_hold(&motion(1004, 991, 990)));
    assert!(!joint_activation_offsets_hold(&motion(1004, 990, 991)));
    assert!(!joint_activation_offsets_hold(&motion(1004, 999, 998)));
    assert!(!joint_activation_offsets_hold(&motion(1004, 1046, 1045)));
    let mut without_entries = motion(1004, 1045, 1050);
    without_entries.freedoms.clear();
    assert!(!joint_activation_offsets_hold(&without_entries));
    // A rigid joint stores no entry and no lock.
    let mut rigid = without_entries;
    rigid.activation = rigid.activation.map(|activation| DesignJointActivation {
        locked: None,
        ..activation
    });
    assert!(joint_activation_offsets_hold(&rigid));
    // The expression of a driven entry moves its code on.
    let mut driven = motion(1004, 1045, 1050);
    driven.freedoms[0].offset = 1035;
    assert!(joint_activation_offsets_hold(&driven));
    let entries = |count: u64| {
        let mut entries = motion(1004, 1000 + 25 * count + 25, 1000 + 25 * count + 30);
        entries.freedoms = (0..count)
            .map(|n| Located {
                value: 2,
                offset: 1021 + 25 * n,
            })
            .collect();
        entries
    };
    assert!(joint_activation_offsets_hold(&entries(3)));
    assert!(!joint_activation_offsets_hold(&entries(4)));
}

#[test]
fn a_joint_motion_holds_one_word_and_one_lane_for_each_freedom_or_none() {
    let word = |value| DesignJointFreedomWord {
        word: 2,
        maximum: None,
        value: Some(value),
        expression: None,
    };
    let instance = |record, entry_words| DesignJointInstance {
        motion_record_index: record,
        motion_byte_offset: 1200,
        entry_words,
    };
    let holds = |change: &dyn Fn(&mut DesignJointMotion)| {
        let mut motion = motion(1004, 1045, 1050);
        change(&mut motion);
        joint_freedom_columns_hold(&motion)
    };
    assert!(holds(&|_| {}));
    assert!(holds(&|motion| motion.lanes = vec![None]));
    assert!(!holds(&|motion| motion.lanes = vec![None, None]));
    assert!(holds(&|motion| motion.entry_words = vec![word(0.5)]));
    assert!(!holds(&|motion| motion.entry_words = vec![word(0.5); 2]));

    assert!(holds(&|motion| {
        motion.entry_words = vec![word(0.5)];
        motion.instances = vec![instance(21, vec![word(0.25)]), instance(22, Vec::new())];
    }));
    assert!(!holds(
        &|motion| motion.instances = vec![instance(21, vec![word(0.25); 2])]
    ));
    assert!(!holds(
        &|motion| motion.instances = vec![instance(20, vec![word(0.25)])]
    ));
    assert!(!holds(
        &|motion| motion.instances = vec![instance(21, Vec::new())]
    ));
}
