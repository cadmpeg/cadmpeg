// SPDX-License-Identifier: Apache-2.0
use super::*;

fn table(kind: u8, value: &[u8]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00Sld_LargeText\0\xe3\xe0\x00rsd_main_tbl\0\xe3\xe0\x01size\0\x01\xe0\x00p_set\0\xe3\xe0\x01id\0\xf6\xe0\x01type\0\x02\xe0\x0aname\0\xe1\xe0\x01ui_order_fixed\0\x00\xe0\x00symtbl\0\xf8\x01\xf7\x09\xfb\xe3\xe0\x0aname\0PART_NUMBER\0\xe0\x01sym_class\0\x00\xe0\x01attr\0\x00\xe0\x00value\0\xe2\xe0\x01type\0".to_vec();
    bytes.push(kind);
    let label = match kind {
        0x32 => &b"\xe0\x02value(d_val)\0"[..],
        0x33 => &b"\xe0\x0avalue(s_val)\0"[..],
        0x34 => &b"\xe0\x01value(i_val)\0"[..],
        0x35 => &b"\xe0\x05value(l_val)\0"[..],
        _ => &b"\xe0\x00value(NO_val)\0"[..],
    };
    bytes.extend_from_slice(label);
    bytes.extend_from_slice(value);
    bytes.extend_from_slice(b"\xe0\x00bak_val\0\xe1\xe0\x0adescription\0description\0\xe0\x00sym_rstr\0\xe3\xe0\x01unit_id\0\x0c\xe0\x00sym_bak_rstr\0\xe3\xf7\x13\x63\xe0\x00rsd_shared_tbl\0\xe1");
    bytes
}

#[test]
fn current_values_keep_their_types_and_not_the_backup_unit() {
    for (kind, bytes, expected) in [
        (0x33, &b"part\0"[..], Token::Text(b"part")),
        (
            0x34,
            &b"\xf5\xea\x01\x00\x00"[..],
            Token::Integer(Some(-65_536)),
        ),
        (0x35, &b"\x01"[..], Token::Integer(Some(1))),
        (0x32, &b"\x0e"[..], Token::Real(Some(0.5))),
        (0x3a, &b"\xe2"[..], Token::Open),
    ] {
        let bytes = table(kind, bytes);
        let rows = read(View::over_retained(&bytes)).expect("complete symbol set");
        assert_eq!(rows.len(), 1);
        let row = rows.first().unwrap();
        assert_eq!(row.value, expected);
        assert_eq!(row.unit, Some(12));
        assert_eq!(row.description, b"description");
        assert_eq!((row.owner, row.kind), (None, Some(2)));
    }
}

#[test]
fn missing_rows_wrong_class_and_wrong_set_count_refuse_the_table() {
    let bytes = table(0x33, b"part\0");
    for (needle, replacement) in [
        (&b"size\0\x01"[..], &b"size\0\x02"[..]),
        (&b"symtbl\0\xf8\x01"[..], &b"symtbl\0\xf8\x02"[..]),
        (&b"\xf7\x09\xfb"[..], &b"\xf7\x08\xfb"[..]),
    ] {
        let mut broken = bytes.clone();
        let start = broken
            .windows(needle.len())
            .position(|window| window == needle)
            .unwrap();
        broken
            .get_mut(start..start + needle.len())
            .unwrap()
            .copy_from_slice(replacement);
        assert!(read(View::over_retained(&broken)).is_none());
    }
    assert!(read(View::over_retained(bytes.get(..bytes.len() - 1).unwrap())).is_none());
}
