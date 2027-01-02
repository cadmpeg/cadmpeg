// SPDX-License-Identifier: Apache-2.0
//! Profiles in another component.

use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, PickContext, StepRef};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;

use super::*;
use crate::design_v11::body::tests::{noted_with, occurrence};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignOccurrencePlace;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::DesignProfilePlaces;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

const PLACEMENT: &str = "f3d:ProfilePlacement";
const HOLDER: &str = "the component that holds the profile selection";
const OMITTED: F3dLossCode = F3dLossCode::FeatureDesignOperandOmitted;

pub(in crate::design_v11) fn component(name: &str) -> ProductDefinitionId {
    ProductDefinitionId::mint(format!("f3d:model:component#{name}")).unwrap()
}

pub(in crate::design_v11) fn place(keys: &[&str], z: f64) -> DesignOccurrencePlace {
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

pub(in crate::design_v11) fn path(keys: &[&str]) -> OccurrencePath {
    OccurrencePath(
        keys.iter()
            .map(|key| PathStep::new(StepRef::Occurrence(occurrence(key))))
            .collect(),
    )
}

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

pub(in crate::design_v11) fn raised(z: f64) -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, z],
    ])
}

/// The place of a component that a quarter turn about its X axis moves.
pub(in crate::design_v11) fn turned_place(keys: &[&str]) -> DesignOccurrencePlace {
    DesignOccurrencePlace {
        placement: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]
        .try_into()
        .unwrap(),
        ..place(keys, 0.0)
    }
}

