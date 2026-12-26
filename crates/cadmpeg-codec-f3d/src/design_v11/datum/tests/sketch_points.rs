// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn a_work_axis_names_the_sketch_point_that_its_selection_identifies() {
    use cadmpeg_f3d_native::bytes::reference_fields::ReadField;
    use cadmpeg_f3d_native::records::feature::datum_input::DesignDatumInput;
    use cadmpeg_f3d_native::records::feature::work_axes::{
        AxisReference, AxisReferenceRun, DesignWorkAxisCandidate, DesignWorkAxisConstruction,
        DesignWorkAxisSource,
    };
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchEntity};
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::FiniteReal;

    let point_native_id = "f3d:Design/BulkStream.dat:sketch-point#7";
    let real = |value: f64| ReadField::Value(FiniteReal::new(value).unwrap());
    let input = |record: u32| AxisReference {
        complete: true,
        present: ReadField::Value(1),
        target: ReadField::Value(u64::from(record)),
        inline_type_guid: ReadField::Absent,
        cross_document: ReadField::Value(0),
        different_segment: ReadField::Value(0),
        segment: ReadField::Absent,
        asset_guid: ReadField::Absent,
        same_document: ReadField::Absent,
        target_type_guid: ReadField::Absent,
        link_name: ReadField::Absent,
        versioned: ReadField::Absent,
        version_key_guid: ReadField::Absent,
        version_urn: ReadField::Absent,
    };
    let entity =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#point")
            .unwrap();
    for (named, targets) in [
        (
            Some(43),
            [
                PickTarget::Native { within: None },
                PickTarget::SketchEntity(entity.clone()),
            ],
        ),
        (None, [(); 2].map(|()| PickTarget::Native { within: None })),
    ] {
        let mut scope = scope(DesignFeatureKind::WorkAxis);
        scope.datum_inputs = named
            .map(|record_index| DesignDatumInput {
                record_index,
                entity: None,
                point_native_id: Some(point_native_id.to_owned()),
                position: None,
            })
            .into_iter()
            .collect();
        let DesignScopePayloadMut::WorkAxis(slot) = scope.payload_mut() else {
            panic!("axis payload")
        };
        *slot = Some(DesignWorkAxisConstruction {
            candidates: vec![DesignWorkAxisCandidate {
                origin: [real(1.0), real(2.0), real(0.0)],
                displacement: [real(0.0), real(0.0), real(1.0)],
                source: Some(DesignWorkAxisSource::PointDirection {
                    bounding_box_index: ReadField::Value(8),
                    point_parameters: [real(0.0), real(0.0)],
                    reference_type: ReadField::Value(18),
                    tangent_prefix: ReadField::Value(0),
                    tangent: [real(0.0), real(0.0), real(0.0)],
                    inputs: AxisReferenceRun {
                        declared: ReadField::Value(2),
                        references: vec![input(42), input(43)],
                    },
                }),
                ..Default::default()
            }],
            ..Default::default()
        });
        let mut document = Document::new([scope]);
        document.sketches.entities.push(SketchEntity {
            id: entity.clone(),
            sketch: cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one").unwrap(),
            definition: EntityDefinition::Free(PlanarCurve::Point(
                cadmpeg_ir::units::FinitePoint2::new(Point2::new(10.0, 20.0)).unwrap(),
            )),
            roles: Vec::new(),
            construction: None,
            centerline: None,
            native: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
            native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
        });
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("expected a datum")
        };
        let DatumElement::Axis(axis) = datum.element else {
            panic!("expected an axis")
        };
        let found: Vec<_> = axis
            .inputs
            .iter()
            .map(|input| {
                let Some(InputReference::Picks(selection)) = &input.reference else {
                    panic!("a selection")
                };
                let Picks::Named(picks) = &selection.picks else {
                    panic!("a named pick")
                };
                picks.as_slice()[0].target.clone()
            })
            .collect();
        assert_eq!(found, targets);
    }
}

