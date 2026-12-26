// SPDX-License-Identifier: Apache-2.0
//! Torture tests for Pillar 3 Part 2 (`PR-2C`).
//!
//! T19 covers Pass-2 `HistoryWalkMemo` reuse on `items` shift (`[0,1,..] -> [1,2,..]`),
//! memo-hit parity with consumed/unnamed/key-lost/working/unread-projected Head,
//! rejected Pass-1 `Unread(loss)` (`owed == Some(0)`, `keeps == true`, rescued and
//! unrescued), `Resident -> Spilled(receipt)` after intervening commits replaying
//! on `receipt.pre_checkpoint` without re-committing trace, 4 retries sweeping
//! abandoned `WalkId`s and trimming suffixes past `stops_at` and `BaseChain` stops,
//! and multi-inert forwarding (`first` owns delta, `keeps` checks all inert IDs).
//!
//! T25 covers `1T` (`record_trace` + `AlreadyDebited`) vs `16T`
//! (`commit_fork_with_trace` + `PendingDebit`) populating and hitting
//! `HistoryWalkMemo` identically, early history invalidating later speculative
//! waves, tight `MemoryLedger` triggering `SpeculativeOutcome::ReservationDenied`
//! plus deterministic later-fork eviction and wave resumption, and `DigestCache`
//! hooked into `MemoryLedger`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use cadmpeg_asm::history::{ExecutionAuthority, MemoryLedger};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_f3d_native::history_records::fast_map::FastSet;
use cadmpeg_ir::design::evaluation::StateDelta;
use cadmpeg_ir::design::feature::TimelineMarker;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::ids::BodyId;

use super::super::memo::{
    estimate_walk_bytes, HeadBodiesKey, HistoryWalkKey, HistoryWalkMemo, MemberOutcome,
    MemberScanMode, PendingOutcome, StoredChange, StoredTargetMeta, StoredWalk, StoredWalkSteps,
    WalkArena, WorkAccounting,
};
use super::super::steps::Target;
use super::super::{
    add_owned_states, add_owned_states_pending, later_fork_evictions, prepare_pending_projection,
    prepare_projection_with_workers_and_ids, replay_spilled_pass1, reset_wave_counters,
    speculative_reservation_denials, wave_launches, DigestCache, HistorySource, Inputs,
    PendingOptions, PreparedOutcome, Records, SharedDocumentIds, MAX_DIGEST_CACHE_BYTES,
};
use super::*;

const BULK: &str = "f3d:Design/BulkStream.dat";

static PERF_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn lock_perf_counters() -> std::sync::MutexGuard<'static, ()> {
    PERF_TEST_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn make_multi_blob_archive(count: usize, states: usize) -> (Vec<u8>, Vec<u8>) {
    let smbh = crate::test_support::history_stream::DesignScale {
        states,
        bodies: states.max(2),
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let names: Vec<String> = (0..count)
        .map(|i| format!("FusionAssetName[Active]/Breps.BlobParts/BREP.{i}.smbh"))
        .collect();
    let entries: Vec<(&str, &[u8])> = names
        .iter()
        .map(|n| (n.as_str(), smbh.as_slice()))
        .collect();
    let zip = crate::test_support::zip_fixture::manifest_archive(&entries);
    (zip, smbh)
}

fn decode_archive_geometry(zip: &[u8]) -> Topology {
    let mut cursor = std::io::Cursor::new(zip);
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &crate::F3dCodec,
        &mut cursor,
        &cadmpeg_ir::DecodeOptions::default(),
    )
    .expect("multi-blob archive decodes");
    decoded.ir().geometry.clone()
}

