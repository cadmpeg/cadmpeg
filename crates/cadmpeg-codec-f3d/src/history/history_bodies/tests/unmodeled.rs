// SPDX-License-Identifier: Apache-2.0
use super::super::unmodeled::{self, PlacedFeature, Request, UnmodeledBodies};
use super::*;
use crate::history_records::{AsmDeltaState, AsmHistoricalTopology};

const HISTORY: &str = "f3d:asm-history#1";

/// A history whose states 1 to 4 hold the body slots of `bodies`, oldest
/// first.
fn history_of(bodies: [&[i64]; 4]) -> AsmHistory {
    revised_history(bodies, [0; 4])
}

/// [`history_of`], with record revision `revisions[n]` of slot 7 in state
/// `n + 1`.
fn revised_history(bodies: [&[i64]; 4], revisions: [i64; 4]) -> AsmHistory {
    let state = |state_id: i64, bodies: &[i64]| {
        (
            AsmDeltaState {
                id: format!("f3d:asm-delta-state#{state_id}"),
                parent: HISTORY.into(),
                byte_offset: 0,
                state_id,
                version_flag: 1,
                state_flag: 0,
                previous_ref: None,
                next_ref: None,
                node_index: state_id,
                partner_ref: None,
                owner_ref: 0,
                bulletin_boards: Vec::new(),
                records: Vec::new(),
                transition: None,
            },
            Some(AsmHistoricalTopology {
                bodies: bodies.to_vec(),
                ..AsmHistoricalTopology::default()
            }),
            vec![crate::history_records::AsmEntityVersion {
                entity_ref: 7,
                record_ref: revisions[usize::try_from(state_id - 1).unwrap()],
            }],
        )
    };
    crate::test_support::history::history(
        HISTORY.into(),
        0,
        None,
        false,
        (1..=4)
            .rev()
            .map(|id| state(id, bodies[usize::try_from(id - 1).unwrap()]))
            .collect(),
    )
}

fn placed(native: &str, state: i64, slots: &[i64]) -> PlacedFeature {
    PlacedFeature {
        feature: feature(native).id,
        history: HISTORY.into(),
        state,
        slots: slots.to_vec(),
    }
}

/// Features at states 1 to 4 whose states list slot 7, except the last.
fn timeline() -> UnmodeledBodies {
    UnmodeledBodies {
        features: vec![
            placed("a", 1, &[]),
            placed("b", 2, &[7]),
            placed("c", 3, &[7]),
            placed("d", 4, &[]),
        ],
    }
}

#[test]
fn a_request_pairs_the_inserting_state_with_the_first_deleting_state() {
    let histories = [history_of([&[1], &[1, 7], &[1, 7], &[1]])];
    assert_eq!(
        unmodeled::requests(&timeline(), &histories, &BTreeSet::new()),
        vec![Request {
            history: 0,
            slot: 7,
            producer: Some((feature("b").id, 2)),
            consumer: Some((feature("d").id, 3)),
            revised: false,
        }]
    );
}

#[test]
fn a_slot_that_no_later_state_deletes_has_only_a_producer() {
    let histories = [history_of([&[1], &[1, 7], &[1, 7], &[1, 7]])];
    assert_eq!(
        unmodeled::requests(&timeline(), &histories, &BTreeSet::new()),
        vec![Request {
            history: 0,
            slot: 7,
            producer: Some((feature("b").id, 2)),
            consumer: None,
            revised: false,
        }]
    );
}

#[test]
fn a_slot_that_no_placed_state_inserts_takes_the_first_listing_state_that_revises_it() {
    let histories = [revised_history(
        [&[1, 7], &[1, 7], &[1, 7], &[1, 7]],
        [1, 2, 2, 2],
    )];
    let mut placed = timeline();
    placed.features.remove(0);
    assert_eq!(
        unmodeled::requests(&placed, &histories, &BTreeSet::new()),
        vec![Request {
            history: 0,
            slot: 7,
            producer: Some((feature("b").id, 2)),
            consumer: None,
            revised: true,
        }]
    );
}

#[test]
fn a_slot_that_no_placed_state_inserts_or_deletes_is_not_requested() {
    let histories = [history_of([&[1, 7], &[1, 7], &[1, 7], &[1, 7]])];
    let mut placed = timeline();
    placed.features.remove(0);
    assert!(unmodeled::requests(&placed, &histories, &BTreeSet::new()).is_empty());
}

