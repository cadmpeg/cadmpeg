//! The value tail a box-form plane writes after its frame: eleven f64 and a zero byte before the
//! next object (§2.3).

use super::super::{comprefplane, PLANE_VALUE_TAIL_ASSUMED};
use super::*;
use crate::layout::box_plane_value_tail as tail;
use crate::test_support::carchive::{declaration, put_f64s, put_u32};

/// The f64 values of the value tail of these streams.
const VALUES: [f64; 11] = [0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 0.025, 1.0, 0.0, 0.0, 0.0];

/// A `moCompRefPlane_c` in the valued lead: the component, the feature number and time stamp, the
/// lead, the box, a point and normal, a clear flag, three values and the frame's f64 `1`, then
/// `values` and `after`.
fn plane_with(values: &[u8], after: &[u8]) -> Vec<u8> {
    let mut bytes = declaration("moUnitComponent_c");
    bytes.extend(2_u16.to_le_bytes());
    bytes.extend([0; 41]);
    put_u32(&mut bytes, 101);
    put_u32(&mut bytes, 303);
    // The valued lead: no `-12345` run, four zero bytes at +42 and a version at +46.
    let mut lead = vec![0; 66];
    lead[46..50].copy_from_slice(&7000_u32.to_le_bytes());
    bytes.extend(lead);
    put_f64s(&mut bytes, &[1.0, 2.0, 3.0, 4.0]);
    put_f64s(&mut bytes, &[0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    bytes.push(0);
    put_f64s(&mut bytes, &[1.0, 0.0, 0.0]);
    put_f64s(&mut bytes, &[1.0]);
    bytes.extend(values);
    bytes.extend(after);
    bytes
}

/// The value tail of §2.3: eleven f64 values and a zero byte.
fn values_then_zero() -> Vec<u8> {
    let mut bytes = Vec::new();
    put_f64s(&mut bytes, &VALUES);
    bytes.push(0);
    bytes
}

/// The object behind the tail.
fn next_object() -> Vec<u8> {
    declaration("moNodeName_c")
}

/// Reads a plane at the start of `bytes` for `swVersion` 7000, and returns the read position and
/// the layout assumptions it charged.
fn read(bytes: &[u8]) -> (Result<V, Stop>, usize, Vec<String>) {
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = Reader::new(&ctx, bytes, 0, HashMap::new(), 0, Some(7000));
    let value = comprefplane(&mut reader);
    let end = reader.p;
    let assumptions = reader.layout_assumptions.clone();
    (value, end, assumptions)
}

#[test]
fn a_box_form_plane_reads_eleven_values_and_a_zero_byte_before_the_next_object() {
    let after = next_object();
    let values = values_then_zero();
    let bytes = plane_with(&values, &after);
    let (value, end, assumptions) = read(&bytes);
    assert!(value.is_ok());
    assert_eq!(end, bytes.len() - after.len());
    assert_eq!(&bytes[end - values.len()..end], values.as_slice());
    assert_eq!(values.len(), tail::LEN);
    assert_eq!(assumptions, [PLANE_VALUE_TAIL_ASSUMED.to_owned()]);
}

#[test]
fn a_zero_run_of_the_tail_length_is_the_plane_zero_bytes_not_its_values() {
    let after = next_object();
    let values = vec![0_u8; tail::LEN];
    let bytes = plane_with(&values, &after);
    let (value, end, assumptions) = read(&bytes);
    assert!(value.is_ok());
    assert_eq!(end, bytes.len() - after.len());
    assert!(assumptions.is_empty(), "no value tail is charged");
}

#[test]
fn a_value_tail_needs_a_value_of_at_least_the_plane_smallest_magnitude() {
    let mut record = vec![0_u8; tail::LEN];
    record.extend(next_object());
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&record, &arena, &DecodePolicy::desktop()).expect("context");
    let reader = Reader::new(&ctx, &record, 0, HashMap::new(), 0, Some(7000));
    assert!(!super::super::plane_value_tail_at(&reader, 0));
}

#[test]
fn a_box_form_plane_stops_where_no_object_follows_the_values() {
    let values = values_then_zero();
    let bytes = plane_with(&values, &[0xaa; 4]);
    let (value, end, assumptions) = read(&bytes);
    assert!(value.is_err(), "no object behind the values");
    assert_eq!(
        end,
        bytes.len() - 4 - values.len(),
        "the read position stays at the tail"
    );
    assert!(assumptions.is_empty());
}

#[test]
fn a_box_form_plane_stops_where_the_values_hold_no_zero_byte() {
    let mut values = Vec::new();
    put_f64s(&mut values, &VALUES);
    put_f64s(&mut values, &[1.0]);
    let bytes = plane_with(&values, &next_object());
    let (value, _, assumptions) = read(&bytes);
    assert!(value.is_err(), "the zero byte is absent");
    assert!(assumptions.is_empty());
}

#[test]
fn a_box_form_plane_stops_where_a_value_lies_outside_the_plane_range() {
    let mut values = Vec::new();
    let mut stated = VALUES;
    stated[6] = 1.0e300;
    put_f64s(&mut values, &stated);
    values.push(0);
    let bytes = plane_with(&values, &next_object());
    let (value, _, assumptions) = read(&bytes);
    assert!(value.is_err(), "a value outside the plane range");
    assert!(assumptions.is_empty());
}

#[test]
fn a_box_form_plane_stops_where_twelve_values_precede_the_zero_byte() {
    let mut values = Vec::new();
    put_f64s(&mut values, &VALUES);
    put_f64s(&mut values, &[0.0]);
    values.push(0);
    let bytes = plane_with(&values, &next_object());
    let (value, _, assumptions) = read(&bytes);
    assert!(
        value.is_err(),
        "the object does not stand at once behind the values"
    );
    assert!(assumptions.is_empty());
}
