// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::owner::DesignScopeOwner;

/// The code that charges a target offset whose direction is open.
const CHARGE: F3dLossCode = F3dLossCode::FeatureExtrudeTargetOffsetAssumed;
/// The code that charges the direction to a target that is not known to lie
/// ahead of the start.
const DIRECTION: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;

/// An extrusion of the sketch on the xy plane to `offset` mm past the face at
/// z = 8 mm with the outward normal +Z.
fn past_face(form: Form, offset: f64) -> Document {
    let document = over_face(form, UP, false).groups([end(1, 120, 121)]);
    length(document, "Side1Offset", offset)
}

/// The face and the face with its offset lie ahead of the start, or the offset
/// and the direction are charged.
#[test]
fn an_offset_target_that_ends_behind_the_start_is_charged() {
    for (offset, charge) in [(2.0, false), (-7.0, false), (-8.0, true), (-9.0, true)] {
        let stated = past_face(to(DesignExtrudeExtent::OneSidedToFace), offset).stated();
        assert_eq!(stated.noted(CHARGE), charge, "{offset}");
        assert_eq!(stated.noted(DIRECTION), charge, "{offset}");
        assert_eq!(
            target(limits(&stated).1).1,
            Some(&LimitOffset::Distance(parameter(0)))
        );
    }
    let form = Form {
        reversed: true,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    assert!(!past_face(form, 0.0).stated().noted(CHARGE));
}

/// The neutral direction takes the stored direction reversal. It is charged
/// unless the target is a plane parallel to the profile plane and lies ahead of
/// the start in that direction.
#[test]
fn the_direction_to_a_target_that_does_not_lie_ahead_is_charged() {
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for (back, normal, charge) in [
        (false, UP, false),
        (true, UP, true),
        (false, inclined, true),
        (true, inclined, true),
    ] {
        let form = Form {
            reversed: back,
            ..to(DesignExtrudeExtent::OneSidedToFace)
        };
        for normal_reversed in [false, true] {
            let stated = over_face(form, normal, normal_reversed)
                .groups([end(1, 120, 121)])
                .stated();
            assert_eq!(reversed(&stated), Some(back), "{back} {normal:?}");
            assert_eq!(stated.noted(DIRECTION), charge, "{back} {normal:?}");
        }
    }
    let form = to(DesignExtrudeExtent::OneSidedToFace);
    let mut absent = over_face(form, UP, false);
    absent.records.design_face_operands[0].resolved_face_slots = Vec::new();
    for (case, document) in [
        ("an unresolved face", absent.groups([end(1, 120, 121)])),
        (
            "no profile sketch",
            document(form).groups([end(1, 120, 121)]),
        ),
        ("no target", over_face(form, UP, false)),
    ] {
        let stated = document.stated();
        assert_eq!(reversed(&stated), Some(false), "{case}");
        assert!(stated.noted(DIRECTION), "{case}");
    }
    let distance = length(document(DISTANCE), "AlongDistance", 8.0).stated();
    assert!(!distance.noted(DIRECTION));
}

/// The frame of a construction plane of another component is not the frame of
/// the profile.
#[test]
fn a_target_plane_of_another_component_does_not_lie_ahead() {
    for other in [false, true] {
        let mut plane = work_plane(40);
        plane.with_work_plane_transform(
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.8],
                [0.0, 0.0, 0.0, 1.0],
            ]
            .try_into()
            .unwrap(),
        );
        if other {
            plane.product_owner = Some(DesignScopeOwner::Document);
        }
        let mut document = over_face(to(DesignExtrudeExtent::OneSidedToFace), UP, false)
            .groups([end(1, 130, 131)])
            .entities([entity(131, 39, None)]);
        document.records.design_parameter_scopes.push(plane);
        let stated = length(document, "Side1Offset", 2.0).stated();
        assert!(matches!(limits(&stated).1, Limit::ToPlane(_)));
        for code in [CHARGE, DIRECTION] {
            assert_eq!(stated.noted(code), other, "{code:?}");
        }
    }
}

#[test]
fn a_target_lies_ahead_of_the_offset_profile_plane() {
    let form = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    for (start, charge) in [(6.0, false), (-3.0, false), (8.0, true), (12.0, true)] {
        let stated = length(past_face(form, 2.0), "ProfileOffset", start).stated();
        assert_eq!(stated.noted(CHARGE), charge, "{start}");
        assert_eq!(stated.noted(DIRECTION), charge, "{start}");
    }
    assert!(past_face(form, 2.0).stated().noted(CHARGE));
}

/// The second side is measured against the first. A signed distance with a
/// stored reversal leaves the direction of both unknown.
#[test]
fn the_second_side_measures_its_target_against_the_first() {
    for (reversed, distance, charge) in
        [(false, 5.0, true), (false, -5.0, false), (true, -5.0, true)]
    {
        let form = Form {
            reversed,
            ..to(DesignExtrudeExtent::TwoSidedDistanceToFace)
        };
        let document = over_face(form, UP, false).groups([end(1, 120, 121)]);
        let document = length(document, "AlongDistance", distance);
        let stated = length(document, "Side2Offset", 2.0).stated();
        assert_eq!(stated.noted(CHARGE), charge, "{reversed} {distance}");
        assert!(target(limits(&stated).0).1.is_some());
    }
}

/// A start face at z = 8 mm, moved to z = 10 mm by its offset.
#[test]
fn a_start_offset_without_a_stated_direction_is_charged() {
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for normal in [UP, inclined] {
        for reversed in [false, true] {
            let form = Form {
                start: DesignExtrudeStart::FromFace,
                reversed,
                ..DISTANCE
            };
            let start = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
            let document = over_face(form, normal, false).groups([start]);
            let document = length(document, "ProfileOffset", 2.0);
            let stated = length(document, "AlongDistance", 8.0).stated();
            assert_eq!(
                stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed),
                reversed
            );
        }
    }
}
