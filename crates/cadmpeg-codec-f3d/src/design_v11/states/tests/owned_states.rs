// SPDX-License-Identifier: Apache-2.0
//! Items that take a state in several histories.

use std::collections::HashMap;

use super::super::owned::{Items, Owned};
use super::super::{
    assumed_tails, contradicted_owned, ended_unheld, evaluation_id, keeps, left_open, open_after,
    plan_histories, unplaced_links, unread_owned, with_owned, Attempt, Part, PreparedScope,
    PreparedScopeProjection, OWNED_STATES_RESERVE,
};
use super::*;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineFrame};
use crate::records::feature::component_item::DesignComponentItem;
use crate::records::feature::derived_base::{
    DesignDerivedBaseRun, DesignDerivedBaseSnapshot, DesignDerivedBaseSource,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

/// The Design stream of the scopes and the timeline of [`document`].
const STREAM: &str = "f3d:Design/BulkStream.dat";

const STORED: [Stored; 3] = [
    Stored {
        name: "BREP.x",
        states: &[2, 3],
    },
    Stored {
        name: "BREP.y",
        states: &[2, 3, 4],
    },
    Stored {
        name: "BREP.z",
        states: &[7, 8, 9],
    },
];

fn part(history: usize, state: i64, previous: i64) -> Part {
    Part {
        history,
        state,
        previous: Some(previous),
    }
}

fn owned(parts: &[Part]) -> Kind {
    Kind::Owned {
        parts: parts.to_vec(),
        open: None,
    }
}

fn at(name: &str) -> Topology {
    points(vec![point(name, 1.0)])
}

/// The reads of [`STORED`]: a first item makes `x`, an item that owns two
/// components makes `y` and `z`, and a last item moves `y`.
fn reads() -> [Result<HistoryRead, String>; 3] {
    let none = || Ok(records(Topology::default()));
    [
        Ok(read(3, at("x"), vec![(want(2, &[]), none())])),
        Ok(read(
            4,
            points(vec![point("y", 2.0)]),
            vec![(want(3, &[]), Ok(records(at("y")))), (want(2, &[]), none())],
        )),
        Ok(read(9, at("z"), vec![(want(7, &[]), none())])),
    ]
}

fn kinds() -> Vec<Kind> {
    vec![
        bound(0, 3, Some(2)),
        owned(&[part(1, 3, 2), part(2, 9, 7)]),
        bound(1, 4, Some(3)),
    ]
}

#[test]
fn an_item_states_every_history_it_owns_and_none_holds_a_body_before_it() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let outcome = run(
        &design,
        kinds(),
        &STORED,
        &reads(),
        &[
            Consumed::default(),
            Consumed::default(),
            Consumed::default(),
        ],
        &no_fidelity(),
    );
    let [pcb, a] = outcome.evaluations.as_slice() else {
        panic!("two evaluations: {:#?}", outcome.evaluations);
    };
    assert_eq!((&pcb.of, &a.of), (&after("pcb"), &after("a")));
    assert_eq!(
        pcb.native_ref, None,
        "an evaluation names one state, and the item has two"
    );
    let (_, delta) = content(pcb);
    assert_eq!(delta.records.points, [point("y", 1.0)]);
    assert!(delta.removed.is_empty());
    let (_, delta) = content(a);
    assert!(delta.records.points.is_empty());
    assert_eq!(
        delta.removed,
        [
            RecordRef::Point(point("y", 0.0).id),
            RecordRef::Point(point("z", 0.0).id)
        ]
    );
    let codes = outcome
        .losses
        .iter()
        .map(|loss| loss.code.clone())
        .collect::<Vec<_>>();
    assert_eq!(codes, [F3dLossCode::HistoryStatePosesAssumed.kind()]);
}

#[test]
fn an_item_with_one_placed_state_names_it() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let mut kinds = kinds();
    kinds[1] = Kind::Owned {
        parts: vec![part(1, 3, 2)],
        open: Some("no history is known".to_owned()),
    };
    let outcome = run(
        &design,
        kinds,
        &STORED,
        &reads(),
        &[
            Consumed::default(),
            Consumed::default(),
            Consumed::default(),
        ],
        &no_fidelity(),
    );
    let pcb = outcome
        .evaluations
        .iter()
        .find(|evaluation| evaluation.of == after("pcb"))
        .expect("an evaluation of the item");
    assert!(pcb.native_ref.is_some());
}

const CROSSED: [Stored; 4] = [
    Stored {
        name: "BREP.f",
        states: &[2, 3],
    },
    Stored {
        name: "BREP.l",
        states: &[7, 9, 10],
    },
    Stored {
        name: "BREP.y",
        states: &[2, 3],
    },
    Stored {
        name: "BREP.z",
        states: &[2, 3],
    },
];

