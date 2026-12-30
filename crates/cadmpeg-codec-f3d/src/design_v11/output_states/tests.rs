// SPDX-License-Identifier: Apache-2.0

use crate::design::scope_histories::ScopeHistories;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::design::ids::ConfigurationId;

use super::*;
use crate::design::feature_project::paste_copy::tests::paste_scope;
use crate::design_v11::records::BodySlotIndex;
use crate::test_support::stored_states::{base, body, document, id};
use cadmpeg_f3d_native::records::feature::derived_base::DesignDerivedBaseSource;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::identity::Located;

fn slots(feature: &str, count: usize) -> LossNote {
    F3dLossCode::FeatureOutputBodyUnbound.note(format!(
        "{feature} has {count} affected body slot(s) without a unique active body in its BREP namespace."
    )).about(feature).with_tally(count)
}

/// [`slots`] once the state after the feature gives some of its slots.
fn unstated(feature: &str, count: usize) -> LossNote {
    F3dLossCode::FeatureOutputBodyUnbound.note(format!(
        "{feature} has {count} affected body slot(s) without a unique active body in its BREP namespace and without a body in the stored state after the feature."
    )).about(feature).with_tally(count)
}

fn binding(feature: &str) -> LossNote {
    F3dLossCode::FeatureOutputBodyUnbound.note(format!(
        "{feature} has a Base Feature body binding without a unique active body in its BREP namespace."
    )).about(feature)
}

/// `losses` once the states of `ir` withdraw what they give of `unbound`, the
/// bodies of the feature `base`.
fn noted(
    (ir, scope): &(CadIr, Scope),
    unbound: Unbound,
    inferred: &[&str],
    losses: &[LossNote],
) -> Vec<LossNote> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let stated = StatedOutputs::read(
        &ctx,
        ir,
        scope,
        &[(
            id("base"),
            vec![Reported {
                id: id("base"),
                unbound,
            }],
        )]
        .into(),
        &inferred.iter().map(|key| id(key)).collect(),
    );
    let mut losses = losses.to_vec();
    stated.note(&mut losses);
    losses
}

fn bodies(keys: &[&str]) -> Vec<BodyId> {
    keys.iter().map(|key| body(key)).collect()
}

#[test]
fn a_slot_whose_body_the_state_after_the_feature_holds_is_not_reported() {
    let held = document(
        base(&[]),
        &[("before", &["c"]), ("base", &["a", "b", "current"])],
    );
    let feature = id("base");
    let feature = feature.as_str();
    for (keys, expected) in [
        (&["a"][..], None),
        (&["a", "b"][..], None),
        (&["a", "c"][..], Some(unstated(feature, 1))),
        (&["c"][..], Some(slots(feature, 1))),
    ] {
        let unbound = Unbound::Slots(bodies(keys));
        let left = noted(&held, unbound, &[], &[slots(feature, keys.len())]);
        assert_eq!(left, Vec::from_iter(expected), "{keys:?}");
    }
    let unbound = Unbound::Derived {
        changed: bodies(&["a", "c"]),
        inserted: Vec::new(),
    };
    let left = noted(&held, unbound, &[], &[slots(feature, 2)]);
    assert_eq!(left, [unstated(feature, 1)]);
    // A slot whose id is not known has no body in the states.
    let unbound = Unbound::Slots(bodies(&["a"]));
    let left = noted(&held, unbound, &[], &[slots(feature, 2)]);
    assert_eq!(left, [unstated(feature, 1)]);
}

#[test]
fn a_feature_without_a_stored_state_after_it_keeps_the_loss() {
    let losses = [slots(id("base").as_str(), 1)];
    let absent = document(base(&[]), &[("before", &["a"])]);
    let unbound = || Unbound::Slots(bodies(&["a"]));
    assert_eq!(noted(&absent, unbound(), &[], &losses), losses);
    let held = document(base(&[]), &[("base", &["a"])]);
    assert_eq!(noted(&held, unbound(), &["base"], &losses), losses);
    assert_eq!(noted(&held, unbound(), &["before"], &losses), []);
}

#[test]
fn a_body_that_one_configuration_lacks_is_reported() {
    let (mut ir, scope) = document(base(&[]), &[("base", &["a", "b"]), ("before", &["a"])]);
    let configuration = ConfigurationId::mint("f3d:design:configuration#other").unwrap();
    let after = ir.design.evaluations[0].of.clone();
    let other = &mut ir.design.evaluations[1];
    (other.of, other.configuration) = (after, Some(configuration));
    let feature = id("base");
    let left = noted(
        &(ir, scope),
        Unbound::Slots(bodies(&["a", "b"])),
        &[],
        &[slots(feature.as_str(), 2)],
    );
    assert_eq!(left, [unstated(feature.as_str(), 1)]);
}

