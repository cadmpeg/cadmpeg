use super::super::M12345;
use crate::carchive::reader::{Reader, Stop};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// A class declaration of `name`.
fn declaration(name: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xff, 0x01, 0x00];
    bytes.extend(u16::try_from(name.len()).expect("length").to_le_bytes());
    bytes.extend(name.as_bytes());
    bytes
}

/// The handle block of three i32 `-12345`, u32 `0`, `version`, 12 zero bytes and i32 `-1`.
fn long_block(version: u32) -> Vec<u8> {
    let mut bytes = M12345.to_vec();
    bytes.extend([0; 4]);
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes
}

/// The handle block of two i32 `-12345`, u32 `0`, `version` and eight zero bytes.
fn short_block(version: u32) -> Vec<u8> {
    let mut bytes = M12345[..8].to_vec();
    bytes.extend([0; 4]);
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 8]);
    bytes
}

/// A `moRefPlaneMidPlaneGeom_c` whose reference is a point object and whose plane copy follows `block`, with the
/// flag byte `flag` and `identifier` after the reference's `[1, 0, 0, 0, 0, 0, 0, 0]` marker.
fn plane_geometry(block: &[u8], flag: u8, identifier: u32) -> Vec<u8> {
    let mut bytes = declaration("moRefPlaneMidPlaneGeom_c");
    bytes.extend(declaration("moAbsolutePoint_c"));
    for value in [0.25_f64, -3.5, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 0]);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(identifier.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(block);
    for value in [-1.0_f64, 1.0, 1.0, -1.0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [0.5_f64, 0.75, -0.125, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(flag);
    for index in 0..if flag == 0 { 3 } else { 12 } {
        bytes.extend(f64::from(index).to_le_bytes());
    }
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0; 21]);
    bytes.extend([0; 4]);
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.extend(1.5_f64.to_le_bytes());
    bytes.extend([0; 24]);
    bytes
}

/// The result of reading the object at the start of `bytes` and the offset the read ended at.
fn read(bytes: &[u8]) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    let result = reader.ptr(None).map(|_| ());
    (result, reader.p)
}

#[test]
fn a_plane_copy_reads_after_a_handle_block_of_three_sentinels() {
    for (version, flag, identifier) in [(16000, 0, 41), (19000, 1, 7)] {
        let bytes = plane_geometry(&long_block(version), flag, identifier);
        assert_eq!(read(&bytes), (Ok(()), bytes.len()));
    }
}

#[test]
fn a_plane_copy_reads_after_a_handle_block_of_two_sentinels() {
    for (version, flag, identifier) in [(9000, 0, 41), (9000, 1, 7), (8000, 0, 1209)] {
        let bytes = plane_geometry(&short_block(version), flag, identifier);
        assert_eq!(read(&bytes), (Ok(()), bytes.len()));
    }
}

#[test]
fn a_short_handle_block_with_one_changed_byte_is_refused() {
    let good = plane_geometry(&short_block(9000), 0, 41);
    let block_at = declaration("moRefPlaneMidPlaneGeom_c").len()
        + declaration("moAbsolutePoint_c").len()
        // The point, the two zero bytes, the marker, the identifier and the six zero bytes.
        + 24
        + 2
        + 8
        + 4
        + 6;
    // A byte of the first sentinel, of the second sentinel, of the u32 `0` and of the eight zero bytes.
    for offset in [0, 4, 8, 16, 23] {
        let mut bytes = good.clone();
        bytes[block_at + offset] ^= 0x01;
        assert!(matches!(read(&bytes).0, Err(Stop::Bad(_))), "{offset}");
    }
}

#[test]
fn a_handle_block_that_starts_with_one_sentinel_is_refused() {
    let mut block = short_block(9000);
    block[4..8].copy_from_slice(&[0; 4]);
    let bytes = plane_geometry(&block, 0, 41);
    assert!(matches!(read(&bytes).0, Err(Stop::Bad(_))));
}

/// [`read`] in a file of `swVersion` `version`.
fn read_at(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    let result = reader.ptr(None).map(|_| ());
    (result, reader.p)
}

/// The handle block of two i32 `-12345`, u32 `0` and `version`, with no zero bytes after it.
fn gapless_block(version: u32) -> Vec<u8> {
    let mut block = short_block(version);
    block.truncate(block.len() - 8);
    block
}

#[test]
fn a_plane_copy_below_9000_reads_with_or_without_the_eight_zero_bytes() {
    for version in [7000, 8000] {
        for block in [short_block(version), gapless_block(version)] {
            let bytes = plane_geometry(&block, 0, 41);
            assert_eq!(read_at(&bytes, version), (Ok(()), bytes.len()), "{version}");
        }
    }
}

#[test]
fn a_plane_copy_from_9000_needs_the_eight_zero_bytes() {
    let bytes = plane_geometry(&gapless_block(9000), 0, 41);
    assert!(matches!(read_at(&bytes, 9000).0, Err(Stop::Bad(_))));
    let bytes = plane_geometry(&short_block(9000), 0, 41);
    assert_eq!(read_at(&bytes, 9000), (Ok(()), bytes.len()));
}
