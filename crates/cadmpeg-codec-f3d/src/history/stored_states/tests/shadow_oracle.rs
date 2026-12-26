// SPDX-License-Identifier: Apache-2.0
//! The shadow oracle beside the decode by units, the dispositions of the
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
/// as the design states do, and hands back what the oracle compared.
fn step_serially(
    policy: &DecodePolicy,
    bytes: &[u8],
    current: &BTreeSet<cadmpeg_ir::ids::BodyId>,
    wanted: &BTreeSet<Want>,
) -> (Result<usize, String>, engine::Observed) {
    use crate::design_v11::states::steps::{Current, Stepper};

    let targets = wanted.iter().rev().cloned().map(Some).collect::<Vec<_>>();
    let topology = cadmpeg_ir::document::Topology::default();
    let geometry = Current::new(&topology);
    let names = std::collections::HashSet::new();
    let mut stepper = Stepper::new(targets, false, &geometry, &names, "");
    drop(engine::take_observed());
    let read = read_serially(policy, bytes, current, wanted, &mut stepper);
    let observed = engine::take_observed();
    (read.map(|()| stepper.finish().changes.len()), observed)
}

#[test]
fn the_shadow_oracle_compares_every_table_that_a_walk_decodes() {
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
    // The head and every state decode through the oracle, which compares
    // their graphs, charges and sketch-region bodies with those of the decode
    // by units.
    assert!(
        observed.units > CHANGES.states,
        "the oracle compared {observed:?}"
    );
    assert_eq!(observed.state_purposes, 0);
    assert_eq!(observed.resource_divergences, 0);
    assert_eq!(observed.link_failures, 0);
    // A sink that keeps no state before gives the patch nothing to follow,
    // so every state transfers all its kept rows.
    assert!(observed
        .transfers
        .iter()
        .all(|transfer| *transfer == TransferEligibility::FullPatch));

    // A stepper hands each state the one before, which the live patch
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
    // Fail the unit decodes of two states in both decoders: each decodes its
    // table for its state, with no origins, and the engine applies the slots
    // it did not apply with those of the next table.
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
        assert_eq!(forced.resource_divergences, 0);
        // Every row of a state decoded for its state is new, which neither
        // forces the full transfer nor gives up the patch's sequence: the
        // live patch runs where it ran before.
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
    use cadmpeg_asm::brep::units::TableDelta;
    use cadmpeg_asm::history::EntityVersionWalker;
    use cadmpeg_ir::ids::BodyId;

    use super::super::engine::{
        F3dIncrementalDecoder, GraphBodySelector, UnitDecodeResult, UnitSource,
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
    let mut table = super::super::table::RecordTable::default();
    let (records, delta) = table
        .records_and_changes_from(
            versions,
            super::super::table::StateArchive::Legacy(&cached.archive),
        )
        .expect("complete head table");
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
        let UnitDecodeResult::Incremental(local_out) =
            local_dec.decode_unit(ctx, records, TableDelta::Full, &source)
        else {
            panic!("expected incremental local head decode");
        };
        let mut scoped_dec = F3dIncrementalDecoder::with_namespace(Some("source"));
        assert_eq!(
            scoped_dec.body_selector(Some("source"), ""),
            GraphBodySelector::Scoped { prefix: "" }
        );
        let UnitDecodeResult::Incremental(scoped_out) =
            scoped_dec.decode_unit(ctx, records, delta, &source)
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
        let UnitDecodeResult::Incremental(invalid_out) =
            invalid_dec.decode_unit(ctx, records, TableDelta::Full, &source)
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
