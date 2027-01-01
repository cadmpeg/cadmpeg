// SPDX-License-Identifier: Apache-2.0
//! `Thicken` picks that select whole bodies.

use crate::design::scope_histories::ScopeHistories;
use std::collections::BTreeSet;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::feature::{FeatureOperation, OperationFamily};
use cadmpeg_ir::design::ops::dressup::Thicken;
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::ids::FaceId;

use super::tail_bodies::{held_topology, scope_feature, CREATOR};
use super::{bare_face, base_ir, body_recipe, native, resolve, Inputs};
use crate::design_v11::body::tests::{picks, scope_at, SCOPE};
use crate::design_v11::records::Records;
use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;

const BODY: i64 = 4;
const HELD: [&str; 3] = [
    "f3d:brep:entity#11",
    "f3d:brep:entity#12",
    "f3d:brep:entity#13",
];

/// The faces of the one pick of a `Thicken` whose input state holds `HELD`.
fn thickened(operand: DesignBodyRecipeOperand) -> Option<Vec<EntityRef>> {
    let creator = scope_at(DesignFeatureKind::Extrude, CREATOR);
    let consumer = scope_at(DesignFeatureKind::Thicken, SCOPE);
    let faces = json::from_value(cadmpeg_core::json!({
        "at": {"kind": "input"},
        "picks": {"kind": "named", "value": [native(operand.record_index())]}
    }))
    .unwrap();
    let features = vec![
        scope_feature(
            &creator,
            FeatureOperation::unresolved(OperationFamily::Extrude),
        ),
        scope_feature(
            &consumer,
            FeatureOperation::Thicken(Box::new(Thicken::new(faces))),
        ),
    ];
    let after = features[0].id.clone();
    let mut held = held_topology(&["f3d:brep:entity#4"]);
    held.faces.extend(HELD.map(bare_face));
    let (mut ir, scope_definition) = base_ir(features, Some((&after, held)));
    let mut records = Records::default();
    records.design_parameter_scopes.extend([creator, consumer]);
    records.design_body_recipe_operands.push(operand);
    resolve(
        &mut ir,
        &records,
        &scope_definition,
        &Inputs {
            scope_histories: &ScopeHistories::default(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut Vec::new(),
        &mut Vec::new(),
    )
    .unwrap();
    let FeatureOperation::Thicken(thicken) =
        &ir.design.features.last().unwrap().definition.operation
    else {
        panic!("expected Thicken");
    };
    picks(&thicken.faces)[0].resolved.clone()
}

fn whole_body(faces: &[i64]) -> DesignBodyRecipeOperand {
    let mut operand = body_recipe(102, 1, Some(BODY));
    operand.resolved_body_face_slots = faces.to_vec();
    operand
}

#[test]
fn a_thickened_whole_body_resolves_to_its_faces_of_the_input_state() {
    assert_eq!(
        thickened(whole_body(&[11, 12])),
        Some(
            [HELD[0], HELD[1]]
                .map(|face| EntityRef::Face(FaceId::mint(face).unwrap()))
                .to_vec()
        )
    );
}

#[test]
fn a_thickened_operand_that_names_one_face_resolves_to_this_face() {
    let mut operand = whole_body(&[11, 12]);
    operand.resolved_face_slot = Some(12);
    assert_eq!(
        thickened(operand),
        Some(vec![EntityRef::Face(FaceId::mint(HELD[1]).unwrap())])
    );
}

#[test]
fn a_thickened_body_with_an_absent_face_or_two_candidates_stays_native() {
    assert_eq!(thickened(whole_body(&[11, 14])), None);
    assert_eq!(thickened(whole_body(&[])), None);
    let mut disputed = whole_body(&[11, 12]);
    disputed.disputed_body_slot = Some(5);
    assert_eq!(thickened(disputed), None);
}
