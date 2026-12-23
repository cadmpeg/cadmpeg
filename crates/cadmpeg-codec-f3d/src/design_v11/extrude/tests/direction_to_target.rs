// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::owner::DesignScopeOwner;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;

fn to_target(reversed: bool) -> Form {
    Form {
        reversed,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    }
}

/// `document` with the work plane of record 40 at `z` mm, which the operand
/// records 131 and 141 select.
fn with_plane(mut document: Document, z: f64) -> Document {
    let mut plane = work_plane(40);
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z / 10.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
    document.records.design_parameter_scopes.push(plane);
    document.entities([entity(131, 39, None), entity(141, 39, None)])
}

/// The travel runs from the profile plane to a parallel face. A stored reversal
/// that disagrees with it is charged where it is set.
#[test]
fn a_target_face_gives_the_direction() {
    for (z, stored, expected, assumed) in [
        (8.0, false, false, false),
        (-8.0, false, true, false),
        (-8.0, true, true, false),
        (8.0, true, false, true),
    ] {
        for normal_reversed in [false, true] {
            let stated = over_face_at(z, to_target(stored), UP, normal_reversed)
                .groups([end(1, 120, 121)])
                .stated();
            assert_eq!(reversed(&stated), Some(expected), "{z} {stored}");
            assert_eq!(stated.noted(ASSUMED), assumed, "{z} {stored}");
        }
    }
}

/// The offset moves the end of the travel along the plane normal.
#[test]
fn a_target_plane_gives_the_direction_with_its_offset() {
    for (z, offset, expected) in [
        (12.0, 0.0, false),
        (-12.0, 0.0, true),
        (-12.0, 2.0, true),
        (-12.0, -2.0, true),
        (-12.0, 14.0, false),
    ] {
        let document =
            with_plane(over_face(to_target(false), UP, false), z).groups([end(1, 130, 131)]);
        let stated = length(document, "Side1Offset", offset).stated();
        assert_eq!(reversed(&stated), Some(expected), "{z} {offset}");
        assert!(!stated.noted(ASSUMED), "{z} {offset}");
        assert!(matches!(limits(&stated).1, Limit::ToPlane(_)));
    }
}

/// The travel starts at the start plane: the target face at z 8 is ahead of the
/// profile plane and behind a start at z 12. The neutral start offset runs
/// along the direction.
#[test]
fn a_target_behind_an_offset_start_reverses_the_direction() {
    let form = Form {
        start: DesignExtrudeStart::OffsetProfilePlane,
        ..to_target(false)
    };
    for (offset, expected, origin) in [(3.0, false, parameter(0)), (12.0, true, negated(0))] {
        let document = over_face(form, UP, false).groups([end(1, 120, 121)]);
        let stated = length(document, "ProfileOffset", offset).stated();
        assert_eq!(reversed(&stated), Some(expected), "{offset}");
        assert!(!stated.noted(ASSUMED), "{offset}");
        assert_eq!(
            extrude(&stated).origin,
            Some(ExtrudeOrigin::Offset(origin)),
            "{offset}"
        );
    }
    let unread = over_face(form, UP, false).groups([end(1, 120, 121)]);
    assert!(unread.stated().noted(ASSUMED));
}

/// A start face at z 8 and a target plane behind or ahead of it, also after the
/// start offset along the outward normal of the face.
#[test]
fn a_selected_start_face_starts_the_travel() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_target(false)
    };
    for (z, normal_reversed, offset, expected) in [
        (5.0, false, 0.0, true),
        (12.0, false, 0.0, false),
        (12.0, false, 6.0, true),
        (12.0, true, 6.0, false),
    ] {
        let document = with_plane(over_face(form, UP, normal_reversed), z).groups([
            faces(1, 120, 121, DesignExtrudeFaceRole::Start),
            end(2, 130, 131),
        ]);
        let stated = length(document, "ProfileOffset", offset).stated();
        assert_eq!(reversed(&stated), Some(expected), "{z} {offset}");
        assert!(!stated.noted(ASSUMED), "{z} {offset}");
    }
}

/// A target that is no plane parallel to the profile plane, one in the start
/// plane, and one that does not read keep the stored direction reversal.
#[test]
fn a_target_that_gives_no_direction_keeps_the_stored_reversal() {
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for stored in [false, true] {
        let form = to_target(stored);
        let face = |document: Document| document.groups([end(1, 120, 121)]);
        let mut absent = over_face(form, UP, false);
        absent.records.design_face_operands[0].resolved_face_slots = Vec::new();
        for (case, document) in [
            ("inclined", face(over_face_at(-8.0, form, inclined, false))),
            (
                "in the start plane",
                face(over_face_at(0.0, form, UP, false)),
            ),
            ("unresolved", face(absent)),
            ("no profile sketch", face(document(form))),
            ("no target", over_face(form, UP, false)),
        ] {
            let stated = document.stated();
            assert_eq!(reversed(&stated), Some(stored), "{case}");
            assert!(stated.noted(ASSUMED), "{case}");
        }
    }
}

/// The frame of a plane of another component is not the frame of the profile.
#[test]
fn a_target_plane_of_another_component_gives_no_direction() {
    for (owned, expected) in [(false, true), (true, false)] {
        let mut document =
            with_plane(over_face(to_target(false), UP, false), -12.0).groups([end(1, 130, 131)]);
        if owned {
            let plane = document.records.design_parameter_scopes.last_mut().unwrap();
            plane.product_owner = Some(DesignScopeOwner::Document);
        }
        let stated = document.stated();
        assert_eq!(reversed(&stated), Some(expected));
        assert_eq!(stated.noted(ASSUMED), owned);
    }
}

/// The two sides of a two-sided extrusion keep the stored direction reversal.
#[test]
fn two_targets_keep_the_stored_reversal() {
    for stored in [false, true] {
        let form = Form {
            reversed: stored,
            ..to(DesignExtrudeExtent::TwoSidedToFaces)
        };
        let stated = with_plane(over_face_at(-8.0, form, UP, false), 12.0)
            .groups([end(1, 120, 121), end(2, 130, 131)])
            .stated();
        assert_eq!(reversed(&stated), Some(stored));
        assert!(!stated.noted(ASSUMED));
    }
}
