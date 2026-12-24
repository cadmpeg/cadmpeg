// SPDX-License-Identifier: Apache-2.0
use super::{registered_motion, RegisteredMotion};
use crate::design::decode::joint_motion::{JOINT_TYPE_GUID, OCCURRENCE_TYPE_GUID};

const JOINT: u32 = 10;
const OCCURRENCE: u32 = 12;

fn ascii(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(&u32::try_from(text.len()).unwrap().to_le_bytes());
    out.extend_from_slice(text.as_bytes());
}

fn reference(out: &mut Vec<u8>, target: u32) {
    out.push(1);
    out.extend_from_slice(&u64::from(target).to_le_bytes());
    out.extend_from_slice(&[0, 0]);
}

/// One freedom entry with its slot count.
fn entry(out: &mut Vec<u8>, expression: &str, maximum: f64, word: u32, code: u32, value: f64) {
    out.extend_from_slice(&1u32.to_le_bytes());
    out.push(0);
    let units = expression.encode_utf16().collect::<Vec<_>>();
    out.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out.extend_from_slice(&maximum.to_le_bytes());
    out.extend_from_slice(&word.to_le_bytes());
    out.extend_from_slice(&code.to_le_bytes());
    out.extend_from_slice(&value.to_le_bytes());
}

/// A motion record whose parents are an occurrence, named by a reference with
/// a context token, and the joint; then a property whose value is a
/// reference, two child references, and the slots that `slots` writes.
fn record(version: u32, slots: impl Fn(&mut Vec<u8>)) -> Vec<u8> {
    let mut out = Vec::new();
    ascii(&mut out, "300");
    out.extend_from_slice(&20u64.to_le_bytes());
    ascii(&mut out, "");
    out.push(1);
    out.extend_from_slice(&2u32.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&u64::from(OCCURRENCE).to_le_bytes());
    out.push(1);
    out.extend_from_slice(&[7; 8]);
    out.push(0);
    ascii(&mut out, OCCURRENCE_TYPE_GUID);
    out.push(0);
    out.extend_from_slice(&4u32.to_le_bytes());
    reference(&mut out, JOINT);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.push(1);
    out.extend_from_slice(&1u32.to_le_bytes());
    ascii(&mut out, "Action");
    ascii(&mut out, "StrongRefMetaType");
    reference(&mut out, 30);
    if version == 2 {
        out.extend_from_slice(&1u32.to_le_bytes());
    }
    out.extend_from_slice(&2u32.to_le_bytes());
    reference(&mut out, 31);
    reference(&mut out, 32);
    out.extend_from_slice(if version == 2 {
        &[1, 0, 0, 0, 0, 0]
    } else {
        &[0; 4]
    });
    slots(&mut out);
    out.extend_from_slice(&[0, 7, 0, 0, 0, 1]);
    out
}

fn read(bytes: &[u8], version: u32) -> Option<RegisteredMotion> {
    registered_motion(
        bytes,
        0,
        bytes.len(),
        version,
        |target| match u32::try_from(target).ok()? {
            JOINT => Some(JOINT_TYPE_GUID),
            OCCURRENCE => Some(OCCURRENCE_TYPE_GUID),
            _ => None,
        },
    )
}

/// A rotation about z limited to one radian and a slide along x driven to
/// `6 mm`.
fn limited_and_driven(out: &mut Vec<u8>) {
    out.extend_from_slice(&[0; 8]);
    entry(out, "", 1.0, 3, 2, 0.0);
    entry(out, "6 mm", std::f64::consts::PI, 2, 6, 0.6);
    out.extend_from_slice(&[0; 8]);
}

#[test]
fn a_limited_rotation_and_a_driven_slide_are_both_read() {
    for version in [2, 3] {
        let motion = read(&record(version, limited_and_driven), version).expect("a motion record");
        assert_eq!(motion.joint, Some(JOINT));
        let [rotation, slide] = motion.entries.as_slice() else {
            panic!("two entries: {:?}", motion.entries)
        };
        assert_eq!(rotation.code.value, 2);
        assert_eq!(rotation.word.maximum, Some(1.0));
        assert_eq!(rotation.word.value, None);
        assert_eq!(slide.code.value, 6);
        assert_eq!(slide.word.maximum, None);
        assert_eq!((slide.word.word, slide.word.value), (2, Some(0.6)));
        let expression = |entry: &crate::design::decode::joint_motion::FreedomEntry| {
            entry
                .word
                .expression
                .as_ref()
                .map(|text| text.as_str().to_owned())
        };
        assert_eq!(expression(rotation), None);
        assert_eq!(expression(slide).as_deref(), Some("6 mm"));
        assert!(!rotation.locked.value && !slide.locked.value);
    }
}

