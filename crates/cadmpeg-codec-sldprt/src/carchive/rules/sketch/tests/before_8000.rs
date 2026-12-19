//! Sketch layouts that swVersion below 8000 writes.

use super::super::{comprefplane, enthandle, pntpntdist, settings_block_length};
use super::*;
use crate::test_support::carchive::declaration;

/// Runs `read` on a reader at `at` of `bytes` for swVersion `version`, with the map counter at 1.
fn with_reader<T>(
    bytes: &[u8],
    at: usize,
    version: u32,
    read: impl FnOnce(&mut Reader<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, at, HashMap::new(), 1, Some(version));
    read(&mut reader)
}

/// Four zero bytes, a settings block of `block` bytes (its head u16 `2` and u16 `1`) and an
/// empty `CString`.
fn settings_block_of(block: usize) -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend([2, 0, 1, 0]);
    bytes.resize(4 + block, 1);
    bytes.extend([0xff, 0xfe, 0xff, 0x00]);
    bytes
}

#[test]
fn the_settings_block_is_shorter_below_swversion_7000() {
    for (version, block) in [(5000, 70), (6000, 74), (7000, 76)] {
        let bytes = settings_block_of(block);
        with_reader(&bytes, 4, version, |reader| {
            assert!(settings_zeros_behind(reader), "{version}");
            assert_eq!(settings_block_length(reader), block, "{version}");
        });
    }
}

#[test]
fn a_settings_block_below_swversion_6000_can_follow_two_zero_bytes() {
    let mut bytes = settings_block_of(70);
    // Two zero bytes between the zero word and the block.
    bytes.insert(4, 0);
    bytes.insert(4, 0);
    with_reader(&bytes, 4, 5000, |reader| {
        assert!(settings_zeros_behind(reader));
        assert_eq!(settings_block_length(reader), 72);
    });
}

#[test]
fn a_short_settings_block_is_not_read_at_swversion_7000() {
    let bytes = settings_block_of(70);
    with_reader(&bytes, 4, 7000, |reader| {
        assert!(!settings_zeros_behind(reader));
    });
}

/// The ten bytes of a handle object after its class: a u16 slot and two u32 `-1`.
fn handle_body() -> Vec<u8> {
    let mut bytes = 3_u16.to_le_bytes().to_vec();
    put_u32(&mut bytes, 0xffff_ffff);
    put_u32(&mut bytes, 0xffff_ffff);
    bytes
}

/// A dimension after its class up to its handles: u32 `0`, a reference to its parameter, u16
/// `0` and a parameter block that lists no operand.
fn dimension_head() -> Vec<u8> {
    let mut bytes = vec![0; 4];
    bytes.extend(1_u16.to_le_bytes());
    bytes.extend([0; 34]);
    bytes
}

/// The bytes a dimension writes after its parameter block where no handle run ends it: the later
/// layout reads them to the next object, the layout below swVersion 8000 reads [`short_tail`].
const LATER_TAIL: usize = 34;

/// The end of a dimension in the later layout: its parameter block and [`LATER_TAIL`] bytes.
fn later_end() -> usize {
    dimension_head().len() + LATER_TAIL
}

/// The tail of a dimension below swVersion 8000, then u16 `7`.
fn short_tail() -> Vec<u8> {
    vec![1, 0, 1, 0, 1, 0, 0, 0, 0, 0, 7, 0]
}

/// [`dimension_head`], a point handle that declares its class, a point handle by that class's
/// tag and [`short_tail`].
fn dimension_with_short_tail() -> Vec<u8> {
    let mut bytes = dimension_head();
    bytes.extend(inline_declaration("sgPointHandle"));
    bytes.extend(handle_body());
    // The reader's counter is 1, so the declaration takes class index 1.
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend(handle_body());
    bytes.extend(short_tail());
    bytes
}

#[test]
fn a_dimension_below_swversion_8000_reads_its_handles_and_short_tail() {
    let bytes = dimension_with_short_tail();
    let end = with_reader(&bytes, 0, 7000, |reader| {
        pntpntdist(reader).expect("dimension");
        reader.p
    });
    assert_eq!(end, bytes.len() - 2);
}

#[test]
fn a_dimension_at_swversion_8000_does_not_read_the_short_tail() {
    let bytes = dimension_with_short_tail();
    let end = with_reader(&bytes, 0, 8000, |reader| {
        pntpntdist(reader).expect("dimension");
        reader.p
    });
    assert_eq!(end, later_end());
}

/// A point handle and an entity handle that declare their classes (indices 1 to 4), a point
/// handle by the first class's tag and a back-reference to the first handle object (index 2).
#[test]
fn a_handle_run_reads_each_class_by_its_own_length_and_index() {
    let mut bytes = dimension_head();
    bytes.extend(inline_declaration("sgPointHandle"));
    bytes.extend(handle_body());
    bytes.extend(inline_declaration("sgEntHandle"));
    bytes.extend(handle_body());
    bytes.extend([0, 0]);
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend(handle_body());
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend(short_tail());
    let end = with_reader(&bytes, 0, 7000, |reader| {
        pntpntdist(reader).expect("dimension");
        reader.p
    });
    assert_eq!(end, bytes.len() - 2);
}

