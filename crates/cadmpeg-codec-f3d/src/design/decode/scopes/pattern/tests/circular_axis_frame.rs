// SPDX-License-Identifier: Apache-2.0
//! Circular-pattern axis frames and the circular-pattern payload.

use super::{rectangular_pattern_direction_frame, spacing_direction_frame};
use crate::design::decode::scopes::pattern::select_circular_pattern_axis;
use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::indexed_header;
use crate::test_support::push_marked_reference;

#[test]
fn a_solved_axis_record_takes_precedence_over_an_extended_frame() {
    use crate::design::decode::scopes::pattern::CircularPatternAxisCandidate;
    use crate::records::feature::patterns::DesignCircularPatternAxis;

    let candidate = |axis_record_index| CircularPatternAxisCandidate {
        separator_flag_offset: None,
        axis: DesignCircularPatternAxis::Inline {
            origin: crate::test_support::reals([1.0, 2.0, 3.0]),
            origin_offset: 29,
            direction: cadmpeg_ir::units::UnitVector3::Z_AXIS,
            direction_offset: 53,
            entity_kind: None,
            record_length: None,
        },
        axis_record_index,
        selection_record_index: axis_record_index + 3,
    };
    let selected = |solved: Vec<u32>, extended: Vec<u32>| {
        let candidates = super::super::inline_axis_candidates(
            solved.into_iter().map(candidate).collect(),
            extended.into_iter().map(candidate).collect(),
        );
        select_circular_pattern_axis(&candidates).map(|index| candidates[index].axis_record_index)
    };
    assert_eq!(selected(vec![10], vec![20]), Some(10));
    assert_eq!(selected(vec![10], vec![20, 30]), Some(10));
    assert_eq!(selected(Vec::new(), vec![20]), Some(20));
    assert_eq!(selected(Vec::new(), vec![20, 30]), None);
    assert_eq!(selected(vec![10, 11], vec![20]), None);
    let extended = super::super::inline_axis_candidates(
        vec![candidate(20)],
        vec![candidate(30), candidate(40)],
    );
    assert_eq!(
        select_circular_pattern_axis(&extended).map(|index| extended[index].axis_record_index),
        Some(20)
    );
    let extended = super::super::inline_axis_candidates(
        vec![candidate(20), candidate(21)],
        vec![candidate(30)],
    );
    assert!(select_circular_pattern_axis(&extended).is_none());
}

