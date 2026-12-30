// SPDX-License-Identifier: Apache-2.0

use super::*;

fn text(kind: u8, value: &str, dimension: Option<u8>) -> Vec<u8> {
    let mut bytes = vec![0xe2, kind];
    bytes.extend_from_slice(value.as_bytes());
    bytes.push(0);
    if let Some(slot) = dimension {
        bytes.extend_from_slice(&[0xf5, 0xeb, 0x80, 0, 0, 0, 0, 0xf7, 0x2b, slot]);
    } else {
        bytes.push(0x10);
    }
    bytes.extend_from_slice(b"\xe2\x10\x10");
    bytes
}

fn row(named: bool, lines: &[Vec<Vec<u8>>], leader: &[u8]) -> Vec<u8> {
    let mut bytes = if named {
        b"\xe3\xe0\x00dtl_named_item\0\xe2\xe0\x00dtl_item\0\xe2\xe0\x0aname\0\xf1Note_1\0\xe0\x01type\0\xf1\x01\xe0\x01attr_arr\0\xf8\x03\x0f\x00\xe4\xe0\x00note_text\0\xe2\xe0\x02wrap_width\0\x18\xe0\x01origin_line\0\xf6\xe0\x00line_array\0".to_vec()
    } else {
        b"\xe3\xe2\xe2\xe1\x01\x0f\x00\xe4\xe2\x18\xf6".to_vec()
    };
    bytes.extend_from_slice(&[
        0xf8,
        u8::try_from(lines.len()).expect("few lines"),
        0xf7,
        0x0b,
        0xfb,
    ]);
    for (i, line) in lines.iter().enumerate() {
        if i > 0 {
            bytes.extend_from_slice(b"\xf3\xf7\x0b");
        }
        bytes.extend_from_slice(&[
            0xe2,
            0xf8,
            u8::try_from(line.len()).expect("few elements"),
            0xf7,
            0x0c,
            0xfb,
        ]);
        for (i, element) in line.iter().enumerate() {
            if i > 0 {
                bytes.extend_from_slice(b"\xf1\xf7\x0c");
            }
            bytes.extend_from_slice(element);
        }
    }
    bytes.extend_from_slice(leader);
    bytes
}

fn absent_leader() -> &'static [u8] {
    b"\xe3\x00\xe3\x0b\x00\xf6\x18\xe5\x00\xe4\xe4\xe4\x00"
}

fn section(count: u8, first: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00p_notes\0\xe3\xe0\x00notes\0".to_vec();
    bytes.extend_from_slice(&[0xf8, count, 0xf7, 2, 0xfb, 0xe1]);
    bytes.extend_from_slice(first);
    bytes.extend_from_slice(tail);
    bytes.push(0xf3);
    bytes
}

#[test]
fn notes_keep_all_lines_and_displayed_dimension_slots() {
    let first = row(
        true,
        &[
            vec![
                text(0x12, "4X ", None),
                text(0x10, ".03", Some(11)),
                text(0x12, " X ", None),
                text(0x10, ".03", Some(12)),
            ],
            vec![text(0x12, "SECOND LINE", None)],
        ],
        absent_leader(),
    );
    let bytes = section(2, &first, &[]);
    let rows = note_rows(View::over_retained(&bytes))
        .expect("counted Notes array")
        .rows;
    let row = rows.get(&1).expect("slot 1");
    assert_eq!(row.text, "4X .03 X .03\nSECOND LINE");
    assert_eq!(row.dimensions, [11, 12]);
    assert!(!row.unread_dimensions);
    assert_eq!(row.leader, NoteLeader::Absent);
}

