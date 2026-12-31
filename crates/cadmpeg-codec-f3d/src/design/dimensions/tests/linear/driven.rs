// SPDX-License-Identifier: Apache-2.0
use super::super::presentation_frame;
use super::super::project_dimension_constraints;
use super::super::EPS_DIMENSION_PROJECTION_LINEAR;
use super::{
    exact_pair, ExactPair, Point2, SketchConstraintDefinition, SketchEntity, SketchGeometry,
};
use crate::design::dimensions::TypedFrameConflicts;
use crate::design::test_support::typed_annotation_of;
use cadmpeg_core::decode::u64_from_index;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use cadmpeg_ir::design::stated_relation::SketchLocus;

fn styled(style: u8) -> Vec<u8> {
    measured(style, 0.0)
}

pub(in super::super) fn measured(style: u8, cm: f64) -> Vec<u8> {
    let mut bytes = vec![0; 129];
    bytes[97..105].copy_from_slice(&cm.to_le_bytes());
    bytes.push(style);
    bytes.extend([0; 16]);
    bytes.extend([1, 0]);
    bytes
}

fn annotation(stream: &str, style: u8) -> DesignDimensionAnnotationFrame {
    annotation_of(stream, styled(style))
}

fn annotation_of(stream: &str, annotation_bytes: Vec<u8>) -> DesignDimensionAnnotationFrame {
    let owner_reference_at = 74 + u64_from_index(annotation_bytes.len()) + 1;
    let operand = |index: u32, at: u64| {
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 1,
            role_offset: at + 11,
        }
    };
    DesignDimensionAnnotationFrame::try_new(
        cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#50"),
            companion_record_index: None,
            governing_companion_record_index: 22,
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "256".to_owned(),
            )
            .unwrap(),
            record_index: 50,
            frame_length: 300,
            operands: vec![operand(0, 24), operand(40, 39), operand(41, 54)],
            entity_genesis: None,
            metadata_absent: false,
            annotation_bytes,
            annotation_byte_offset: 74,
            governing_owner_record_index: 21,
            governing_owner_reference_offset: owner_reference_at,
            return_members: [40, 41]
                .into_iter()
                .zip([owner_reference_at + 15, owner_reference_at + 26])
                .map(
                    |(value, offset)| cadmpeg_f3d_native::records::identity::Located {
                        value: std::num::NonZeroU32::new(value).unwrap(),
                        offset,
                    },
                )
                .collect(),
            paired_class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "257".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 300,
            owner_reference: 100,
            owner_reference_offset: 320,
        },
    )
    .unwrap()
}

fn presentation(stream: &str, style: u8) -> DesignDimensionPresentationFrame {
    presentation_of(stream, styled(style))
}

fn presentation_of(stream: &str, bytes: Vec<u8>) -> DesignDimensionPresentationFrame {
    let mut presentation_bytes = vec![0];
    presentation_bytes.extend(bytes);
    let id = format!("{stream}:design-dimension-presentation-frame#60");
    DesignDimensionPresentationFrame {
        record_index: 60,
        presentation_bytes: presentation_bytes.into(),
        owner_reference: 100,
        governing_owner_record_index: 21,
        governing_parameter_record_index: 20,
        governing_companion_record_index: 22,
        ..presentation_frame(id, [40, 41])
    }
}

#[test]
fn a_driven_parameter_makes_its_constraint_driven() {
    let ExactPair {
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        entities,
        ..
    } = exact_pair();
    let driven = parameter
        .clone()
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    let driven_constraints = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&driven),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &entities,
        },
        &[],
    );
    assert_eq!(driven_constraints.len(), 1);
    assert_eq!(driven_constraints[0].driving, Some(false));
}

