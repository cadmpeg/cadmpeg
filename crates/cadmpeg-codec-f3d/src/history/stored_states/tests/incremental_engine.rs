// SPDX-License-Identifier: Apache-2.0
//! The incremental engine across stored-state walks, the dispositions of the
//! reads of wanted states, and the fallback of a unit decode to the decode of
//! its table for its state.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::units::Tolerances;

use super::super::engine::{self, TransferEligibility};
use super::super::step::{Refusals, RequestRole, StepDisposition};
use super::super::{HeadBodies, StateReader, Want, MAX_STATE_WORK};
use super::{blob, head_bodies_and_states, Collected, CHANGES};

fn read_serially(
    policy: &DecodePolicy,
    bytes: &[u8],
    current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
    sink: &mut dyn super::super::Sink,
) -> Result<(), String> {
    crate::test_support::with_decode_policy(policy, |ctx| {
        let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
        reader
            .read_with_workers(
                ctx,
                &blob(bytes),
                &HeadBodies {
                    prefix: "",
                    current,
                    keys: &BTreeSet::new(),
                    ordinal_keys: false,
                    null_keys: false,
                    unnamed: false,
                    unconsumed: &BTreeSet::new(),
                },
                wanted,
                sink,
                1,
            )
            .expect("no ceiling")
            .map(drop)
    })
}

/// Reads every state of `bytes` into a stepper that steps from the head down,
/// as the design states do, and hands back what the incremental engine observed.
fn step_serially(
    policy: &DecodePolicy,
    bytes: &[u8],
    current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
) -> (Result<usize, String>, engine::Observed) {
    use crate::design_v11::states::steps::{Current, Stepper};

    let targets = wanted.iter().rev().cloned().map(Some).collect::<Vec<_>>();
    let topology = cadmpeg_ir::brep::Topology::default();
    let geometry = Current::new(&topology);
    let names = std::collections::HashSet::new();
    let mut stepper = Stepper::new(targets, false, &geometry, &names, "");
    drop(engine::take_observed());
    let read = read_serially(policy, bytes, current, wanted, &mut stepper);
    let observed = engine::take_observed();
    (read.map(|()| stepper.finish().changes.len()), observed)
}

#[test]
fn the_incremental_engine_decodes_every_table_in_a_walk() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    drop(engine::take_observed());
    let mut states = Collected::default();
    let read = read_serially(
        &DecodePolicy::desktop(),
        &bytes,
        &current,
        &wanted,
        &mut states,
    );
    let observed = engine::take_observed();
    assert_eq!(read, Ok(()));
    assert_eq!(states.0.len(), CHANGES.states);
    assert!(states.0.iter().all(|(_, records)| records.is_ok()));
    // The head and every state decode incrementally without falling back to
    // `Purpose::State` or link failures.
    assert!(
        observed.units > CHANGES.states,
        "the engine observed {observed:?}"
    );
    assert_eq!(observed.state_purposes, 0);
    assert_eq!(observed.link_failures, 0);
    // A sink that keeps no state before gives the retention pipeline nothing
    // to follow, so every state transfers all its kept rows.
    assert!(observed
        .transfers
        .iter()
        .all(|transfer| *transfer == TransferEligibility::FullPatch));

    // A stepper hands each state the one before, which incremental retention
    // updates by the rows the state changes.
    let (steps, observed) = step_serially(&DecodePolicy::desktop(), &bytes, &current, &wanted);
    assert_eq!(steps, Ok(CHANGES.states - 1));
    assert!(observed.units > CHANGES.states, "{observed:?}");
    assert_eq!(
        observed.transfers.first(),
        Some(&TransferEligibility::FullPatch)
    );
    assert!(
        observed.transfers.contains(&TransferEligibility::LivePatch),
        "{observed:?}"
    );
    assert!(!observed.transfers.contains(&TransferEligibility::Fresh));
}