#[test]
fn null_slots_keep_later_notes_in_their_own_slots() {
    let first = row(true, &[vec![text(0x12, "FIRST", None)]], absent_leader());
    let second = row(false, &[vec![text(0x12, "SECOND", None)]], absent_leader());
    let mut tail = vec![0xe1, 0xf7, 2];
    tail.extend_from_slice(&second);
    tail.push(0xe1);
    let bytes = section(5, &first, &tail);
    let rows = note_rows(View::over_retained(&bytes))
        .expect("gapped slots")
        .rows;
    assert_eq!(rows.keys().copied().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(rows.get(&3).map(|row| row.text.as_str()), Some("SECOND"));
    let bytes = section(6, &first, &tail);
    assert!(note_rows(View::over_retained(&bytes)).is_none());
}

#[test]
fn one_leader_keeps_its_edge_reference_and_multiple_leaders_are_unread() {
    let mut attached = absent_leader()
        .get(..absent_leader().len() - 1)
        .expect("leader prefix")
        .to_vec();
    attached.extend_from_slice(b"\xf8\x01\xf7\x29\xfb\xe3\xe3\x01\x83\xef");
    assert_eq!(
        leader(View::over_retained(&attached)),
        Some(NoteLeader::Attached {
            reference_type: 1,
            id: 1007
        })
    );
    let count = attached
        .iter()
        .position(|byte| *byte == 0xf8)
        .expect("leader count")
        .checked_add(1)
        .expect("offset");
    *attached.get_mut(count).expect("count") = 2;
    assert_eq!(leader(View::over_retained(&attached)), None);
    assert_eq!(leader(View::over_retained(b"\xe3\x00\xe3\x0b")), None);
}

#[test]
fn unknown_text_elements_leave_the_note_unread_and_missing_value_owners_are_explicit() {
    let bytes = section(
        2,
        &row(true, &[vec![text(0x11, "UNKNOWN", None)]], absent_leader()),
        &[],
    );
    let table = note_rows(View::over_retained(&bytes)).expect("bounded array");
    assert!(table.rows.is_empty());
    assert_eq!(table.unread_slots, [1]);
    let bytes = section(
        2,
        &row(true, &[vec![text(0x10, ".03", None)]], absent_leader()),
        &[],
    );
    let rows = note_rows(View::over_retained(&bytes))
        .expect("bounded array")
        .rows;
    assert!(rows.get(&1).expect("displayed text").unread_dimensions);
}

#[test]
fn absent_leaders_require_the_stored_zero_marker() {
    assert_eq!(
        leader(View::over_retained(absent_leader())),
        Some(NoteLeader::Absent)
    );
    let mut unknown = absent_leader().to_vec();
    *unknown.last_mut().expect("absent marker") = 1;
    assert_eq!(leader(View::over_retained(&unknown)), None);
}

#[test]
fn symbol_text_elements_and_empty_or_f2_closed_notes_sections_read() {
    let mut symbol = vec![0xe2, 0x88, 0x45, 0xe8];
    symbol.extend_from_slice("⌓".as_bytes());
    symbol.extend_from_slice(&[0, 0xf5, 0xeb, 0x80, 0, 0, 0, 0, 0x0e, 0xe2, 0x10, 0x10]);
    let bytes = section(2, &row(true, &[vec![symbol]], absent_leader()), &[]);
    let table = note_rows(View::over_retained(&bytes)).expect("symbol note table");
    assert!(table.unread_slots.is_empty());
    assert_eq!(table.rows.get(&1).map(|row| row.text.as_str()), Some("⌓"));

    let empty = b"#Notes\n\xe0\x00Sld_Notes\0\xe3\xf1#\n";
    let table = note_rows(View::over_retained(empty)).expect("empty Sld_Notes section");
    assert!(table.rows.is_empty());
    assert!(table.unread_slots.is_empty());

    let null_f2 = b"#Notes\n\xe0\x00Sld_Notes\0\xe3\xe0\x00notes\0\xf8\x01\xf7\x02\xfb\xe1\xf2#\n";
    let table = note_rows(View::over_retained(null_f2)).expect("null f2-closed notes array");
    assert!(table.rows.is_empty());
    assert!(table.unread_slots.is_empty());
}

#[test]
fn typed_081_runs_and_txt_attrib_height_scalars_read() {
    let mut param_run = vec![0xe2, 0x80, 0x81];
    param_run.extend_from_slice(b"10-24\0");
    param_run.extend_from_slice(&[0xf7, 0x10, 0x01, 0xe2, 0x10, 0x10]);

    let mut plain_no_height = vec![0xe2, 0x12];
    plain_no_height.extend_from_slice(b" UNC\0");
    plain_no_height.extend_from_slice(&[0xf7, 0x11, 0xe2, 0x10, 0x10]);

    let mut with_height = vec![0xe2, 0x88, 0x45, 0xe8];
    with_height.extend_from_slice("⌓".as_bytes());
    with_height.extend_from_slice(&[
        0, 0xf5, 0xeb, 0x80, 0, 0, 0, 0, 0x24, 0xf7, 0x10, 0x00, 0x0c, 0x9a, 0xe2, 0x10, 0x10,
    ]);

    let bytes = section(
        2,
        &row(
            true,
            &[vec![param_run, plain_no_height, with_height]],
            absent_leader(),
        ),
        &[],
    );
    let table = note_rows(View::over_retained(&bytes)).expect("0x81 and height scalar table");
    assert!(table.unread_slots.is_empty());
    let row = table.rows.get(&1).expect("slot 1");
    assert_eq!(row.text, "10-24 UNC⌓");
    assert!(row.dimensions.is_empty());
    assert!(!row.unread_dimensions);
}