#[test]
fn circular_pattern_axis_reads_the_spacing_direction_frame() {
    let bytes = spacing_direction_frame();
    let parse = |bytes: &[u8], paired_at: usize| {
        super::super::exact_extended_circular_pattern_axis(bytes, 0, paired_at, 20, 23, 10)
    };
    assert_eq!(
        parse(&bytes, 221),
        Some(
            crate::records::feature::patterns::DesignCircularPatternAxis::Inline {
                origin: crate::test_support::reals([-2.0, 1.0, 0.5]),
                origin_offset: 25,
                direction: cadmpeg_ir::units::UnitVector3::normalized(
                    cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
                direction_offset: 49,
                entity_kind: Some(7),
                record_length: Some(221),
            }
        )
    );
    let mut face_kind = bytes.clone();
    face_kind[21..25].copy_from_slice(&16u32.to_le_bytes());
    face_kind[49..73].fill(0);
    face_kind[57..65].copy_from_slice(&1.0f64.to_le_bytes());
    assert!(
        super::super::exact_rectangular_pattern_direction(&face_kind, 0, 221, 20, 23, 10).is_some()
    );
    assert!(parse(&face_kind, 221).is_none());
    let extent = rectangular_pattern_direction_frame(8, [0.0, 2.0, 0.0]);
    assert!(parse(&extent, 220).is_none());
}

/// Entity kind 6 is a face, 9 a circular edge, and 11 a sketch circle or arc.
#[test]
fn a_face_or_a_circular_curve_states_the_axis_of_the_spacing_frame() {
    use crate::records::feature::patterns::DesignCircularPatternAxis;
    let mut bytes = spacing_direction_frame();
    let parse = |bytes: &[u8]| {
        super::super::exact_extended_circular_pattern_axis(bytes, 0, 221, 20, 23, 10)
    };
    let Some(DesignCircularPatternAxis::Inline {
        origin,
        origin_offset,
        direction,
        direction_offset,
        ..
    }) = parse(&bytes)
    else {
        panic!("inline axis expected")
    };
    for (kind, admitted) in [(6, true), (9, true), (11, true), (5, false), (12, false)] {
        bytes[89] = kind;
        assert_eq!(
            parse(&bytes),
            admitted.then_some(DesignCircularPatternAxis::Inline {
                origin,
                origin_offset,
                direction,
                direction_offset,
                entity_kind: Some(u32::from(kind)),
                record_length: Some(221),
            })
        );
        assert!(
            super::super::exact_rectangular_pattern_direction(&bytes, 0, 221, 20, 23, 10).is_none()
        );
    }
    bytes[89] = 9;
    bytes[93] = 1;
    assert!(parse(&bytes).is_none());
}

#[test]
fn circular_axis_control_seven_reads_the_unpadded_direction_frame() {
    let mut bytes = rectangular_pattern_direction_frame(8, [0.0, 2.0, 0.0]);
    bytes[89..93].copy_from_slice(&7u32.to_le_bytes());
    let parse = |bytes: &[u8]| {
        super::super::exact_extended_circular_pattern_axis(bytes, 0, 220, 20, 23, 10)
    };
    assert_eq!(
        parse(&bytes),
        Some(
            crate::records::feature::patterns::DesignCircularPatternAxis::Inline {
                origin: crate::test_support::reals([-2.0, 1.0, 0.5]),
                origin_offset: 25,
                direction: cadmpeg_ir::units::UnitVector3::Y_AXIS,
                direction_offset: 49,
                entity_kind: Some(7),
                record_length: Some(220),
            }
        )
    );
    assert!(
        super::super::exact_rectangular_pattern_direction(&bytes, 0, 220, 20, 23, 10).is_none()
    );
    let mut wrong_scope = bytes.clone();
    wrong_scope[210..214].copy_from_slice(&11u32.to_le_bytes());
    assert!(parse(&wrong_scope).is_none());
    let mut zero_axis = bytes.clone();
    zero_axis[49..73].fill(0);
    assert!(parse(&zero_axis).is_none());
    bytes[89..93].copy_from_slice(&10u32.to_le_bytes());
    assert!(parse(&bytes).is_none());
}

/// The pattern scope that the payload fixtures name.
fn payload_scope() -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:parameter-scope#10",
        crate::records::feature::scope::DesignFeatureKind::CPattern,
        10,
    );
    scope
        .try_edit(|draft| {
            draft.reference_members =
                crate::records::identity::ReferenceRun::unlocated(vec![100, 20, 23]);
            draft.layout_fixture_references();
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

/// A circular-pattern payload of a pattern with three instances: the
/// symmetric byte, `references` marked references, two entries, and three
/// instance references.
fn circular_payload(symmetric: u8, references: u32) -> Vec<u8> {
    circular_payload_with_keys(symmetric, references, &[])
}

/// `circular_payload` whose suffix stores the count of `keys` and `keys`.
fn circular_payload_with_keys(symmetric: u8, references: u32, keys: &[u32]) -> Vec<u8> {
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"355", 77);
    bytes.extend_from_slice(&[0; 10]);
    bytes.push(symmetric);
    push_marked_reference(&mut bytes, 52);
    push_marked_reference(&mut bytes, 20);
    assert_eq!(bytes.len(), 44);
    bytes.extend_from_slice(&references.to_le_bytes());
    for index in 0..references {
        push_marked_reference(&mut bytes, 300 + index);
    }
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    for (key, identity) in [(2u64, 0x130u64), (3, 0x131)] {
        bytes.extend_from_slice(&key.to_le_bytes());
        bytes.extend_from_slice(&identity.to_le_bytes());
    }
    bytes.extend_from_slice(&3u32.to_le_bytes());
    for index in 200..203 {
        push_marked_reference(&mut bytes, index);
    }
    for index in [50, 10, 100] {
        push_marked_reference(&mut bytes, index);
    }
    bytes.extend_from_slice(&u32::try_from(keys.len()).unwrap().to_le_bytes());
    for key in keys {
        bytes.extend_from_slice(&key.to_le_bytes());
    }
    indexed_header(&mut bytes, *b"307", 99);
    bytes
}

/// `circular_payload_with_keys` without references, whose distribution block
/// has neither the zero run nor the sentinel.
fn older_circular_payload(symmetric: u8, keys: &[u32]) -> Vec<u8> {
    let mut bytes = circular_payload_with_keys(symmetric, 0, keys);
    bytes.drain(64..68);
    bytes.drain(48..56);
    bytes
}

#[test]
fn circular_pattern_payload_reads_the_older_distribution_block() {
    let scope = payload_scope();
    let parse = |bytes: &[u8], count: u32| {
        super::super::exact_circular_pattern_symmetric(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            &scope,
            [50, 52, 20],
            count,
        )
        .map(|(symmetric, suppressed)| (symmetric.value, suppressed.value))
    };
    assert_eq!(
        parse(&older_circular_payload(0, &[]), 3),
        Some((false, vec![]))
    );
    assert_eq!(
        parse(&older_circular_payload(1, &[3]), 3),
        Some((true, vec![3]))
    );
    let bytes = older_circular_payload(0, &[]);
    let mut without_entries = bytes.clone();
    without_entries[57] = 0;
    without_entries.drain(61..93);
    assert_eq!(parse(&without_entries, 3), Some((false, vec![])));
    assert!(parse(&bytes, 4).is_none());
    // A Compute option of 3, the fixed byte, the entry count, and the scope
    // reference.
    for (offset, value) in [(48, 3), (56, 0), (57, 3), (142, 11)] {
        let mut corrupt = bytes.clone();
        corrupt[offset] = value;
        assert!(parse(&corrupt, 3).is_none(), "offset {offset}");
    }
    // Only one of the zero run and the sentinel.
    let mut zero_run_only = circular_payload(0, 0);
    zero_run_only.drain(64..68);
    assert!(parse(&zero_run_only, 3).is_none());
    let mut sentinel_only = circular_payload(0, 0);
    sentinel_only.drain(48..56);
    assert!(parse(&sentinel_only, 3).is_none());
}

#[test]
fn circular_pattern_payload_supplies_the_symmetric_byte() {
    let scope = payload_scope();
    let parse = |bytes: &[u8], owners: [u32; 3], count: u32| {
        super::super::exact_circular_pattern_symmetric(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            &scope,
            owners,
            count,
        )
        .map(|(symmetric, _)| symmetric)
    };
    let one_sided = parse(&circular_payload(0, 0), [50, 52, 20], 3).expect("one-sided payload");
    assert_eq!((one_sided.value, one_sided.offset), (false, 21));
    let symmetric = parse(&circular_payload(1, 1), [50, 52, 20], 3).expect("symmetric payload");
    assert_eq!((symmetric.value, symmetric.offset), (true, 21));

    let bytes = circular_payload(0, 0);
    assert!(parse(&bytes, [51, 52, 20], 3).is_none());
    assert!(parse(&bytes, [50, 53, 20], 3).is_none());
    assert!(parse(&bytes, [50, 52, 21], 3).is_none());
    assert!(parse(&bytes, [50, 52, 20], 4).is_none());
    // The Compute option at offset 56: Optimized, Identical, or Adjust.
    for compute in 0..=2 {
        let mut bytes = bytes.clone();
        bytes[56] = compute;
        assert!(
            parse(&bytes, [50, 52, 20], 3).is_some(),
            "Compute {compute}"
        );
    }
    // The symmetric byte, the reference count, the zero run, a Compute option
    // of 3, the sentinel, the fixed byte, the entry count, and the scope
    // reference.
    for (offset, value) in [
        (21, 2),
        (44, 1),
        (48, 1),
        (56, 3),
        (64, 0),
        (68, 0),
        (69, 3),
        (154, 11),
    ] {
        let mut corrupt = bytes.clone();
        corrupt[offset] = value;
        assert!(
            parse(&corrupt, [50, 52, 20], 3).is_none(),
            "offset {offset}"
        );
    }
    let mut ambiguous = bytes.clone();
    ambiguous.extend_from_slice(&bytes);
    assert!(parse(&ambiguous, [50, 52, 20], 3).is_none());
}

#[test]
fn circular_pattern_payload_reads_its_suppressed_instance_keys() {
    let scope = payload_scope();
    let parse = |bytes: &[u8]| {
        super::super::exact_circular_pattern_symmetric(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            &scope,
            [50, 52, 20],
            3,
        )
        .map(|(_, suppressed)| suppressed)
    };
    let none = parse(&circular_payload(0, 0)).expect("no suppressed instance");
    assert!(none.value.is_empty());
    // Instance 2 of three has key 3.
    let bytes = circular_payload_with_keys(0, 0, &[3]);
    let one = parse(&bytes).expect("one suppressed instance");
    assert_eq!(one.value, [3]);
    assert_eq!(one.offset, u64::try_from(bytes.len() - 11 - 8).unwrap());
    // The seed, an instance past the count, a repeated key, and key zero.
    for keys in [&[1][..], &[4], &[2, 2], &[0]] {
        assert!(
            parse(&circular_payload_with_keys(0, 0, keys)).is_none(),
            "{keys:?}"
        );
    }
}

/// `axis` as a record of `length` bytes stores it.
fn with_record_length(
    mut axis: crate::records::feature::patterns::DesignCircularPatternAxis,
    length: u32,
) -> crate::records::feature::patterns::DesignCircularPatternAxis {
    let crate::records::feature::patterns::DesignCircularPatternAxis::Inline {
        record_length, ..
    } = &mut axis
    else {
        panic!("inline axis expected")
    };
    *record_length = Some(length);
    axis
}

#[test]
fn circular_pattern_axis_reads_linked_spacing_frame() {
    let mut bytes = spacing_direction_frame();
    let mut links = Vec::new();
    push_marked_reference(&mut links, 60);
    push_marked_reference(&mut links, 70);
    bytes.splice(133..135, links);
    let parse = |bytes: &[u8]| {
        super::super::exact_extended_circular_pattern_axis(bytes, 0, 241, 20, 23, 10)
    };
    let axis = parse(&bytes).expect("linked circular axis");
    let expected = super::super::exact_extended_circular_pattern_axis(
        &spacing_direction_frame(),
        0,
        221,
        20,
        23,
        10,
    )
    .unwrap();
    assert_eq!(axis, with_record_length(expected, 241));
    assert!(
        super::super::exact_rectangular_pattern_direction(&bytes, 0, 241, 20, 23, 10).is_none()
    );
    for offset in [93, 133, 144, 230] {
        let mut broken = bytes.clone();
        broken[offset] = u8::from(offset == 93);
        assert!(parse(&broken).is_none());
    }
    bytes[49..73].fill(0);
    assert!(parse(&bytes).is_none());
}

#[test]
fn a_linked_solved_axis_record_states_the_axis_of_its_plain_form() {
    let mut plain = rectangular_pattern_direction_frame(8, [0.0, -2.0, 0.0]);
    plain[89..93].copy_from_slice(&6_u32.to_le_bytes());
    plain.drain(93..117);
    plain.remove(170);
    let read = |bytes: &[u8], paired_at| {
        super::super::exact_circular_pattern_axis(bytes, 0, paired_at, 20, 23, 10)
    };
    let expected = read(&plain, 195).expect("plain solved axis");

    let mut linked = plain.clone();
    let mut links = Vec::new();
    push_marked_reference(&mut links, 60);
    push_marked_reference(&mut links, 70);
    linked.splice(108..110, links);
    assert_eq!(read(&linked, 215), Some(with_record_length(expected, 215)));

    for offset in [108, 113, 119, 124, 130, 134, 149, 179, 192, 204] {
        let mut broken = linked.clone();
        broken[offset] ^= 1;
        assert!(read(&broken, 215).is_none(), "offset {offset}");
    }
    assert!(read(&linked, 195).is_none());
    assert!(read(&plain, 215).is_none());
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
fn a_typed_solved_axis_record_states_the_axis_of_its_plain_form() {
    let mut plain = rectangular_pattern_direction_frame(8, [0.0, -2.0, 0.0]);
    plain.drain(93..117);
    plain.remove(170);
    let read = |bytes: &[u8], paired_at| {
        super::super::exact_circular_pattern_axis(bytes, 0, paired_at, 20, 23, 10)
    };
    for entity_kind in [6_u32, 7, 9, 11] {
        plain[89..93].copy_from_slice(&entity_kind.to_le_bytes());
        let expected = read(&plain, 195).expect("plain solved axis");
        let typed = typed_references(plain.clone(), vec![97, 114, 159, 172, 184]);
        assert_eq!(read(&typed, 395), Some(with_record_length(expected, 395)));
        assert!(read(&typed, 195).is_none());
        assert!(read(&plain, 395).is_none());
        for offset in [
            93, 97, 98, 148, 150, 154, 205, 213, 223, 239, 240, 290, 292, 343, 344, 345,
        ] {
            let mut broken = typed.clone();
            broken[offset] ^= 1;
            assert!(read(&broken, 395).is_none(), "offset {offset}");
        }
    }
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

#[test]
fn circular_pattern_payload_reads_its_typed_reference_spelling() {
    let scope = payload_scope();
    let parse = |bytes: &[u8]| {
        super::super::exact_circular_pattern_symmetric(
            bytes,
            &crate::design::test_support::indexed_record_offsets_for_test(bytes),
            &scope,
            [50, 52, 20],
            3,
        )
        .map(|(symmetric, suppressed)| (symmetric.value, suppressed.value))
    };
    // The older block with one reference before it. The references are the
    // total-angle owner, the axis record, that reference, the three instances,
    // the count owner, the scope, and the seed group.
    let older = |symmetric, keys: &[u32]| {
        let mut bytes = circular_payload_with_keys(symmetric, 1, keys);
        bytes.drain(75..79);
        bytes.drain(59..67);
        bytes
    };
    let references = vec![22, 33, 48, 108, 119, 130, 141, 152, 163];
    for (symmetric, keys) in [(0, &[][..]), (0, &[3][..]), (1, &[2][..])] {
        let plain = older(symmetric, keys);
        let stated = Some((symmetric == 1, keys.to_vec()));
        assert_eq!(parse(&plain), stated);
        assert_eq!(parse(&typed_references(plain, references.clone())), stated);
    }
    // A payload that spells one reference another way than the first one.
    for skipped in 1..references.len() {
        let mut mixed = references.clone();
        mixed.remove(skipped);
        assert!(
            parse(&typed_references(older(0, &[]), mixed)).is_none(),
            "reference {skipped}"
        );
    }
}
