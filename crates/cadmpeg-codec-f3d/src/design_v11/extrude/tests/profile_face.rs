// SPDX-License-Identifier: Apache-2.0
//! Profiles that select a face of a body in another component.

use cadmpeg_ir::design::selection::{PickContext, Picked};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};

use super::profile_place::{component, path, place, raised};
use super::*;
use crate::design_v11::body::tests::{noted_with, occurrence};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeLimitFace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;

const OMITTED: F3dLossCode = F3dLossCode::FeatureDesignOperandOmitted;
const ASSUMED: F3dLossCode = F3dLossCode::FeatureFaceRecipeOwnNameAssumed;
const UNRESOLVED: F3dLossCode = F3dLossCode::FeatureProfileRegionUnresolved;

/// An Extrude in the component of occurrence 1, whose profile is a face in the
/// component of occurrence 2, which stands at `z`.
fn of_other_component(z: f64) -> Document {
    let mut document = length(document(DISTANCE), "AlongDistance", 8.0).occurrences(&["1", "2"]);
    for (held, (name, z)) in document
        .occurrences
        .iter_mut()
        .zip([("own", 10.0), ("a", z)])
    {
        held.prototype = component(name);
        held.transform = raised(z);
    }
    document.component = Some(component("own"));
    let across = Vector3::new(0.0, 1.0, 0.0);
    let plane = PlaneSurface::try_new(Point3::new(0.0, 0.0, 8.0), UP, across).unwrap();
    let (own, target) = (place(&["1"], 1.0), place(&["2"], 1.7));
    let stored = document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap();
    stored.extrude_profile_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own: own.clone(),
        source: target.clone(),
    }];
    stored.extrude_profile_faces = vec![DesignExtrudeLimitFace {
        group_record_index: 100,
        record_index: 101,
        own,
        target,
        brep_source: "a.smbh".into(),
        state_id: 3,
        face: DesignInputEntity {
            entity: DesignGroupEntity::Face,
            slot: 7,
            witness: Witness {
                surface: Some(InlineSurface::Plane(plane)),
                ..Witness::default()
            },
            reversed: false,
            plain_edge: false,
        },
        by_own_name: true,
    }];
    document
}

fn placement(stated: &Stated) -> Option<&NativeOption> {
    let mut options = extrude(stated).native_options.iter();
    let (_, option) = options.find(|(name, _)| name.as_str() == "f3d:ProfilePlacement")?;
    Some(option)
}

fn plane(pick: &Picked) -> &PlaneSurface {
    let surface = pick.witness.as_ref().and_then(|held| held.surface.as_ref());
    let Some(InlineSurface::Plane(plane)) = surface else {
        panic!("a plane witness: {pick:?}")
    };
    plane
}

#[test]
fn a_profile_face_in_another_component_states_its_occurrence_and_its_plane() {
    let stated = of_other_component(17.0).stated();
    assert!(stated.complete(), "{:?}", stated.losses);
    assert_eq!(names(&extrude(&stated).profile), [101]);
    let [pick] = picks(&extrude(&stated).profile) else {
        panic!("one pick")
    };
    let Some(PickContext::InContext {
        own: Some(own),
        target: Some(target),
        ..
    }) = &pick.context
    else {
        panic!("two paths from the root: {pick:?}")
    };
    assert_eq!((own, target), (&path(&["1"]), &path(&["2"])));
    let plane = plane(pick);
    assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 8.0));
    assert_eq!(placement(&stated), None);
    assert!(noted_with(&stated, ASSUMED, "[7] of state 3"));
}

/// The profile normal is the outward normal of the face, and the pick names no
/// face that tells it.
#[test]
fn a_reversed_profile_face_in_another_component_states_its_outward_plane() {
    for (reversed, normal) in [(false, UP), (true, Vector3::new(0.0, 0.0, -1.0))] {
        let mut document = of_other_component(17.0);
        document.records.design_parameter_scopes[0]
            .extrude_mut()
            .unwrap()
            .extrude_profile_faces[0]
            .face
            .reversed = reversed;
        let stated = document.stated();
        let [pick] = picks(&extrude(&stated).profile) else {
            panic!("one pick")
        };
        let plane = plane(pick);
        assert_eq!(*plane.frame().axis().as_raw(), normal, "{reversed}");
        assert_eq!(plane.origin().get(), Point3::new(0.0, 0.0, 8.0));
    }
}

#[test]
fn a_profile_component_that_moved_since_the_pick_keeps_its_placement_at_the_pick() {
    let stated = of_other_component(30.0).stated();
    let Some(NativeOption::Frame(frame)) = placement(&stated) else {
        panic!("the placement at the pick: {:?}", placement(&stated))
    };
    assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, 7.0));
    assert!(noted_with(&stated, OMITTED, "f3d:ProfilePlacement"));
}