#[test]
fn a_base_feature_keeps_its_loss_unless_the_state_after_it_holds_each_body() {
    let held = document(base(&[]), &[("base", &["a", "b"])]);
    let losses = [binding(id("base").as_str())];
    let unbound = |keys| Unbound::Base(bodies(keys));
    assert_eq!(noted(&held, unbound(&["a", "b"]), &[], &losses), []);
    for (keys, inferred) in [(&["a", "c"][..], &[][..]), (&["a"][..], &["base"][..])] {
        assert_eq!(noted(&held, unbound(keys), inferred, &losses), losses);
    }
}

#[test]
fn only_the_loss_of_the_feature_is_withdrawn() {
    let held = document(base(&[]), &[("base", &["a"])]);
    let feature = id("base");
    let mut same_text = slots(feature.as_str(), 1);
    same_text.code = F3dLossCode::FeatureOutputStateChainUnbound.kind();
    let others = [
        slots(id("before").as_str(), 1),
        slots(&format!("{feature}2"), 1),
        same_text,
    ];
    let mut of_member = slots(feature.as_str(), 1);
    of_member.message.insert_str(0, "xref part: ");
    let losses = [&others[..], &[slots(feature.as_str(), 1), of_member]].concat();
    assert_eq!(
        noted(&held, Unbound::Slots(bodies(&["a"])), &[], &losses),
        others
    );
}

/// What the records of the one parameter scope `parameters` give of its
/// feature, where the pairs of `pairs` select the bodies and `current` holds
/// the current bodies.
fn read(
    parameters: DesignParameterScope,
    pairs: &[(u64, &str)],
    current: &[&str],
) -> Option<Unbound> {
    let (_, scope) = document(base(&[]), &[]);
    let stream = cadmpeg_f3d_native::ids::native_stream(&parameters.id)
        .unwrap()
        .to_owned();
    let item = (stream.clone(), u64::from(parameters.record_index));
    let mut scope = Scope::of_items(scope.definition, scope.members, [(id("base"), item)].into());
    scope.bodies = bodies(current).into_iter().collect();
    let records = Records {
        design_parameter_scopes: vec![parameters],
        ..Default::default()
    };
    let pairs = pairs
        .iter()
        .map(|(suffix, key)| ((stream.clone(), *suffix), Some(body(key))))
        .collect();
    let mut found = unbound(
        &records,
        &scope,
        &Tails::new(),
        &pairs,
        &ScopeHistories::default(),
    )
    .remove(&id("base"))?;
    let Reported { id: of, unbound } = found.pop()?;
    assert!(found.is_empty() && of == id("base"));
    Some(unbound)
}

#[test]
fn the_records_give_the_unbound_slots_of_a_feature() {
    let mut extrude = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#11",
        DesignFeatureKind::Extrude,
        11,
    )
    .unwrap();
    assert!(read(extrude.clone(), &[], &[]).is_none());
    extrude.unbound_outputs = bodies(&["a"]);
    let Some(Unbound::Slots(found)) = read(extrude.clone(), &[], &[]) else {
        panic!("expected the slots")
    };
    assert_eq!(found, bodies(&["a"]));
    extrude.history_inferred = true;
    assert!(read(extrude, &[], &[]).is_none());
}

#[test]
fn the_records_give_the_consumed_bodies_of_a_derived_base() {
    for kind in ["Derived Base Feature", "DerivedBaseFeature"] {
        let mut derived = DesignParameterScope::try_empty(
            "f3d:Design/BulkStream.dat:design-parameter-scope#11",
            DesignFeatureKind::native(kind),
            11,
        )
        .unwrap();
        assert!(read(derived.clone(), &[], &[]).is_none());
        derived.unbound_outputs = bodies(&["a"]);
        let Some(Unbound::Derived { changed, inserted }) = read(derived.clone(), &[], &[]) else {
            panic!("expected the bodies")
        };
        assert_eq!((changed, inserted), (bodies(&["a"]), Vec::new()));
        let located = |value| Located { value, offset: 0 };
        derived.derived_base_source = Some(DesignDerivedBaseSource {
            parameter_body: located(1),
            result_body: located(7),
            owner_record: located(9),
            source_body: located(2),
            result_repeat_offset: 0,
            snapshot: None,
        });
        let found = read(derived, &[], &[]);
        assert!(matches!(found, Some(Unbound::Slots(_))));
    }
}

