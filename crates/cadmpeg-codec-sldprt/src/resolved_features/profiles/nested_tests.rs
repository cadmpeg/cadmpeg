// SPDX-License-Identifier: Apache-2.0
//! The content of feature objects that hold other ones in place.

use super::ExactProfiles;
use crate::carchive::reader::NestedFeature;

/// The object of the feature 9 stands from 10 to 90. The objects of the features 5 and 6 stand
/// in it, and that of the feature 7 in the last one.
#[test]
fn the_spans_of_a_feature_object_leave_out_the_objects_in_it() {
    let nested = [(9, 14, 30), (6, 36, 44), (9, 31, 50)];
    let nested = nested.map(|(parent, at, end)| NestedFeature { parent, at, end });
    let mut exact = ExactProfiles::default();
    exact.insert_nested("lane", nested.to_vec());
    let starts = [12, 16, 33, 38, 95];
    let next = |at: usize| starts.into_iter().find(|start| *start > at).unwrap_or(200);
    let spans = |feature, start| exact.own_spans("lane", feature, start..next(start), next);
    assert_eq!(spans(9, 12), [12..14, 30..31, 50..95]);
    assert_eq!(spans(5, 16), std::slice::from_ref(&(16..30)));
    assert_eq!(spans(6, 33), [33..36, 44..50]);
    assert_eq!(spans(7, 38), std::slice::from_ref(&(38..44)));
    // A feature that holds none.
    assert_eq!(spans(3, 95), std::slice::from_ref(&(95..200)));
}
