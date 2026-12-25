use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::bend_table_axes;
use crate::test_support::carchive::read_with_classes;
use std::collections::HashMap;

/// The map index that the first declared class takes.
const FIRST_DECLARED: u32 = 0x30;

/// Runs `read` on a reader over `bytes` of a file whose version is not stated.
fn with_reader<T>(bytes: &[u8], read: impl FnOnce(&mut Reader<'_>) -> T) -> T {
    read_with_classes(bytes, HashMap::new(), FIRST_DECLARED, None, |reader| {
        reader.depth = 2;
        read(reader)
    })
}

/// An axis: the 16-byte head and `count` f64 values.
fn axis(count: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    for word in [8_u32, 16, 1, count] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(vec![0x3f; 8 * usize::try_from(count).expect("count")]);
    bytes
}

/// The first part of a bend table: u16 `0`, u8 `1`, three axes with the counts `counts`, a path of `path` units, u32
/// `3` and u8 `1`.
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
