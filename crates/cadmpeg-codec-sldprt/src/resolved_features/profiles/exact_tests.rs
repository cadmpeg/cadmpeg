// SPDX-License-Identifier: Apache-2.0
//! Profile bodies of a whole archive walk bind sketch features (spec §2.3).

use super::{holders, profile_position, ExactProfiles};
use crate::carchive::SketchProfile;
use crate::test_support::carchive::walk_of;

const STREAMS: [(u64, usize); 3] = [(20, 0), (30, 1), (40, 2)];

fn profile(stream: usize, owner_start: usize, owner_end: usize) -> SketchProfile {
    SketchProfile {
        stream,
        owner_start,
        owner_end,
    }
}

#[test]
fn the_innermost_holder_of_the_name_binds_its_body() {
    let streams = [(50, 0), (90, 1)];
    let held = holders(&streams, &[profile(90, 10, 100), profile(50, 30, 60)]);
    assert_eq!(profile_position(&streams, Some(&held), 12, None), Some(1));
    assert_eq!(profile_position(&streams, Some(&held), 32, None), Some(0));
}

#[test]
fn a_holder_whose_body_is_no_lane_sketch_or_that_holds_two_bodies_binds_none() {
    let held = holders(&STREAMS, &[profile(99, 10, 50)]);
    assert_eq!(profile_position(&STREAMS, Some(&held), 35, None), None);
    let held = holders(&STREAMS, &[profile(30, 10, 50), profile(40, 10, 50)]);
    assert_eq!(profile_position(&STREAMS, Some(&held), 35, None), None);
}

/// The lane `resolved` refers to the objects 7 and 3 of the lane `config`, which are those of the
/// features 33 and 6. The feature 33 holds the feature 188.
#[test]
fn a_feature_of_the_configuration_stream_has_the_place_of_the_reference_to_it() {
    use crate::carchive::NumberedObject;

    let mut exact = ExactProfiles::default();
    let object = |index, number, at| NumberedObject { index, number, at };
    walk_of(&mut exact, "resolved").top_references = vec![(50, 3), (52, 7), (54, 9)];
    let objects = vec![
        object(3, 6, 900),
        object(7, 33, 800),
        object(8, 188, 950),
        object(11, 40, 990),
    ];
    walk_of(&mut exact, "config").numbered = objects;
    walk_of(&mut exact, "config").feature_children = vec![(33, vec![6, 188]), (40, vec![41])];
    let places = exact.referenced_places("resolved", "config");
    let expected = [(6, (50, 0)), (33, (52, 0)), (188, (52, 950))];
    assert_eq!(places, expected.into_iter().collect());
    assert!(exact.referenced_places("resolved", "none").is_empty());
}

#[test]
fn a_flat_pattern_fixes_the_face_of_its_last_object() {
    let mut exact = ExactProfiles::default();
    let [early, last] = [vec![40, 56, 7, 0, 0, 0], vec![40, 69, 8, 0, 1, 0]].map(|list| {
        crate::carchive::reader::FixedFace {
            list,
            differs: false,
        }
    });
    walk_of(&mut exact, "lane").flat_faces = vec![
        ("Flat1".into(), Some(early.clone())),
        ("Flat2".into(), Some(early)),
        ("Flat1".into(), Some(last.clone())),
        ("Flat2".into(), None),
    ];
    assert_eq!(exact.flat_face("lane", "Flat1"), Some(&last));
    assert_eq!(exact.flat_face("lane", "Flat2"), None);
    assert_eq!(exact.flat_face("lane", "Flat3"), None);
}

#[test]
fn an_edge_flange_has_the_edges_of_all_its_records_or_none() {
    let mut exact = ExactProfiles::default();
    let [first, second] =
        [1, 2].map(|key| crate::carchive::reader::WalkedEntity::Edge(vec![vec![40, key]]));
    walk_of(&mut exact, "lane").flange_edges = vec![
        ("Flange1".into(), Some(first.clone())),
        ("Flange2".into(), Some(first.clone())),
        ("Flange1".into(), Some(second.clone())),
        ("Flange2".into(), None),
    ];
    assert_eq!(
        exact.flange_edges("lane", "Flange1"),
        Some(vec![&first, &second])
    );
    assert_eq!(exact.flange_edges("lane", "Flange2"), None);
    assert_eq!(exact.flange_edges("lane", "Flange3"), None);
}
