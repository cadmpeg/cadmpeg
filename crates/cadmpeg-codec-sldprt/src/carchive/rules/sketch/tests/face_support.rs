//! The face support block with two i32 `-12345` in a part below 10000.

use std::collections::HashMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use super::super::support;
use crate::carchive::reader::Reader;
use crate::carchive::rules::feature::M12345;
use crate::test_support::carchive::{put_f64s, put_u32};

/// A face support's tail after its reference: the gap, `lead` zero bytes, a u32 word, `frame`, two
/// i32 `-12345`, u32 `0`, `version`, eight zero bytes, the face's four f64 and u32 `0` bodies.
fn face_support(lead: usize, frame: [u8; 12], version: u32) -> Vec<u8> {
    let mut bytes = vec![0; 2 + lead];
    put_u32(&mut bytes, 0x65);
    bytes.extend_from_slice(&frame);
    bytes.extend_from_slice(&M12345[..8]);
    put_u32(&mut bytes, 0);
    put_u32(&mut bytes, version);
    bytes.extend_from_slice(&[0; 8]);
    put_f64s(&mut bytes, &[-1.0, 1.0, 1.0, -1.0]);
    put_u32(&mut bytes, 0);
    bytes
}

/// The frame of a support block: zero bytes, i32 `-1` and zero bytes.
const MINUS_ONE_FRAME: [u8; 12] = [0, 0, 0, 0, 0xff, 0xff, 0xff, 0xff, 0, 0, 0, 0];

/// Where the face support at the start of `bytes` ends in a file of `swVersion` `version`, or
/// `None` when the read stops.
fn read_support(bytes: &[u8], version: u32) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(version));
    support(&mut reader, 1).ok()?;
    Some(reader.p)
}

#[test]
fn a_face_support_block_below_10000_has_four_lead_zero_bytes() {
    for (frame, version) in [
        (MINUS_ONE_FRAME, 4400),
        (MINUS_ONE_FRAME, 9000),
        ([0; 12], 9000),
    ] {
        let bytes = face_support(4, frame, version);
        assert_eq!(read_support(&bytes, 9000), Some(bytes.len()), "{version}");
    }
}

#[test]
fn a_face_support_block_with_four_lead_zero_bytes_from_10000_is_not_read() {
    let bytes = face_support(4, MINUS_ONE_FRAME, 9000);
    assert_ne!(read_support(&bytes, 10000), Some(bytes.len()));
}

#[test]
fn a_face_support_block_with_four_lead_zero_bytes_and_another_frame_is_not_read() {
    let mut frame = MINUS_ONE_FRAME;
    frame[4] = 0xfe;
    let bytes = face_support(4, frame, 9000);
    assert_ne!(read_support(&bytes, 9000), Some(bytes.len()));
}
