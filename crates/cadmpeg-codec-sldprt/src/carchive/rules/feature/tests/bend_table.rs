use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::{bend_table_axes, bend_table_head, DISPLAY_LEAD_MARKS};
use crate::test_support::carchive::declaration;
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;

const FIRST_DECLARED: u32 = 0x30;

fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    read_with_classes(bytes, HashMap::new(), FIRST_DECLARED, None, |reader| {
        reader.depth = 2;
        read(reader)
    })
}

fn axis(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [8_u32, 16, 1, count] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(vec![0x3f; 8 * usize::try_from(count).expect("count")]);
    bytes
}

fn axes_part(counts: [u32; 3], path: usize) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1];
    for count in counts {
        bytes.extend(axis(count));
    }
    bytes.extend([0xff, 0xfe, 0xff, u8::try_from(path).expect("path")]);
    bytes.extend(vec![0x41; 2 * path]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.push(1);
    bytes
}

#[test]
fn an_axis_count_that_runs_past_the_stream_is_refused() {
    let mut part = axes_part([2, 3, 4], 0);
    part[3 + 12..3 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(with_reader(&part, |r| bend_table_axes(r, 0)), None);
    let mut second = axes_part([2, 3, 4], 0);
    second[35 + 12..35 + 16].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(with_reader(&second, |r| bend_table_axes(r, 0)), None);
}

#[test]
fn the_reader_keeps_the_file_of_a_bend_table() {
    let mut bytes = axes_part([2, 3, 4], 5);
    let end = bytes.len();
    bytes.extend(declaration("moDisplayRadialDim_c"));
    bytes.extend([0; 16]);
    bytes.extend(DISPLAY_LEAD_MARKS);
    with_reader(&bytes, |reader| {
        assert_eq!(bend_table_head(reader), Ok(Some(24)));
        assert_eq!(reader.p, end);
        assert_eq!(reader.bend_tables, ["\u{4141}".repeat(5)]);
    });
}
