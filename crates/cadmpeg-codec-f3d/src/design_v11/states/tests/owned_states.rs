// SPDX-License-Identifier: Apache-2.0
//! Items that take a state in several histories.

use std::collections::HashMap;

use super::super::owned::{Items, Owned};
use super::super::{open_after, unread_owned, Part};
use super::*;
use crate::records::entity_header::{DesignFeatureTimeline, DesignTimelineFrame};
use crate::records::feature::component_item::DesignComponentItem;
use crate::records::feature::derived_base::{DesignDerivedBaseSnapshot, DesignDerivedBaseSource};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
use crate::records::identity::Located;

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
    assert_eq!(pcb.native_ref, None);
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
fn an_owned_state_that_a_later_item_does_not_follow_stops_the_plan() {
    let design = design(&["a", "pcb", "c"], "c", Vec::new());
    let mut kinds = kinds();
    kinds[2] = bound(1, 4, Some(2));
    let (entries, _) = walk(&design, kinds, &STORED);
    let plan = plan_of(&entries, &STORED);
    assert!(plan.stop.is_some(), "{plan:#?}");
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
            && loss.message.contains(feature_id("pcb").as_str()),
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
    }
}

const X: Option<&str> = Some("f3d:Breps/BREP.x:asm-history");
const Y: Option<&str> = Some("f3d:Breps/BREP.y:asm-history");
const Z: Option<&str> = Some("f3d:Breps/BREP.z:asm-history");

fn mirrored(tail: Tail<'static>) -> Owned<'static> {
    Owned {
        tail,
        created: false,
    }
}

fn created(tail: Tail<'static>) -> Owned<'static> {
    Owned {
        tail,
        created: true,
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
            flags: rolled_back(1, 3)[&(STREAM, 1)].flags,
            ..tail(3, 2, X)
        }),
        created(tail(7, 6, Z)),
    ] {
        assert_eq!(kind(&[unplaced]), Kind::Tailless);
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
    let items = Items {
        unread: BTreeMap::from([(2, "no head".to_owned())]),
        ..Items::default()
    };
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
