//! Reference points placed by two references.

use crate::carchive::reader::V;
use crate::carchive::rules::feature::axis::tworefpoint;
use crate::test_support::carchive::{inline_declaration, put_u32, reader_over};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

/// A `moSingleBendData_c` declaration and object, standing in for a reference.
fn reference() -> Vec<u8> {
    let mut bytes = inline_declaration("moSingleBendData_c");
    bytes.extend((-1.0_f64).to_le_bytes());
    put_u32(&mut bytes, 1);
    bytes
}

#[test]
fn a_two_reference_point_keeps_each_reference_and_its_values_up_to_the_next_feature() {
    let mut bytes = reference();
    let first_values = [7, 0, 0, 0];
    bytes.extend(first_values);
    bytes.extend(reference());
    let second_values = [0, 0, 0, 0, 9, 0, 0, 0];
    bytes.extend(second_values);
    let next = bytes.len();
    bytes.extend(inline_declaration("moRefAxis_c"));
    bytes.extend(inline_declaration("moNodeName_c"));
    bytes.extend([0xff, 0xfe, 0xff, 0]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    let point = tworefpoint(&mut reader).expect("point");
    assert_eq!(reader.p, next);
    assert_eq!(point.get("first_values"), &V::Bytes(first_values.to_vec()));
    assert_eq!(
        point.get("second_values"),
        &V::Bytes(second_values.to_vec())
    );
}

#[test]
fn a_two_reference_point_needs_its_second_reference() {
    let mut bytes = reference();
    bytes.extend([0; 16]);
    let arena = DecodeArena::new();
    let (ctx, _root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::desktop()).expect("context");
    let mut reader = reader_over(&ctx, &bytes);
    assert!(tworefpoint(&mut reader).is_err());
}