/// A parameter whose trailer states no driven flag is driven when its
/// annotation frame or presentation frame stores the driven text-frame style
/// byte `1` (f3d.md §3.1, "Sketch dimensions"). The constraint join takes
/// that state, so a driven dimension stays driven even if the trailer's
/// driven flag is read at the wrong byte (DR-144).
#[test]
fn a_driven_text_style_makes_the_constraint_driven() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        entities,
        ..
    } = exact_pair();
    let project = |annotation_frames: &[DesignDimensionAnnotationFrame],
                   presentation_frames: &[DesignDimensionPresentationFrame]| {
        crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: std::slice::from_ref(&pair),
                groups: std::slice::from_ref(&group),
                annotation_frames,
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            presentation_frames,
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        )
        .0
    };
    for (style, driving) in [(1, Some(false)), (0, None)] {
        for constraints in [
            project(&[annotation(stream, style)], &[]),
            project(&[], &[presentation(stream, style)]),
        ] {
            assert!(
                !constraints.is_empty()
                    && constraints
                        .iter()
                        .all(|constraint| constraint.driving == driving),
                "style {style}: {constraints:#?}"
            );
        }
    }
}

/// The literal of a driven dimension can be older than its geometry (f3d.md
/// §3.1, "Sketch dimensions"), so the operands of its presentation frame are
/// checked against the measured value of the frame.
#[test]
fn a_driven_presentation_frame_binds_operands_at_its_measured_value() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        points,
        sketch,
        mut entities,
        ..
    } = exact_pair();
    assert_eq!(parameter.evaluated_value().get(), 0.2);
    entities[1] = SketchEntity::new(
        entities[1].id().clone(),
        sketch,
        SketchGeometry::point(Point2::new(0.0, 3.0)).unwrap(),
    )
    .with_native_ref(entities[1].native_ref.clone());
    let definitions = |style: u8| {
        crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: &[],
                groups: &[],
                annotation_frames: &[],
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            &[presentation_of(stream, measured(style, 0.3))],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        )
        .0
        .into_iter()
        .map(|constraint| constraint.definition)
        .collect::<Vec<_>>()
    };
    let driven = definitions(1);
    assert!(
        matches!(
            driven.as_slice(),
            [SketchConstraintDefinition::VerticalDistance { first, second, .. }]
                if *first == SketchLocus::Entity(entities[0].id().clone())
                    && *second == SketchLocus::Entity(entities[1].id().clone())
        ),
        "{driven:#?}"
    );
    assert!(definitions(0).is_empty());
}

#[test]
fn the_parameter_of_a_driven_dimension_states_it_is_driven() {
    let ExactPair {
        stream,
        parameter,
        owner,
        ..
    } = exact_pair();
    let flagged = parameter
        .clone()
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    let measurement =
        |record: &cadmpeg_f3d_native::records::parameters::DesignParameter,
         annotation_frames: &[DesignDimensionAnnotationFrame],
         presentation_frames: &[DesignDimensionPresentationFrame]| {
            let parameters = crate::design::parameters::read(
                &crate::design::parameters::Inputs {
                    parameters: std::slice::from_ref(record),
                    owners: std::slice::from_ref(&owner),
                    annotation_frames,
                    presentation_frames,
                    ..Default::default()
                },
                &mut Vec::new(),
            );
            let [parameter] = parameters.as_slice() else {
                panic!("one parameter: {parameters:?}")
            };
            parameter.driven.map(|driven| driven.measured)
        };
    assert_eq!(parameter.expression(), "2 mm");
    let driven =
        |annotation: &[_], presentation: &[_]| measurement(&parameter, annotation, presentation);
    assert_eq!(driven(&[], &[]), None);
    assert_eq!(driven(&[annotation(stream, 0)], &[]), None);
    assert_eq!(driven(&[], &[presentation(stream, 0)]), None);
    assert!(driven(&[annotation(stream, 1)], &[]).is_some());
    assert!(driven(&[], &[presentation(stream, 1)]).is_some());

    assert_eq!(
        driven(&[annotation_of(stream, measured(1, 0.25))], &[]),
        Some(Some(2.5))
    );
    assert_eq!(
        driven(&[], &[presentation_of(stream, measured(1, 0.25))]),
        Some(Some(2.5))
    );
    assert_eq!(
        measurement(&flagged, &[annotation_of(stream, measured(0, 0.25))], &[]),
        Some(Some(2.5))
    );
    assert_eq!(measurement(&flagged, &[], &[]), Some(None));
    assert_eq!(
        driven(&[annotation_of(stream, measured(0, 0.25))], &[]),
        None
    );
}

