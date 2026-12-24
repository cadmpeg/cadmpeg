// SPDX-License-Identifier: Apache-2.0
//! The body picks of a Reverse Normal.

use super::*;
use cadmpeg_ir::design::options::NativeOption;

fn reverse_normal_body_pick(
    entering_slot: Option<i64>,
    existing: Option<BodyId>,
) -> (cadmpeg_ir::design::selection::Picked, Vec<Mark>) {
    let (pick, marks, losses) =
        reverse_normal_body_case(entering_slot, existing, None, None, false);
    assert!(losses.is_empty(), "{losses:?}");
    (pick, marks)
}

/// The pick of a body operand that selects body 1 and whose other identity
/// names the body `disputed`, or that selects the face `face` of the entering
/// state alone. `native` keeps the reversal in the terms of the source, as for a
/// scope that is not read.
fn reverse_normal_body_case(
    entering_slot: Option<i64>,
    existing: Option<BodyId>,
    disputed: Option<i64>,
    face: Option<i64>,
    native: bool,
) -> (
    cadmpeg_ir::design::selection::Picked,
    Vec<Mark>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let base = feature(
        "f3d:model:feature#base",
        None,
        FeatureOperation::unresolved(OperationFamily::Extrude),
    );
    let scope = scope_at(DesignFeatureKind::ReverseNormal, SCOPE);
    let mut pick = super::super::super::read::named(
        cadmpeg_ir::design::selection::PickTarget::Native { within: None },
        101,
    );
    pick.resolved = existing.map(|body| vec![EntityRef::Body(body)]);
    let bodies = super::super::super::selections::selection(vec![pick]).unwrap();
    let operation = if native {
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:reverse_shape"),
            marker: None,
            native_options: BTreeMap::from([(
                cadmpeg_ir::codec_name!("f3d:bodies"),
                NativeOption::Selection(bodies),
            )]),
            source_settings: BTreeMap::new(),
        }
    } else {
        FeatureOperation::ReverseBodies(Box::new(cadmpeg_ir::design::ops::body::ReverseBodies {
            bodies,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        }))
    };
    let reverse = feature("f3d:model:feature#reverse", Some(&scope.id), operation);
    let mut topology = Topology::default();
    if let Some(slot) = entering_slot {
        let mut body = cadmpeg_ir::examples::unit_cube()
            .unwrap()
            .geometry
            .bodies
            .remove(0);
        body.id = BodyId::mint(format!("f3d:brep:entity#{slot}")).unwrap();
        topology.bodies.push(body);
    }
    if let Some(slot) = face {
        topology
            .faces
            .push(bare_face(&format!("f3d:brep:entity#{slot}")));
    }
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, reverse],
        entering_slot.map(|_| (&base_id, topology)),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut operand = body_recipe(101, 0, face.is_none().then_some(1));
    operand.disputed_body_slot = disputed;
    operand.resolved_face_slot = face;
    records.design_body_recipe_operands.push(operand);
    let mut marks = Vec::new();
    let mut losses = Vec::new();
    resolve(
        &mut ir,
        &records,
        &definition,
        &Inputs {
            scope_histories: &HashMap::new(),
            body_tails: &[],
            bound_move_faces: &BTreeSet::new(),
        },
        &mut marks,
        &mut losses,
    )
    .unwrap();
    let selection = match &ir.design.features[1].definition.operation {
        FeatureOperation::ReverseBodies(reverse) => &reverse.bodies,
        FeatureOperation::Native { native_options, .. } => {
            let NativeOption::Selection(selection) =
                &native_options[&cadmpeg_ir::codec_name!("f3d:bodies")]
            else {
                panic!("expected a selection of bodies")
            };
            selection
        }
        _ => panic!("expected a reversal"),
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("expected named bodies")
    };
    (picks.as_slice()[0].clone(), marks, losses)
}

#[test]
fn reverse_normal_binds_body_recipe_to_entering_body() {
    let (pick, marks) = reverse_normal_body_pick(Some(1), None);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(
            BodyId::mint("f3d:brep:entity#1").unwrap()
        )])
    );
    assert!(pick.native.is_some());
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].field, "value.bodies.picks.value.0.resolved");
    assert_eq!(marks[0].exactness, Exactness::Derived);
}

#[test]
fn an_unread_reverse_normal_binds_its_body_in_the_terms_of_the_source() {
    let (pick, marks, losses) = reverse_normal_body_case(Some(1), None, None, None, true);
    assert!(losses.is_empty(), "{losses:?}");
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(
            BodyId::mint("f3d:brep:entity#1").unwrap()
        )])
    );
    assert_eq!(marks.len(), 1);
    assert_eq!(
        marks[0].field,
        "value.native_options.f3d:bodies.value.picks.value.0.resolved"
    );
}

#[test]
fn a_body_that_the_link_and_the_clauses_dispute_is_reported() {
    let (pick, marks, losses) = reverse_normal_body_case(Some(1), None, Some(2), None, false);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Body(
            BodyId::mint("f3d:brep:entity#1").unwrap()
        )])
    );
    assert_eq!(marks[0].exactness, Exactness::Inferred);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}")
    };
    assert_eq!(loss.code, F3dLossCode::FeatureBodyDesignLinkAssumed.kind());
}

#[test]
fn reverse_normal_keeps_native_body_without_matching_entering_state() {
    for slot in [None, Some(2)] {
        let (pick, marks) = reverse_normal_body_pick(slot, None);
        assert!(pick.resolved.is_none());
        assert!(pick.native.is_some());
        assert!(marks.is_empty());
    }
}

/// The reversal takes bodies, so an operand that selects a face alone resolves
/// to nothing. The option of the native form takes any entity.
#[test]
fn a_reversal_resolves_no_face() {
    let (pick, marks, _) = reverse_normal_body_case(Some(1), None, None, Some(5), false);
    assert_eq!(pick.resolved, None);
    assert!(marks.is_empty());
    let (pick, _, _) = reverse_normal_body_case(Some(1), None, None, Some(5), true);
    assert_eq!(
        pick.resolved,
        Some(vec![EntityRef::Face(
            FaceId::mint("f3d:brep:entity#5").unwrap()
        )])
    );
}

#[test]
fn reverse_normal_preserves_existing_body_binding() {
    let body = BodyId::mint("f3d:model:body#existing").unwrap();
    let (pick, marks) = reverse_normal_body_pick(Some(1), Some(body.clone()));
    assert_eq!(pick.resolved, Some(vec![EntityRef::Body(body)]));
    assert!(marks.is_empty());
}
