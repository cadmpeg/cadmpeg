// SPDX-License-Identifier: Apache-2.0
//! The content of feature objects that hold other ones in place.

use super::ExactProfiles;
use crate::carchive::reader::NestedFeature;
use crate::test_support::carchive::{stop_walk, walk_of};

/// The object of the feature 9 stands from 10 to 90. The objects of the features 5 and 6 stand
/// in it, and that of the feature 7 in the last one.
#[test]
fn the_spans_of_a_feature_object_leave_out_the_objects_in_it() {
    let nested = [(9, 14, 30), (6, 36, 44), (9, 31, 50)];
    let nested = nested.map(|(parent, at, end)| NestedFeature {
        parent,
        at,
        end,
        headed: false,
    });
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").nested_features = nested.to_vec();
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

/// The object of the feature 9 holds a plane from 14 to 30, whose reference and data stand up to
/// the sketch that starts at 36.
#[test]
fn the_bytes_after_the_head_of_a_datum_in_place_are_those_of_the_datum() {
    let object = |parent, at, end, headed| NestedFeature {
        parent,
        at,
        end,
        headed,
    };
    let nested = vec![object(9, 14, 30, true), object(9, 36, 50, false)];
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").nested_features = nested;
    let starts = [12, 16, 38, 95];
    let next = |at: usize| starts.into_iter().find(|start| *start > at).unwrap_or(200);
    let spans = |feature, start| exact.own_spans("lane", feature, start..next(start), next);
    assert_eq!(spans(9, 12), [12..14, 50..95]);
    assert_eq!(spans(5, 16), std::slice::from_ref(&(16..38)));
    assert_eq!(spans(6, 38), std::slice::from_ref(&(38..50)));
}

/// The data of the plane from 14 to 40 hold the feature 7 from 24 to 32.
#[test]
fn the_bytes_after_a_feature_in_the_data_of_a_datum_are_those_of_the_datum() {
    let object = |parent, at, end, headed| NestedFeature {
        parent,
        at,
        end,
        headed,
    };
    let nested = [
        object(9, 14, 40, true),
        object(5, 24, 32, false),
        object(9, 44, 60, false),
    ];
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").nested_features = nested.to_vec();
    let starts = [12, 16, 26, 46, 95];
    let next = |at: usize| starts.into_iter().find(|start| *start > at).unwrap_or(200);
    let spans = |feature, start| exact.own_spans("lane", feature, start..next(start), next);
    assert_eq!(spans(9, 12), [12..14, 60..95]);
    assert_eq!(spans(5, 16), [16..24, 32..46]);
    assert_eq!(spans(7, 26), std::slice::from_ref(&(26..32)));
}

#[test]
fn what_follows_an_object_in_place_is_of_the_feature_around_it() {
    let nested = [(9, 14, 30), (8, 5, 60)];
    let nested = nested.map(|(parent, at, end)| NestedFeature {
        parent,
        at,
        end,
        headed: false,
    });
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").nested_features = nested.to_vec();
    let holder = |start, at| exact.holder_after_nested("lane", start, at);
    assert_eq!(holder(16, 20), None);
    assert_eq!(holder(16, 40), Some(9));
    assert_eq!(holder(16, 70), Some(8));
    assert_eq!(holder(40, 50), None);
    assert_eq!(exact.holder_after_nested("other", 16, 40), None);
    let nests = |feature, span| exact.nests_before("lane", feature, span);
    assert!(nests(9, 12..35));
    // The inner object has not ended, starts before the span, or is of another feature.
    assert!(!nests(9, 12..25) && !nests(9, 16..35) && !nests(8, 12..35));
}

/// The plane 7 is the last object in that of the sketch 6, which is the last one in that of the
/// feature 5. The data of the plane stand after the ends of both.
#[test]
fn the_data_of_a_datum_after_its_holders_are_those_of_the_datum() {
    let object = |parent, at, end, headed| NestedFeature {
        parent,
        at,
        end,
        headed,
    };
    let mut exact = ExactProfiles::default();
    let nested = vec![
        object(6, 30, 60, true),
        object(5, 20, 40, false),
        object(4, 10, 40, false),
    ];
    walk_of(&mut exact, "lane").nested_features = nested;
    let starts = [12, 22, 32, 62];
    let next = |at: usize| starts.into_iter().find(|start| *start > at).unwrap_or(200);
    let spans = |feature, start| exact.own_spans("lane", feature, start..next(start), next);
    assert_eq!(spans(7, 32), std::slice::from_ref(&(32..62)));
    assert_eq!(spans(6, 22), std::slice::from_ref(&(22..30)));
}

/// The dimensions of a sketch have a known class only where the design reads the sketches of the
/// walk: the sketch of the origin and the sketches of a stopped walk state none.
#[test]
fn a_dimension_is_read_where_the_walk_of_its_sketch_reached_the_end() {
    use crate::carchive::reader::{WalkedDimension, WalkedSketch};

    let dimension = WalkedDimension {
        at: 20,
        end: 60,
        class: "sgPntPntDist".to_owned(),
        name: "D1".to_owned(),
        measure: None,
        applied: true,
        operands: Vec::new(),
        sides: None,
        value: None,
        direction: None,
    };
    let mut exact = ExactProfiles::default();
    walk_of(&mut exact, "lane").sketches = vec![WalkedSketch {
        dimensions: vec![dimension],
        ..Default::default()
    }];
    let reads =
        |exact: &ExactProfiles| [19, 20, 59, 60].map(|at| exact.reads_dimension("lane", at));
    assert_eq!(reads(&exact), [false, true, true, false]);
    walk_of(&mut exact, "lane").sketches[0].origin = true;
    assert_eq!(reads(&exact), [false; 4]);
    walk_of(&mut exact, "lane").sketches[0].origin = false;
    stop_walk(&mut exact, "lane", 80);
    assert_eq!(reads(&exact), [false; 4]);
}
