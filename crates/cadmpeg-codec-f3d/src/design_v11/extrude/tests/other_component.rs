// SPDX-License-Identifier: Apache-2.0
//! Targets in another component.

use cadmpeg_ir::design::selection::{PathStep, PickContext, Picked, StepRef};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::transform::Transform;

use super::*;
use crate::design_v11::body::tests::occurrence;
use crate::records::feature::extrude::limit_face::{DesignExtrudeLimitFace, DesignOccurrencePlace};
use crate::records::sketch_placement::SketchPlacementMatrix;

const PLACEMENT: &str = "f3d:Side1TargetPlacement";
const STORED: &str = "the stored placement of the component of a target of the extent";

fn place(key: &str, z: f64) -> DesignOccurrencePlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[2][3] = z;
    DesignOccurrencePlace {
        keys: vec![key.to_owned().try_into().unwrap()],
        placement: rows.try_into().unwrap(),
    }
}

fn step(key: &str) -> PathStep {
    PathStep {
        occurrence: StepRef::Occurrence(occurrence(key)),
        configuration: None,
    }
}

/// The stored placement of the target that `stated` keeps.
fn kept(stated: &Stated) -> Option<&NativeOption> {
    option(stated, PLACEMENT)
}

fn option<'a>(stated: &'a Stated, key: &str) -> Option<&'a NativeOption> {
    extrude(stated)
        .native_options
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, option)| option)
}

/// An Extrude in occurrence 1, 10 mm above the root, to a face of occurrence
/// 2, which was 17 mm above the root at the pick and is `z` above it now.
fn to_other_component(z: f64) -> Document {
    limited(to(DesignExtrudeExtent::OneSidedToFace), end(1, 120, 121), z)
}

/// An Extrude in occurrence 1 that starts at the face of
/// [`to_other_component`].
fn from_other_component(z: f64) -> Document {
    let form = Form {
        start: DesignExtrudeStart::FromFace,
        ..DISTANCE
    };
    let group = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
    limited(form, group, z)
}

fn limited(form: Form, group: DesignConstructionOperandGroup, z: f64) -> Document {
    let mut document = over_face(form, UP, true)
        .groups([group])
        .occurrences(&["1", "2"]);
    for (occurrence, (name, z)) in document
        .occurrences
        .iter_mut()
        .zip([("own", 10.0), ("a", z)])
    {
        occurrence.prototype =
            ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap();
        occurrence.transform = Transform::affine([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, z],
        ]);
    }
    document.component = Some(document.occurrences[0].prototype.clone());
    document.records.design_face_operands[0]
        .resolved_face_slots
        .clear();
    let scope = &mut document.records.design_parameter_scopes[0];
    let face = scope.input_states[0].entities.remove(0);
    scope.extrude_mut().unwrap().extrude_limit_faces = vec![DesignExtrudeLimitFace {
        group_record_index: 120,
        record_index: 121,
        own: place("1", 1.0),
        target: place("2", 1.7),
        brep_source: "a.smbh".into(),
        state_id: 3,
        face,
        by_own_name: false,
    }];
    document
}

#[test]
fn a_target_in_another_component_states_its_occurrence_and_its_plane() {
    let stated = to_other_component(17.0).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    let [pick] = picks(target(limits(&stated).1).0) else {
        panic!("one pick")
    };
    let Some(PickContext::InContext {
        own: Some(own),
        target: Some(path),
        ..
    }) = &pick.context
    else {
        panic!("two paths from the root: {pick:?}")
    };
    assert_eq!(own.0, [step("1")]);
    assert_eq!(path.0, [step("2")]);
    let Some(InlineSurface::Plane(plane)) = pick.witness.as_ref().and_then(|w| w.surface.as_ref())
    else {
        panic!("a plane witness: {pick:?}")
    };
    // The plane is in the frame of its component.
    assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 8.0));
    assert_eq!(kept(&stated), None);
}

/// Both occurrences hold the component of the Extrude, and none moved since the
/// pick.
#[test]
fn a_target_in_another_occurrence_of_the_same_component_states_both_occurrences() {
    for (target_key, other) in [("2", true), ("1", false)] {
        let mut document = to_other_component(17.0);
        document.occurrences[1].prototype = document.occurrences[0].prototype.clone();
        if !other {
            document.records.design_parameter_scopes[0]
                .extrude_mut()
                .unwrap()
                .extrude_limit_faces[0]
                .target = place(target_key, 1.0);
        }
        let stated = document.stated();
        assert!(stated.complete(), "{target_key}: {:?}", stated.losses);
        let [pick] = picks(target(limits(&stated).1).0) else {
            panic!("one pick")
        };
        assert!(pick.witness.is_some());
        let paths = pick.context.as_ref().map(|context| match context {
            PickContext::InContext {
                own: Some(own),
                target: Some(path),
                ..
            } => (own.0.clone(), path.0.clone()),
            _ => panic!("two paths from the root: {context:?}"),
        });
        let expected = other.then(|| (vec![step("1")], vec![step("2")]));
        assert_eq!(paths, expected, "{target_key}");
        assert_eq!(reversed(&stated), Some(false));
    }
}