/// The evaluations of a timeline in which the item `x` owns the state that
/// the later item `l` commits after the item `k`, and the item `y` owns the
/// state of a history that no other item commits to. The items take these
/// states where `taken` holds. The history of `l` then stops at `x`.
fn crossed(taken: bool) -> Outcome {
    let design = design(&["f", "x", "k", "l", "y", "z"], "z", Vec::new());
    let item = |part: Part| {
        if taken {
            owned(&[part])
        } else {
            Kind::Tailless
        }
    };
    let none = || Ok(records(Topology::default()));
    run(
        &design,
        vec![
            bound(0, 3, Some(2)),
            item(part(1, 10, 7)),
            bound(1, 9, Some(7)),
            bound(1, 10, Some(9)),
            item(part(2, 3, 2)),
            bound(3, 3, Some(2)),
        ],
        &CROSSED,
        &[
            Ok(read(3, at("f"), vec![(want(2, &[]), none())])),
            Ok(read(
                10,
                points(vec![point("l", 2.0)]),
                vec![(want(9, &[]), Ok(records(at("l")))), (want(7, &[]), none())],
            )),
            Ok(read(3, at("y"), vec![(want(2, &[]), none())])),
            Ok(read(3, at("z"), vec![(want(2, &[]), none())])),
        ],
        &[
            Consumed::default(),
            Consumed::default(),
            Consumed::default(),
            Consumed::default(),
        ],
        &no_fidelity(),
    )
}

fn stated(evaluations: &[Evaluation]) -> Vec<&Evaluated> {
    evaluations
        .iter()
        .map(|evaluation| &evaluation.of)
        .collect()
}

fn projection(outcome: Outcome) -> PreparedScopeProjection {
    PreparedScopeProjection {
        evaluations: outcome.evaluations,
        carried: outcome.carried,
        projected_ends: 0,
        losses: outcome.losses,
        head_consumed: BTreeMap::new(),
        pose_gap: Some(outcome.pose_gap),
        pairs: BTreeMap::new(),
    }
}

/// Offers the reading `offered`, which charges `cost` entities, in place of
/// `prepared` in a decode that admits 64 entities and owes `owed` retained
/// bytes. Returns the evaluations of the reading kept, and the entities that
/// the decode still admits.
fn offer(
    prepared: Outcome,
    offered: Outcome,
    (cost, owed): (u64, Option<u64>),
) -> (Vec<Evaluation>, u64) {
    let document = document(vec![component(80, (7, 8), 50, 40)], &[50]);
    let bindings = HashMap::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_entities = 64;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("a context");
    let mut offered = Some(offered);
    let kept = with_owned(
        &ctx,
        Items::new(&document, &bindings),
        (owed, PreparedScope::Projected(projection(prepared))),
        |_| {
            let arena = DecodeArena::new();
            let local = ctx.checkpoint().resume(&arena);
            local.charge_entities(cost, "read the owned states")?;
            let outcome = Ok(local.take_trace());
            Ok((
                BTreeMap::new(),
                Attempt {
                    outcome,
                    left: local.retained_bytes_available(),
                    spare: local.charge_entities(56, "reserve entities").is_ok(),
                    projection: projection(offered.take().expect("one reading")),
                },
            ))
        },
    )
    .expect("a reading");
    let PreparedScope::Projected(kept) = kept else {
        panic!("the scope has states");
    };
    let left = (0..=64)
        .rev()
        .find(|count| {
            let arena = DecodeArena::new();
            let probe = ctx.checkpoint().resume(&arena);
            probe
                .charge_entities(*count, "probe the entities left")
                .is_ok()
        })
        .expect("no entity is admitted");
    (kept.evaluations, left)
}

#[test]
fn a_reading_that_gains_one_state_and_loses_another_is_refused() {
    let (without, mut with) = (crossed(false), crossed(true));
    assert_eq!(
        stated(&without.evaluations),
        [&after("l"), &after("k"), &after("f")]
    );
    assert_eq!(
        stated(&with.evaluations),
        [&after("y"), &after("l"), &after("k"), &after("f")]
    );
    assert!(keeps(&without.evaluations, &with.evaluations));
    with.evaluations.pop();
    assert!(!keeps(&without.evaluations, &with.evaluations));
    let (kept, left) = offer(without, with, (3, Some(0)));
    assert_eq!(stated(&kept), [&after("l"), &after("k"), &after("f")]);
    assert_eq!(left, 64, "the refused reading costs the decode nothing");
}

#[test]
fn a_reading_that_keeps_each_state_is_taken_where_the_decode_keeps_a_reserve() {
    let base = || {
        let mut base = crossed(true);
        base.evaluations.truncate(1);
        base
    };
    let (kept, left) = offer(base(), crossed(true), (8, Some(0)));
    assert_eq!(
        stated(&kept),
        [&after("y"), &after("l"), &after("k"), &after("f")]
    );
    assert_eq!(left, 56);
    for (cost, owed) in [
        (9, Some(0)),
        (3, Some(OWNED_STATES_RESERVE)),
        (3, Some(u64::MAX)),
        (3, None),
    ] {
        let (kept, left) = offer(base(), crossed(true), (cost, owed));
        assert_eq!(stated(&kept), [&after("y")]);
        assert_eq!(left, 64);
    }
}

#[test]
fn the_readings_of_a_scope_end_at_a_fixed_number() {
    let settled = |failures: usize| {
        let mut readings = 0;
        let found = Items::default()
            .settle(|items| {
                assert_eq!(items.unread.len(), readings);
                readings += 1;
                let unread = (readings <= failures).then(|| (readings, "no head".to_owned()));
                Ok((unread.into_iter().collect(), readings))
            })
            .expect("no reading fails");
        (found, readings)
    };
    assert_eq!(settled(0), (Some(1), 1));
    assert_eq!(settled(3), (Some(4), 4));
    assert_eq!(settled(4), (None, 4));
    assert_eq!(settled(20), (None, 4));
}

