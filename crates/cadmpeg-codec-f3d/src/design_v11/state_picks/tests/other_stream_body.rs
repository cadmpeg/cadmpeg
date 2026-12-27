// SPDX-License-Identifier: Apache-2.0
//! The body operands that read another BREP stream than their feature.

use super::tail_bodies::{held_topology, with_states, HISTORY};
use super::*;

const OWN_BODY: &str = "f3d:brep/a.smbh/brep:entity#5";
const OTHER_BODY: &str = "f3d:brep/b.smbh/brep:entity#5";

/// The entities of the two bodies that a feature of the stream `a.smbh`
/// selects under one slot, the second in `b.smbh`, and the losses.
fn picked(held: &[&str]) -> (Vec<Option<Vec<EntityRef>>>, Vec<LossNote>) {
    let scope = with_states(scope_at(DesignFeatureKind::ReverseNormal, SCOPE), 9, 2);
    let target = || cadmpeg_ir::design::selection::PickTarget::Native { within: None };
    let named = super::super::super::read::named;
    let bodies =
        super::super::super::selections::selection(vec![named(target(), 21), named(target(), 41)])
            .unwrap();
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let base_id = base.id.clone();
    let reverse = feature(
        "f3d:model:feature#reverse",
        Some(&scope.id),
        FeatureOperation::ReverseBodies(Box::new(cadmpeg_ir::design::ops::body::ReverseBodies {
            bodies,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        })),
    );
    let (mut ir, definition) = base_ir(vec![base, reverse], Some((&base_id, held_topology(held))));
    let scope_histories = HashMap::from([(scope.id.clone(), HISTORY.to_owned())]);
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut other = body_recipe(41, 1, Some(5));
    other.resolved_brep_source = Some("b.smbh".to_owned());
    records.design_body_recipe_operands = vec![body_recipe(21, 0, Some(5)), other];
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &scope_histories,
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut losses,
    )
    .unwrap();
    let FeatureOperation::ReverseBodies(reverse) = &ir.design.features[1].definition.operation
    else {
        panic!("expected a reversal")
    };
    let Picks::Named(picks) = &reverse.bodies.picks else {
        panic!("expected named bodies")
    };
    let resolved = picks.as_slice().iter().map(|pick| pick.resolved.clone());
    (resolved.collect(), losses)
}

fn body(id: &str) -> Vec<EntityRef> {
    vec![EntityRef::Body(BodyId::mint(id).unwrap())]
}

#[test]
fn two_operands_with_one_slot_select_the_bodies_of_their_own_streams() {
    let (resolved, losses) = picked(&[OWN_BODY, OTHER_BODY]);
    assert_eq!(resolved, [Some(body(OWN_BODY)), Some(body(OTHER_BODY))]);
    assert!(losses.is_empty(), "{losses:?}");
}

#[test]
fn an_operand_whose_stream_has_no_body_in_the_input_state_stays_native() {
    for (held, own) in [
        (&[OWN_BODY][..], OWN_BODY),
        (&["f3d:brep:entity#5"][..], "f3d:brep:entity#5"),
    ] {
        let (resolved, losses) = picked(held);
        assert_eq!(resolved, [Some(body(own)), None]);
        let [loss] = losses.as_slice() else {
            panic!("{losses:?}")
        };
        assert_eq!(loss.code, F3dLossCode::FeaturePickStateUnstored.kind());
        assert!(loss.message.contains("41"), "{}", loss.message);
    }
}