#[test]
fn a_code_outside_its_slot_is_no_motion_record() {
    let bytes = record(3, |out| {
        out.extend_from_slice(&[0; 8]);
        entry(out, "", std::f64::consts::PI, 3, 8, 0.0);
        out.extend_from_slice(&[0; 12]);
    });
    assert!(read(&bytes, 3).is_none());
}

#[test]
fn a_truncated_slot_run_is_no_motion_record() {
    let bytes = record(3, limited_and_driven);
    assert!(read(&bytes[..bytes.len() - 7], 3).is_none());
}

/// The bytes after the slots: suppression, the u32 ordinal, light bulb.
fn state(bytes: &mut [u8], suppressed: u8, ordinal: u32, light_bulb: u8) {
    let at = bytes.len() - 6;
    bytes[at] = suppressed;
    bytes[at + 1..at + 5].copy_from_slice(&ordinal.to_le_bytes());
    bytes[at + 5] = light_bulb;
}

#[test]
fn the_state_after_the_slots_does_not_depend_on_the_joint_ordinal() {
    let revolute = |out: &mut Vec<u8>| {
        out.extend_from_slice(&[0; 8]);
        entry(out, "", std::f64::consts::PI, 3, 2, 0.0);
        out.extend_from_slice(&[0; 12]);
    };
    for ordinal in [0, 1, 3, 7, 300] {
        let mut bytes = record(3, revolute);
        state(&mut bytes, 1, ordinal, 0);
        let stated = read(&bytes, 3).unwrap().activation.expect("a state");
        let suffix = u64::try_from(bytes.len() - 6).unwrap();
        assert_eq!(
            (stated.suppressed.value, stated.suppressed.offset),
            (true, suffix)
        );
        assert_eq!(
            (stated.light_bulb.value, stated.light_bulb.offset),
            (false, suffix + 5)
        );
        assert!(!stated.locked.expect("a lock byte").value);
    }
    let mut unread = record(3, revolute);
    state(&mut unread, 2, 1, 1);
    assert!(read(&unread, 3).unwrap().activation.is_none());
}

#[test]
fn a_version_two_record_stores_its_state_before_the_slots() {
    let runs: [fn(&mut Vec<u8>); 2] = [limited_and_driven, |out| out.extend_from_slice(&[0; 24])];
    for slots in runs {
        let mut run = Vec::new();
        slots(&mut run);
        let slots_len = run.len();
        for (light_bulb, suppressed) in [(1, 0), (0, 0), (1, 1), (0, 1)] {
            let mut bytes = record(2, slots);
            // Six bytes of the fixture follow the slots, and four zero bytes
            // stand between the state and the slots.
            let at = bytes.len() - 6 - slots_len - 6;
            bytes[at] = light_bulb;
            bytes[at + 1] = suppressed;
            let stated = read(&bytes, 2).unwrap().activation.expect("a state");
            let at = u64::try_from(at).unwrap();
            assert_eq!(
                (stated.light_bulb.value, stated.light_bulb.offset),
                (light_bulb == 1, at)
            );
            assert_eq!(
                (stated.suppressed.value, stated.suppressed.offset),
                (suppressed == 1, at + 1)
            );
        }
        for unread in [0, 1] {
            let mut bytes = record(2, slots);
            let at = bytes.len() - 6 - slots_len - 6 + unread;
            bytes[at] = 2;
            assert!(read(&bytes, 2).unwrap().activation.is_none());
        }
    }
}

#[test]
fn a_driven_and_a_rigid_joint_state_their_suppression() {
    let mut driven = record(3, limited_and_driven);
    state(&mut driven, 1, 2, 1);
    assert!(
        read(&driven, 3)
            .unwrap()
            .activation
            .expect("a state")
            .suppressed
            .value
    );
    let mut rigid = record(3, |out| out.extend_from_slice(&[0; 24]));
    state(&mut rigid, 1, 2, 1);
    let motion = read(&rigid, 3).unwrap();
    assert!(motion.entries.is_empty());
    let stated = motion.activation.expect("a state");
    assert!(stated.suppressed.value && stated.locked.is_none());
}

#[test]
fn a_locked_joint_keeps_its_freedoms() {
    let mut bytes = record(3, |out| {
        out.extend_from_slice(&[0; 8]);
        let start = out.len();
        entry(out, "", std::f64::consts::PI, 3, 2, 0.0);
        out[start + 4] = 1;
        out.extend_from_slice(&[0; 12]);
    });
    state(&mut bytes, 0, 2, 1);
    let motion = read(&bytes, 3).unwrap();
    assert_eq!(motion.entries.len(), 1);
    assert!(
        motion
            .activation
            .expect("a state")
            .locked
            .expect("a lock byte")
            .value
    );
}
