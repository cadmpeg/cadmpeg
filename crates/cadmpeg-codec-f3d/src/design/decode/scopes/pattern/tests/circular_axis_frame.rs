// SPDX-License-Identifier: Apache-2.0
//! Circular-pattern axis frames and the circular-pattern payload.

use super::rectangular_pattern_direction_frame;
use crate::test_support::push_marked_reference;

fn with_record_length(
    mut axis: cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternAxis,
    length: u32,
) -> cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternAxis {
    let cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternAxis::Inline {
        record_length,
        ..
    } = &mut axis
    else {
        panic!("inline axis expected")
    };
    *record_length = Some(length);
    axis
}

/// `bytes` with a type GUID in each of the references at `references`.
fn typed_references(mut bytes: Vec<u8>, mut references: Vec<usize>) -> Vec<u8> {
    let mut type_guid = 36_u32.to_le_bytes().to_vec();
    type_guid.extend_from_slice(b"5A1BF548-241F-46FD-9FB5-E4B05126EB9D");
    references.sort_unstable();
    for at in references.into_iter().rev() {
        assert_eq!(bytes[at], 1, "reference at {at}");
        bytes.splice(at + 9..at + 9, type_guid.iter().copied());
    }
    bytes
}

#[test]
fn a_typed_linked_solved_axis_record_states_the_axis_of_its_plain_form() {
    let mut plain = rectangular_pattern_direction_frame(8, [0.0, -2.0, 0.0]);
    plain.drain(93..117);
    plain.remove(170);
    let read = |bytes: &[u8], paired_at| {
        super::super::exact_circular_pattern_axis(bytes, 0, paired_at, 20, 23, 10)
    };
    for entity_kind in [7_u32, 11] {
        plain[89..93].copy_from_slice(&entity_kind.to_le_bytes());
        let expected = read(&plain, 195).expect("plain solved axis");
        let mut linked = plain.clone();
        let mut links = Vec::new();
        push_marked_reference(&mut links, 60);
        push_marked_reference(&mut links, 70);
        linked.splice(108..110, links);
        let typed = typed_references(linked.clone(), vec![97, 108, 119, 134, 179, 192, 204]);
        assert_eq!(read(&typed, 495), Some(with_record_length(expected, 495)));
        assert!(read(&typed, 395).is_none());
        assert!(read(&linked, 495).is_none());
        // Each reference, the counts, and the zero runs.
        for offset in [
            93, 97, 148, 157, 199, 208, 250, 254, 305, 313, 323, 339, 390, 392, 443, 444,
        ] {
            let mut broken = typed.clone();
            broken[offset] ^= 1;
            assert!(read(&broken, 495).is_none(), "offset {offset}");
        }
        // The first link in the plain spelling, with zero bytes in place of its
        // type.
        let mut mixed = typed_references(linked, vec![97, 119, 134, 179, 192, 204]);
        mixed.splice(159..159, [0; 40]);
        assert!(read(&mixed, 495).is_none());
    }
}
