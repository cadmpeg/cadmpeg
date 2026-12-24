// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint2, UnitVector3};

use super::*;
use crate::records::feature::owner::DesignScopeOwner;
use crate::records::recipes::DesignComponentNamingSpace;

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;

fn to_target(reversed: bool) -> Form {
    Form {
        reversed,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    }
}

/// `document` with the work plane of record 40 at `z` mm, which the operand
/// records 131 and 141 select.
pub(super) fn with_plane(mut document: Document, z: f64) -> Document {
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

/// The travel runs from the profile plane to a parallel face, whatever the
/// stored reversal.
#[test]
fn a_target_face_gives_the_direction() {
    for (z, stored, expected) in [
        (8.0, false, false),
        (-8.0, false, true),
        (-8.0, true, true),
        (8.0, true, false),
    ] {
        for normal_reversed in [false, true] {
            let stated = over_face_at(z, to_target(stored), UP, normal_reversed)
                .groups([end(1, 120, 121)])
                .stated();
            assert_eq!(reversed(&stated), Some(expected), "{z} {stored}");
            assert!(!stated.noted(ASSUMED), "{z} {stored}");
        }
    }
}

/// The offset moves the end of the travel along the plane normal. An offset
/// that moves it across the start plane, or off it, is charged.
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
        (12.0, 0.0, true, false, false),
        (-12.0, 14.0, true, false, true),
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

/// The offset of a start at a selected face.
fn start_offset(stated: &Stated) -> Option<Dimension<Length>> {
    let Some(ExtrudeOrigin::Faces { offset, .. }) = &extrude(stated).origin else {
        panic!("expected a start face")
    };
    offset.clone()
}

/// A start face at z 8 and a target plane behind or ahead of it, also after the
/// start offset along the outward normal of the face. The neutral start offset
/// runs along the direction.
#[test]
fn a_selected_start_face_starts_the_travel() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_target(false)
    };
    for (z, normal_reversed, offset, expected, origin) in [
        (5.0, false, 0.0, true, None),
        (12.0, false, 0.0, false, None),
        (12.0, false, 6.0, true, Some(negated(0))),
        (12.0, true, 6.0, false, Some(negated(0))),
    ] {
        let document = with_plane(over_face(form, UP, normal_reversed), z).groups([
            faces(1, 120, 121, DesignExtrudeFaceRole::Start),
            end(2, 130, 131),
        ]);
        let stated = length(document, "ProfileOffset", offset).stated();
        assert_eq!(reversed(&stated), Some(expected), "{z} {offset}");
        assert!(!stated.noted(ASSUMED), "{z} {offset}");
        assert_eq!(start_offset(&stated), origin, "{z} {offset}");
    }
}

/// Turn the work plane that [`with_plane`] added at `z` about the x axis, so that
/// its normal is -Z.
fn turn_plane(document: &mut Document, z: f64) {
    let plane = document.records.design_parameter_scopes.last_mut().unwrap();
    plane.with_work_plane_transform(
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, z / 10.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
    );
}

/// A start plane at z 5 with the offset 2 along its normal, which is +Z or, where
/// it is turned, -Z. The target face at `z` gives the direction, and the start is
/// the moved plane for both directions. A plane of another component has no known
/// normal in the frame of the profile, and its offset is charged.
#[test]
fn a_start_plane_keeps_its_offset_when_the_target_turns_the_direction() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_target(false)
    };
    for (z, turned, other, expected, height) in [
        (-10.0, false, false, true, 7.0),
        (12.0, false, false, false, 7.0),
        (6.0, false, false, true, 7.0),
        (-10.0, true, false, true, 3.0),
        (4.0, true, false, false, 3.0),
        (-10.0, false, true, false, 7.0),
    ] {
        let mut document = with_plane(over_face_at(z, form, UP, false), 5.0).groups([
            faces(1, 130, 131, DesignExtrudeFaceRole::Start),
            end(2, 120, 121),
        ]);
        if turned {
            turn_plane(&mut document, 5.0);
        }
        if other {
            let plane = document.records.design_parameter_scopes.last_mut().unwrap();
            plane.product_owner = Some(DesignScopeOwner::Document);
        }
        let stated = length(document, "ProfileOffset", 2.0).stated();
        let case = format!("{z} {turned} {other}");
        assert_eq!(reversed(&stated), Some(expected), "{case}");
        assert_eq!(stated.noted(ASSUMED), other, "{case}");
        let Some(ExtrudeOrigin::Plane(plane)) = &extrude(&stated).origin else {
            panic!("expected a start plane")
        };
        let start = plane.resolved.as_ref().unwrap().origin.get().z;
        assert!((start - height).abs() < 1e-9, "{case}");
        assert_eq!(
            stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed),
            other,
            "{case}"
        );
    }
}