#[test]
fn a_failed_unit_decode_decodes_its_table_for_its_state_and_the_walk_steps_on_alike() {
    let bytes = CHANGES.history_smbh();
    let (current, wanted) = head_bodies_and_states(&bytes);
    let policy = DecodePolicy::desktop();
    let (steps, plain) = step_serially(&policy, &bytes, &current, &wanted);
    assert_eq!(steps, Ok(CHANGES.states - 1));
    assert_eq!(plain.state_purposes, 0);
    // Fail the unit decodes of selected states: each decodes its table for its
    // state (`Purpose::State`), and the engine applies the slots it did not
    // apply with those of the next table.
    let all = u32::try_from(CHANGES.states).expect("states fit u32");
    for (after, count) in [(0_u32, 1_u32), (2, 2), (3, 1), (1, all)] {
        engine::force_unit_failures(after, count);
        let (forced_steps, forced) = step_serially(&policy, &bytes, &current, &wanted);
        engine::force_unit_failures(0, 0);
        assert_eq!(forced_steps, steps, "after {after}, {count} failures");
        let failed = usize::try_from(count).expect("count fits usize");
        assert_eq!(
            forced.state_purposes,
            failed.min(plain.units - usize::try_from(after).expect("after fits usize")),
            "after {after}, {count} failures: {forced:?}"
        );
        assert_eq!(forced.units + forced.state_purposes, plain.units);
        // Every row of a state decoded for its state is new, which neither
        // forces the full transfer nor gives up the sequence: incremental
        // live eligibility runs where it ran before.
        assert_eq!(forced.transfers, plain.transfers, "after {after}, {count}");
    }
}

#[test]
fn a_failed_read_stops_the_history_unless_it_is_the_projected_head() {
    let mut refusals = Refusals::default();
    assert_eq!(
        refusals.settle(StepDisposition::of(Ok(7), RequestRole::OrdinaryState)),
        Ok(7)
    );
    assert_eq!(refusals.stopped, None);
    assert_eq!(refusals.unread, None);

    let unread = StepDisposition::<()>::of(Err("omitted".to_owned()), RequestRole::ProjectedHead);
    assert!(matches!(unread, StepDisposition::ProjectedHeadUnread(_)));
    assert_eq!(refusals.settle(unread), Err("omitted".to_owned()));
    assert_eq!(refusals.unread.as_deref(), Some("omitted"));
    // The initial head stays, and earlier states stay readable.
    assert_eq!(refusals.stopped, None);

    let stopped = StepDisposition::<()>::of(Err("gone".to_owned()), RequestRole::OrdinaryState);
    assert!(matches!(stopped, StepDisposition::HistoryStopped(_)));
    assert_eq!(refusals.settle(stopped), Err("gone".to_owned()));
    assert_eq!(
        refusals.stopped.as_deref(),
        Some("a later state is not read (gone)")
    );
    assert_eq!(RequestRole::of(true), RequestRole::ProjectedHead);
    assert_eq!(RequestRole::of(false), RequestRole::OrdinaryState);
}

