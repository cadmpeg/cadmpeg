//! Sketch layouts that swVersion below 8000 writes.

use super::super::{enthandle, pntpntdist, settings_block_length};
use super::*;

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
    // The later layout reads the 34 bytes after the parameter block.
    assert_eq!(end, 74);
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
    for (version, end) in [(6000, bytes.len() - 2), (7000, 74)] {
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
