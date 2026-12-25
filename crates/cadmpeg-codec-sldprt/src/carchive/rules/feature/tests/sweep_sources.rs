//! The feature that a general curve reference of a sweep names.

use std::sync::Arc;

use crate::carchive::reader::{Ptr, V};
use crate::carchive::rules::feature::sweep_options::curve_source;

/// A pointer to an object of `class` with `value`.
fn object(class: &str, value: V) -> V {
    V::Ptr(Box::new(Ptr::Obj {
        class: Arc::from(class),
        value,
    }))
}

#[test]
fn the_profile_in_a_curve_reference_names_its_feature() {
    let profile = |fid: i64| object("moCompProfile_c", V::map([("fid", V::Int(fid))]));
    let listed = V::List(vec![profile(75), V::Int(4)]);
    assert_eq!(curve_source(&listed), Some(75));
    assert_eq!(curve_source(&V::map([("entry", profile(70))])), Some(70));
    // The number 0 names no feature, and an edge has none.
    assert_eq!(curve_source(&V::List(vec![profile(0)])), None);
    let edge = object("moCompEdge_c", V::map([("cnt", V::Int(4))]));
    assert_eq!(curve_source(&V::List(vec![edge])), None);
    assert_eq!(curve_source(&V::List(Vec::new())), None);
}
