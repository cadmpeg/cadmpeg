// SPDX-License-Identifier: Apache-2.0

use super::first_marked_reference_offsets;
use super::reference_table_ends_at;
use crate::test_support::lp_utf16;
use cadmpeg_core::serde_erase::json;

mod assemble_tail;

fn marked_named_combine(
    label: &str,
    associated: &[u32],
    middle: Option<u32>,
    closing: Option<u32>,
) -> Vec<u8> {
    marked_named_scope("Combine", label, associated, middle, closing)
}

fn marked_named_scope(
    kind: &str,
    label: &str,
    associated: &[u32],
    middle: Option<u32>,
    closing: Option<u32>,
) -> Vec<u8> {
    use crate::test_support::{indexed_header, push_reference_u64};
    let mut bytes = Vec::new();
    indexed_header(&mut bytes, *b"300", 100);
    bytes.resize(100, 0);
    bytes.extend_from_slice(&4u32.to_le_bytes());
    for member in [110, 111, 120, 121] {
        push_reference_u64(&mut bytes, member);
    }
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, kind);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&0u32.to_le_bytes());
    lp_utf16(&mut bytes, label);
    bytes.extend_from_slice(&u32::try_from(associated.len()).unwrap().to_le_bytes());
    for &member in associated {
        push_reference_u64(&mut bytes, u64::from(member));
    }
    bytes.extend_from_slice(&[0; 3]);
    push_reference_u64(&mut bytes, 602);
    if let Some(member) = middle {
        push_reference_u64(&mut bytes, u64::from(member));
    } else {
        bytes.push(0);
    }
    bytes.extend_from_slice(&4u32.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    bytes.extend_from_slice(&1.25f64.to_le_bytes());
    bytes.extend_from_slice(&257u32.to_le_bytes());
    push_reference_u64(&mut bytes, 601);
    bytes.extend_from_slice(&[1, 0, 0]);
    push_reference_u64(&mut bytes, 600);
    if let Some(member) = closing {
        push_reference_u64(&mut bytes, u64::from(member));
    } else {
        bytes.push(0);
    }
    bytes.push(0);
    indexed_header(&mut bytes, *b"260", 100);
    bytes
}

fn parse_marked_named_combine(bytes: &[u8]) -> Option<super::DesignParameterScope> {
    super::parse_parameter_scope(
        bytes,
        &crate::design::test_support::indexed_record_offsets_for_test(bytes),
        100,
        &"300".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
}

#[test]
fn registered_boundary_fill_admits_a_named_tail_with_odd_associated_reference_count() {
    let bytes = marked_named_scope("BoundaryFill", "Fill", &[700], None, Some(701));
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let class = "300".to_owned().try_into().unwrap();
    let scope = super::parse_parameter_scope_with_type_guid(
        &bytes,
        &records,
        100,
        &class,
        0,
        Some("49004167-470D-4892-B50E-5C589B1486D2"),
    )
    .unwrap()
    .unwrap();
    let tail = scope.boundary_fill().unwrap().named_tail.as_ref().unwrap();
    assert_eq!(tail.associated[0].value, 700);
    assert_eq!(tail.closing.as_ref().unwrap().value, 701);
    assert_eq!(scope.previous_history_state_id(), Some(4));
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(
        json::from_value::<super::DesignParameterScope>(wire).unwrap(),
        scope
    );
    assert!(
        super::parse_parameter_scope(&bytes, &records, 100, &class, 0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn named_combine_preserves_middle_reference_and_scope_identity() {
    let bytes = marked_named_combine("NewBody", &[], Some(900), None);
    let scope = parse_marked_named_combine(&bytes).unwrap();
    assert_eq!(scope.paired_byte_offset(), 272);
    assert_eq!(scope.label.as_ref().unwrap().value, "NewBody");
    assert_eq!(scope.label.as_ref().unwrap().offset, 182);
    assert_eq!(scope.previous_history_state_id(), Some(4));
    assert_eq!(
        scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [110, 111, 120, 121]
    );
    let tail = scope.combine_named_tail().unwrap();
    assert!(tail.associated.is_empty());
    assert_eq!(tail.middle.as_ref().unwrap().value, 900);
    assert_eq!(tail.middle.as_ref().unwrap().offset, 215);
    assert_eq!(tail.closing, None);
    let wire = json::to_value(&scope).unwrap();
    let cloned_wire = json::to_value(scope.clone()).unwrap();
    assert_eq!(wire, cloned_wire);
    let roundtrip: super::DesignParameterScope = json::from_value(wire.clone()).unwrap();
    assert_eq!(json::to_value(roundtrip).unwrap(), wire);
    let mut wrong_offset = wire.clone();
    wrong_offset["combine_named_tail"]["middle"]["offset"] = cadmpeg_core::json!(214);
    assert!(json::from_value::<super::DesignParameterScope>(wrong_offset).is_err());
    let mut wrong_kind = wire;
    wrong_kind["kind"] = cadmpeg_core::json!("SplitFace");
    assert!(json::from_value::<super::DesignParameterScope>(wrong_kind).is_err());
}

#[test]
fn named_combine_preserves_associated_and_closing_references_with_utf16_label() {
    let bytes = marked_named_combine("A😀", &[701, 702], None, Some(800));
    let scope = parse_marked_named_combine(&bytes).unwrap();
    assert_eq!(scope.paired_byte_offset(), 286);
    let tail = scope.combine_named_tail().unwrap();
    assert_eq!(
        tail.associated
            .iter()
            .map(|member| (member.value, member.offset))
            .collect::<Vec<_>>(),
        [(701, 193), (702, 204)]
    );
    assert_eq!(tail.middle, None);
    assert_eq!(tail.closing.as_ref().unwrap().value, 800);
    assert_eq!(tail.closing.as_ref().unwrap().offset, 275);
    assert_eq!(tail.extra_bytes(), Some(32));
}

#[test]
fn named_combine_admits_odd_tail_with_all_reference_lanes_present() {
    let bytes = marked_named_combine("NewBody", &[701], Some(900), Some(800));
    let scope = parse_marked_named_combine(&bytes).unwrap();
    assert_eq!(scope.paired_byte_offset(), 293);
    let tail = scope.combine_named_tail().unwrap();
    assert_eq!(tail.associated[0].offset, 201);
    assert_eq!(tail.middle.as_ref().unwrap().offset, 226);
    assert_eq!(tail.closing.as_ref().unwrap().offset, 282);
    assert_eq!(tail.extra_bytes(), Some(31));
}

#[test]
fn unlabelled_combine_with_second_reference_keeps_the_unnamed_tail() {
    let bytes = marked_named_combine("", &[], Some(900), None);
    let scope = parse_marked_named_combine(&bytes).unwrap();
    assert_eq!(scope.paired_byte_offset(), 258);
    assert_eq!(scope.label, None);
    assert_eq!(scope.combine_named_tail(), None);
    assert_eq!(
        scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [110, 111, 120, 121]
    );
}

#[test]
fn named_combine_rejects_incomplete_or_inconsistent_tail() {
    let bytes = marked_named_combine("NewBody", &[], Some(900), None);
    for (offset, value) in [
        (174, 1),
        (200, 1),
        (203, 0),
        (214, 2),
        (220, 1),
        (245, 0),
        (256, 0),
        (259, 0),
        (270, 2),
        (271, 1),
        (258, 2),
    ] {
        let mut broken = bytes.clone();
        broken[offset] = value;
        assert!(
            parse_marked_named_combine(&broken).is_none(),
            "offset {offset}"
        );
    }
    for (offset, value) in [(241, 2), (258, 1)] {
        let mut admitted = bytes.clone();
        admitted[offset] = value;
        assert!(
            parse_marked_named_combine(&admitted).is_some(),
            "offset {offset}"
        );
    }
    let mut broken = bytes.clone();
    broken[196..200].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_marked_named_combine(&broken).is_none());
    let mut broken = bytes.clone();
    broken[215..219].copy_from_slice(&0u32.to_le_bytes());
    assert!(parse_marked_named_combine(&broken).is_none());
    let mut broken = bytes.clone();
    broken[233..241].copy_from_slice(&f64::INFINITY.to_le_bytes());
    assert!(parse_marked_named_combine(&broken).is_none());
    let mut broken = bytes;
    broken.insert(272, 0);
    assert!(parse_marked_named_combine(&broken).is_none());
}

#[test]
fn sketch_scope_reference_offsets_refuse_second_unique_marker() {
    let mut frame = vec![0; 24];
    for (at, suffix) in [(0, 42u32), (12, 43)] {
        frame[at] = 1;
        frame[at + 1..at + 5].copy_from_slice(&suffix.to_le_bytes());
    }
    let admitted = first_marked_reference_offsets(&frame);
    assert_eq!(admitted.get(&42), Some(&0));
    assert_eq!(admitted.get(&43), Some(&12));
}

#[test]
fn sketch_scope_reference_offsets_admit_typed_container_references() {
    let mut frame = vec![0; 3];
    frame.push(1);
    frame.extend_from_slice(&4137u64.to_le_bytes());
    frame.extend_from_slice(&36u32.to_le_bytes());
    frame.extend_from_slice(b"44A64366-4BD3-4B24-881A-F94C206E8F2D");
    frame.extend_from_slice(&[0, 0]);
    assert_eq!(first_marked_reference_offsets(&frame).get(&4137), Some(&3));
    assert!(first_marked_reference_offsets(&frame[..frame.len() - 1]).is_empty());
    frame[16] = b'X';
    assert!(first_marked_reference_offsets(&frame).is_empty());
}

#[test]
fn canvas_scope_admits_its_complete_98_byte_tail_and_rejects_broken_links() {
    use super::parse_parameter_scope;
    use crate::design::test_support::indexed_record_offsets_for_test;
    let mut prefix = Vec::new();
    prefix.extend_from_slice(&3u32.to_le_bytes());
    prefix.extend_from_slice(b"300");
    prefix.extend_from_slice(&12u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 10]);
    prefix.push(1);
    prefix.extend_from_slice(&55u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 6]);
    prefix.extend_from_slice(&2u32.to_le_bytes());
    for member in [55u32, 56] {
        prefix.push(1);
        prefix.extend_from_slice(&member.to_le_bytes());
        prefix.extend_from_slice(&[0; 6]);
    }
    prefix.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut prefix, "Canvas");
    let mut tail = [0; 98];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[12..16].copy_from_slice(&1u32.to_le_bytes());
    for (at, index) in [(16, 12u32), (30, 3), (62, 4), (75, 5), (86, 12)] {
        tail[at] = 1;
        tail[at + 1..at + 5].copy_from_slice(&index.to_le_bytes());
    }
    tail[42..46].copy_from_slice(&u32::MAX.to_le_bytes());
    tail[46..50].copy_from_slice(&8u32.to_le_bytes());
    tail[50..58].copy_from_slice(&0.25f64.to_le_bytes());
    tail[58..62].copy_from_slice(&8u32.to_le_bytes());
    let parse = |tail: &[u8]| {
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(tail);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"260");
        bytes.extend_from_slice(&12u32.to_le_bytes());
        parse_parameter_scope(
            &bytes,
            &indexed_record_offsets_for_test(&bytes),
            12,
            &"300".to_owned().try_into().unwrap(),
            0,
        )
        .unwrap()
    };
    let scope = parse(&tail).expect("Canvas scope with reciprocal self links");
    assert_eq!(scope.kind().as_str(), "Canvas");
    assert_eq!(
        scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [55, 56]
    );
    assert!(scope.history_state_id().is_none());
    for offset in [0, 4, 12, 17, 21, 27, 35, 41, 42, 58, 67, 73, 80, 87, 91, 97] {
        let mut broken = tail;
        broken[offset] ^= 1;
        assert!(parse(&broken).is_none(), "tail offset {offset}");
    }
    for offset in [31, 63, 76] {
        let mut broken = tail;
        broken[offset..offset + 4].fill(0);
        assert!(parse(&broken).is_none());
    }
    for duration in [-0.25, f64::NAN, f64::INFINITY] {
        let mut broken = tail;
        broken[50..58].copy_from_slice(&duration.to_le_bytes());
        assert!(parse(&broken).is_none());
    }
}