#[test]
fn a_target_component_that_moved_since_the_pick_keeps_its_placement_at_the_pick() {
    let stated = to_other_component(30.0).stated();
    assert!(stated.lost(STORED));
    let Some(NativeOption::Frame(frame)) = kept(&stated) else {
        panic!("the placement at the pick: {:?}", kept(&stated))
    };
    assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, 7.0));
}

#[test]
fn a_target_of_an_extrude_whose_component_the_design_does_not_confirm_keeps_no_placement() {
    let other = ProductDefinitionId::mint("f3d:model:component#other").unwrap();
    for component in [None, Some(other)] {
        for z in [17.0, 30.0] {
            let mut document = to_other_component(z);
            document.component.clone_from(&component);
            let stated = document.stated();
            let [pick] = picks(target(limits(&stated).1).0) else {
                panic!("one pick")
            };
            assert!(pick.context.is_some() && pick.witness.is_some(), "{pick:?}");
            assert_eq!(kept(&stated), None, "{component:?} {z}");
            assert!(
                stated.lost(STORED),
                "{component:?} {z}: {:?}",
                stated.losses
            );
        }
    }
}

#[test]
fn a_target_in_an_occurrence_that_the_design_does_not_hold_stays_native() {
    let mut document = to_other_component(17.0);
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_limit_faces[0]
        .target = place("3", 1.7);
    let stated = document.stated();
    let [pick] = picks(target(limits(&stated).1).0) else {
        panic!("one pick")
    };
    assert_eq!((pick.context.as_ref(), pick.witness.as_ref()), (None, None));
}

#[test]
fn a_face_by_its_own_name_is_charged_where_the_pick_states_it() {
    for (key, count) in [("2", 1), ("3", 0)] {
        let mut document = to_other_component(17.0);
        let limit = &mut document.records.design_parameter_scopes[0]
            .extrude_mut()
            .unwrap()
            .extrude_limit_faces[0];
        limit.target = place(key, 1.7);
        limit.by_own_name = true;
        let stated = document.stated();
        let [pick] = picks(target(limits(&stated).1).0) else {
            panic!("one pick")
        };
        assert_eq!(usize::from(pick.witness.is_some()), count, "{key}");
        let charged = stated
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind())
            .collect::<Vec<_>>();
        assert_eq!(charged.len(), count, "{key}: {charged:?}");
        assert!(charged
            .iter()
            .all(|loss| loss.message.contains("of state 3 of BREP stream a.smbh")));
    }
}

#[test]
fn the_offset_of_a_target_in_another_component_runs_along_its_outward_normal() {
    let document = length(to_other_component(17.0), "Side1Offset", 2.0);
    let stated = document.stated();
    let offset = target(limits(&stated).1).1;
    assert_eq!(offset, Some(&LimitOffset::Distance(negated(0))));
}

#[test]
fn the_offset_of_a_target_in_an_unknown_occurrence_stays_an_option() {
    let mut document = length(to_other_component(17.0), "Side1Offset", 2.0);
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_limit_faces[0]
        .target = place("3", 1.7);
    let stated = document.stated();
    assert!(stated.lost("the side of a target offset"));
    assert_eq!(target(limits(&stated).1).1, None);
}

const DIRECTION: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;

/// The target plane is at z 8 in its component. The placements of the two
/// components put it at z 15 or at z -12 in the component of the Extrude, and it
/// gives the direction for both values of the stored reversal. The direction is
/// charged where the face has its place by its name alone.
#[test]
fn the_direction_and_the_offset_follow_the_placed_target_plane() {
    for (z, expected, offset) in [(1.7, false, negated(0)), (-1.0, true, parameter(0))] {
        for (stored, by_own_name) in [(false, false), (true, false), (false, true), (true, true)] {
            let mut document = to_other_component(10.0 * z);
            let extrusion = document.records.design_parameter_scopes[0]
                .extrude_mut()
                .unwrap();
            extrusion.extrude_prologue = super::stored(Form {
                reversed: stored,
                ..to(DesignExtrudeExtent::OneSidedToFace)
            })
            .extrude_prologue;
            let limit = &mut extrusion.extrude_limit_faces[0];
            limit.target = place("2", z);
            limit.by_own_name = by_own_name;
            let stated = length(document, "Side1Offset", 2.0).stated();
            let case = format!("{z} {stored} {by_own_name}");
            assert_eq!(reversed(&stated), Some(expected), "{case}");
            assert_eq!(stated.noted(DIRECTION), by_own_name, "{case}");
            let held = target(limits(&stated).1).1;
            assert_eq!(held, Some(&LimitOffset::Distance(offset.clone())), "{case}");
        }
    }
}