#[test]
fn a_profile_face_in_an_occurrence_that_the_design_does_not_hold_stays_native() {
    let mut document = of_other_component(17.0);
    document.records.design_parameter_scopes[0]
        .extrude_mut()
        .unwrap()
        .extrude_profile_faces[0]
        .target = place(&["3"], 1.7);
    let stated = document.stated();
    let [pick] = picks(&extrude(&stated).profile) else {
        panic!("one pick")
    };
    assert!(pick.context.is_none() && pick.witness.is_none(), "{pick:?}");
    assert!(!stated.noted(ASSUMED));
    assert!(noted_with(&stated, UNRESOLVED, "keeps its profile"));
}

#[test]
fn a_profile_face_in_a_component_pasted_into_another_one_is_named_where_it_is() {
    for (moved, own, target) in [
        ("1", &["3", "1"][..], &["2"][..]),
        ("2", &["1"][..], &["3", "2"][..]),
    ] {
        let mut document = of_other_component(17.0);
        let mut holder = ProductDefinition::new(component("holder"), Storage::Embedded);
        holder.occurrences = vec![occurrence(moved)];
        let root = &mut document.definitions[0].occurrences;
        root.retain(|held| *held != occurrence(moved));
        root.push(occurrence("3"));
        document
            .occurrences
            .push(Occurrence::new(occurrence("3"), holder.id.clone(), None));
        document.definitions.push(holder);
        let stated = document.stated();
        let [pick] = picks(&extrude(&stated).profile) else {
            panic!("one pick")
        };
        let Some(PickContext::InContext {
            own: Some(held),
            target: Some(reached),
            ..
        }) = &pick.context
        else {
            panic!("two paths from the root: {pick:?}")
        };
        assert_eq!((held, reached), (&path(own), &path(target)));
        assert_eq!(plane(pick).origin().get(), Point3::new(0.0, 0.0, 8.0));
        assert_eq!(placement(&stated), None);
        assert!(noted_with(&stated, ASSUMED, "[7] of state 3"));
        assert!(!stated.noted(UNRESOLVED));
    }
}

#[test]
fn a_profile_face_of_an_archive_member_keeps_the_placement_whether_or_not_it_moved() {
    for z in [17.0, 30.0] {
        let stated = of_other_component(z).in_archive().stated();
        let Some(NativeOption::Frame(frame)) = placement(&stated) else {
            panic!("the placement at the pick: {:?}", placement(&stated))
        };
        assert!((frame.origin.get().z - 7.0).abs() < 1e-9, "{frame:?}");
        assert!(noted_with(&stated, OMITTED, "f3d:ProfilePlacement"));
    }
}

/// The height of the placement that a profile face of a member of an archive
/// keeps, and whether its holder is charged.
fn of_member(change: fn(&mut Document)) -> (Option<f64>, bool) {
    let mut document = of_other_component(17.0).in_archive();
    change(&mut document);
    let stated = document.stated();
    let height = placement(&stated).map(|option| {
        let NativeOption::Frame(frame) = option else {
            panic!("a frame: {option:?}")
        };
        (frame.origin.get().z * 1e6).round() / 1e6
    });
    (
        height,
        stated.lost("the component that holds the profile selection"),
    )
}

fn stored_face(document: &mut Document) -> &mut DesignExtrudeLimitFace {
    let extrude = document.records.design_parameter_scopes[0].extrude_mut();
    &mut extrude.unwrap().extrude_profile_faces[0]
}

fn of_the_root_component(document: &mut Document) {
    stored_face(document).own = place(&[], 0.0);
    document.member_owner = Some(crate::tree::file_root_id());
}

#[test]
fn a_member_profile_face_keeps_its_placement_where_the_owner_does_not_read() {
    assert_eq!(of_member(|_| {}), (Some(7.0), false));
    let unread = of_member(|document| document.member_owner = None);
    assert_eq!(unread, (Some(7.0), true));
    let unread_at_the_root = of_member(|document| {
        of_the_root_component(document);
        document.member_owner = None;
    });
    assert_eq!(unread_at_the_root, (Some(17.0), true));
}

#[test]
fn a_member_profile_face_that_stands_needs_no_placement_where_the_component_is_stated() {
    let stated = of_member(|document| document.component = document.member_owner.clone());
    assert_eq!(stated, (None, false));
}

#[test]
fn a_member_profile_face_that_the_owner_contradicts_is_charged_where_it_stands() {
    assert_eq!(of_member(of_the_root_component), (None, false));
    let contradicted = of_member(|document| {
        of_the_root_component(document);
        document.member_owner = Some(component("own"));
    });
    assert_eq!(contradicted, (None, true));
}

/// The context of the face gives its place in the root component of the
/// document, so a reader needs the identity as well.
#[test]
fn a_member_profile_face_in_one_frame_with_the_extrude_keeps_the_identity() {
    let one_frame = of_member(|document| {
        document.occurrences[1].transform = raised(10.0);
        stored_face(document).target = place(&["2"], 1.0);
    });
    assert_eq!(one_frame, (Some(0.0), false));
}
