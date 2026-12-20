// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::{BodyForm, Boolean};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

use super::*;
use crate::design_v11::body::tests::{
    datum, entity, group, names, picks, reference, scope, work_plane, Document, Stated,
};
use crate::loss::F3dLossCode;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::feature::swept_selection::DesignSweptSelection;

fn revolution(stored: &serde_json::Value) -> DesignParameterScope {
    let stored = json::from_value(stored.clone()).unwrap();
    let mut scope = scope(DesignScopePayload::Revolve(Some(stored)));
    scope.swept_selection = Some(DesignSweptSelection {
        profile: None,
        axis: Some(axis()),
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

/// The records state no side for either of two targets.
#[test]
fn two_targets_are_unread_limits() {
    let stated = stated(&to_targets(true));
    assert!(!stated.marked && stated.lost(TARGET));
    assert_eq!(
        revolve(&stated).span,
        Some(between(Limit::Unread, Limit::Unread))
    );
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
