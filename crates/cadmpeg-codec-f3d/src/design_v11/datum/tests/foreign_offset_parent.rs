// SPDX-License-Identifier: Apache-2.0
//! The parent plane of an offset work plane in another component than the plane.

use super::*;
use crate::design::decode::placement_construction::work_planes::bind;
use crate::design_v11::body::tests::datum_contexts::{body_context, with_body_contexts};
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, PART_XZ, ROOT_UUID, ROOT_XZ,
};
use crate::design_v11::body::tests::STREAM;
use crate::design_v11::extrude::tests::profile_place::{place, raised};
use crate::design_v11::parameters::OwnerPlace;
use crate::test_support::origin_types::{persistent_selection_row, recipe_selection_row};
use crate::test_support::work_plane::{placements, scope_named};
use cadmpeg_f3d_native::records::entity_header::SegmentType;
use cadmpeg_f3d_native::records::feature::extrude::profile_places::{
    DesignInputPlaces, DesignProfilePlaces,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignWorkPlaneInput, DesignWorkPlaneInputSelection, DesignWorkPlaneRecipeInput,
};
use cadmpeg_f3d_native::records::placement_construction::{
    DesignPlacementConstruction, PlacementReference,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickContext, PrincipalEntity};
use cadmpeg_ir::scalar::FiniteReal;

const ALONG: u32 = 408;
const PATH: u32 = 410;
const PARENT: u32 = 301;
const PARENT_PLACEMENT: u32 = 777;
const PARENT_HEIGHT: f64 = 2.0;
const DISTANCE: f64 = 5.0;

fn at_height(height: f64) -> DesignPlacementConstruction {
    let mut placement = placements().remove(0);
    placement
        .fields
        .matrix
        .as_mut()
        .expect("the fixture placement stores a matrix")
        .value = [
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, height],
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]
    .try_into()
    .unwrap();
    placement
}

fn plane_scope(
    record: u32,
    component: &str,
    placement: &DesignPlacementConstruction,
    references: Vec<u32>,
) -> DesignParameterScope {
    let id = format!("{STREAM}:design-parameter-scope#{record}");
    let mut scope = scope_named(&id, record, references);
    assert!(bind(
        std::slice::from_mut(&mut scope),
        std::slice::from_ref(placement)
    )
    .is_empty());
    scope.product_owner = Some(owner(component));
    scope
}

/// A plane at [`DISTANCE`] from a parent at the height `base`, in the part or in
/// the root component, with the other scopes `held`. The record [`PATH`], of the
/// type `row`, selects the parent.
fn offset_plane(
    in_part: bool,
    base: f64,
    row: SegmentType,
    (selection, held): (DesignWorkPlaneInput, Vec<DesignParameterScope>),
    places: &[&str],
) -> Document {
    let mut placement = at_height(base + DISTANCE / 10.0);
    placement.fields.ref_type.value = 2;
    placement.fields.values.count.value = 1;
    let mut along = vec![1];
    along.extend_from_slice(&u64::from(ALONG).to_le_bytes());
    along.extend_from_slice(&[0, 0]);
    placement.fields.values.members = vec![PlacementReference::new(0, along).unwrap()];
    placement.fields.extra_offset = None;
    let lead = u32::try_from(placement.record_index).unwrap();
    let component = if in_part { PART_UUID } else { ROOT_UUID };
    let mut plane = plane_scope(1, component, &placement, vec![ALONG, PATH, lead]);
    plane.work_plane_frame_mut().unwrap().input_selections = Some(vec![selection]);

    let distance = FiniteReal::new(DISTANCE).unwrap();
    let scopes = std::iter::once(plane).chain(held).collect::<Vec<_>>();
    let mut document = with_part(Document::new(scopes), in_part, places).parameter(
        "AlongDistance",
        ValueKind::Quantity(Quantity::LENGTH),
        ParameterValue::Number(distance),
    );
    document.records.design_types.push(row);
    document
        .records
        .design_placement_constructions
        .push(placement);
    let native = format!("{STREAM}:design-parameter#{ALONG}");
    document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        OwnerPlace {
            list: (STREAM.to_owned(), 1),
            ordinal: 0,
            owner_index: ALONG,
            evaluated: distance,
        },
    );
    document
}

fn parent_pick(in_part: bool, origin: Option<u64>, parent: &str) -> Picked {
    let base = if origin.is_some() { 0.0 } else { PARENT_HEIGHT };
    let selection = DesignWorkPlaneInput::Entity(DesignWorkPlaneInputSelection {
        record_index: PATH,
        primary_identity: origin.unwrap_or(u64::from(PARENT) - 1),
        primary_identity_offset: 0,
    });
    let mut placement = at_height(PARENT_HEIGHT);
    placement.record_index = u64::from(PARENT_PLACEMENT);
    let held = plane_scope(PARENT, parent, &placement, vec![PARENT_PLACEMENT]);
    let row = persistent_selection_row("f3d:Design/MetaStream.dat", [u64::from(PATH)]);
    let document = offset_plane(in_part, base, row, (selection, vec![held]), &["part"]);
    parent_of(document.stated().operation)
}

/// The sole pick of the sole input of a plane.
fn parent_of(operation: FeatureOperation) -> Picked {
    let FeatureOperation::Datum(datum) = operation else {
        panic!("a work plane")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("a plane")
    };
    let Some(InputReference::Picks(selection)) = &plane.inputs[0].reference else {
        panic!("a picked parent")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named parent")
    };
    picks.as_slice()[0].clone()
}

