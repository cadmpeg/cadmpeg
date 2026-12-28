// SPDX-License-Identifier: Apache-2.0
//! Items that take a state in several histories.

use std::collections::HashMap;

use super::super::owned::{Items, Owned};
use super::super::{
    assumed_tails, contradicted_owned, ended_unheld, evaluation_id, keeps, left_open,
    plan_histories, stated_bodies, unplaced_links, with_owned, Attempt, Part, PreparedOutcome,
    PreparedScope, PreparedScopeProjection, OWNED_STATES_RESERVE,
};
use super::*;
use cadmpeg_f3d_native::records::entity_header::{DesignFeatureTimeline, DesignTimelineFrame};
use cadmpeg_f3d_native::records::feature::component_item::DesignComponentItem;
use cadmpeg_f3d_native::records::feature::derived_base::{
    DesignDerivedBaseRun, DesignDerivedBaseSnapshot, DesignDerivedBaseSource,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use cadmpeg_f3d_native::records::identity::Located;

pub(super) const STREAM: &str = "f3d:Design/BulkStream.dat";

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
        assumed: false,
    }
}

fn assumed(parts: &[Part]) -> Kind {
    Kind::Owned {
        parts: parts.to_vec(),
        open: None,
        assumed: true,
    }
}

fn at(name: &str) -> Topology {
    points(vec![point(name, 1.0)])
}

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
        pairs: BTreeMap::new(),
        unbound: BTreeMap::new(),
        inferred: BTreeSet::new(),
    }
}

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
        (owed, PreparedScope::projected(projection(prepared), None)),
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
    let PreparedOutcome::Projected(kept) = kept.outcome else {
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
        ..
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
        let Kind::Owned { parts, open, .. } = kind(&[unplaced, mirrored(tail(3, 2, Y))]) else {
            panic!("the other component is placed");
        };
        assert_eq!(parts, [part(1, 3, 2)]);
        assert!(open.is_some());
    }
}

fn scope(
    kind: DesignFeatureKind,
    record: u32,
    (previous, state): (i64, i64),
) -> DesignParameterScope {
    let mut scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:design-parameter-scope#{record}"),
        kind,
        record,
    )
    .unwrap();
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

pub(super) fn component(
    record: u32,
    states: (i64, i64),
    item: u32,
    collection: u32,
) -> DesignParameterScope {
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

fn stateless(scope: DesignParameterScope) -> DesignParameterScope {
    let mut edited = scope.clone();
    edited
        .try_edit(|draft| draft.history_state_id = None)
        .unwrap();
    edited.derived_base_source = scope.derived_base_source;
    edited.component_item = scope.component_item;
    edited
}

pub(super) fn document(scopes: Vec<DesignParameterScope>, items: &[u64]) -> super::super::Records {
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
            )
            .unwrap(),
            cadmpeg_f3d_native::records::references::DesignClassTag::try_from("256".to_owned())
                .unwrap(),
            std::num::NonZeroU64::new(1).unwrap(),
            0,
            std::num::NonZeroU64::new(1).unwrap(),
        )
        .unwrap()],
        ..Default::default()
    }
}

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
            owner_assumed: false,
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

pub(super) fn run_of(record: u32, states: (i64, i64), owner: u32) -> DesignParameterScope {
    let mut run = mirror(record, states, 0, false);
    run.derived_base_source = None;
    let located = |value| Located { value, offset: 0 };
    run.derived_base_run = Some(DesignDerivedBaseRun {
        owner: located(owner),
        results: vec![located(8)],
        owner_assumed: true,
    });
    run
}

