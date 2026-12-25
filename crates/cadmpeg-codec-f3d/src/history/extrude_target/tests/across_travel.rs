// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::test_support::component_naming_space;
use crate::history::extrude_target::across_travel::ProfileSources;
use crate::records::feature::extrude::{
    DesignExtrudeExtent, DesignExtrudePrologue, DesignExtrudeStart,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use crate::records::identity::Located;
use crate::records::sketch_placement::SketchPlacementMatrix;
use crate::records::topology::construction::{
    DesignConstructionOperandFlag, DesignConstructionOperandTransform,
    DesignConstructionOperandTransformDraft,
};
use crate::test_support::extrusion::{distance, profile_group, prologue};
use crate::test_support::region_selection::sketch_placement;

const SELECTED: i64 = 3465;
const X: Vector3 = Vector3 {
    x: 1.0,
    y: 0.0,
    z: 0.0,
};
const Z: Vector3 = Vector3 {
    x: 0.0,
    y: 0.0,
    z: 1.0,
};

/// Select [`SELECTED`] without a name in the history, on a plane with `normal`.
fn select(operand: &mut DesignFaceOperand, before: &mut AsmHistoricalTopology, normal: Vector3) {
    operand.recipe_references.clear();
    operand.resolved_active_face = None;
    operand.resolved_face_slots = vec![SELECTED];
    plane_of(before, SELECTED).normal = normal;
}

#[track_caller]
fn assert_refused(slots: &[i64], losses: &[LossNote]) {
    assert!(slots.is_empty());
    let [loss] = losses else {
        panic!("expected one loss: {losses:?}")
    };
    assert_eq!(loss.code.local_code(), "feature.extrude-target-disputed");
    assert!(loss.message.contains("parallel to the travel"));
}

/// The travel runs along z, so it never crosses a plane with a normal along x.
#[test]
fn a_face_in_a_plane_along_the_travel_ends_no_side() {
    for (offset, reversed, active) in [
        (0.0, false, false),
        (0.0, true, false),
        (2.0, false, false),
        (0.0, false, true),
    ] {
        let (target, slots, losses) =
            run_steps(false, (30.0, None), false, |extrusion, operand, before| {
                extrusion.travel.reversed = Some(reversed);
                extrusion.travel.sides = to_face(offset);
                select(operand, before, X);
                if active {
                    operand.resolved_face_slots.clear();
                    operand.resolved_active_face = Some(crate::ids::brep_face_id(SELECTED));
                }
            });
        assert_eq!(
            target,
            Some(Target {
                group: GROUP.into(),
                face: None,
            })
        );
        assert_refused(&slots, &losses);
    }
}

#[test]
fn a_face_in_a_plane_along_the_travel_ends_neither_of_two_sides() {
    for first in [true, false] {
        let (target, slots, losses) =
            run_steps(false, (30.0, None), false, |extrusion, operand, before| {
                let face = TravelEnd::Faces {
                    group: GROUP.into(),
                    offset: Some(0.0),
                };
                extrusion.travel.sides = if first {
                    TravelSides::Two(face, distance(4.0))
                } else {
                    TravelSides::Two(distance(4.0), face)
                };
                select(operand, before, X);
            });
        assert_eq!(target, None);
        assert_refused(&slots, &losses);
    }
}

/// A plane that the travel crosses, also at a small angle, and a curved face
/// can end it.
#[test]
fn a_face_that_the_travel_can_meet_stays() {
    for normal in [
        Some(Z),
        Some(Vector3::new(0.6, 0.0, 0.8)),
        Some(Vector3::new(1.0, 0.0, 0.001)),
        None,
    ] {
        let (target, slots, losses) =
            run_steps(false, (30.0, None), false, |extrusion, operand, before| {
                extrusion.travel.sides = to_face(0.0);
                select(operand, before, normal.unwrap_or(X));
                if normal.is_none() {
                    before
                        .surface_planes
                        .retain(|plane| plane.surface != SELECTED + 10000);
                }
            });
        assert_eq!(target, None, "{normal:?}");
        assert_eq!(slots, [SELECTED], "{normal:?}");
        assert!(losses.is_empty(), "{normal:?}");
    }
}

/// With face-extend option 2 a face that adjoins the selected one can end the
/// travel.
#[test]
fn the_faces_that_adjoin_a_face_along_the_travel_can_end_it() {
    for (option, stays) in [(0, false), (1, false), (2, true)] {
        let mut scope = fixture().2;
        let mut stored = prologue(
            DesignExtrudeExtent::OneSidedToFace,
            DesignExtrudeStart::ProfilePlane,
        );
        if let DesignExtrudePrologue::ReferenceAware {
            direction_face_extend_values,
            ..
        } = &mut stored
        {
            *direction_face_extend_values = [1, option];
        }
        if let DesignScopePayloadMut::Extrude(slot) = scope.payload_mut() {
            slot.get_or_insert_with(Default::default).extrude_prologue = Some(stored);
        }
        let scope: &'static DesignParameterScope = Box::leak(Box::new(scope));
        let (_, slots, _) = run_steps(false, (30.0, None), false, |extrusion, operand, before| {
            extrusion.scope = scope;
            extrusion.travel.sides = to_face(0.0);
            select(operand, before, X);
        });
        assert_eq!(slots == [SELECTED], stays, "{option}");
    }
}

/// What a design states of the component of the profile sketch.
#[derive(Clone, Copy)]
enum Placed {
    /// The profile group turns the sketch: z becomes x.
    Turned,
    /// The profile group states the identity.
    Identity,
    /// The profile group states no placement. The components of the extrusion
    /// and of the sketch follow.
    Unstated([Option<u32>; 2]),
}

/// The normal in the frame of the bodies of a profile in a sketch along z, in a
/// Design stream of components at the records `spaces`.
fn normal(placed: Placed, spaces: &[u64]) -> Option<Vector3> {
    let placement = sketch_placement();
    let mut sketch = fixture().1;
    sketch.id = crate::record_ids::neutral_sketch_id(&placement);
    let scope = |record| {
        DesignParameterScope::empty(
            &format!("f3d:Design/BulkStream.dat:scope#{record}"),
            DesignFeatureKind::Extrude,
            record,
        )
    };
    let holder = placement.scope_record_index.unwrap();
    let scopes = [scope(1424), scope(holder)];
    let mut group = profile_group(1424, 1430);
    let mut components = HashMap::new();
    match placed {
        Placed::Turned => {
            group.frame.auxiliary_records = [(200, 36), (201, 47)]
                .map(|(value, offset)| Located { value, offset })
                .to_vec();
            group
                .frame
                .try_set_trailing_transforms(vec![turned()])
                .unwrap();
        }
        Placed::Identity => group
            .frame
            .try_set_trailing_flags(vec![DesignConstructionOperandFlag {
                record_index: 210,
                byte_offset: 1_000,
                class_tag: "321".to_owned().try_into().unwrap(),
                value: true,
                value_offset: 1_022,
            }])
            .unwrap(),
        Placed::Unstated(owners) => {
            for (scope, owner) in scopes.iter().zip(owners) {
                components.insert(scope.id.clone(), owner);
            }
        }
    }
    let naming_spaces: Vec<_> = spaces
        .iter()
        .map(|record| component_naming_space(*record, "0a1b2c3d-0000-4000-8000-000000000001"))
        .collect();
    let profile = ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.id.clone()));
    let travel = travel(DesignExtrudeOperation::Join, to_face(0.0));
    let extrusion = extrusion(&scopes[0], profile, travel);
    ProfileSources {
        sketches: &[sketch],
        placements: &[placement],
        groups: &[group],
        naming_spaces: &naming_spaces,
        components: &components,
    }
    .normals(std::slice::from_ref(&extrusion), &scopes)
    .remove(&scopes[0].id)
}