/// The confirmed place of a face holds for the state of the Extrude, also where
/// the component moved after it.
#[test]
fn a_later_move_of_the_target_component_leaves_the_direction() {
    let stated = to_other_component(-30.0).stated();
    assert!(stated.lost(STORED));
    assert_eq!(reversed(&stated), Some(false));
    assert!(!stated.noted(DIRECTION));
}

#[test]
fn a_target_in_an_unknown_occurrence_gives_no_direction() {
    let mut document = to_other_component(-10.0);
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_limit_faces[0]
        .target = place("3", -1.0);
    let stated = document.stated();
    assert_eq!(reversed(&stated), Some(false));
    assert!(stated.noted(DIRECTION));
}

/// The pick of the start face, and its offset.
fn start(stated: &Stated) -> (&Picked, Option<&Dimension<Length>>) {
    let Some(ExtrudeOrigin::Faces { faces, offset }) = &extrude(stated).origin else {
        panic!("a start face")
    };
    let [pick] = picks(faces) else {
        panic!("one pick")
    };
    (pick, offset.as_ref())
}

#[test]
fn a_start_in_another_component_states_its_occurrence_and_its_plane() {
    const START: &str = "f3d:StartFacePlacement";
    const STORED: &str = "the stored placement of the component of the start face";
    for (z, stands) in [(17.0, true), (30.0, false)] {
        let stated = length(from_other_component(z), "ProfileOffset", 2.0).stated();
        let (pick, offset) = start(&stated);
        assert!(pick.context.is_some(), "{z}: {pick:?}");
        let Some(InlineSurface::Plane(plane)) =
            pick.witness.as_ref().and_then(|held| held.surface.as_ref())
        else {
            panic!("a plane witness: {pick:?}")
        };
        assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 8.0));
        // The outward normal of the face runs against the travel.
        assert_eq!(offset, Some(&negated(0)));
        assert_eq!(stated.lost(STORED), !stands, "{z}");
        let placement = option(&stated, START);
        assert_eq!(placement.is_none(), stands, "{z}: {placement:?}");
        assert_eq!(kept(&stated), None);
    }
}

#[test]
fn a_start_in_another_component_by_its_own_name_is_charged() {
    for by_own_name in [false, true] {
        let mut document = from_other_component(17.0);
        document.records.design_parameter_scopes[0]
            .extrude_mut()
            .unwrap()
            .extrude_limit_faces[0]
            .by_own_name = by_own_name;
        let stated = document.stated();
        let charged = stated.losses.iter().any(|loss| {
            loss.code == F3dLossCode::FeatureFaceRecipeOwnNameAssumed.kind()
                && loss
                    .message
                    .contains("the extent starts at face 7 of state 3")
        });
        assert_eq!(charged, by_own_name);
    }
}

/// Where the design does not hold the occurrence of the face, the start keeps
/// the face that its operand has in the component of the Extrude.
#[test]
fn a_start_in_an_occurrence_that_the_design_does_not_hold_keeps_its_own_face() {
    let mut document = from_other_component(17.0);
    let scope = &mut document.records.design_parameter_scopes[0];
    let limit = &mut scope.extrude_mut().unwrap().extrude_limit_faces[0];
    limit.target = place("3", 1.7);
    limit.face.slot = 9;
    let face = limit.face.clone();
    scope.input_states[0]
        .entities
        .insert(0, DesignInputEntity { slot: 7, ..face });
    document.records.design_face_operands[0].resolved_face_slots = vec![7];
    let stated = document.stated();
    let (pick, _) = start(&stated);
    assert!(pick.context.is_none() && pick.witness.is_some(), "{pick:?}");
    assert!(!stated.noted(F3dLossCode::FeatureFaceRecipeOwnNameAssumed));
}

/// The start plane lies at z 15 in the component of the Extrude, and the
/// target plane above it, or below it for the second side. Both faces lie in
/// other components, and the direction is charged where the start has its place
/// by its name alone.
#[test]
fn a_start_by_its_own_name_charges_the_direction_to_a_target() {
    for (extent, z) in [
        (DesignExtrudeExtent::OneSidedToFace, 2.7),
        (DesignExtrudeExtent::TwoSidedDistanceToFace, 0.7),
    ] {
        for by_own_name in [false, true] {
            let form = Form {
                start: DesignExtrudeStart::FromFace,
                ..to(extent)
            };
            let group = faces(1, 120, 121, DesignExtrudeFaceRole::Start);
            let mut document = limited(form, group, 17.0).groups([end(2, 130, 131)]);
            let limits = &mut document.records.design_parameter_scopes[0]
                .extrude_mut()
                .unwrap()
                .extrude_limit_faces;
            let target = DesignExtrudeLimitFace {
                group_record_index: 130,
                record_index: 131,
                target: place("2", z),
                ..limits[0].clone()
            };
            limits[0].by_own_name = by_own_name;
            limits.push(target);
            let stated = length(document, "AlongDistance", 5.0).stated();
            let case = format!("{extent:?} {by_own_name}: {:?}", stated.losses);
            assert_eq!(stated.noted(DIRECTION), by_own_name, "{case}");
        }
    }
}
