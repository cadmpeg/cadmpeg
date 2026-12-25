// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::View;

use super::{config_names, frame_scalar, frame_slots, member_table, MemberKind, RowFault};
use crate::test_support::members_table;

fn scalar(bytes: &[u8]) -> Option<(f64, usize)> {
    let mut view = View::over_retained(bytes);
    let head = view.u8()?;
    let value = frame_scalar(head, &mut view)?;
    Some((value, view.position()))
}

fn bits(bytes: &[u8]) -> Option<(u64, usize)> {
    scalar(bytes).map(|(value, end)| (value.to_bits(), end))
}

#[test]
fn single_byte_constants() {
    assert_eq!(scalar(&[0x0f]), Some((1.0, 1)));
    assert_eq!(scalar(&[0x10]), Some((-1.0, 1)));
    assert_eq!(scalar(&[0x18]), Some((0.0, 1)));
    assert_eq!(bits(&[0x04]), Some((0x3fef_ffff_ffff_ffff, 1)));
}

#[test]
fn constant_forms_replace_trailing_bytes() {
    assert_eq!(bits(&[0x00, 0x10, 0x02]), Some((0xbff0_0000_0000_0002, 3)));
    assert_eq!(
        bits(&[0x01, 0x0f, 0x12, 0x34]),
        Some((0x3ff0_0000_0000_1234, 4))
    );
    assert_eq!(
        bits(&[0x02, 0x04, 0xb8, 0x1d, 0xc2]),
        Some((0x3fef_ffff_ffb8_1dc2, 5))
    );
    assert_eq!(scalar(&[0x00, 0x18, 0x02]), None);
    assert_eq!(scalar(&[0x03, 0x0f, 0, 0, 0, 0]), None);
}

#[test]
fn grouped_lattice_selects_lead_byte_and_form() {
    assert_eq!(
        bits(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]),
        Some((0x3c91_a626_3314_5c07, 8))
    );
    assert_eq!(scalar(&[0x2d, 0x75, 0x40, 0, 0, 0, 0, 0]), Some((340.0, 8)));
    assert_eq!(bits(&[0x42, 0xef, 0xff]), Some((0xbfef_ffff_ffff_ffff, 3)));
    assert_eq!(scalar(&[0x2f, 0x71, 0x80]), Some((280.0, 3)));
    assert_eq!(scalar(&[0x48, 0x76, 0x30]), Some((-355.0, 3)));
    assert_eq!(scalar(&[0x31, 0x59, 0, 0, 0, 0, 0]), Some((100.0, 7)));
    assert_eq!(
        bits(&[0x2b, 0x59, 0, 0, 0, 0, 0, 0]),
        Some((0x3f59_0000_0000_0000, 4))
    );
    assert_eq!(
        bits(&[0x1c, 0x12, 0x34, 0x56]),
        Some((0x3c12_3456_0000_0000, 4))
    );
    assert_eq!(
        bits(&[0x35, 0x12, 0x34, 0x56]),
        Some((0xbc12_3456_0000_0000, 4))
    );
    assert_eq!(
        bits(&[0xeb, 0xbb, 0x1c, 0x8e, 0xe8]),
        Some((0xbb1c_8ee8_0000_0000, 5))
    );
    assert_eq!(
        bits(&[0x01, 0x0c, 0x9b, 0x45]),
        Some((0x3fb9_9999_9999_9b45, 4))
    );
}

#[test]
fn dict_prefixes_select_two_lead_bytes() {
    assert_eq!(
        bits(&[0x7a, 0xff, 0xff, 0xf3, 0xe4, 0xcb, 0x17]),
        Some((0x3fef_ffff_f3e4_cb17, 7))
    );
    assert_eq!(
        bits(&[0xb9, 0xa0, 0x9e, 0x66, 0x4c, 0x72, 0x2c]),
        Some((0xbfe6_a09e_664c_722c, 7))
    );
    assert_eq!(scalar(&[0x8f, 0, 0, 0, 0, 0, 0]), Some((2.5, 7)));
    assert_eq!(
        bits(&[0xa4, 0x01, 0x2b, 0x43, 0x44, 0xf8, 0x31]),
        Some((0xbfc0_012b_4344_f831, 7))
    );
}

#[test]
fn explicit_lead_byte_forms() {
    assert_eq!(
        bits(&[0xea, 0x39, 0x44, 0x00]),
        Some((0x3944_0000_0000_0000, 4))
    );
    assert_eq!(
        bits(&[0xec, 0x39, 0x33, 0x77, 0xce, 0x85, 0x8a, 0x80]),
        Some((0x3933_77ce_858a_8000, 8))
    );
    assert_eq!(
        bits(&[0xed, 0x39, 0x53, 0x77, 0xce, 0x85, 0x8a, 0x5d, 0x48]),
        Some((0x3953_77ce_858a_5d48, 9))
    );
    assert_eq!(
        bits(&[0xee, 0xb9, 0x3f, 0xff]),
        Some((0xb93f_ffff_ffff_ffff, 4))
    );
    assert_eq!(scalar(&[0xee, 0xb9, 0x3f, 0x00]), None);
}