#[test]
fn a_body_that_a_derived_base_revises_is_not_one_that_it_inserts() {
    let history =
        crate::test_support::history::state_pair("f3d:BREP.part.smbh:asm-history#1", 11, 10);
    let mut derived = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#11",
        DesignFeatureKind::native("Derived Base Feature"),
        11,
    )
    .unwrap();
    crate::test_support::history::set_history_state(&mut derived, 11);
    derived.unbound_outputs = bodies(&["3", "4"]);
    let mut slots = BodySlotIndex::build(&[history], &[], &[], None);
    // A state before the pair inserts body 3, and the scope revises it.
    slots.histories[0].states[0].inserted = vec![3];
    slots.histories[0].states[1].inserted = vec![4];
    let records = Records {
        body_slots: slots,
        ..Default::default()
    };
    let bound = |history: &str| {
        crate::test_support::history::settled_histories([(derived.id.clone(), history.to_owned())])
    };
    for (histories, expected) in [
        (ScopeHistories::default(), &["4"][..]),
        (bound("f3d:BREP.part.smbh:asm-history#1"), &["4"][..]),
        (bound("f3d:BREP.other.smbh:asm-history#2"), &[][..]),
    ] {
        assert_eq!(
            inserted_outputs(&records, &derived, &histories),
            bodies(expected)
        );
    }
}

#[test]
fn the_body_map_pairs_give_each_body_of_a_base_feature() {
    let mut paste = paste_scope(&[], &[20, 30]);
    let pairs = [(20, "a"), (30, "b")];
    let Some(Unbound::Base(found)) = read(paste.clone(), &pairs, &["a"]) else {
        panic!("expected the bodies")
    };
    assert_eq!(found, bodies(&["a", "b"]));
    assert!(read(paste.clone(), &pairs, &["a", "b"]).is_none());
    assert!(read(paste.clone(), &pairs[..1], &[]).is_none());
    paste.history_inferred = true;
    assert!(read(paste, &pairs, &["a"]).is_none());
}

/// The losses of the hole `base` and of its thread that the states after the
/// timeline items leave, where the hole and the thread read `histories`.
fn left_of_tapped(
    histories: [&'static str; 2],
    change: impl Fn(&mut DesignParameterScope, &mut DesignParameterScope),
) -> Vec<LossNote> {
    let mut scopes = crate::design_v11::thread::tests::tapped();
    for scope in &mut scopes {
        scope.output_bodies.clear();
        scope.unbound_outputs = bodies(&["a"]);
    }
    let [hole, thread] = &mut scopes;
    change(hole, thread);
    let mut losses = vec![
        slots(id("base").as_str(), 1),
        slots(crate::record_ids::neutral_feature_id(thread).as_str(), 1),
    ];
    let of_hole = hole.id.clone();
    let stream = cadmpeg_f3d_native::ids::native_stream(&of_hole)
        .unwrap()
        .to_owned();
    let item = (stream, u64::from(hole.record_index));
    let records = Records {
        design_parameter_scopes: scopes.into(),
        ..Default::default()
    };
    let (ir, scope) = document(base(&[]), &[("before", &[]), ("base", &["a"])]);
    let scope = Scope::of_items(scope.definition, scope.members, [(id("base"), item)].into());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let tails = crate::design_v11::StateTailsIndex::new(&records)
        .tails(|id| Some(histories[usize::from(id != of_hole)]));
    let unbound = unbound(
        &records,
        &scope,
        &tails,
        &PairBodies::new(),
        &ScopeHistories::default(),
    );
    StatedOutputs::read(&ctx, &ir, &scope, &unbound, &BTreeSet::new()).note(&mut losses);
    losses
}

#[test]
fn the_thread_of_a_hole_reports_in_the_state_after_the_hole() {
    assert_eq!(left_of_tapped(["one", "one"], |_, _| ()), []);
    let thread = |left: Vec<LossNote>| {
        assert_eq!(left.len(), 1);
        left[0].message.contains(":40 has 1 affected")
    };
    // Without a linked-scope table, the hole takes the state of its thread only
    // where both are one result.
    assert!(thread(left_of_tapped(["one", "two"], |_, _| ())));
    let same_id = |_: &mut DesignParameterScope, thread: &mut DesignParameterScope| {
        let edit = thread.try_edit(|draft| draft.history_state_id = Some(2));
        edit.unwrap();
        thread.unbound_outputs = bodies(&["a"]);
    };
    assert!(thread(left_of_tapped(["one", "two"], same_id)));
    assert!(thread(left_of_tapped(["one", "one"], |_, thread| {
        thread.unbound_outputs = bodies(&["a", "b"]);
    })));
    // A pair with a current body is one result also where a history is inferred.
    let current = |inferred: bool| {
        left_of_tapped(["one", "one"], |hole, thread| {
            hole.output_bodies = bodies(&["c"]);
            thread.output_bodies = bodies(&["c"]);
            thread.history_inferred = inferred;
        })
    };
    assert_eq!(current(false), []);
    assert!(thread(current(true)));
}
