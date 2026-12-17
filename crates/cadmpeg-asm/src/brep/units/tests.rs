// SPDX-License-Identifier: Apache-2.0
//! The order of the rows of a graph decoded by unit.

use super::{key, merge, prune, prune_and_merge, reclaim, Merged, Pass, Run, NEW, NONE};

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
    let [kept, stale] = prune(last, &last_runs, &[true, false]).expect("ordered rows");
    assert_eq!(kept.rows, ["e1", "e5", "f1"]);
    assert_eq!(stale.rows, ["e3", "f3"]);
    assert_eq!(stale.origins, [1, 4]);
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
    let [kept, _] = prune(vec![1], &[run(Pass::Shells, 4, 0, 1)], &[true]).expect("ordered rows");
    assert!(merge(kept, decoded).is_err());
}

#[test]
fn a_decoded_row_equal_to_the_last_row_of_its_pass_and_record_is_that_row() {
    // The last graph: unit 0 emits rows for records 1 and 3, unit 1 for
    // record 2. Both units change.
    let last = vec!["e1", "e2", "e3a", "e3b", "f1"];
    let last_runs = [
        run(Pass::Edges, 1, 0, 1),
        run(Pass::Edges, 2, 1, 1),
        run(Pass::Edges, 3, 0, 2),
        run(Pass::FaceRows, 1, 0, 1),
    ];
    let [kept, stale] = prune(last, &last_runs, &[false, false]).expect("ordered rows");
    // The new decode emits the same rows for records 1 and 2, one changed
    // row for record 3, and three rows for record 1 in the face pass.
    let decoded = vec![(
        2,
        vec!["e1", "e2", "e3a", "e3c", "f1", "f1", "f1"],
        vec![
            run(Pass::Edges, 1, NONE, 1),
            run(Pass::Edges, 2, NONE, 1),
            run(Pass::Edges, 3, NONE, 2),
            run(Pass::FaceRows, 1, NONE, 3),
        ],
    )];
    let mut merged = merge(kept, decoded).expect("ordered rows");
    assert_eq!(merged.origins, [NEW; 7]);
    reclaim(
        &merged.rows,
        &mut merged.origins,
        &merged.runs,
        &stale,
        |row, old| row == old,
    );
    assert_eq!(merged.origins, [0, 1, 2, NEW, NEW, NEW, NEW]);
}

#[test]
fn independent_bodies_keep_record_order_and_replay_their_charges() {
    use super::{Source, StreamUnits};
    use crate::brep::carriers::StreamCarriers;
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let records = (0..512)
        .map(|index| Record {
            index,
            name: "body".into(),
            tokens: vec![Token::Ref(-1), Token::Long(i64::try_from(index).unwrap())].into(),
            offset: index,
            len: 1,
        })
        .collect::<Vec<_>>();
    let table = SubtypeTable::from_records(&records);
    let carriers = StreamCarriers::new(&table);
    let source = Source {
        bytes: &[0; 512],
        header: None,
        carriers: &carriers,
        stream: "stream",
        format: crate::asm_format!("f3d"),
    };
    let mut units = StreamUnits::new();
    let mut read = || {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let decoded = units.decode(&ctx, &records, source).unwrap();
        let keys = decoded
            .graph
            .body_native_keys
            .iter()
            .map(|key| (key.body_ordinal, key.asm_body_key))
            .collect::<Vec<_>>();
        units.keep(decoded.graph);
        (keys, ctx.usage())
    };
    let first = read();
    assert_eq!(
        first.0,
        (0..512)
            .map(|i| (i, Some(u64::from(i))))
            .collect::<Vec<_>>()
    );
    assert_eq!(read(), first);
}

