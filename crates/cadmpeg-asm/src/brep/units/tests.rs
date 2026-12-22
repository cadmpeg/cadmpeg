// SPDX-License-Identifier: Apache-2.0
//! The order of the rows of a graph decoded by unit.

use super::{
    key, merge, prune, prune_and_merge, reclaim, ArenaOrigins, Merged, Pass, Run, TableDelta,
    TailSegment, NEW, NONE,
};

fn run(pass: Pass, index: usize, unit: usize, len: usize) -> Run {
    Run {
        key: key(pass, index),
        unit: if unit == NONE {
            u32::MAX
        } else {
            u32::try_from(unit).unwrap()
        },
        len: u32::try_from(len).unwrap(),
        start: 0,
        local_start: 0,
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
        let decoded = units
            .decode_delta_sparse_with_workers(&ctx, &records, TableDelta::Full, source, 1, |_| {
                false
            })
            .unwrap();
        let keys = decoded
            .body_native_keys
            .iter()
            .map(|key| (key.body_ordinal, key.asm_body_key))
            .collect::<Vec<_>>();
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

#[test]
fn stream_units_prefix_identity_and_mid_arena_insert_match_full_decode() {
    use super::{Source, StreamUnits};
    use crate::brep::carriers::StreamCarriers;
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let body_rec = |slot: usize, body_key: i64, next_ref: i64| Record {
        index: slot,
        name: "body".into(),
        tokens: vec![Token::Ref(next_ref), Token::Long(body_key)].into(),
        offset: slot,
        len: 1,
    };
    let point_rec = |slot: usize, x: f64| Record {
        index: slot,
        name: "point".into(),
        tokens: vec![Token::Position([x, 0.0, 0.0])].into(),
        offset: slot,
        len: 1,
    };

    // Initial table: 5 independent bodies at slots 0, 10, 20, 30, 40,
    // plus an open body at slot 50 referring to missing slot 99.
    let step0 = vec![
        body_rec(0, 100, -1),
        body_rec(10, 101, -1),
        body_rec(20, 102, -1),
        body_rec(30, 103, -1),
        body_rec(40, 104, -1),
        body_rec(50, 105, 99),
    ];
    // Step 1: tail-only edit at slot 40 (open unit at 50 also re-decodes).
    let step1 = vec![
        body_rec(0, 100, -1),
        body_rec(10, 101, -1),
        body_rec(20, 102, -1),
        body_rec(30, 103, -1),
        body_rec(40, 204, -1),
        body_rec(50, 105, 99),
    ];
    // Step 2: mid-arena insert at slot 15, delete slot 30, update slot 20,
    // and close the open unit by inserting point at slot 99.
    let step2 = vec![
        body_rec(0, 100, -1),
        body_rec(10, 101, -1),
        body_rec(15, 301, -1),
        body_rec(20, 202, -1),
        body_rec(40, 204, -1),
        body_rec(50, 105, 99),
        point_rec(99, 1.0),
    ];
    // Step 3: untouched table (empty delta).
    let step3 = step2.clone();

    let all_records = [step0.as_slice(), &step1, &step2, &step3].concat();
    let table = SubtypeTable::from_records(&all_records);
    let carriers = StreamCarriers::new(&table);
    let source = Source {
        bytes: &[0; 1024],
        header: None,
        carriers: &carriers,
        stream: "stream",
        format: crate::asm_format!("f3d"),
    };

    let mut units = StreamUnits::new();
    let run_step = |units: &mut StreamUnits, recs: &[Record], delta: TableDelta<'_>| {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let decoded = units
            .decode_delta_sparse_with_workers(&ctx, recs, delta, source, 1, |_| false)
            .unwrap();
        let snapshot = units.materialize_all(&ctx, recs, source).unwrap();
        (snapshot, decoded.origins, ctx.usage())
    };
    let full_decode = |recs: &[Record]| {
        let mut fresh = StreamUnits::new();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let decoded = fresh
            .decode_delta_sparse_with_workers(&ctx, recs, TableDelta::Full, source, 1, |_| false)
            .unwrap();
        (decoded.new_rows, ctx.usage())
    };

    let to_json = |g: &crate::brep::AsmBrep| cadmpeg_core::serde_erase::json::to_value(g).unwrap();

    let (g0, o0, u0) = run_step(&mut units, &step0, TableDelta::Full);
    assert!(matches!(o0.bodies, ArenaOrigins::Full(_)));
    let (f0, fu0) = full_decode(&step0);
    assert_eq!(to_json(&g0), to_json(&f0));
    assert_eq!(u0, fu0);

    let (g1, o1, u1) = run_step(&mut units, &step1, TableDelta::Changed { slots: &[40] });
    assert!(matches!(
        o1.bodies,
        ArenaOrigins::PrefixIdentity { prefix_len: 4, .. }
    ));
    let (f1, fu1) = full_decode(&step1);
    assert_eq!(to_json(&g1), to_json(&f1));
    assert_eq!(u1, fu1);

    let (g2, o2, u2) = run_step(
        &mut units,
        &step2,
        TableDelta::Changed {
            slots: &[15, 20, 30, 99],
        },
    );
    match &o2.bodies {
        ArenaOrigins::PrefixIdentity {
            prefix_len,
            segments,
            removed_tail,
        } => {
            assert_eq!(*prefix_len, 2);
            // Delta-only StreamUnits does not retain clean rows for reclaim:
            // slot 15 is new, slot 20 is broken, slot 40 is clean Copy { 4, 1 },
            // open unit 50 closes, and slot 30 is removed.
            assert_eq!(
                segments,
                &[
                    TailSegment::Rows(vec![NEW, NEW]),
                    TailSegment::Copy {
                        old_start: 4,
                        len: 1,
                    },
                    TailSegment::Rows(vec![NEW]),
                ]
            );
            assert_eq!(removed_tail, &[2, 3, 5]);
        }
        other => panic!("expected PrefixIdentity for bodies, got {other:?}"),
    }
    match &o2.body_native_keys {
        ArenaOrigins::PrefixIdentity {
            prefix_len,
            segments,
            removed_tail,
        } => {
            assert_eq!(*prefix_len, 2);
            assert_eq!(
                segments,
                &[
                    TailSegment::Rows(vec![NEW, NEW]),
                    TailSegment::Copy {
                        old_start: 4,
                        len: 1,
                    },
                    TailSegment::Rows(vec![NEW]),
                ]
            );
            assert_eq!(removed_tail, &[2, 3, 5]);
        }
        other => panic!("expected PrefixIdentity for body_native_keys, got {other:?}"),
    }
    let (f2, fu2) = full_decode(&step2);
    assert_eq!(to_json(&g2), to_json(&f2));
    assert_eq!(u2, fu2);

    let (g3, o3, u3) = run_step(&mut units, &step3, TableDelta::Changed { slots: &[] });
    assert!(matches!(o3.bodies, ArenaOrigins::Identity(6)));
    let (f3, fu3) = full_decode(&step3);
    assert_eq!(to_json(&g3), to_json(&f3));
    assert_eq!(u3, fu3);

    // Pure shrink deleting early slot 10 and tail slot 40 while retaining clean spans.
    let step4 = vec![
        body_rec(0, 100, -1),
        body_rec(15, 301, -1),
        body_rec(20, 202, -1),
        body_rec(50, 105, 99),
        point_rec(99, 1.0),
    ];
    let (g4, o4, u4) = run_step(&mut units, &step4, TableDelta::Changed { slots: &[10, 40] });
    match &o4.bodies {
        ArenaOrigins::PrefixIdentity {
            prefix_len,
            segments,
            removed_tail,
        } => {
            assert_eq!(*prefix_len, 1);
            assert_eq!(
                segments,
                &[
                    TailSegment::Copy {
                        old_start: 2,
                        len: 2,
                    },
                    TailSegment::Copy {
                        old_start: 5,
                        len: 1,
                    },
                ]
            );
            assert_eq!(removed_tail, &[1, 4]);
        }
        other => panic!("expected PrefixIdentity for shrink, got {other:?}"),
    }
    let (f4, fu4) = full_decode(&step4);
    assert_eq!(to_json(&g4), to_json(&f4));
    assert_eq!(u4, fu4);
}

#[test]
fn stream_units_additive_trace_refusal_matches_serial_refusal_site() {
    use super::{Source, StreamUnits};
    use crate::brep::carriers::StreamCarriers;
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    // 32 independent units, each a body + name attribute (64 bytes retained per unit).
    let mut records = Vec::new();
    for i in 0..32_usize {
        let body_slot = i * 2;
        let attr_slot = body_slot + 1;
        let attr_ref = i64::try_from(attr_slot).unwrap();
        records.push(Record {
            index: body_slot,
            name: "body".into(),
            tokens: vec![Token::Ref(attr_ref), Token::Long(i64::try_from(i).unwrap())].into(),
            offset: body_slot,
            len: 1,
        });
        records.push(Record {
            index: attr_slot,
            name: "string_attrib-name_attrib-gen-attrib".into(),
            tokens: vec![Token::Str("name".into()), Token::Str("x".repeat(64))].into(),
            offset: attr_slot,
            len: 1,
        });
    }
    let mut updated = records.clone();
    updated[63].tokens = vec![Token::Str("name".into()), Token::Str("y".repeat(64))].into();
    updated[63].offset = 1000;

    let table = SubtypeTable::from_records(&records);
    let carriers = StreamCarriers::new(&table);
    let source = Source {
        bytes: &[0; 512],
        header: None,
        carriers: &carriers,
        stream: "stream",
        format: crate::asm_format!("f3d"),
    };

    let mut delta_units = StreamUnits::new();
    {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let _decoded = delta_units
            .decode_delta_sparse_with_workers(&ctx, &records, TableDelta::Full, source, 1, |_| {
                false
            })
            .unwrap();
    }

    let retained_budget = {
        let mut probe = delta_units.clone();
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let _decoded = probe
            .decode_delta_sparse_with_workers(
                &ctx,
                &updated,
                TableDelta::Changed { slots: &[63] },
                source,
                1,
                |_| false,
            )
            .unwrap();
        ctx.usage().retained
    };
    assert!(retained_budget > 128);

    let mut tight_policy = DecodePolicy::service();
    tight_policy.limits.max_retained_bytes = retained_budget - 1;

    let run_with_policy = |mut u: StreamUnits, delta: TableDelta<'_>| {
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(source.bytes, &arena, &tight_policy).unwrap();
        let out = ctx.try_transaction(&arena, |attempt| {
            u.decode_delta_sparse_with_workers(attempt, &updated, delta, source, 1, |_| false)
                .map(|_| ())
        });
        (
            out.err().map(|e| format!("{e:?}")),
            ctx.usage(),
            ctx.resource_refusal(),
        )
    };

    let delta_res = run_with_policy(delta_units, TableDelta::Changed { slots: &[63] });
    let mut full_units = StreamUnits::new();
    {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let _decoded = full_units
            .decode_delta_sparse_with_workers(&ctx, &records, TableDelta::Full, source, 1, |_| {
                false
            })
            .unwrap();
    }
    let full_res = run_with_policy(full_units, TableDelta::Full);
    assert!(delta_res.0.is_some());
    assert_eq!(delta_res, full_res);
}