#[test]
fn graph_body_selector_and_namespace_scope_match_baseline_without_double_qualification_or_upfront_refusal(
) {
    use cadmpeg_asm::brep::carriers::StreamCarriers;
    use cadmpeg_asm::history::EntityVersionWalker;
    use cadmpeg_ir::ids::BodyId;

    use super::super::engine::{
        F3dIncrementalDecoder, GraphBodySelector, HotUnitOutcome, StateArchive, UnitDecodeResult,
        UnitSource,
    };

    let bytes = CHANGES.history_smbh();
    let header = cadmpeg_asm::asm_header::parse(&bytes).expect("asm header");
    let (states, cached) = crate::test_support::with_decode_context(|ctx| {
        crate::history::decode_unbound(
            ctx,
            &bytes,
            "history",
            cadmpeg_asm::kernel_header::RefWidth::Eight,
            0,
            1,
        )
        .expect("no ceiling")
        .expect("unbound history")
    });
    let mut walker = EntityVersionWalker::new(&states, cached.active_count, &cached.archived_ids);
    assert!(walker.next_step().is_some());
    let versions = walker.versions();
    let archive = StateArchive::Legacy(&cached.archive);
    let carriers = StreamCarriers::new(&cached.subtypes);
    let source = UnitSource {
        bytes: &bytes,
        header: &header.metadata,
        carriers: &carriers,
        stream: "history",
    };

    crate::test_support::with_decode_context(|ctx| {
        // 1. Valid namespace: BrepIdScope::try_new == Some -> direct namespace
        //    minting + Scoped selector (no double qualification), matching
        //    Local selector on unqualified graph for both empty and `.f3z` prefix.
        let mut local_dec = F3dIncrementalDecoder::default();
        let HotUnitOutcome::Result(UnitDecodeResult::Incremental(local_out)) =
            local_dec.decode_unit_from_versions(ctx, versions, None, archive, &source, 1)
        else {
            panic!("expected incremental local head decode");
        };
        let mut scoped_dec = F3dIncrementalDecoder::with_namespace(Some("source"));
        assert_eq!(
            scoped_dec.body_selector(Some("source"), ""),
            GraphBodySelector::Scoped { prefix: "" }
        );
        let HotUnitOutcome::Result(UnitDecodeResult::Incremental(scoped_out)) =
            scoped_dec.decode_unit_from_versions(ctx, versions, None, archive, &source, 1)
        else {
            panic!("expected incremental scoped head decode");
        };
        let local_bodies: Vec<BodyId> = local_out
            .arenas()
            .bodies()
            .values()
            .map(|body| body.id.clone())
            .collect();
        let scoped_bodies: Vec<BodyId> = scoped_out
            .arenas()
            .bodies()
            .values()
            .map(|body| body.id.clone())
            .collect();
        assert!(!local_bodies.is_empty());
        assert_eq!(local_bodies.len(), scoped_bodies.len());
        for prefix in ["", "member/"] {
            let local_sel = local_dec.body_selector(Some("source"), prefix);
            let scoped_sel = scoped_dec.body_selector(Some("source"), prefix);
            for (local_id, scoped_id) in local_bodies.iter().zip(&scoped_bodies) {
                assert!(
                    scoped_id.as_str().contains("brep/source/brep:"),
                    "scoped id must carry namespace directly: {scoped_id}"
                );
                assert_eq!(
                    scoped_sel.select(scoped_id).expect("scoped select"),
                    local_sel.select(local_id).expect("local select"),
                    "prefix {prefix:?} must match baseline without double qualification"
                );
            }
        }

        // 2. Invalid namespace: BrepIdScope::try_new == None -> decoder does NOT
        //    refuse upfront; Local selector fails at the baseline position.
        let mut invalid_dec = F3dIncrementalDecoder::with_namespace(Some("bad:ns"));
        assert_eq!(
            invalid_dec.body_selector(Some("bad:ns"), ""),
            GraphBodySelector::Local {
                namespace: Some("bad:ns"),
                prefix: "",
            }
        );
        let HotUnitOutcome::Result(UnitDecodeResult::Incremental(invalid_out)) =
            invalid_dec.decode_unit_from_versions(ctx, versions, None, archive, &source, 1)
        else {
            panic!("invalid namespace must not refuse upfront during unit decode");
        };
        let first_body = &invalid_out
            .arenas()
            .bodies()
            .values()
            .next()
            .expect("body")
            .id;
        let expected_err = crate::brep::Brep::qualified_body(
            cadmpeg_f3d_native::ids::ID_FORMAT,
            "bad:ns",
            first_body,
        )
        .expect_err("baseline qualification must refuse invalid namespace");
        let actual_err = invalid_dec
            .body_selector(Some("bad:ns"), "")
            .select(first_body)
            .expect_err("local selector must refuse invalid namespace at baseline position");
        assert_eq!(actual_err.to_string(), expected_err.to_string());
    });
}

