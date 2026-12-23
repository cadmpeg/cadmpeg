//! Terminal relation-carrier layout tests.

use super::super::super::SKETCH_MARKER;
use crate::layout::{
    compact_indexed_curve_continuation120 as continuation,
    current_terminal_relation_carrier as terminal,
};
use crate::resolved_features::endpoints::terminal_relation_class_offset;
use crate::test_support::put_class_declaration;
use crate::test_support::sketch_records::current_terminal_relation_payload;

fn compact_continuation_relation_payload() -> Vec<u8> {
    const CLASS: &str = "sgPntPntDist";
    let mut payload = vec![0; continuation::LEN];
    payload[continuation::MARKER..continuation::MARKER + SKETCH_MARKER.len()]
        .copy_from_slice(SKETCH_MARKER);
    payload[continuation::NATIVE_KIND..continuation::NATIVE_KIND + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    payload[continuation::LOCUS..continuation::LOCUS + 4]
        .copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    payload[continuation::ROLE..continuation::ROLE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[continuation::STATE..continuation::STATE + 2].copy_from_slice(&1u16.to_le_bytes());
    payload[continuation::SELECTOR..continuation::SELECTOR + 8]
        .copy_from_slice(&[0x00, 0x00, 0x80, 0xbf, 0x00, 0x00, 0x04, 0x00]);
    payload[continuation::STATE_VALUE..continuation::STATE_VALUE + 8]
        .copy_from_slice(&1.0f64.to_le_bytes());
    payload[continuation::ENDPOINT_FIRST..continuation::ENDPOINT_FIRST + 2]
        .copy_from_slice(&1u16.to_le_bytes());
    payload[continuation::ENDPOINT_SECOND..continuation::ENDPOINT_SECOND + 2]
        .copy_from_slice(&2u16.to_le_bytes());
    payload[continuation::ENDPOINT_SELECTOR..continuation::ENDPOINT_SELECTOR + 4]
        .copy_from_slice(&1u32.to_le_bytes());
    payload[continuation::SIGNED_SELECTOR..continuation::SIGNED_SELECTOR + 8]
        .copy_from_slice(&(-1.0f64).to_le_bytes());
    payload[continuation::CONTINUATION_KIND..continuation::CONTINUATION_KIND + 2]
        .copy_from_slice(&8u16.to_le_bytes());
    put_class_declaration(&mut payload, 1, CLASS);
    payload
}

#[test]
fn current_terminal_relation_carrier_returns_its_class_boundary() {
    let mut payload = current_terminal_relation_payload(SKETCH_MARKER);
    assert_eq!(
        terminal_relation_class_offset(&payload, 0),
        Some(terminal::LEN)
    );

    payload[terminal::TERMINAL_TAG..terminal::TERMINAL_TAG + 2]
        .copy_from_slice(&2u16.to_le_bytes());
    assert_eq!(terminal_relation_class_offset(&payload, 0), None);
}

#[test]
fn compact_continuation_relation_carrier_returns_its_class_boundary() {
    let mut payload = compact_continuation_relation_payload();
    assert_eq!(
        terminal_relation_class_offset(&payload, 0),
        Some(continuation::LEN)
    );

    payload[continuation::CONTINUATION_KIND..continuation::CONTINUATION_KIND + 2].fill(0);
    assert_eq!(terminal_relation_class_offset(&payload, 0), None);
}