#[test]
fn an_owned_state_that_a_later_item_does_not_follow_stops_its_history() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let mut kinds = kinds();
    kinds[2] = bound(1, 4, Some(2));
    let (entries, _) = walk(&design, kinds, &STORED);
    let (plan, stopped) = plan_histories(
        &entries,
        &heads(&histories(&STORED)),
        &["BREP.x", "BREP.y", "BREP.z"],
        &[BTreeSet::new(), BTreeSet::new(), BTreeSet::new()],
    );
    assert_eq!(
        plan.planned
            .iter()
            .map(|item| (item.entry, item.targets.clone()))
            .collect::<Vec<_>>(),
        [(0, vec![Some(3), None, Some(7)])],
        "the other component of the item is absent before it"
    );
    assert_eq!(plan.stop.unwrap().features, [feature_id("pcb")]);
    assert_eq!(stopped.keys().copied().collect::<Vec<_>>(), [1]);
    assert_eq!(contradicted_owned(&entries, &stopped), stopped);
    let elsewhere = BTreeMap::from([(0, "a contradiction".to_owned())]);
    assert!(contradicted_owned(&entries, &elsewhere).is_empty());
}

/// The item `pcb` owns the state 3 of a history whose later item `c` stores
/// the state 2 before it.
#[test]
fn a_reading_after_a_contradiction_leaves_the_owned_state_out() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let records = document(
        vec![component(80, (2, 3), 50, 40), component(81, (7, 9), 50, 41)],
        &[50],
    );
    let bindings = [Y, Z]
        .iter()
        .zip(&records.design_parameter_scopes)
        .map(|(history, scope)| (scope.id.clone(), history.expect("a history").to_owned()))
        .collect::<HashMap<_, _>>();
    let mut readings = Vec::new();
    let settled = Items::new(&records, &bindings)
        .settle(|items| {
            let owned = items.get(STREAM, 50).expect("the item owns states");
            let kind = items.kind(Kind::Tailless, owned, &histories(&STORED), &BTreeSet::new());
            readings.push(kind.clone());
            let (entries, _) = walk(
                &design,
                vec![bound(0, 3, Some(2)), kind, bound(1, 4, Some(2))],
                &STORED,
            );
            let (plan, stopped) = plan_histories(
                &entries,
                &heads(&histories(&STORED)),
                &["BREP.x", "BREP.y", "BREP.z"],
                &[BTreeSet::new(), BTreeSet::new(), BTreeSet::new()],
            );
            let targets = plan
                .planned
                .iter()
                .map(|item| (item.entry, item.targets.clone()))
                .collect::<Vec<_>>();
            Ok((contradicted_owned(&entries, &stopped), targets))
        })
        .expect("no reading fails");
    assert_eq!(
        settled,
        Some(vec![
            (1, vec![Some(3), Some(2), Some(9)]),
            (0, vec![Some(3), Some(2), Some(7)])
        ]),
        "the history follows its own item, and the other component is placed"
    );
    let [first, second] = readings.as_slice() else {
        panic!("two readings: {readings:#?}");
    };
    assert_eq!(*first, owned(&[part(1, 3, 2), part(2, 9, 7)]));
    let Kind::Owned {
        parts,
        open: Some(reason),
    } = second
    else {
        panic!("an open component: {second:#?}");
    };
    assert_eq!(*parts, [part(2, 9, 7)]);
    assert!(
        reason.contains("BREP.y") && reason.contains("state 2"),
        "{reason}"
    );
}

#[test]
fn an_open_component_is_an_unplaced_state_and_a_loss_names_it() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let mut kinds = kinds();
    kinds[1] = Kind::Owned {
        parts: vec![part(1, 3, 2)],
        open: Some("no history is known".to_owned()),
    };
    let (entries, _) = walk(&design, kinds, &STORED);
    assert!(open_after(&entries, 0));
    let losses = unresolved(&design.scope.definition, &entries, &histories(&STORED));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
    assert!(
        loss.message.contains("no history is known")
            && loss.message.contains(feature_id("pcb").as_str())
            && loss
                .message
                .contains("follows the other items that store its states"),
        "{}",
        loss.message
    );
}

#[test]
fn a_history_that_only_an_item_with_several_owns_and_that_does_not_read_is_named() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let (entries, _) = walk(&design, kinds(), &STORED);
    let failed = || {
        vec![
            Err("first".to_owned()),
            Err("second".to_owned()),
            Err("third".to_owned()),
        ]
    };
    let heads = heads(&histories(&STORED));
    let plan = plan_of(&entries, &STORED);
    let consumed = [
        Consumed::default(),
        Consumed::default(),
        Consumed::default(),
    ];
    let planned = wants(&entries, &plan.planned, &consumed);
    let found = unread_owned(&entries, &failed(), &heads, &planned);
    assert_eq!(found, BTreeMap::from([(2, "third".to_owned())]));
    let planned = wants(&entries, &plan.planned[..1], &consumed);
    assert!(unread_owned(&entries, &failed(), &heads, &planned).is_empty());
}

