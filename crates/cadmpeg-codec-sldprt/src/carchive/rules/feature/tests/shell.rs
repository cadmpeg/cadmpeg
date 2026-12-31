use crate::carchive::rules::feature::shell;
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

fn shell_classes() -> HashMap<u32, std::sync::Arc<str>> {
    [
        (1, "moNodeName_c"),
        (2, "moPMarkRecord_c"),
        (3, "suObList"),
        (4, "moLengthParameter_c"),
    ]
    .into_iter()
    .map(|(index, class)| (index, class.into()))
    .collect()
}

fn solid_body_folder_feature() -> Vec<u8> {
    let mut bytes = b"\xff\xff\x01\x00\x0c\x00moNodeName_c\xff\xfe\xff\x01A\x00".to_vec();
    push_fields(&mut bytes, "00*4 00 00 00 00 u32:7 00*4 ff fe ff 00 00*8");
    bytes.extend([0; 12 + 35]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    let mut tail = vec![0; 64];
    tail[..5].copy_from_slice(&[0x00, 0xff, 0xff, 0x00, 0x00]);
    tail[54..56].copy_from_slice(&[0x02, 0x00]);
    bytes.extend(tail);
    bytes.extend(1u32.to_le_bytes());
    bytes.extend(0u32.to_le_bytes());
    bytes
}

/// A `moShell_c` of a part of `swVersion` 10000: the feature, 58 bytes, a mark record in its id-range form
/// whose empty `suObList` follows the 30 zero bytes at once, `selection` bytes, the thickness with its placement
/// block, a second short placement block, a second empty `suObList` and u16 `0`.
fn shell_stream(selection: &[u8]) -> Vec<u8> {
    shell_with_thickness(selection, &[4, 0x80, 1, 0x80])
}

/// The bytes of [`shell_stream`] with `tags` in front of the name of the thickness.
fn shell_with_thickness(selection: &[u8], tags: &[u8]) -> Vec<u8> {
    let mut bytes = solid_body_folder_feature();
    bytes.truncate(bytes.len() - 8);
    bytes.extend([0; 58]);
    bytes.extend([2, 0x80]);
    for word in [1_u32, 7, 1, 7] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend([0; 16 + 4 + 30]);
    bytes.extend([3, 0x80, 0, 0]);
    bytes.extend(selection);
    bytes.extend(tags);
    bytes.extend([0xff, 0xfe, 0xff, 0x02, b'D', 0, b'1', 0]);
    bytes.extend([0; 4 + 2 + 2]);
    bytes.extend(35_u32.to_le_bytes());
    bytes.extend([0; 4]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0]);
    bytes.extend(0.005_f64.to_le_bytes());
    bytes.extend([0; 23 + 30]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 262]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0; 40]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([4, 0x80, 0, 0, 0, 0, 0, 0]);
    for _ in 0..4 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 20]);
    for _ in 0..2 {
        bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    }
    bytes.extend([0; 12]);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes.extend([0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 1, 0]);
    bytes.extend([3, 0x80, 0, 0, 0, 0]);
    bytes
}

/// The empty list after the mark record is the first list, so the second is not taken for it.
#[test]
fn an_empty_list_after_the_mark_record_of_a_shell_keeps_its_place() {
    let bytes = shell_stream(&[0; 10]);
    let lists = read_with_classes(&bytes, shell_classes(), 20, Some(10000), |reader| {
        reader.open.push(("moShell_c".into(), 0));
        shell(reader).expect("the shell");
        let lists = reader.fillet_lists.iter();
        lists.map(|list| list.members.len()).collect::<Vec<_>>()
    });
    // The list after the mark record and the one after the thickness.
    assert_eq!(lists, [0, 0]);
}

#[test]
fn a_shell_names_the_assumption_on_the_bytes_it_does_not_read() {
    let bytes = shell_stream(&[0; 10]);
    let assumed = read_with_classes(&bytes, shell_classes(), 20, Some(10000), |reader| {
        reader.open.push(("moShell_c".into(), 0));
        shell(reader).expect("the shell");
        let assumptions = reader.layout_assumptions.iter();
        assumptions.filter(|text| text.contains("EV-53")).count()
    });
    assert_eq!(assumed, 1);
}

/// A class that the open bytes declare and its object take map indices, so a later tag names the
/// class it stands for.
#[test]
fn an_object_in_the_open_bytes_of_a_shell_takes_its_map_indices() {
    let counted = |selection: &[u8]| {
        let bytes = shell_stream(selection);
        read_with_classes(&bytes, shell_classes(), 20, Some(10000), |reader| {
            reader.open.push(("moShell_c".into(), 0));
            shell(reader).expect("the shell");
            reader.counter
        })
    };
    let declared = crate::test_support::carchive::inline_declaration("moUnread_c");
    assert_eq!(counted(&declared), counted(&vec![0; declared.len()]) + 2);
}

/// A stream of many objects writes the tags of the thickness and of its name in the long form.
#[test]
fn a_shell_finds_a_thickness_with_long_tags() {
    let long = |index: u8| [0xff, 0x7f, index, 0, 0, 0x80];
    let short = |index: u8| [index, 0x80];
    for tags in [
        [&long(4)[..], &short(1)].concat(),
        [&short(4)[..], &long(1)].concat(),
        [long(4), long(1)].concat(),
    ] {
        let bytes = shell_with_thickness(&[0; 10], &tags);
        let end = read_with_classes(&bytes, shell_classes(), 20, Some(10000), |reader| {
            reader.open.push(("moShell_c".into(), 0));
            shell(reader).map(|_| reader.p)
        });
        assert_eq!(end, Ok(bytes.len()), "{tags:02x?}");
    }
}
