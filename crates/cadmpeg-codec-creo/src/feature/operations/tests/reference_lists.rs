// SPDX-License-Identifier: Apache-2.0

use super::super::{lists, reference_names, FeatureReferenceName};

const EXTRUDE: &[u8] = b"\x14\x05\x03Extrude 1\0\x14\x14\x00";
const SKETCH: &[u8] = b"\x16\x03\x04Sketch 2\0\x16\x16\x00";
const HOLE: &[u8] = b"\x19\x05\x88\x1eHole 2 [1]\0\x19\x19\x08";

/// A list of feature 7 with array class `class`. Every item is an entry with
/// its search keys.
fn list(count: u8, class: u8, items: &[&[u8]]) -> Vec<u8> {
    let mut bytes = vec![0x07, 0xf6, 0xf8, count, 0xf7, class, 0xfb, 0xe3, 0xf7];
    bytes.push(class + 1);
    bytes.extend(items.join(&0xe3));
    bytes.extend([0xf2, 0xf7, class - 1, 0x00, 0xe3, 0xe3]);
    bytes
}

fn three(class: u8) -> Vec<u8> {
    list(
        3,
        class,
        &[
            &[EXTRUDE, b"\xf8\x02\x84\xe3\x84\xe4"].concat(),
            &[SKETCH, b"\x17\x18\xf1\xf7", &[class]].concat(),
            &[HOLE, b"\x19"].concat(),
        ],
    )
}

fn names(payload: &[u8]) -> Vec<(u32, String)> {
    reference_names(payload)
        .into_iter()
        .map(|name| {
            (
                name.feature_id,
                String::from_utf8(name.name_bytes).expect("a UTF-8 name"),
            )
        })
        .collect()
}

fn named(expected: &[(u32, &str)]) -> Vec<(u32, String)> {
    expected
        .iter()
        .map(|(feature, name)| (*feature, (*name).to_owned()))
        .collect()
}

#[test]
fn a_list_names_every_feature_under_the_class_that_the_file_states() {
    for class in [0x2d, 0x46, 0x70] {
        let payload = three(class);
        assert_eq!(
            names(&payload),
            named(&[(3, "Extrude 1"), (4, "Sketch 2"), (2078, "Hole 2 [1]")])
        );
        let records = reference_names(&payload);
        assert_eq!(
            records
                .iter()
                .map(|record| (
                    record.own_reference_id,
                    record.reference_type,
                    record.header_class
                ))
                .collect::<Vec<_>>(),
            [
                (0x14, 5, Some(u32::from(class) + 1)),
                (0x16, 3, None),
                (0x19, 5, None)
            ]
        );
        let first = records.first().expect("the first entry");
        assert_eq!(payload.get(first.offset), Some(&0xf7));
        for (record, stored) in records.iter().skip(1).zip([SKETCH, HOLE]) {
            assert!(payload
                .get(record.offset..)
                .is_some_and(|rest| rest.starts_with(stored)));
        }
        assert_eq!(
            records
                .iter()
                .map(FeatureReferenceName::selects_operation)
                .collect::<Vec<_>>(),
            [class == 0x70, false, false]
        );
    }
}

#[test]
fn a_list_that_breaks_off_keeps_the_entries_that_closed() {
    let whole = three(0x2d);
    let second = whole
        .windows(SKETCH.len())
        .position(|window| window == SKETCH)
        .expect("the second entry");
    let cut = whole
        .get(..second + SKETCH.len() - 2)
        .expect("a cut second entry");
    assert_eq!(names(cut), named(&[(3, "Extrude 1")]));
    assert!(lists::entries(cut, 7).is_empty());
    assert_eq!(lists::incomplete(cut), 1);
    assert_eq!(lists::incomplete(&whole), 0);

    let mut mismatched = whole.clone();
    *mismatched
        .get_mut(second + SKETCH.len() - 2)
        .expect("the closing identifier") = 0x15;
    assert_eq!(names(&mismatched), named(&[(3, "Extrude 1")]));

    let mut short = whole;
    *short.get_mut(3).expect("the count") = 4;
    assert_eq!(names(&short).len(), 3);
    assert!(lists::entries(&short, 7).is_empty());
    assert_eq!(lists::incomplete(&short), 1);
}

#[test]
fn a_count_larger_than_the_section_opens_no_list() {
    let mut payload = three(0x2d);
    payload.splice(3..4, [0xbf, 0xff]);
    assert_eq!(names(&payload), named(&[(3, "Extrude 1")]));
    assert!(lists::entries(&payload, 7).is_empty());
}

#[test]
fn closing_identifiers_that_differ_from_the_entry_name_nothing() {
    for closes in [b"\x14\x15", b"\x15\x14", b"\x15\x15"] {
        let entry = [b"\x14\x05\x03Extrude 1\0".as_slice(), closes, b"\x00"].concat();
        assert!(names(&list(1, 0x2d, &[&entry])).is_empty());
    }
}

