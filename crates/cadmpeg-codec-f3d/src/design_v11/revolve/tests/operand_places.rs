// SPDX-License-Identifier: Apache-2.0
//! Profiles and axes in another component.

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::selection::PickContext;

use super::*;
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, with_part, PART_UUID, ROOT_UUID,
};
use crate::design_v11::body::tests::STREAM;
use crate::design_v11::extrude::tests::add_sketch;
use crate::design_v11::extrude::tests::profile_place::{component, path, place, raised};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::feature::swept_selection::DesignSelectedProfile;
use cadmpeg_f3d_native::records::identity::{DesignSecondaryIdentity, Located};
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand;

const HOLDER: &str = "the component that holds a selection of the feature";
const STORED: &str = "the placement of the component of the profile at the pick";
const PROFILE: u32 = 100;
const AXIS: u32 = 110;

fn axis_selection() -> DesignEntitySelectionOperand {
    let mut draft = entity(111, 42, None).into_draft();
    draft.group_record_index = AXIS;
    draft.identity_record_offset = 100;
    draft.primary_identity_offset = 129;
    draft.secondary = Some(DesignSecondaryIdentity {
        identity: Located {
            value: 5,
            offset: 137,
        },
        curve_identity: None,
    });
    draft.next_byte_offset = 145;
    DesignEntitySelectionOperand::try_new(draft).unwrap()
}

fn places(group: u32, source: DesignOccurrencePlace) -> DesignProfilePlaces {
    DesignProfilePlaces {
        group_record_index: group,
        own: place(&["1"], 1.0),
        source,
    }
}

pub(super) fn of_root_sketch(z: f64) -> Document {
    let mut document = Document::new([revolution(&turn())])
        .groups(groups())
        .entities([axis_selection()])
        .occurrences(&["1"]);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    document.component = Some(component("n"));
    select_sketch(&mut document);
    document.records.design_parameter_scopes[0].operand_places = vec![
        places(PROFILE, place(&[], 0.0)),
        places(AXIS, place(&[], 0.0)),
    ];
    document
}

/// Add a Sketch as the profile of the `Revolve`.
fn select_sketch(document: &mut Document) -> cadmpeg_ir::design::ids::SketchId {
    document
        .records
        .design_sketch_placements
        .push(DesignSketchPlacement {
            frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
            id: format!("{STREAM}:placement#42"),
            scope_record_index: None,
            entity_id: "0_42".to_owned().try_into().unwrap(),
            visibility: None,
            class_tag: "256".to_owned().try_into().unwrap(),
            record_index: 42,
            paired_class_tag: "257".to_owned().try_into().unwrap(),
            display_name: None,
        });
    let sketch = add_sketch(document);
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.swept_selection.as_mut().unwrap().profile =
        Some(DesignSelectedProfile::Sketch(sketch.clone()));
    sketch
}

fn contexts(stated: &Stated) -> [Option<&PickContext>; 2] {
    let revolve = revolve(stated);
    let line = &revolve.axis.as_ref().unwrap().inputs[0];
    [&revolve.profile, reference(line)].map(|selection| {
        let [pick] = picks(selection) else {
            panic!("one pick")
        };
        pick.context.as_ref()
    })
}

fn option(stated: &Stated) -> Option<&NativeOption> {
    revolve(stated)
        .native_options
        .iter()
        .find(|(name, _)| name.as_str() == "f3d:ProfilePlacement")
        .map(|(_, option)| option)
}

fn assert_charged_alone(stated: &Stated, charged: bool) {
    assert_eq!(contexts(stated), [None, None]);
    assert_eq!(option(stated), None);
    assert!(!stated.lost(STORED));
    assert_eq!(stated.lost(HOLDER), charged, "{:?}", stated.losses);
}