#[test]
fn a_work_point_names_the_planar_or_spatial_sketch_point() {
    use crate::layout::work_point_sketch_point_identity as layout;
    use cadmpeg_core::decode::u64_from_index;
    use cadmpeg_f3d_native::records::feature::work_geometry::{
        DesignWorkPointConstruction, DesignWorkPointInput, DesignWorkPointInputCarrier,
        DesignWorkPointRule, DesignWorkPointRuleForm, DesignWorkPointSketchPointIdentityForm,
        DesignWorkPointSketchPointSelection, DesignWorkPointSketchPointSelectionDraft,
    };
    use cadmpeg_ir::design::ops::sketch::{
        EntityDefinition, PlanarCurve, SketchEntity, SpatialCurve,
    };
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::units::FinitePoint2;
    let point_native_id = "f3d:Design/BulkStream.dat:sketch-point#7";
    let record_index = 42;
    let identity_offset = 100;
    let selection = DesignWorkPointSketchPointSelection::try_new(
        record_index,
        DesignWorkPointSketchPointSelectionDraft {
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("264".to_owned())
                .unwrap(),
            asset_id: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
                .to_owned()
                .try_into()
                .unwrap(),
            asset_id_offset: 10,
            context_id: "ffffffff-eeee-4ddd-8ccc-bbbbbbbbbbbb"
                .to_owned()
                .try_into()
                .unwrap(),
            context_id_offset: 50,
            serialization_form:
                cadmpeg_f3d_native::records::topology::entity_selection::SelectionSerializationForm::Zero,
            identity_record_index: record_index + 3,
            identity_record_offset: identity_offset,
            identity_form: DesignWorkPointSketchPointIdentityForm::default(),
            sketch_record_index: 11,
            sketch_record_index_offset: identity_offset
                + u64_from_index(layout::SKETCH_RECORD_INDEX),
            point_persistent_id: 7,
            point_persistent_id_offset: identity_offset
                + u64_from_index(layout::POINT_PERSISTENT_ID),
            point_native_id: point_native_id.to_owned(),
            next_record_index: record_index + 4,
            next_byte_offset: identity_offset + u64_from_index(layout::LEN),
        },
    )
    .unwrap();
    let input = DesignWorkPointInput::try_new(
        record_index,
        0,
        Some(Box::new(DesignWorkPointInputCarrier::SketchPoint {
            selection,
        })),
    )
    .unwrap();
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::WorkPoint,
        10,
    )
    .unwrap();
    if let DesignScopePayloadMut::WorkPoint(slot) = scope.payload_mut() {
        *slot = Some(DesignWorkPointConstruction {
            point_record_index: 41,
            point_record_byte_offset: 0,
            position: crate::test_support::reals([1.0, 2.0, 3.0]),
            position_offset: 0,
            rule: DesignWorkPointRule::try_from(DesignWorkPointRuleForm::Vertex { input }).unwrap(),
            reference_type_offset: 0,
        });
    }

    let planar =
        cadmpeg_ir::design::ids::SketchEntityId::mint("synthetic:test:sketch-entity#point")
            .unwrap();
    let spatial =
        cadmpeg_ir::design::ids::SpatialSketchEntityId::mint("synthetic:test:spatial-entity#point")
            .unwrap();
    for use_spatial in [false, true] {
        let mut document = Document::new([scope.clone()]);
        if use_spatial {
            document.sketches.spatial_entities.push(SketchEntity {
                id: spatial.clone(),
                sketch: cadmpeg_ir::design::ids::SpatialSketchId::mint(
                    "synthetic:test:spatial-sketch#one",
                )
                .unwrap(),
                definition: EntityDefinition::Free(SpatialCurve::Point(
                    cadmpeg_ir::units::FinitePoint3::new(Point3::new(1.0, 2.0, 3.0)).unwrap(),
                )),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
            });
        } else {
            document.sketches.entities.push(SketchEntity {
                id: planar.clone(),
                sketch: cadmpeg_ir::design::ids::SketchId::mint("synthetic:test:sketch#one")
                    .unwrap(),
                definition: EntityDefinition::Free(PlanarCurve::Point(
                    FinitePoint2::new(Point2::new(1.0, 2.0)).unwrap(),
                )),
                roles: Vec::new(),
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: cadmpeg_ir::native::native_record_id(point_native_id),
            });
        }
        let FeatureOperation::Datum(datum) = document.stated().operation else {
            panic!("datum")
        };
        let DatumElement::Points(points) = datum.element else {
            panic!("point")
        };
        let Some(InputReference::Picks(selection)) = &points[0].inputs[0].reference else {
            panic!("selection")
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("named selection")
        };
        let [pick] = picks.as_slice() else {
            panic!("one point")
        };
        let expected = if use_spatial {
            PickTarget::SpatialSketchEntity(spatial.clone())
        } else {
            PickTarget::SketchEntity(planar.clone())
        };
        assert_eq!(pick.target, expected);
    }
}
