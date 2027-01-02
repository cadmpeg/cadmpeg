// SPDX-License-Identifier: Apache-2.0
//! A first side through all and a second side of a stored distance.

use super::*;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeSideControls;

const FORM: Form = Form {
    extent: DesignExtrudeExtent::TwoSidedThroughAllDistance,
    ..DISTANCE
};

#[test]
fn the_distance_ends_the_second_side_against_the_profile_normal() {
    for (against, back, amount) in [
        (6.0, false, parameter(0)),
        (-6.0, false, parameter(0)),
        (6.0, true, negated(0)),
        (-6.0, true, negated(0)),
    ] {
        let form = Form {
            reversed: back,
            ..FORM
        };
        let stated = length(document(form), "AgainstDistance", against).stated();
        assert!(stated.complete(), "{against} {back}: {:?}", stated.losses);
        assert_eq!(reversed(&stated), Some(back), "{against}");
        assert_eq!(
            limits(&stated),
            (&Limit::Amount(amount), &Limit::ThroughAll),
            "{against} {back}"
        );
    }
}

#[test]
fn a_negative_first_distance_starts_the_through_all_side_with_a_loss() {
    const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeSideControlAssumed;
    let form = to(DesignExtrudeExtent::TwoSidedDistanceThroughAll);
    let ahead = length(document(form), "AlongDistance", 6.0).stated();
    assert!(!charged(&ahead, ASSUMED), "{:?}", ahead.losses);
    let stated = length(document(form), "AlongDistance", -6.0).stated();
    assert!(charged(&stated, ASSUMED), "{:?}", stated.losses);
    assert_eq!(reversed(&stated), Some(true));
    assert_eq!(
        limits(&stated),
        (&Limit::Amount(parameter(0)), &Limit::ThroughAll)
    );
}

/// With a control prefix the second side goes through all against the first side,
/// wherever this one ends.
#[test]
fn a_control_prefix_keeps_the_through_all_side_opposite_the_first_distance() {
    for (along, turned, amount) in [(-6.0, true, negated(0)), (6.0, false, parameter(0))] {
        let form = to(DesignExtrudeExtent::TwoSidedDistanceThroughAll);
        let mut document = length(document(form), "AlongDistance", along);
        document.records.design_parameter_scopes[0]
            .extrude_mut()
            .unwrap()
            .extrude_side_controls = Some(DesignExtrudeSideControls {
            second_prefix: 1,
            ..DesignExtrudeSideControls::default()
        });
        let stated = document.stated();
        assert_eq!(reversed(&stated), Some(turned));
        assert_eq!(
            limits(&stated),
            (&Limit::ThroughAll, &Limit::Amount(amount)),
            "{along}"
        );
    }
}

#[test]
fn an_absent_second_distance_leaves_the_through_all_side() {
    let stated = document(FORM).stated();
    assert!(!stated.marked && stated.lost("a distance of the extent"));
    assert_eq!(limits(&stated), (&Limit::Unread, &Limit::ThroughAll));
}

#[test]
fn each_side_tapers_by_its_own_angle_where_the_sides_are_opposite() {
    for (against, drafted) in [(6.0, true), (-6.0, false)] {
        let document = length(document(FORM), "AgainstDistance", against);
        let document = angle(document, "TaperAngle", 0.1);
        let stated = angle(document, "Side2TaperAngle", 0.2).stated();
        let draft = drafted.then(|| ExtrudeDraft {
            end: Some(negated(1)),
            start: Some(negated(2)),
            neutral: Some(DraftNeutral::Origin),
            holes: Some(HoleDraft::WithRegion),
            ..ExtrudeDraft::new()
        });
        assert_eq!(extrude(&stated).draft, draft, "{against}");
        assert_eq!(stated.lost("the taper"), !drafted, "{against}");
    }
}

#[test]
fn a_cut_reads_the_group_of_its_through_all_side_as_participants() {
    let form = Form {
        operation: DesignExtrudeOperation::Cut,
        ..FORM
    };
    let mut document = document(form).groups([group(1, 140, &[141], DesignOperandRole::ROLE_0X5)]);
    document.records.design_types = vec![design_type_row(BODY_GUID, 1, "Geometry", &[141])];
    let stated = length(document, "AgainstDistance", 6.0).stated();
    let Some(Boolean::Apply {
        op: BooleanOp::Cut,
        targets: Some(Targets::Selected(targets)),
    }) = &extrude(&stated).output.boolean
    else {
        panic!("expected selected cut targets")
    };
    assert_eq!(names(targets), [141]);
    assert!(!charged(
        &stated,
        F3dLossCode::FeatureExtrudeAuxiliarySelectionNative
    ));
}
