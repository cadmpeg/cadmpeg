//! A class whose map index is above `0x7ffe` is named by a long tag, `ff 7f` and a u32 with bit
//! 31 set. Each reader takes the long tag of a class where it takes the short one.

use super::super::{chooser_handle, enthandledata, pntpntdist, valg3dim};
use crate::carchive::reader::{Reader, Res};
use crate::test_support::carchive::read_with_classes;
use cadmpeg_test_support::bytes::push_fields;
use std::collections::HashMap;

/// The first class index that a short tag cannot hold is `0x7fff`.
const LONG_INDEX: u32 = 0x8001;
const SHORT_TAG: &str = "u16:0x8001";
const LONG_TAG: &str = "ff 7f u32:0x80008001";

/// The end of `read` and the objects it counted, over `fields` whose `TAG` words name `class`.
fn read_tagged<T>(
    fields: &str,
    tag: &str,
    class: &str,
    read: impl FnOnce(&mut Reader<'_>) -> Res<T>,
) -> (usize, u32) {
    let mut bytes = Vec::new();
    push_fields(&mut bytes, &fields.replace("TAG", tag));
    let class = std::sync::Arc::<str>::from(class);
    let classes = HashMap::from([
        (1, class.clone()),
        (LONG_INDEX, class),
        (2, "moPointBackedUpData_c".into()),
        (3, "moOneContour_c".into()),
    ]);
    let counter = LONG_INDEX + 1;
    read_with_classes(&bytes, classes, counter, None, |reader| {
        reader.objs.insert(5, "moLengthParameter_c".into());
        read(reader).expect("the record");
        (bytes.len() - reader.p, reader.counter - counter)
    })
}

#[test]
fn the_entity_handles_of_a_block_can_have_long_tags() {
    let entry = "TAG 00*20";
    let nested = "TAG 00*10 TAG 00*8";
    let table = format!("00*4 u32:1 {entry} {nested} 00*6 u32:3 u32:1 00*7 u64:9");
    for tag in [SHORT_TAG, LONG_TAG] {
        assert_eq!(
            read_tagged(&table, tag, "sgLineHandle", enthandledata),
            (0, 3)
        );
    }
}

/// The count of the first relation group and its dimension follow the last dimension.
#[test]
fn the_dimension_after_the_last_one_can_have_a_long_tag() {
    let parameter = "02 80 00*24";
    let angle = format!("00*4 {parameter} 00 00 u16:1 TAG 00*8");
    let distance = "00*4 05 00 00 00 00*32 11*32 u16:1 TAG 00*8";
    for (tag, length) in [(SHORT_TAG, 2), (LONG_TAG, 6)] {
        let after = |fields: &str, read: fn(&mut Reader<'_>) -> Res<crate::carchive::reader::V>| {
            read_tagged(fields, tag, "sgPntPntDist", |reader| {
                reader.st.sk.set_dimlast(true);
                read(reader)
            })
            .0
        };
        assert_eq!(after(&angle, valg3dim), 2 + length + 8);
        assert_eq!(after(distance, pntpntdist), 2 + length + 8);
    }
}

/// A dimension's third handle stands before the zero bytes up to the next dimension.
#[test]
fn the_last_handle_of_a_dimension_can_have_a_long_tag() {
    let fields = "00*4 05 00 00 00 00*32 u16:1 u16:1 u16:1 00 00 TAG 00 00 ff*4 00*4 00*40 \
                  ff ff 00 00 0c 00 73 67 50 6e 74 50 6e 74 44 69 73 74 00*8";
    for tag in [SHORT_TAG, LONG_TAG] {
        assert_eq!(
            read_tagged(fields, tag, "sg3DPlaneHandle", pntpntdist),
            (26, 1)
        );
    }
}

#[test]
fn the_handle_of_a_contour_chooser_can_have_a_long_tag() {
    let group = "u32:100001 u16:1 03 80";
    let handle = "TAG 00 00 ff*4 00*4";
    let alone = format!("u16:1 {handle} {group}");
    let paired = format!("u32:1 u16:1 {handle} {group}");
    for tag in [SHORT_TAG, LONG_TAG] {
        for fields in [&alone, &paired] {
            assert_eq!(
                read_tagged(fields, tag, "sgLineHandle", chooser_handle),
                (8, 1)
            );
        }
    }
}