#[test]
fn an_entry_needs_a_list_or_a_class_header() {
    assert!(names(&[b"\xe3".as_slice(), HOLE, b"\xe3"].concat()).is_empty());
    for (class, selects) in [(0x31, false), (0x71, true)] {
        let payload = [[0x00, 0xf7, class].as_slice(), HOLE].concat();
        assert_eq!(names(&payload), named(&[(2078, "Hole 2 [1]")]));
        assert!(reference_names(&payload)
            .iter()
            .all(|name| name.offset == 1 && name.selects_operation() == selects));
    }
}

#[test]
fn an_entry_without_a_feature_holds_its_place_in_the_list() {
    const RESERVED: &[u8] = b"\xf5\x96\x92\x62\x00\x00\xf5\x96\x92\xf5\x96\x92\x00\xf8\x01\x14";
    let payload = list(3, 0x2d, &[EXTRUDE, RESERVED, HOLE]);
    assert_eq!(
        names(&payload),
        named(&[(3, "Extrude 1"), (2078, "Hole 2 [1]")])
    );
    let entries = lists::entries(&payload, 7);
    assert_eq!(
        entries
            .iter()
            .map(|entry| (entry.entity, entry.kind, entry.feature))
            .collect::<Vec<_>>(),
        [(0x14, 5, 3), (0x1692, 0x62, 0), (0x19, 5, 2078)]
    );
}

#[test]
fn only_a_reserved_entry_has_reserved_search_keys() {
    let reserved = |keys: &[u8]| {
        let entry = b"\xf5\x90\x11\x62\x00\x00\xf5\x90\x11\xf5\x90\x11\x40";
        [entry.as_slice(), keys].concat()
    };
    let read = |second: &[u8]| {
        let payload = list(3, 0x2d, &[EXTRUDE, second, HOLE]);
        let keys = lists::entries(&payload, 7)
            .into_iter()
            .map(|entry| entry.keys)
            .collect::<Vec<_>>();
        (keys, lists::incomplete(&payload), names(&payload).len())
    };
    for marked in [b"\xf8\x01\xf5\x90\x11".as_slice(), b"\xf5\x90\x11"] {
        assert_eq!(read(&reserved(marked)), (vec![Vec::new(); 3], 0, 2));
    }
    assert_eq!(
        read(&reserved(b"\xf8\x02\x14\xf5\x90\x11")),
        (vec![Vec::new(), vec![0x14], Vec::new()], 0, 2)
    );
    let plain = [SKETCH, b"\xf8\x01\xf5\x90\x11"].concat();
    assert_eq!(read(&plain), (Vec::new(), 1, 2));
}

#[test]
fn search_keys_are_no_entries() {
    let keys = b"\xf8\x04\x8e\xf0\x8e\xf1\x8e\xf2\x8e\xf3\xf1\xf7\x2d";
    let curve = b"\x8e\xf0\x3e\x8e\xecSketch 1\0\x8e\xf0\x8e\xf0\x08";
    let payload = list(2, 0x2d, &[&[EXTRUDE, keys].concat(), curve]);
    assert_eq!(
        names(&payload),
        named(&[(3, "Extrude 1"), (0x0eec, "Sketch 1")])
    );
    assert_eq!(
        lists::entries(&payload, 7)
            .iter()
            .map(|entry| (entry.entity, entry.kind, entry.keys.as_slice()))
            .collect::<Vec<_>>(),
        [
            (0x14, 5, [0x0ef0, 0x0ef1, 0x0ef2, 0x0ef3].as_slice()),
            (0x0ef0, 62, [].as_slice())
        ]
    );
    assert_eq!(lists::entries(&three(0x2d), 7)[1].keys, [0x17, 0x18]);
}

#[test]
fn a_labelled_list_names_its_labelled_and_its_positional_entries() {
    let mut payload = b"\xf6\xe0\x00ref_info_arr\0\xf8\x02\xf7\x2d\xfb\xe3\
\xe0\x01id\0\x06\xe0\x01type\0\x05\xe0\x01feat_id\0\x05\xe0\x0afeat_name\0FRONT\0\
\xe0\x01own_ref_id\0\x06\xe0\x01new_id\0\x06\xe0\x01attributes\0\x06\
\xe0\x01srch_keys\0\xf8\x01\x06\xf1\xf7\x2d\xe3\x02\x05\x01RIGHT\0\x02\x02\x06\x02"
        .to_vec();
    assert_eq!(names(&payload), named(&[(5, "FRONT"), (1, "RIGHT")]));
    assert!(reference_names(&payload)
        .iter()
        .all(|name| name.header_class.is_none()));
    assert_eq!(lists::incomplete(&payload), 0);
    let own = payload
        .windows(b"own_ref_id\0".len())
        .position(|window| window == b"own_ref_id\0")
        .expect("the closing label");
    *payload
        .get_mut(own + b"own_ref_id\0".len())
        .expect("the closing identifier") = 0x07;
    assert!(names(&payload).is_empty());
}
