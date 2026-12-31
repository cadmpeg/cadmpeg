// SPDX-License-Identifier: Apache-2.0
//! Occurrence poses of the states from tracks of one or more instances.

use super::*;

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
    poses.drop_unproven();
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
    poses.drop_unproven();
    assert_at(&poses, 5, &[(&["a"], 0.0)]);
    assert_at(&poses, 8, &[]);
}

#[test]
fn a_placement_that_differs_from_the_cursor_entry_drops_the_instance_and_those_inside() {
    let mut poses = poses([
        (&["a"], track(12.0, 0, &[(0, 0.0), (6, 10.0)], 1)),
        (&["a", "b"], track(5.0, 1, &[(1, 5.0), (6, 15.0)], 1)),
        (&["c"], track(3.0, 2, &[(2, 1.0), (6, 3.0)], 1)),
    ]);
    poses.drop_unproven();
    assert_eq!(poses.tracks.keys().collect::<Vec<_>>(), [&instance(&["c"])]);
    assert_eq!(
        poses.unproven_from,
        BTreeMap::from([(Unproven::Differs, 0)])
    );
    assert_at(&poses, 5, &[(&["c"], 1.0)]);
}

#[test]
fn an_instance_whose_container_has_no_track_is_not_compared() {
    let mut poses = poses([
        (&["a", "b"], track(5.0, 1, &[(1, 5.0), (6, 15.0)], 1)),
        (&["a", "b", "c"], track(1.0, 2, &[(2, 6.0), (6, 16.0)], 1)),
    ]);
    poses.drop_unproven();
    assert!(poses.tracks.is_empty());
    assert_eq!(
        poses.unproven_from,
        BTreeMap::from([(Unproven::Unchecked, 1)])
    );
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
}