#[test]
fn a_driven_dimension_projects_using_its_frame_measurement_not_its_stale_record() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        mut entities,
        points,
        ..
    } = exact_pair();
    let flagged = parameter
        .clone()
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    entities[1].geometry =
        crate::design::sketches::SketchGeometry::point(cadmpeg_ir::math::Point2::new(2.5, 0.0))
            .unwrap();
    let project = |annotation_frames: &[DesignDimensionAnnotationFrame]| {
        crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&flagged),
                owners: std::slice::from_ref(&owner),
                pairs: std::slice::from_ref(&pair),
                groups: std::slice::from_ref(&group),
                annotation_frames,
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            &[],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        )
        .0
    };

    let matched = project(&[annotation_of(stream, measured(1, 0.25))]);
    assert!(matched.iter().any(|constraint| matches!(
        constraint.definition,
        crate::design::sketches::SketchConstraintDefinition::HorizontalDistance { .. }
    )));
    let mismatched = project(&[annotation_of(stream, measured(1, 0.30))]);
    assert!(mismatched.iter().all(|constraint| matches!(
        constraint.definition,
        crate::design::sketches::SketchConstraintDefinition::Native { .. }
    )));
}

#[test]
fn driven_owner_scoped_dimension_uses_measured_frame_value() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        entities,
        points,
        ..
    } = exact_pair();
    let stale = parameter
        .clone()
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    let line = SketchEntity::new(
        cadmpeg_ir::design::ids::SketchEntityId::mint("f3d:model:sketch-entity#line").unwrap(),
        entities[0].sketch.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(4.0, 0.0)).unwrap(),
    );
    let project = |cm: f64| {
        crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&stale),
                owners: std::slice::from_ref(&owner),
                pairs: &[],
                groups: &[],
                annotation_frames: &[],
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: std::slice::from_ref(&line),
            },
            &[presentation_of(stream, measured(1, cm))],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        )
        .0
    };
    assert!(project(0.4).iter().any(|constraint| matches!(
        constraint.definition,
        crate::design::sketches::SketchConstraintDefinition::DistanceLoci { .. }
    )));
    assert!(!project(0.3).iter().any(|constraint| matches!(
        constraint.definition,
        crate::design::sketches::SketchConstraintDefinition::DistanceLoci { .. }
    )));
}

#[test]
fn a_typed_frame_gives_its_driven_style_to_the_kept_relation() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        entities,
        ..
    } = exact_pair();
    for (style, driving) in [(1, Some(false)), (0, None)] {
        let frame = typed_annotation_of(stream, measured(style, 0.2));
        let (constraints, conflicts) = crate::design::dimensions::project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: std::slice::from_ref(&pair),
                groups: std::slice::from_ref(&group),
                annotation_frames: std::slice::from_ref(&frame),
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            &[],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        );
        assert_eq!(conflicts, TypedFrameConflicts::default(), "style {style}");
        assert!(
            !constraints.is_empty()
                && constraints
                    .iter()
                    .all(|constraint| constraint.driving == driving),
            "style {style}: {constraints:#?}"
        );
    }
}

