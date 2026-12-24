// SPDX-License-Identifier: Apache-2.0
//! Profiles in another component.

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, PickContext, StepRef};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use super::*;
use crate::design_v11::body::tests::occurrence;
use crate::records::feature::extrude::limit_face::DesignOccurrencePlace;
use crate::records::feature::extrude::profile_places::DesignProfilePlaces;
use crate::records::sketch_placement::SketchPlacementMatrix;

const PLACEMENT: &str = "f3d:ProfilePlacement";
const HOLDER: &str = "the component that holds the profile selection";
const STORED: &str = "the stored placement of the component of the profile";

fn component(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap()
}

/// The component at the end of `keys`, `z` centimetres above the root.
fn place(keys: &[&str], z: f64) -> DesignOccurrencePlace {
    let mut rows = SketchPlacementMatrix::IDENTITY.rows();
    rows[2][3] = z;
    DesignOccurrencePlace {
        keys: keys
            .iter()
            .map(|key| (*key).to_owned().try_into().unwrap())
            .collect(),
        placement: rows.try_into().unwrap(),
    }
}

fn path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep {
                occurrence: StepRef::Occurrence(occurrence(key)),
                configuration: None,
            })
            .collect(),
    )
}

/// An Extrude in the component `n`, whose occurrence 1 was 10 mm above the root
/// at the pick and is `z` above it now, of a sketch in the root component.
fn of_root_sketch(z: f64) -> Document {
    let mut document = over_face(DISTANCE, UP, false).occurrences(&["1"]);
    document.occurrences[0].prototype = component("n");
    document.occurrences[0].transform = raised(z);
    document.component = Some(component("n"));
    let sketch = add_sketch(&mut document);
    document
        .sketch_components
        .insert(sketch, crate::tree::file_root_id());
    places(&mut document, place(&["1"], 1.0), place(&[], 0.0));
    document
}

fn raised(z: f64) -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, z],
    ])
}

fn places(document: &mut Document, own: DesignOccurrencePlace, source: DesignOccurrencePlace) {
    let extrude = document.records.design_parameter_scopes[0].extrude_mut();
    extrude.unwrap().extrude_profile_places = vec![DesignProfilePlaces {
        group_record_index: 100,
        own,
        source,
    }];
}

fn context(stated: &Stated) -> Option<&PickContext> {
    let [pick] = picks(&extrude(stated).profile) else {
        panic!("one pick")
    };
    assert!(matches!(pick.target, PickTarget::Sketch(_)), "{pick:?}");
    pick.context.as_ref()
}

fn height(stated: &Stated) -> Option<f64> {
    let options = &extrude(stated).native_options;
    let (_, option) = options
        .iter()
        .find(|(name, _)| name.as_str() == PLACEMENT)?;
    let NativeOption::Frame(frame) = option else {
        panic!("a frame: {option:?}")
    };
    Some(frame.origin.get().z)
}

/// Whether `stated` reaches the root component from the occurrences `own`.
fn reaches_root(stated: &Stated, own: &[&str]) -> bool {
    let Some(PickContext::InContext {
        assembly,
        own: Some(held),
        target: None,
    }) = context(stated)
    else {
        return false;
    };
    assembly.definition == crate::tree::file_root_id() && *held == path(own)
}

#[test]
fn a_profile_in_the_root_component_states_the_place_of_the_extrude() {
    let stated = of_root_sketch(10.0).stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), None);
    assert!(!stated.lost(HOLDER) && !stated.lost(STORED));
}

#[test]
fn a_component_that_moved_since_the_pick_keeps_the_placement_at_the_pick() {
    let stated = of_root_sketch(30.0).stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), Some(-10.0));
    assert!(stated.lost(STORED));
}

#[test]
fn a_component_that_another_component_holds_since_the_pick_is_named_where_it_is() {
    let mut document = of_root_sketch(10.0);
    let mut holder = ProductDefinition::new(component("holder"), Storage::Embedded);
    holder.occurrences = std::mem::replace(
        &mut document.definitions[0].occurrences,
        vec![occurrence("2")],
    );
    document
        .occurrences
        .push(Occurrence::new(occurrence("2"), holder.id.clone(), None));
    document.definitions.push(holder);
    let stated = document.stated();
    assert!(reaches_root(&stated, &["2", "1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), None);

    document.occurrences[1].transform = raised(5.0);
    let stated = document.stated();
    assert!(reaches_root(&stated, &["2", "1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), Some(-10.0));
}

#[test]
fn a_profile_in_a_child_component_states_the_occurrence() {
    let mut document = of_root_sketch(10.0);
    document.component = None;
    document.sketch_components.clear();
    places(&mut document, place(&[], 0.0), place(&["1"], 1.0));
    let stated = document.stated();
    let Some(PickContext::Occurrence(held)) = context(&stated) else {
        panic!("an occurrence: {:?}", context(&stated))
    };
    assert_eq!(*held, path(&["1"]));
    assert_eq!(height(&stated), None);

    document.occurrences[0].transform = raised(30.0);
    assert_eq!(height(&document.stated()), Some(10.0));
}

#[test]
fn a_profile_in_the_component_of_the_feature_has_no_context() {
    let mut document = of_root_sketch(30.0);
    document.component = None;
    let stated = document.stated();
    assert_eq!((context(&stated), height(&stated)), (None, None));
    assert!(!stated.lost(HOLDER) && !stated.lost(STORED));
}

#[test]
fn a_component_that_the_design_does_not_confirm_is_charged() {
    let unknown = |document: &mut Document| {
        places(document, place(&["3"], 1.0), place(&[], 0.0));
    };
    let elsewhere = |document: &mut Document| {
        for held in document.sketch_components.values_mut() {
            *held = component("other");
        }
    };
    let feature = |document: &mut Document| document.component = Some(component("other"));
    for change in [unknown, elsewhere, feature] {
        let mut document = of_root_sketch(10.0);
        change(&mut document);
        let stated = document.stated();
        assert_eq!((context(&stated), height(&stated)), (None, None));
        assert!(stated.lost(HOLDER), "{:?}", stated.losses);
    }
}