#[test]
fn typed_canvas_scope_validates_reference_types_and_fixed_tail() {
    use crate::design::test_support::indexed_record_offsets_for_test;
    fn reference(bytes: &mut [u8], at: usize, target: u32, guid: &str) {
        bytes[at] = 1;
        bytes[at + 1..at + 5].copy_from_slice(&target.to_le_bytes());
        bytes[at + 9..at + 13].copy_from_slice(&36u32.to_le_bytes());
        bytes[at + 13..at + 49].copy_from_slice(guid.as_bytes());
    }
    let mut bytes = vec![0; 350];
    bytes[..4].copy_from_slice(&3u32.to_le_bytes());
    bytes[4..7].copy_from_slice(b"300");
    bytes[7..11].copy_from_slice(&12u32.to_le_bytes());
    bytes[11..15].copy_from_slice(&2u32.to_le_bytes());
    reference(&mut bytes, 15, 55, "5A1BF548-241F-46FD-9FB5-E4B05126EB9D");
    reference(&mut bytes, 66, 56, "7B6C3C2D-4096-4E6D-B225-699E8C2D9355");
    bytes[117..121].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut kind = Vec::new();
    lp_utf16(&mut kind, "Canvas");
    bytes[121..137].copy_from_slice(&kind);
    let tail = &mut bytes[137..333];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    reference(tail, 19, 3, "B7F34D7B-DAC4-41A5-B67D-D672537C3BFA");
    tail[70..74].copy_from_slice(&u32::MAX.to_le_bytes());
    tail[74..78].copy_from_slice(&8u32.to_le_bytes());
    tail[78..86].copy_from_slice(&0.25f64.to_le_bytes());
    tail[86..90].copy_from_slice(&8u32.to_le_bytes());
    reference(tail, 90, 4, "5FBE538E-139B-46D4-BCAF-CC796D1E1F78");
    reference(tail, 143, 5, "6CCF41D5-40BE-48ED-A834-18F3EAED6C57");
    bytes[333..337].copy_from_slice(&3u32.to_le_bytes());
    bytes[337..340].copy_from_slice(b"260");
    bytes[340..344].copy_from_slice(&12u32.to_le_bytes());
    let parse = |bytes: &[u8]| {
        super::parse_parameter_scope(
            bytes,
            &indexed_record_offsets_for_test(bytes),
            12,
            &"300".to_owned().try_into().unwrap(),
            0,
        )
        .unwrap()
    };
    let scope = parse(&bytes).expect("typed Canvas scope");
    assert_eq!(
        scope
            .reference_members()
            .values()
            .copied()
            .collect::<Vec<_>>(),
        [55, 56]
    );
    let wire = json::to_string(&scope).unwrap();
    let decoded: crate::records::feature::scope::DesignParameterScope =
        serde_json::from_str(&wire).unwrap();
    assert_eq!(json::to_string(&decoded).unwrap(), wire);
    for offset in [
        11, 20, 28, 79, 137, 141, 161, 169, 207, 223, 240, 278, 285, 331,
    ] {
        let mut invalid = bytes.clone();
        invalid[offset] ^= 1;
        assert!(parse(&invalid).is_none(), "offset {offset}");
    }
    for duration in [-0.25, f64::NAN, f64::INFINITY] {
        let mut invalid = bytes.clone();
        invalid[215..223].copy_from_slice(&duration.to_le_bytes());
        assert!(parse(&invalid).is_none());
    }
}

#[test]
fn thread_bound_hole_scope_requires_reciprocal_tail_and_history() {
    use crate::design::test_support::indexed_record_offsets_for_test;
    let mut prefix = Vec::new();
    prefix.extend_from_slice(&3u32.to_le_bytes());
    prefix.extend_from_slice(b"300");
    prefix.extend_from_slice(&12u32.to_le_bytes());
    prefix.extend_from_slice(&[0; 10]);
    prefix.extend_from_slice(&2u32.to_le_bytes());
    for member in [55u32, 56] {
        prefix.push(1);
        prefix.extend_from_slice(&member.to_le_bytes());
        prefix.extend_from_slice(&[0; 6]);
    }
    prefix.extend_from_slice(&9u32.to_le_bytes());
    lp_utf16(&mut prefix, "Hole");
    let mut tail = [0; 109];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[12..16].copy_from_slice(&2u32.to_le_bytes());
    for (at, index) in [
        (16, 12u32),
        (27, 100),
        (41, 99),
        (73, 98),
        (86, 97),
        (97, 12),
    ] {
        tail[at] = 1;
        tail[at + 1..at + 5].copy_from_slice(&index.to_le_bytes());
    }
    tail[53..57].copy_from_slice(&8u32.to_le_bytes());
    tail[57..61].copy_from_slice(&4u32.to_le_bytes());
    tail[61..69].copy_from_slice(&0.25f64.to_le_bytes());
    tail[69..73].copy_from_slice(&4u32.to_le_bytes());
    let parse = |tail: &[u8]| {
        let mut bytes = prefix.clone();
        bytes.extend_from_slice(tail);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(b"260");
        bytes.extend_from_slice(&12u32.to_le_bytes());
        super::parse_parameter_scope(
            &bytes,
            &indexed_record_offsets_for_test(&bytes),
            12,
            &"300".to_owned().try_into().unwrap(),
            0,
        )
        .unwrap()
    };
    let scope = parse(&tail).expect("Thread-bound Hole scope");
    assert_eq!(scope.kind_name(), "Hole");
    assert_eq!(scope.history_state_id(), Some(9));
    assert_eq!(scope.previous_history_state_id(), Some(8));
    let wire = json::to_string(&scope).unwrap();
    let decoded: crate::records::feature::scope::DesignParameterScope =
        serde_json::from_str(&wire).unwrap();
    assert_eq!(json::to_string(&decoded).unwrap(), wire);
    for offset in [
        0, 4, 12, 17, 21, 28, 32, 38, 40, 42, 46, 52, 74, 78, 85, 87, 91, 98, 102, 108,
    ] {
        let mut invalid = tail;
        invalid[offset] ^= 1;
        assert!(parse(&invalid).is_none(), "tail offset {offset}");
    }
    for duration in [-0.25, f64::NAN, f64::INFINITY] {
        let mut invalid = tail;
        invalid[61..69].copy_from_slice(&duration.to_le_bytes());
        assert!(parse(&invalid).is_none());
    }
    let mut independent_epochs = tail;
    independent_epochs[69..73].copy_from_slice(&3u32.to_le_bytes());
    assert!(parse(&independent_epochs).is_some());
    let mut suppressed = tail;
    suppressed[39] = 1;
    suppressed[84] = 1;
    assert!(parse(&suppressed).is_some());
    for (at, value) in [(39, 2), (84, 2)] {
        let mut invalid = tail;
        invalid[at] = value;
        assert!(parse(&invalid).is_none(), "flag at {at}");
    }
}

