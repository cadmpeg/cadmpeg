// SPDX-License-Identifier: Apache-2.0
//! The body operands that read another BREP stream than their feature.

use super::tail_bodies::{held_topology, pair, with_states, HISTORY};
use super::*;
use cadmpeg_f3d_native::records::bodies::DesignBodyBinding;

const OWN_BODY: &str = "f3d:brep/a.smbh/brep:entity#5";
const OTHER_BODY: &str = "f3d:brep/b.smbh/brep:entity#5";
const UNNAMED_BODY: &str = "f3d:brep:entity#5";

/// The entities of the two bodies that a feature of the stream `a.smbh`
/// selects under one slot, the second in `b.smbh`, and the losses. Where the
/// history of the feature is not `known`, the first operand names its stream.
fn picked(
    held: &[&str],
    known: bool,
    bindings: Vec<DesignBodyBinding>,
) -> (Vec<Option<Vec<EntityRef>>>, Vec<LossNote>) {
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
        FeatureOperation::ReverseBodies(Box::new(
            cadmpeg_ir::design::ops::body::ReverseBodies::new(bodies),
        )),
    );
    let (mut ir, definition) = base_ir(vec![base, reverse], Some((&base_id, held_topology(held))));
    let scope_histories = crate::test_support::history::settled_histories(
        known.then(|| (scope.id.clone(), HISTORY.to_owned())),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut other = body_recipe(41, 1, Some(5));
    other.resolved_brep_source = Some("b.smbh".to_owned());
    let mut own = body_recipe(21, 0, Some(5));
    own.resolved_brep_source = (!known).then(|| "a.smbh".to_owned());
    records.design_body_recipe_operands = vec![own, other];
    records.design_body_bindings = bindings;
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
    for known in [true, false] {
        let (resolved, losses) = picked(&[OWN_BODY, OTHER_BODY], known, Vec::new());
        assert_eq!(resolved, [Some(body(OWN_BODY)), Some(body(OTHER_BODY))]);
        assert!(losses.is_empty(), "{losses:?}");
    }
}

#[test]
fn an_operand_whose_stream_has_no_body_in_the_input_state_stays_native() {
    let unnamed = || vec![pair(0, 50, Some(UNNAMED_BODY), false)];
    for (own, known, bindings) in [
        (OWN_BODY, true, Vec::new()),
        (OWN_BODY, false, Vec::new()),
        (UNNAMED_BODY, true, Vec::new()),
        (UNNAMED_BODY, true, unnamed()),
        (UNNAMED_BODY, false, unnamed()),
    ] {
        let (resolved, losses) = picked(&[own], known, bindings);
        assert_eq!(resolved, [Some(body(own)), None]);
        let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
        assert_eq!(codes, [&F3dLossCode::FeaturePickStateUnstored.kind()]);
        assert!(losses[0].message.contains("41"), "{losses:?}");
    }
}

/// Neither the id of the body nor a body map names its stream.
#[test]
fn a_body_of_an_unknown_stream_is_that_of_an_operand_of_a_feature_with_no_known_history() {
    let (resolved, losses) = picked(&[UNNAMED_BODY], false, Vec::new());
    assert_eq!(
        resolved,
        [Some(body(UNNAMED_BODY)), Some(body(UNNAMED_BODY))]
    );
    assert!(losses.is_empty(), "{losses:?}");
}
