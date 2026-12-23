// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::test_support::{lp_utf16, push_marked_reference, translation};

const KEY: &str = "eeeeeeee-0000-4000-8000-00000000000e";
/// Arbitrary offset of the bytes after the owned-scope reference.
const AT: usize = 40;

fn owner(body_count: usize) -> TimelineBodyOwner {
    TimelineBodyOwner {
        record: 50,
        body_count,
        reference_offset: 30,
        paired: true,
        pastes: true,
        keeps_sources: false,
        after_key: None,
        moves: None,
    }
}

fn locator(bytes: &mut Vec<u8>, path: &[u32]) {
    bytes.push(3);
    bytes.extend(u32::try_from(path.len()).unwrap().to_le_bytes());
    for step in path {
        bytes.extend(step.to_le_bytes());
    }
    // A reference to record 2 of segment 1, which is another segment.
    bytes.push(1);
    bytes.extend(2_u64.to_le_bytes());
    bytes.extend([0, 1]);
    bytes.extend(1_u32.to_le_bytes());
    push_marked_reference(bytes, 3);
}

/// The bytes of an object that moves `bodies`, each with its transform, with
/// `removals` removal scopes and the removal key `key`.
fn object(bodies: &[(u32, Option<[[f64; 4]; 4]>)], removals: u32, key: &str) -> Vec<u8> {
    let mut bytes = vec![0; AT + 12];
    bytes.extend(u32::try_from(bodies.len()).unwrap().to_le_bytes());
    for (source, transform) in bodies {
        bytes.extend([0; 4]);
        locator(&mut bytes, &[1]);
        push_marked_reference(&mut bytes, *source);
        bytes.extend([0; 4]);
        locator(&mut bytes, &[]);
        bytes.push(u8::from(transform.is_none()));
        for value in transform.iter().flatten().flatten() {
            bytes.extend(value.to_le_bytes());
        }
    }
    bytes.extend(removals.to_le_bytes());
    for removal in 0..removals {
        push_marked_reference(&mut bytes, 90 + removal);
    }
    bytes.extend(1_u32.to_le_bytes());
    push_marked_reference(&mut bytes, 80);
    bytes.extend([0; 24]);
    lp_utf16(&mut bytes, key);
    bytes
}

#[test]
fn a_moved_body_has_its_source_and_the_map_between_the_component_frames() {
    let map = translation(0.0, -4.0, 0.0);
    let bytes = object(&[(380, Some(map)), (381, None)], 2, KEY);
    let moved = read(&bytes, owner(2), (AT, bytes.len())).expect("two moved bodies");
    let [first, second] = moved.as_slice() else {
        panic!("two moved bodies: {moved:?}")
    };
    assert_eq!((first.source.value, second.source.value), (380, 381));
    let offset = usize::try_from(first.source.offset).unwrap();
    assert_eq!(bytes[offset..offset + 4], 380_u32.to_le_bytes());
    let stored = first.transform.expect("a matrix");
    assert_eq!(stored.value.rows(), map);
    let offset = usize::try_from(stored.offset).unwrap();
    assert_eq!(bytes[offset..offset + 8], 1_f64.to_le_bytes());
    assert_eq!(second.transform, None);
}

#[test]
fn an_object_outside_the_grammar_states_no_moved_body() {
    let bodies = [(380, None)];
    let good = object(&bodies, 1, KEY);
    let span = |bytes: &[u8]| (AT, bytes.len());
    assert!(read(&good, owner(1), span(&good)).is_some());
    // Another body count, another removal count, and the null removal key.
    assert_eq!(read(&good, owner(2), span(&good)), None);
    let unremoved = object(&bodies, 0, KEY);
    assert_eq!(read(&unremoved, owner(1), span(&unremoved)), None);
    let kept = object(&bodies, 1, NULL_GUID);
    assert_eq!(read(&kept, owner(1), span(&kept)), None);
    // The key ends after the frame of the object.
    assert_eq!(read(&good, owner(1), (AT, good.len() - 1)), None);
    // A nonzero byte before the count, and another locator marker.
    for (at, value) in [(AT + 5, 1), (AT + 20, 2)] {
        let mut changed = good.clone();
        changed[at] = value;
        assert_eq!(read(&changed, owner(1), span(&changed)), None, "{at}");
    }
}