fn push_marked(out: &mut Vec<u8>, record_index: u32) {
    out.push(1);
    out.extend_from_slice(&record_index.to_le_bytes());
    out.extend_from_slice(&[0; 6]);
}

/// A reciprocal Hole tail of scope 12 listing `members`, with or without the
/// further reference after the first companion.
fn reciprocal_hole_tail(members: &[u32], further: bool, suppressed: bool) -> Vec<u8> {
    let flag = u8::from(suppressed);
    reciprocal_hole_tail_with_flags(members, further, [flag, flag])
}

/// A reciprocal Hole tail of scope 12 with its two suppression flag bytes.
fn reciprocal_hole_tail_with_flags(members: &[u32], further: bool, flags: [u8; 2]) -> Vec<u8> {
    let first = members.get(1).map_or(99, |thread| thread - 1);
    let mut tail = Vec::new();
    tail.extend_from_slice(&1u32.to_le_bytes());
    tail.extend_from_slice(&[0; 8]);
    tail.extend_from_slice(&u32::try_from(members.len()).unwrap().to_le_bytes());
    for member in members {
        push_marked(&mut tail, *member);
    }
    tail.extend_from_slice(&[0, flags[0], 0]);
    push_marked(&mut tail, first);
    if further {
        push_marked(&mut tail, 5);
    } else {
        tail.push(0);
    }
    tail.extend_from_slice(&8u32.to_le_bytes());
    tail.extend_from_slice(&6u32.to_le_bytes());
    tail.extend_from_slice(&0.25f64.to_le_bytes());
    tail.extend_from_slice(&4u32.to_le_bytes());
    push_marked(&mut tail, first - 1);
    tail.extend_from_slice(&[flags[1], 0]);
    push_marked(&mut tail, first - 2);
    push_marked(&mut tail, 12);
    tail.push(0);
    tail
}

fn parse_hole_scope(tail: &[u8]) -> Option<crate::records::feature::scope::DesignParameterScope> {
    parse_hole_scope_in_state(tail, 9)
}

fn parse_hole_scope_in_state(
    tail: &[u8],
    history_state: u32,
) -> Option<crate::records::feature::scope::DesignParameterScope> {
    parse_hole_frame(&hole_scope_frame(tail, history_state))
}

fn parse_hole_frame(bytes: &[u8]) -> Option<crate::records::feature::scope::DesignParameterScope> {
    use crate::design::test_support::indexed_record_offsets_for_test;
    super::parse_parameter_scope(
        bytes,
        &indexed_record_offsets_for_test(bytes),
        12,
        &"300".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
}

/// Hole scope 12 in `history_state` with `tail`, followed by its paired
/// record header.
fn hole_scope_frame(tail: &[u8], history_state: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"300");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    push_marked(&mut bytes, 55);
    push_marked(&mut bytes, 56);
    bytes.extend_from_slice(&history_state.to_le_bytes());
    lp_utf16(&mut bytes, "Hole");
    bytes.extend_from_slice(tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"260");
    bytes.extend_from_slice(&12u32.to_le_bytes());
    bytes
}

#[test]
fn reciprocal_hole_tail_length_follows_its_members_and_further_reference() {
    for (members, further, length) in [
        (&[12][..], false, 98),
        (&[12][..], true, 108),
        (&[12, 100][..], false, 109),
        (&[12, 100][..], true, 119),
    ] {
        for suppressed in [false, true] {
            let tail = reciprocal_hole_tail(members, further, suppressed);
            assert_eq!(tail.len(), length);
            let scope = parse_hole_scope(&tail).expect("reciprocal Hole tail");
            assert_eq!(scope.history_state_id(), Some(9));
            assert_eq!(scope.previous_history_state_id(), Some(8), "{length}");
            assert_eq!(scope.tail_flags, None);
            assert_eq!(scope.stored_suppression(), Some(suppressed));
            let wire = json::to_string(&scope).unwrap();
            let decoded: crate::records::feature::scope::DesignParameterScope =
                serde_json::from_str(&wire).unwrap();
            assert_eq!(json::to_string(&decoded).unwrap(), wire);
        }
    }
}

/// `tail` with byte `marker` before its second suppression flag.
fn marked_reciprocal_hole_tail(mut tail: Vec<u8>, marker: u8) -> Vec<u8> {
    let second_flag = tail.len() - 25;
    tail.insert(second_flag, marker);
    tail
}

#[test]
fn a_two_member_reciprocal_hole_tail_reads_its_second_flag_after_a_marker_byte() {
    for (further, length) in [(false, 110), (true, 120)] {
        for flags in [[0, 0], [1, 1], [0, 1], [1, 0]] {
            let tail = marked_reciprocal_hole_tail(
                reciprocal_hole_tail_with_flags(&[12, 100], further, flags),
                1,
            );
            assert_eq!(tail.len(), length);
            let scope = parse_hole_scope(&tail).expect("marked reciprocal Hole tail");
            assert_eq!(scope.previous_history_state_id(), Some(8), "{length}");
            assert_eq!(scope.stored_suppression(), Some(flags[0] == 1), "{length}");
            let [first_at, second_at] = scope
                .reciprocal_hole_suppression_offsets()
                .expect("flag offsets");
            let bytes = hole_scope_frame(&tail, 9);
            let read = |at: u64| bytes[usize::try_from(at).unwrap()];
            assert_eq!([read(first_at), read(second_at)], flags, "{length}");
            assert_eq!(read(second_at - 1), 1, "{length}");
            let wire = json::to_string(&scope).unwrap();
            let decoded: crate::records::feature::scope::DesignParameterScope =
                serde_json::from_str(&wire).unwrap();
            assert_eq!(json::to_string(&decoded).unwrap(), wire);
        }
    }
    for marker in [0, 2] {
        let tail =
            marked_reciprocal_hole_tail(reciprocal_hole_tail(&[12, 100], false, false), marker);
        let scope = parse_hole_scope(&tail);
        let read = scope.map(|scope| {
            (
                scope.stored_suppression(),
                scope.previous_history_state_id(),
            )
        });
        assert!(
            matches!(read, None | Some((None, None))),
            "marker {marker}: {read:?}"
        );
    }
    let one_member = marked_reciprocal_hole_tail(reciprocal_hole_tail(&[12], false, false), 1);
    assert!(parse_hole_scope(&one_member).is_none());
}

/// The 88-byte companion tail of Thread scope 12, which owns Hole 5.
fn thread_companion_tail(suppressed: bool) -> Vec<u8> {
    thread_companion_tail_with([u8::from(suppressed), 0, 0], 5)
}

/// An 88-byte Thread companion tail with the three flag-run bytes `flags`,
/// which names Hole `hole`.
fn thread_companion_tail_with(flags: [u8; 3], hole: u32) -> Vec<u8> {
    use crate::layout::thread_hole_companion_tail as companion;
    let marked = |tail: &mut [u8], at: usize, record_index: u32| {
        tail[at] = 1;
        tail[at + 1..at + 5].copy_from_slice(&record_index.to_le_bytes());
    };
    let mut tail = vec![0; companion::LEN];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    marked(&mut tail, companion::FIRST_COMPANION, 9);
    tail[companion::PREVIOUS_HISTORY_STATE..companion::PREVIOUS_HISTORY_STATE + 4]
        .copy_from_slice(&8u32.to_le_bytes());
    tail[companion::EVALUATION_DURATION..companion::EVALUATION_DURATION + 8]
        .copy_from_slice(&0.25f64.to_le_bytes());
    marked(&mut tail, companion::SECOND_COMPANION, 8);
    tail[companion::FLAGS..companion::THIRD_COMPANION].copy_from_slice(&flags);
    marked(&mut tail, companion::THIRD_COMPANION, 7);
    marked(&mut tail, companion::HOLE, hole);
    tail
}

/// A Thread scope 12 with current state 9 and two references, ending in
/// `tail`; returns the frame and the end of the feature-family name.
fn thread_scope_frame(tail: &[u8]) -> (Vec<u8>, usize) {
    thread_scope_frame_for(12, tail)
}

/// A Thread scope `record` with current state 9 and two references, ending in
/// `tail`; returns the frame and the end of the feature-family name.
fn thread_scope_frame_for(record: u32, tail: &[u8]) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"344");
    bytes.extend_from_slice(&record.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&2u32.to_le_bytes());
    push_marked(&mut bytes, 16);
    push_marked(&mut bytes, 19);
    bytes.extend_from_slice(&9u32.to_le_bytes());
    lp_utf16(&mut bytes, "Thread");
    let kind_end = bytes.len();
    bytes.extend_from_slice(tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"262");
    bytes.extend_from_slice(&record.to_le_bytes());
    (bytes, kind_end)
}

fn parse_thread_scope(
    bytes: &[u8],
) -> Option<crate::records::feature::scope::DesignParameterScope> {
    use crate::design::test_support::indexed_record_offsets_for_test;
    super::parse_parameter_scope(
        bytes,
        &indexed_record_offsets_for_test(bytes),
        12,
        &"344".to_owned().try_into().unwrap(),
        0,
    )
    .unwrap()
}