/// cadir-v11.md §5.8: a pick resolves in the component of its feature unless its
/// context names another one.
#[test]
fn the_parent_of_an_offset_plane_states_the_component_that_holds_it() {
    let from_part = PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at("part")),
        target: None,
    };
    let in_part = PickContext::Occurrence(placed_at("part"));
    for (inside, origin, parent, context) in [
        (true, Some(ROOT_XZ), ROOT_UUID, Some(from_part.clone())),
        (true, Some(PART_XZ), ROOT_UUID, None),
        (false, Some(ROOT_XZ), ROOT_UUID, None),
        (true, None, ROOT_UUID, Some(from_part)),
        (true, None, PART_UUID, None),
        (false, None, PART_UUID, Some(in_part)),
    ] {
        let pick = parent_pick(inside, origin, parent);
        let named = match origin {
            Some(_) => matches!(
                pick.target,
                PickTarget::Principal {
                    entity: PrincipalEntity::XzPlane,
                    container: None,
                }
            ),
            None => matches!(pick.target, PickTarget::Datum { part: None, .. }),
        };
        assert!(named, "{inside} {origin:?} {parent}: {:?}", pick.target);
        assert_eq!(pick.context, context, "{inside} {origin:?} {parent}");
    }
}

/// An offset plane whose parent is a face, by a recipe, with the locators of its
/// placement: the occurrence of the part at `own`, raised by `z` centimetres at
/// the pick, and the component `named`.
fn face_offset(in_part: bool, own: &str, z: f64, named: &str, places: &[&str]) -> Document {
    let selection = DesignWorkPlaneInput::Recipe(DesignWorkPlaneRecipeInput {
        record_index: PATH,
        recipe_id: "recipe".to_owned(),
        recipe_kind: ConstructionRecipeKind::Face,
    });
    let row = recipe_selection_row("f3d:Design/MetaStream.dat", [u64::from(PATH)]);
    let document = offset_plane(in_part, 0.0, row, (selection, Vec::new()), places);
    let mut document = with_body_contexts(document);
    let group = document.records.design_placement_constructions[0].record_index;
    let (part, root) = (place(&[own], z), place(&[], 0.0));
    let (own, source) = if in_part { (part, root) } else { (root, part) };
    document.records.design_parameter_scopes[0].input_places = vec![DesignInputPlaces {
        input: PATH,
        context_id: body_context(named).try_into().unwrap(),
        selects_elsewhere: false,
        places: DesignProfilePlaces {
            group_record_index: u32::try_from(group).unwrap(),
            own,
            source,
        },
    }];
    document
}

const UNPLACED: F3dLossCode = F3dLossCode::FeatureOccurrencePathUnresolved;

/// Whether the loss of an earlier place at the pick is charged.
fn has_moved(losses: &[LossNote]) -> bool {
    let omitted = F3dLossCode::FeatureDesignOperandOmitted.kind();
    let mut losses = losses.iter().filter(|loss| loss.code == omitted);
    losses.any(|loss| loss.message.contains("at the pick"))
}

fn from_root(own: &str) -> PickContext {
    PickContext::InContext {
        assembly: whole(crate::tree::file_root_id()),
        own: Some(placed_at(own)),
        target: None,
    }
}

#[test]
fn a_parent_face_states_the_component_that_its_locators_name() {
    for (in_part, named, context) in [
        (true, ROOT_UUID, Some(from_root("2"))),
        (
            false,
            PART_UUID,
            Some(PickContext::Occurrence(placed_at("2"))),
        ),
        (true, PART_UUID, None),
    ] {
        let stated = face_offset(in_part, "2", 0.0, named, &["1", "2"]).stated();
        assert!(!stated.noted(UNPLACED) && !has_moved(&stated.losses));
        let pick = parent_of(stated.operation);
        assert_eq!(pick.target, PickTarget::Native { within: None });
        assert!(pick.witness.is_some());
        assert_eq!(pick.context, context, "{in_part} {named}");
    }
    let mut unlocated = face_offset(true, "1", 0.0, ROOT_UUID, &["1"]);
    unlocated.records.design_parameter_scopes[0].input_places = Vec::new();
    let stated = unlocated.stated();
    assert!(!stated.noted(UNPLACED));
    assert_eq!(parent_of(stated.operation).context, None);
}

#[test]
fn a_parent_face_whose_component_is_not_placed_states_none_and_is_charged() {
    let unknown = "aaaaaaaa-bbbb-4ccc-8ddd-000000000009";
    for (own, named, elsewhere) in [
        ("9", ROOT_UUID, false),
        ("2", unknown, false),
        ("2", ROOT_UUID, true),
    ] {
        let mut document = face_offset(true, own, 0.0, named, &["1", "2"]);
        document.records.design_parameter_scopes[0].input_places[0].selects_elsewhere = elsewhere;
        let stated = document.stated();
        assert!(stated.noted(UNPLACED), "{own} {named} {elsewhere}");
        assert_eq!(parent_of(stated.operation).context, None);
    }
}

/// Without one frame at the pick, the present occurrence is the nearest place.
/// With one, the pick has its place in the component of the plane.
#[test]
fn a_parent_face_whose_component_moved_since_the_pick_is_charged() {
    for (picked, z, placed, moved) in [
        (1.0, 10.0, true, false),
        (1.0, 30.0, true, true),
        (0.0, 0.0, true, false),
        (0.0, 30.0, false, true),
    ] {
        let mut document = face_offset(true, "1", picked, ROOT_UUID, &["1"]);
        document.occurrences[0].transform = raised(z);
        let stated = document.stated();
        assert!(!stated.noted(UNPLACED), "{picked} {z}");
        assert_eq!(has_moved(&stated.losses), moved, "{picked} {z}");
        let context = placed.then(|| from_root("1"));
        assert_eq!(parent_of(stated.operation).context, context, "{picked} {z}");
    }
}