/// A start face at z 8 with the offset 2 along its outward normal +Z, a target
/// plane at z 5, and a body face as the profile.
#[test]
fn a_start_face_of_a_face_profile_keeps_its_offset() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_target(false)
    };
    let document = with_plane(over_face(form, UP, false), 5.0).groups([
        faces(1, 120, 121, DesignExtrudeFaceRole::Start),
        end(2, 130, 131),
    ]);
    let stated = length(of_face(document, false, 28), "ProfileOffset", 2.0).stated();
    assert_eq!(reversed(&stated), Some(true));
    assert!(!stated.noted(ASSUMED));
    assert_eq!(start_offset(&stated), Some(negated(0)));
    assert!(!stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed));
}

/// A start plane and a target plane with offsets along their normals are read
/// against the normal of a body face that is the profile.
#[test]
fn the_offsets_of_planes_take_the_normal_of_a_face_profile() {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..to_target(false)
    };
    for (down, charged) in [(false, false), (true, true)] {
        let document = with_plane(over_face(form, UP, false), 5.0).groups([
            faces(1, 130, 131, DesignExtrudeFaceRole::Start),
            end(2, 120, 121),
        ]);
        let stated = length(of_face(document, down, 28), "ProfileOffset", 2.0).stated();
        assert!(matches!(
            extrude(&stated).origin,
            Some(ExtrudeOrigin::Plane(_))
        ));
        assert!(!stated.noted(F3dLossCode::FeatureExtrudeStartOffsetDirectionAssumed));
        let document =
            with_plane(over_face(to_target(false), UP, false), 5.0).groups([end(1, 130, 131)]);
        let stated = length(of_face(document, down, 28), "Side1Offset", 2.0).stated();
        assert_eq!(
            stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed),
            charged,
            "{down}"
        );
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

/// A sketch without a known scope has the component of the extrusion where the
/// document has one component. In a document of several, the target gives no
/// direction.
#[test]
fn a_target_gives_no_direction_to_a_sketch_of_an_unknown_component() {
    for (components, sketch, known) in [
        (&[4][..], None, true),
        (&[4, 9][..], None, false),
        (&[4, 9][..], Some(50), false),
    ] {
        for plane in [false, true] {
            let target = if plane {
                end(1, 130, 131)
            } else {
                end(1, 120, 121)
            };
            let document = over_face_at(-8.0, to_target(false), UP, false);
            let mut document = with_plane(document, -8.0).groups([target]);
            document.records.design_sketch_placements[0].scope_record_index = sketch;
            document.records.design_component_naming_spaces =
                components.iter().copied().map(naming_space).collect();
            let stated = document.stated();
            assert_eq!(reversed(&stated), Some(known), "{components:?} {plane}");
            assert_eq!(stated.noted(ASSUMED), !known, "{components:?} {plane}");
        }
    }
}

fn naming_space(component: u64) -> DesignComponentNamingSpace {
    DesignComponentNamingSpace {
        id: format!("{STREAM}:design-component-naming-space#{component}"),
        byte_offset: 0,
        component_record_index: component,
        context_uuid: format!("aaaaaaaa-bbbb-4ccc-8ddd-00000000000{component}")
            .try_into()
            .unwrap(),
        context_uuid_offset: 0,
        name: None,
        name_offset: None,
        body_context: None,
    }
}

/// The span runs between the two target planes. The first target ends it where
/// the start lies between them, and the farther one where both lie on one side of
/// the start. A set reversal against the direction from the second target to the
/// first is charged, and so are offsets that change the order of the targets. The
/// sign of a face offset is charged with the direction.
#[test]
fn two_target_planes_give_the_direction() {
    for (first, second, offset, stored, expected, first_ends, assumed) in [
        (12.0, -7.0, 0.0, false, false, true, false),
        (12.0, -7.0, -1.0, false, false, true, false),
        (12.0, -7.0, -14.0, false, true, false, true),
        (2.0, 1.0, -2.0, false, true, true, true),
        (12.0, -7.0, 0.0, true, false, true, true),
        (-7.0, 12.0, 0.0, false, true, true, false),
        (-7.0, 12.0, 0.0, true, true, true, false),
        (12.0, 5.0, 0.0, false, false, true, false),
        (5.0, 12.0, 0.0, false, false, false, false),
        (5.0, 12.0, 1.0, false, false, false, false),
        (-5.0, -12.0, 0.0, false, true, false, false),
        (12.0, 12.0, 0.0, false, false, true, true),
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
            let case = format!("{first} {second} {offset} {stored}");
            assert_eq!(reversed(&stated), Some(expected), "{case}");
            assert_eq!(stated.noted(ASSUMED), assumed, "{case}");
            assert_eq!(
                stated.noted(F3dLossCode::FeatureExtrudeTargetOffsetAssumed),
                assumed && offset != 0.0,
                "{case}"
            );
            let (start, end) = limits(&stated);
            let (face, plane) = if first_ends {
                (end, start)
            } else {
                (start, end)
            };
            assert_eq!(names(target(face).0), [121], "{case}");
            assert!(matches!(plane, Limit::ToPlane(_)), "{case}");
        }
    }
}

