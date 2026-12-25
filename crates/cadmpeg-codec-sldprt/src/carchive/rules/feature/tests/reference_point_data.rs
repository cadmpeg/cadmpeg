//! Byte-level tests of reference-point data objects.

use super::super::onepointref;
use crate::carchive::reader::Stop;
use crate::test_support::carchive::read_object;

#[test]
fn a_one_point_reference_point_reads_one_pointer() {
    let (result, end) = read_object(&[5, 0], None, onepointref);
    assert!(result.is_ok());
    assert_eq!(end, 2);
}

#[test]
fn a_one_point_reference_point_refuses_another_class() {
    let (result, _) = read_object(&[0x01, 0x80], None, onepointref);
    assert!(matches!(result, Err(Stop::Bad(_))));
}
