// SPDX-License-Identifier: Apache-2.0
//! Occurrence poses of the states from tracks of one or more instances.

use super::*;
use crate::xref::operation_pose::PoseEntry;

/// A translation of `x` millimetres along X.
fn shifted(x: f64) -> Transform {
    Transform::affine([
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ])
    .unwrap()
}

fn instance(names: &[&str]) -> Instance {
    names
        .iter()
        .map(|name| format!("f3d:model:occurrence#{name}").try_into().unwrap())
        .collect()
}

/// The track of an instance whose placement is `stored` and whose table has
/// `entries`, each a timeline position and an X translation in the root frame.
fn track(stored: f64, exists_from: usize, entries: &[(usize, f64)], current: usize) -> Track {
    Track {
        stored: shifted(stored),
        exists_from,
        entries: entries
            .iter()
            .map(|(position, x)| (*position, shifted(*x)))
            .collect(),
        current,
        unsettled: BTreeSet::new(),
    }
}

fn poses<const N: usize>(tracks: [(&[&str], Track); N]) -> StatePoses {
    StatePoses {
        tracks: tracks
            .into_iter()
            .map(|(names, track)| (instance(names), track))
            .collect(),
        ..StatePoses::default()
    }
}

fn assert_at(poses: &StatePoses, position: usize, expected: &[(&[&str], f64)]) {
    let found = poses.at(position);
    assert_eq!(found.len(), expected.len(), "after {position}: {found:?}");
    for (names, x) in expected {
        let pose = found[&instance(names).into_iter().collect()];
        assert!(agree(pose, shifted(*x)), "{names:?} after {position}");
    }
}

#[test]
fn an_outer_move_before_a_child_move_keeps_both() {
    // The outer occurrence moves by 11 at item 5 and the innermost one by 5 at
    // item 7. Each table holds poses in the root frame.
    let mut poses = poses([
        (&["o"], track(111.0, 0, &[(0, 100.0), (5, 111.0)], 1)),
        (&["o", "m"], track(30.0, 1, &[(1, 130.0), (5, 141.0)], 1)),
        (
            &["o", "m", "l"],
            track(12.0, 2, &[(2, 137.0), (5, 148.0), (7, 153.0)], 2),
        ),
    ]);
    poses.drop_unchecked();
    assert_eq!(poses.tracks.len(), 3);
    assert_at(&poses, 1, &[(&["o"], 100.0)]);
    assert_at(&poses, 4, &[(&["o"], 100.0), (&["o", "m", "l"], 7.0)]);
    assert_at(&poses, 6, &[(&["o", "m", "l"], 7.0)]);
    assert_at(&poses, 7, &[]);
}

#[test]
fn a_cursor_before_the_last_entry_is_the_current_pose() {
    // The timeline marker stands before the move at item 9.
    let mut poses = poses([(&["a"], track(10.0, 0, &[(0, 0.0), (6, 10.0), (9, 17.0)], 1))]);
    poses.drop_unchecked();
    assert_at(&poses, 5, &[(&["a"], 0.0)]);
    assert_at(&poses, 8, &[]);
}

#[test]
fn a_placement_that_differs_from_the_cursor_entry_keeps_the_poses_of_the_table() {
    let mut poses = poses([
        (&["a"], track(12.0, 0, &[(0, 0.0), (6, 10.0)], 1)),
        (&["a", "b"], track(5.0, 1, &[(1, 5.0), (6, 15.0)], 1)),
        (&["c"], track(3.0, 2, &[(2, 1.0), (6, 3.0)], 1)),
    ]);
    poses.drop_unchecked();
    assert_eq!(poses.tracks.len(), 3);
    assert_eq!(poses.unchecked_from, None);
    assert_eq!(poses.moved_from, Some(0));
    assert_at(&poses, 5, &[(&["a"], 0.0), (&["c"], 1.0)]);
    // No item holds the move of `a` from 10 to 12.
    assert_at(&poses, 7, &[(&["a"], 10.0)]);
}

#[test]
fn an_inner_placement_that_differs_from_the_cursor_entry_is_found_in_its_container() {
    let mut poses = poses([
        (&["a"], track(10.0, 0, &[(0, 0.0), (6, 10.0)], 1)),
        (&["a", "b"], track(8.0, 1, &[(1, 5.0), (6, 15.0)], 1)),
    ]);
    poses.drop_unchecked();
    assert_eq!(poses.unchecked_from, None);
    assert_eq!(poses.moved_from, Some(1));
    assert_at(&poses, 7, &[(&["a", "b"], 5.0)]);
}

#[test]
fn an_instance_whose_container_has_no_track_is_not_compared() {
    let mut poses = poses([
        (&["a", "b"], track(5.0, 1, &[(1, 5.0), (6, 15.0)], 1)),
        (&["a", "b", "c"], track(1.0, 2, &[(2, 6.0), (6, 16.0)], 1)),
    ]);
    poses.drop_unchecked();
    assert!(poses.tracks.is_empty());
    assert_eq!(poses.unchecked_from, Some(1));
    assert_eq!(poses.moved_from, None);
}

