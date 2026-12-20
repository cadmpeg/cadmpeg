//! The point that can end a thread feature's stream.

use crate::carchive::reader::Reader;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use std::collections::HashMap;

/// `lead` zero bytes, the point `point` and `tail` zero bytes.
fn thread_end(lead: usize, point: [f64; 3], tail: usize) -> Vec<u8> {
    let mut bytes = vec![0; lead];
    for value in point {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(vec![0; tail]);
    bytes
}

fn end_point_at(bytes: &[u8]) -> Option<usize> {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, None);
    super::super::thread::end_point_at(&reader)
}

#[test]
fn a_thread_can_end_its_stream_with_ten_zero_bytes_a_point_and_zero_bytes() {
    let point = [0.001, 0.0533, 0.002];
    assert_eq!(end_point_at(&thread_end(10, point, 28)), Some(10));
    assert_eq!(end_point_at(&thread_end(10, point, 0)), Some(10));
}

#[test]
fn a_thread_end_of_another_lead_or_with_bytes_after_the_point_has_no_point() {
    let point = [0.001, 0.0533, 0.002];
    assert_eq!(end_point_at(&thread_end(8, point, 30)), None);
    assert_eq!(end_point_at(&thread_end(10, [0.0; 3], 28)), None);
    let mut bytes = thread_end(10, point, 28);
    let last = bytes.len() - 1;
    bytes[last] = 1;
    assert_eq!(end_point_at(&bytes), None);
}
