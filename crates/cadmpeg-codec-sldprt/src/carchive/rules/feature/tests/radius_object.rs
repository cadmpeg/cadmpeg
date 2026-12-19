//! Byte-level tests of radius objects.

use super::super::super::dispatch::rule;
use crate::test_support::carchive::read_object;

/// A feature's radius object holds only the pointer to its display dimension.
#[test]
fn a_feature_radius_object_reads_one_dimension_pointer() {
    let read = rule("featRadiusObject_c").expect("a rule");
    let (result, end) = read_object(&[5, 0], None, read);
    assert!(result.is_ok());
    assert_eq!(end, 2);
}