#[test]
fn a_component_that_moved_since_the_pick_places_the_profile_and_the_axis_alike() {
    let stated = of_root_sketch(30.0).stated();
    let [profile, line] = contexts(&stated);
    assert_eq!(profile, line);
    let Some(PickContext::InContext {
        own: Some(own),
        target: None,
        ..
    }) = profile
    else {
        panic!("the root component: {profile:?}")
    };
    assert_eq!(*own, path(&["1"]));
    let Some(NativeOption::Frame(frame)) = option(&stated) else {
        panic!("a frame: {:?}", option(&stated))
    };
    assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, -10.0));
    assert!(stated.lost(STORED) && !stated.lost(HOLDER));
    let line = revolve(&stated).axis.as_ref().unwrap();
    assert_eq!(line.resolved, Some(axis()));
}

#[test]
fn a_revolution_whose_component_stands_as_at_the_pick_states_the_component_alone() {
    let stated = of_root_sketch(10.0).stated();
    let [profile, line] = contexts(&stated);
    assert_eq!(profile, line);
    let Some(PickContext::InContext {
        own: Some(own),
        target: None,
        ..
    }) = profile
    else {
        panic!("the root component: {profile:?}")
    };
    assert_eq!(*own, path(&["1"]));
    assert_eq!(option(&stated), None);
    assert!(!stated.lost(STORED) && !stated.lost(HOLDER));
}

type Change = fn(&mut Document);

#[test]
fn a_profile_and_an_axis_of_different_components_state_no_placement() {
    let profile_alone = |document: &mut Document| {
        document.records.design_parameter_scopes[0]
            .operand_places
            .truncate(1);
    };
    let axis_alone = |document: &mut Document| {
        document.records.design_parameter_scopes[0]
            .operand_places
            .remove(0);
    };
    let other_component = |document: &mut Document| {
        document.records.design_parameter_scopes[0].operand_places[1] =
            places(AXIS, place(&["2"], 0.0));
    };
    let other_placement = |document: &mut Document| {
        document.records.design_parameter_scopes[0].operand_places[1]
            .own
            .placement = place(&[], 2.0).placement;
    };
    let no_component = |document: &mut Document| document.component = None;
    let own_sketch = |document: &mut Document| {
        let sketch = document.sketches.records[0].id.clone();
        document.sketch_components.insert(sketch, component("n"));
        document.records.design_parameter_scopes[0]
            .operand_places
            .remove(0);
    };
    let cases: [(Change, f64); 10] = [
        (profile_alone, 10.0),
        (profile_alone, 30.0),
        (axis_alone, 10.0),
        (axis_alone, 30.0),
        (other_component, 30.0),
        (other_placement, 10.0),
        (no_component, 10.0),
        (no_component, 30.0),
        (own_sketch, 10.0),
        (own_sketch, 30.0),
    ];
    for (change, z) in cases {
        let mut document = of_root_sketch(z);
        change(&mut document);
        assert_charged_alone(&document.stated(), true);
    }
}

#[test]
fn a_revolution_in_the_frame_of_its_operands_needs_no_context() {
    let mut document = of_root_sketch(0.0);
    document.component = None;
    for places in &mut document.records.design_parameter_scopes[0].operand_places {
        places.own = place(&["1"], 0.0);
    }
    assert_charged_alone(&document.stated(), false);
}

/// The profile lies in the component of the `Revolve`. The axis is a datum of the
/// root component, which its pick names.
#[test]
fn an_axis_that_states_its_component_is_charged_only_where_one_moved() {
    for (z, charged) in [(10.0, false), (30.0, true)] {
        let mut revolve = revolution(&turn());
        revolve.product_owner = Some(owner(PART_UUID));
        let mut plane = work_plane(41);
        plane.product_owner = Some(owner(ROOT_UUID));
        let document = Document::new([revolve, plane])
            .groups(groups())
            .entities([entity(111, 40, None)]);
        let mut document = with_part(document, true, &["1"]);
        document.occurrences[0].transform = raised(z);
        let sketch = select_sketch(&mut document);
        let own = document.component.clone().unwrap();
        document.sketch_components.insert(sketch, own);
        document.records.design_parameter_scopes[0].operand_places =
            vec![places(AXIS, place(&[], 0.0))];
        let stated = document.stated();
        let [None, Some(PickContext::InContext { own: Some(own), .. })] = contexts(&stated) else {
            panic!("the root component: {:?}", contexts(&stated))
        };
        assert_eq!(*own, path(&["1"]));
        assert_eq!(stated.lost(HOLDER), charged, "{z}: {:?}", stated.losses);
    }
}