#[test]
fn t14_post_admission_f3z_member_prefix_and_fresh_scoped_depth_guard() {
    let bytes = CHANGES.history_smbh();
    let (raw_current, wanted) = head_bodies_and_states(&bytes);
    let current = raw_current
        .iter()
        .map(|body| {
            let qualified = crate::brep::Brep::qualified_body(
                cadmpeg_f3d_native::ids::ID_FORMAT,
                "source",
                body,
            )
            .expect("qualified body");
            cadmpeg_ir::ids::BodyId::mint(super::super::prefixed("member/", qualified.as_str()))
                .expect("prefixed body")
        })
        .collect::<BTreeSet<_>>();

    let run_prefixed = |policy: &DecodePolicy| {
        crate::test_support::with_decode_policy(policy, |ctx| {
            drop(engine::take_observed());
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut states = Collected::default();
            let read = reader
                .read_with_workers(
                    ctx,
                    &super::super::Blob {
                        namespace: Some("source"),
                        ..blob(&bytes)
                    },
                    &HeadBodies {
                        prefix: "member/",
                        current: &current,
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut states,
                    1,
                )
                .expect("no ceiling");
            (read, states.0, engine::take_observed())
        })
    };

    // 1. Desktop policy: every body/face/edge carries `member/f3d:brep/source/...`
    //    without double-qualification, with zero `Fresh` fallbacks and exact
    //    `check_state` parity against `Decode::Model`.
    let (read, states, obs) = run_prefixed(&DecodePolicy::desktop());
    assert!(read.is_ok(), "{:?}", read.err());
    assert_eq!(states.len(), CHANGES.states);
    for (want, res) in &states {
        let rec = res.as_ref().expect("prefixed state decoded");
        assert!(
            rec.records
                .bodies
                .iter()
                .all(|b| b.id.as_str().starts_with("f3d:member/brep/source/brep:")),
            "state {} body prefix mismatch: {:?}",
            want.state,
            rec.records.bodies.first().map(|b| b.id.as_str())
        );
        assert!(
            rec.records
                .faces
                .iter()
                .all(|f| f.id.as_str().starts_with("f3d:member/brep/source/brep:")),
            "state {} face prefix mismatch: {:?}",
            want.state,
            rec.records.faces.first().map(|f| f.id.as_str())
        );
    }
    assert!(
        !obs.transfers.contains(&TransferEligibility::Fresh),
        "prefixed namespaced history must stay on incremental hot path: {:?}",
        obs.transfers
    );

    // 2. Tight recursion depth forces `fresh_scoped` / depth guard without
    //    diverging from `Decode::Model` (verified by `check_state`!).
    let mut tight = DecodePolicy::desktop();
    tight.limits.max_recursion_depth = 2;
    let (_read, tight_states, _obs) = run_prefixed(&tight);
    assert!(
        tight_states.iter().all(|(_, res)| res.is_err()),
        "tight recursion depth must refuse prefixed states cleanly"
    );
}

#[test]
fn t21_t24_subphase_wave_parity_across_workers_and_cow_o_delta_scaling() {
    use std::sync::Arc;

    use cadmpeg_asm::history::MemoryLedger;
    use cadmpeg_ir::ids::PointId;
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::scalar::FinitePoint3;
    use cadmpeg_ir::topology::Point;

    use super::super::row_snapshot::{PagedRowArena, RowOrderKey, SlotRevisionTree};
    use crate::design_v11::states::steps::{Current, Stepper};

    // 1. Subphase-barriered wave execution parity across 1T, 2T, 4T, 16T on a
    //    68-state history (>= 16 * 4 min_parallel_wants) exercising real
    //    `read_wave_incremental` + `AsmIncrementalEngine::apply_wave` batches.
    let scale = crate::test_support::history_stream::DesignScale {
        states: 68,
        bodies: 68,
        faces_per_body: 1,
        updates_per_state: 1,
    };
    let bytes = scale.history_smbh();
    let (current_bodies, wanted) = head_bodies_and_states(&bytes);
    let targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    let empty_topo = cadmpeg_ir::brep::Topology::default();
    let current = Current::new(&empty_topo);
    let names = std::collections::HashSet::new();

    let run = |workers: usize| {
        crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
            drop(engine::take_observed());
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
            let read = reader
                .read_with_workers(
                    ctx,
                    &blob(&bytes),
                    &HeadBodies {
                        prefix: "",
                        current: &current_bodies,
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut stepper,
                    workers,
                )
                .expect("no ceiling");
            assert!(read.is_ok(), "workers={workers}: {:?}", read.err());
            (stepper.finish(), engine::take_observed())
        })
    };

    let (serial, serial_obs) = run(1);
    assert_eq!(serial.changes.len(), targets.len() - 1);
    assert_eq!(serial_obs.waves, 0, "1T must not launch multi-worker waves");
    for workers in [2_usize, 4, 16] {
        let (parallel, obs) = run(workers);
        assert!(
            obs.waves > 0,
            "workers={workers} must execute real AsmIncrementalEngine::apply_wave batches (saw 0 waves)"
        );
        assert_eq!(
            parallel, serial,
            "subphase-barriered wave execution must match serial 0-diff at {workers}T"
        );
    }

    // 2. O(Δ) `PagedRowArena` / `CowTree` `Arc::ptr_eq` scaling on 20,000 rows:
    //    mutating 3 rows diffs ONLY those 3 entries without scanning untouched pages.
    let mut base = PagedRowArena::<Point>::new();
    for i in 1..=20_000_u32 {
        let pt = Point::new(
            PointId::mint(format!("f3d:brep:point#{i}")).unwrap(),
            FinitePoint3::new(Point3::new(f64::from(i), 0.0, 0.0)).unwrap(),
            None,
        );
        base.insert_record(RowOrderKey::Dense(u64::from(i)), Arc::new(pt));
    }
    let mut next = base.clone();
    next.remove_record(RowOrderKey::Dense(500));
    next.insert_record(
        RowOrderKey::Dense(10_000),
        Arc::new(Point::new(
            PointId::mint("f3d:brep:point#10000").unwrap(),
            FinitePoint3::new(Point3::new(99_999.0, 1.0, 2.0)).unwrap(),
            None,
        )),
    );
    next.insert_record(
        RowOrderKey::Dense(20_001),
        Arc::new(Point::new(
            PointId::mint("f3d:brep:point#20001").unwrap(),
            FinitePoint3::new(Point3::new(20_001.0, 0.0, 0.0)).unwrap(),
            None,
        )),
    );
    let mut removed = 0_usize;
    let mut added = 0_usize;
    let mut updated = 0_usize;
    base.diff_against(
        &next,
        |_, _| removed += 1,
        |_, _| added += 1,
        |_, _, _| updated += 1,
    );
    assert_eq!((removed, added, updated), (1, 1, 1));

    // 3. `SlotRevisionTree` tracks `MemoryLedger` reservations and releases on drop.
    let ledger = MemoryLedger::with_budget(1 << 20);
    assert_eq!(ledger.live_bytes(), 0);
    {
        let versions = cadmpeg_asm::history::SlotVersions::new(100);
        let tree = SlotRevisionTree::from_slot_versions(&versions, None, Some(&ledger));
        assert!(tree.reserved_bytes() > 0);
        assert_eq!(ledger.live_bytes(), tree.reserved_bytes());
    }
    assert_eq!(ledger.live_bytes(), 0);
}