fn tail(state: i64, previous: i64, history: Option<&'static str>) -> Tail<'static> {
    Tail {
        state: Some(state),
        previous: Some(previous),
        flags: None,
        history,
        linked: &[],
    }
}

const X: Option<&str> = Some("f3d:Breps/BREP.x:asm-history");
const Y: Option<&str> = Some("f3d:Breps/BREP.y:asm-history");
const Z: Option<&str> = Some("f3d:Breps/BREP.z:asm-history");

fn mirrored(tail: Tail<'static>) -> Owned<'static> {
    Owned {
        tail,
        created: false,
        unread: false,
    }
}

fn created(tail: Tail<'static>) -> Owned<'static> {
    Owned {
        tail,
        created: true,
        unread: false,
    }
}

#[test]
fn an_owned_state_lies_in_the_history_that_its_scope_binds() {
    let items = Items::default();
    let kind = |owned: &[Owned<'_>]| {
        items.kind(Kind::Tailless, owned, &histories(&STORED), &BTreeSet::new())
    };
    assert_eq!(
        kind(&[mirrored(tail(3, 2, X)), mirrored(tail(3, 2, Y))]),
        owned(&[part(0, 3, 2), part(1, 3, 2)])
    );
    assert_eq!(
        kind(&[mirrored(tail(9, 8, Z)), mirrored(tail(3, 2, Y))]),
        owned(&[part(1, 3, 2), part(2, 9, 8)]),
        "a scope that commits to a history keeps its own preceding state"
    );
    assert_eq!(
        kind(&[created(tail(9, 8, Z))]),
        owned(&[part(2, 9, 7)]),
        "the history of a created component starts at its first state"
    );
    for unplaced in [
        mirrored(tail(3, 2, None)),
        mirrored(tail(5, 2, X)),
        mirrored(Tail {
            flags: rolled_back(1, 3)[&(super::STREAM, 1)].flags,
            ..tail(3, 2, X)
        }),
        created(tail(7, 6, Z)),
    ] {
        assert_eq!(kind(&[unplaced]), Kind::Tailless);
        let reason = items.unplaced(&[unplaced], &histories(&STORED), &BTreeSet::new());
        assert!(reason.is_some());
        let Kind::Owned { parts, open } = kind(&[unplaced, mirrored(tail(3, 2, Y))]) else {
            panic!("the other component is placed");
        };
        assert_eq!(parts, [part(1, 3, 2)]);
        assert!(open.is_some());
    }
}

#[test]
fn two_components_in_one_history_and_a_first_state_with_a_body_are_not_placed() {
    let items = Items::default();
    let two = [mirrored(tail(3, 2, Y)), mirrored(tail(4, 3, Y))];
    assert_eq!(
        items.kind(Kind::Tailless, &two, &histories(&STORED), &BTreeSet::new()),
        Kind::Tailless
    );
    let histories = histories(&STORED);
    let first = histories[2].states[&7].clone();
    assert_eq!(
        items.kind(
            Kind::Tailless,
            &[created(tail(9, 8, Z))],
            &histories,
            &BTreeSet::from([first])
        ),
        Kind::Tailless
    );
}

#[test]
fn a_component_whose_history_is_not_read_is_left_open() {
    let mut items = Items::default();
    items.unread.insert(2, "no head".to_owned());
    let owned = [mirrored(tail(3, 2, Y)), created(tail(9, 8, Z))];
    let kind = items.kind(
        Kind::Tailless,
        &owned,
        &histories(&STORED),
        &BTreeSet::new(),
    );
    let Kind::Owned { parts, open } = kind else {
        panic!("one component is placed: {kind:?}");
    };
    assert_eq!(parts, [part(1, 3, 2)]);
    assert!(open.is_some_and(|open| open.contains("no head")));
}

#[test]
fn an_item_whose_own_tail_binds_a_state_adds_the_states_it_owns() {
    let items = Items::default();
    let own = bound(0, 3, Some(2));
    let with =
        |owned: &[Owned<'_>]| items.kind(own.clone(), owned, &histories(&STORED), &BTreeSet::new());
    assert_eq!(
        with(&[mirrored(tail(3, 2, Y))]),
        owned(&[part(0, 3, 2), part(1, 3, 2)])
    );
    assert_eq!(with(&[]), own);
    assert_eq!(
        items.kind(
            Kind::NoState,
            &[mirrored(tail(3, 2, Y))],
            &histories(&STORED),
            &BTreeSet::new()
        ),
        Kind::NoState
    );
}

/// A scope of `kind` at `record` on the history states `previous -> state`.
fn scope(
    kind: DesignFeatureKind,
    record: u32,
    (previous, state): (i64, i64),
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        kind,
        record,
    );
    scope
        .try_edit(|draft| {
            draft.byte_offset = 100;
            draft.history_state_id = Some(state);
            draft.previous_history_state_id = Some(previous);
            draft.reference_count_offset = draft.byte_offset + 9;
            draft.paired_byte_offset = draft.byte_offset + draft.frame_length;
            draft.layout_fixture_references();
            draft.paired_byte_offset = draft.paired_byte_offset.max(draft.kind_offset + 96);
            draft.frame_length = draft.paired_byte_offset - draft.byte_offset;
            draft.layout_fixture_tail();
        })
        .unwrap();
    scope
}

fn mirror(record: u32, states: (i64, i64), owner: u64, captured: bool) -> DesignParameterScope {
    let located = |value| Located { value, offset: 0 };
    let mut scope = scope(
        DesignFeatureKind::native("Derived Base Feature"),
        record,
        states,
    );
    scope.derived_base_source = Some(DesignDerivedBaseSource {
        parameter_body: located(1),
        result_body: located(7),
        owner_record: located(owner),
        source_body: located(2),
        result_repeat_offset: 0,
        snapshot: captured.then_some(DesignDerivedBaseSnapshot { body_slot: 1 }),
    });
    scope
}

fn component(record: u32, states: (i64, i64), item: u32, collection: u32) -> DesignParameterScope {
    let mut scope = scope(DesignFeatureKind::Extrude, record, states);
    scope.component_item = Some(DesignComponentItem {
        item: Located {
            value: item,
            offset: 0,
        },
        collection: Located {
            value: collection,
            offset: 0,
        },
    });
    scope
}

/// `scope`, whose tail stores no history state.
fn stateless(scope: DesignParameterScope) -> DesignParameterScope {
    let mut edited = scope.clone();
    edited
        .try_edit(|draft| draft.history_state_id = None)
        .unwrap();
    edited.derived_base_source = scope.derived_base_source;
    edited.component_item = scope.component_item;
    edited
}

/// The records of `scopes` and of one timeline of the records `items`.
fn document(scopes: Vec<DesignParameterScope>, items: &[u64]) -> super::super::Records {
    super::super::Records {
        design_parameter_scopes: scopes,
        design_feature_timelines: vec![DesignFeatureTimeline::try_new(
            format!("{STREAM}:design-feature-timeline#0"),
            DesignTimelineFrame::test_items(
                0,
                items
                    .iter()
                    .map(|value| Located {
                        value: *value,
                        offset: 0,
                    })
                    .collect(),
            ),
            crate::records::references::DesignClassTag::try_from("256".to_owned()).unwrap(),
            std::num::NonZeroU64::new(1).unwrap(),
            0,
            std::num::NonZeroU64::new(1).unwrap(),
        )
        .unwrap()],
        ..Default::default()
    }
}

/// The states that `items` gives the item `record`: the last state, the
/// state before it, and whether the item creates the component.
fn states(items: &Items<'_>, record: u64) -> Vec<(Option<i64>, Option<i64>, bool)> {
    items
        .get(STREAM, record)
        .unwrap_or_default()
        .iter()
        .map(|owned| (owned.tail.state, owned.tail.previous, owned.created))
        .collect()
}

#[test]
fn a_mirror_item_owns_the_changed_state_of_each_scope_that_names_it() {
    let scopes = || {
        vec![
            mirror(72, (2, 155), 50, false),
            mirror(73, (2, 60), 50, false),
            mirror(74, (2, 2), 50, false),
        ]
    };
    let bindings = HashMap::new();
    let records = document(scopes(), &[5, 50]);
    assert_eq!(
        states(&Items::new(&records, &bindings), 50),
        [(Some(155), Some(2), false), (Some(60), Some(2), false)]
    );
    let records = document(scopes(), &[5]);
    assert!(Items::new(&records, &bindings).is_empty());
    let records = document(scopes(), &[50, 72, 73]);
    assert!(Items::new(&records, &bindings).is_empty());
}

#[test]
fn a_mirror_item_owns_the_state_of_a_scope_whose_body_run_names_it() {
    let run = |record: u32, states: (i64, i64), owner: u32| {
        let mut scope = mirror(record, states, 0, false);
        scope.derived_base_source = None;
        let located = |value| Located { value, offset: 0 };
        scope.derived_base_run = Some(DesignDerivedBaseRun {
            owner: located(owner),
            results: vec![located(8), located(9)],
        });
        scope
    };
    let records = document(
        vec![
            run(72, (2, 155), 50),
            mirror(73, (2, 60), 50, false),
            run(74, (2, 61), 51),
        ],
        &[50],
    );
    let bindings = HashMap::new();
    let items = Items::new(&records, &bindings);
    assert_eq!(
        states(&items, 50),
        [(Some(155), Some(2), false), (Some(60), Some(2), false)]
    );
    assert!(states(&items, 51).is_empty());
}

#[test]
fn the_scope_at_the_position_of_a_mirror_item_takes_the_states_of_the_others() {
    let records = document(
        vec![
            mirror(72, (2, 60), 50, true),
            mirror(73, (2, 155), 50, false),
        ],
        &[50],
    );
    let bindings = HashMap::new();
    let items = Items::new(&records, &bindings);
    assert_eq!(states(&items, 72), [(Some(155), Some(2), false)]);
}

#[test]
fn a_pcb_item_owns_the_last_state_of_each_component_it_creates() {
    let records = document(
        vec![
            component(80, (7, 8), 50, 40),
            component(81, (8, 9), 50, 40),
            component(82, (4, 5), 50, 41),
            component(83, (4, 6), 51, 42),
            component(84, (4, 7), 50, 43),
        ],
        &[50, 84],
    );
    let bindings = HashMap::from([
        (
            records.design_parameter_scopes[1].id.clone(),
            "z".to_owned(),
        ),
        (
            records.design_parameter_scopes[2].id.clone(),
            "y".to_owned(),
        ),
    ]);
    let items = Items::new(&records, &bindings);
    assert_eq!(
        states(&items, 50),
        [(Some(9), Some(8), true), (Some(5), Some(4), true)]
    );
    let bound = items.get(STREAM, 50).unwrap();
    assert_eq!(bound[0].tail.history, Some("z"));
    assert_eq!(bound[1].tail.history, Some("y"));
    let bindings = HashMap::from([
        (
            records.design_parameter_scopes[0].id.clone(),
            "x".to_owned(),
        ),
        (
            records.design_parameter_scopes[1].id.clone(),
            "z".to_owned(),
        ),
    ]);
    let items = Items::new(&records, &bindings);
    assert_eq!(items.get(STREAM, 50).unwrap()[0].tail.history, None);
}

#[test]
fn an_item_owns_no_state_of_a_scope_that_the_document_links_to_another_item() {
    let states_of = |linking: u32, linked: &[u32]| {
        let mut feature = component(linking, (7, 9), 60, 44);
        feature.linked_scopes = linked.to_vec();
        let mut unread = scope(DesignFeatureKind::Extrude, 82, (4, 5));
        unread.component_unread = true;
        let records = document(
            vec![
                component(80, (7, 8), 50, 40),
                component(81, (8, 9), 50, 40),
                unread,
                mirror(72, (2, 60), 51, false),
                mirror(73, (2, 155), 51, false),
                feature,
            ],
            &[50, 51, 90],
        );
        let bindings = HashMap::new();
        let items = Items::new(&records, &bindings);
        (states(&items, 50), states(&items, 51))
    };
    assert_eq!(
        states_of(90, &[90, 81, 82, 73]),
        (
            vec![(Some(8), Some(7), true)],
            vec![(Some(60), Some(2), false)]
        )
    );
    let unlinked = (
        vec![(Some(9), Some(8), true), (None, None, false)],
        vec![(Some(60), Some(2), false), (Some(155), Some(2), false)],
    );
    assert_eq!(states_of(90, &[90]), unlinked);
    assert_eq!(
        states_of(91, &[91, 81, 82, 73]),
        unlinked,
        "record 91 is no timeline item"
    );
}

/// The PCB item 10 makes a component whose scope 80 stores the state 3 of the
/// history `BREP.x`. The item 11, suppressed when `suppressed`, links the
/// scope 81 of that component, whose tail is `tail`. `BREP.y` stores the state
/// 4 too. Returns the entries of the two items and of the last item 12.
fn linked_out<'d>(design: &'d mut Design, tail: Tail<'static>, suppressed: bool) -> Vec<Entry<'d>> {
    for (name, record) in [("pcb", 10), ("l", 11)] {
        design
            .scope
            .items
            .insert(feature_id(name), (STREAM.to_owned(), record));
    }
    let mut feature = scope(DesignFeatureKind::Extrude, 11, (7, 8));
    feature.linked_scopes = vec![11, 81];
    let stored = component(81, (3, 4), 10, 40);
    let linked_scope = if tail.state.is_some() {
        stored
    } else {
        stateless(stored)
    };
    let records = document(
        vec![component(80, (2, 3), 10, 40), linked_scope, feature],
        &[10, 11, 12],
    );
    let bindings = HashMap::new();
    let items = Items::new(&records, &bindings);
    assert_eq!(states(&items, 10), [(Some(3), Some(2), true)]);
    let own = Tail {
        state: Some(8),
        previous: Some(7),
        flags: None,
        history: None,
        linked: &[11, 81],
    };
    let tails = Tails::from([((STREAM, 11), own), ((STREAM, 81), tail)]);
    let (mut entries, _) = walk(
        design,
        vec![
            owned(&[part(0, 3, 2)]),
            bound(2, 8, Some(7)),
            bound(2, 9, Some(8)),
        ],
        &LINKED_OUT,
    );
    let last = entries.pop().expect("the last item");
    let mut linking = entries.pop().expect("the linking item");
    linking.stateless = suppressed;
    let listed = [(STREAM, 10), (STREAM, 11)].into_iter().collect();
    let found = linked(
        &tails,
        &linking,
        &listed,
        &HashMap::new(),
        &histories(&LINKED_OUT),
    );
    linking.open = left_open(&items, &tails, &linking, &listed, &found);
    entries.extend(parts(linking, found.unwrap_or_default()));
    entries.push(last);
    entries
}

const LINKED_OUT: [Stored; 3] = [
    Stored {
        name: "BREP.x",
        states: &[2, 3, 4],
    },
    Stored {
        name: "BREP.y",
        states: &[4],
    },
    Stored {
        name: "BREP.z",
        states: &[7, 8, 9],
    },
];

fn linked_tail(state: Option<i64>, history: Option<&'static str>) -> Tail<'static> {
    Tail {
        state,
        previous: Some(3),
        flags: None,
        history,
        linked: &[],
    }
}

#[test]
fn a_linked_state_that_the_linking_item_does_not_take_falls_to_no_item() {
    for (tail, suppressed, reason) in [
        (
            linked_tail(Some(4), None),
            false,
            "the history that stores state 4 of the scope 81 is not known",
        ),
        (
            linked_tail(None, X),
            false,
            "the scope 81 stores no history state",
        ),
        (linked_tail(Some(4), X), true, "the item is suppressed"),
    ] {
        let mut design = design(&["pcb", "l", "c"], "c", Vec::new());
        let definition = design.scope.definition.clone();
        let entries = linked_out(&mut design, tail, suppressed);
        assert_eq!(entries.len(), 3);
        let [loss] = <[_; 1]>::try_from(unplaced_links(&definition, &entries)).expect("one loss");
        assert_eq!(loss.code, F3dLossCode::HistoryStateUnread.kind());
        assert!(
            loss.message.contains(reason) && loss.message.contains(feature_id("l").as_str()),
            "{}",
            loss.message
        );
        assert!(open_after(&entries, 0));
        assert_eq!(
            assumed_tails(&entries, &heads(&histories(&LINKED_OUT)))[0],
            None,
            "the PCB item does not take the head: {reason}"
        );
        let losses = tails_assumed(
            &definition,
            &entries,
            &histories(&LINKED_OUT),
            |_| true,
            |_, _| Ok(false),
        )
        .expect("the tails");
        assert_eq!(
            losses
                .iter()
                .map(|loss| loss.code.clone())
                .collect::<Vec<_>>(),
            [F3dLossCode::HistoryStateTailAssumed.kind()]
        );
    }
}

/// The head of a history above a linked state, such as the state of a
/// `RemoveBody` scope that the linked scope owns, is the state after the
/// linking item.
#[test]
fn the_linking_item_takes_a_linked_state_and_the_head_above_it() {
    let mut design = design(&["pcb", "l", "c"], "c", Vec::new());
    let definition = design.scope.definition.clone();
    let entries = linked_out(&mut design, linked_tail(Some(4), X), false);
    assert!(unplaced_links(&definition, &entries).is_empty());
    assert_eq!(entries.len(), 5);
    assert_eq!(entries[1].kind, bound(0, 4, Some(3)));
    assert_eq!(entries[1].feature, &feature_id("l"));
    assert_eq!(
        assumed_tails(&entries, &[Some(5), Some(4), Some(9)]),
        [Some(1), None, None]
    );
}

#[test]
fn a_body_that_the_item_of_its_component_ends_and_no_state_holds_charges_a_loss() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let consumed = Consumed {
        placed: BTreeMap::from([(7, Some(1)), (8, Some(2)), (9, None)]),
        ..Consumed::default()
    };
    let mut head = read(3, Topology::default(), Vec::new());
    head.read.head_consumed = BTreeMap::from([
        (7, body("inside", None).id),
        (8, body("listed", None).id),
        (9, body("hidden", None).id),
    ]);
    let evaluation = |bodies: Vec<Body>| Evaluation {
        id: evaluation_id(STREAM, 10).expect("an evaluation id"),
        scope: design.scope.definition.clone(),
        configuration: None,
        of: after("a"),
        status: EvaluationStatus::Current,
        content: Some(cadmpeg_ir::design::evaluation::StateContent {
            base: StateBase::Current(design.scope.at.clone()),
            delta: StateDelta {
                records: Topology {
                    bodies,
                    ..Topology::default()
                },
                ..StateDelta::default()
            },
        }),
        native_ref: None,
    };
    let charged = |creating: &[usize], bodies: Vec<Body>| {
        ended_unheld(
            &design.scope.definition,
            "BREP.x",
            &consumed,
            &creating.iter().copied().collect(),
            &head.read,
            &[evaluation(bodies)],
        )
    };
    let loss = charged(&[1], Vec::new()).expect("a loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateBodyOmitted.kind());
    assert!(
        loss.message.contains("f3d:brep:entity#inside")
            && !loss.message.contains("f3d:brep:entity#listed")
            && !loss.message.contains("f3d:brep:entity#hidden"),
        "{}",
        loss.message
    );
    assert!(charged(&[1], vec![body("inside", None)]).is_none());
    assert!(charged(&[], Vec::new()).is_none());
}

#[test]
fn a_suppressed_item_takes_no_state_of_the_components_it_creates() {
    let mut design = design(&["a", "pcb"], "pcb", Vec::new());
    design
        .scope
        .items
        .insert(feature_id("pcb"), (STREAM.to_owned(), 11));
    let records = document(vec![component(80, (7, 9), 11, 40)], &[11]);
    let bindings = HashMap::from([(
        records.design_parameter_scopes[0].id.clone(),
        "f3d:Breps/BREP.z:asm-history".to_owned(),
    )]);
    let items = Items::new(&records, &bindings);
    let mut entry = |suppressed| {
        design.ir.design.features[1].suppressed = Some(
            cadmpeg_ir::design::dimension::Dimension::Literal(suppressed),
        );
        crate::test_support::with_decode_context(|ctx| {
            let reader = Reader {
                pose_gap: &mut None,
                workers: 1,
                projected_ends: 0,
                ctx,
                ir: &design.ir,
                fidelity: &no_fidelity(),
                scope: &design.scope,
                tails: &Tails::new(),
                owned: &items,
                unread: &mut BTreeMap::new(),
                pairs: &HashMap::new(),
                bindings: &[],
                body_states: &BTreeSet::new(),
                shared_ids: &crate::design_v11::states::SharedDocumentIds::new(
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                ),
                digests: crate::design_v11::states::DigestCache::default(),
                losses: &mut Vec::new(),
                head_consumed: &mut BTreeMap::new(),
            };
            let member = &design.scope.members[1];
            let entry = reader
                .entry(member, 1, &histories(&STORED), None)
                .unwrap()
                .unwrap();
            (entry.stateless, entry.kind)
        })
    };
    assert_eq!(entry(false), (false, owned(&[part(2, 9, 7)])));
    assert_eq!(entry(true), (true, Kind::Tailless));
}

#[test]
fn an_item_creates_components_whether_or_not_it_takes_their_states() {
    let records = document(vec![component(80, (2, 2), 50, 40)], &[50]);
    let bindings = HashMap::new();
    for items in [Items::stateless(&records), Items::new(&records, &bindings)] {
        assert!(items.is_empty());
        assert!(items.creates(STREAM, 50));
        assert!(!items.creates(STREAM, 80));
        assert!(!items.creates("f3d:other", 50));
    }
}

#[test]
fn a_component_with_a_scope_that_stores_no_state_is_left_open() {
    let y = |scope: &DesignParameterScope| {
        HashMap::from([(scope.id.clone(), Y.expect("a history").to_owned())])
    };
    let kind_of = |scopes: Vec<DesignParameterScope>| {
        let bindings = y(&scopes[0]);
        let records = document(scopes, &[50]);
        let items = Items::new(&records, &bindings);
        let owned = items.get(STREAM, 50).expect("the item owns states");
        items.kind(Kind::Tailless, owned, &histories(&STORED), &BTreeSet::new())
    };
    let open = Kind::Owned {
        parts: vec![part(1, 3, 2)],
        open: Some("a scope that it owns stores no history state".to_owned()),
    };
    assert_eq!(
        kind_of(vec![
            component(80, (2, 3), 50, 40),
            stateless(component(81, (7, 8), 50, 41)),
        ]),
        open,
        "the second component has one scope"
    );
    assert_eq!(
        kind_of(vec![
            component(80, (2, 3), 50, 40),
            component(81, (7, 8), 50, 41),
            stateless(component(82, (8, 9), 50, 41)),
        ]),
        open,
        "the second component has another scope that stores a state"
    );
    assert_eq!(
        kind_of(vec![
            mirror(72, (2, 3), 50, false),
            stateless(mirror(73, (2, 3), 50, false)),
        ]),
        open
    );
}

/// The first scope belongs to a recognised component of the item, and the
/// record that names the item of the second does not read.
#[test]
fn an_item_that_can_own_an_unread_component_is_left_open() {
    let kind_of = |scopes: Vec<DesignParameterScope>| {
        let bindings = HashMap::from([(scopes[0].id.clone(), Y.expect("a history").to_owned())]);
        let records = document(scopes, &[50]);
        let items = Items::new(&records, &bindings);
        let owned = items.get(STREAM, 50).expect("the item owns states");
        items.kind(Kind::Tailless, owned, &histories(&STORED), &BTreeSet::new())
    };
    let unread = |kind: DesignFeatureKind| {
        let mut scope = scope(kind, 81, (7, 8));
        scope.component_unread = true;
        scope
    };
    let derived = || DesignFeatureKind::native("Derived Base Feature");
    let created = || component(80, (2, 3), 50, 40);
    let mirrored = || mirror(72, (2, 3), 50, false);
    let open = Kind::Owned {
        parts: vec![part(1, 3, 2)],
        open: Some("the record of a component that it can own is not read".to_owned()),
    };
    let whole = owned(&[part(1, 3, 2)]);
    assert_eq!(
        kind_of(vec![created(), unread(DesignFeatureKind::Extrude)]),
        open
    );
    assert_eq!(kind_of(vec![mirrored(), unread(derived())]), open);
    assert_eq!(kind_of(vec![created(), unread(derived())]), open);
    let names = |owner| {
        let mut scope = mirror(81, (7, 8), owner, false);
        scope.component_unread = true;
        scope
    };
    assert_eq!(
        kind_of(vec![created(), names(60)]),
        open,
        "record 60 is no timeline item"
    );
    let whole_mirror = |owner| {
        let scopes = vec![mirrored(), names(owner)];
        let records = document(scopes, &[50, 51]);
        let bindings = HashMap::new();
        let items = Items::new(&records, &bindings);
        let owned = items.get(STREAM, 50).expect("the item owns states");
        owned.iter().all(|owned| !owned.unread)
    };
    assert!(whole_mirror(51), "record 51 is a timeline item");
    assert!(!whole_mirror(60), "record 60 is no timeline item");
    assert_eq!(
        kind_of(vec![mirrored(), unread(DesignFeatureKind::Extrude)]),
        whole
    );
}

#[test]
fn a_derived_base_scope_that_names_no_item_belongs_to_the_item_of_its_component() {
    let derived = |owner: Option<u64>| {
        let mut scope = mirror(81, (3, 4), owner.unwrap_or(0), false);
        if owner.is_none() {
            scope.derived_base_source = None;
        }
        scope.component_item = component(81, (3, 4), 50, 40).component_item;
        scope
    };
    let bindings = HashMap::new();
    for (owner, item, own) in [
        (None, 50, (Some(4), Some(3), true)),
        (Some(60), 50, (Some(4), Some(3), true)),
        (Some(51), 51, (Some(4), Some(3), false)),
    ] {
        let records = document(vec![derived(owner)], &[50, 51]);
        let items = Items::new(&records, &bindings);
        assert_eq!(states(&items, item), [own], "{owner:?}");
    }
    let records = document(
        vec![component(80, (2, 3), 50, 40), stateless(derived(None))],
        &[50],
    );
    assert_eq!(
        states(&Items::new(&records, &bindings), 50),
        [(None, None, true)]
    );
}

#[test]
fn a_sketch_scope_of_a_component_that_stores_no_state_leaves_the_component_placed() {
    let mut sketch = stateless(scope(DesignFeatureKind::Sketch, 81, (2, 3)));
    sketch.component_item = component(81, (2, 3), 50, 40).component_item;
    let records = document(vec![component(80, (2, 3), 50, 40), sketch], &[50]);
    let bindings = HashMap::new();
    assert_eq!(
        states(&Items::new(&records, &bindings), 50),
        [(Some(3), Some(2), true)]
    );
}

#[test]
fn a_scope_takes_the_states_of_its_own_timeline_items() {
    let records = document(vec![component(80, (2, 3), 50, 40)], &[50]);
    let bindings = HashMap::new();
    let members =
        |stream: &str, record| BTreeMap::from([(feature_id("pcb"), (stream.to_owned(), record))]);
    let own = |members| Items::new(&records, &bindings).within(&members);
    assert!(!own(members(STREAM, 50)).is_empty());
    assert!(own(members(STREAM, 51)).is_empty());
    assert!(own(members("f3d:other", 50)).is_empty());
}