/// The suppression flag of a Thread companion tail decodes as the Thread's
/// suppression, with its location, and the tail stores no item tail state:
/// the flag byte sits where an item tail stores its `01` marker.
#[test]
fn a_thread_companion_tail_decodes_its_suppression_flag() {
    use crate::layout::thread_hole_companion_tail as companion;
    for suppressed in [false, true] {
        let (bytes, kind_end) = thread_scope_frame(&thread_companion_tail(suppressed));
        let scope = parse_thread_scope(&bytes).expect("Thread companion tail");
        assert_eq!(scope.previous_history_state_id(), Some(8));
        assert_eq!(scope.tail_flags, None, "suppressed {suppressed}");
        assert_eq!(
            scope.companion_suppressed,
            Some(crate::records::identity::Located {
                value: suppressed,
                offset: cadmpeg_core::decode::u64_from_index(kind_end + companion::FLAGS),
            })
        );
        let wire = json::to_value(&scope).unwrap();
        assert_eq!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire.clone())
                .unwrap(),
            scope
        );
        let flag_at = cadmpeg_core::decode::u64_from_index(kind_end + companion::FLAGS);
        for offset in [
            scope.feature_ordinal_offset(),
            flag_at - 1,
            flag_at + 2,
            scope.paired_byte_offset(),
        ] {
            let mut moved = wire.clone();
            moved["companion_suppressed"]["offset"] = offset.into();
            assert!(
                json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved)
                    .is_err(),
                "offset {offset}"
            );
        }
    }
}

/// A marked companion tail stores byte `01` before the suppression flag
/// (f3d.md §3.1): `01 01 00` decodes a suppressed Thread from the second byte,
/// `01 00 00` keeps the first-form reading on its own, and other flag runs
/// leave the tail unread.
#[test]
fn a_marked_thread_companion_tail_reads_its_flag_after_the_marker() {
    use crate::layout::thread_hole_companion_tail as companion;
    for (flags, flag) in [([1, 1, 0], Some((true, 1))), ([1, 0, 0], Some((true, 0)))] {
        let (bytes, kind_end) = thread_scope_frame(&thread_companion_tail_with(flags, 5));
        let scope = parse_thread_scope(&bytes).expect("Thread companion tail");
        let (value, after) = flag.unwrap();
        assert_eq!(
            scope.companion_suppressed,
            Some(crate::records::identity::Located {
                value,
                offset: cadmpeg_core::decode::u64_from_index(kind_end + companion::FLAGS + after),
            }),
            "{flags:?}"
        );
        assert_eq!(scope.previous_history_state_id(), Some(8), "{flags:?}");
        let wire = json::to_value(&scope).unwrap();
        assert_eq!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire).unwrap(),
            scope
        );
    }
    for flags in [[1, 1, 1], [1, 2, 0], [2, 0, 0], [0, 1, 0]] {
        let (bytes, _) = thread_scope_frame(&thread_companion_tail_with(flags, 5));
        assert_eq!(
            parse_thread_scope(&bytes).and_then(|scope| scope.companion_suppressed),
            None,
            "{flags:?}"
        );
    }
}

/// A Thread companion tail that stores `01 00 00` reads as the active marked
/// form, with `feature.thread-flag-marked-form-assumed`, only when it names a
/// Hole with the marked reciprocal tail that names the Thread and stores
/// Thread flag `0` (DR-1196); with an unmarked Hole, another named Hole or a
/// Hole Thread flag `1` it keeps the first-form reading with
/// `feature.thread-flag-form-assumed`, and a disagreement with the Hole tail
/// is noted.
#[test]
fn an_ambiguous_thread_flag_run_reads_active_only_under_a_marked_hole() {
    use crate::layout::thread_hole_companion_tail as companion;
    use crate::loss::F3dLossCode;
    for (marked, named_hole, hole_flags, active) in [
        (true, 12, [0, 0], true),
        (false, 12, [0, 0], false),
        (true, 11, [0, 0], false),
        (true, 12, [0, 1], false),
    ] {
        let thread_flags = [1, 0, 0];
        let hole_tail = reciprocal_hole_tail_with_flags(&[12, 100], false, hole_flags);
        let hole_tail = if marked {
            marked_reciprocal_hole_tail(hole_tail, 1)
        } else {
            hole_tail
        };
        let hole_frame = hole_scope_frame(&hole_tail, 9);
        let (thread_frame, kind_end) =
            thread_scope_frame_for(100, &thread_companion_tail_with(thread_flags, named_hole));
        let bytes = [hole_frame.as_slice(), thread_frame.as_slice()].concat();
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let hole = parse_hole_frame(&hole_frame).expect("threaded reciprocal Hole");
        assert_eq!(hole.reciprocal_hole_marked(), marked);
        let thread_at = hole_frame.len();
        let thread = super::parse_parameter_scope(
            &bytes,
            &records,
            100,
            &"344".to_owned().try_into().unwrap(),
            cadmpeg_core::decode::u64_from_index(thread_at),
        )
        .unwrap()
        .expect("Thread companion tail");
        let mut scopes = vec![hole, thread];
        let mut losses = Vec::new();
        super::bind_reciprocal_hole_thread_suppression(&bytes, &mut scopes, &mut losses);
        let case = format!("marked {marked}, Hole {named_hole}, flags {hole_flags:?}");
        let flag_at = thread_at + kind_end + companion::FLAGS + usize::from(active);
        assert_eq!(
            scopes[1].companion_suppressed,
            Some(crate::records::identity::Located {
                value: !active,
                offset: cadmpeg_core::decode::u64_from_index(flag_at),
            }),
            "{case}"
        );
        let codes = losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>();
        let mut expected = Vec::new();
        if active == (hole_flags[1] == 1) {
            expected.push(F3dLossCode::FeatureThreadSuppressionConflict.kind());
        }
        expected.push(if active {
            F3dLossCode::FeatureThreadFlagMarkedFormAssumed.kind()
        } else {
            F3dLossCode::FeatureThreadFlagFormAssumed.kind()
        });
        assert_eq!(codes, expected, "{case}");
        let wire = json::to_value(&scopes[1]).unwrap();
        assert_eq!(
            &json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire)
                .unwrap(),
            &scopes[1]
        );
    }
}

/// Hole scope `record` in history state 9 with `tail`, followed by its paired
/// record header.
fn hole_scope_frame_for(record: u32, tail: &[u8]) -> Vec<u8> {
    let mut frame = hole_scope_frame(tail, 9);
    let end = frame.len();
    frame[7..11].copy_from_slice(&record.to_le_bytes());
    frame[end - 4..].copy_from_slice(&record.to_le_bytes());
    frame
}

/// Parses the Hole frames `holes` (record and frame each) and the Thread 100
/// frame ending in `thread_tail` from one stream and binds them; returns the
/// stream, the Thread frame start, the end of its kind, the scopes, and the
/// notes.
fn bind_thread_under_holes(
    holes: &[(u32, Vec<u8>)],
    thread_tail: &[u8],
) -> (
    Vec<u8>,
    usize,
    usize,
    Vec<crate::records::feature::scope::DesignParameterScope>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let (thread_frame, kind_end) = thread_scope_frame_for(100, thread_tail);
    let mut bytes = holes
        .iter()
        .flat_map(|(_, frame)| frame.iter().copied())
        .collect::<Vec<_>>();
    let thread_at = bytes.len();
    bytes.extend_from_slice(&thread_frame);
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut scopes = Vec::new();
    let mut at = 0;
    for (record, frame) in holes {
        let mut hole = super::parse_parameter_scope(
            &bytes,
            &records,
            *record,
            &"300".to_owned().try_into().unwrap(),
            cadmpeg_core::decode::u64_from_index(at),
        )
        .unwrap()
        .expect("threaded reciprocal Hole");
        assert!(
            hole.companion_suppressed.is_some(),
            "reciprocal Hole {record}"
        );
        hole.id = format!("f3d:stream:design-parameter-scope#{at}");
        scopes.push(hole);
        at += frame.len();
    }
    if let Some(thread) = super::parse_parameter_scope(
        &bytes,
        &records,
        100,
        &"344".to_owned().try_into().unwrap(),
        cadmpeg_core::decode::u64_from_index(thread_at),
    )
    .unwrap()
    {
        scopes.push(thread);
    }
    let mut losses = Vec::new();
    super::bind_reciprocal_hole_thread_suppression(&bytes, &mut scopes, &mut losses);
    (bytes, thread_at, kind_end, scopes, losses)
}