#[test]
fn a_slot_that_a_history_body_holds_is_not_requested() {
    let histories = [history_of([&[1], &[1, 7], &[1, 7], &[1]])];
    let covered = BTreeSet::from([(HISTORY.to_owned(), 7)]);
    assert!(unmodeled::requests(&timeline(), &histories, &covered).is_empty());
}

fn nest_at(slot: i64, producer: &str) -> HistoryBody {
    let mut body = cube_candidate();
    body.produced_by = Some(feature(producer).id);
    body.topology.body.id =
        cadmpeg_ir::ids::BodyId::mint(format!("f3d:history-body:body#h0000-{slot}")).unwrap();
    body
}

#[test]
fn the_unmodeled_property_lists_the_slots_with_no_body() {
    let mut model = CadIr::empty().model;
    for native in ["a", "b", "c", "d"] {
        model.features.push(feature(native));
    }
    let placed = UnmodeledBodies {
        features: vec![
            placed("a", 1, &[]),
            placed("b", 2, &[7, 8]),
            placed("c", 3, &[9]),
        ],
    };
    model.history_bodies.push(nest_at(9, "c"));
    let mut losses = Vec::new();
    unmodeled::mark(&mut model, &placed, &mut losses);
    let property = |native: &str| {
        model
            .features
            .iter()
            .find(|feature| feature.id == super::feature(native).id)
            .and_then(|feature| {
                feature
                    .source_properties
                    .get(&cadmpeg_core::nonblank_literal!("body_centers_unmodeled"))
                    .cloned()
            })
    };
    assert_eq!(property("a"), None);
    assert_eq!(property("b").as_deref(), Some("7;8"));
    assert_eq!(property("c"), None);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(loss.code, F3dLossCode::HistoricalBodyCenterUnmodeled.kind());
}

fn fill_requests_at(
    bytes: &[u8],
    width: RefWidth,
    requests: &[Request],
    features: &[Feature],
) -> (Vec<HistoryBody>, Vec<cadmpeg_ir::report::loss::LossNote>) {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let mut allowance = u64::MAX;
    let history = super::super::super::decode(
        &ctx,
        bytes,
        "test",
        width,
        &mut allowance,
        &WorkBudget::new(1 << 20),
    )
    .unwrap()
    .unwrap();
    let wants = unmodeled::wants(requests, features);
    let mut bodies = Vec::new();
    let mut losses = Vec::new();
    fill_history(
        &ctx,
        bytes,
        (&history, None),
        wants.get(&0).map_or(&[][..], Vec::as_slice),
        &mut bodies,
        &WorkBudget::new(MAX_HISTORY_BODY_WORK),
        &mut losses,
    )
    .unwrap();
    (bodies, losses)
}

#[test]
fn a_deleted_slot_is_one_history_body_of_its_producer_and_consumer() {
    let features = [feature("producer"), feature("consumer")];
    let requests = [Request {
        history: 0,
        slot: 6,
        producer: Some((features[0].id.clone(), 12)),
        consumer: Some((features[1].id.clone(), 12)),
        revised: false,
    }];
    for width in [RefWidth::Four, RefWidth::Eight] {
        let (bodies, losses) = fill_requests_at(&deleted_bytes(width), width, &requests, &features);
        assert!(losses.is_empty(), "{losses:?}");
        let [body] = bodies.as_slice() else {
            panic!("one history body: {bodies:?}")
        };
        assert_eq!(body.produced_by, Some(features[0].id.clone()));
        assert_eq!(body.consumed_by, Some(features[1].id.clone()));
        assert_eq!(body.state.identifier, 12);
    }
}

#[test]
fn a_kept_slot_is_a_history_body_of_its_producer() {
    let features = [feature("producer")];
    let requests = [Request {
        history: 0,
        slot: 1,
        producer: Some((features[0].id.clone(), 13)),
        consumer: None,
        revised: false,
    }];
    let width = RefWidth::Eight;
    let (bodies, losses) =
        fill_requests_at(&carrier_bytes(width, true), width, &requests, &features);
    assert!(losses.is_empty(), "{losses:?}");
    let [body] = bodies.as_slice() else {
        panic!("one history body: {bodies:?}")
    };
    assert_eq!(body.produced_by, Some(features[0].id.clone()));
    assert_eq!(body.consumed_by, None);
    assert_eq!(body.state.identifier, 13);
}
