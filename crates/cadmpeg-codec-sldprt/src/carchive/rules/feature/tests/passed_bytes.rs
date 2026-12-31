//! What a rule does with bytes it passes without a layout for them.

use crate::carchive::rules::config::compglobalvar;
use crate::carchive::rules::feature::{
    compositebody, flange_displays, framed_members, sheetmetal, threaddata, BLOB_MARK,
    DISPLAY_LEAD_MARKS,
};
use crate::test_support::carchive::{
    inline_declaration, named_feature_object, read_with, read_with_classes, AFTER_NAMED_OBJECT,
};
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

/// A display dimension of no identifiers and an empty string, with the class tag of index 5.
fn display_object() -> Vec<u8> {
    let mut head = vec![0; 151];
    head[16..16 + DISPLAY_LEAD_MARKS.len()].copy_from_slice(&DISPLAY_LEAD_MARKS);
    let mut bytes = vec![0x05, 0x80];
    bytes.extend(head);
    push_fields(&mut bytes, "u32:0 00*261 ff fe ff 00 00*132 00*6");
    bytes
}

/// A compressed body of no content, as `isblob` finds it, with `lead` before it and the fixed
/// words of a composite curve after it.
fn composite_curve(lead: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(b"x").expect("encode");
    let compressed = encoder.finish().expect("finish");
    let mut bytes = lead.to_vec();
    let held = 24 + u32::try_from(compressed.len()).expect("length");
    bytes.push(0);
    bytes.extend((held + 5).to_le_bytes());
    bytes.push(0);
    bytes.extend(held.to_le_bytes());
    bytes.extend(BLOB_MARK);
    bytes.extend([0; 12]);
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(
        u32::try_from(compressed.len())
            .expect("length")
            .to_le_bytes(),
    );
    bytes.extend(compressed);
    push_fields(&mut bytes, "u32:5 00 00 u32:1 00*12");
    bytes
}

#[test]
fn a_composite_curve_charges_the_unread_bytes_before_its_body() {
    for (lead, charged) in [(&[0; 12][..], 0), (&[0, 0, 7, 0, 9, 0], 1), (&[], 0)] {
        let bytes = composite_curve(lead);
        let assumed = read_with(&bytes, None, |reader| {
            compositebody(reader).expect("the curve");
            assert_eq!(reader.p, bytes.len());
            reader.layout_assumptions.len()
        });
        assert_eq!(assumed, charged, "{lead:?}");
    }
}

/// The block of a weld ends at the next named object. A class that its open bytes declare takes
/// map indices.
#[test]
fn an_object_in_the_open_bytes_of_a_framed_block_takes_its_map_indices() {
    let classes = || HashMap::from([(1, "moNodeName_c".into()), (2, "suObList".into())]);
    let counted = |open: &[u8]| {
        let mut bytes = vec![0; 8];
        bytes.extend(open);
        push_fields(&mut bytes, "00*8 02 80 01 80 ff fe ff 01 61 00 00*16");
        read_with_classes(&bytes, classes(), 3, None, |reader| {
            framed_members(reader, &mut Vec::new(), &[], 512, false).expect("the block");
            assert_eq!(reader.p, bytes.len() - 26);
            reader.counter
        })
    };
    let declared = inline_declaration("moUnread_c");
    assert_eq!(counted(&vec![0; declared.len()]), 3);
    assert_eq!(counted(&declared), 5);
}

/// The object identifier of a thread instance stands before the first string.
#[test]
fn an_object_in_thread_data_takes_its_map_indices() {
    let declared = inline_declaration("moUnread_c");
    let classes = || HashMap::from([(2, "suObList".into())]);
    for (before, after) in [(&declared[..], &[][..]), (&[], &declared)] {
        let mut bytes = vec![0x3f; 16];
        bytes.extend(before);
        push_fields(&mut bytes, "ff fe ff 01 61 00");
        bytes.extend(after);
        push_fields(&mut bytes, "00*8 02 80 00*16");
        let (at, counter) = read_with_classes(&bytes, classes(), 3, None, |reader| {
            threaddata(reader).expect("the thread data");
            (reader.p, reader.counter)
        });
        assert_eq!((bytes.len() - at, counter), (18, 5));
    }
}

/// A rule that searches for its next field passes the bytes before it. A class that those bytes
/// declare takes map indices.
#[test]
fn an_object_before_a_searched_field_takes_its_map_indices() {
    let declared = inline_declaration("moUnread_c");
    for (before, counter) in [(vec![0; declared.len()], 3), (declared, 5)] {
        let mut bytes = vec![0, 0];
        bytes.extend(before);
        push_fields(&mut bytes, "ff fe ff 01 61 00");
        let classes = HashMap::from([(2, "moUnitComponent_c".into())]);
        let counted = read_with_classes(&bytes, classes, 3, None, |reader| {
            compglobalvar(reader).expect("the global variable");
            reader.counter
        });
        assert_eq!(counted, counter);
    }
}

/// A sheet metal feature states the file of its bend table between two display objects.
#[test]
fn a_sheet_metal_feature_keeps_the_file_of_its_bend_table() {
    let mut bytes = named_feature_object(true, false);
    bytes.truncate(bytes.len() - AFTER_NAMED_OBJECT.len());
    bytes.extend(display_object());
    push_fields(&mut bytes, "ff fe ff 01 74 00 01 00 00 00 01 00*8");
    push_fields(
        &mut bytes,
        "ff fe ff 00 ff fe ff 00 ff fe ff 00 ff fe ff 00",
    );
    // A dimension skips to an object within 64 bytes of its end when a string stands there.
    push_fields(&mut bytes, "00*64");
    // The dimensions of one group, and the object that follows them.
    bytes.extend(display_object());
    push_fields(&mut bytes, "01 80 00*16");
    let classes = HashMap::from([
        (1, "moNodeName_c".into()),
        (5, "moDisplayDistanceDim_c".into()),
    ]);
    read_with_classes(&bytes, classes, 6, None, |reader| {
        sheetmetal(reader).expect("the sheet metal feature");
        assert_eq!(reader.bend_tables, ["t"]);
    });
}

/// The bytes between two display objects of a flange have no layout.
#[test]
fn a_flange_charges_the_unread_bytes_between_its_display_objects() {
    for (between, charged) in [(&[0; 6][..], 0), (&[0, 0, 7, 0, 9, 0], 1)] {
        let mut bytes = between.to_vec();
        bytes.extend(display_object());
        push_fields(&mut bytes, "00*64");
        let classes = HashMap::from([(5, "moDisplayDistanceDim_c".into())]);
        let assumed = read_with_classes(&bytes, classes, 6, None, |reader| {
            flange_displays(reader, &mut Vec::new()).expect("the display objects");
            reader.layout_assumptions.len()
        });
        assert_eq!(assumed, charged, "{between:?}");
    }
}
