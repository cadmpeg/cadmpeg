// SPDX-License-Identifier: Apache-2.0
//! The Sketch whose plane a work axis is normal to at a sketch point.

use super::super::super::body::tests::scope_at;
use super::*;
use cadmpeg_f3d_native::bytes::reference_fields::{read_reference_fields, ReadField};
use cadmpeg_f3d_native::records::feature::datum_input::DesignDatumInput;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;
use cadmpeg_f3d_native::records::feature::work_axes::{
    AxisReferenceRun, DesignWorkAxisCandidate, DesignWorkAxisConstruction, DesignWorkAxisSource,
};
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    EntityDefinition, PlanarCurve, Sketch, SketchEntity, SketchPlane, SketchSolve,
};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, FiniteReal, UnitVector3};

const SKETCH_SCOPE: u32 = 77;
const SKETCH_ENTITY: u32 = 73;
const PROFILE: u32 = 42;
const POINT: u32 = 43;
const POINT_ID: &str = "f3d:Design/BulkStream.dat:sketch-point#7";
const X: [f64; 3] = [1.0, 0.0, 0.0];
const Y: [f64; 3] = [0.0, 1.0, 0.0];
const Z: [f64; 3] = [0.0, 0.0, 1.0];

/// An axis through (10, 20, 30) along +z, by `refType` 18, from a profile of a
/// Sketch and from a point that `point_id` names.
fn axis_scope(point_id: Option<&str>) -> DesignParameterScope {
    let real = |value: f64| ReadField::Value(FiniteReal::new(value).unwrap());
    let reference = |record: u32| {
        let mut bytes = vec![1];
        bytes.extend_from_slice(&u64::from(record).to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        read_reference_fields(&bytes, 0).fields.into_owned()
    };
    let mut scope = scope(DesignFeatureKind::WorkAxis);
    scope.datum_inputs = vec![
        DesignDatumInput {
            record_index: PROFILE,
            sketch_scope_record_index: Some(SKETCH_SCOPE),
            ..DesignDatumInput::default()
        },
        DesignDatumInput {
            record_index: POINT,
            point_native_id: point_id.map(str::to_owned),
            ..DesignDatumInput::default()
        },
    ];
    let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
        panic!("axis payload")
    };
    *slot = Some(DesignWorkAxisConstruction {
        candidates: vec![DesignWorkAxisCandidate {
            origin: [real(1.0), real(2.0), real(3.0)],
            displacement: [real(0.0), real(0.0), real(1.0)],
            source: Some(DesignWorkAxisSource::PointDirection {
                bounding_box_index: ReadField::Value(8),
                point_parameters: [real(0.0), real(0.0)],
                reference_type: ReadField::Value(18),
                tangent_prefix: ReadField::Value(0),
                tangent: [real(0.0), real(0.0), real(0.0)],
                inputs: AxisReferenceRun {
                    declared: ReadField::Value(2),
                    references: vec![reference(PROFILE), reference(POINT)],
                },
            }),
            complete: true,
            ..DesignWorkAxisCandidate::default()
        }],
        ..DesignWorkAxisConstruction::default()
    });
    scope
}