/// Below swVersion 7000 a handle writes its slot and i32 `-1` and no u32 after them.
#[test]
fn a_handle_below_swversion_7000_writes_six_bytes_after_its_class() {
    let mut bytes = dimension_head();
    bytes.extend(inline_declaration("sgPointHandle"));
    bytes.extend(&handle_body()[..6]);
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend(&handle_body()[..6]);
    bytes.extend(short_tail());
    for (version, end) in [(6000, bytes.len() - 2), (7000, later_end())] {
        let read = with_reader(&bytes, 0, version, |reader| {
            pntpntdist(reader).expect("dimension");
            reader.p
        });
        assert_eq!(read, end, "{version}");
    }
}

/// An `sgEntHandle` body below swVersion 7000 writes its slot and two u32 and no u16 `0`.
#[test]
fn an_entity_handle_below_swversion_7000_writes_ten_bytes() {
    let mut bytes = handle_body();
    bytes.extend([0, 0]);
    bytes.extend(7_u16.to_le_bytes());
    for (version, end) in [(6000, 10), (7000, 12)] {
        let read = with_reader(&bytes, 0, version, |reader| {
            enthandle(reader).expect("entity handle");
            reader.p
        });
        assert_eq!(read, end, "{version}");
    }
}

#[test]
fn a_handle_run_below_swversion_7000_reads_an_entity_handle_of_ten_bytes() {
    let mut bytes = dimension_head();
    bytes.extend(inline_declaration("sgPointHandle"));
    bytes.extend(&handle_body()[..6]);
    bytes.extend(inline_declaration("sgEntHandle"));
    bytes.extend(handle_body());
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend(&handle_body()[..6]);
    bytes.extend(short_tail());
    let end = with_reader(&bytes, 0, 6000, |reader| {
        pntpntdist(reader).expect("dimension");
        reader.p
    });
    assert_eq!(end, bytes.len() - 2);
}

/// [`dimension_with_short_tail`] with `words` in place of the tail's three u16 values.
fn dimension_with_tail_words(words: [u16; 3]) -> Vec<u8> {
    let mut bytes = dimension_with_short_tail();
    let tail = bytes.len() - short_tail().len();
    for (i, word) in words.into_iter().enumerate() {
        bytes[tail + 2 * i..tail + 2 * i + 2].copy_from_slice(&word.to_le_bytes());
    }
    bytes
}

#[test]
fn a_short_tail_holds_three_words_from_one_to_three() {
    for words in [
        [1, 1, 1],
        [2, 2, 1],
        [1, 1, 3],
        [1, 3, 1],
        [1, 2, 1],
        [3, 3, 3],
    ] {
        let bytes = dimension_with_tail_words(words);
        let end = with_reader(&bytes, 0, 7000, |reader| {
            pntpntdist(reader).expect("dimension");
            reader.p
        });
        assert_eq!(end, bytes.len() - 2, "{words:?}");
    }
}

#[test]
fn a_short_tail_with_a_word_outside_one_to_three_is_not_read() {
    for words in [[0, 1, 1], [1, 4, 1], [1, 1, 0], [4, 4, 1]] {
        let bytes = dimension_with_tail_words(words);
        let end = with_reader(&bytes, 0, 7000, |reader| {
            pntpntdist(reader).expect("dimension");
            reader.p
        });
        assert_eq!(end, later_end(), "{words:?}");
    }
}

/// A dimension of `class` declared in place, its body as in [`dimension_head`], then a class
/// tag and 40 zero bytes. Returns the bytes and the end of the parameter block.
fn declared_dimension(class: &str) -> (Vec<u8>, usize) {
    let mut bytes = inline_declaration(class);
    bytes.extend(dimension_head());
    let parameter_end = bytes.len();
    bytes.extend(0x8001_u16.to_le_bytes());
    bytes.extend([0; 40]);
    (bytes, parameter_end)
}

#[test]
fn a_circle_dimension_below_swversion_7000_ends_after_its_parameter() {
    let (bytes, parameter_end) = declared_dimension("sgCircleDim");
    for (version, end) in [
        (4700, parameter_end),
        (5000, parameter_end),
        (6000, parameter_end),
        (7000, parameter_end + 34),
    ] {
        let read = with_reader(&bytes, 0, version, |reader| {
            reader.ptr(None).expect("dimension");
            reader.p
        });
        assert_eq!(read, end, "{version}");
    }
}

#[test]
fn a_circle_dimension_below_swversion_7000_followed_by_no_dimension_reads_the_later_tail() {
    let (mut bytes, parameter_end) = declared_dimension("sgCircleDim");
    bytes[parameter_end..parameter_end + 2].copy_from_slice(&[0, 0]);
    let end = with_reader(&bytes, 0, 6000, |reader| {
        reader.ptr(None).expect("dimension");
        reader.p
    });
    assert_eq!(end, parameter_end + 34);
}