const SHAPE: F3dLossCode = F3dLossCode::FeatureExtrudeSameSideShapeAssumed;

/// A new body from the profile plane to a target face at `first` mm and a target
/// plane at `second` mm.
fn to_two_targets(first: f64, second: f64) -> Document {
    let form = to(DesignExtrudeExtent::TwoSidedToFaces);
    with_plane(over_face_at(first, form, UP, false), second)
        .groups([end(1, 120, 121), end(2, 130, 131)])
}

/// The heights of two targets, whether the first one ends the span, and whether
/// both lie on one side of the start.
const TWO_TARGETS: [(f64, f64, bool, bool); 6] = [
    (12.0, 5.0, true, true),
    (5.0, 12.0, false, true),
    (-12.0, -5.0, true, true),
    (-5.0, -12.0, false, true),
    (12.0, -7.0, true, false),
    (-7.0, 12.0, true, false),
];

/// The taper of each side goes to the limit at the target of that side. Where
/// both targets lie on one side of the start, this reading is charged.
#[test]
fn the_taper_of_a_side_follows_its_target() {
    for (first, second, first_ends, same) in TWO_TARGETS {
        for tapers in [[0.1, 0.2], [0.1, 0.0], [0.0, 0.2]] {
            let document = to_two_targets(first, second);
            let document = angle(document, "TaperAngle", tapers[0]);
            let stated = angle(document, "Side2TaperAngle", tapers[1]).stated();
            let case = format!("{first} {second} {tapers:?}");
            let stored = |side: usize| (tapers[side] != 0.0).then(|| negated(side));
            let [end, start] = if first_ends { [0, 1] } else { [1, 0] };
            assert_eq!(
                extrude(&stated).draft,
                Some(ExtrudeDraft {
                    end: stored(end),
                    start: stored(start),
                    neutral: Some(DraftNeutral::Origin),
                    holes: Some(HoleDraft::WithRegion),
                }),
                "{case}"
            );
            assert!(!stated.lost("the taper"), "{case}");
            assert!(!stated.noted(ASSUMED), "{case}");
            assert_eq!(stated.noted(SHAPE), same, "{case}");
        }
    }
}

/// The wall of each side goes to the limit at the target of that side. Where
/// both targets lie on one side of the start, this reading is charged.
#[test]
fn the_wall_of_a_side_follows_its_target() {
    for (first, second, first_ends, same) in TWO_TARGETS {
        let mut document = to_two_targets(first, second);
        let stored = document.records.design_parameter_scopes[0]
            .extrude_mut()
            .unwrap();
        stored.extrude_walls = Some(DesignExtrudeWalls {
            thin: true,
            thin_offset: 0,
            sides: [20, 30].map(
                |owner| crate::records::feature::extrude::DesignExtrudeWall {
                    location: DesignExtrudeWallLocation::Center,
                    location_offset: 0,
                    owner: Some(owner),
                },
            ),
        });
        let document = wall(document, "Side1WallThickness", 20, 1.0);
        let stated = wall(document, "Side2WallThickness", 30, 2.0).stated();
        let case = format!("{first} {second}");
        let [end, start] = if first_ends { [0, 1] } else { [1, 0] };
        assert_eq!(
            body(&stated),
            Some(&BodyForm::Thin(ThinWall {
                start: Some(Thickness::Symmetric(parameter(start))),
                ..ThinWall::new(Thickness::Symmetric(parameter(end)))
            })),
            "{case}"
        );
        assert!(!stated.lost("the wall thickness"), "{case}");
        assert!(!stated.noted(ASSUMED), "{case}");
        assert_eq!(stated.noted(SHAPE), same, "{case}");
    }
}