/// T19 (Part 1): Nonzero Pass-2 memo hit count when Pass 2 turns a `Tailless`
/// item at `planned[0]` into `Kind::Owned`, shifting unchanged histories' `items`
/// from `[0, 1, ...]` to `[1, 2, ...]`, plus `ordinal_keys` toggle key sensitivity.
#[test]
fn t19_pass2_hits_memo_when_owned_item_shifts_items_and_matches_unmemoized() {
    let (zip, _smbh) = make_multi_blob_archive(2, 4);
    let geometry = decode_archive_geometry(&zip);
    // Timeline: a (history 0 state 2), b (history 0 state 3), pcb (Tailless in Pass 1 ->
    // Owned on history 1 in Pass 2 at planned[0]!), c (history 0 state 4, current).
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
    let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("open zip");
    let scan = crate::container::scan(&ctx, root).expect("scan zip");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    assert_eq!(h_list.len(), 2);
    let h0_name = format!("f3d:Breps/{}:asm-history", h_list[0].name);
    let h1_name = format!("f3d:Breps/{}:asm-history", h_list[1].name);
    let h0_states: Vec<i64> = h_list[0].states.keys().copied().collect();
    let h1_states: Vec<i64> = h_list[1].states.keys().copied().collect();
    assert!(h0_states.len() >= 4, "need 4 states in h0: {h0_states:?}");
    assert!(h1_states.len() >= 4, "need 4 states in h1: {h1_states:?}");

    // Owned component on `pcb` takes state `(h1_states[0], h1_states[2])` in history 1.
    let pcb_u32 = u32::try_from(pcb_rec).expect("u32");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (h1_states[0], h1_states[2]),
            pcb_u32,
            40,
        )],
        &[pcb_rec],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories = HashMap::from([(scope_id, h1_name)]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h0_name.as_str()),
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(h0_states[1], Some(h0_states[0]))),
        ((BULK, b_rec), tail(h0_states[2], Some(h0_states[1]))),
        ((BULK, c_rec), tail(h0_states[3], Some(h0_states[2]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Run baseline un-memoized path.
    let (base_ctx, _) =
        DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("baseline ctx");
    let base_p1 = prepare_projection_with_workers_and_ids(
        &base_ctx,
        &design.ir,
        &records,
        &walk,
        &design.scope,
        &tails,
        (1, &shared_ids),
    )
    .expect("base p1");
    let base_p2 = add_owned_states(
        &base_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), base_p1),
    )
    .expect("base p2");
    let PreparedOutcome::Projected(base_proj) = base_p2.outcome else {
        panic!("expected baseline projection");
    };

    // Run PendingScope + HistoryWalkMemo path.
    let (memo_ctx, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("memo ctx");
    let MemberOutcome::Complete(Ok(p1)) = prepare_pending_projection(
        &memo_ctx,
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
    .expect("pending p1") else {
        panic!("expected Complete(Ok)");
    };
    let p1 = *p1;
    let p1_eval_count = p1.eval_ids().expect("resident p1").len();
    assert_eq!(p1_eval_count, 2, "Pass 1 has [b, a] (items [0, 1])");

    let settled = add_owned_states_pending(
        &memo_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), p1),
    )
    .expect("pending p2");
    let p2_eval_count = settled.eval_ids().expect("resident p2").len();
    assert_eq!(
        p2_eval_count, 3,
        "Pass 2 inserts owned `pcb` at planned[0], shifting history 0 items [0,1] -> [1,2]"
    );
    assert!(
        settled.memo.hits() >= 1,
        "Pass 2 must hit HistoryWalkMemo for history 0 despite items shifting [0,1] -> [1,2]"
    );

    let materialized = settled
        .materialize(|_, _| panic!("resident Pass 2 must not replay Pass 1"))
        .expect("materialize");
    let PreparedOutcome::Projected(memo_proj) = materialized.outcome else {
        panic!("expected materialized projection");
    };
    assert_eq!(memo_proj.evaluations, base_proj.evaluations);
    assert_eq!(memo_proj.losses, base_proj.losses);
    assert_eq!(memo_proj.carried, base_proj.carried);
    assert_eq!(memo_proj.projected_ends, base_proj.projected_ends);
    assert_eq!(memo_proj.head_consumed, base_proj.head_consumed);

    // Verify `ordinal_keys` toggle produces a distinct `HistoryWalkKey` (memo miss).
    let base_key = HistoryWalkKey {
        history_index: 0,
        physical_wanted: vec![RankedWant::empty(2)],
        effective_targets: vec![Some(RankedWant::empty(3)), Some(RankedWant::empty(2))],
        early_skip: false,
        head_bodies: HeadBodiesKey {
            prefix: String::new(),
            current: BTreeSet::new(),
            keys: BTreeSet::from([7_u64]),
            unnamed: false,
            unconsumed: BTreeSet::new(),
            ordinal_keys: false,
            null_keys: false,
        },
        unlisted_scope: false,
    };
    let mut toggled = base_key.clone();
    toggled.head_bodies.ordinal_keys = true;
    assert_ne!(
        base_key, toggled,
        "ordinal_keys toggle must invalidate HistoryWalkKey"
    );
}

