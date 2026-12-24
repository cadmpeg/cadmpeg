// SPDX-License-Identifier: Apache-2.0
//! The state before the first item of a history that a stated state holds.

use super::super::{earlier_states, held_start};
use super::*;

const BODY_STREAM: &str = "Breps.BlobParts/BREP.y.smbh";

/// The losses that replace the charge of the state 4 of [`BODY_STREAM`],
/// before its first item `x`, or `None` where the charge stays. The
/// evaluations after the items `first` and `a` hold the bodies `before` of
/// that state, and `edit` changes the evaluations. `others` are the positions
/// of members with no entry.
fn replaced(
    before: &[&str],
    others: &[usize],
    edit: impl FnOnce(&mut Vec<Evaluation>),
) -> Option<Vec<LossNote>> {
    let bodies = |names: &[&str]| Topology {
        bodies: names.iter().map(|name| body(name, None)).collect(),
        ..Topology::default()
    };
    let design = design(
        &["first", "a", "group", "x", "c"],
        "c",
        vec![body("1", None)],
    );
    let stored = [
        Stored {
            name: "Breps.BlobParts/BREP.x.smbh",
            states: &[1, 2, 3],
        },
        Stored {
            name: BODY_STREAM,
            states: &[4, 5],
        },
    ];
    let kinds = || {
        vec![
            bound(0, 1, None),
            bound(0, 2, Some(1)),
            Kind::NoState,
            bound(1, 5, Some(4)),
            bound(0, 3, Some(2)),
        ]
    };
    let mut outcome = run_unconsumed(
        &design,
        kinds(),
        &stored,
        &[
            Ok(read(
                3,
                points(vec![point("p", 3.0)]),
                vec![
                    (want(2, &[]), Ok(records(points(vec![point("p", 2.0)])))),
                    (want(1, &[]), Ok(records(points(vec![point("p", 1.0)])))),
                ],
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
    evaluations_after(&outcome, ["x", "group", "a", "first"]);
    edit(&mut outcome.evaluations);
    let (entries, _) = walk(&design, kinds(), &stored);
    let Plan { planned, .. } = plan_of(&entries, &stored);
    let held = BTreeSet::from(["f3d:asm:state#4".to_owned()]);
    let histories = histories(&stored);
    let starts = body_starts(&entries, &histories, &held);
    let [start] = starts.as_slice() else {
        panic!("one start");
    };
    let states = earlier_states(
        &entries,
        others,
        start,
        "f3d:brep:",
        &planned,
        (&design.scope.bodies, outcome.evaluations.as_slice()),
    )?;
    let loss = held_start(
        &design.scope.definition,
        &entries,
        &histories,
        start,
        states,
    );
    Some(loss.into_iter().collect())
}

/// The one loss of `losses` names the bodies `bodies` and the features
/// `features`, in the order of their ids.
#[track_caller]
fn assert_inferred(losses: Option<Vec<LossNote>>, features: &[&str], bodies: &str) {
    let [loss] = losses
        .expect("a replaced charge")
        .try_into()
        .expect("one loss");
    assert_eq!(loss.code, F3dLossCode::HistoryStateInferred.kind());
    let x = feature_id("x");
    let features = features
        .iter()
        .map(|name| feature_id(name).to_string())
        .collect::<Vec<_>>()
        .join(", ");
    assert_eq!(
        loss.message,
        format!(
            "scope test:design:definition#root: the states after features {features} are inferred: they hold the bodies {bodies} of {BODY_STREAM} after state 4, the state before feature {x}, and no timeline item is known to make them."
        )
    );
}

#[test]
fn a_state_before_the_first_item_that_the_evaluations_state_without_a_body_charges_no_loss() {
    assert_eq!(replaced(&[], &[], |_| ()), Some(Vec::new()));
}

#[test]
fn the_bodies_that_the_earlier_states_hold_are_inferred_in_each_of_them() {
    let all = ["a", "first", "group"];
    assert_inferred(replaced(&["old"], &[], |_| ()), &all, "f3d:brep:entity#old");
    assert_inferred(replaced(&["1"], &[], |_| ()), &all, "f3d:brep:entity#1");
    assert_inferred(
        replaced(&["old", "1"], &[], |_| ()),
        &all,
        "f3d:brep:entity#1, f3d:brep:entity#old",
    );
}

#[test]
fn a_body_that_only_a_state_before_the_nearest_one_holds_is_inferred() {
    let losses = replaced(&[], &[], |evaluations| {
        let first = evaluations.last_mut().expect("an evaluation");
        let content = first.content.as_mut().expect("a content");
        content.delta.records.bodies.push(body("old", None));
    });
    assert_inferred(losses, &["first"], "f3d:brep:entity#old");
}

/// The state after `first` holds neither body, and the states from `a` on
/// each hold one of the two.
#[test]
fn the_inferred_states_are_those_that_hold_one_of_the_bodies() {
    let removed = |id: &str| RecordRef::Body(body(id, None).id);
    let losses = replaced(&["old"], &[], |evaluations| {
        for (item, out, new) in [("a", "old", Some("older")), ("first", "older", None)] {
            let evaluation = evaluations
                .iter_mut()
                .find(|evaluation| evaluation.of == after(item))
                .expect("an evaluation");
            let content = evaluation.content.as_mut().expect("a content");
            content.delta.removed.push(removed(out));
            let new = new.map(|id| body(id, None));
            content.delta.records.bodies.extend(new);
        }
    });
    assert_inferred(
        losses,
        &["a", "group"],
        "f3d:brep:entity#old, f3d:brep:entity#older",
    );
}

/// The model holds two bodies, and the state 2 of its history, before the one
/// item `x` that changes it, holds the first of them.
#[test]
fn a_walk_charges_the_body_before_the_first_item_as_inferred_in_place_of_unread() {
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 2,
        bodies: 2,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "two bodies");
    let geometry = decoded.ir().geometry.clone();
    let first = geometry.bodies[0].id.clone();
    let mut design = design(&["joint", "x"], "x", geometry.bodies.clone());
    design.ir.geometry = geometry;
    let tails = Tails::from([(
        (STREAM, 11),
        Tail {
            state: Some(3),
            previous: Some(2),
            flags: None,
            history: None,
            linked: &[],
        },
    )]);
    let losses = project_blob(&mut design, &tails, &smbh, &[2]);
    let [joint, x] = ["joint", "x"].map(feature_id);
    assert!(design
        .ir
        .design
        .evaluations
        .iter()
        .any(|evaluation| evaluation.of == after("joint")));
    let inferred = losses
        .iter()
        .filter(|loss| loss.code == F3dLossCode::HistoryStateInferred.kind())
        .map(|loss| loss.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        inferred,
        [format!(
            "scope test:design:definition#root: the states after features {joint} are inferred: they hold the bodies {first} of FusionAssetName[Active]/Breps.BlobParts/Body1.smbh after state 2, the state before feature {x}, and no timeline item is known to make them."
        )]
    );
    assert!(
        losses
            .iter()
            .all(|loss| loss.code != F3dLossCode::HistoryStateUnread.kind()),
        "{losses:#?}"
    );
}

/// [`project_blob`] of a document with the parameter scopes `scopes`, with the
/// features whose bodies its states give.
pub(super) fn project_scopes(
    design: &mut Design,
    tails: &Tails<'_>,
    smbh: &[u8],
    body_states: &[i64],
    scopes: Vec<crate::records::feature::scope::DesignParameterScope>,
) -> (Vec<LossNote>, crate::design_v11::StatedOutputs) {
    let bytes = f3d_with_smbh(smbh);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) =
        DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("the archive opens");
    let scan = crate::container::scan(&ctx, root).expect("the archive scans");
    let fidelity = SourceFidelity::new(Sha256Digest::digest(b""));
    let scope_histories = std::collections::HashMap::new();
    let history_owners = std::collections::HashMap::new();
    let walk = crate::design_v11::Walk {
        histories: crate::design_v11::states::HistorySource::Member(&scan),
        scope_histories: &scope_histories,
        history_owners: &history_owners,
        fidelity: &fidelity,
    };
    let body_states = crate::design_v11::states::histories(walk.histories)
        .expect("the archive reads")
        .unwrap_or_default()
        .iter()
        .flat_map(|history| {
            body_states
                .iter()
                .filter_map(move |state| history.states.get(state).cloned())
        })
        .collect();
    let records = crate::design_v11::records::Records {
        body_states,
        design_parameter_scopes: scopes,
        ..Default::default()
    };
    let mut losses = Vec::new();
    let projection = project(
        &ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::F3dCodec),
        &mut design.ir,
        (&records, &walk),
        &design.scope,
        tails,
        &mut losses,
    )
    .expect("the states project");
    assert!(projection.carried.is_empty());
    (losses, projection.stated_outputs)
}

/// The names of the items of a timeline of `items` that still report one
/// unbound output once the states are stated. Each item changed the first of
/// three bodies, of which state `n` holds the first `n - 1`.
fn reported(items: &[(&'static str, Option<i64>)]) -> Vec<&'static str> {
    use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};
    let smbh = crate::test_support::history_stream::DesignScale {
        states: 3,
        bodies: 3,
        faces_per_body: 1,
        updates_per_state: 1,
    }
    .history_smbh();
    let decoded = crate::test_support::round_trip::decode_smbh(&smbh, "three bodies");
    let geometry = decoded.ir().geometry.clone();
    let first = geometry.bodies[0].id.clone();
    let names = items.iter().map(|(name, _)| *name).collect::<Vec<_>>();
    let mut design = design(&names, names[names.len() - 1], geometry.bodies.clone());
    design.ir.geometry = geometry;
    let mut tails = Tails::new();
    let mut scopes = Vec::new();
    let mut losses = Vec::new();
    for (record, (name, state)) in (10_u32..).zip(items) {
        if let Some(state) = *state {
            let tail = Tail {
                state: Some(state),
                previous: Some(state - 1),
                flags: None,
                history: None,
                linked: &[],
            };
            tails.insert((STREAM, u64::from(record)), tail);
        }
        let id = format!("{STREAM}:design-parameter-scope#{record}");
        let mut scope = DesignParameterScope::empty(&id, DesignFeatureKind::Extrude, record);
        scope.unbound_outputs = vec![first.clone()];
        scopes.push(scope);
        losses.push(F3dLossCode::FeatureOutputBodyUnbound.note(format!(
            "{} has 1 affected body slot(s) without a unique active body in its BREP namespace.",
            feature_id(name)
        )));
    }
    let reports = losses.clone();
    let (_, outputs) = project_scopes(&mut design, &tails, &smbh, &[2], scopes);
    outputs.note(&mut losses);
    names
        .into_iter()
        .zip(reports)
        .filter(|(_, report)| losses.contains(report))
        .map(|(name, _)| name)
        .collect()
}

/// No state follows the current item `y`. The state after `x` is a stored
/// state, and the walk infers the one before it.
#[test]
fn an_unbound_output_stays_reported_where_the_walk_infers_the_state() {
    assert_eq!(
        reported(&[("x", Some(2)), ("y", Some(3))]),
        ["y"],
        "each state is stored"
    );
    assert_eq!(
        reported(&[("joint", None), ("x", Some(3)), ("y", Some(4))]),
        ["joint", "y"],
        "a body that no item makes"
    );
    assert_eq!(
        reported(&[("x", Some(2)), ("joint", None), ("y", Some(4))]),
        ["joint", "y"],
        "a gap"
    );
    assert_eq!(
        reported(&[("x", Some(2)), ("a", None), ("y", Some(4))]),
        ["a", "y"],
        "an item that takes a gap"
    );
}

#[test]
fn a_member_with_no_entry_before_the_first_item_keeps_the_charge() {
    assert_eq!(replaced(&[], &[2], |_| ()), None);
    assert_eq!(replaced(&["old"], &[2], |_| ()), None);
}

#[test]
fn an_earlier_item_without_an_evaluation_keeps_the_charge() {
    assert_eq!(replaced(&["old"], &[], Vec::clear), None);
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
    assert!(earlier_states(
        &entries,
        &[],
        &starts[0],
        "f3d:brep:",
        &planned,
        (&design.scope.bodies, &[]),
    )
    .is_none());
}