/// The transform of an occurrence at [`turned_place`].
pub(in crate::design_v11) fn turned() -> Option<Transform> {
    Transform::affine([
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, -1.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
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

fn silent(stated: &Stated) -> bool {
    context(stated).is_none()
        && height(stated).is_none()
        && !noted_with(stated, OMITTED, PLACEMENT)
        && !noted_with(stated, OMITTED, "profile")
}

fn assert_charged_alone(stated: &Stated, charged: bool) {
    let picks = picks(&extrude(stated).profile);
    assert!(picks.iter().all(|pick| pick.context.is_none()), "{picks:?}");
    assert_eq!(height(stated), None);
    assert!(!noted_with(stated, OMITTED, PLACEMENT));
    assert_eq!(
        noted_with(stated, OMITTED, "profile"),
        charged,
        "{:?}",
        stated.losses
    );
}

fn paste(document: &mut Document) {
    let mut holder = ProductDefinition::new(component("holder"), Storage::Embedded);
    holder.occurrences = std::mem::replace(
        &mut document.definitions[0].occurrences,
        vec![occurrence("2")],
    );
    document
        .occurrences
        .push(Occurrence::new(occurrence("2"), holder.id.clone(), None));
    document.definitions.push(holder);
}

fn assert_uncharged(stated: &Stated) {
    assert_eq!(height(stated), None);
    assert!(!noted_with(stated, OMITTED, PLACEMENT));
    assert!(!noted_with(stated, OMITTED, "profile"));
}

#[test]
fn a_profile_whose_component_stands_as_at_the_pick_states_the_component_alone() {
    let mut document = of_root_sketch(10.0);
    let stated = document.stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_uncharged(&stated);
    paste(&mut document);
    let stated = document.stated();
    assert!(reaches_root(&stated, &["2", "1"]), "{:?}", context(&stated));
    assert_uncharged(&stated);
}

#[test]
fn a_profile_whose_component_has_the_frame_of_the_feature_states_nothing() {
    let mut document = of_root_sketch(0.0);
    places(&mut document, place(&["1"], 0.0), place(&[], 0.0));
    assert!(silent(&document.stated()));
}

#[test]
fn a_component_that_moved_since_the_pick_states_the_placement_at_the_pick() {
    let stated = of_root_sketch(30.0).stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), Some(-10.0));
    assert!(noted_with(&stated, OMITTED, PLACEMENT));
}

#[test]
fn a_component_pasted_into_another_one_since_the_pick_is_named_where_it_is() {
    let mut document = of_root_sketch(30.0);
    places(&mut document, place(&["1"], 0.0), place(&[], 0.0));
    paste(&mut document);
    let stated = document.stated();
    assert!(reaches_root(&stated, &["2", "1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), Some(0.0));
    assert!(noted_with(&stated, OMITTED, PLACEMENT));
}

#[test]
fn a_profile_in_a_child_component_states_the_occurrence() {
    let mut document = of_root_sketch(10.0);
    document.component = None;
    for held in document.sketch_components.values_mut() {
        *held = component("n");
    }
    places(&mut document, place(&[], 0.0), place(&["1"], 1.0));
    let stated = document.stated();
    let Some(PickContext::Occurrence(held)) = context(&stated) else {
        panic!("an occurrence: {:?}", context(&stated))
    };
    assert_eq!(*held, path(&["1"]));
    assert_uncharged(&stated);

    document.occurrences[0].transform = raised(30.0);
    let stated = document.stated();
    let Some(PickContext::Occurrence(held)) = context(&stated) else {
        panic!("an occurrence: {:?}", context(&stated))
    };
    assert_eq!(*held, path(&["1"]));
    assert_eq!(height(&stated), Some(10.0));
}

#[test]
fn a_component_that_does_not_read_needs_no_context_in_the_frame_of_the_feature() {
    for (z, charged) in [(0.0, false), (10.0, true)] {
        let mut document = of_root_sketch(z);
        document.component = None;
        document.sketch_components.clear();
        places(&mut document, place(&["1"], 0.0), place(&[], 0.0));
        assert_charged_alone(&document.stated(), charged);
    }
}

#[test]
fn an_extrude_without_a_component_takes_none_from_its_path() {
    let root: &[&str] = &[];
    for source in [root, &["2"]] {
        for z in [10.0, 30.0] {
            let mut document = of_root_sketch(z);
            document.component = None;
            document.sketch_components.clear();
            let mut other = Occurrence::new(occurrence("2"), component("other"), None);
            other.transform = raised(20.0);
            document.definitions[0].occurrences.push(other.id.clone());
            document.occurrences.push(other);
            let height = if source.is_empty() { 0.0 } else { 2.0 };
            places(&mut document, place(&["1"], 1.0), place(source, height));
            assert_charged_alone(&document.stated(), true);
        }
    }
}

#[test]
fn a_sketch_without_a_component_takes_none_from_its_path() {
    for z in [10.0, 30.0] {
        let mut document = of_root_sketch(z);
        document.component = None;
        document.sketch_components.clear();
        places(&mut document, place(&[], 0.0), place(&["1"], 1.0));
        assert_charged_alone(&document.stated(), true);
    }
}

#[test]
fn a_profile_that_also_selects_in_the_component_of_the_feature_states_no_placement() {
    for z in [10.0, 30.0] {
        let mut document = of_root_sketch(z);
        let root = document.sketches.entities[0].id.clone();
        let mut own = document.sketches.entities[0].clone();
        own.id = SketchEntityId::mint("f3d:model:sketch-entity#own").unwrap();
        own.sketch = SketchId::mint("f3d:model:sketch#own").unwrap();
        document
            .sketch_components
            .insert(own.sketch.clone(), component("n"));
        let selected = DesignSelectedProfile::Entities(vec![root, own.id.clone()]);
        document.sketches.entities.push(own);
        document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
            profile: Some(selected),
            ..DesignSweptSelection::default()
        });
        let stated = document.stated();
        assert_eq!(picks(&extrude(&stated).profile).len(), 2);
        assert_charged_alone(&stated, true);
    }
}

#[test]
fn a_placement_of_the_file_itself_does_not_move_its_root_component() {
    for z in [10.0, 30.0] {
        let mut document = of_root_sketch(z);
        places(&mut document, place(&["1"], 1.0), place(&["3"], 0.0));
        let mut assembly = ProductDefinition::new(component("assembly"), Storage::Embedded);
        assembly.occurrences = vec![occurrence("9")];
        let mut placed = Occurrence::new(occurrence("9"), crate::tree::file_root_id(), None);
        placed.transform = raised(50.0);
        document.occurrences.push(placed);
        document.definitions.push(assembly);
        assert_charged_alone(&document.stated(), true);
    }
}

type Change = fn(&mut Document);

#[test]
fn a_component_that_the_design_does_not_confirm_is_charged() {
    let unknown = |document: &mut Document| {
        places(document, place(&["3"], 1.0), place(&[], 0.0));
    };
    let elsewhere = |document: &mut Document| {
        for held in document.sketch_components.values_mut() {
            *held = component("n");
        }
    };
    let feature = |document: &mut Document| {
        document.component = Some(component("other"));
        let mut other = Occurrence::new(occurrence("4"), component("other"), None);
        other.transform = raised(10.0);
        document.definitions[0].occurrences.push(other.id.clone());
        document.occurrences.push(other);
    };
    let changes: [Change; 3] = [unknown, elsewhere, feature];
    for change in changes {
        for z in [10.0, 30.0] {
            let mut document = of_root_sketch(z);
            change(&mut document);
            assert_charged_alone(&document.stated(), true);
        }
    }
}

/// [`of_root_sketch`] as a member of an archive.
fn of_member(z: f64) -> Document {
    let mut document = of_root_sketch(z).in_archive();
    document.sketch_components.clear();
    let sketch = add_sketch(&mut document);
    document
        .sketch_components
        .insert(sketch, crate::tree::file_root_id());
    document
}

#[test]
fn a_profile_of_an_archive_member_states_the_placement_whether_or_not_it_moved() {
    for z in [10.0, 30.0] {
        let stated = of_member(z).stated();
        assert_eq!(height(&stated), Some(-10.0), "{z}");
        assert_eq!(context(&stated), None, "{z}");
        assert!(noted_with(&stated, OMITTED, PLACEMENT), "{z}");
        assert!(!noted_with(&stated, OMITTED, HOLDER), "{z}");
    }
}

#[test]
fn a_member_that_states_its_component_follows_the_rules_of_the_root_document() {
    let stands = of_member(10.0).stating_component().stated();
    assert!(reaches_root(&stands, &["1"]), "{:?}", context(&stands));
    assert_uncharged(&stands);
    let moved = of_member(30.0).stating_component().stated();
    assert_eq!(height(&moved), Some(-10.0));
    assert!(reaches_root(&moved, &["1"]), "{:?}", context(&moved));
    assert!(noted_with(&moved, OMITTED, PLACEMENT));
    assert!(!noted_with(&moved, OMITTED, HOLDER));
}

#[test]
fn a_member_whose_sketch_states_no_component_keeps_the_rules_of_a_member() {
    let mut unread = of_member(10.0).stating_component();
    unread.sketch_components.clear();
    let stated = unread.stated();
    assert_eq!(height(&stated), Some(-10.0));
    assert_eq!(context(&stated), None);
    assert!(noted_with(&stated, OMITTED, PLACEMENT));
    assert!(noted_with(&stated, OMITTED, HOLDER), "{:?}", stated.losses);

    let mut outside = of_member(10.0).stating_component();
    for held in outside.sketch_components.values_mut() {
        *held = component("outside");
    }
    assert_charged_alone(&outside.stated(), true);
}

/// `document` with a curve of a spatial Sketch of `owner` as its profile.
fn of_spatial_curve(document: Document, owner: Option<ProductDefinitionId>) -> Document {
    let (mut document, edge) = super::spatial_profile::with_spatial_point(document, 0.0);
    document.records.design_parameter_scopes[0].swept_selection = Some(DesignSweptSelection {
        profile: Some(DesignSelectedProfile::SpatialEntities(vec![edge])),
        ..DesignSweptSelection::default()
    });
    document.sketch_components.clear();
    document.spatial_sketch_component = owner;
    document
}

/// `document` with a native pick within a spatial Sketch of `owner` as its
/// profile.
fn within_spatial_sketch(document: Document, owner: Option<ProductDefinitionId>) -> Document {
    let mut document = of_spatial_curve(document, owner);
    document.records.design_parameter_scopes[0].swept_selection = None;
    document.sketches.records.clear();
    document.sketches.entities.clear();
    document
}

fn spatial_context(stated: &Stated) -> Option<&PickContext> {
    let [pick] = picks(&extrude(stated).profile) else {
        panic!("one pick")
    };
    assert!(
        matches!(
            pick.target,
            PickTarget::SpatialSketchEntity(_)
                | PickTarget::Native {
                    within: Some(NativeOwner::SpatialSketch(_))
                }
        ),
        "{pick:?}"
    );
    pick.context.as_ref()
}

fn from_root() -> PickContext {
    PickContext::InContext {
        assembly: cadmpeg_ir::design::selection::DefinitionRef::new(crate::tree::file_root_id()),
        own: Some(path(&["1"])),
        target: None,
    }
}

type OfSpatialSketch = fn(Document, Option<ProductDefinitionId>) -> Document;

const OF_SPATIAL_SKETCH: [OfSpatialSketch; 2] = [of_spatial_curve, within_spatial_sketch];

#[test]
fn a_profile_of_a_spatial_sketch_follows_the_rules_of_a_planar_one() {
    let root = crate::tree::file_root_id;
    for select in OF_SPATIAL_SKETCH {
        let stands = select(of_root_sketch(10.0), Some(root())).stated();
        assert_eq!(spatial_context(&stands), Some(&from_root()));
        assert_uncharged(&stands);

        let moved = select(of_root_sketch(30.0), Some(root())).stated();
        assert_eq!(spatial_context(&moved), Some(&from_root()));
        assert_eq!(height(&moved), Some(-10.0));
        assert!(noted_with(&moved, OMITTED, PLACEMENT));
        assert!(!noted_with(&moved, OMITTED, HOLDER));

        let mut document = select(of_root_sketch(0.0), Some(root()));
        places(&mut document, place(&["1"], 0.0), place(&[], 0.0));
        let one_frame = document.stated();
        assert_eq!(spatial_context(&one_frame), None);
        assert_uncharged(&one_frame);

        for z in [10.0, 30.0] {
            let elsewhere = select(of_root_sketch(z), Some(component("n"))).stated();
            assert_charged_alone(&elsewhere, true);
        }
    }
}

#[test]
fn a_member_profile_of_a_spatial_sketch_follows_the_rules_of_a_planar_one() {
    let root = crate::tree::file_root_id;
    for select in OF_SPATIAL_SKETCH {
        for (z, kept) in [(10.0, None), (30.0, Some(-10.0))] {
            let member = of_member(z).stating_component();
            let stated = select(member, Some(root())).stated();
            assert_eq!(spatial_context(&stated), Some(&from_root()), "{z}");
            assert_eq!(height(&stated), kept, "{z}");
            assert!(!noted_with(&stated, OMITTED, HOLDER), "{z}");
        }
        let member = of_member(10.0).stating_component();
        let unread = select(member, None).stated();
        assert_eq!(spatial_context(&unread), None);
        assert_eq!(height(&unread), Some(-10.0));
        assert!(noted_with(&unread, OMITTED, PLACEMENT));
        assert!(noted_with(&unread, OMITTED, HOLDER), "{:?}", unread.losses);
    }
}

/// The normal of the Sketch plane is the Z axis of the root component, which is
/// the Y axis of the turned component of the Extrude.
#[test]
fn the_direction_of_a_spatial_profile_lies_in_the_component_of_the_extrude() {
    for (present, moved) in [(turned(), false), (raised(0.0), true)] {
        let mut document = length(of_root_sketch(0.0), "AlongDistance", 8.0);
        places(&mut document, turned_place(&["1"]), place(&[], 0.0));
        document.occurrences[0].transform = present;
        let stated = of_spatial_curve(document, Some(crate::tree::file_root_id())).stated();
        assert_eq!(spatial_context(&stated), Some(&from_root()));
        assert_eq!(noted_with(&stated, OMITTED, PLACEMENT), moved);
        let Some(ExtrudeDirection::Along { direction, .. }) = &extrude(&stated).direction else {
            panic!("a fixed direction: {:?}", extrude(&stated).direction)
        };
        let direction = *direction.resolved.unwrap().as_raw();
        assert!(
            (direction - Vector3::new(0.0, 1.0, 0.0)).norm() < 1e-12,
            "{direction:?}"
        );
    }
}

#[test]
fn a_profile_of_an_archive_member_with_one_frame_states_nothing() {
    let mut document = of_member(10.0);
    places(&mut document, place(&["1"], 1.0), place(&[], 1.0));
    assert!(silent(&document.stated()));
}

#[test]
fn a_member_component_that_does_not_read_is_charged_beside_the_placement() {
    let path: Change = |document| places(document, place(&["3"], 1.0), place(&[], 0.0));
    let feature: Change = |document| document.member_owner = None;
    let sketch: Change = |document| document.sketch_components.clear();
    for change in [path, feature, sketch] {
        let mut document = of_member(10.0);
        change(&mut document);
        let stated = document.stated();
        assert_eq!(height(&stated), Some(-10.0));
        assert!(noted_with(&stated, OMITTED, PLACEMENT));
        assert!(noted_with(&stated, OMITTED, HOLDER), "{:?}", stated.losses);
    }
}

#[test]
fn a_member_component_that_contradicts_its_path_states_no_placement() {
    let feature: Change = |document| document.member_owner = Some(component("other"));
    let sketch: Change = |document| {
        for held in document.sketch_components.values_mut() {
            *held = component("n");
        }
    };
    for change in [feature, sketch] {
        for source in [0.0, 1.0] {
            let mut document = of_member(10.0);
            places(&mut document, place(&["1"], 1.0), place(&[], source));
            change(&mut document);
            assert_charged_alone(&document.stated(), true);
        }
    }
}

#[test]
fn a_member_profile_with_two_places_for_one_group_states_no_placement() {
    for (z, charged) in [(0.0, false), (1.0, true)] {
        let mut document = of_member(10.0);
        let extrude = document.records.design_parameter_scopes[0].extrude_mut();
        let held = &mut extrude.unwrap().extrude_profile_places;
        *held = vec![
            DesignProfilePlaces {
                group_record_index: 100,
                own: place(&["1"], z),
                source: place(&[], 0.0),
            };
            2
        ];
        assert_charged_alone(&document.stated(), charged);
    }
}

/// `document` with a second profile group of its Sketch that stores `others`.
fn of_two_groups(mut document: Document, others: Option<DesignProfilePlaces>) -> Document {
    let groups = &mut document.records.design_construction_operand_groups;
    let mut second = group(1, 110, &[101], DesignOperandRole::PROFILE);
    second.id = groups[0].id.replace("#100", "#110");
    groups.push(second);
    let extrude = document.records.design_parameter_scopes[0].extrude_mut();
    extrude.unwrap().extrude_profile_places.extend(others);
    document
}

#[test]
fn profile_groups_with_equal_places_state_their_component() {
    let others = DesignProfilePlaces {
        group_record_index: 110,
        own: place(&["1"], 1.0),
        source: place(&[], 0.0),
    };
    let stated = of_two_groups(of_root_sketch(10.0), Some(others.clone())).stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_uncharged(&stated);

    let stated = of_two_groups(of_root_sketch(30.0), Some(others.clone())).stated();
    assert!(reaches_root(&stated, &["1"]), "{:?}", context(&stated));
    assert_eq!(height(&stated), Some(-10.0));

    let stated = of_two_groups(of_member(10.0), Some(others)).stated();
    assert_eq!(context(&stated), None);
    assert_eq!(height(&stated), Some(-10.0));
    assert!(!noted_with(&stated, OMITTED, HOLDER), "{:?}", stated.losses);
}

#[test]
fn profile_groups_without_equal_places_state_no_component() {
    let places = |own, source| {
        Some(DesignProfilePlaces {
            group_record_index: 110,
            own: place(&["1"], own),
            source: place(&[], source),
        })
    };
    for others in [None, places(2.0, 0.0), places(1.0, 0.5)] {
        for document in [of_root_sketch(10.0), of_member(10.0)] {
            assert_charged_alone(&of_two_groups(document, others.clone()).stated(), true);
        }
    }
}