#[test]
fn decode_delta_with_workers_matches_serial_across_full_and_delta() {
    use super::{Source, StreamUnits};
    use crate::brep::carriers::StreamCarriers;
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let mut records = Vec::new();
    for slot in 0..640_usize {
        records.push(Record {
            index: slot,
            name: "string_attrib-name_attrib-gen-attrib".into(),
            tokens: vec![Token::Str("name".into()), Token::Str(format!("e{slot}"))].into(),
            offset: slot,
            len: 1,
        });
    }
    let mut updated = records.clone();
    updated[17].tokens = vec![Token::Str("name".into()), Token::Str("updated".into())].into();
    updated[17].offset = 9000;

    let table = SubtypeTable::from_records(&records);
    let carriers = StreamCarriers::new(&table);
    let source = Source {
        bytes: &[0; 512],
        header: None,
        carriers: &carriers,
        stream: "stream",
        format: crate::asm_format!("f3d"),
    };

    let run = |max_workers: usize| {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(source.bytes, &arena, &DecodePolicy::service()).unwrap();
        let mut units = StreamUnits::new();
        let _full = units
            .decode_delta_sparse_with_workers(
                &ctx,
                &records,
                TableDelta::Full,
                source,
                max_workers,
                |_| false,
            )
            .unwrap();
        let usage_after_full = ctx.usage();
        let delta = units
            .decode_delta_sparse_with_workers(
                &ctx,
                &updated,
                TableDelta::Changed { slots: &[17] },
                source,
                max_workers,
                |_| false,
            )
            .unwrap();
        (
            delta.new_rows.attributes.len(),
            format!("{:?}", delta.origins),
            usage_after_full,
            ctx.usage(),
        )
    };

    let serial = run(1);
    let parallel = run(4);
    assert_eq!(parallel, serial);
    assert_eq!(serial.0, 0);
}