/// A `01 00 00` flag run that no marked reciprocal Hole tail corroborates
/// keeps the first-form reading and charges `feature.thread-flag-form-assumed`
/// and not `feature.thread-flag-marked-form-assumed`, whatever the order of
/// the tails; a tail that is not the companion form gets neither note.
#[test]
fn an_unresolved_thread_flag_run_keeps_the_first_form_with_a_note() {
    use crate::layout::thread_hole_companion_tail as companion;
    use crate::loss::F3dLossCode;
    let hole = |record: u32, thread: u32, marker: Option<u8>| {
        let mut tail = reciprocal_hole_tail_with_flags(&[record, thread], false, [0, 0]);
        let closing = tail.len() - 11;
        tail[closing..closing + 4].copy_from_slice(&record.to_le_bytes());
        let tail = marker.map_or(tail.clone(), |marker| {
            marked_reciprocal_hole_tail(tail, marker)
        });
        (record, hole_scope_frame_for(record, &tail))
    };
    let ambiguous = thread_companion_tail_with([1, 0, 0], 12);
    for (case, holes) in [
        ("no Hole", vec![]),
        ("marked Hole of another Thread", vec![hole(12, 99, Some(1))]),
        (
            "marked and unmarked envelopes",
            vec![hole(12, 100, Some(1)), hole(12, 100, None)],
        ),
        (
            "unmarked and marked envelopes",
            vec![hole(12, 100, None), hole(12, 100, Some(1))],
        ),
        (
            "marked Holes 11 and 12",
            vec![hole(11, 100, Some(1)), hole(12, 100, Some(1))],
        ),
    ] {
        let (_, thread_at, kind_end, scopes, losses) = bind_thread_under_holes(&holes, &ambiguous);
        let thread = scopes.last().expect("Thread scope");
        assert_eq!(
            thread.companion_suppressed,
            Some(crate::records::identity::Located {
                value: true,
                offset: cadmpeg_core::decode::u64_from_index(
                    thread_at + kind_end + companion::FLAGS
                ),
            }),
            "{case}"
        );
        let count = |code: F3dLossCode| {
            losses
                .iter()
                .filter(|loss| loss.code == code.kind())
                .count()
        };
        assert_eq!(
            count(F3dLossCode::FeatureThreadFlagFormAssumed),
            1,
            "{case}"
        );
        assert_eq!(
            count(F3dLossCode::FeatureThreadFlagMarkedFormAssumed),
            0,
            "{case}"
        );
    }

    let mut not_companion = ambiguous.clone();
    not_companion[companion::EVALUATION_DURATION..companion::EVALUATION_DURATION + 8]
        .copy_from_slice(&(-0.25f64).to_le_bytes());
    let (_, thread_at, kind_end, scopes, losses) =
        bind_thread_under_holes(&[hole(12, 100, Some(1))], &not_companion);
    let marked_at =
        cadmpeg_core::decode::u64_from_index(thread_at + kind_end + companion::FLAGS + 1);
    let thread = scopes
        .get(1)
        .expect("Thread scope without a companion tail");
    assert_ne!(
        thread.companion_suppressed.as_ref().map(|flag| flag.offset),
        Some(marked_at)
    );
    assert!(losses.iter().all(|loss| {
        loss.code != F3dLossCode::FeatureThreadFlagFormAssumed.kind()
            && loss.code != F3dLossCode::FeatureThreadFlagMarkedFormAssumed.kind()
    }));
}

/// Two envelopes of one Thread that differ only in the suppression flag of
/// their companion tail keep the later envelope with its own flag,
/// whichever envelope is primary-indexed, and one note names both flags.
#[test]
fn thread_envelopes_that_differ_only_in_the_companion_flag_keep_the_later() {
    use super::{admit_history_bound_scope_variants, SupersededScopeEnvelopes};
    use crate::design::test_support::indexed_record_offsets_for_test;

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    for flags in [[false, true], [true, false]] {
        let frames =
            flags.map(|suppressed| thread_scope_frame(&thread_companion_tail(suppressed)).0);
        let bytes = frames.concat();
        let records = indexed_record_offsets_for_test(&bytes);
        let scopes = [0, frames[0].len()].map(|start| {
            let mut scope = super::parse_parameter_scope(
                &bytes,
                &records,
                12,
                &"344".to_owned().try_into().unwrap(),
                cadmpeg_core::decode::u64_from_index(start),
            )
            .unwrap()
            .expect("Thread envelope");
            scope.id = format!("f3d:stream:design-parameter-scope#{start}");
            scope
        });
        let later_at = scopes[1].byte_offset();
        let note = format!(
            "Feature scope f3d:stream:design-parameter-scope#{later_at} (record 12): the decoder kept companion suppression flag={} from its later envelope at byte {later_at} (open item DR-1005). 1 other envelope(s) store different flags, which were not decoded: at byte 0, companion suppression flag={}.",
            u8::from(flags[1]),
            u8::from(flags[0]),
        );
        for primary_at in [None, Some(0), Some(later_at)] {
            let mut variants = scopes.to_vec();
            let primary = primary_at
                .map(|at| ("f3d:stream".to_owned(), at))
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            let superseded = admit_history_bound_scope_variants(&ctx, &mut variants, &[], &primary)
                .expect("the document decodes");
            let [kept] = variants.as_slice() else {
                panic!("one retained envelope")
            };
            let case = format!("flags {flags:?}, primary {primary_at:?}");
            assert_eq!(kept.byte_offset(), later_at, "{case}");
            assert_eq!(
                kept.companion_suppressed, scopes[1].companion_suppressed,
                "{case}"
            );
            assert_eq!(kept.tail_flags, None, "{case}");
            assert_eq!(
                superseded,
                SupersededScopeEnvelopes {
                    primary_indexed: 0,
                    tail_flags: vec![note.clone()],
                },
                "{case}"
            );
        }
    }
}

#[test]
fn named_reciprocal_hole_retains_its_label_preceding_state_and_suppression() {
    let mut reciprocal = reciprocal_hole_tail(&[12, 100], false, true);
    let closing_references_width = 2 * 11 + 1;
    reciprocal.insert(reciprocal.len() - closing_references_width, 0);
    let mut tail = reciprocal[..8].to_vec();
    lp_utf16(&mut tail, "Tapped Hole");
    let count_at = tail.len();
    tail.extend_from_slice(&reciprocal[12..]);
    let scope = parse_hole_scope(&tail).expect("named reciprocal Hole");
    assert_eq!(
        scope.label.as_ref().map(|label| label.value.as_str()),
        Some("Tapped Hole")
    );
    assert_eq!(scope.previous_history_state_id(), Some(8));
    assert_eq!(scope.tail_flags, None);
    assert_eq!(scope.stored_suppression(), Some(true));
    let wire = json::to_value(&scope).unwrap();
    assert_eq!(
        json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire.clone())
            .unwrap(),
        scope
    );
    let mut moved = wire;
    moved["companion_suppressed"]["offset"] = scope.feature_ordinal_offset().into();
    assert!(
        json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved).is_err()
    );
    tail[count_at] = 1;
    assert!(parse_hole_scope(&tail).is_none());
}

/// The named form of `reciprocal`, a two-member reciprocal Hole tail: the
/// label follows the four zero bytes, and a zero byte follows the second
/// suppression flag.
fn named_reciprocal_hole_tail(mut reciprocal: Vec<u8>) -> Vec<u8> {
    let closing_references_width = 2 * 11 + 1;
    reciprocal.insert(reciprocal.len() - closing_references_width, 0);
    let mut tail = reciprocal[..8].to_vec();
    lp_utf16(&mut tail, "Tapped Hole");
    tail.extend_from_slice(&reciprocal[12..]);
    tail
}

/// With a Thread member, the first flag is the Hole state and the second flag
/// is the Thread state (f3d.md §3.1). Only a suppressed Hole with a live
/// Thread is a conflict, and only the first flag locates the Hole state.
#[test]
fn a_threaded_reciprocal_hole_reads_only_its_first_flag() {
    use crate::loss::F3dLossCode;
    for (form, further, named) in [
        ("109", false, false),
        ("119", true, false),
        ("named 110", false, true),
        ("named 120", true, true),
    ] {
        for (first, second) in [(0, 0), (1, 1), (1, 0), (0, 1)] {
            let tail = reciprocal_hole_tail_with_flags(&[12, 100], further, [first, second]);
            let tail = if named {
                named_reciprocal_hole_tail(tail)
            } else {
                tail
            };
            let bytes = hole_scope_frame(&tail, 9);
            let scope = parse_hole_frame(&bytes).expect("threaded reciprocal Hole");
            let case = format!("{form}, flags {first}, {second}");
            assert_eq!(scope.reciprocal_hole_member_count(), Some(2), "{case}");
            let [first_at, second_at] = scope.reciprocal_hole_suppression_offsets().unwrap();
            let at = |offset: u64| bytes[usize::try_from(offset).unwrap()];
            assert_eq!((at(first_at), at(second_at)), (first, second), "{case}");
            let thread_at = scope.reciprocal_hole_thread_reference_offset().unwrap();
            assert_eq!(
                super::super::shared_frames::marked_record_reference(
                    &bytes,
                    usize::try_from(thread_at).unwrap()
                ),
                Some(100),
                "{case}"
            );
            assert_eq!(
                scope.companion_suppressed,
                Some(crate::records::identity::Located {
                    value: first == 1,
                    offset: first_at,
                }),
                "{case}"
            );
            let loss = super::reciprocal_hole_suppression_loss(&bytes, &scope);
            assert_eq!(
                loss.as_ref().map(|loss| loss.code.clone()),
                (first == 1 && second == 0)
                    .then(|| F3dLossCode::FeatureHoleSuppressionConflict.kind()),
                "{case}"
            );
            let wire = json::to_value(&scope).unwrap();
            assert_eq!(
                json::from_value::<crate::records::feature::scope::DesignParameterScope>(
                    wire.clone()
                )
                .unwrap(),
                scope,
                "{case}"
            );
            let mut moved = wire;
            moved["companion_suppressed"]["offset"] = second_at.into();
            let moved =
                json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved)
                    .unwrap();
            assert_eq!(moved.stored_suppression(), None, "{case}");
            assert_eq!(scope.stored_suppression(), Some(first == 1), "{case}");
        }
    }
}

/// Without a Thread member both flags store the Hole state, so either flag
/// can locate it.
#[test]
fn a_one_member_reciprocal_hole_reads_either_flag() {
    for (first, second) in [(1, 0), (0, 1)] {
        let bytes = hole_scope_frame(
            &reciprocal_hole_tail_with_flags(&[12], false, [first, second]),
            9,
        );
        let scope = parse_hole_frame(&bytes).expect("reciprocal Hole");
        let [first_at, second_at] = scope.reciprocal_hole_suppression_offsets().unwrap();
        assert_eq!(scope.reciprocal_hole_thread_reference_offset(), None);
        assert_eq!(
            scope.companion_suppressed,
            Some(crate::records::identity::Located {
                value: true,
                offset: if first == 1 { first_at } else { second_at },
            })
        );
        assert!(super::reciprocal_hole_suppression_loss(&bytes, &scope).is_some());
        let wire = json::to_value(&scope).unwrap();
        assert_eq!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire).unwrap(),
            scope
        );
    }
}

