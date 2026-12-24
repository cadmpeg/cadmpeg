// SPDX-License-Identifier: Apache-2.0
//! The state before the first item of a history that a stated state holds.

use super::super::starts_empty;
use super::*;

/// Whether the state 4 of `BREP.y`, before its first item `x`, is stated and
/// holds no body, where the evaluation after the item `a` holds `before` of
/// it. `others` are the positions of members with no entry.
fn stated_without_a_body(before: &[&str], others: &[usize]) -> bool {
    let bodies = |names: &[&str]| Topology {
        bodies: names.iter().map(|name| body(name, None)).collect(),
        ..Topology::default()
    };
    let design = design(&["a", "group", "x", "c"], "c", vec![body("1", None)]);
    let stored = [
        Stored {
            name: "BREP.x",
            states: &[1, 2],
        },
        Stored {
            name: "BREP.y",
            states: &[4, 5],
        },
    ];
    let kinds = || {
        vec![
            bound(0, 1, None),
            Kind::NoState,
            bound(1, 5, Some(4)),
            bound(0, 2, Some(1)),
        ]
    };
    let outcome = run_unconsumed(
        &design,
        kinds(),
        &stored,
        &[
            Ok(read(
                2,
                points(vec![point("p", 2.0)]),
                vec![(want(1, &[]), Ok(records(points(vec![point("p", 1.0)]))))],
            )),
            Ok(read(
                5,
                bodies(&["1"]),
                vec![
                    (want(5, &[]), Ok(records(bodies(&["1"])))),
                    (want(4, &[]), Ok(records(bodies(before)))),
                ],
            )),
        ],
    );
    assert!(outcome
        .evaluations
        .iter()
        .any(|evaluation| evaluation.of == after("a")));
    let (entries, _) = walk(&design, kinds(), &stored);
    let Plan { planned, .. } = plan_of(&entries, &stored);
    let held = BTreeSet::from(["f3d:asm:state#4".to_owned()]);
    let starts = body_starts(&entries, &histories(&stored), &held);
    let [start] = starts.as_slice() else {
        panic!("one start");
    };
    starts_empty(
        &entries,
        others,
        start,
        "f3d:brep:",
        &planned,
        (&design.scope.bodies, outcome.evaluations.as_slice()),
    )
}

#[test]
fn a_state_before_the_first_item_that_an_evaluation_states_without_a_body_is_stated() {
    assert!(stated_without_a_body(&[], &[]));
}

#[test]
fn a_body_that_the_earlier_states_hold_keeps_its_charge() {
    assert!(!stated_without_a_body(&["old"], &[]));
    assert!(!stated_without_a_body(&["1"], &[]));
}

#[test]
fn a_member_with_no_entry_before_the_first_item_keeps_the_charge() {
    assert!(!stated_without_a_body(&[], &[1]));
}

#[test]
fn the_first_item_of_the_timeline_keeps_the_charge() {
    let design = design(&["x", "c"], "c", Vec::new());
    let stored = [Stored {
        name: "BREP.y",
        states: &[4, 5, 6],
    }];
    let (entries, _) = walk(
        &design,
        vec![bound(0, 5, Some(4)), bound(0, 6, Some(5))],
        &stored,
    );
    let Plan { planned, .. } = plan_of(&entries, &stored);
    let held = BTreeSet::from(["f3d:asm:state#4".to_owned()]);
    let starts = body_starts(&entries, &histories(&stored), &held);
    assert!(!starts_empty(
        &entries,
        &[],
        &starts[0],
        "f3d:brep:",
        &planned,
        (&design.scope.bodies, &[]),
    ));
}
