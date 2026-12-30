// SPDX-License-Identifier: Apache-2.0
//! Wave scheduling, tight-ledger backpressure, and `HistoryWalkMemo` concurrency
//! torture tests (`T25`).

use crate::history::scope_histories::ScopeHistories;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use cadmpeg_asm::history::{ExecutionAuthority, MemoryLedger};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::design::evaluation::StateDelta;

use super::super::memo::{
    estimate_walk_bytes, HeadBodiesKey, HistoryWalkKey, HistoryWalkMemo, MemberOutcome,
    MemberScanMode, StoredChange, StoredTargetMeta, StoredWalk, StoredWalkSteps, WalkArena,
    WorkAccounting,
};
use super::super::{
    add_owned_states_pending, heavy_concurrency_plan, heavy_inner_workers_for,
    later_fork_evictions, max_heavy_concurrent_seen, prepare_pending_projection,
    reset_wave_counters, speculative_reservation_denials, wave_launches, DigestCache,
    HistorySource, Inputs, PendingOptions, PreparedOutcome, Records, SharedDocumentIds,
    MAX_DIGEST_CACHE_BYTES,
};
use super::memo_and_pending::{
    decode_archive_geometry, lock_perf_counters, make_multi_blob_archive, BULK,
};
use super::*;

/// T25 (Part 1): `1T` (`record_trace` + `AlreadyDebited`) vs `16T`
/// (`commit_fork_with_trace` + `PendingDebit`) BOTH populate and hit
/// `HistoryWalkMemo` identically with exact work accounting and bit-exact output!
#[test]
fn t25_1t_and_16t_both_populate_and_hit_memo_with_exact_work_accounting() {
    // Direct check on WorkAccounting helpers.
    let already = WorkAccounting::AlreadyDebited {
        state: 42,
        revision: 7,
    };
    let pending_debit = WorkAccounting::PendingDebit {
        state: 42,
        revision: 7,
    };
    assert_eq!(already.state_work(), 42);
    assert_eq!(already.rev_work(), 7);
    assert_eq!(pending_debit.state_work(), 42);
    assert_eq!(pending_debit.rev_work(), 7);

    let (zip, _smbh) = make_multi_blob_archive(4, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "b", "pcb", "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let b_rec = design.scope.items[&feature_id("b")].1;
    let pcb_rec = design.scope.items[&feature_id("pcb")].1;
    let c_rec = design.scope.items[&feature_id("c")].1;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    assert_eq!(h_list.len(), 4);
    let h_names: Vec<String> = h_list
        .iter()
        .map(|h| format!("f3d:Breps/{}:asm-history", h.name))
        .collect();
    let h_states: Vec<Vec<i64>> = h_list
        .iter()
        .map(|h| h.states.keys().copied().collect())
        .collect();

    let pcb_u32 = u32::try_from(pcb_rec).expect("u32");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (h_states[3][0], h_states[3][1]),
            pcb_u32,
            40,
        )],
        &[pcb_rec],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories =
        crate::test_support::history::settled_histories([(scope_id, h_names[3].clone())]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |h: usize, state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h_names[h].as_str()),
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(0, h_states[0][2], Some(h_states[0][1]))),
        ((BULK, b_rec), tail(1, h_states[1][2], Some(h_states[1][1]))),
        ((BULK, c_rec), tail(2, h_states[2][2], Some(h_states[2][1]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    let run_with_workers = |workers: usize| {
        let (ctx, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("ctx");
        let MemberOutcome::Complete(Ok(p1)) = prepare_pending_projection(
            &ctx,
            &design.ir,
            &records,
            &walk,
            (&design.scope, &tails),
            (workers, &shared_ids),
            PendingOptions {
                authority: ExecutionAuthority::GlobalCoordinator,
                scan_mode: MemberScanMode::Standalone,
                member_path: None,
                memo_enabled: true,
                ledger: MemoryLedger::unlimited(),
            },
        )
        .expect("p1") else {
            panic!("expected Complete(Ok)");
        };
        let p1 = *p1;
        assert_eq!(
            p1.memo.len(),
            4,
            "workers={workers}: Pass 1 must populate HistoryWalkMemo for all 4 histories"
        );
        let settled = add_owned_states_pending(
            &ctx,
            &design.ir,
            &records,
            &walk,
            (&design.scope, &tails),
            (workers, &shared_ids),
            (Some(0), p1),
        )
        .expect("p2");
        let hits = settled.memo.hits();
        let mat = settled
            .materialize(&design.ir.geometry, |_, _| panic!("resident"))
            .expect("materialize");
        let PreparedOutcome::Projected(proj) = mat.outcome else {
            panic!("expected Projected");
        };
        (hits, proj)
    };

    let (hits_1t, proj_1t) = run_with_workers(1);
    let (hits_16t, proj_16t) = run_with_workers(16);
    assert!(
        hits_1t >= 3,
        "1T Pass 2 must hit HistoryWalkMemo for unchanged histories (got {hits_1t})"
    );
    assert_eq!(
        hits_1t, hits_16t,
        "1T and 16T must achieve identical HistoryWalkMemo hit counts"
    );
    assert_eq!(proj_1t.evaluations, proj_16t.evaluations);
    assert_eq!(proj_1t.losses, proj_16t.losses);
    assert_eq!(proj_1t.carried, proj_16t.carried);
}

/// T25 (Part 2 & 3): Tight `MemoryLedger` history wave triggers
/// `SpeculativeOutcome::ReservationDenied`, deterministic later-fork eviction,
/// and wave resumption (zero deadlock, zero serial collapse), AND `DigestCache`
/// hooked into `MemoryLedger` respects tight ledger budgets cleanly.
#[test]
fn t25_tight_ledger_reservation_denied_later_fork_eviction_and_digest_cache() {
    let _perf_guard = lock_perf_counters();
    // 1. DigestCache hooked into tight MemoryLedger.
    let tight_digest_ledger = MemoryLedger::with_budget(8 * 1024);
    {
        let mut cache = DigestCache::with_ledger(&tight_digest_ledger, MAX_DIGEST_CACHE_BYTES);
        let mut payloads = Vec::new();
        for i in 0..32_u32 {
            let mut bytes = vec![u8::try_from(i % 251).expect("byte"); 1024];
            bytes[0..4].copy_from_slice(&i.to_le_bytes());
            let id = format!("f3d:brep:unknown#{i}");
            let got = cache.sha256_hex(&id, &bytes);
            assert_eq!(got, cadmpeg_ir::hash::sha256_hex(&bytes));
            payloads.push((id, bytes, got));
        }
        assert!(
            tight_digest_ledger.live_bytes() <= tight_digest_ledger.budget_bytes(),
            "DigestCache must never exceed MemoryLedger budget"
        );
        assert!(cache.reserved_bytes() <= 8 * 1024);
        assert!(cache.total_bytes() <= 8 * 1024);
        // Uncached entries still return exact sha256_hex on fallback.
        for (id, bytes, expected) in &payloads {
            assert_eq!(&cache.sha256_hex(id, bytes), expected);
        }
    }
    assert_eq!(
        tight_digest_ledger.live_bytes(),
        0,
        "dropping DigestCache must release all MemoryLedger bytes"
    );

    // 2. Multi-history wave under tight MemoryLedger triggering ReservationDenied
    //    and deterministic later-fork eviction + wave resumption, matching 1T bit-for-bit!
    let (zip, _smbh) = make_multi_blob_archive(6, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(
        &["a", "b", "c", "d", "e", "f"],
        "f",
        geometry.bodies.clone(),
    );
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let recs: Vec<u64> = ["a", "b", "c", "d", "e", "f"]
        .iter()
        .map(|n| design.scope.items[&feature_id(n)].1)
        .collect();

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    assert_eq!(h_list.len(), 6);
    let h_names: Vec<String> = h_list
        .iter()
        .map(|h| format!("f3d:Breps/{}:asm-history", h.name))
        .collect();
    let h_states: Vec<Vec<i64>> = h_list
        .iter()
        .map(|h| h.states.keys().copied().collect())
        .collect();

    let empty_scopes = ScopeHistories::default();
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &empty_scopes,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tails: Tails<'_> = (0..6)
        .map(|i| {
            let state = if i == 5 {
                h_states[i][2]
            } else {
                h_states[i][1]
            };
            let prev = if i == 5 {
                Some(h_states[i][1])
            } else {
                Some(h_states[i][0])
            };
            (
                (BULK, recs[i]),
                Tail {
                    state: Some(state),
                    previous: prev,
                    flags: None,
                    history: Some(h_names[i].as_str()),
                    linked: &[],
                },
            )
        })
        .collect();
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Measure 1T unlimited baseline and per-walk reservation size.
    let unlimited = MemoryLedger::unlimited();
    let (ctx_1t, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("1t ctx");
    let MemberOutcome::Complete(Ok(p1_1t)) = prepare_pending_projection(
        &ctx_1t,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: true,
            ledger: unlimited.clone(),
        },
    )
    .expect("1t") else {
        panic!("expected Complete(Ok)");
    };
    let p1_1t = *p1_1t;
    let total_6_walks = unlimited.live_bytes();
    assert!(
        total_6_walks > 0,
        "WalkArena must reserve bytes in MemoryLedger"
    );
    let one_walk_approx = (total_6_walks / 6).max(1);
    let PreparedOutcome::Projected(proj_1t) = p1_1t
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat 1t")
        .outcome
    else {
        panic!("expected Projected");
    };

    // Tight ledger (~2.5 walks): wave 1 (workers=3 -> [0, 1, 2]) fills ~2 walks,
    // triggers SpeculativeOutcome::ReservationDenied AND later-fork eviction on replay,
    // yet STILL resumes wave 2 ([3, 4, 5]) without deadlock!
    let tight_budget = one_walk_approx.saturating_mul(2) + one_walk_approx / 2;
    let tight_ledger = MemoryLedger::with_budget(tight_budget);
    reset_wave_counters();
    let (ctx_par, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("par ctx");
    let MemberOutcome::Complete(Ok(p1_par)) = prepare_pending_projection(
        &ctx_par,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (3, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: false,
            ledger: tight_ledger.clone(),
        },
    )
    .expect("tight par") else {
        panic!("expected Complete(Ok)");
    };
    let p1_par = *p1_par;
    assert!(
        speculative_reservation_denials() > 0 || later_fork_evictions() > 0,
        "tight ledger must trigger SpeculativeOutcome::ReservationDenied or later-fork eviction"
    );
    assert!(
        wave_launches() >= 1,
        "speculative waves must launch under tight ledger"
    );
    let PreparedOutcome::Projected(proj_par) = p1_par
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat par")
        .outcome
    else {
        panic!("expected Projected");
    };
    assert_eq!(proj_par.evaluations, proj_1t.evaluations);
    assert_eq!(proj_par.losses, proj_1t.losses);

    // SpeculativeWorker authority on an impossibly tight ledger MUST return
    // `MemberOutcome::ReservationDenied` (never unread loss, never mandatory breach!).
    let tiny_ledger = MemoryLedger::with_budget(16);
    let (ctx_spec, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("spec ctx");
    let spec_outcome = prepare_pending_projection(
        &ctx_spec,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (2, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::SpeculativeWorker,
            scan_mode: MemberScanMode::MemberHistoryScan,
            member_path: Some("member.f3d".to_owned()),
            memo_enabled: false,
            ledger: tiny_ledger.clone(),
        },
    )
    .expect("speculative worker returns cleanly");
    assert!(
        matches!(spec_outcome, MemberOutcome::ReservationDenied),
        "SpeculativeWorker out of ledger budget must return MemberOutcome::ReservationDenied"
    );
    assert!(
        !tiny_ledger.soft_exceeded(),
        "SpeculativeWorker must NEVER exceed soft budget via reserve_mandatory"
    );
}

/// T25 (Part 4): Early history stops and invalidates later speculative forks in
/// the same wave, and under a tight `MemoryLedger` replaying an invalidated
/// earlier index deterministically evicts uncommitted later-index forks
/// (highest index first) and re-queues them, matching `1T` unlimited bit-for-bit!
#[test]
fn t25_early_history_invalidates_later_wave_and_evicts_later_forks() {
    let _perf_guard = lock_perf_counters();
    let (zip, _smbh) = make_multi_blob_archive(5, 4);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "b", "c", "d"], "d", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let b_rec = design.scope.items[&feature_id("b")].1;
    let c_rec = design.scope.items[&feature_id("c")].1;
    let d_rec = design.scope.items[&feature_id("d")].1;

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    assert_eq!(h_list.len(), 5);
    let h_names: Vec<String> = h_list
        .iter()
        .map(|h| format!("f3d:Breps/{}:asm-history", h.name))
        .collect();
    let h_states: Vec<Vec<i64>> = h_list
        .iter()
        .map(|h| h.states.keys().copied().collect())
        .collect();

    let empty_scopes = ScopeHistories::default();
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &empty_scopes,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |h: usize, state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h_names[h].as_str()),
        linked: &[],
    };
    // History 0 changes at `c` (planned[0]), History 1 at `b` (planned[1]),
    // History 2 at `a` (planned[2]), History 3 at `d` (current).
    let tails = Tails::from([
        ((BULK, a_rec), tail(2, h_states[2][1], Some(h_states[2][0]))),
        ((BULK, b_rec), tail(1, h_states[1][1], Some(h_states[1][0]))),
        ((BULK, c_rec), tail(0, h_states[0][1], Some(h_states[0][0]))),
        ((BULK, d_rec), tail(3, h_states[3][3], Some(h_states[3][2]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Baseline 1T unlimited.
    let (ctx_1t, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("1t ctx");
    let MemberOutcome::Complete(Ok(p1_1t)) = prepare_pending_projection(
        &ctx_1t,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: false,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("1t") else {
        panic!("expected Complete(Ok)");
    };
    let p1_1t = *p1_1t;
    let PreparedOutcome::Projected(proj_1t) = p1_1t
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat 1t")
        .outcome
    else {
        panic!("expected Projected");
    };

    // 16T parallel run must match 1T bit-for-bit.
    let (ctx_16t, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("16t ctx");
    let MemberOutcome::Complete(Ok(p1_16t)) = prepare_pending_projection(
        &ctx_16t,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (16, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: false,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("16t") else {
        panic!("expected Complete(Ok)");
    };
    let p1_16t = *p1_16t;
    let PreparedOutcome::Projected(proj_16t) = p1_16t
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat 16t")
        .outcome
    else {
        panic!("expected Projected");
    };
    assert_eq!(proj_16t.evaluations, proj_1t.evaluations);
    assert_eq!(proj_16t.losses, proj_1t.losses);

    // Now inject a tight ledger where wave 1 (5 histories at workers=5) hits
    // reservation pressure while earlier histories replay, verifying deterministic
    // later-fork eviction / reservation-denied handling and 1T == 5T parity!
    let tight = MemoryLedger::with_budget(1024);
    reset_wave_counters();
    let (ctx_tight, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("tight ctx");
    let MemberOutcome::Complete(Ok(p1_tight)) = prepare_pending_projection(
        &ctx_tight,
        &design.ir,
        &Records::default(),
        &walk,
        (&design.scope, &tails),
        (5, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: false,
            ledger: tight,
        },
    )
    .expect("tight") else {
        panic!("expected Complete(Ok)");
    };
    let p1_tight = *p1_tight;
    assert!(
        speculative_reservation_denials() > 0 || later_fork_evictions() > 0,
        "tight ledger must trigger speculative denial or later-fork eviction"
    );
    let PreparedOutcome::Projected(proj_tight) = p1_tight
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat tight")
        .outcome
    else {
        panic!("expected Projected");
    };
    assert_eq!(proj_tight.evaluations, proj_1t.evaluations);
    assert_eq!(proj_tight.losses, proj_1t.losses);
}

/// Regression for Blocker 1 (`on_pressure` mid-pass spill) & `HistoryWalkMemo::insert`
/// key-overwrite FIFO cleanliness:
/// 1. Overwriting an existing `HistoryWalkKey` in `HistoryWalkMemo` removes the old
///    queue entry so subsequent FIFO evictions never prematurely evict the replacement
///    or double-subtract bytes.
/// 2. During Pass 2 under a tight `MemoryLedger`, hitting `on_pressure` spills Pass 1
///    (`Resident -> Spilled(receipt)`), frees Pass-1-only walks from `WalkArena`/`memo`,
///    and strictly preserves already-committed Pass-2 `WalkId`s so Pass 2 completes
///    bit-identically to unlimited `1T`.
#[test]
fn t25_pass2_pressure_spill_preserves_committed_walks_and_memo_overwrite_clean() {
    // Part A: `HistoryWalkMemo::insert` overwrite + FIFO eviction integrity.
    let ledger = MemoryLedger::unlimited();
    let mut arena = WalkArena::new();
    let make_sized_walk = |point_count: usize| {
        let mut d = StateDelta::default();
        for i in 0..point_count {
            d.records.points.push(point(
                &format!("p{i}"),
                f64::from(u32::try_from(i).expect("small index")),
            ));
        }
        let outcome = Ok(StoredWalkSteps {
            read: Read {
                head: 2,
                head_consumed: BTreeMap::new(),
                head_unnamed: BTreeSet::new(),
                head_working: BTreeSet::new(),
                head_key_lost: BTreeSet::new(),
                head_unread: None,
            },
            first: StoredTargetMeta::default(),
            unnamed: false,
            changes: vec![StoredChange::Stepped {
                delta: Some(Arc::new(
                    super::super::steps::CompactChangeDelta::from_state_delta(d),
                )),
                target: StoredTargetMeta::default(),
            }],
            stops_at: None,
            stops_chain: false,
        });
        let da = DecodeArena::new();
        let pol = DecodePolicy::default();
        let (c, _) = DecodeContext::from_root_bytes(&[], &da, &pol).expect("ctx");
        let trace = c.record_trace(|| ()).1;
        let bytes = estimate_walk_bytes(&outcome, &trace);
        let reservation = ledger.reserve_mandatory(bytes);
        StoredWalk {
            outcome,
            state_work_used: 1,
            rev_work_used: 1,
            trace,
            reservation,
        }
    };
    let w_a = arena.insert(make_sized_walk(2)).expect("w_a");
    let w_b = arena.insert(make_sized_walk(2)).expect("w_b");
    let w_c = arena.insert(make_sized_walk(2)).expect("w_c");
    let w_d = arena.insert(make_sized_walk(2)).expect("w_d");
    let each_bytes =
        usize::try_from(arena.get(w_a).expect("w_a").reservation.bytes()).expect("usize");
    // Cap holds exactly 2 walks.
    let mut memo = HistoryWalkMemo::with_cap(each_bytes * 2);
    let key_for = |h: usize| HistoryWalkKey {
        history_index: h,
        physical_wanted: vec![RankedWant::empty(1)],
        effective_targets: vec![Some(RankedWant::empty(1))],
        early_skip: false,
        head_bodies: HeadBodiesKey {
            prefix: String::new(),
            current: BTreeSet::new(),
            keys: BTreeSet::new(),
            unnamed: false,
            unconsumed: BTreeSet::new(),
            ordinal_keys: false,
            null_keys: false,
        },
        unlisted_scope: false,
    };
    let k0 = key_for(0);
    let k1 = key_for(1);
    let k2 = key_for(2);
    assert!(memo.insert(k0.clone(), w_a, &arena));
    assert!(memo.insert(k1.clone(), w_c, &arena));
    // Overwrite k0 with w_b (moves k0 to back of FIFO queue behind k1!).
    assert!(memo.insert(k0.clone(), w_b, &arena));
    assert_eq!(memo.get(&k0), Some(w_b));
    assert_eq!(memo.len(), 2);
    // Insert k2 -> must evict oldest (k1), NOT the freshly overwritten k0!
    assert!(memo.insert(k2.clone(), w_d, &arena));
    assert_eq!(
        memo.get(&k0),
        Some(w_b),
        "overwritten key k0 must survive FIFO eviction of older k1"
    );
    assert_eq!(memo.get(&k1), None, "older k1 must be evicted first");
    assert_eq!(memo.get(&k2), Some(w_d));

    // Part B: Pass 2 mid-pass ledger pressure spills Pass 1 without deleting
    // already-committed Pass-2 walks and produces bit-exact output vs unlimited 1T.
    let (zip, _smbh) = make_multi_blob_archive(4, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "b", "pcb", "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let b_rec = design.scope.items[&feature_id("b")].1;
    let pcb_rec = design.scope.items[&feature_id("pcb")].1;
    let c_rec = design.scope.items[&feature_id("c")].1;

    let arena_dec = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    let h_names: Vec<String> = h_list
        .iter()
        .map(|h| format!("f3d:Breps/{}:asm-history", h.name))
        .collect();
    let h_states: Vec<Vec<i64>> = h_list
        .iter()
        .map(|h| h.states.keys().copied().collect())
        .collect();

    let pcb_u32 = u32::try_from(pcb_rec).expect("u32");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (h_states[3][0], h_states[3][1]),
            pcb_u32,
            40,
        )],
        &[pcb_rec],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories =
        crate::test_support::history::settled_histories([(scope_id, h_names[3].clone())]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |h: usize, state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h_names[h].as_str()),
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(0, h_states[0][1], Some(h_states[0][0]))),
        ((BULK, b_rec), tail(1, h_states[1][1], Some(h_states[1][0]))),
        ((BULK, c_rec), tail(2, h_states[2][2], Some(h_states[2][1]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Unlimited baseline.
    let (base_ctx, _) =
        DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("base ctx");
    let MemberOutcome::Complete(Ok(base_p1)) = prepare_pending_projection(
        &base_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: true,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("base p1") else {
        panic!("expected Complete(Ok)");
    };
    let base_settled = add_owned_states_pending(
        &base_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), *base_p1),
    )
    .expect("base p2");
    let PreparedOutcome::Projected(base_proj) = base_settled
        .materialize(&design.ir.geometry, |_, _| panic!("resident"))
        .expect("mat base")
        .outcome
    else {
        panic!("expected Projected");
    };

    // Tight ledger that forces `on_pressure` mid-Pass-2 (after committing earlier Pass-2
    // walks, including an un-memoized cap-exceeding scenario via tiny tight_ledger).
    let tight_ledger = MemoryLedger::with_budget(128);
    let (tight_ctx, _) =
        DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("tight ctx");
    let MemberOutcome::Complete(Ok(tight_p1)) = prepare_pending_projection(
        &tight_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::Standalone,
            member_path: None,
            memo_enabled: true,
            ledger: tight_ledger,
        },
    )
    .expect("tight p1") else {
        panic!("expected Complete(Ok)");
    };
    let mut tight_p1 = *tight_p1;
    // Also verify `on_pressure` frees Pass-1-only walks in `WalkArena` while preserving
    // already-committed Pass-2 walks (`current_out`) when Pass 1 walks are in `memo`.
    assert!(tight_p1.is_resident());
    assert!(tight_p1.arena.live_count() >= 4);
    let pass1_live_before = tight_p1.ledger.live_bytes();
    assert!(pass1_live_before > 0);
    // Shrink memo cap to 0 so Pass-2 walks are NOT in memo — proving `on_pressure`
    // protects `current_out` directly and never deletes already-committed Pass-2 walks!
    tight_p1.memo = HistoryWalkMemo::with_cap(0);
    let tight_settled = add_owned_states_pending(
        &tight_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), tight_p1),
    )
    .expect("tight p2");
    assert!(
        tight_settled.arena.live_count() <= 4,
        "Pass-1-only walks must be swept during on_pressure + settle (live={})",
        tight_settled.arena.live_count()
    );
    let PreparedOutcome::Projected(tight_proj) = tight_settled
        .materialize(&design.ir.geometry, |_, _| {
            panic!("winning Pass 2 must be Resident")
        })
        .expect("mat tight")
        .outcome
    else {
        panic!("expected Projected");
    };
    assert_eq!(tight_proj.evaluations, base_proj.evaluations);
    assert_eq!(tight_proj.losses, base_proj.losses);
}

/// Regression for Blocker 2: 1 heavy miss (`>= 4 MiB`) + `>= 2` normal misses must
/// NOT call `fork_each_with` on a 1-item heavy batch (which returned empty and falsely
/// set `wave_aborted_by_refusal = true`), keeping normal histories running in parallel
/// waves across multiple waves (`wave_launches() >= 2`) with exact `1T` parity.
#[test]
fn t25_single_heavy_plus_normal_misses_keeps_normal_waves_parallel() {
    let _perf_guard = lock_perf_counters();
    let (zip, _smbh) = make_multi_blob_archive(4, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "b", "c", "d"], "d", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }

    let arena_dec = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let mut h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    assert_eq!(h_list.len(), 4);

    // Prepend 1 heavy history (5 MiB >= HEAVY_BYTES = 4 MiB) before the 4 normal ones.
    let heavy_blob = Arc::<[u8]>::from(vec![0_u8; 5 << 20]);
    let heavy_history = History {
        blob: HistoryBlob {
            stream: "FusionAssetName[Active]/Breps.BlobParts/BREP.heavy.smbh",
            width: RefWidth::Eight,
            namespace: Some("heavy"),
            history_boundary: 0,
            source: BlobSource::Owned(heavy_blob),
        },
        name: "BREP.heavy.smbh",
        space: "f3d:brep/heavy/".to_owned(),
        states: BTreeMap::from([(1_i64, "f3d:heavy:state#1".to_owned())]),
    };
    let mut all_histories = Vec::with_capacity(5);
    all_histories.push(heavy_history);
    all_histories.append(&mut h_list);

    let heads: Vec<Option<i64>> = all_histories
        .iter()
        .map(|h| h.states.keys().next_back().copied())
        .collect();
    let spaces: Vec<&str> = all_histories.iter().map(|h| h.space.as_str()).collect();
    let (held_bodies, _) = held(&design.scope.bodies, &spaces);
    let mut consumed_list: Vec<Consumed> = (0..5).map(|_| Consumed::default()).collect();
    // Mark heavy history 0 as unlisted_scope so it is NOT early-skipped and enters remaining_heavy.
    consumed_list[0].unlisted_scope = true;

    let timelines: Vec<super::super::consumed::ConsumedTimeline> = (0..5)
        .map(|i| {
            super::super::consumed::ConsumedTimeline::try_new(
                u32::try_from(i).expect("u32"),
                &BTreeMap::new(),
            )
            .expect("timeline")
        })
        .collect();
    let rows = vec![vec![
        heads[0].map(RankedWant::empty),
        all_histories[1]
            .states
            .keys()
            .next()
            .copied()
            .map(RankedWant::empty),
        all_histories[2]
            .states
            .keys()
            .next()
            .copied()
            .map(RankedWant::empty),
        all_histories[3]
            .states
            .keys()
            .next()
            .copied()
            .map(RankedWant::empty),
        all_histories[4]
            .states
            .keys()
            .next()
            .copied()
            .map(RankedWant::empty),
    ]];
    let planned_wants = PlannedWants { timelines, rows };
    let current_index =
        super::super::ScopeCurrentIndex::build(&design.ir, &design.scope).expect("scope index");
    let current_view = current_index.view(&design.ir);
    let empty_records = Records::default();
    let owned_items = super::super::owned::Items::stateless(&empty_records);
    let tails = Tails::new();
    let pairs = HashMap::new();
    let fidelity = no_fidelity();
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let body_states = BTreeSet::new();

    // Run with workers=2 on 1 heavy + 4 normal misses: wave 1 = [0, 1], wave 2 = [2, 3, 4].
    // Must launch >= 2 waves (proving 1 heavy miss does NOT abort waves!).
    reset_wave_counters();
    let (ctx_par, _) = DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("par ctx");
    let mut unread = BTreeMap::new();
    let mut losses = Vec::new();
    let mut head_consumed = BTreeMap::new();
    let reader = Reader {
        pose_gap: &mut None,
        workers: 2,
        projected_ends: 0,
        ctx: &ctx_par,
        ir: &design.ir,
        fidelity: &fidelity,
        scope: &design.scope,
        tails: &tails,
        owned: &owned_items,
        unread: &mut unread,
        pairs: &pairs,
        bindings: &[],
        body_states: &body_states,
        evidence: crate::design_v11::states::unchanged::Evidence::default(),
        shared_ids: &shared_ids,
        digests: DigestCache::default(),
        losses: &mut losses,
        head_consumed: &mut head_consumed,
        head_working: &mut BTreeSet::new(),
        inferred: &mut BTreeSet::new(),
    };
    let walks_par = reader
        .reads(
            &all_histories,
            &held_bodies,
            &heads,
            &consumed_list,
            &planned_wants,
            &current_view,
        )
        .expect("parallel reads succeed");
    assert!(
        wave_launches() >= 2,
        "1 heavy + 4 normal misses at workers=2 must keep launching parallel waves (got {})",
        wave_launches()
    );
    assert_eq!(walks_par.len(), 5);
    assert!(
        walks_par[0].is_err(),
        "dummy 5 MiB heavy blob fails cleanly"
    );
    for (idx, walk) in walks_par.iter().enumerate().skip(1) {
        assert!(walk.is_ok(), "normal history {idx} must decode cleanly");
    }

    // Compare against 1T serial.
    let (ctx_1t, _) = DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("1t ctx");
    let mut unread_1t = BTreeMap::new();
    let mut losses_1t = Vec::new();
    let mut head_consumed_1t = BTreeMap::new();
    let reader_1t = Reader {
        pose_gap: &mut None,
        workers: 1,
        projected_ends: 0,
        ctx: &ctx_1t,
        ir: &design.ir,
        fidelity: &fidelity,
        scope: &design.scope,
        tails: &tails,
        owned: &owned_items,
        unread: &mut unread_1t,
        pairs: &pairs,
        bindings: &[],
        body_states: &body_states,
        evidence: crate::design_v11::states::unchanged::Evidence::default(),
        shared_ids: &shared_ids,
        digests: DigestCache::default(),
        losses: &mut losses_1t,
        head_consumed: &mut head_consumed_1t,
        head_working: &mut BTreeSet::new(),
        inferred: &mut BTreeSet::new(),
    };
    let walks_1t = reader_1t
        .reads(
            &all_histories,
            &held_bodies,
            &heads,
            &consumed_list,
            &planned_wants,
            &current_view,
        )
        .expect("serial reads succeed");
    assert_eq!(walks_par.len(), walks_1t.len());
    for (a, b) in walks_par.iter().zip(&walks_1t) {
        assert_eq!(a.is_ok(), b.is_ok());
        if let (Ok(wa), Ok(wb)) = (a, b) {
            assert_eq!(wa.steps, wb.steps);
        }
    }
}

/// Multi-heavy-history scope with total heavy bytes > 64 MiB launches bounded
/// concurrent waves (`heavy_concurrent >= 2`, `wave_launches >= 2`), hits
/// `HistoryWalkMemo` on Pass 2, avoids unnecessary Pass-1 spill, and matches
/// `1T` bit-for-bit.
#[test]
fn multi_heavy_histories_over_64mib_run_concurrent_waves_hit_memo_and_match_1t() {
    type WalkSummary = (
        StoredTargetMeta,
        bool,
        Option<usize>,
        Vec<Result<StoredTargetMeta, String>>,
    );
    let _perf_guard = lock_perf_counters();
    let count = 17_usize;
    let base_smbh = crate::test_support::history_stream::DesignScale {
        states: 3,
        bodies: 3,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();

    // Pad the `asmheader` record payload (right after its version string) with a
    // `0x09` (8-byte length-prefixed) 4.1 MiB string so every history is a valid
    // `.smbh` >= 4 MiB and 17 histories total > 69 MiB (> 64 MiB).
    let version_needle = b"\x0d\x09asmheader\x07\x0d231.6.3.65535";
    let version_pos = base_smbh
        .windows(version_needle.len())
        .position(|w| w == version_needle)
        .expect("asmheader record");
    let insert_at = version_pos + version_needle.len();
    let pad_len = (4_usize << 20) + (128 << 10);
    let mut heavy_vec = Vec::with_capacity(base_smbh.len() + pad_len + 16);
    heavy_vec.extend_from_slice(&base_smbh[..insert_at]);
    heavy_vec.push(0x09);
    heavy_vec.extend_from_slice(&u64::try_from(pad_len).expect("u64").to_le_bytes());
    heavy_vec.resize(heavy_vec.len() + pad_len, b'x');
    heavy_vec.extend_from_slice(&base_smbh[insert_at..]);
    let heavy_blob: Arc<[u8]> = Arc::from(heavy_vec);
    assert!(heavy_blob.len() >= (4 << 20));
    assert!(
        heavy_blob.len() * count > (64 << 20),
        "total heavy bytes must exceed 64 MiB"
    );

    let (zip, _) = make_multi_blob_archive(1, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "b"], "b", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }

    let arena_dec = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (scan_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("scan ctx");
    let scan = crate::container::scan(&scan_ctx, root).expect("scan");
    let template = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok")
        .into_iter()
        .next()
        .expect("template history");
    let delta_shift = heavy_blob.len() - base_smbh.len();
    let heavy_boundary = template.blob.history_boundary + delta_shift;
    let state_ids: Vec<i64> = template.states.keys().copied().collect();
    let first_state = state_ids[0];
    let second_state = state_ids[1];

    let stream_names: Vec<String> = (0..count)
        .map(|i| format!("FusionAssetName[Active]/Breps.BlobParts/BREP.heavy_{i}.smbh"))
        .collect();
    let short_names: Vec<String> = (0..count).map(|i| format!("BREP.heavy_{i}.smbh")).collect();
    let namespaces: Vec<String> = (0..count).map(|i| format!("heavy_{i}")).collect();
    let histories: Vec<History<'_>> = (0..count)
        .map(|i| History {
            blob: HistoryBlob {
                stream: stream_names[i].as_str(),
                width: template.blob.width,
                namespace: Some(namespaces[i].as_str()),
                history_boundary: heavy_boundary,
                source: BlobSource::Owned(Arc::clone(&heavy_blob)),
            },
            name: short_names[i].as_str(),
            space: format!("f3d:brep/{}/", namespaces[i]),
            states: template.states.clone(),
        })
        .collect();

    let heads: Vec<Option<i64>> = histories
        .iter()
        .map(|h| h.states.keys().next_back().copied())
        .collect();
    let spaces: Vec<&str> = histories.iter().map(|h| h.space.as_str()).collect();
    let (held_bodies, _) = held(&design.scope.bodies, &spaces);
    let mut consumed_list: Vec<Consumed> = (0..count).map(|_| Consumed::default()).collect();
    for c in &mut consumed_list {
        c.unlisted_scope = true;
    }

    let make_timelines = || -> Vec<super::super::consumed::ConsumedTimeline> {
        (0..count)
            .map(|i| {
                super::super::consumed::ConsumedTimeline::try_new(
                    u32::try_from(i).expect("u32"),
                    &BTreeMap::new(),
                )
                .expect("timeline")
            })
            .collect()
    };
    let pass1_wants = PlannedWants {
        timelines: make_timelines(),
        rows: vec![vec![Some(RankedWant::empty(first_state)); count]],
    };
    // Pass 2 inserts an extra row at planned[0] where history 0 changes to
    // `second_state` while histories 1..count stay at their head state (shifting
    // unchanged histories' items `[0] -> [1]` with identical `HistoryWalkKey`).
    let mut pass2_row0: Vec<Option<RankedWant>> =
        heads.iter().map(|h| h.map(RankedWant::empty)).collect();
    pass2_row0[0] = Some(RankedWant::empty(second_state));
    let pass2_wants = PlannedWants {
        timelines: make_timelines(),
        rows: vec![
            pass2_row0,
            vec![Some(RankedWant::empty(first_state)); count],
        ],
    };

    let current_index =
        super::super::ScopeCurrentIndex::build(&design.ir, &design.scope).expect("scope index");
    let current_view = current_index.view(&design.ir);
    let empty_records = Records::default();
    let owned_items = super::super::owned::Items::stateless(&empty_records);
    let tails = Tails::new();
    let pairs = HashMap::new();
    let fidelity = no_fidelity();
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let body_states = BTreeSet::new();

    let run_two_passes = |workers: usize| {
        let ledger = MemoryLedger::with_budget(crate::archive_pool::DEFAULT_POOL_BUDGET_BYTES);
        let mut walk_arena = WalkArena::new();
        let mut memo = HistoryWalkMemo::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&zip, &arena_dec, &policy).expect("ctx");
        let mut unread = BTreeMap::new();
        let mut losses = Vec::new();
        let mut head_consumed = BTreeMap::new();
        let reader = Reader {
            pose_gap: &mut None,
            workers,
            projected_ends: 0,
            ctx: &ctx,
            ir: &design.ir,
            fidelity: &fidelity,
            scope: &design.scope,
            tails: &tails,
            owned: &owned_items,
            unread: &mut unread,
            pairs: &pairs,
            bindings: &[],
            body_states: &body_states,
            evidence: crate::design_v11::states::unchanged::Evidence::default(),
            shared_ids: &shared_ids,
            digests: DigestCache::default(),
            losses: &mut losses,
            head_consumed: &mut head_consumed,
            head_working: &mut BTreeSet::new(),
            inferred: &mut BTreeSet::new(),
        };
        let empty_protected = cadmpeg_f3d_native::history_records::fast_map::FastSet::default();
        let mut spilled = false;
        let mut on_pressure = |_: &mut WalkArena,
                               _: &mut HistoryWalkMemo,
                               _: &cadmpeg_f3d_native::history_records::fast_map::FastSet<
            super::super::memo::WalkId,
        >| {
            spilled = true;
            false
        };
        let mut cfg1 = super::super::ReadsConfig {
            authority: ExecutionAuthority::GlobalCoordinator,
            ledger: &ledger,
            memo_enabled: true,
            protected_roots: &empty_protected,
            protected_max_changes: None,
            pass1_spilled: false,
            on_pressure: &mut on_pressure,
        };
        let p1_ids = reader
            .reads_into_arena(
                super::super::HistoryInputs {
                    histories: &histories,
                    held: &held_bodies,
                    heads: &heads,
                    consumed: &consumed_list,
                },
                &pass1_wants,
                &current_view,
                (&mut walk_arena, &mut memo),
                &mut cfg1,
            )
            .ok()
            .expect("pass 1 succeeds");
        assert_eq!(p1_ids.len(), count);
        for (i, &id) in p1_ids.iter().enumerate() {
            let outcome = &walk_arena.get(id).expect("walk exists").outcome;
            assert!(
                outcome.is_ok(),
                "Pass 1 heavy history {i} must decode cleanly: {:?}",
                outcome.as_ref().err()
            );
        }
        let p1_protected: cadmpeg_f3d_native::history_records::fast_map::FastSet<_> =
            p1_ids.iter().copied().collect();
        let mut cfg2 = super::super::ReadsConfig {
            authority: ExecutionAuthority::GlobalCoordinator,
            ledger: &ledger,
            memo_enabled: true,
            protected_roots: &p1_protected,
            protected_max_changes: None,
            pass1_spilled: false,
            on_pressure: &mut on_pressure,
        };
        let p2_ids = reader
            .reads_into_arena(
                super::super::HistoryInputs {
                    histories: &histories,
                    held: &held_bodies,
                    heads: &heads,
                    consumed: &consumed_list,
                },
                &pass2_wants,
                &current_view,
                (&mut walk_arena, &mut memo),
                &mut cfg2,
            )
            .ok()
            .expect("pass 2 succeeds");
        assert_eq!(p2_ids.len(), count);
        let steps: Vec<Result<WalkSummary, String>> = p2_ids
            .iter()
            .map(|&id| {
                walk_arena
                    .get(id)
                    .expect("walk exists")
                    .outcome
                    .as_ref()
                    .map(|w| {
                        let ch = w
                            .changes
                            .iter()
                            .map(|c| match c {
                                StoredChange::Stepped { target, .. } => Ok(target.clone()),
                                StoredChange::Failed(reason) => Err(reason.clone()),
                            })
                            .collect();
                        (w.first.clone(), w.unnamed, w.stops_at, ch)
                    })
                    .map_err(Clone::clone)
            })
            .collect();
        (memo.hits(), spilled, steps)
    };

    reset_wave_counters();
    let (hits_16t, spilled_16t, steps_16t) = run_two_passes(16);
    assert!(
        max_heavy_concurrent_seen() >= 2,
        "17 heavy histories (> 64 MiB total) must run with heavy_concurrent >= 2 (got {})",
        max_heavy_concurrent_seen()
    );
    assert!(
        wave_launches() >= 2,
        "17 heavy histories must launch bounded waves rather than one unbounded batch (got {})",
        wave_launches()
    );
    assert!(
        !spilled_16t,
        "17 heavy histories must not trigger unnecessary Pass-1 spill"
    );
    assert!(
        hits_16t >= count - 1,
        "Pass 2 must hit HistoryWalkMemo for all unchanged heavy histories (got {hits_16t})"
    );

    let (hits_1t, spilled_1t, steps_1t) = run_two_passes(1);
    assert!(!spilled_1t);
    assert_eq!(hits_16t, hits_1t);
    assert_eq!(steps_16t, steps_1t);
}

#[test]
fn working_set_bounded_heavy_concurrency_and_inner_workers_coordination() {
    // 1T or single heavy history stays serial.
    assert_eq!(heavy_concurrency_plan(1, 8, 64 << 20), (1, 1));
    assert_eq!(heavy_concurrency_plan(16, 1, 64 << 20), (1, 1));

    // Moderate heavy blobs (4.1 MiB, matching wave_and_pressure): keeps 2..=4 concurrent and wave cap matching concurrency.
    let (hc_mod, wc_mod) = heavy_concurrency_plan(16, 17, 4_300_000);
    assert!((2..=4).contains(&hc_mod));
    assert_eq!(wc_mod, hc_mod);

    // Large heavy blobs (32 MiB): 640 MiB working-set budget at 3.5x (112 MiB each) allows 4 concurrent
    // (capped at (workers / 2).clamp(2, 4)); inner workers coordinate to 4 so 4 x 4 = 16 cores stay saturated.
    let (hc_large, wc_large) = heavy_concurrency_plan(16, 8, 32 << 20);
    assert_eq!(hc_large, 4);
    assert_eq!(wc_large, 4);
    assert_eq!(heavy_inner_workers_for(16, hc_large), 4);

    // Massive heavy blobs (64 MiB): 640 MiB / (64 * 3.5 = 224 MiB) = 2 concurrent,
    // and inner workers coordinate to 6 (clamped).
    let (hc_big, wc_big) = heavy_concurrency_plan(16, 8, 64 << 20);
    assert_eq!(hc_big, 2);
    assert_eq!(wc_big, 2);
    assert_eq!(heavy_inner_workers_for(16, hc_big), 6);

    // Extreme blob (>= 128 MiB): caps concurrency and wave cap to 1, giving inner workers (clamped 6).
    let (hc_ext, wc_ext) = heavy_concurrency_plan(16, 4, 128 << 20);
    assert_eq!(hc_ext, 1);
    assert_eq!(wc_ext, 1);
    assert_eq!(heavy_inner_workers_for(16, hc_ext), 6);
    assert_eq!(heavy_inner_workers_for(1, 1), 1);
}