/// Two targets on one side of the start of a solid without a taper state no
/// shape that is assumed.
#[test]
fn a_straight_solid_to_two_targets_charges_no_shape() {
    for (first, second, _, _) in TWO_TARGETS {
        let stated = to_two_targets(first, second).stated();
        assert_eq!(extrude(&stated).draft, None);
        assert_eq!(body(&stated), Some(&BodyForm::Solid));
        assert!(!stated.noted(SHAPE), "{first} {second}");
    }
}

/// Two targets that are not both read as planes parallel to the profile plane
/// keep the stored direction reversal.
#[test]
fn two_targets_without_a_place_keep_the_stored_reversal() {
    let inclined = Vector3::new(0.8, 0.0, 0.6);
    for stored in [false, true] {
        let form = Form {
            reversed: stored,
            ..to(DesignExtrudeExtent::TwoSidedToFaces)
        };
        let stated = with_plane(over_face_at(12.0, form, inclined, false), -7.0)
            .groups([end(1, 120, 121), end(2, 130, 131)])
            .stated();
        assert_eq!(reversed(&stated), Some(stored));
        assert!(stated.noted(ASSUMED));
        assert_eq!(names(target(limits(&stated).1).0), [121]);
    }
}

/// `document` with a circle of radius 4 mm as the one curve of its profile
/// sketch.
fn with_circle(mut document: Document, centre: [f64; 2]) -> Document {
    add_sketch(&mut document);
    let frame = FrameValue {
        origin: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)).unwrap(),
        x_axis: UnitVector3::X_AXIS,
        y_axis: UnitVector3::Y_AXIS,
        z_axis: UnitVector3::Z_AXIS,
    };
    document.sketches.records[0].plane =
        SketchPlane::Placed(Box::new(Construction::new(Vec::new(), Some(frame))));
    document.sketches.entities[0].definition = EntityDefinition::Free(PlanarCurve::Circle {
        center: FinitePoint2::new(Point2::new(centre[0], centre[1])).unwrap(),
        radius: PositiveLength::new(4.0).unwrap(),
    });
    document
}

/// The plane through (0, 0, z) with the normal (0.6, 0, 0.8) falls by 0.75 mm for
/// each mm along x. The whole circle meets it on one side of the profile plane,
/// or the stored reversal gives the direction.
#[test]
fn an_inclined_target_gives_the_direction_where_the_whole_profile_meets_it() {
    let inclined = Vector3::new(0.6, 0.0, 0.8);
    for (z, x, expected) in [
        (-8.0, 0.0, Some(true)),
        (8.0, 0.0, Some(false)),
        (8.0, 20.0, Some(true)),
        (8.0, 14.0, None),
        (2.0, 0.0, None),
    ] {
        for (stored, turned) in [(false, false), (true, false), (false, true), (true, true)] {
            let document = over_face_at(z, to_target(stored), inclined, turned);
            let stated = with_circle(document, [x, 0.0])
                .groups([end(1, 120, 121)])
                .stated();
            assert_eq!(
                reversed(&stated),
                Some(expected.unwrap_or(stored)),
                "{z} {x} {stored}"
            );
            assert_eq!(stated.noted(ASSUMED), expected.is_none(), "{z} {x}");
        }
    }
}

/// The offset 1 of an inclined target face counts along the direction that the
/// place of the face gives.
#[test]
fn the_offset_of_an_inclined_target_counts_along_its_direction() {
    let inclined = Vector3::new(0.6, 0.0, 0.8);
    for (z, turned, expected) in [
        (8.0, false, parameter(0)),
        (8.0, true, negated(0)),
        (-8.0, false, negated(0)),
        (-8.0, true, parameter(0)),
    ] {
        let document = over_face_at(z, to_target(false), inclined, turned);
        let document = with_circle(document, [0.0, 0.0]).groups([end(1, 120, 121)]);
        let stated = length(document, "Side1Offset", 1.0).stated();
        assert_eq!(
            target(limits(&stated).1).1,
            Some(&LimitOffset::Distance(expected)),
            "{z} {turned}"
        );
        for code in [ASSUMED, F3dLossCode::FeatureExtrudeTargetOffsetAssumed] {
            assert!(!stated.noted(code), "{z} {turned}");
        }
    }
}

/// A construction curve bounds no profile, and a sketch without another curve
/// gives no place.
#[test]
fn a_construction_curve_does_not_place_the_profile() {
    let inclined = Vector3::new(0.6, 0.0, 0.8);
    let document = over_face_at(-8.0, to_target(false), inclined, false);
    let mut document = with_circle(document, [0.0, 0.0]).groups([end(1, 120, 121)]);
    document.sketches.entities[0].construction = Some(true);
    let stated = document.stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(ASSUMED));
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