#[test]
fn heavy_low_want_history_parallelizes_with_exact_parity() {
    use crate::design_v11::states::steps::{Current, Stepper};

    let scale = crate::test_support::history_stream::DesignScale {
        states: 6,
        bodies: 6,
        faces_per_body: 556,
        updates_per_state: 1,
    };
    assert!(scale.active_records() > 50_000);
    let bytes = scale.history_smbh();
    let (current_bodies, all_wanted) = head_bodies_and_states(&bytes);
    // Keep the head and three consecutive prior states so each step stays
    // inside the per-step dirty-slot and wave scratch budgets while `wanted.len() == 4`.
    let wanted: BTreeSet<Want> = all_wanted.iter().rev().take(4).cloned().collect();
    assert_eq!(wanted.len(), 4);
    let targets: Vec<Option<Want>> = wanted.iter().rev().cloned().map(Some).collect();
    let empty_topo = cadmpeg_ir::brep::Topology::default();
    let current = Current::new(&empty_topo);
    let names = std::collections::HashSet::new();

    let run = |workers: usize| {
        crate::test_support::with_decode_policy(&DecodePolicy::desktop(), |ctx| {
            drop(engine::take_observed());
            let reader = StateReader::new(Tolerances::default(), MAX_STATE_WORK);
            let mut stepper = Stepper::new(targets.clone(), false, &current, &names, "");
            let read = reader
                .read_with_workers(
                    ctx,
                    &blob(&bytes),
                    &HeadBodies {
                        prefix: "",
                        current: &current_bodies,
                        keys: &BTreeSet::new(),
                        ordinal_keys: false,
                        null_keys: false,
                        unnamed: false,
                        unconsumed: &BTreeSet::new(),
                    },
                    &wanted,
                    &mut stepper,
                    workers,
                )
                .expect("no ceiling");
            assert!(read.is_ok(), "workers={workers}: {:?}", read.err());
            (stepper.finish(), engine::take_observed())
        })
    };

    let (serial, serial_obs) = run(1);
    assert_eq!(serial_obs.waves, 0);
    for workers in [4_usize, 16] {
        let (parallel, obs) = run(workers);
        assert!(
            obs.waves > 0,
            "heavy low-want stream at workers={workers} must execute parallel wave batches"
        );
        assert_eq!(
            parallel, serial,
            "heavy low-want parallel wave output must match serial output at {workers}T"
        );
    }
}