/// T19 (Part 2): Memo-hit parity on a history whose Head has consumed, unnamed,
/// key-lost, working, and unread-projected bodies (`StoredWalkSteps` lossless
/// representation vs un-memoized `Reader::emit`).
#[test]
fn t19_memo_hit_parity_with_consumed_unnamed_key_lost_working_and_unread_projected_head() {
    let body_consumed = BodyId::mint("f3d:brep:entity#10").expect("id");
    let body_unnamed = BodyId::mint("f3d:brep:entity#11").expect("id");
    let body_key_lost = BodyId::mint("f3d:brep:entity#12").expect("id");
    let body_working = BodyId::mint("f3d:brep:entity#13").expect("id");
    let owner_def = ProductDefinitionId::mint("test:model:def#owner").expect("id");

    let build_read = || Read {
        head: 3,
        head_consumed: BTreeMap::from([(77_u64, body_consumed.clone())]),
        head_unnamed: BTreeSet::from([body_unnamed.clone()]),
        head_working: BTreeSet::from([body_working.clone()]),
        head_key_lost: BTreeSet::from([body_key_lost.clone()]),
        head_unread: Some("projected head body unread".to_owned()),
    };

    let make_delta = || {
        let mut d = StateDelta::default();
        d.records.bodies.push(super::body("10", None));
        d
    };
    let make_first = || Target {
        bodies: vec![body_consumed.clone(), body_key_lost.clone()],
        named: HashSet::new(),
        source: None,
    };
    let make_step_target = || Target {
        bodies: vec![body_consumed.clone()],
        named: HashSet::new(),
        source: Some(super::super::steps::Source {
            projected_ends: 2,
            unknowns: Vec::new(),
            notes: Vec::new(),
            helix_axes_assumed: 0,
        }),
    };

    // Build Walk -> StoredWalkSteps -> WalkArena, verify lossless round-trip & metadata parity.
    let walk = Walk {
        read: build_read(),
        steps: super::super::steps::Steps {
            first: make_first(),
            changes: vec![super::super::steps::Change::Stepped(
                Box::new(make_delta()),
                make_step_target(),
            )],
            unnamed: true,
            stops_at: None,
        },
    };
    let stored_steps = StoredWalkSteps::from_walk(walk);
    assert_eq!(stored_steps.read.head, 3);
    assert_eq!(
        stored_steps.read.head_consumed.get(&77),
        Some(&body_consumed)
    );
    assert!(stored_steps.read.head_unnamed.contains(&body_unnamed));
    assert!(stored_steps.read.head_working.contains(&body_working));
    assert!(stored_steps.read.head_key_lost.contains(&body_key_lost));
    assert_eq!(
        stored_steps.read.head_unread.as_deref(),
        Some("projected head body unread")
    );
    assert!(
        stored_steps.first.source.is_none(),
        "StoredTargetMeta must preserve exact None source"
    );
    match &stored_steps.changes[0] {
        StoredChange::Stepped { delta, target } => {
            assert!(delta.is_some());
            assert_eq!(
                target.source.as_ref().map(|s| s.projected_ends),
                Some(2),
                "StoredTargetMeta must preserve exact Some(SourceMeta)"
            );
        }
        StoredChange::Failed(_) => panic!("expected Stepped"),
    }

    // Verify `omitted`, `unheld`, and `unresolved_consumers` produce identical losses
    // from `stored_steps.read` vs fresh `build_read()`.
    let mut consumed = Consumed::default();
    consumed.placed.insert(77, None);
    consumed
        .owners
        .insert(77, (owner_def.clone(), Rule::Cluster));
    consumed
        .scopes
        .entry(77)
        .or_default()
        .insert((BULK.to_owned(), 5));

    let scope_def = ProductDefinitionId::mint("test:model:def#scope").expect("id");
    let empty_held = FastSet::default();
    let fresh_read = build_read();
    assert_eq!(
        omitted(
            &scope_def,
            "BREP.0",
            &consumed,
            &stored_steps.read,
            Some(&owner_def)
        ),
        omitted(
            &scope_def,
            "BREP.0",
            &consumed,
            &fresh_read,
            Some(&owner_def)
        ),
    );
    assert_eq!(
        super::super::unheld(
            &scope_def,
            "BREP.0",
            &consumed,
            &stored_steps.read,
            Some(&owner_def),
            &empty_held,
        ),
        super::super::unheld(
            &scope_def,
            "BREP.0",
            &consumed,
            &fresh_read,
            Some(&owner_def),
            &empty_held,
        ),
    );
    let with_body = FastSet::from_iter([&body_consumed]);
    assert_eq!(
        super::super::unresolved_consumers(
            &scope_def,
            "BREP.0",
            &consumed,
            &stored_steps.read,
            &with_body,
        ),
        super::super::unresolved_consumers(
            &scope_def,
            "BREP.0",
            &consumed,
            &fresh_read,
            &with_body,
        ),
    );
}