type Bound = ((i64, i64), Option<&'static str>);

/// The kinds of the items `names` before and after the item 11 is given the states
/// of the scopes that it is assumed to own.
fn supplemented(names: [&str; 3], kinds: Vec<Kind>, scopes: &[Bound]) -> [Vec<Kind>; 2] {
    let scopes = scopes.iter().map(|scope| (11, *scope)).collect::<Vec<_>>();
    supplemented_items(names, kinds, &scopes)
}

/// [`supplemented`] with the item that each scope names.
fn supplemented_items(
    names: [&str; 3],
    kinds: Vec<Kind>,
    scopes: &[(u32, Bound)],
) -> [Vec<Kind>; 2] {
    let mut design = design(&names, names[2], Vec::new());
    for (name, record) in names.iter().zip(10..) {
        let item = (STREAM.to_owned(), record);
        design.scope.items.insert(feature_id(name), item);
    }
    let records = document(
        (72..)
            .zip(scopes)
            .map(|(record, (owner, (states, _)))| run_of(record, *states, *owner))
            .collect(),
        &[10, 11, 12],
    );
    let bindings = records
        .design_parameter_scopes
        .iter()
        .zip(scopes)
        .filter_map(|(scope, (_, (_, history)))| Some((scope.id.clone(), (*history)?.to_owned())))
        .collect::<HashMap<_, _>>();
    let (mut entries, _) = walk(&design, kinds, &STORED);
    let kinds = |entries: &[Entry<'_>]| {
        entries
            .iter()
            .map(|entry| entry.kind.clone())
            .collect::<Vec<_>>()
    };
    let before = kinds(&entries);
    let histories = histories(&STORED);
    let heads = heads(&histories);
    Items::new(&records, &bindings).supplement(&mut entries, &heads, &histories, &BTreeSet::new());
    [before, kinds(&entries)]
}

const DERIVES: [[&str; 3]; 2] = [["a", "source", "c"], ["a", "b", "c"]];

#[test]
fn an_item_without_a_state_takes_that_of_a_scope_it_is_assumed_to_own() {
    for names in DERIVES {
        for (next, scope, taken) in [
            (bound(1, 4, Some(3)), (2, 3), part(1, 3, 2)),
            (bound(0, 3, Some(2)), (3, 4), part(1, 4, 3)),
        ] {
            let kinds = vec![Kind::Tailless, Kind::Tailless, next];
            let [before, after] = supplemented(names, kinds, &[(scope, Y)]);
            assert_eq!(after[1], assumed(&[taken]));
            assert_eq!([&after[0], &after[2]], [&before[0], &before[2]]);
        }
    }
}

#[test]
fn one_item_takes_the_states_of_the_scopes_it_is_assumed_to_own() {
    let kinds = || vec![Kind::Tailless, Kind::Tailless, bound(2, 9, Some(8))];
    let names = ["source1", "source2", "c"];
    let last = ((3, 4), Y);
    let [_, after] = supplemented_items(names, kinds(), &[(10, last), (11, ((2, 3), X))]);
    let taken = assumed(&[part(1, 4, 3)]);
    assert_eq!(after[..2], [taken.clone(), Kind::Tailless]);
    let [_, after] = supplemented_items(names, kinds(), &[(10, ((2, 3), Y)), (11, last)]);
    assert_eq!(after[..2], [Kind::Tailless, taken]);
}

#[test]
fn a_scope_that_an_item_is_assumed_to_own_changes_no_other_state() {
    let tailless = || Kind::Tailless;
    let free = || bound(0, 3, Some(2));
    let last = &[((3, 4), Y)][..];
    for names in DERIVES {
        for (why, kinds, scopes) in [
            (
                "the next item starts at another state",
                vec![tailless(), tailless(), bound(1, 4, Some(2))],
                &[((2, 3), Y)][..],
            ),
            (
                "the next item stores no preceding state",
                vec![tailless(), tailless(), bound(1, 4, None)],
                &[((2, 3), Y)],
            ),
            (
                "the history goes on after the state",
                vec![tailless(), tailless(), free()],
                &[((2, 3), Y)],
            ),
            (
                "an earlier item has a state of the history",
                vec![bound(1, 3, Some(2)), tailless(), free()],
                last,
            ),
            (
                "an earlier item has a state of another history",
                vec![free(), tailless(), tailless()],
                last,
            ),
            (
                "two scopes store states of one history",
                vec![tailless(), tailless(), free()],
                &[((2, 3), Y), ((3, 4), Y)],
            ),
            (
                "the scope changes no state",
                vec![tailless(), tailless(), free()],
                &[((4, 4), Y)],
            ),
            (
                "the history of one of the scopes is not known",
                vec![tailless(), tailless(), free()],
                &[((3, 4), Y), ((2, 3), None)],
            ),
            (
                "no later item places the earlier one",
                vec![tailless(), tailless(), tailless()],
                last,
            ),
            (
                "the item stores a state",
                vec![tailless(), bound(2, 9, Some(8)), tailless()],
                last,
            ),
            (
                "the item owns another scope by name",
                vec![tailless(), owned(&[part(2, 9, 8)]), tailless()],
                last,
            ),
            (
                "the item states that it has no state",
                vec![tailless(), Kind::NoState, tailless()],
                last,
            ),
        ] {
            let [before, after] = supplemented(names, kinds, scopes);
            assert_eq!(before, after, "{names:?}: {why}");
        }
    }
    let holds = vec![Kind::NoState, tailless(), free()];
    let [before, after] = supplemented(["unplace", "source", "c"], holds, last);
    assert_eq!(
        before, after,
        "an earlier item takes the states of all histories"
    );
}

#[test]
fn an_assumed_state_does_not_decide_whether_a_later_removal_meets_its_history() {
    let met = |kind: Kind| {
        let design = design(&["a", "source", "unplace"], "unplace", Vec::new());
        let kinds = vec![bound(0, 3, Some(2)), kind, Kind::NoState];
        let (entries, _) = walk(&design, kinds, &STORED);
        super::super::meet_at(&entries, 2, 1, Some(4), &[], &mut |_, _| Ok(false))
            .expect("no history is read")
    };
    let parts = [part(1, 4, 3)];
    assert!(met(owned(&parts)));
    assert!(!met(Kind::Tailless));
    assert!(!met(assumed(&parts)));
}

#[test]
fn a_history_that_does_not_read_costs_the_assumed_scopes_their_states_first() {
    let mut design = design(&["a", "source", "c"], "c", Vec::new());
    for (name, record) in [("a", 10), ("source", 11), ("c", 12)] {
        let item = (STREAM.to_owned(), record);
        design.scope.items.insert(feature_id(name), item);
    }
    let records = document(vec![run_of(72, (3, 4), 11)], &[10, 11, 12]);
    let bindings = HashMap::from([(
        records.design_parameter_scopes[0].id.clone(),
        "f3d:Breps/BREP.y:asm-history".to_owned(),
    )]);
    let readings = |failed: &[usize]| {
        let mut failed = failed.iter();
        let mut readings = Vec::new();
        let settled = Items::new(&records, &bindings)
            .settle(|items| {
                let kinds = vec![Kind::Tailless, Kind::Tailless, Kind::NoState];
                let (mut entries, _) = walk(&design, kinds, &STORED);
                let histories = histories(&STORED);
                let heads = heads(&histories);
                items.supplement(&mut entries, &heads, &histories, &BTreeSet::new());
                let unread = items.unread.keys().copied().collect::<Vec<_>>();
                readings.push((entries[1].kind.parts().count(), unread));
                let failed = failed.next().map(|at| (*at, "no head".to_owned()));
                Ok((failed.into_iter().collect(), ()))
            })
            .expect("no reading fails");
        assert!(settled.is_some());
        readings
    };
    assert_eq!(readings(&[]), [(1, vec![])]);
    assert_eq!(
        readings(&[1, 1]),
        [(1, vec![]), (0, vec![]), (0, vec![1])],
        "the history fails also without the assumed scope"
    );
    assert_eq!(
        readings(&[0]),
        [(1, vec![]), (0, vec![])],
        "another history fails"
    );
}

#[test]
fn the_states_have_a_second_reading_without_the_assumed_scopes() {
    let bindings = HashMap::new();
    let read = |scopes: Vec<DesignParameterScope>, members: &[u64]| {
        let records = document(scopes, &[50, 51]);
        let members = members
            .iter()
            .map(|item| (feature_id(&format!("i{item}")), (STREAM.to_owned(), *item)))
            .collect::<BTreeMap<_, _>>();
        Items::new(&records, &bindings)
            .within(&members)
            .readings()
            .map(|items| [50, 51].map(|item| states(&items, item).len()))
            .collect::<Vec<_>>()
    };
    let created = || component(80, (2, 3), 51, 40);
    let assumed = || run_of(72, (2, 4), 50);
    assert_eq!(read(vec![assumed(), created()], &[50, 51]), [[0, 1]; 2]);
    assert_eq!(read(vec![assumed()], &[50, 51]), [[0, 0]]);
    assert_eq!(read(vec![created()], &[50, 51]), [[0, 1]]);
    assert_eq!(read(vec![assumed(), created()], &[51]), [[0, 1]]);
    assert!(read(vec![assumed(), created()], &[]).is_empty());
}

#[test]
fn a_history_with_an_assumed_state_is_checked_also_where_another_item_lies_in_it() {
    let design = design(&["a", "b", "c"], "c", Vec::new());
    let checked = |kind: Kind| {
        let kinds = vec![bound(0, 3, Some(2)), kind, bound(1, 4, Some(3))];
        super::super::owned_histories(&walk(&design, kinds, &STORED).0)
            .into_iter()
            .collect::<Vec<_>>()
    };
    let parts = [part(1, 3, 2), part(2, 9, 7)];
    assert_eq!(checked(owned(&parts)), [2]);
    assert_eq!(checked(assumed(&parts)), [1, 2]);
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
        ..Evaluation::new(
            evaluation_id(STREAM, 10).expect("an evaluation id"),
            design.scope.definition.clone(),
            after("a"),
            EvaluationStatus::Current,
        )
    };
    let charged = |creating: &[usize], bodies: Vec<Body>| {
        let evals = [evaluation(bodies)];
        ended_unheld(
            &design.scope.definition,
            "BREP.x",
            &consumed,
            &creating.iter().copied().collect(),
            &head.read,
            &stated_bodies(&evals),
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
                evidence: crate::design_v11::states::unchanged::Evidence::default(),
                shared_ids: &crate::design_v11::states::SharedDocumentIds::new(
                    cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
                ),
                digests: crate::design_v11::states::DigestCache::default(),
                losses: &mut Vec::new(),
                head_consumed: &mut BTreeMap::new(),
                inferred: &mut BTreeSet::new(),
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
fn an_unlinked_derive_item_takes_the_state_of_the_scope_that_names_it() {
    for scope in [mirror(72, (1, 2), 11, false), run_of(72, (1, 2), 11)] {
        takes_the_state(vec![scope]);
    }
    takes_the_state(vec![mirror(72, (1, 2), 11, false), run_of(73, (2, 3), 12)]);
}

fn takes_the_state(scopes: Vec<DesignParameterScope>) {
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "two bodies");
    let geometry = decoded.ir().geometry.clone();
    let mut design = design(
        &["source", "a", "derive", "unplace"],
        "unplace",
        geometry.bodies.clone(),
    );
    design.ir.geometry = geometry;
    for (name, record) in [("source", 11), ("a", 10), ("derive", 12), ("unplace", 13)] {
        let item = (STREAM.to_owned(), record);
        design.scope.items.insert(feature_id(name), item);
    }
    let source = design
        .ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.id == feature_id("source"))
        .expect("the derive");
    let FeatureOperation::Stored {
        bodies,
        native_options,
        ..
    } = &mut source.definition.operation
    else {
        panic!("a link");
    };
    *bodies = Some(Vec::new());
    let results = crate::design_v11::stored::consumed::suffix_list([7]).expect("one body");
    native_options.insert(
        crate::design_v11::stored::consumed::suffix_option(),
        results,
    );
    assert_eq!(role(&source.definition.operation), Role::Context);
    let own = Tail {
        state: None,
        previous: None,
        flags: None,
        history: None,
        linked: &[],
    };
    let tails = Tails::from([
        ((STREAM, 10), tail(3, 2, None)),
        ((STREAM, 11), own),
        ((STREAM, 12), own),
        ((STREAM, 13), own),
        ((STREAM, 72), tail(2, 1, None)),
    ]);
    let records = document(scopes, &[11, 10, 12, 13]);
    let (losses, _) = super::starts::project_records(
        &mut design,
        &tails,
        &smbh,
        &[],
        (records, "BREP.body.smbh"),
    );
    let source = feature_id("source");
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStateUnread.kind()
                || !loss.message.contains(source.as_str())),
        "{losses:#?}"
    );
    assert_eq!(
        ["source", "a"].map(|name| super::held_states::removed_bodies(&design, name)),
        [Some(1), Some(0)],
        "{losses:#?}"
    );
}
