// SPDX-License-Identifier: Apache-2.0
//! The order of the rows of a graph decoded by unit.

use super::{key, merge, prune, Merged, Pass, Run, NEW, NONE};

fn run(pass: Pass, index: usize, unit: usize, len: usize) -> Run {
    Run {
        key: key(pass, index),
        unit,
        len,
    }
}

#[test]
fn decoded_rows_take_the_place_of_their_pass_and_record_among_the_kept_rows() {
    // The last graph: unit 0 emits rows for records 1 and 5, unit 1 for
    // record 3, in two passes.
    let last = vec!["e1", "e3", "e5", "f1", "f3"];
    let last_runs = [
        run(Pass::Edges, 1, 0, 1),
        run(Pass::Edges, 3, 1, 1),
        run(Pass::Edges, 5, 0, 1),
        run(Pass::FaceRows, 1, 0, 1),
        run(Pass::FaceRows, 3, 1, 1),
    ];
    // Unit 1 changes; its new decode emits rows for records 2 and 3.
    let decoded = vec![(
        2,
        vec!["e2'", "e3'", "f2'"],
        vec![
            run(Pass::Edges, 2, NONE, 1),
            run(Pass::Edges, 3, NONE, 1),
            run(Pass::FaceRows, 2, NONE, 1),
        ],
    )];
    let kept = prune(last, &last_runs, &[true, false]).expect("ordered rows");
    assert_eq!(kept.rows, ["e1", "e5", "f1"]);
    let merged = merge(kept, decoded).expect("ordered rows");
    assert_eq!(merged.rows, ["e1", "e2'", "e3'", "e5", "f1", "f2'"]);
    assert_eq!(merged.origins, [0, NEW, NEW, 2, 3, NEW]);
    assert_eq!(
        merged.runs.iter().map(|run| run.unit).collect::<Vec<_>>(),
        [0, 2, 2, 0, 0, 2]
    );
}

#[test]
fn rows_of_two_units_under_one_pass_and_record_are_refused() {
    let decoded = vec![
        (0, vec![1], vec![run(Pass::Shells, 4, NONE, 1)]),
        (1, vec![2], vec![run(Pass::Shells, 4, NONE, 1)]),
    ];
    let last = Merged {
        rows: Vec::<i32>::new(),
        origins: Vec::new(),
        runs: Vec::new(),
    };
    assert!(merge(last, decoded).is_err());
}

#[test]
fn a_kept_unit_and_a_decoded_unit_under_one_pass_and_record_are_refused() {
    let decoded = vec![(1, vec![2], vec![run(Pass::Shells, 4, NONE, 1)])];
    let kept = prune(vec![1], &[run(Pass::Shells, 4, 0, 1)], &[true]).expect("ordered rows");
    assert!(merge(kept, decoded).is_err());
}