#[test]
fn prune_fast_paths_and_contiguous_batches_preserve_rows_origins_and_runs() {
    let runs = [
        run(Pass::Edges, 1, 0, 2),
        run(Pass::Edges, 2, 0, 1),
        run(Pass::Edges, 3, 1, 2),
        run(Pass::FaceRows, 1, 0, 1),
        run(Pass::FaceRows, 3, 1, 1),
    ];
    let rows = vec!["a", "b", "c", "d", "e", "f", "g"];

    let [all_clean, empty_stale] = prune(rows.clone(), &runs, &[true, true]).expect("all clean");
    assert_eq!(all_clean.rows, rows);
    assert_eq!(all_clean.origins, [0, 1, 2, 3, 4, 5, 6]);
    assert_eq!(all_clean.runs.len(), runs.len());
    assert!(empty_stale.rows.is_empty());
    assert!(empty_stale.origins.is_empty());
    assert!(empty_stale.runs.is_empty());

    let [empty_clean, all_stale] = prune(rows.clone(), &runs, &[false, false]).expect("all stale");
    assert!(empty_clean.rows.is_empty());
    assert_eq!(all_stale.rows, rows);
    assert_eq!(all_stale.origins, [0, 1, 2, 3, 4, 5, 6]);

    let [kept, stale] = prune(rows, &runs, &[true, false]).expect("mixed");
    assert_eq!(kept.rows, ["a", "b", "c", "f"]);
    assert_eq!(kept.origins, [0, 1, 2, 5]);
    assert_eq!(kept.runs.len(), 3);
    assert_eq!(stale.rows, ["d", "e", "g"]);
    assert_eq!(stale.origins, [3, 4, 6]);
    assert_eq!(stale.runs.len(), 2);

    let merged = merge(
        kept,
        vec![(2, vec!["x", "y"], vec![run(Pass::Edges, 4, NONE, 2)])],
    )
    .expect("merged");
    assert_eq!(merged.rows, ["a", "b", "c", "x", "y", "f"]);
    assert_eq!(merged.origins, [0, 1, 2, NEW, NEW, 5]);
    assert_eq!(merged.runs.len(), 4);
}

#[test]
fn untouched_arena_move_and_fused_prune_and_merge_match_two_pass() {
    let runs = [
        run(Pass::Edges, 1, 0, 2),
        run(Pass::Edges, 2, 0, 1),
        run(Pass::Edges, 3, 1, 2),
        run(Pass::FaceRows, 1, 0, 1),
        run(Pass::FaceRows, 3, 1, 1),
    ];
    let rows = vec!["a", "b", "c", "d", "e", "f", "g"];
    let first_ptr = rows.as_ptr();

    // Untouched arena: zero-copy O(1) move keeps original Vec allocation intact.
    let (untouched, empty_stale) =
        prune_and_merge(rows.clone(), runs.to_vec(), &[true, true], Vec::new())
            .expect("untouched fast path");
    assert_eq!(untouched.rows, rows);
    assert_eq!(untouched.origins, [0, 1, 2, 3, 4, 5, 6]);
    assert!(empty_stale.rows.is_empty());

    let owned_rows = vec![String::from("a"), String::from("b"), String::from("c")];
    let owned_ptr = owned_rows.as_ptr();
    let owned_runs = [run(Pass::Edges, 1, 0, 3)];
    let (moved, _) =
        prune_and_merge(owned_rows, owned_runs.to_vec(), &[true], Vec::new()).expect("O(1) move");
    assert_eq!(moved.rows.as_ptr(), owned_ptr);
    let _ = first_ptr;

    // Mixed clean/stale + decoded insertion matches prune + merge exactly.
    let (fused_out, fused_stale) = prune_and_merge(
        rows,
        runs.to_vec(),
        &[true, false],
        vec![(2, vec!["x", "y"], vec![run(Pass::Edges, 4, NONE, 2)])],
    )
    .expect("fused prune and merge");
    assert_eq!(fused_out.rows, ["a", "b", "c", "x", "y", "f"]);
    assert_eq!(fused_out.origins, [0, 1, 2, NEW, NEW, 5]);
    assert_eq!(fused_stale.rows, ["d", "e", "g"]);
    assert_eq!(fused_stale.origins, [3, 4, 6]);
}
