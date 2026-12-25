// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::{BodyForm, Boolean, NativeOption};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveAngle;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::*;
use crate::design_v11::body::tests::{
    datum, edge_at, entity, group, names, noted_with, picks, reference, scope, state, work_plane,
    Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::{DesignAxisSense, DesignSweptSelection};
use crate::test_support::origin_types::{component_row, origin_design_types};

fn revolution(stored: &serde_json::Value) -> DesignParameterScope {
    let stored = json::from_value(stored.clone()).unwrap();
    let mut scope = scope(DesignScopePayload::Revolve(Some(stored)));
    scope.swept_selection = Some(DesignSweptSelection {
        profile: None,
        axis: Some(axis()),
        axis_sense: None,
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

fn groups() -> [crate::records::topology::construction::DesignConstructionOperandGroup; 2] {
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
fn a_revolution_states_its_profile_its_axis_and_its_angle() {
    let stated = stated(&turn());
    assert!(stated.complete());
    let revolve = revolve(&stated);
    assert_eq!(names(&revolve.profile), [101]);
    let line = revolve.axis.as_ref().unwrap();
    assert_eq!(names(reference(&line.inputs[0])), [111]);
    assert_eq!(line.resolved, Some(axis()));
    assert_eq!(revolve.span, Some(between(Limit::AtOrigin, amount(1.2))));
    assert_eq!(revolve.output.body, Some(BodyForm::Solid));
    assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
}

#[test]
fn an_axis_that_no_record_places_keeps_its_selection() {
    let mut scope = revolution(&turn());
    scope.swept_selection = None;
    let stated = Document::new([scope]).groups(groups()).stated();
    assert!(stated.marked && stated.lost("the axis"));
    let line = revolve(&stated).axis.as_ref().unwrap();
    assert_eq!(names(reference(&line.inputs[0])), [111]);
    assert_eq!(line.resolved, None);
}

#[test]
fn an_unread_profile_and_axis_selection_are_unread() {
    let stated = Document::new([revolution(&turn())]).stated();
    assert!(!stated.marked);
    assert!(stated.lost("the profile selection, the axis selection"));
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
    // A start against a negative angle lies on the side of side one.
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

#[test]
fn a_target_ends_the_turn() {
    let end = |target| {
        let stated = Document::new([revolution(&to_targets(false))])
            .groups(groups())
            .groups(target)
            .stated();
        match &revolve(&stated).span {
            Some(Span::Between { end, .. }) => ((**end).clone(), stated),
            _ => panic!("expected two limits"),
        }
    };
    let target = group(2, 120, &[121], DesignOperandRole::ROLE_0X5);
    let (limit, complete) = end(Some(target));
    assert!(complete.complete());
    let Limit::ToGeometry { target, .. } = limit else {
        panic!("expected a target")
    };
    assert_eq!(names(&target), [121]);
    let (_, unread) = end(None);
    assert!(!unread.marked && unread.lost(TARGET));
}

#[test]
fn a_work_plane_target_is_a_plane() {
    let plane = work_plane(40);
    let stated = Document::new([revolution(&to_targets(false)), plane.clone()])
        .groups(groups())
        .groups([group(2, 120, &[121], DesignOperandRole::ROLE_0X5)])
        .entities([entity(121, 39, None)])
        .stated();
    assert!(stated.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
    assert!(stated.complete());
    let Some(Span::Between { end, .. }) = &revolve(&stated).span else {
        panic!("expected two limits")
    };
    let Limit::ToPlane(at) = &**end else {
        panic!("expected a plane")
    };
    assert_eq!(picks(reference(&at.inputs[0]))[0].target, datum(&plane));
}

/// A partial revolution about an axis along `direction`, whose axis group
/// selects the origin Y axis, or a body edge that runs along +y.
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

/// An assumed axis direction charges its loss, and the side of the profile
/// plane that the turn starts toward stays a native option.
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

/// f3d.md: a turn to both sides has a side one, and equal sides sweep one body
/// in both directions of the axis. No record states a side for a turn between
/// two targets.
#[test]
fn an_assumed_axis_direction_names_the_side_that_the_records_state() {
    let assumed = |stored: &serde_json::Value| {
        let mut scope = revolution(stored);
        scope.swept_selection.as_mut().unwrap().axis_sense = Some(DesignAxisSense::SelectedLine);
        Document::new([scope]).groups(groups()).stated()
    };
    let code = F3dLossCode::FeatureRevolveAxisSenseAssumed;
    let option = cadmpeg_ir::codec_name!("f3d:turns_against_normal");
    let side_one = "side one of the turn starts toward the normal";
    let one_body = "both directions sweep the same body";

    let one = assumed(&turn());
    assert!(noted_with(
        &one,
        code,
        ", and the turn starts toward the normal"
    ));
    assert!(!noted_with(&one, code, one_body));
    for (symmetric, angle, same) in [(true, 1.2, true), (false, 1.2, true), (false, 0.4, false)] {
        let mut two = turn();
        two["second_side"] = cadmpeg_core::json!({
            "symmetric": symmetric, "angle": angle, "angle_record_index": 21, "angle_offset": 3
        });
        let two = assumed(&two);
        assert!(noted_with(&two, code, side_one));
        assert_eq!(noted_with(&two, code, one_body), same);
        assert!(revolve(&two).native_options.contains_key(&option));
    }

    let target = assumed(&to_targets(false));
    assert!(noted_with(
        &target,
        code,
        "the turn starts toward the normal"
    ));
    assert!(revolve(&target).native_options.contains_key(&option));
    let targets = assumed(&to_targets(true));
    assert!(targets.noted(code));
    assert!(!noted_with(&targets, code, "starts"));
    assert!(!revolve(&targets).native_options.contains_key(&option));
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
    assert!(stated.noted(F3dLossCode::FeatureRevolvePlaneWorkPlaneAssumed));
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

/// A target group that the scope does not have is an unread selection.
#[test]
fn two_targets_without_groups_are_unread_selections() {
    let stated = stated(&to_targets(true));
    assert!(!stated.marked && stated.lost(BETWEEN_TARGETS) && stated.lost(TARGET));
}

/// The side of the profile directs the axis of a revolution that does not make
/// a full turn.
#[test]
fn the_direction_of_the_axis_is_derived_where_the_side_gives_it() {
    let direction = json::to_value(axis().direction).unwrap();
    assert_eq!(stated(&turn()).inexact(), [(direction, Exactness::Derived)]);
    let mut full = turn();
    full["angle"] = PositiveAngle::FULL_TURN.get().into();
    assert!(stated(&full).marks.is_empty());
}

mod operand_places;