fn turned() -> DesignConstructionOperandTransform {
    let transform = SketchPlacementMatrix::try_from([
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [-1.0, 0.0, 0.0, 2.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    DesignConstructionOperandTransform::try_new(DesignConstructionOperandTransformDraft {
        record_index: 210,
        byte_offset: 1_000,
        class_tag: "321".to_owned().try_into().unwrap(),
        transform: transform.unwrap(),
        transform_offset: 1_022,
        following_record_index: 211,
        following_byte_offset: 1_152,
        following_class_tag: "322".to_owned().try_into().unwrap(),
    })
    .unwrap()
}

/// The plane of a target face has the frame of the bodies, so a profile sketch
/// of another component gives a normal only through its stated placement.
#[test]
fn a_profile_normal_needs_the_frame_of_the_bodies() {
    for (placed, spaces, expected) in [
        (Placed::Turned, &[3, 4][..], Some(X)),
        (Placed::Identity, &[3, 4][..], Some(Z)),
        (Placed::Unstated([Some(3), Some(3)]), &[3, 4][..], Some(Z)),
        (Placed::Unstated([Some(3), Some(4)]), &[3, 4][..], None),
        (Placed::Unstated([Some(3), None]), &[3, 4][..], None),
        (Placed::Unstated([None, None]), &[3, 4][..], None),
        (Placed::Unstated([None, None]), &[3][..], Some(Z)),
    ] {
        assert_eq!(normal(placed, spaces), expected);
    }
}