#[test]
fn a_table_names_an_instance_by_the_complete_containing_chain_alone() {
    let ids = instance(&["module", "leaf", "top"]);
    let model = Model {
        scope: "root",
        owners: BTreeMap::from([
            (ids[0].as_str(), "root"),
            (ids[1].as_str(), "module-definition"),
            (ids[2].as_str(), "root"),
        ]),
        natives: BTreeMap::from([
            ("n10", (&ids[0], "module-definition", shifted(5.0))),
            ("n11", (&ids[1], "leaf-definition", shifted(1.0))),
            ("n12", (&ids[2], "leaf-definition", shifted(2.0))),
        ]),
        moves: BTreeSet::new(),
        creates: BTreeSet::new(),
        created: BTreeMap::new(),
        otherwise_created: BTreeSet::new(),
        pasted: BTreeMap::new(),
    };
    let tables = StreamPoseHistories {
        numbers: BTreeMap::from([(1, 10), (2, 11), (3, 12)]),
        occurrences: [10, 11, 12]
            .map(|record| (record, format!("n{record}")))
            .into(),
        ..StreamPoseHistories::default()
    };
    let named = |path: &[u64], numbers: &[u32]| {
        let history = PoseHistory {
            path_record_indices: path.to_vec(),
            path_numbers: numbers.to_vec(),
            cursor: Some(0),
            entries: Vec::new(),
        };
        model.instance(&tables, &history)
    };
    // The leaf sits in the module: a chain that omits the module is older.
    assert_eq!(named(&[], &[1, 2]), Some(ids[..2].to_vec()));
    assert_eq!(named(&[], &[2]), None);
    assert_eq!(named(&[11], &[]), None);
    assert_eq!(named(&[11], &[2]), None);
    assert_eq!(named(&[], &[3, 2]), None);
    // An occurrence of the root component has a chain of one.
    assert_eq!(named(&[], &[3]), Some(ids[2..].to_vec()));
    assert_eq!(named(&[12], &[]), Some(ids[2..].to_vec()));
    // A path of several references names the chain in the same order.
    assert_eq!(named(&[10, 11], &[]), Some(ids[..2].to_vec()));
    assert_eq!(named(&[11, 10], &[]), None);
    assert_eq!(named(&[12, 11], &[]), None);
}

/// The rows of a translation of `x` centimetres along X.
fn rows(x: f64) -> [[f64; 4]; 4] {
    [
        [1.0, 0.0, 0.0, x],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
}

#[test]
fn a_first_operation_without_a_timeline_position_gives_the_pose_until_the_next_entry() {
    let ids = instance(&["part"]);
    let item: FeatureId = "f3d:model:feature#move".try_into().unwrap();
    let made: FeatureId = "f3d:model:feature#made".try_into().unwrap();
    let mut model = Model {
        scope: "root",
        owners: BTreeMap::from([(ids[0].as_str(), "root")]),
        natives: BTreeMap::from([("n10", (&ids[0], "part-definition", shifted(20.0)))]),
        moves: BTreeSet::new(),
        creates: BTreeSet::new(),
        created: BTreeMap::new(),
        otherwise_created: BTreeSet::new(),
        pasted: BTreeMap::new(),
    };
    let history = PoseHistory {
        path_record_indices: vec![10],
        path_numbers: Vec::new(),
        cursor: Some(1),
        entries: vec![
            PoseEntry::of_operation(70, rows(0.5)),
            PoseEntry::of_operation(80, rows(2.0)),
        ],
    };
    let steps = [None, Some((&item, 4))];
    let read = model.track(&ids, &history, &steps).expect("a track");
    assert_eq!(read.exists_from, 0);
    for (position, x) in [(0, 5.0), (3, 5.0), (4, 20.0), (9, 20.0)] {
        assert!(agree(read.at(position).unwrap(), shifted(x)), "{position}");
    }
    // A later operation without a position leaves the poses open.
    assert!(model
        .track(&ids, &history, &[Some((&item, 4)), None])
        .is_none());
    // No feature creates the occurrence: it has no pose before its first entry.
    let later: FeatureId = "f3d:model:feature#later".try_into().unwrap();
    let steps = [Some((&item, 4)), Some((&later, 6))];
    let read = model.track(&ids, &history, &steps).expect("a track");
    assert_eq!(read.exists_from, 4);
    assert!(read.at(3).is_none());
    // The loss of the states before the first entry stays.
    assert!(!read.states_before(4) && read.states_before(6));
    // A table that starts after the creation states no pose for the items
    // between, except where it starts at the cut-and-paste that made its path.
    model.created.insert(&ids[0], (2, &made));
    assert!(model.track(&ids, &history, &steps).is_none());
    model.pasted.insert(&item, &ids[0]);
    let read = model.track(&ids, &history, &steps).expect("a track");
    assert_eq!(read.exists_from, 4);
    assert!(read.at(3).is_none());
    // A feature that is no `Place` creates it.
    model.created.clear();
    model.otherwise_created.insert(&ids[0]);
    assert!(model.track(&ids, &history, &steps).is_none());
}