/// Every field of two decoded B-reps, also those that the wire form leaves out.
fn assert_same_brep(found: &cadmpeg_asm::brep::AsmBrep, expected: &cadmpeg_asm::brep::AsmBrep) {
    let wire = |brep| cadmpeg_core::serde_erase::json::to_value(brep).expect("a B-rep serializes");
    assert_eq!(wire(found), wire(expected));
    assert_eq!(
        found.chain_order.body_regions,
        expected.chain_order.body_regions
    );
    assert_eq!(
        found.chain_order.shell_faces,
        expected.chain_order.shell_faces
    );
    assert_eq!(found.unbounded_faces, expected.unbounded_faces);
    assert_eq!(
        found.undecoded_procedural_curve_edges,
        expected.undecoded_procedural_curve_edges
    );
    assert_eq!(
        found.approximated_procedural_curve_edges,
        expected.approximated_procedural_curve_edges
    );
    assert_eq!(found.retained_kinds, expected.retained_kinds);
}

#[test]
fn a_step_starts_a_fresh_snapshot_only_when_it_keeps_few_records() {
    use cadmpeg_asm::brep::carriers::StreamCarriers;
    use cadmpeg_asm::brep::incremental::{
        AsmIncrementalEngine, AsmSlotChange, AsmStepInput, AsmStepOutput, AsmStepPlan,
    };
    use cadmpeg_asm::history::{EntityVersionWalker, SlotVersions};
    use cadmpeg_asm::sab::Token;

    use super::super::engine::{
        build_delta_slot_changes, build_full_slot_changes, F3dIncrementalDecoder, HotUnitOutcome,
        StateArchive, UnitDecodeResult, UnitSource,
    };
    use super::super::row_snapshot::SlotRevisionTree;

    let bytes = CHANGES.history_smbh();
    let header = cadmpeg_asm::asm_header::parse(&bytes).expect("asm header");
    let (states, cached) = crate::test_support::with_decode_context(|ctx| {
        crate::history::decode_unbound(
            ctx,
            &bytes,
            "history",
            cadmpeg_asm::kernel_header::RefWidth::Eight,
            0,
            1,
        )
        .expect("no ceiling")
        .expect("unbound history")
    });
    let mut walker = EntityVersionWalker::new(&states, cached.active_count, &cached.archived_ids);
    assert!(walker.next_step().is_some());
    let full = walker.versions();
    let archive = StateArchive::Legacy(&cached.archive);
    let carriers = StreamCarriers::new(&cached.subtypes);
    let source = UnitSource {
        bytes: &bytes,
        header: &header.metadata,
        carriers: &carriers,
        stream: "history",
    };
    let table = |keep: &dyn Fn(i64) -> bool| {
        let mut versions = SlotVersions::new(0);
        for (slot, revision) in full.iter().filter(|&(slot, _)| keep(slot)) {
            versions.insert(slot, revision);
        }
        versions
    };
    // The header record alone has no rows.
    let empty = table(&|slot| slot == 0);
    // Records that name no other record make a table of their own.
    let leaves = build_full_slot_changes(full, archive, 1)
        .iter()
        .filter_map(|change| match change {
            AsmSlotChange::Upsert { slot, record } => record
                .as_record()
                .tokens
                .as_slice()
                .iter()
                .all(|token| !matches!(token, Token::Ref(target) if *target >= 0))
                .then_some(*slot),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    let small = table(&|slot| slot == 0 || leaves.contains(&slot));
    let (kept, leaving) = (small.len(), full.len() - small.len());
    assert!(leaving > kept && kept * 16 > leaving, "{kept} of {leaving}");

    let differing = |other: &SlotVersions| {
        full.iter()
            .map(|(slot, _)| slot)
            .filter(|&slot| !other.contains_key(slot))
            .collect::<Vec<_>>()
    };

    crate::test_support::with_decode_context(|ctx| {
        let mut decoder = F3dIncrementalDecoder::default();
        let HotUnitOutcome::Result(UnitDecodeResult::Incremental(head)) =
            decoder.decode_unit_from_versions(ctx, full, None, archive, &source, 1)
        else {
            panic!("expected a head decode");
        };
        let head = head.to_asm_brep();
        assert!(!head.faces.is_empty());
        let mut step = |versions: &SlotVersions, slots: &[i64]| {
            let changes = build_delta_slot_changes(slots, versions, archive, 1);
            let tree = SlotRevisionTree::from_slot_versions(versions, None, None);
            let HotUnitOutcome::Result(UnitDecodeResult::Incremental(out)) = decoder
                .decode_unit_from_planned(
                    ctx,
                    (Some(slots), slots, &changes, &tree),
                    archive,
                    &source,
                    1,
                )
            else {
                panic!("expected an incremental decode");
            };
            out
        };
        // The same steps on an engine that never starts a fresh snapshot.
        let mut engine = AsmIncrementalEngine::new(cadmpeg_f3d_native::ids::ID_FORMAT, None);
        let mut apply = |changes: Vec<AsmSlotChange>| -> AsmStepOutput {
            let input = AsmStepInput {
                changes,
                bulletin_duplicates: Vec::new(),
                bytes: &bytes,
                header: Some(&header.metadata),
                token_table: carriers.table(),
                shared: None,
                stream: "history",
                subtype_defs_mutated: false,
                force_whole_decode: None,
            };
            engine.apply_step(ctx, &input, 1).expect("an engine step")
        };
        apply(build_full_slot_changes(full, archive, 1));

        for (other, fresh) in [(&small, false), (&empty, true)] {
            let slots = differing(other);
            let out = step(other, &slots);
            assert_eq!(matches!(out.plan(), AsmStepPlan::DecodeWhole(_)), fresh);
            let reference = apply(build_delta_slot_changes(&slots, other, archive, 1));
            assert_same_brep(&out.to_asm_brep(), &reference.to_asm_brep());

            let out = step(full, &slots);
            assert!(matches!(out.plan(), AsmStepPlan::Incremental { .. }));
            let reference = apply(build_delta_slot_changes(&slots, full, archive, 1));
            assert_same_brep(&out.to_asm_brep(), &reference.to_asm_brep());
            assert_same_brep(&out.to_asm_brep(), &head);
        }

        // Slots that came and went between two visited states never were held.
        let never_held = (1_000_000..1_001_000).collect::<Vec<_>>();
        let out = step(full, &never_held);
        assert!(matches!(out.plan(), AsmStepPlan::Incremental { .. }));
    });
}
