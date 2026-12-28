// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::UnitVector3;

use super::*;
use crate::design_v11::body::tests::{
    datum, edge_at, entity, group, names, noted_with, picks, reference, scope, state, work_plane,
    Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::test_support::origin_types::{component_row, origin_design_types};
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::feature::swept_selection::{
    DesignAxisSense, DesignSweptSelection,
};

fn revolution(stored: &serde_json::Value) -> DesignParameterScope {
    let stored = json::from_value(stored.clone()).unwrap();
    let mut scope = scope(DesignScopePayload::Revolve(Some(stored)));
    scope.swept_selection = Some(DesignSweptSelection {
        profile: None,
        axis: Some(axis()),
        axis_sense: None,
        axis_stored: false,
        inferred: false,
    });
    scope
}

fn axis() -> AxisValue {
    AxisValue {
        origin: FinitePoint3::ZERO,
        direction: UnitVector3::Z_AXIS,
    }
}

fn turn() -> serde_json::Value {
    cadmpeg_core::json!({
        "operation": "new_body", "operation_offset": 1,
        "angle": 1.2, "angle_record_index": 20, "angle_offset": 2,
        "solid": true
    })
}

fn groups(
) -> [cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup; 2] {
    [
        group(0, 100, &[101], DesignOperandRole::PROFILE),
        group(1, 110, &[111], DesignOperandRole::ROLE_0X21),
    ]
}

fn stated(stored: &serde_json::Value) -> Stated {
    Document::new([revolution(stored)])
        .groups(groups())
        .stated()
}

fn revolve(stated: &Stated) -> &Revolve {
    let FeatureOperation::Revolve(revolve) = &stated.operation else {
        panic!("expected a revolution")
    };
    revolve
}

fn amount(value: f64) -> Limit<Angle> {
    Limit::Amount(Dimension::Literal(Angle::new(value).unwrap()))
}

fn between(start: Limit<Angle>, end: Limit<Angle>) -> Span<Angle> {
    Span::Between {
        start: Box::new(start),
        end: Box::new(end),
    }
}

#[test]
fn a_second_angle_is_the_start_and_a_symmetric_one_is_each_side() {
    let mut two = turn();
    two["second_side"] = cadmpeg_core::json!({
        "symmetric": false, "angle": 0.4, "angle_record_index": 21, "angle_offset": 3
    });
    let sides = stated(&two);
    assert!(sides.complete());
    assert_eq!(
        revolve(&sides).span,
        Some(between(amount(0.4), amount(1.2)))
    );
    two["second_side"]["angle"] = cadmpeg_core::json!(-0.4);
    let within = stated(&two);
    assert!(within.complete());
    assert_eq!(
        revolve(&within).span,
        Some(between(amount(-0.4), amount(1.2)))
    );
    two["second_side"]["symmetric"] = cadmpeg_core::json!(true);
    two["second_side"]["angle"] = cadmpeg_core::json!(1.2);
    let each = stated(&two);
    assert!(each.complete());
    assert_eq!(
        revolve(&each).span,
        Some(Span::Symmetric {
            amount: Some(Dimension::Literal(Angle::new(1.2).unwrap())),
            measure: Some(SymmetricMeasure::PerSide),
            limit: None,
        })
    );
}

fn to_targets(two: bool) -> serde_json::Value {
    let mut stored = turn();
    stored.as_object_mut().unwrap().remove("angle");
    stored["targets"] = cadmpeg_core::json!({ "side_one": { "value": 120, "offset": 4 } });
    if two {
        stored["targets"]["side_two"] = cadmpeg_core::json!({ "value": 130, "offset": 5 });
    }
    stored
}

fn turned_about(direction: UnitVector3, edge: bool) -> Stated {
    let mut scope = revolution(&turn());
    let mut selected = scope.swept_selection.take().unwrap();
    selected.axis = Some(AxisValue {
        origin: FinitePoint3::ZERO,
        direction,
    });
    if edge {
        scope
            .try_edit(|draft| {
                draft.previous_history_state_id = Some(4);
                draft.layout_fixture_tail();
            })
            .unwrap();
        let mut side = edge_at(7, FinitePoint3::new(Point3::new(0.0, 5.0, 0.0)).unwrap());
        side.witness.endpoints = Some([
            FinitePoint3::ZERO,
            FinitePoint3::new(Point3::new(0.0, 10.0, 0.0)).unwrap(),
        ]);
        scope.input_states = vec![state(4, vec![side])];
    }
    scope.swept_selection = Some(selected);
    let (identity, slot) = if edge { (900, Some(7)) } else { (41, None) };
    let mut document = Document::new([scope])
        .groups(groups())
        .entities([entity(111, identity, slot)]);
    if !edge {
        document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
        document
            .records
            .design_types
            .push(component_row("f3d:Design/MetaStream.dat", [1]));
    }
    document.stated()
}

#[test]
fn an_axis_against_its_selected_line_reverses_the_input() {
    let against = UnitVector3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap();
    for edge in [false, true] {
        let along = turned_about(UnitVector3::Y_AXIS, edge);
        let line = revolve(&along).axis.as_ref().unwrap();
        assert_eq!(line.inputs[0].reversed, None);
        let stated = turned_about(against, edge);
        let line = revolve(&stated).axis.as_ref().unwrap();
        assert_eq!(line.inputs[0].reversed, Some(true));
        assert_eq!(line.resolved.as_ref().unwrap().direction, against);
        assert_eq!(
            stated.inexact(),
            [
                (json::to_value(against).unwrap(), Exactness::Derived),
                (true.into(), Exactness::Derived),
            ]
        );
    }
    let across = turned_about(UnitVector3::X_AXIS, false);
    let line = revolve(&across).axis.as_ref().unwrap();
    assert_eq!(line.inputs[0].reversed, None);
}

#[test]
fn an_assumed_axis_direction_is_charged_and_keeps_the_stored_side() {
    for reversed in [false, true] {
        let mut stored = turn();
        stored["reversed"] = reversed.into();
        for (sense, basis) in [
            (
                DesignAxisSense::NamedCurves,
                "that the profile selection names",
            ),
            (DesignAxisSense::SketchCurves, "of the profile sketch"),
            (DesignAxisSense::SelectedLine, "of the selected line"),
        ] {
            let mut scope = revolution(&stored);
            scope.swept_selection.as_mut().unwrap().axis_sense = Some(sense);
            let stated = Document::new([scope]).groups(groups()).stated();
            let code = F3dLossCode::FeatureRevolveAxisSenseAssumed;
            assert!(noted_with(&stated, code, basis));
            let revolve = revolve(&stated);
            assert_eq!(revolve.axis.as_ref().unwrap().resolved, Some(axis()));
            assert_eq!(
                revolve.native_options[&cadmpeg_ir::codec_name!("f3d:turns_against_normal")],
                NativeOption::Bool(Dimension::Literal(reversed))
            );
            let direction = json::to_value(UnitVector3::Z_AXIS).unwrap();
            assert_eq!(stated.inexact(), [(direction, Exactness::Inferred)]);
        }
        let shown = self::stated(&stored);
        assert!(!shown.noted(F3dLossCode::FeatureRevolveAxisSenseAssumed));
        assert!(revolve(&shown).native_options.is_empty());
    }
}

#[test]
fn an_axis_from_the_new_body_is_charged_and_inferred() {
    let mut stored = turn();
    stored["angle"] = std::f64::consts::TAU.into();
    let mut scope = revolution(&stored);
    scope.swept_selection.as_mut().unwrap().axis_sense = Some(DesignAxisSense::NewBody);
    let stated = Document::new([scope]).groups(groups()).stated();
    let code = F3dLossCode::FeatureRevolveAxisTransitionAssumed;
    assert!(noted_with(&stated, code, "of the new body turns"));
    assert!(!stated.noted(F3dLossCode::FeatureRevolveAxisSenseAssumed));
    assert!(revolve(&stated).native_options.is_empty());
    let resolved = json::to_value(axis()).unwrap();
    assert_eq!(stated.inexact(), [(resolved, Exactness::Inferred)]);
}

/// The span between two targets starts away from the profile (DR-206), so its
/// limits are unread and each target is a native option.
#[test]
fn two_targets_are_unread_limits_and_native_options() {
    let plane = work_plane(40);
    let stated = Document::new([revolution(&to_targets(true)), plane.clone()])
        .groups(groups())
        .groups([
            group(2, 130, &[131], DesignOperandRole::ROLE_0X5),
            group(3, 120, &[121], DesignOperandRole::ROLE_0X5),
        ])
        .entities([entity(121, 39, None)])
        .stated();
    assert!(!stated.marked && stated.lost(BETWEEN_TARGETS));
    assert!(!stated.lost(TARGET));
    assert!(!stated.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    let mut unconfirmed = work_plane(40);
    unconfirmed
        .work_plane_frame_mut()
        .unwrap()
        .work_plane_entity = None;
    let assumed = Document::new([revolution(&to_targets(true)), unconfirmed])
        .groups(groups())
        .groups([
            group(2, 130, &[131], DesignOperandRole::ROLE_0X5),
            group(3, 120, &[121], DesignOperandRole::ROLE_0X5),
        ])
        .entities([entity(121, 39, None)])
        .stated();
    assert!(assumed.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    let revolve = revolve(&stated);
    assert_eq!(revolve.span, Some(between(Limit::Unread, Limit::Unread)));
    let target = |key: cadmpeg_ir::design::names::CodecName| match &revolve.native_options[&key] {
        NativeOption::Selection(selection) => selection,
        other => panic!("expected a selection: {other:?}"),
    };
    let one = target(cadmpeg_ir::codec_name!("f3d:side_one_target"));
    assert_eq!(picks(one)[0].target, datum(&plane));
    let two = target(cadmpeg_ir::codec_name!("f3d:side_two_target"));
    assert_eq!(names(two), [131]);
}

mod operand_places;
mod stored_line;

#[test]
fn an_angle_that_its_parameter_does_not_hold_is_charged() {
    use crate::design_v11::body::tests::place_last_parameter;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::ValueKind;

    let angle = ValueKind::Quantity(Quantity::ANGLE);
    for (kind, values, record, unbound) in [
        (Some(angle.clone()), vec![1.2], 20, false),
        (Some(angle.clone()), vec![-1.2], 20, false),
        (Some(angle.clone()), vec![0.7], 20, true),
        (None, vec![1.2], 20, true),
        (Some(angle.clone()), vec![0.7], 25, false),
        (Some(angle.clone()), vec![0.7, 1.2], 20, true),
        (Some(angle.clone()), vec![1.2, 0.7], 20, true),
        (Some(angle.clone()), vec![1.2, 1.2], 20, true),
        (Some(angle.clone()), vec![], 20, false),
    ] {
        let mut document = Document::new([revolution(&turn())]).groups(groups());
        for value in &values {
            document = document.parameter(
                "Angle",
                angle.clone(),
                ParameterValue::Number(crate::test_support::real(*value)),
            );
            document.parameters.last_mut().unwrap().kind = kind.clone();
            document = place_last_parameter(document, record, 1.2);
        }
        let id = document
            .parameters
            .first()
            .map(|parameter| parameter.id.clone());
        let stated = document.stated();
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| { loss.code == F3dLossCode::FeatureParameterValueUnbound.kind() })
                .count(),
            usize::from(unbound)
        );
        let end = if !unbound && record == 20 {
            match (id, values.first()) {
                (Some(id), Some(value)) if *value < 0.0 => Limit::Amount(Dimension::Negated(id)),
                (Some(id), _) => Limit::Amount(Dimension::Parameter(id)),
                _ => amount(1.2),
            }
        } else {
            amount(1.2)
        };
        assert_eq!(revolve(&stated).span, Some(between(Limit::AtOrigin, end)));
    }
}

#[test]
fn a_repeated_angle_owner_charges_its_unbound_value_once() {
    use crate::design_v11::body::tests::place_last_parameter;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::ValueKind;

    let mut stored = turn();
    stored["second_side"] = cadmpeg_core::json!({
        "symmetric": false, "angle": -1.2, "angle_record_index": 20, "angle_offset": 3
    });
    let document = Document::new([revolution(&stored)])
        .groups(groups())
        .parameter(
            "Angle",
            ValueKind::Quantity(Quantity::ANGLE),
            ParameterValue::Number(crate::test_support::real(0.7)),
        );
    let stated = place_last_parameter(document, 20, 1.2).stated();
    assert_eq!(
        stated
            .losses
            .iter()
            .filter(|loss| { loss.code == F3dLossCode::FeatureParameterValueUnbound.kind() })
            .count(),
        1
    );
    assert_eq!(
        revolve(&stated).span,
        Some(between(amount(-1.2), amount(1.2)))
    );
}

#[test]
fn a_revolution_without_a_solid_flag_infers_its_body_form_or_names_it() {
    use cadmpeg_ir::design::options::BodyForm;

    for (flag, operation, made, expected, inferred) in [
        (None, "new_body", None, None, false),
        (
            None,
            "new_body",
            Some("solid"),
            Some(BodyForm::Solid),
            false,
        ),
        (
            None,
            "new_body",
            Some("sheet"),
            Some(BodyForm::Sheet),
            false,
        ),
        (None, "new_body", Some("unresolved"), None, false),
        (None, "join", None, Some(BodyForm::Solid), true),
        (None, "cut", None, Some(BodyForm::Solid), true),
        (None, "intersect", None, Some(BodyForm::Solid), true),
        (None, "join", Some("sheet"), Some(BodyForm::Sheet), false),
        (
            Some(true),
            "new_body",
            Some("sheet"),
            Some(BodyForm::Solid),
            false,
        ),
        (
            Some(false),
            "new_body",
            Some("solid"),
            Some(BodyForm::Sheet),
            false,
        ),
    ] {
        let mut stored = turn();
        stored.as_object_mut().unwrap().remove("solid");
        if let Some(flag) = flag {
            stored["solid"] = cadmpeg_core::json!(flag);
        }
        stored["operation"] = cadmpeg_core::json!(operation);
        let mut document = Document::new([revolution(&stored)]).groups(groups());
        if operation != "new_body" {
            document = document.groups([group(2, 120, &[121], DesignOperandRole::BODIES_A)]);
        }
        if let Some(kind) = made {
            let body: cadmpeg_ir::topology::Body = json::from_value(cadmpeg_core::json!({
                "id": "f3d:model:body#result", "kind": "solid"
            }))
            .unwrap();
            document.records.design_parameter_scopes[0]
                .output_bodies
                .push(body.id.clone());
            if kind != "unresolved" {
                let mut body = body;
                body.kind = if kind == "sheet" {
                    cadmpeg_ir::topology::BodyKind::Sheet
                } else {
                    cadmpeg_ir::topology::BodyKind::Solid
                };
                document.ir.geometry.bodies.push(body);
            }
        }
        let stated = document.stated();
        assert_eq!(revolve(&stated).output.body, expected);
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| { loss.code == F3dLossCode::FeatureSweepResultModeInferred.kind() })
                .count(),
            usize::from(inferred)
        );
        assert_eq!(
            stated.noted(F3dLossCode::FeatureDesignOperandOmitted),
            expected.is_none()
        );
        assert_eq!(stated.marked, expected.is_none());
    }
}