#[test]
fn purpose_unit_slims_unused_native_arenas_and_attributes_keeping_body_keys() {
    use super::super::carriers::StreamCarriers;
    use super::{Source, StreamUnits, TableDelta};
    use crate::nurbs::toks::SubtypeTable;
    use crate::sab::{Record, Token};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let records = vec![
        Record {
            index: 1,
            name: "body".into(),
            tokens: vec![Token::Ref(2), Token::Long(42)].into(),
            offset: 0,
            len: 1,
        },
        Record {
            index: 2,
            name: "lump".into(),
            tokens: vec![Token::Ref(3), Token::Ref(1)].into(),
            offset: 1,
            len: 1,
        },
        Record {
            index: 3,
            name: "shell".into(),
            tokens: vec![Token::Ref(4), Token::Ref(2)].into(),
            offset: 2,
            len: 1,
        },
        Record {
            index: 4,
            name: "face".into(),
            tokens: vec![Token::Long(7), Token::Ref(3)].into(),
            offset: 3,
            len: 1,
        },
        Record {
            index: 5,
            name: "string_attrib-name_attrib-gen-attrib".into(),
            tokens: vec![
                Token::Ref(1),
                Token::Str("name".into()),
                Token::Str("b".into()),
            ]
            .into(),
            offset: 4,
            len: 1,
        },
    ];
    let table = SubtypeTable::from_records(&records);
    let carriers = StreamCarriers::new(&table);
    let arena = DecodeArena::new();
    let bytes = [0_u8; 16];
    let (ctx, _) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).unwrap();
    let mut units = StreamUnits::new();
    let decoded = units
        .decode_delta_sparse_with_workers(
            &ctx,
            &records,
            TableDelta::Full,
            Source {
                bytes: &bytes,
                header: None,
                carriers: &carriers,
                stream: "unit_slim",
                format: crate::asm_format!("f3d"),
            },
            1,
            |_| false,
        )
        .unwrap();
    let g = &decoded.new_rows;
    assert_eq!(g.bodies.len(), 1);
    assert_eq!(g.body_native_keys.len(), 1);
    assert!(g.attributes.is_empty());
    assert!(g.edge_continuities.is_empty());
    assert!(g.edge_ownerships.is_empty());
    assert!(g.vertex_ownerships.is_empty());
    assert!(g.face_sidedness.is_empty());
    assert!(g.face_native_keys.is_empty());
    assert!(g.tolerant_coedge_parameters.is_empty());
    assert!(g.tolerant_edge_tails.is_empty());
    assert!(g.tolerant_vertex_tails.is_empty());
    assert!(g.mesh_surface_sentinels.is_empty());
    assert!(g.wire_topologies.is_empty());
    assert!(g.transform_hints.is_empty());
}