#[test]
fn a_target_in_a_component_that_moved_is_charged_beside_the_placement() {
    let mut document = of_root_sketch(30.0);
    document.records.design_parameter_scopes[0]
        .operand_places
        .push(places(120, place(&[], 0.0)));
    let stated = document.stated();
    assert!(option(&stated).is_some());
    assert!(stated.lost(STORED) && stated.lost(HOLDER));
}

/// [`of_root_sketch`] as a member of an archive.
fn of_member(z: f64) -> Document {
    let mut document = of_root_sketch(z).in_archive();
    let sketch = add_sketch(&mut document);
    document
        .sketch_components
        .insert(sketch.clone(), crate::tree::file_root_id());
    document.records.design_parameter_scopes[0]
        .swept_selection
        .as_mut()
        .unwrap()
        .profile = Some(DesignSelectedProfile::Sketch(sketch));
    document
}

#[test]
fn a_revolution_of_an_archive_member_places_the_profile_and_the_axis() {
    for z in [10.0, 30.0] {
        let stated = of_member(z).stated();
        assert_eq!(contexts(&stated), [None, None], "{z}");
        let Some(NativeOption::Frame(frame)) = option(&stated) else {
            panic!("a frame: {:?}", option(&stated))
        };
        assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, -10.0));
        assert!(stated.lost(STORED) && !stated.lost(HOLDER), "{z}");
    }
}

#[test]
fn a_member_revolution_that_states_its_component_keeps_the_placement_only_where_it_moved() {
    for (z, moved) in [(10.0, false), (30.0, true)] {
        let stated = of_member(z).stating_component().stated();
        assert_eq!(option(&stated).is_some(), moved, "{z}");
        assert_eq!(stated.lost(STORED), moved, "{z}");
        assert!(contexts(&stated).iter().all(Option::is_some), "{z}");
        assert!(!stated.lost(HOLDER), "{z}: {:?}", stated.losses);
    }
}

#[test]
fn a_target_of_a_member_revolution_that_states_its_component_is_charged_in_another_frame() {
    for (source, charged) in [(0.0, true), (1.0, false)] {
        let mut document = of_member(10.0).stating_component();
        document.records.design_parameter_scopes[0]
            .operand_places
            .push(places(120, place(&[], source)));
        let stated = document.stated();
        assert_eq!(
            stated.lost(HOLDER),
            charged,
            "{source}: {:?}",
            stated.losses
        );
    }
}

#[test]
fn a_member_operand_that_no_placement_covers_is_charged() {
    let target: Change = |document| {
        document.records.design_parameter_scopes[0]
            .operand_places
            .push(places(120, place(&[], 0.5)));
    };
    let target_in_the_same_frame: Change = |document| {
        document.records.design_parameter_scopes[0]
            .operand_places
            .push(places(120, place(&[], 0.0)));
    };
    let unread: Change = |document| document.member_owner = None;
    for change in [target, target_in_the_same_frame, unread] {
        let mut document = of_member(10.0);
        change(&mut document);
        let stated = document.stated();
        assert!(option(&stated).is_some());
        assert!(stated.lost(HOLDER), "{:?}", stated.losses);
    }
    let mut document = of_member(10.0);
    document.records.design_parameter_scopes[0]
        .operand_places
        .truncate(1);
    assert_charged_alone(&document.stated(), true);
}
