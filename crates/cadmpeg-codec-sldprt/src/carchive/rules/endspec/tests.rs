//! The end specification: the depth display object after a through end and the short tail of an
//! up-to-surface end.

use super::endspec;
use crate::carchive::reader::{Reader, Stop};
use crate::test_support::carchive::{declaration, face_support_9000};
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

/// An up-to-surface end with `faces` face references (back-references with their support), then
/// the short tail with `trailing` zero bytes after its flag word `flag`, then a `moFromEndSpec_c`
/// declaration; returns the bytes and the offset of the declaration.
fn surface_end(faces: u16, flag: u32, trailing: usize) -> (Vec<u8>, usize) {
    let mut bytes = head(4);
    bytes.extend([0, 0, 0, 0, 1]);
    bytes.extend(faces.to_le_bytes());
    for _ in 0..faces {
        bytes.extend(5_u16.to_le_bytes());
        bytes.extend(face_support_9000());
    }
    bytes.extend(0xa0_u32.to_le_bytes());
    bytes.extend(0x2b_u32.to_le_bytes());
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
    for faces in [0, 1, 2] {
        for flag in [0, 1] {
            let (bytes, end) = surface_end(faces, flag, 4);
            assert_eq!(
                read_endspec(&bytes, 9000),
                (Ok(()), end),
                "{faces} faces, flag {flag}"
            );
        }
    }
}

#[test]
fn a_9000_short_tail_with_another_flag_or_zero_run_is_refused() {
    for (flag, trailing) in [(2, 4), (1, 3), (1, 5), (1, 8)] {
        let (bytes, _) = surface_end(1, flag, trailing);
        let (result, _) = read_endspec(&bytes, 9000);
        assert!(
            matches!(result, Err(Stop::Bad(_))),
            "{flag} {trailing}: {result:?}"
        );
    }
}

#[test]
fn a_later_up_to_surface_end_does_not_take_the_short_tail() {
    let (bytes, end) = surface_end(0, 1, 4);
    let (_, at) = read_endspec(&bytes, 10000);
    assert_ne!(at, end);
}
