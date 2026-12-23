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

/// The travel runs from the profile plane to a parallel face where the stored
/// reversal is not set. A set reversal stays, and is charged where the face lies
/// ahead of the profile plane.
#[test]
fn a_target_face_gives_the_direction() {
    for (z, stored, expected, assumed) in [
        (8.0, false, false, false),
        (-8.0, false, true, false),
        (-8.0, true, true, false),
        (8.0, true, true, true),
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

/// The offset moves the end of the travel along the plane normal. An offset
/// that moves it across the start plane, or off it, is charged. A set reversal
/// stays.
#[test]
fn a_target_plane_gives_the_direction_with_its_offset() {
    for (z, offset, stored, expected, assumed) in [
        (12.0, 0.0, false, false, false),
        (-12.0, 0.0, false, true, false),
        (-12.0, 2.0, false, true, false),
        (-12.0, -2.0, false, true, false),
        (-12.0, 14.0, false, false, true),
        (12.0, -14.0, false, true, true),
        (0.0, 2.0, false, false, true),
        (-12.0, 14.0, true, true, true),
        (12.0, -14.0, true, true, true),
    ] {
        let document =
            with_plane(over_face(to_target(stored), UP, false), z).groups([end(1, 130, 131)]);
        let stated = length(document, "Side1Offset", offset).stated();
        assert_eq!(reversed(&stated), Some(expected), "{z} {offset} {stored}");
        assert_eq!(stated.noted(ASSUMED), assumed, "{z} {offset} {stored}");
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
        let keeps = |case: &str, document: Document| {
            let stated = document.stated();
            assert_eq!(reversed(&stated), Some(stored), "{case}");
            assert!(stated.noted(ASSUMED), "{case}");
        };
        keeps("inclined", face(over_face_at(-8.0, form, inclined, false)));
        keeps(
            "in the start plane",
            face(over_face_at(0.0, form, UP, false)),
        );
        keeps("unresolved", face(absent));
        keeps("no profile sketch", face(document(form)));
        keeps("no target", over_face(form, UP, false));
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

/// The extrusion and the target plane share a component that is not the one of
/// the profile sketch.
#[test]
fn a_profile_sketch_of_another_component_gives_no_direction() {
    let mut document =
        with_plane(over_face(to_target(false), UP, false), -12.0).groups([end(1, 130, 131)]);
    let [extrusion, plane] = &mut document.records.design_parameter_scopes[..] else {
        panic!("expected the extrusion and the plane")
    };
    extrusion.product_owner = Some(DesignScopeOwner::Document);
    plane.product_owner = Some(DesignScopeOwner::Document);
    let mut sketch = work_plane(50);
    sketch.product_owner = None;
    document.records.design_parameter_scopes.push(sketch);
    document.records.design_sketch_placements[0].scope_record_index = Some(50);
    assert!(document.stated().noted(ASSUMED));
}

/// The plane faces of the input state are in the frame of the component of the
/// extrusion, which the profile sketch of another component does not share.
#[test]
fn a_target_face_gives_no_direction_to_a_sketch_of_another_component() {
    for (shared, expected) in [(true, true), (false, false)] {
        let mut document =
            over_face_at(-8.0, to_target(false), UP, false).groups([end(1, 120, 121)]);
        document.records.design_parameter_scopes[0].product_owner =
            Some(DesignScopeOwner::Document);
        let mut sketch = work_plane(50);
        sketch.product_owner = shared.then_some(DesignScopeOwner::Document);
        document.records.design_parameter_scopes.push(sketch);
        document.records.design_sketch_placements[0].scope_record_index = Some(50);
        let stated = document.stated();
        assert_eq!(reversed(&stated), Some(expected));
        assert_eq!(stated.noted(ASSUMED), !shared);
    }
}

/// Two targets keep the stored direction reversal. It is charged unless the
/// first target lies ahead of the start in that direction and the second behind
/// it, with and without their offsets.
#[test]
fn two_targets_that_do_not_lie_on_their_sides_are_charged() {
    for (first, second, offset, stored, assumed) in [
        (12.0, -7.0, 0.0, false, false),
        (12.0, -7.0, -1.0, false, false),
        (12.0, -7.0, -14.0, false, true),
        (12.0, -7.0, 0.0, true, true),
        (-8.0, 12.0, 0.0, false, true),
        (-8.0, 12.0, 0.0, true, false),
        (12.0, 5.0, 0.0, false, true),
    ] {
        for extent in [
            DesignExtrudeExtent::TwoSidedToFaces,
            DesignExtrudeExtent::TwoSidedToTargetsOptionZero,
            DesignExtrudeExtent::TwoSidedToTargetsOptionTwo,
        ] {
            let form = Form {
                reversed: stored,
                ..to(extent)
            };
            let document = with_plane(over_face_at(first, form, UP, false), second)
                .groups([end(1, 120, 121), end(2, 130, 131)]);
            let stated = length(document, "Side1Offset", offset).stated();
            assert_eq!(reversed(&stated), Some(stored), "{first} {second}");
            assert_eq!(
                stated.noted(ASSUMED),
                assumed,
                "{first} {second} {offset} {stored}"
            );
        }
    }
}

/// A target on one side and another extent on the other: the target of the first
/// side lies ahead of the start and the target of the second side behind it, or
/// the direction is charged. The sign of a first-side distance gives the
/// direction.
#[test]
fn one_target_that_does_not_lie_on_its_side_is_charged() {
    use DesignExtrudeExtent as Extent;
    for (extent, distance, z, stored, expected, assumed) in [
        (
            Extent::TwoSidedTargetToDistanceOptionZero,
            5.0,
            8.0,
            false,
            false,
            false,
        ),
        (
            Extent::TwoSidedTargetToDistanceOptionZero,
            5.0,
            -8.0,
            false,
            false,
            true,
        ),
        (
            Extent::TwoSidedTargetToDistanceOptionZero,
            5.0,
            -8.0,
            true,
            true,
            false,
        ),
        (
            Extent::TwoSidedThroughAllToFace,
            0.0,
            -8.0,
            false,
            false,
            false,
        ),
        (
            Extent::TwoSidedThroughAllToFace,
            0.0,
            8.0,
            false,
            false,
            true,
        ),
        (
            Extent::TwoSidedThroughAllToFace,
            0.0,
            8.0,
            true,
            true,
            false,
        ),
        (
            Extent::TwoSidedDistanceToFace,
            5.0,
            -8.0,
            false,
            false,
            false,
        ),
        (Extent::TwoSidedDistanceToFace, 5.0, 8.0, false, false, true),
        (
            Extent::TwoSidedDistanceToFace,
            -5.0,
            8.0,
            false,
            true,
            false,
        ),
        (
            Extent::TwoSidedDistanceToFace,
            -5.0,
            -8.0,
            false,
            true,
            true,
        ),
        (
            Extent::TwoSidedDistanceToFaceControlOne,
            5.0,
            -8.0,
            false,
            false,
            false,
        ),
        (
            Extent::TwoSidedDistanceToFaceControlOne,
            5.0,
            8.0,
            false,
            false,
            true,
        ),
    ] {
        let form = Form {
            reversed: stored,
            ..to(extent)
        };
        let document = over_face_at(z, form, UP, false).groups([end(1, 120, 121)]);
        let stated = length(document, "AlongDistance", distance).stated();
        assert_eq!(
            reversed(&stated),
            Some(expected),
            "{extent:?} {distance} {z}"
        );
        assert_eq!(stated.noted(ASSUMED), assumed, "{extent:?} {distance} {z}");
    }
}

/// `document` with the plane face of slot 9 at z 0 as its profile in place of
/// the sketch. The outward normal of the face is +Z, or -Z where `down`. The
/// operation field lies at scope offset `operation`.
fn of_face(mut document: Document, down: bool, operation: u64) -> Document {
    let scope = &mut document.records.design_parameter_scopes[0];
    let at = scope.byte_offset() + operation;
    let stored = scope.extrude_mut().unwrap();
    stored.extrude_profile = None;
    let Some(DesignExtrudePrologue::ReferenceAware {
        operation_offset, ..
    }) = &mut stored.extrude_prologue
    else {
        panic!("reference-aware prologue")
    };
    *operation_offset = at;
    let across = Vector3::new(0.0, 1.0, 0.0);
    let plane = PlaneSurface::try_new(Point3::new(0.0, 0.0, 0.0), UP, across).unwrap();
    scope.input_states[0].entities.push(DesignInputEntity {
        entity: DesignGroupEntity::Face,
        slot: 9,
        witness: Witness {
            surface: Some(InlineSurface::Plane(plane)),
            ..Witness::default()
        },
        reversed: down,
        plain_edge: false,
    });
    document
        .records
        .design_face_operands
        .push(face_operand(101, 9));
    document
}

/// The outward normal of a profile face is the profile normal where the
/// prologue states it. Where it does not, the byte gives the direction.
#[test]
fn a_profile_face_gives_the_profile_plane() {
    for (z, down, operation, expected, assumed) in [
        (8.0, false, 28, false, false),
        (-8.0, false, 28, true, false),
        (8.0, true, 28, true, false),
        (-8.0, true, 28, false, false),
        (-8.0, false, 20, false, true),
    ] {
        let document = over_face_at(z, to_target(false), UP, false).groups([end(1, 120, 121)]);
        let stated = of_face(document, down, operation).stated();
        assert_eq!(reversed(&stated), Some(expected), "{z} {down} {operation}");
        assert_eq!(stated.noted(ASSUMED), assumed, "{z} {down} {operation}");
    }
}