#[test]
fn the_last_circle_dimension_of_a_group_below_swversion_7000_ends_before_the_next_count() {
    let (mut bytes, parameter_end) = declared_dimension("sgCircleDim");
    // The next group's count `1` and a dimension's class tag.
    bytes.splice(parameter_end..parameter_end, [1, 0]);
    let end = with_reader(&bytes, 0, 6000, |reader| {
        reader.st.sk.set_dimlast(true);
        reader.ptr(None).expect("dimension");
        reader.p
    });
    assert_eq!(end, parameter_end);
}

#[test]
fn a_point_distance_below_swversion_7000_reads_bytes_after_its_parameter() {
    let (bytes, parameter_end) = declared_dimension("sgPntPntDist");
    let end = with_reader(&bytes, 0, 6000, |reader| {
        reader.ptr(None).expect("dimension");
        reader.p
    });
    assert_eq!(end, parameter_end + 34);
}

/// A `moCompRefPlane_c` body in a file below swVersion 9000: its unit component, feature number
/// `2` and a time stamp, then 46 bytes with two i32 `-12345` at +30, u32 `0` at +38 and
/// `version` at +42, the box form, 25 zero bytes and a class declaration. Returns the bytes and
/// the offset of that declaration.
fn box_plane_before_9000(version: u32) -> (Vec<u8>, usize) {
    let mut bytes = declaration("moUnitComponent_c");
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0; 41]);
    put_u32(&mut bytes, 2);
    put_u32(&mut bytes, 0x402d_aa01);
    let mut lead = vec![0_u8; 30];
    lead[2] = 3;
    lead[6] = 1;
    for _ in 0..2 {
        lead.extend((-12345_i32).to_le_bytes());
    }
    lead.extend([0; 4]);
    lead.extend(version.to_le_bytes());
    bytes.extend(lead);
    put_f64s(
        &mut bytes,
        &[0.0166, -0.0166, 0.028, -0.028, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    );
    bytes.push(0);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 1.0]);
    bytes.extend([0; 25]);
    let end = bytes.len();
    bytes.extend(declaration("moRefPlane_c"));
    (bytes, end)
}

/// Reads [`comprefplane`] from the start of `bytes` for swVersion `version`.
fn read_plane(bytes: &[u8], version: u32) -> (Result<V, Stop>, usize) {
    with_reader(bytes, 0, version, |reader| {
        let plane = comprefplane(reader);
        (plane, reader.p)
    })
}

#[test]
fn a_plane_below_swversion_9000_writes_its_box_after_the_version() {
    let (bytes, end) = box_plane_before_9000(5000);
    for version in [4700, 5000, 6000, 7000, 8000] {
        let (plane, read) = read_plane(&bytes, version);
        let plane = plane.expect("plane");
        assert_eq!(read, end, "{version}");
        assert_eq!(
            plane.get("plane"),
            &V::List([0.0_f64, 0.0, 0.0, 0.0, 0.0, 1.0].map(V::from).to_vec()),
            "{version}"
        );
    }
}

#[test]
fn a_box_after_the_version_is_not_read_from_swversion_9000() {
    let (bytes, _) = box_plane_before_9000(5000);
    assert!(read_plane(&bytes, 9000).0.is_err());
}

#[test]
fn a_box_after_a_word_that_is_no_version_is_not_read() {
    let (bytes, _) = box_plane_before_9000(4321);
    assert!(read_plane(&bytes, 5000).0.is_err());
}

/// A `moCompRefPlane_c` declared in place with the body of [`box_plane_before_9000`], and with
/// eight zero bytes between the version and the box when `gap`.
fn declared_box_plane(gap: bool) -> Vec<u8> {
    let (body, _) = box_plane_before_9000(5000);
    let mut bytes = declaration("moCompRefPlane_c");
    let lead_end = declaration("moUnitComponent_c").len() + 2 + 41 + 8 + 46;
    bytes.extend(&body[..lead_end]);
    if gap {
        bytes.extend([0; 8]);
    }
    bytes.extend(&body[lead_end..]);
    bytes
}

/// Whether the walk keeps a plane object for the plane at the start of `bytes`, and whether a
/// sketch that names that plane resolves it.
fn plane_binds(bytes: &[u8], version: u32) -> (bool, bool) {
    with_reader(bytes, 0, version, |reader| {
        let plane = reader.ptr(None).expect("plane");
        reader.note_sketch_plane(0, &plane);
        (
            !reader.plane_objects.is_empty(),
            reader
                .sketch_planes
                .last()
                .is_some_and(|p| p.plane.is_some()),
        )
    })
}

#[test]
fn a_sketch_naming_a_box_plane_below_9000_keeps_the_plane_object() {
    for version in [5000, 7000, 8000] {
        assert_eq!(
            plane_binds(&declared_box_plane(false), version),
            (true, true),
            "{version}"
        );
    }
}

#[test]
fn a_sketch_naming_a_box_plane_from_9000_keeps_its_plane() {
    assert_eq!(plane_binds(&declared_box_plane(true), 9000), (true, true));
}