/// Thread scope `record` with no stored suppression, whose frame starts at
/// `byte_offset`.
fn stateless_thread_scope(
    record: u32,
    byte_offset: u64,
) -> crate::records::feature::scope::DesignParameterScope {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let mut draft = DesignParameterScope::empty(
        &format!("f3d:stream:design-parameter-scope#{byte_offset}"),
        DesignFeatureKind::Thread,
        record,
    )
    .into_draft();
    draft.byte_offset += byte_offset;
    draft.kind_offset += byte_offset;
    draft.feature_ordinal_offset += byte_offset;
    draft.reference_count_offset += byte_offset;
    draft.paired_byte_offset += byte_offset;
    draft.reference_members =
        crate::records::identity::ReferenceRun::located(vec![crate::records::identity::Located {
            value: record,
            offset: 14 + byte_offset,
        }]);
    DesignParameterScope::try_new(draft).unwrap()
}

/// The second flag of a two-member reciprocal tail is the state of the Thread
/// member (f3d.md §3.1): a Thread scope with no stored state takes it, a
/// Thread scope with a stored state keeps that state with a note when the two
/// differ, and a flag whose member names no Thread scope is noted.
#[test]
fn the_thread_member_of_a_reciprocal_hole_takes_or_checks_its_suppression() {
    use crate::loss::F3dLossCode;
    for second in [0, 1] {
        let bytes = hole_scope_frame(
            &reciprocal_hole_tail_with_flags(&[12, 100], false, [0, second]),
            9,
        );
        let hole = parse_hole_frame(&bytes).expect("threaded reciprocal Hole");
        let [_, second_at] = hole.reciprocal_hole_suppression_offsets().unwrap();
        let thread_at = cadmpeg_core::decode::u64_from_index(bytes.len());

        let mut scopes = vec![hole.clone(), stateless_thread_scope(100, thread_at)];
        let mut losses = Vec::new();
        super::bind_reciprocal_hole_thread_suppression(&bytes, &mut scopes, &mut losses);
        assert!(losses.is_empty(), "flag {second}");
        assert_eq!(scopes[0], hole);
        let thread = &scopes[1];
        assert_eq!(
            thread.companion_suppressed,
            Some(crate::records::identity::Located {
                value: second == 1,
                offset: second_at,
            })
        );
        assert_eq!(thread.stored_suppression(), Some(second == 1));
        let wire = json::to_value(thread).unwrap();
        assert_eq!(
            &json::from_value::<crate::records::feature::scope::DesignParameterScope>(wire.clone())
                .unwrap(),
            thread
        );
        let mut moved = wire;
        moved["companion_suppressed"]["offset"] = thread.byte_offset().into();
        assert!(
            json::from_value::<crate::records::feature::scope::DesignParameterScope>(moved)
                .is_err()
        );

        for own in [false, true] {
            let mut thread = stateless_thread_scope(100, thread_at);
            let stored = crate::records::identity::Located {
                value: own,
                offset: thread.feature_ordinal_offset() + 62,
            };
            thread.companion_suppressed = Some(stored);
            let mut scopes = vec![hole.clone(), thread];
            let mut losses = Vec::new();
            super::bind_reciprocal_hole_thread_suppression(&bytes, &mut scopes, &mut losses);
            assert_eq!(scopes[1].companion_suppressed, Some(stored));
            let codes = losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>();
            if own == (second == 1) {
                assert!(codes.is_empty(), "flag {second}, own {own}");
            } else {
                assert_eq!(
                    codes,
                    [F3dLossCode::FeatureThreadSuppressionConflict.kind()],
                    "flag {second}, own {own}"
                );
                assert!(losses[0].message.contains(&format!(
                    "Thread suppression flag {second} at byte {second_at}"
                )));
            }
        }

        for others in [vec![], vec![stateless_thread_scope(101, thread_at)]] {
            let mut scopes = vec![hole.clone()];
            scopes.extend(others);
            let unchanged = scopes.clone();
            let mut losses = Vec::new();
            super::bind_reciprocal_hole_thread_suppression(&bytes, &mut scopes, &mut losses);
            assert_eq!(scopes, unchanged);
            let [loss] = losses.as_slice() else {
                panic!("one unbound Thread flag");
            };
            assert_eq!(
                loss.code,
                F3dLossCode::FeatureThreadSuppressionUnbound.kind()
            );
            assert!(loss.message.contains(&format!(
                "Thread suppression flag {second} at byte {second_at} for record 100"
            )));
        }
    }
}

#[test]
fn reciprocal_hole_tail_needs_its_own_members_and_companion_chain() {
    assert!(parse_hole_scope(&reciprocal_hole_tail(&[13], false, false)).is_none());
    assert!(parse_hole_scope(&reciprocal_hole_tail(&[12, 12], false, false)).is_none());
    assert!(parse_hole_scope(&reciprocal_hole_tail(&[12, 100, 101], false, false)).is_none());
    let mut wrong_thread_companion = reciprocal_hole_tail(&[12, 100], false, false);
    wrong_thread_companion[42..46].copy_from_slice(&101u32.to_le_bytes());
    assert!(parse_hole_scope(&wrong_thread_companion).is_none());
    let one_member = reciprocal_hole_tail(&[12], false, false);
    for (at, value) in [
        (27, 1),
        (29, 1),
        (30, 7),
        (41, 2),
        (62, 0),
        (74, 1),
        (75, 0),
        (86, 0),
        (97, 1),
    ] {
        let mut invalid = one_member.clone();
        invalid[at] = value;
        assert!(parse_hole_scope(&invalid).is_none(), "byte {at}");
    }
    let mut short = one_member.clone();
    short.pop();
    assert!(parse_hole_scope(&short).is_none());
    let mut suppressed = reciprocal_hole_tail(&[12], false, true);
    suppressed[42..46].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_hole_scope_in_state(&suppressed, u32::MAX).is_some());
    suppressed.extend_from_slice(&[0, 0]);
    assert!(parse_hole_scope_in_state(&suppressed, u32::MAX).is_none());
    let exact = reciprocal_hole_tail(&[12], false, false);
    assert_eq!(super::reciprocal_hole_tail(&exact, 12), Some(42));
    let mut long = exact;
    long.extend_from_slice(&[0, 0]);
    assert_eq!(super::reciprocal_hole_tail(&long, 12), None);
}

#[test]
fn scope_class_type_selects_hole_and_preserves_the_display_name() {
    use std::io::{Cursor, Write};

    use crate::records::entity_header::SegmentType;
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::zip_fixture::with_scan;

    let mut bytes = Vec::new();
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"256");
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 10]);
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.push(1);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 6]);
    bytes.extend_from_slice(&u32::MAX.to_le_bytes());
    lp_utf16(&mut bytes, "Perçage");
    let mut tail = [0; 78];
    tail[..4].copy_from_slice(&1u32.to_le_bytes());
    tail[31..35].copy_from_slice(&u32::MAX.to_le_bytes());
    bytes.extend_from_slice(&tail);
    bytes.extend_from_slice(&3u32.to_le_bytes());
    bytes.extend_from_slice(b"257");
    bytes.extend_from_slice(&1u32.to_le_bytes());

    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    let row = crate::design::test_support::design_type(
        "1C037A07-4A15-43F6-ABFC-BBF61B9038D4",
        None,
        1,
        "Fusion",
        vec![1],
    );
    let types = [SegmentType::try_new(
        crate::ids::native_design_type_id("FusionAssetName[Active]/Design1/MetaStream.dat", 0),
        row,
    )
    .unwrap()];
    with_scan(&archive, |scan| {
        for type_rows in [&types[..], &[][..]] {
            let scopes = super::decode_parameter_scopes(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                scan,
                &super::ParameterScopeSources {
                    types: type_rows,
                    ..Default::default()
                },
            )
            .unwrap()
            .scopes;
            assert_eq!(scopes.len(), 1);
            let scope = &scopes[0];
            if type_rows.is_empty() {
                assert!(matches!(scope.kind(), DesignFeatureKind::Native(_)));
                assert_eq!(scope.kind_name(), "Perçage");
                assert_eq!(scope.source_kind, None);
            } else {
                assert_eq!(scope.kind(), DesignFeatureKind::Hole);
                assert_eq!(scope.source_kind.as_deref(), Some("Perçage"));
                let mut english = scope.clone().into_draft();
                english.frame_length -= 6;
                english.feature_ordinal_offset -= 6;
                english.paired_byte_offset -= 6;
                english.previous_history_state_id_offset = english
                    .previous_history_state_id_offset
                    .map(|offset| offset - 6);
                let english = DesignParameterScope::try_new(english).unwrap();
                assert_eq!(
                    super::compare_scope_variant_payloads(
                        &cadmpeg_core::decode::test_support::service_decode_context(),
                        scope,
                        &english,
                    )
                    .unwrap(),
                    super::EnvelopeComparison::Equivalent
                );
            }
            assert_eq!(scope.source_kind_name(), "Perçage");
            assert_eq!(
                super::parameter_scope_payload_length(scope),
                Some(scope.frame_length() - 14)
            );
            let wire = json::to_string(scope).unwrap();
            let restored: DesignParameterScope = serde_json::from_str(&wire).unwrap();
            assert_eq!(&restored, scope);
            let mut wrong_width: serde_json::Value = serde_json::from_str(&wire).unwrap();
            wrong_width["source_kind"] = "Perçages".into();
            assert!(json::from_value::<DesignParameterScope>(wrong_width).is_err());
        }
    });
}