#[test]
fn non_finite_values_are_refused() {
    assert_eq!(scalar(&[0xed, 0x7f, 0xf0, 0, 0, 0, 0, 0, 0]), None);
}

#[test]
fn repeats_copy_the_preceding_slot() {
    let mut slots = [f64::NAN; 3];
    let mut view = View::over_retained(&[0x0f, 0x18, 0xe4]);
    assert_eq!(frame_slots(&mut view, &mut slots), Ok(()));
    assert_eq!(slots, [1.0, 0.0, 0.0]);

    let mut slots = [f64::NAN; 3];
    let mut view = View::over_retained(&[0x10, 0xe5]);
    assert_eq!(frame_slots(&mut view, &mut slots), Ok(()));
    assert_eq!(slots, [-1.0; 3]);
}

#[test]
fn a_repeat_needs_a_preceding_slot_and_room() {
    let mut slots = [0.0; 3];
    assert_eq!(
        frame_slots(&mut View::over_retained(&[0xe4, 0x0f, 0x0f]), &mut slots),
        Err(RowFault::Broken)
    );
    assert_eq!(
        frame_slots(&mut View::over_retained(&[0x0f, 0x18, 0xe5]), &mut slots),
        Err(RowFault::Broken)
    );
}

#[test]
fn a_slot_token_outside_the_slot_table_has_no_reading() {
    for token in [
        &[0x0c][..],
        &[0x00, 0x18, 0x02][..],
        &[0xee, 0xb9, 0x3f, 0x00][..],
        &[0xf0][..],
    ] {
        let mut slots = [0.0; 1];
        assert_eq!(
            frame_slots(&mut View::over_retained(token), &mut slots),
            Err(RowFault::Unread),
            "{token:02x?}"
        );
    }
    let mut slots = [0.0; 1];
    assert_eq!(
        frame_slots(
            &mut View::over_retained(&[0xed, 0x7f, 0xf0, 0, 0, 0, 0, 0, 0]),
            &mut slots
        ),
        Err(RowFault::Broken)
    );
}