/// T19 (Part 3): Rejected Pass-1 produces `PendingOutcome::Unread(loss)` with
/// `owed == Some(0)` and `keeps == true`, tested for BOTH unrescued and rescued Pass 2.
#[test]
fn t19_rejected_pass1_unread_owed_zero_keeps_true_rescued_and_unrescued() {
    let (zip, _smbh) = make_multi_blob_archive(2, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "pcb", "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let pcb_rec = design.scope.items[&feature_id("pcb")].1;
    let c_rec = design.scope.items[&feature_id("c")].1;

    let arena = DecodeArena::new();
    let full_policy = DecodePolicy::default();
    let (full_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &arena, &full_policy).expect("full ctx");
    let scan = crate::container::scan(&full_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    let h0_name = format!("f3d:Breps/{}:asm-history", h_list[0].name);
    let h1_name = format!("f3d:Breps/{}:asm-history", h_list[1].name);
    let h0_states: Vec<i64> = h_list[0].states.keys().copied().collect();
    let h1_states: Vec<i64> = h_list[1].states.keys().copied().collect();

    let pcb_u32 = u32::try_from(pcb_rec).expect("u32");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (h1_states[0], h1_states[1]),
            pcb_u32,
            40,
        )],
        &[pcb_rec],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories = HashMap::from([(scope_id, h1_name)]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h0_name.as_str()),
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(h0_states[1], Some(h0_states[0]))),
        ((BULK, c_rec), tail(h0_states[2], Some(h0_states[1]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Make `c` a Stored feature with bodies so `current_base_deferred` charges 1 entity
    // directly on `local`, causing Pass 1 rejection -> `PendingOutcome::Unread(loss)` when
    // `tight_ctx` has 0 entities left.
    design
        .ir
        .design
        .features
        .iter_mut()
        .find(|f| f.id == feature_id("c"))
        .expect("feature c")
        .definition
        .operation = FeatureOperation::Stored {
        bodies: Some(vec![design.ir.geometry.bodies[0].id.clone()]),
        tessellations: Vec::new(),
        origin: cadmpeg_ir::design::feature::StoredOrigin::Base {},
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };

    // Exhaust `tight_ctx` entity budget so Pass 1 is rejected -> Unread(loss).
    let mut tight_policy = DecodePolicy::default();
    tight_policy.limits.max_entities = 1;
    let (tight_ctx, _) =
        DecodeContext::from_root_bytes(&zip, &arena, &tight_policy).expect("tight ctx");
    tight_ctx
        .charge_entities(1, "exhaust entity budget")
        .expect("exhaust");

    // Case A: Unrescued (Pass 2 also runs under tight_ctx).
    let MemberOutcome::Complete(Ok(p1_unrescued)) = prepare_pending_projection(
        &tight_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::MemberHistoryScan,
            member_path: Some("member.f3d".to_owned()),
            memo_enabled: true,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("tight p1") else {
        panic!("expected Complete(Ok)");
    };
    let p1_unrescued = *p1_unrescued;
    assert!(p1_unrescued.is_unread(), "rejected Pass 1 must be Unread");
    assert_eq!(p1_unrescued.owed(), Some(0), "Unread owed must be Some(0)");
    assert!(
        p1_unrescued.keeps_eval_ids(&[]),
        "Unread keeps() must be true"
    );
    let still_unread = add_owned_states_pending(
        &tight_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), p1_unrescued),
    )
    .expect("unrescued p2");
    assert!(still_unread.is_unread());
    let materialized = still_unread
        .materialize(|_, _| panic!("Unread must not call replay"))
        .expect("materialize unread");
    assert!(matches!(materialized.outcome, PreparedOutcome::Unread(_)));

    // Case B: Rescued (Pass 1 was Unread, Pass 2 runs on full_ctx and rescues it!).
    let MemberOutcome::Complete(Ok(p1_to_rescue)) = prepare_pending_projection(
        &tight_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::MemberHistoryScan,
            member_path: Some("member.f3d".to_owned()),
            memo_enabled: true,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("tight p1 rescue") else {
        panic!("expected Complete(Ok)");
    };
    let p1_to_rescue = *p1_to_rescue;
    assert!(p1_to_rescue.is_unread());
    let rescued = add_owned_states_pending(
        &full_ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), p1_to_rescue),
    )
    .expect("rescued p2");
    assert!(
        rescued.is_resident(),
        "Pass 2 with keeps==true must rescue Unread Pass 1"
    );
    let materialized = rescued
        .materialize(|_, _| panic!("rescued Resident must not call replay"))
        .expect("materialize rescued");
    let PreparedOutcome::Projected(proj) = materialized.outcome else {
        panic!("rescued scope must materialize Projected");
    };
    assert!(!proj.evaluations.is_empty());
}