/// A document with `axis` and a Sketch at (10, 0, 10) with the axes `x`, `y`
/// and `z` and a point at `point`.
fn document(
    axis: DesignParameterScope,
    [x, y, z]: [[f64; 3]; 3],
    point: [f64; 2],
) -> (Document, PickTarget) {
    let unit = |axis: [f64; 3]| UnitVector3::normalized(Vector3::from(axis)).unwrap();
    let sketch_scope = scope_at(DesignFeatureKind::Sketch, SKETCH_SCOPE);
    let owner = crate::record_ids::neutral_feature_id(&sketch_scope);
    let placement = DesignSketchPlacement {
        id: format!("f3d:Design/BulkStream.dat:design-sketch-placement#{SKETCH_ENTITY}"),
        scope_record_index: Some(SKETCH_SCOPE),
        entity_id: format!("Sketch_{SKETCH_ENTITY}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: SKETCH_ENTITY,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let sketch = crate::record_ids::neutral_sketch_id(&placement);
    let mut document = Document::new([axis, sketch_scope]);
    document.records.design_sketch_placements.push(placement);
    document.sketches.records.push(Sketch::new(
        sketch.clone(),
        owner,
        SketchPlane::Placed(Box::new(Construction::new(
            Vec::new(),
            Some(FrameValue {
                origin: FinitePoint3::new(Point3::new(10.0, 0.0, 10.0)).unwrap(),
                x_axis: unit(x),
                y_axis: unit(y),
                z_axis: unit(z),
            }),
        ))),
        SketchSolve::new(EvaluationStatus::Current),
    ));
    document.sketches.entities.push(SketchEntity {
        native_ref: cadmpeg_ir::native::native_record_id(POINT_ID),
        ..SketchEntity::new(
            SketchEntityId::mint("synthetic:test:sketch-entity#point").unwrap(),
            sketch.clone(),
            EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(Point2::new(point[0], point[1])).unwrap(),
            )),
        )
    });
    let plane = PickTarget::SketchFrame {
        sketch,
        entity: PrincipalEntity::XyPlane,
    };
    (document, plane)
}

/// The relation and the target of the first input of the axis of `document`,
/// and whether the roles of its inputs are assumed.
fn first_input(document: &Document) -> (Option<Relation>, PickTarget, bool) {
    let stated = document.stated();
    let FeatureOperation::Datum(datum) = &stated.operation else {
        panic!("a datum")
    };
    let DatumElement::Axis(axis) = &datum.element else {
        panic!("an axis")
    };
    let line = axis.resolved.as_ref().expect("the stored line");
    assert_eq!(line.origin.get(), Point3::new(10.0, 20.0, 30.0));
    let input = axis.inputs.first().expect("the profile");
    let Some(InputReference::Picks(selection)) = &input.reference else {
        panic!("a selection")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("a named pick")
    };
    let [pick] = picks.as_slice() else {
        panic!("one pick")
    };
    assert_eq!(
        pick.native.as_ref().unwrap().value,
        NativeNameValue::Integers(vec![i64::from(PROFILE)])
    );
    (
        input.role.as_ref().map(|role| role.relation.clone()),
        pick.target.clone(),
        stated.noted(F3dLossCode::FeatureWorkAxisNormalAtPointRolesAssumed),
    )
}

#[test]
fn an_axis_along_the_normal_of_a_sketch_through_its_point_names_the_sketch() {
    let (document, plane) = document(axis_scope(Some(POINT_ID)), [X, Y, Z], [0.0, 20.0]);
    assert_eq!(
        first_input(&document),
        (Some(Relation::Perpendicular), plane, false)
    );
}

#[test]
fn a_sketch_that_the_stored_line_contradicts_stays_native() {
    let [down, back] = [Z, Y].map(|axis| axis.map(|value| -value));
    for (case, point_id, axes, point) in [
        ("against", Some(POINT_ID), [X, back, down], [0.0, -20.0]),
        ("across", Some(POINT_ID), [Y, Z, X], [20.0, 5.0]),
        ("beside", Some(POINT_ID), [X, Y, Z], [0.1, 20.0]),
        ("no point", None, [X, Y, Z], [0.0, 20.0]),
    ] {
        let (document, _) = document(axis_scope(point_id), axes, point);
        assert_eq!(
            first_input(&document),
            (
                Some(Relation::Perpendicular),
                PickTarget::Native { within: None },
                true
            ),
            "{case}"
        );
    }
}

#[test]
fn a_sketch_of_another_component_stays_native() {
    let mut axis = axis_scope(Some(POINT_ID));
    axis.product_owner = Some(DesignScopeOwner::Document);
    let (document, _) = document(axis, [X, Y, Z], [0.0, 20.0]);
    let (_, target, assumed) = first_input(&document);
    assert_eq!(target, PickTarget::Native { within: None });
    assert!(assumed);
}