#[test]
fn listed_type_guid_family_wins_over_stored_name() {
    use crate::records::feature::scope::DesignFeatureKind;

    let fillet = Some(&DesignFeatureKind::Fillet);
    assert_eq!(
        super::scope_feature_kind("Raccordo", fillet),
        Some(DesignFeatureKind::Fillet)
    );
    assert_eq!(
        super::scope_feature_kind("Thread", fillet),
        Some(DesignFeatureKind::Fillet)
    );
    assert_eq!(
        super::scope_feature_kind("Congé", fillet),
        Some(DesignFeatureKind::Fillet)
    );
    assert_eq!(
        super::scope_feature_kind("Thread", None),
        Some(DesignFeatureKind::Thread)
    );
    assert_eq!(
        super::scope_feature_kind("Perçage", None),
        DesignFeatureKind::try_from("Perçage".to_owned()).ok()
    );
    for shared in [
        "D57B1A22-9D5A-4D7D-A909-E08C579612CA",
        "7AFA0A65-B53C-472C-ACA4-5C7C0A65001C",
    ] {
        assert_eq!(super::family::from_type_guid(shared), None);
        assert_eq!(
            super::scope_feature_kind("CutPaste", super::family::from_type_guid(shared).as_ref()),
            DesignFeatureKind::try_from("CutPaste".to_owned()).ok()
        );
    }
    assert_eq!(
        super::scope_feature_kind(
            "MoveBody",
            super::family::from_type_guid("74479086-4D54-4F6B-9A6A-0804C300DA08").as_ref()
        ),
        Some(DesignFeatureKind::Move)
    );
    assert_eq!(
        super::family::from_type_guid("1c037a07-4a15-43f6-abfc-bbf61b9038d4"),
        Some(DesignFeatureKind::Hole)
    );
}

#[test]
fn the_mirror_class_guid_selects_the_mirror_family_for_any_stored_name() {
    use crate::records::feature::scope::DesignFeatureKind;

    let mirror = super::family::from_type_guid("d1728651-3640-4ccf-8083-af7703013978");
    assert_eq!(mirror, Some(DesignFeatureKind::Mirror));
    for stored in ["Mirror", "Symétrie", "Mirror\u{1d510}", "Thread"] {
        assert_eq!(
            super::scope_feature_kind(stored, mirror.as_ref()),
            Some(DesignFeatureKind::Mirror)
        );
    }
    assert!(matches!(
        super::scope_feature_kind("Symétrie", None),
        Some(DesignFeatureKind::Native(_))
    ));
    assert_eq!(
        crate::design::design_feature_family(&DesignFeatureKind::Mirror),
        Some(crate::design::DesignFeatureFamily::Mirror)
    );
}

#[test]
fn the_replace_face_class_guid_selects_replace_face_for_any_stored_name() {
    use crate::records::feature::scope::DesignFeatureKind;

    let replace = super::family::from_type_guid("8bd31492-18f4-45c9-8512-d720ccfc2450");
    assert_eq!(replace, Some(DesignFeatureKind::ReplaceFace));
    for stored in ["ReplaceFace", "RemplacerLaFace"] {
        assert_eq!(
            super::scope_feature_kind(stored, replace.as_ref()),
            Some(DesignFeatureKind::ReplaceFace)
        );
    }
}

#[test]
fn the_ruled_surface_class_guid_selects_surface_ruled_for_any_stored_name() {
    use crate::records::feature::scope::DesignFeatureKind;

    let ruled = super::family::from_type_guid("bb4edd5d-0be0-4e13-b667-365b7c99c972");
    assert_eq!(ruled, Some(DesignFeatureKind::SurfaceRuled));
    for stored in ["SurfaceRuled", "SurfaceR\u{e9}gl\u{e9}e"] {
        assert_eq!(
            super::scope_feature_kind(stored, ruled.as_ref()),
            Some(DesignFeatureKind::SurfaceRuled)
        );
    }
}

#[test]
fn the_modify_class_guid_selects_the_modify_family() {
    use crate::records::feature::scope::DesignFeatureKind;

    let modify = super::family::from_type_guid("DDB7BC00-2E41-4BC1-8DA1-A0F104A67E71");
    assert_eq!(modify, Some(DesignFeatureKind::Modify));
    assert_eq!(
        super::scope_feature_kind("Ändern", modify.as_ref()),
        Some(DesignFeatureKind::Modify)
    );
    assert_eq!(
        super::scope_feature_kind("Modify", None),
        Some(DesignFeatureKind::Modify)
    );
}

#[test]
fn unassigned_extrude_extent_retains_scope_with_a_loss() {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#60",
        DesignFeatureKind::Extrude,
        60,
    );
    let loss = super::extrude_extent_native_loss(&scope).unwrap();
    assert_eq!(loss.code.local_code(), "feature.extrude-extent-native");
    let sketch = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#70",
        DesignFeatureKind::Sketch,
        70,
    );
    assert!(super::extrude_extent_native_loss(&sketch).is_none());
}

#[test]
fn a_scanned_count_whose_table_overflows_is_rejected_not_fatal() {
    // An exact table: four count bytes, then two 11-byte entries.
    assert!(reference_table_ends_at(100, 2, 11, 126));
    assert!(!reference_table_ends_at(100, 3, 11, 126));
    assert!(!reference_table_ends_at(100, 0, 11, 104));
    // Arbitrary bytes read as a count overflow `count * stride` (on a 32-bit
    // target, any u32 above `usize::MAX / stride`): that offset is not the
    // table, so the scan goes on instead of abandoning the scope.
    assert!(!reference_table_ends_at(100, usize::MAX, 11, 126));
    assert!(!reference_table_ends_at(usize::MAX - 2, 1, 11, 126));
    let wide = usize::MAX / 11 + 1;
    assert!(!reference_table_ends_at(100, wide, 11, 126));
}

#[test]
fn the_derived_base_class_guid_selects_the_derived_base_family() {
    use crate::records::feature::derived_base::{is_derived_base, TYPE_GUID};
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

    let derived = super::family::from_type_guid(TYPE_GUID);
    assert_eq!(
        derived,
        Some(DesignFeatureKind::native("Derived Base Feature"))
    );
    let localised =
        super::scope_feature_kind("Fonction de base dérivée", derived.as_ref()).unwrap();
    assert_eq!(localised, DesignFeatureKind::native("Derived Base Feature"));
    let scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#6",
        localised,
        6,
    );
    assert!(is_derived_base(&scope));
}

#[test]
fn a_mesh_operation_class_guid_selects_its_family() {
    use crate::records::feature::scope::DesignFeatureKind;

    let section = super::family::from_type_guid("8FFFCBD2-7102-4A62-BCA0-8229A3C3B9DB");
    assert_eq!(section, Some(DesignFeatureKind::native("MeshSection")));
    assert_eq!(
        super::scope_feature_kind("SectionDuMaillage", section.as_ref()),
        Some(DesignFeatureKind::native("MeshSection"))
    );
    assert_eq!(
        super::family::from_type_guid("68691143-5ee3-428e-9cd3-f728e4718559"),
        Some(DesignFeatureKind::native("MeshRepair"))
    );
}

#[test]
fn only_the_class_guid_selects_the_path_pattern_family() {
    use crate::records::feature::scope::DesignFeatureKind;

    let path_pattern = super::family::from_type_guid("B0B3D9E5-1C25-47BC-ABCD-E723F193DF1B");
    assert_eq!(path_pattern, Some(DesignFeatureKind::PathPattern));
    assert_eq!(
        super::scope_feature_kind("Rés. traj.", path_pattern.as_ref()),
        Some(DesignFeatureKind::PathPattern)
    );
    assert_eq!(
        super::scope_feature_kind("PathPattern", None),
        Some(DesignFeatureKind::native("PathPattern"))
    );
}

#[test]
fn sketch_scope_binding_selects_the_container_shared_with_its_placement() {
    use crate::records::entity_header::{
        DesignEntityHeader, DesignEntityRegistration, DESIGN_MODULE_SKETCH,
    };
    use crate::records::identity::ReferenceRun;
    use crate::test_support::{indexed_header, push_reference_u64};
    let stream = "f3d:Design/BulkStream.dat";
    let entities = [173u32, 174].map(|suffix| DesignEntityHeader {
        id: format!("{stream}:design-entity-header#{suffix}"),
        byte_offset: u64::from(suffix),
        entity_id: format!("0_{suffix}").try_into().unwrap(),
        class_tag: "281".to_owned().try_into().unwrap(),
        optional_slot_present: false,
        registration: DesignEntityRegistration::new(
            Some(DESIGN_MODULE_SKETCH.to_owned()),
            None,
            ReferenceRun::unlocated(Vec::new()),
        )
        .unwrap(),
    });
    let typed = |bytes: &mut Vec<u8>, suffix: u32| {
        bytes.push(1);
        bytes.extend_from_slice(&u64::from(suffix).to_le_bytes());
        bytes.extend_from_slice(&36u32.to_le_bytes());
        bytes.extend_from_slice(b"44A64366-4BD3-4B24-881A-F94C206E8F2D");
        bytes.extend_from_slice(&[0, 0]);
    };
    for selected in [173u32, 174] {
        let mut bytes = Vec::new();
        push_reference_u64(&mut bytes, 173);
        typed(&mut bytes, 174);
        typed(&mut bytes, 185);
        let frame_end = bytes.len();
        indexed_header(&mut bytes, *b"356", 185);
        bytes.extend_from_slice(&[0; 10]);
        typed(&mut bytes, selected);
        bytes.resize(frame_end + 201, 0);
        indexed_header(&mut bytes, *b"259", 185);
        let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
        let (entity, at) = super::sketch_scope_entity(
            &bytes,
            &bytes[..frame_end],
            177,
            stream,
            &entities,
            &records,
        )
        .expect("shared container binding");
        assert_eq!(entity.entity_id.suffix(), u64::from(selected));
        assert_eq!(at, if selected == 173 { 1 } else { 12 });
        let mut typed_frame = Vec::new();
        typed(&mut typed_frame, selected);
        typed(&mut typed_frame, 185);
        let (entity, at) =
            super::sketch_scope_entity(&bytes, &typed_frame, 177, stream, &entities, &records)
                .expect("typed container and placement binding");
        assert_eq!(entity.entity_id.suffix(), u64::from(selected));
        assert_eq!(at, 1);
        let (entity, at) =
            super::sketch_scope_entity(&bytes, &bytes[..62], 177, stream, &entities, &records)
                .expect("plain container binding");
        assert_eq!(entity.entity_id.suffix(), 173);
        assert_eq!(at, 1);
    }
}

