// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_ir::design::ids::ConfigurationId;

use super::*;
use crate::design::feature_project::paste_copy::tests::{component_body, paste_scope};
use crate::design_v11::stored::consumed::tests::{base, body, document, id};
use crate::records::bodies::DesignBodyBinding;
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

fn slots(feature: &str, count: usize) -> LossNote {
    F3dLossCode::FeatureOutputBodyUnbound.note(format!(
        "{feature} has {count} affected body slot(s) without a unique active body in its BREP namespace."
    ))
}

fn binding(feature: &str) -> LossNote {
    F3dLossCode::FeatureOutputBodyUnbound.note(format!(
        "{feature} has a Base Feature body binding without a unique active body in its BREP namespace."
    ))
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
        &[(id("base"), unbound)].into(),
        &inferred.iter().map(|key| id(key)).collect(),
    )
    .unwrap();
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
    for (keys, remaining) in [
        (&["a"][..], 0),
        (&["a", "b"][..], 0),
        (&["a", "c"][..], 1),
        (&["c"][..], 1),
    ] {
        let unbound = Unbound::Slots(bodies(keys));
        let left = noted(&held, unbound, &[], &[slots(feature, keys.len())]);
        let expected = (remaining > 0).then(|| slots(feature, remaining));
        assert_eq!(left, Vec::from_iter(expected), "{keys:?}");
    }
    // A slot whose id is not known has no body in the states.
    let unbound = Unbound::Slots(bodies(&["a"]));
    let left = noted(&held, unbound, &[], &[slots(feature, 2)]);
    assert_eq!(left, [slots(feature, 1)]);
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
    assert_eq!(left, [slots(feature.as_str(), 1)]);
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
    let losses = [
        &others[..],
        &[
            slots(feature.as_str(), 1),
            slots(&format!("xref part: {feature}"), 1),
        ],
    ]
    .concat();
    assert_eq!(
        noted(&held, Unbound::Slots(bodies(&["a"])), &[], &losses),
        others
    );
}

/// What the records of the one parameter scope `parameters` give of its
/// feature, where the pairs of `pairs` select the bodies.
fn read(
    parameters: DesignParameterScope,
    bindings: Vec<DesignBodyBinding>,
    pairs: &[(u64, &str)],
) -> Option<Unbound> {
    let (_, scope) = document(base(&[]), &[]);
    let stream = crate::ids::native_stream(&parameters.id)
        .unwrap()
        .to_owned();
    let item = (stream.clone(), u64::from(parameters.record_index));
    let scope = Scope::of_items(scope.definition, scope.members, [(id("base"), item)].into());
    let records = Records {
        design_parameter_scopes: vec![parameters],
        design_body_bindings: bindings,
        ..Default::default()
    };
    let pairs = pairs
        .iter()
        .map(|(suffix, key)| ((stream.clone(), *suffix), Some(body(key))))
        .collect();
    unbound(&records, &scope, &pairs).remove(&id("base"))
}

#[test]
fn the_records_give_the_unbound_slots_of_a_feature() {
    let mut extrude = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#11",
        DesignFeatureKind::Extrude,
        11,
    );
    assert!(read(extrude.clone(), Vec::new(), &[]).is_none());
    extrude.unbound_outputs = bodies(&["a"]);
    let Some(Unbound::Slots(found)) = read(extrude, Vec::new(), &[]) else {
        panic!("expected the slots")
    };
    assert_eq!(found, bodies(&["a"]));
}

#[test]
fn the_body_map_pairs_give_each_body_of_a_base_feature() {
    let paste = paste_scope(&[], &[20, 30]);
    let mut consumed = component_body(30, "f3d:model:body#2", 3);
    consumed.body = None;
    consumed.history_only = true;
    let bindings = vec![component_body(20, "f3d:model:body#1", 3), consumed];
    let pairs = [(20, "a"), (30, "b")];
    let Some(Unbound::Base(found)) = read(paste.clone(), bindings.clone(), &pairs) else {
        panic!("expected the bodies")
    };
    assert_eq!(found, bodies(&["a", "b"]));
    assert!(read(paste, bindings, &pairs[..1]).is_none());
}