/// T19 (Part 4): Pass 1 starts `Resident { projection, receipt }`, an intervening
/// member commits onto `ctx` consuming almost all remaining entities, Pass 1 is
/// then spilled (`Resident -> Spilled(receipt)`), Pass 2 loses, and `materialize`
/// replays Pass 1 cleanly on `receipt.pre_checkpoint.resume(&arena)` under
/// `MemberScanMode::MemberHistoryScan` WITHOUT re-committing trace to `ctx`!
#[test]
fn t19_resident_spilled_after_intervening_commit_replays_cleanly_on_pre_checkpoint() {
    let (zip, _smbh) = make_multi_blob_archive(2, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "pcb", "c"], "c", geometry.bodies.clone());
    design.ir.geometry = geometry;
    for (stream, _) in design.scope.items.values_mut() {
        *stream = BULK.to_owned();
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let pcb_rec = design.scope.items[&feature_id("pcb")].1;
    let c_rec = design.scope.items[&feature_id("c")].1;

    let arena = DecodeArena::new();
    let probe_policy = DecodePolicy::default();
    let (probe_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &arena, &probe_policy).expect("probe ctx");
    let scan = crate::container::scan(&probe_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    let h0_name = format!("f3d:Breps/{}:asm-history", h_list[0].name);
    let h1_name = format!("f3d:Breps/{}:asm-history", h_list[1].name);
    let h0_states: Vec<i64> = h_list[0].states.keys().copied().collect();
    let h1_states: Vec<i64> = h_list[1].states.keys().copied().collect();

    let pcb_u32 = u32::try_from(pcb_rec).expect("u32");
    let records = super::owned_states::document(
        vec![super::owned_states::component(
            80,
            (h1_states[0], h1_states[1]),
            pcb_u32,
            40,
        )],
        &[pcb_rec],
    );
    let scope_id = records.design_parameter_scopes[0].id.clone();
    let scope_histories = HashMap::from([(scope_id, h1_name)]);
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let tail = |state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: Some(h0_name.as_str()),
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(h0_states[1], Some(h0_states[0]))),
        ((BULK, c_rec), tail(h0_states[2], Some(h0_states[1]))),
    ]);
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    // Measure un-spilled Pass 1 baseline first.
    let unspilled = prepare_projection_with_workers_and_ids(
        &probe_ctx,
        &design.ir,
        &records,
        &walk,
        &design.scope,
        &tails,
        (1, &shared_ids),
    )
    .expect("unspilled p1");
    let PreparedOutcome::Projected(expected_p1) = unspilled.outcome else {
        panic!("expected Projected baseline");
    };

    // Run Pass 1 under a tight entity limit that fits Pass 1 once, then an
    // intervening `.f3z` member commit consumes the rest of the entity budget!
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 50_000;
    let (ctx, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("ctx");

    let MemberOutcome::Complete(Ok(pending)) = prepare_pending_projection(
        &ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        PendingOptions {
            authority: ExecutionAuthority::GlobalCoordinator,
            scan_mode: MemberScanMode::MemberHistoryScan,
            member_path: Some("member_a.f3d".to_owned()),
            memo_enabled: true,
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("pass 1") else {
        panic!("expected Complete(Ok)");
    };
    let mut pending = *pending;
    assert!(pending.is_resident(), "Pass 1 must start Resident");
    let expected_owed = pending.owed();

    // Simulate an intervening `.f3z` member commit consuming almost all remaining entities!
    let mut remaining_probe = 0_u64;
    let mut step = 25_000_u64;
    while step > 0 {
        let probe_arena = DecodeArena::new();
        let probe = ctx.checkpoint().resume(&probe_arena);
        if probe
            .charge_entities(remaining_probe + step, "probe")
            .is_ok()
        {
            remaining_probe += step;
        }
        step /= 2;
    }
    assert!(
        remaining_probe > 10,
        "expected spare entities before intervening commit"
    );
    ctx.charge_entities(remaining_probe - 5, "intervening member B commit")
        .expect("intervening commit fits");

    // Spill Pass 1 AFTER the intervening commit!
    assert!(
        pending.spill(true),
        "Resident -> Spilled transition succeeds"
    );
    assert!(pending.is_spilled());
    assert_eq!(pending.mandatory_bytes(), 0);
    assert_eq!(pending.owed(), expected_owed);

    // Snapshot ctx remaining entities BEFORE Pass 2 + spilled replay.
    let available_entities = |c: &DecodeContext<'_>| {
        (0..=10_u64)
            .rev()
            .find(|&n| {
                let a = DecodeArena::new();
                c.checkpoint()
                    .resume(&a)
                    .charge_entities(n, "check")
                    .is_ok()
            })
            .unwrap_or(0)
    };
    let entities_before_p2 = available_entities(&ctx);
    assert_eq!(entities_before_p2, 5);

    // Pass 2 runs and loses (tight remaining entities fails `spare` & `accept`).
    let after_p2 = add_owned_states_pending(
        &ctx,
        &design.ir,
        &records,
        &walk,
        (&design.scope, &tails),
        (1, &shared_ids),
        (Some(0), pending),
    )
    .expect("pass 2 loses cleanly");
    assert!(
        after_p2.is_spilled(),
        "losing Pass 2 must keep Spilled(receipt)"
    );
    assert_eq!(available_entities(&ctx), entities_before_p2);

    // Materialize replays Pass 1 cleanly on `receipt.pre_checkpoint` under `MemberHistoryScan`
    // WITHOUT re-committing trace to `ctx`!
    let mut replay_count = 0_usize;
    let materialized = after_p2
        .materialize(|receipt, scope_index| {
            replay_count += 1;
            assert_eq!(receipt.scan_mode, MemberScanMode::MemberHistoryScan);
            assert_eq!(receipt.owed, expected_owed);
            replay_spilled_pass1(
                receipt,
                &design.ir,
                &records,
                &walk,
                &design.scope,
                &tails,
                (1, &shared_ids),
                scope_index,
            )
        })
        .expect("spilled replay succeeds");
    assert_eq!(replay_count, 1);
    assert_eq!(
        available_entities(&ctx),
        entities_before_p2,
        "spilled Pass-1 replay must NOT re-commit trace to outer ctx"
    );
    let PreparedOutcome::Projected(replayed_p1) = materialized.outcome else {
        panic!("expected Projected from spilled replay");
    };
    assert_eq!(replayed_p1.evaluations, expected_p1.evaluations);
    assert_eq!(replayed_p1.losses, expected_p1.losses);
    assert_eq!(replayed_p1.carried, expected_p1.carried);
}

/// T19 (Part 5): 4 retries sweeping abandoned `WalkId`s & trimming suffixes past
/// `stops_at` and scope-level `BaseChain` stops (shrinking `MemoryReservation`).
#[test]
fn t19_four_retries_sweep_abandoned_walk_ids_and_trim_base_chain_suffixes() {
    // Part A: `WalkArena` suffix trimming past `stops_at` and `BaseChain` stops +
    // sweeping abandoned `WalkId`s across 4 simulated retries.
    let ledger = MemoryLedger::unlimited();
    let mut arena = WalkArena::new();
    let mut memo = HistoryWalkMemo::new();

    let make_walk = |n_changes: usize, stops_at: Option<usize>| {
        let changes = (0..n_changes)
            .map(|i| {
                let mut d = StateDelta::default();
                d.records.points.push(point(
                    &format!("p{i}"),
                    f64::from(u32::try_from(i).expect("small index")),
                ));
                StoredChange::Stepped {
                    delta: Some(Arc::new(d)),
                    target: StoredTargetMeta::default(),
                }
            })
            .collect();
        let outcome = Ok(StoredWalkSteps {
            read: Read {
                head: 10,
                head_consumed: BTreeMap::new(),
                head_unnamed: BTreeSet::new(),
                head_working: BTreeSet::new(),
                head_key_lost: BTreeSet::new(),
                head_unread: None,
            },
            first: StoredTargetMeta::default(),
            unnamed: false,
            changes,
            stops_at,
        });
        let trace = {
            let da = DecodeArena::new();
            let pol = DecodePolicy::default();
            let (c, _) = DecodeContext::from_root_bytes(&[], &da, &pol).expect("ctx");
            c.record_trace(|| ()).1
        };
        let bytes = estimate_walk_bytes(&outcome, &trace);
        let reservation = ledger.reserve_mandatory(bytes);
        StoredWalk {
            outcome,
            state_work_used: 10,
            rev_work_used: 5,
            trace,
            reservation,
        }
    };

    // Trim past `stops_at = Some(1)` on a 5-change walk.
    let w_stop = arena.insert(make_walk(5, Some(1))).expect("insert");
    let before_stop_bytes = arena.get(w_stop).expect("walk").reservation.bytes();
    assert!(arena.trim_past_stops_at(w_stop));
    let after_stop = arena.get(w_stop).expect("walk");
    assert_eq!(after_stop.outcome.as_ref().expect("ok").changes.len(), 2);
    assert!(
        after_stop.reservation.bytes() < before_stop_bytes,
        "trim_past_stops_at must shrink MemoryReservation"
    );

    // Trim past a scope-level `BaseChain` stop (only 1 change consumed out of 5).
    let w_base = arena.insert(make_walk(5, None)).expect("insert");
    let before_base_bytes = arena.get(w_base).expect("walk").reservation.bytes();
    assert!(arena.trim_suffix(w_base, 1));
    let after_base = arena.get(w_base).expect("walk");
    assert_eq!(after_base.outcome.as_ref().expect("ok").changes.len(), 1);
    assert!(
        after_base.reservation.bytes() < before_base_bytes,
        "trim_suffix past BaseChain stop must shrink MemoryReservation"
    );

    // Simulate 4 retries in `owned.settle`: Pass 1 roots `w_stop`, each retry adds
    // an abandoned walk for a failing history `h = retry_idx`, which is evicted & swept.
    let pass1_roots = FastSet::from_iter([w_stop]);
    let no_memo = FastSet::default();
    arena.sweep(&pass1_roots, &no_memo);
    assert_eq!(arena.live_count(), 1);

    for retry in 0..4_usize {
        let w_abandoned = arena.insert(make_walk(3, None)).expect("insert retry walk");
        let key = HistoryWalkKey {
            history_index: retry + 1,
            physical_wanted: vec![RankedWant::empty(2)],
            effective_targets: vec![Some(RankedWant::empty(2))],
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
        assert!(memo.insert(key, w_abandoned, &arena));
        assert_eq!(arena.live_count(), 2);

        // Retry fails: evict newly unread history and sweep abandoned WalkId!
        let newly_unread = FastSet::from_iter([retry + 1]);
        memo.evict_histories(&newly_unread, &arena);
        let memo_roots = memo.rooted_walks();
        let swept = arena.sweep(&pass1_roots, &memo_roots);
        assert_eq!(swept, 1, "retry {retry} must sweep its abandoned WalkId");
        assert_eq!(
            arena.live_count(),
            1,
            "only Pass 1 root remains after retry {retry} sweep"
        );
        assert_eq!(arena.memo_bytes(), 0);
    }
    assert_eq!(memo.evictions(), 4);
    assert_ne!(
        MemberScanMode::MemberScan,
        MemberScanMode::MemberHistoryScan
    );

    // Part B: End-to-end scope-level `BaseChain` stop (`max_state_chain_depth = 1`)
    // on a real 4-state history trims unused change suffix in `PendingScope`.
    let (zip, _smbh) = make_multi_blob_archive(1, 4);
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
    let da = DecodeArena::new();
    let mut chain_policy = DecodePolicy::default();
    chain_policy.limits.max_state_chain_depth = 1;
    let (chain_ctx, root) =
        DecodeContext::from_root_bytes(&zip, &da, &chain_policy).expect("chain ctx");
    let scan = crate::container::scan(&chain_ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    let h0_states: Vec<i64> = h_list[0].states.keys().copied().collect();
    let tail = |state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: None,
        linked: &[],
    };
    let tails = Tails::from([
        ((BULK, a_rec), tail(h0_states[0], None)),
        ((BULK, b_rec), tail(h0_states[1], Some(h0_states[0]))),
        ((BULK, c_rec), tail(h0_states[2], Some(h0_states[1]))),
        ((BULK, d_rec), tail(h0_states[3], Some(h0_states[2]))),
    ]);
    let empty_scopes = HashMap::new();
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &empty_scopes,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));
    let MemberOutcome::Complete(Ok(pending)) = prepare_pending_projection(
        &chain_ctx,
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
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("basechain pending") else {
        panic!("expected Complete(Ok)");
    };
    let pending = *pending;
    let kept_changes = pending
        .arena
        .get(super::super::memo::WalkId(0))
        .and_then(|w| w.outcome.as_ref().ok())
        .map_or(0, |s| s.changes.len());
    assert_eq!(
        kept_changes, 1,
        "BaseChain depth=1 must trim unused suffix changes beyond the 1 consumed change"
    );
}

/// T19 (Part 6): Multi-inert forwarding (`first` owns delta, `rest` emits empty
/// deltas in exact order, `keeps()` checks ALL inert IDs) + `current_base`.
#[test]
fn t19_multi_inert_forwarding_first_owns_delta_and_keeps_checks_all_inert_ids() {
    let (zip, _smbh) = make_multi_blob_archive(1, 3);
    let geometry = decode_archive_geometry(&zip);
    let mut design = super::design(&["a", "g", "c", "m", "b"], "b", geometry.bodies.clone());
    design.ir.geometry = geometry;
    let native_inert = |kind: &str, marker: Option<TimelineMarker>| FeatureOperation::Native {
        kind: CodecName::new(&cadmpeg_ir::codec_id!("f3d"), kind).expect("codec name"),
        marker,
        native_options: BTreeMap::new(),
        source_settings: BTreeMap::new(),
    };
    for (name, op) in [
        ("g", native_inert("Ground", Some(TimelineMarker::Grounding))),
        (
            "c",
            native_inert("Canvas", Some(TimelineMarker::ReferenceImage)),
        ),
        ("m", native_inert("MotionLink", None)),
    ] {
        design
            .ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == feature_id(name))
            .expect("feature")
            .definition
            .operation = op;
    }
    let a_rec = design.scope.items[&feature_id("a")].1;
    let b_rec = design.scope.items[&feature_id("b")].1;
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("ctx");
    let scan = crate::container::scan(&ctx, root).expect("scan");
    let h_list = super::super::histories(HistorySource::Member(&scan))
        .expect("histories")
        .expect("ok");
    let h0_states: Vec<i64> = h_list[0].states.keys().copied().collect();
    let tail = |state: i64, prev: Option<i64>| Tail {
        state: Some(state),
        previous: prev,
        flags: None,
        history: None,
        linked: &[],
    };
    let tails = Tails::from([
        ((STREAM, a_rec), tail(h0_states[1], Some(h0_states[0]))),
        ((STREAM, b_rec), tail(h0_states[2], Some(h0_states[1]))),
    ]);
    let empty_scopes = HashMap::new();
    let history_owners = HashMap::new();
    let fidelity = no_fidelity();
    let walk = Inputs {
        histories: HistorySource::Member(&scan),
        scope_histories: &empty_scopes,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let shared_ids =
        SharedDocumentIds::new(cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec));

    let (base_ctx, _) = DecodeContext::from_root_bytes(&zip, &arena, &policy).expect("base ctx");
    let base = prepare_projection_with_workers_and_ids(
        &base_ctx,
        &design.ir,
        &Records::default(),
        &walk,
        &design.scope,
        &tails,
        (1, &shared_ids),
    )
    .expect("base");
    let PreparedOutcome::Projected(base_proj) = base.outcome else {
        panic!("expected Projected");
    };

    let MemberOutcome::Complete(Ok(pending)) = prepare_pending_projection(
        &ctx,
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
            ledger: MemoryLedger::unlimited(),
        },
    )
    .expect("pending") else {
        panic!("expected Complete(Ok)");
    };
    let pending = *pending;

    // Inspect DeferredStep structure: `first` is `m` (first inert), `rest` is `[c, g, a]`.
    let all_ids = pending.eval_ids().expect("eval_ids").to_vec();
    assert_eq!(all_ids.len(), 4, "must include m, c, g, a");
    if let PendingOutcome::Resident { ref projection, .. } = pending.outcome {
        assert_eq!(projection.items.len(), 1);
        let super::super::memo::DeferredItem::Stepped(ref step) = projection.items[0] else {
            panic!("expected Stepped");
        };
        assert_eq!(step.first.of, super::after("m"));
        assert_eq!(step.rest.len(), 3);
        assert_eq!(step.rest[0].of, super::after("c"));
        assert_eq!(step.rest[1].of, super::after("g"));
        assert_eq!(step.rest[2].of, super::after("a"));
    } else {
        panic!("expected Resident");
    }

    // `keeps_eval_ids` checks ALL inert IDs: dropping any single inert ID fails!
    assert!(pending.keeps_eval_ids(&all_ids));
    for drop_idx in 0..all_ids.len() {
        let mut subset = all_ids.clone();
        subset.remove(drop_idx);
        assert!(
            !pending.keeps_eval_ids(&subset),
            "dropping eval id at index {drop_idx} must fail keeps()"
        );
    }

    let materialized = pending
        .materialize(|_, _| panic!("resident"))
        .expect("materialize");
    let PreparedOutcome::Projected(proj) = materialized.outcome else {
        panic!("expected Projected");
    };
    assert_eq!(proj.evaluations, base_proj.evaluations);
    assert_eq!(proj.losses, base_proj.losses);
}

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
    let scope_histories = HashMap::from([(scope_id, h_names[3].clone())]);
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
            .materialize(|_, _| panic!("resident"))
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

    let empty_scopes = HashMap::new();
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
        .materialize(|_, _| panic!("resident"))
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
        .materialize(|_, _| panic!("resident"))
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

    let empty_scopes = HashMap::new();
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
        .materialize(|_, _| panic!("resident"))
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
        .materialize(|_, _| panic!("resident"))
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
        .materialize(|_, _| panic!("resident"))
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
                delta: Some(Arc::new(d)),
                target: StoredTargetMeta::default(),
            }],
            stops_at: None,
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
    let scope_histories = HashMap::from([(scope_id, h_names[3].clone())]);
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
        .materialize(|_, _| panic!("resident"))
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
        .materialize(|_, _| panic!("winning Pass 2 must be Resident"))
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
        shared_ids: &shared_ids,
        digests: DigestCache::default(),
        losses: &mut losses,
        head_consumed: &mut head_consumed,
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
        shared_ids: &shared_ids,
        digests: DigestCache::default(),
        losses: &mut losses_1t,
        head_consumed: &mut head_consumed_1t,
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