#[test]
fn driven_radial_helpers_use_measured_frame_value() {
    use crate::design::dimensions::{
        annotation_frame_readings, frame_measures_circle, repeats_a_radial_size,
        states_size_of_circle,
    };
    use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
    use cadmpeg_ir::math::{Point3, Vector3};

    let ExactPair {
        stream,
        parameter,
        owner,
        ..
    } = exact_pair();
    let stale = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: parameter.id.clone(),
            byte_offset: 0,
            class_tag: parameter.class_tag.clone(),
            record_index: parameter.record_index,
            source_ordinal: parameter.source_ordinal,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Radial Dimension-4".into(),
                Some(owner.record_index()),
                None,
            )
            .unwrap(),
            expression: "2 mm".into(),
            expression_offset: 40,
            source_kind_offset: 60,
            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: "d4".into(),
            name_offset: 80,
            evaluated_value: 0.2,
            evaluated_value_offset: 90,
        },
    )
    .unwrap()
    .with_flags(
        cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
            driven: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut bytes = vec![0u8; 172];
    bytes[145..153].copy_from_slice(&0.1_f64.to_le_bytes());
    bytes[153] = 1;
    bytes[170] = 1;
    let frame = annotation_of(stream, bytes);
    let circle = |record_index: u32, radius: f64| SketchCurveIdentity {
        id: format!("{stream}:curve#{record_index}"),
        record_index,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
            "375".to_owned(),
        )
        .unwrap(),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::MIN,
        secondary_id: 0,
        geometry: Some(
            SketchCurveGeometry::arc(
                Point3::new(f64::from(record_index), 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
                radius,
                0.0,
                std::f64::consts::TAU,
            )
            .unwrap(),
        ),
        planar_z_noise: None,
        tail_marker: Some(0),
        construction: Some(false),
        fixed: Some(false),
    };
    let (first, second, large) = (circle(1, 1.0), circle(2, 1.0), circle(3, 2.0));
    let mut parameters = cadmpeg_f3d_native::history_records::fast_map::FastMap::default();
    parameters.insert((stream, stale.record_index), &stale);
    let readings = annotation_frame_readings(
        stream,
        std::slice::from_ref(&frame),
        std::slice::from_ref(&owner),
        &parameters,
    );
    assert!(states_size_of_circle(stream, &stale, &first, &readings));
    assert!(repeats_a_radial_size(
        stream,
        &stale,
        [&first, &second].into_iter(),
        &readings,
    ));
    assert!(frame_measures_circle(
        stream, &frame, &stale, &first, &readings
    ));
    assert!(!frame_measures_circle(
        stream, &frame, &stale, &large, &readings
    ));
    let empty = std::collections::HashMap::new();
    assert!(!states_size_of_circle(stream, &stale, &first, &empty));
    assert!(!repeats_a_radial_size(
        stream,
        &stale,
        [&first, &second].into_iter(),
        &empty,
    ));
    assert!(!frame_measures_circle(
        stream, &frame, &stale, &first, &empty
    ));
}

/// The parameter of a driven dimension has the measured value, so a negative
/// literal does not negate its offset.
#[test]
fn a_driven_offset_takes_its_sign_from_the_measured_value() {
    let ExactPair {
        stream,
        owner,
        companion,
        sketch,
        entities,
        ..
    } = exact_pair();
    let parameter = crate::design::test_support::millimetre_parameter(
        4,
        "Linear Dimension-4",
        "-5 mm",
        "d4",
        -0.5,
    )
    .with_flags(
        cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
            driven: true,
            ..Default::default()
        },
    )
    .unwrap();
    let id = crate::record_ids::neutral_parameter_id(&parameter);
    let constraint = |name: &str, definition| crate::design::sketches::SketchConstraint {
        id: cadmpeg_ir::design::ids::SketchConstraintId::mint(format!("synthetic:test:id#{name}"))
            .unwrap(),
        sketch: sketch.clone(),
        definition,
        driving: Some(false),
        native_ref: None,
    };
    let source = entities[0].id().clone();
    let operand = |kind: &str| crate::design::sketches::SketchNativeOperand {
        native_kind: cadmpeg_core::text::NonBlankString::new(kind).unwrap(),
        field: None,
        object_index: None,
        native_ref: None,
    };
    let mut constraints = vec![
        constraint(
            "offset",
            SketchConstraintDefinition::Offset {
                pairs: vec![crate::design::sketches::SketchOffsetPair {
                    source: source.clone(),
                    result: entities[1].id().clone(),
                    source_reversed: false,
                }],
                distance: cadmpeg_ir::scalar::Length::new(2.5).unwrap(),
                parameter: None,
            },
        ),
        constraint(
            "dimension",
            SketchConstraintDefinition::Native {
                native_kind: parameter.dimension_kind(),
                native_state: None,
                native_properties: Default::default(),
                entities: vec![source],
                parameter: Some(id.clone()),
                operands: vec![operand("null_locus"), operand("curve")],
            },
        ),
    ];
    crate::design::dimensions::bind_offset_dimension_parameters(
        &mut constraints,
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: &[],
            parameters: std::slice::from_ref(&parameter),
            owners: std::slice::from_ref(&owner),
            pairs: &[],
            groups: &[],
            annotation_frames: &[annotation_of(stream, measured(1, 0.25))],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &[],
            curves: &[],
            entities: &entities,
        },
        &[],
        EPS_DIMENSION_PROJECTION_LINEAR,
    );
    let [crate::design::sketches::SketchConstraint {
        definition:
            SketchConstraintDefinition::Offset {
                parameter: Some(bound),
                ..
            },
        ..
    }] = constraints.as_slice()
    else {
        panic!("one bound offset: {constraints:#?}");
    };
    assert_eq!((&bound.id, bound.negated), (&id, false));
}