#[test]
fn a_malformed_rectangular_pattern_is_a_local_loss() {
    let mut losses = Vec::new();
    let construction = super::rectangular_construction_or_native(
        Err(cadmpeg_core::CodecError::malformed(
            "direction records must use the same distance representation",
        )),
        "f3d:scope#10",
        &mut losses,
    )
    .unwrap();
    assert!(construction.is_none());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::F3dLossCode::FeatureRectangularPatternConstructionNative.kind()
    );
    assert!(
        super::rectangular_construction_or_native(Ok(None), "f3d:scope#11", &mut losses).is_ok()
    );
    assert_eq!(losses.len(), 1);
}

#[test]
fn rectangular_pattern_recovery_preserves_file_level_errors() {
    let mut losses = Vec::new();
    let error = super::rectangular_construction_or_native(
        Err(cadmpeg_core::CodecError::WrongFormat("source".into())),
        "f3d:scope#10",
        &mut losses,
    )
    .unwrap_err();
    assert!(matches!(error, cadmpeg_core::CodecError::WrongFormat(reason) if reason == "source"));
    assert!(losses.is_empty());
}

#[test]
fn integer_offsets_are_locations_and_float_offsets_stay_compared() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let stripped = |mut value: serde_json::Value| {
        super::strip_scope_variant_provenance(&ctx, &mut value, false).unwrap();
        value
    };
    let standard = |offset: u64| {
        cadmpeg_core::json!({"hole_extent": {"standard": {
            "offset": offset, "standard": "ISO", "fit": "Normal",
            "size": "M6", "fastener": "Socket head cap screw"}}})
    };
    assert_eq!(stripped(standard(120)), stripped(standard(480)));
    let alignment = |x: f64| cadmpeg_core::json!({"alignment": {"offset": [x, 0.0, 0.0]}});
    assert_ne!(stripped(alignment(1.0)), stripped(alignment(2.0)));
}

#[test]
fn reciprocal_hole_envelopes_compare_their_suppression_flags() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    for members in [&[12][..], &[12, 100][..]] {
        for further in [false, true] {
            let active = parse_hole_scope(&reciprocal_hole_tail(members, further, false)).unwrap();
            let suppressed =
                parse_hole_scope(&reciprocal_hole_tail(members, further, true)).unwrap();
            assert_eq!(active.history_state_id(), Some(9));
            assert_eq!(suppressed.previous_history_state_id(), Some(8));
            assert_eq!(
                super::compare_scope_variant_payloads(&ctx, &active, &suppressed).unwrap(),
                super::EnvelopeComparison::StateBytes
            );
        }
    }
}

/// Two envelopes of one reciprocal Hole that differ only in their suppression
/// flags keep the later envelope with its own flag and its location, whichever
/// envelope is primary-indexed and also where both bind to one ASM transition,
/// and one note names both flags.
#[test]
fn reciprocal_hole_envelopes_that_differ_only_in_their_flags_keep_the_later() {
    use super::{admit_history_bound_scope_variants, SupersededScopeEnvelopes};
    use crate::design::test_support::indexed_record_offsets_for_test;
    use crate::test_support::history::{history, linked_state};

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[0], &arena, &policy)
        .expect("test decode context");
    let bound = [history(
        "history".into(),
        0,
        None,
        false,
        vec![linked_state(9, Some(8)), linked_state(8, None)],
    )];
    let closing_header = 11;
    for flags in [[[0, 0], [1, 1]], [[1, 1], [0, 0]], [[0, 0], [0, 1]]] {
        let tails = flags.map(|pair| reciprocal_hole_tail_with_flags(&[12], false, pair));
        let frames = [&tails[0], &tails[1]].map(|tail| hole_scope_frame(tail, 9));
        let bytes = frames.concat();
        let records = indexed_record_offsets_for_test(&bytes);
        let scopes = [0, frames[0].len()].map(|start| {
            let mut scope = super::parse_parameter_scope(
                &bytes,
                &records,
                12,
                &"300".to_owned().try_into().unwrap(),
                cadmpeg_core::decode::u64_from_index(start),
            )
            .unwrap()
            .expect("reciprocal Hole envelope");
            scope.id = format!("f3d:stream:design-parameter-scope#{start}");
            scope
        });
        let later_at = scopes[1].byte_offset();
        let later_tail_at = bytes.len() - closing_header - tails[1].len();
        let flag_at = if flags[1] == [0, 1] { 73 } else { 28 };
        let suppressed = |pair: [u8; 2]| u8::from(pair.contains(&1));
        assert_eq!(
            scopes[1].companion_suppressed,
            Some(crate::records::identity::Located {
                value: flags[1].contains(&1),
                offset: cadmpeg_core::decode::u64_from_index(later_tail_at + flag_at),
            }),
            "flags {flags:?}"
        );
        let note = format!(
            "Feature scope f3d:stream:design-parameter-scope#{later_at} (record 12): the decoder kept companion suppression flag={} from its later envelope at byte {later_at} (open item DR-1005). 1 other envelope(s) store different flags, which were not decoded: at byte 0, companion suppression flag={}.",
            suppressed(flags[1]),
            suppressed(flags[0]),
        );
        let primaries = [None, Some(0), Some(later_at)].map(|primary_at| (primary_at, &[][..]));
        for (primary_at, histories) in primaries.into_iter().chain([(None, &bound[..])]) {
            let mut variants = scopes.to_vec();
            let primary = primary_at
                .map(|at| ("f3d:stream".to_owned(), at))
                .into_iter()
                .collect::<std::collections::HashSet<_>>();
            let superseded =
                admit_history_bound_scope_variants(&ctx, &mut variants, histories, &primary)
                    .expect("the document decodes");
            let [kept] = variants.as_slice() else {
                panic!("one retained envelope")
            };
            let case = format!(
                "flags {flags:?}, primary {primary_at:?}, histories {}",
                histories.len()
            );
            assert_eq!(kept.byte_offset(), later_at, "{case}");
            assert_eq!(
                kept.companion_suppressed, scopes[1].companion_suppressed,
                "{case}"
            );
            assert_eq!(kept.tail_flags, None, "{case}");
            assert_eq!(
                superseded,
                SupersededScopeEnvelopes {
                    primary_indexed: 0,
                    tail_flags: vec![note.clone()],
                },
                "{case}"
            );
        }
    }
}

#[test]
fn parameter_scope_chunked_parallel_matches_single_stream_parse() {
    use crate::test_support::manifest_fixture::write_synthetic_manifests;
    use crate::test_support::zip_fixture::with_scan;
    use std::io::{Cursor, Write};
    let mut bytes = Vec::new();
    for index in 0..72u32 {
        let mut frame =
            marked_named_scope("Combine", &format!("Combine{index:02}"), &[], None, None);
        let rec = (100 + index).to_le_bytes();
        frame[7..11].copy_from_slice(&rec);
        let tail = frame.len() - 4;
        frame[tail..].copy_from_slice(&rec);
        bytes.extend_from_slice(&frame);
    }
    let stored = crate::zip_write::file_options(zip::CompressionMethod::Stored);
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    write_synthetic_manifests(&mut zip, stored);
    zip.start_file("FusionAssetName[Active]/Design1/BulkStream.dat", stored)
        .unwrap();
    zip.write_all(&bytes).unwrap();
    let archive = zip.finish().unwrap().into_inner();
    with_scan(&archive, |scan| {
        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        let sources = super::ParameterScopeSources::default();
        let parallel = super::decode_parameter_scopes_with_mode(
            &ctx,
            scan,
            &sources,
            super::PrereqMode::FullDesign,
        )
        .unwrap();
        let entry = scan
            .entries
            .iter()
            .find(|entry| entry.name == "FusionAssetName[Active]/Design1/BulkStream.dat")
            .unwrap();
        let mut serial = super::read_streams(
            &ctx,
            scan,
            &sources,
            super::PrereqMode::FullDesign,
            &[entry],
        )
        .unwrap();
        serial.scopes.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(parallel.scopes.len(), 72);
        assert_eq!(parallel.scopes, serial.scopes);
        assert_eq!(parallel.losses, serial.losses);
    });
}