#[test]
fn table_rows_decode_in_source_order() {
    let table = member_table(&members_table()).expect("member table");
    assert_eq!(table.offset, 0);
    assert_eq!(table.declared, 3);
    assert_eq!(table.stop, None);
    let rows = table
        .members
        .iter()
        .map(|member| {
            (
                member.id,
                member.kind,
                member.name.as_str(),
                member.frame.expect("placed"),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        rows,
        [
            (
                0x2a,
                MemberKind::Assembly,
                "SUBASM",
                [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
            ),
            (
                0x0a0f,
                MemberKind::Part,
                "BRACKET",
                [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 340.0, 408.0, 0.0]
            ),
            (
                0x0a10,
                MemberKind::Part,
                "BRACKET",
                [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, -355.0, 2.5, 619.0]
            ),
        ]
    );
    assert!(table
        .members
        .iter()
        .all(|member| member.family_name == member.name));
}

#[test]
fn config_names_attach_to_their_component_member_rows() {
    let rows = b"\xe3ConfigName\0\xe2\x33CONFIG_A\0\x2a\x82\x7b\xe1\xe1\x00\xe3ConfigName\0\xe2\x33STALE\0\x2a\x02\xe1\xe1\x00\xe3ConfigName\0\xe2\x33CONFIG_B\0\x8a\x0f\x82\x7b\xe1\xe1\x00";
    let names = config_names(rows);
    assert_eq!(names.len(), 2);
    assert_eq!(names.get(&0x2a).map(String::as_str), Some("CONFIG_A"));
    assert_eq!(names.get(&0x0a0f).map(String::as_str), Some("CONFIG_B"));

    let mut table = members_table();
    table.extend_from_slice(rows);
    let parsed = member_table(&table).expect("member table");
    assert_eq!(parsed.members[0].config_name.as_deref(), Some("CONFIG_A"));
    assert_eq!(parsed.members[1].config_name.as_deref(), Some("CONFIG_B"));
    assert_eq!(parsed.members[2].config_name, None);
}

#[test]
fn row_offsets_move_with_the_table() {
    let mut payload = b"prefix".to_vec();
    payload.extend(members_table());
    let table = member_table(&payload)
        .expect("member table")
        .at(100)
        .expect("offsets");
    assert_eq!(table.offset, 106);
    assert_eq!(
        table.members.first().map(|member| member.offset),
        Some(106 + b"\xe0\x00members\0\xf1\xf8\x03\xf7\x44\xfb\xe3".len())
    );
}

#[test]
fn a_declared_count_that_differs_stops_the_table() {
    let mut payload = members_table();
    payload[b"\xe0\x00members\0\xf1\xf8".len()] = 0x04;
    let table = member_table(&payload).expect("member table");
    assert_eq!(table.members.len(), 3);
    assert_eq!(
        table.stop.map(|stop| (stop.row, stop.reason)),
        Some((
            None,
            "the table ends with a row count that differs from its declared count"
        ))
    );
}

/// The third row's offset and the offset of its `tha_ref` byte.
fn third_row() -> (Vec<u8>, usize, usize) {
    let payload = members_table();
    let third_row = payload
        .windows(2)
        .position(|window| window == [0x8a, 0x10])
        .expect("third row");
    let tha_ref = third_row + 2 + b"\x02BRACKET\0BRACKET\0".len();
    assert_eq!(payload[tha_ref], 0xe1);
    (payload, third_row, tha_ref)
}

#[test]
fn a_row_with_an_unread_value_form_keeps_the_rows_before_it() {
    let (mut payload, third_row, tha_ref) = third_row();
    payload[tha_ref] = 0xf6;
    let table = member_table(&payload).expect("member table");
    assert_eq!(table.members.len(), 2);
    assert_eq!(
        table.stop.map(|stop| (stop.offset, stop.row, stop.reason)),
        Some((
            third_row,
            Some(RowFault::Unread),
            "a positional row holds a value form the row grammar does not read"
        ))
    );
}

#[test]
fn a_row_that_breaks_the_grammar_keeps_the_rows_before_it() {
    let (mut payload, third_row, tha_ref) = third_row();
    payload[tha_ref + 1] = 0xe4;
    let table = member_table(&payload).expect("member table");
    assert_eq!(table.members.len(), 2);
    assert_eq!(
        table.stop.map(|stop| (stop.offset, stop.row, stop.reason)),
        Some((
            third_row,
            Some(RowFault::Broken),
            "a positional row does not match the component row grammar"
        ))
    );
}

#[test]
fn a_payload_without_one_members_field_has_no_table() {
    assert_eq!(member_table(b"no table"), None);
    let mut twice = members_table();
    twice.extend(members_table());
    assert_eq!(member_table(&twice), None);
}

#[test]
fn saved_rows_without_tha_ref_or_element_repeat_read() {
    let mut table = b"\xe0\x00members\0\xf1\xf8\x02\xf7\x44\xfb\xe3".to_vec();
    table.extend_from_slice(b"\xe0\x01id\0\x2a\xe0\x01type\0\x01");
    table.extend_from_slice(b"\xe0\x0aname\0SUBASM\0\xe0\x0afamily_name\0SUBASM\0");
    table.extend_from_slice(b"\xe0\x02e1\0\xf8\x03\x0f\x18\xe4");
    table.extend_from_slice(b"\xe0\x02e2\0\xf8\x03\x18\x0f\x18");
    table.extend_from_slice(b"\xe0\x02e3\0\xf8\x03\x18\xe4\x0f");
    table.extend_from_slice(b"\xe0\x02origin\0\xf8\x03\x18\xe5");
    table.push(0xe3);
    table.extend_from_slice(b"\x8a\x0f\x02BRACKET\0BRACKET\0");
    table.extend_from_slice(b"\x0f\x18\xe4\x18\xe4\x0f\x18\x10\x18");
    table.extend_from_slice(b"\x2d\x75\x40\x00\x00\x00\x00\x00\x2f\x79\x80\x0f");
    table.push(0xf4);
    let parsed = member_table(&table).expect("member table");
    assert_eq!(parsed.stop, None);
    assert_eq!(parsed.members.len(), 2);
    assert_eq!(
        parsed.members[0].frame.expect("placed"),
        [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]
    );
    assert_eq!(parsed.members[1].id, 0x0a0f);
    assert_eq!(
        parsed.members[1].frame.expect("placed"),
        [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, 340.0, 408.0, 1.0]
    );
}

#[test]
fn row_kinds_select_model_extensions() {
    assert_eq!(MemberKind::from_byte(1).extension(), Some("asm"));
    assert_eq!(MemberKind::from_byte(2).extension(), Some("prt"));
    assert_eq!(MemberKind::from_byte(3), MemberKind::Other(3));
    assert_eq!(MemberKind::from_byte(3).extension(), None);
}

#[test]
fn dict_prefixes_follow_the_banded_head_table() {
    for (prefix, value) in [(0x54_u8, 0.18_f64), (0x58, 0.22)] {
        let bytes = value.to_be_bytes();
        let mut token = vec![prefix];
        token.extend_from_slice(&bytes[2..]);
        assert_eq!(scalar(&token), Some((value, 7)));
    }
    assert_eq!(
        bits(&[0xb2, 0x28, 0xc7, 0x31, 0xeb, 0x69, 0x50]),
        Some((0xbfde_28c7_31eb_6950, 7))
    );
}