#[test]
fn a_driven_spatial_dimension_measures_the_value_of_its_frame() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        ..
    } = exact_pair();
    let driven = parameter
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    let spatial_sketch = crate::design::sketches::SpatialSketch {
        id: crate::record_ids::neutral_spatial_sketch_id(&placement),
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: Some(placement.id.clone()),
    };
    // The points are 2.5 mm apart; the literal states 2 mm.
    let spatial_entities = points
        .iter()
        .zip([0.0, 2.5])
        .map(|(point, v)| {
            crate::design::sketches::SpatialSketchEntity::new(
                cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(format!(
                    "synthetic:test:id#spatial-point-{}",
                    point.record_index
                ))
                .unwrap(),
                spatial_sketch.id.clone(),
                crate::design::sketches::SpatialSketchGeometry::point(
                    cadmpeg_ir::math::Point3::new(0.0, v, 0.0),
                )
                .unwrap(),
            )
            .with_native_ref(Some(point.id.clone()))
        })
        .collect::<Vec<_>>();
    let constraints = super::super::project_spatial_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&driven),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[annotation_of(stream, measured(1, 0.25))],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &[],
        },
        std::slice::from_ref(&spatial_sketch),
        &spatial_entities,
    );
    // One relation for the annotation frame and one for the locus pair.
    assert_eq!(constraints.len(), 2, "{constraints:#?}");
    assert!(
        constraints.iter().all(|constraint| matches!(
            constraint.definition,
            crate::design::sketches::SpatialSketchConstraintDefinition::PointDistance { .. }
        )),
        "{constraints:#?}"
    );
}

#[test]
fn a_driven_spatial_dimension_measures_the_value_of_its_presentation_frame() {
    let ExactPair {
        stream,
        placement,
        parameter,
        owner,
        companion,
        pair,
        group,
        points,
        ..
    } = exact_pair();
    let driven = parameter
        .with_flags(
            cadmpeg_f3d_native::records::parameters::DesignParameterFlags {
                driven: true,
                ..Default::default()
            },
        )
        .unwrap();
    let spatial_sketch = crate::design::sketches::SpatialSketch {
        id: crate::record_ids::neutral_spatial_sketch_id(&placement),
        name: None,
        visible: None,
        profiles: Vec::new(),
        native_ref: Some(placement.id.clone()),
    };
    // The points are 2.5 mm apart; the literal states 2 mm.
    let spatial_entities = points
        .iter()
        .zip([0.0, 2.5])
        .map(|(point, v)| {
            crate::design::sketches::SpatialSketchEntity::new(
                cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(format!(
                    "synthetic:test:id#spatial-point-{}",
                    point.record_index
                ))
                .unwrap(),
                spatial_sketch.id.clone(),
                crate::design::sketches::SpatialSketchGeometry::point(
                    cadmpeg_ir::math::Point3::new(0.0, v, 0.0),
                )
                .unwrap(),
            )
            .with_native_ref(Some(point.id.clone()))
        })
        .collect::<Vec<_>>();
    let read = crate::design::dimensions::project_spatial_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: std::slice::from_ref(&driven),
            owners: std::slice::from_ref(&owner),
            pairs: std::slice::from_ref(&pair),
            groups: std::slice::from_ref(&group),
            annotation_frames: &[],
            null_pairs: &[],
            companions: std::slice::from_ref(&companion),
            recipe_records: &[],
            points: &points,
            curves: &[],
            entities: &[],
        },
        &[presentation_of(stream, measured(1, 0.25))],
        std::slice::from_ref(&spatial_sketch),
        &spatial_entities,
        super::super::EPS_DIMENSION_PROJECTION_LINEAR,
    );
    assert!(
        matches!(
            read.constraints.as_slice(),
            [crate::design::sketches::SpatialSketchConstraint {
                definition:
                    crate::design::sketches::SpatialSketchConstraintDefinition::PointDistance { .. },
                ..
            }]
        ),
        "{:#?}",
        read.constraints
    );
}
