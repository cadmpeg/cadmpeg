//! The end specification: the depth display object after a through end and the short tail of an
//! up-to-surface end.

use super::endspec;
use crate::carchive::reader::{Reader, Stop};
use crate::test_support::carchive::declaration;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;
use std::sync::Arc;

/// Reads `bytes` as a `moEndSpec_c` body of a file of `version`, with `moDisplayDistanceDim_c` at
/// class index 1; returns whether it read and where the reader stands.
fn read_endspec(bytes: &[u8], version: u32) -> (Result<(), Stop>, usize) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let known = HashMap::from([(1, Arc::<str>::from("moDisplayDistanceDim_c"))]);
    let mut reader = Reader::new(&ctx, bytes, 0, known, 2, Some(version));
    let result = endspec(&mut reader).map(|_| ());
    (result, reader.p)
}

/// The sixteen bytes, the end type and its value.
fn head(typ: u32) -> Vec<u8> {
    let mut bytes = vec![0, 0, 1, 0];
    bytes.extend([0; 12]);
    bytes.extend(typ.to_le_bytes());
    bytes.extend([0; 4]);
    bytes
}

#[test]
fn a_through_end_stops_at_its_depth_display_object() {
    for typ in [1, 2] {
        let mut bytes = head(typ);
        let end = bytes.len();
        bytes.extend(0x8001_u16.to_le_bytes());
        bytes.extend([0; 8]);
        assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end), "type {typ}");
        let mut bytes = head(typ);
        let end = bytes.len();
        bytes.extend(declaration("moDisplayDistanceDim_c"));
        assert_eq!(read_endspec(&bytes, 15000), (Ok(()), end), "type {typ}");
    }
}

#[test]
fn a_through_end_without_a_display_object_writes_two_bytes() {
    let mut bytes = head(1);
    let end = bytes.len() + 2;
    bytes.extend([0, 0]);
    bytes.extend(0x8001_u16.to_le_bytes());
    assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end));
}

/// An up-to-surface end with no face reference, then the short tail with `trailing` zero bytes
/// after its flag word `flag`, then a `moFromEndSpec_c` declaration; returns the bytes and the
/// offset of the declaration.
fn surface_end(flag: u32, trailing: usize) -> (Vec<u8>, usize) {
    let mut bytes = head(4);
    bytes.extend([0, 0, 0, 0, 1]);
    bytes.extend(0_u16.to_le_bytes());
    bytes.extend(0xa0_u32.to_le_bytes());
    bytes.extend(0x2b2b_2b2b_u32.to_le_bytes());
    bytes.extend([1, 0, 0]);
    bytes.extend(0.0438_f64.to_le_bytes());
    bytes.extend([0; 48]);
    bytes.extend(flag.to_le_bytes());
    bytes.extend(vec![0; trailing]);
    let end = bytes.len();
    bytes.extend(declaration("moFromEndSpec_c"));
    bytes.extend([0; 32]);
    (bytes, end)
}

#[test]
fn a_9000_up_to_surface_end_reads_its_short_tail_to_the_from_end_specification() {
    for flag in [0, 1] {
        let (bytes, end) = surface_end(flag, 4);
        assert_eq!(read_endspec(&bytes, 9000), (Ok(()), end), "flag {flag}");
    }
}

#[test]
fn a_short_tail_needs_its_version_flag_and_four_zero_bytes() {
    for (version, flag, trailing) in [(10000, 1, 4), (9000, 2, 4), (9000, 1, 3), (9000, 1, 8)] {
        let (bytes, _) = surface_end(flag, trailing);
        let (result, _) = read_endspec(&bytes, version);
        assert!(
            matches!(result, Err(Stop::Bad(_))),
            "{version} {flag} {trailing}: {result:?}"
        );
    }
}
