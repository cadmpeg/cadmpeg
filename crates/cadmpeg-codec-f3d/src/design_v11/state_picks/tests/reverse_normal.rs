// SPDX-License-Identifier: Apache-2.0
//! The body picks of a Reverse Normal.

use super::*;

fn reverse_normal_body_pick(
    entering_slot: Option<i64>,
    existing: Option<BodyId>,
) -> (cadmpeg_ir::design::selection::Picked, Vec<Mark>) {
    let (pick, marks, losses) = reverse_normal_body_case(entering_slot, existing, &[1]);
    assert!(losses.is_empty(), "{losses:?}");
    (pick, marks)
}

/// The pick of a body operand that selects body 1 and whose one face clause
/// reaches the bodies `clause`.
fn reverse_normal_body_case(
    entering_slot: Option<i64>,
    existing: Option<BodyId>,
    clause: &[i64],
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
    let reverse = feature(
        "f3d:model:feature#reverse",
        Some(&scope.id),
        FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("f3d:reverse_shape"),
            marker: None,
            native_options: BTreeMap::from([(
                cadmpeg_ir::codec_name!("f3d:bodies"),
                cadmpeg_ir::design::options::NativeOption::Selection(bodies),
            )]),
            source_settings: BTreeMap::new(),
        },
    );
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
    let base_id = base.id.clone();
    let (mut ir, definition) = base_ir(
        vec![base, reverse],
        entering_slot.map(|_| (&base_id, topology)),
    );
    let mut records = Records::default();
    records.design_parameter_scopes.push(scope);
    let mut operand = body_recipe(101, 0, Some(1));
    for reference in operand.reference_bindings_mut() {
        *reference.preceding_body_slots = clause.to_vec();
    }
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
    let FeatureOperation::Native { native_options, .. } =
        &ir.design.features[1].definition.operation
    else {
        panic!("expected native operation")
    };
    let cadmpeg_ir::design::options::NativeOption::Selection(selection) =
        &native_options[&cadmpeg_ir::codec_name!("f3d:bodies")]
    else {
        panic!("expected body selection")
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
    assert_eq!(
        marks[0].field,
        "value.native_options.f3d:bodies.value.picks.value.0.resolved"
    );
    assert_eq!(marks[0].exactness, Exactness::Derived);
}

#[test]
fn a_design_link_against_agreeing_face_clauses_is_reported() {
    let (pick, marks, losses) = reverse_normal_body_case(Some(1), None, &[2]);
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

    // Clauses that reach both bodies agree on no other body.
    let (_, marks, losses) = reverse_normal_body_case(Some(1), None, &[1, 2]);
    assert_eq!(marks[0].exactness, Exactness::Derived);
    assert!(losses.is_empty(), "{losses:?}");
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

#[test]
fn reverse_normal_preserves_existing_body_binding() {
    let body = BodyId::mint("f3d:model:body#existing").unwrap();
    let (pick, marks) = reverse_normal_body_pick(Some(1), Some(body.clone()));
    assert_eq!(pick.resolved, Some(vec![EntityRef::Body(body)]));
    assert!(marks.is_empty());
}
