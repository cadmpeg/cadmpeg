// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::decode::placement_construction::work_planes::bind;
use crate::design_v11::parameters::OwnerPlace;
use crate::records::entity_header::{BaseTypeGuid, SegmentType, SegmentTypeData};
use crate::records::feature::path_features::pipe::SELECTION_BASE;
use crate::records::feature::scope::{
    DesignWorkPlaneInput, DesignWorkPlaneInputSelection, DesignWorkPlaneSketchCurveInput,
};
use crate::records::placement_construction::PlacementReference;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FiniteReal;

const OWNER: u32 = 471;
const AXIS: u32 = 476;
const SKETCH: u32 = 100;
const CURVE_RECORD: u32 = 21;
const CURVE_ID: u64 = 11;
const SELECTION_GUID: &str = "5A1BF548-241F-46FD-9FB5-E4B05126EB9D";

/// The target of the axis input of a compact angle plane whose reference table
/// is its `RotateAngle` owner, the selection `AXIS` and the placement, where
/// the frame records `selections` and the design holds one sketch line.
fn axis_target(selections: Vec<DesignWorkPlaneInput>) -> PickTarget {
    let mut placement = crate::test_support::work_plane::placements().remove(0);
    placement.fields.ref_type.value = ANGLE_REF_TYPE;
    let mut owner = vec![1];
    owner.extend_from_slice(&u64::from(OWNER).to_le_bytes());
    owner.extend_from_slice(&[0, 0]);
    placement.fields.values.count.value = 1;
    placement.fields.values.members = vec![PlacementReference::new(0, owner).unwrap()];
    placement.fields.extra_offset = None;
    let members = [u64::from(OWNER), u64::from(AXIS), placement.record_index];
    let mut scopes = vec![crate::test_support::work_plane::scope_referencing(&members)];
    assert!(bind(&mut scopes, std::slice::from_ref(&placement)).is_empty());
    scopes[0].work_plane_frame_mut().unwrap().input_selections = Some(selections);
    let list = (
        crate::ids::native_stream(&scopes[0].id).unwrap().to_owned(),
        scopes[0].record_index,
    );
    let mut document = Document::new(scopes);
    document
        .records
        .design_placement_constructions
        .push(placement);
    document.records.design_types.push(
        SegmentType::try_new(
            "f3d:Design/MetaStream.dat:design-type#0".to_owned(),
            SegmentTypeData {
                byte_offset: 0,
                type_guid: SELECTION_GUID.to_owned().try_into().unwrap(),
                type_guid_offset: 0,
                base_type_guid: BaseTypeGuid::Guid {
                    value: SELECTION_BASE.to_owned().try_into().unwrap(),
                    offset: 0,
                },
                version: 1,
                version_offset: 0,
                module: "Fusion".into(),
                entities: ReferenceRun::unlocated(vec![u64::from(AXIS)]),
            },
        )
        .unwrap(),
    );
    let sketch = DesignSketchPlacement {
        id: "f3d:Design/BulkStream.dat:design-sketch-placement#100".to_owned(),
        scope_record_index: None,
        entity_id: format!("Sketch_{SKETCH}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: SKETCH,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let sketch_id = crate::record_ids::neutral_sketch_id(&sketch);
    document.records.design_sketch_placements.push(sketch);
    let native_id = "f3d:Design/BulkStream.dat:sketch-curve-identity#21";
    document
        .records
        .sketch_curve_identities
        .push(SketchCurveIdentity {
            id: native_id.to_owned(),
            record_index: CURVE_RECORD,
            owner_reference: Some(SKETCH),
            geometry_group: None,
            class_tag: "289".to_owned().try_into().unwrap(),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(CURVE_ID).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: Some(0),
            construction: Some(false),
            fixed: Some(false),
        });
    document.sketches.entities.push(SketchEntity {
        id: SketchEntityId::mint("f3d:model:sketch-entity#11").unwrap(),
        sketch: sketch_id,
        definition: EntityDefinition::Free(PlanarCurve::Point(
            cadmpeg_ir::units::FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
        )),
        roles: Vec::new(),
        construction: Some(false),
        centerline: None,
        native: None,
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
        native_ref: cadmpeg_ir::native::native_record_id(native_id),
    });
    let angle = FiniteReal::new(0.5).unwrap();
    document = document.parameter(
        "RotateAngle",
        ValueKind::Quantity(Quantity::ANGLE),
        ParameterValue::Number(angle),
    );
    let native = format!("f3d:Design/BulkStream.dat:design-parameter#{OWNER}");
    document.parameters[0].native_ref = cadmpeg_ir::native::native_record_id(native.clone());
    document.places.insert(
        native,
        OwnerPlace {
            list,
            ordinal: 0,
            owner_index: OWNER,
            evaluated: angle,
        },
    );
    let stated = document.stated();
    let FeatureOperation::Datum(datum) = stated.operation else {
        panic!("expected a datum")
    };
    let DatumElement::Plane(plane) = datum.element else {
        panic!("expected a plane")
    };
    let [axis, angle] = plane.inputs.as_slice() else {
        panic!("one axis and one angle input: {:?}", stated.losses)
    };
    assert_eq!(axis.role.as_ref().unwrap().relation, Relation::Coincident);
    assert_eq!(angle.role.as_ref().unwrap().relation, Relation::Angle);
    let Some(InputReference::Picks(selection)) = &axis.reference else {
        panic!("a selection")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert_eq!(
        pick.native.as_ref().map(|name| &name.value),
        Some(&NativeNameValue::Integers(vec![i64::from(AXIS)]))
    );
    pick.target.clone()
}

fn entity(primary_identity: u64) -> DesignWorkPlaneInput {
    DesignWorkPlaneInput::Entity(DesignWorkPlaneInputSelection {
        record_index: AXIS,
        primary_identity,
        primary_identity_offset: 0,
    })
}

fn curve(sketch: u64, curve_identity: u64) -> DesignWorkPlaneInput {
    DesignWorkPlaneInput::SketchCurve(DesignWorkPlaneSketchCurveInput {
        record_index: AXIS,
        sketch_placement_record: sketch,
        curve_identity,
        sketch_placement_offset: 0,
    })
}

#[test]
fn a_compact_angle_plane_names_the_sketch_line_that_its_selection_identifies() {
    let line =
        PickTarget::SketchEntity(SketchEntityId::mint("f3d:model:sketch-entity#11").unwrap());
    for selection in [
        curve(u64::from(SKETCH), CURVE_ID),
        entity(u64::from(CURVE_RECORD)),
    ] {
        assert_eq!(axis_target(vec![selection]), line);
    }
}

#[test]
fn a_compact_angle_plane_keeps_a_selection_that_identifies_no_one_line() {
    for selections in [
        vec![curve(u64::from(SKETCH), CURVE_ID + 1)],
        vec![curve(u64::from(SKETCH) + 1, CURVE_ID)],
        vec![entity(u64::from(CURVE_RECORD) + 1)],
        vec![
            entity(u64::from(CURVE_RECORD)),
            entity(u64::from(CURVE_RECORD)),
        ],
    ] {
        assert_eq!(axis_target(selections), PickTarget::Native { within: None });
    }
}
