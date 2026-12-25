// SPDX-License-Identifier: Apache-2.0
//! The parent plane of an offset work plane in another component than the plane.

use super::*;
use crate::design::decode::placement_construction::work_planes::bind;
use crate::design_v11::body::tests::mirror_plane_placement::{
    owner, placed_at, whole, with_part, PART_UUID, PART_XZ, ROOT_UUID, ROOT_XZ,
};
use crate::design_v11::body::tests::STREAM;
use crate::design_v11::parameters::OwnerPlace;
use crate::records::feature::scope::{DesignWorkPlaneInput, DesignWorkPlaneInputSelection};
use crate::records::placement_construction::{DesignPlacementConstruction, PlacementReference};
use crate::test_support::origin_types::persistent_selection_row;
use crate::test_support::work_plane::{placements, scope_named};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickContext, PrincipalEntity};
use cadmpeg_ir::scalar::FiniteReal;

const ALONG: u32 = 408;
const PATH: u32 = 410;
const PARENT: u32 = 301;
const PARENT_PLACEMENT: u32 = 777;
/// The height of the parent work plane above the XZ plane, in centimetres.
const PARENT_HEIGHT: f64 = 2.0;
/// The evaluated `AlongDistance` value in millimetres.
const DISTANCE: f64 = 5.0;

/// A placement along the XZ plane at `height` centimetres.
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

/// The parent pick of an offset work plane of the part, where `in_part`, or of
/// the root component. The parent is the XZ origin plane `origin`, or else a
/// work plane of the component `parent`.
fn parent_pick(in_part: bool, origin: Option<u64>, parent: &str) -> Picked {
    let base = if origin.is_some() { 0.0 } else { PARENT_HEIGHT };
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
    plane.work_plane_frame_mut().unwrap().input_selections =
        Some(vec![DesignWorkPlaneInput::Entity(
            DesignWorkPlaneInputSelection {
                record_index: PATH,
                primary_identity: origin.unwrap_or(u64::from(PARENT) - 1),
                primary_identity_offset: 0,
            },
        )]);
    let mut parent_placement = at_height(PARENT_HEIGHT);
    parent_placement.record_index = u64::from(PARENT_PLACEMENT);
    let held = plane_scope(PARENT, parent, &parent_placement, vec![PARENT_PLACEMENT]);

    let distance = FiniteReal::new(DISTANCE).unwrap();
    let mut document = with_part(Document::new([plane, held]), in_part, &["part"]).parameter(
        "AlongDistance",
        ValueKind::Quantity(Quantity::LENGTH),
        ParameterValue::Number(distance),
    );
    document.records.design_types.push(persistent_selection_row(
        "f3d:Design/MetaStream.dat",
        [u64::from(PATH)],
    ));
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

    let FeatureOperation::Datum(datum) = document.stated().operation else {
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
