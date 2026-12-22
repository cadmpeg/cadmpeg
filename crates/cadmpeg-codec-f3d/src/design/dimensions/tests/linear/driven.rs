// SPDX-License-Identifier: Apache-2.0
use super::super::project_dimension_constraints;
use super::super::EPS_DIMENSION_PROJECTION_LINEAR;
use super::{exact_pair, ExactPair};
use crate::design::dimensions::TypedFrameConflicts;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use cadmpeg_core::decode::u64_from_index;

/// The 129-byte linear measurement, then the text frame's style byte, four
/// style values, its byte and its zero byte.
fn styled(style: u8) -> Vec<u8> {
    measured(style, 0.0)
}

/// [`styled`], with the measured value `cm` in the linear measurement.
pub(super) fn measured(style: u8, cm: f64) -> Vec<u8> {
    let mut bytes = vec![0; 129];
    bytes[97..105].copy_from_slice(&cm.to_le_bytes());
    bytes.push(style);
    bytes.extend([0; 16]);
    bytes.extend([1, 0]);
    bytes
}

/// The annotation frame of the fixture's dimension, with text style `style`.
fn annotation(stream: &str, style: u8) -> DesignDimensionAnnotationFrame {
    annotation_of(stream, styled(style))
}

/// The annotation frame of the fixture's dimension, whose measurement and
/// text frame are `annotation_bytes`.
fn annotation_of(stream: &str, annotation_bytes: Vec<u8>) -> DesignDimensionAnnotationFrame {
    let owner_reference_at = 74 + u64_from_index(annotation_bytes.len()) + 1;
    let operand =
        |index: u32, at: u64| crate::records::dimensions::DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 1,
            role_offset: at + 11,
        };
    DesignDimensionAnnotationFrame::try_new(
        crate::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#50"),
            companion_record_index: None,
            governing_companion_record_index: 22,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("256".to_owned())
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
                .map(|(value, offset)| crate::records::identity::Located {
                    value: std::num::NonZeroU32::new(value).unwrap(),
                    offset,
                })
                .collect(),
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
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

/// [`annotation_of`] with every reference spelled as a 51-byte typed local
/// reference, and paired flag byte `0`.
pub(super) fn typed_annotation_of(
    stream: &str,
    annotation_bytes: Vec<u8>,
) -> DesignDimensionAnnotationFrame {
    let owner_reference_at = 194 + u64_from_index(annotation_bytes.len()) + 1;
    let operand =
        |index: u32, at: u64| crate::records::dimensions::DesignDimensionAnnotationOperand {
            geometry_record_index: std::num::NonZeroU32::new(index),
            geometry_reference_offset: at + 1,
            role: 1,
            role_offset: at + 51,
        };
    DesignDimensionAnnotationFrame::try_new_typed(
        crate::records::dimensions::DesignDimensionAnnotationFrameDraft {
            id: format!("{stream}:design-dimension-annotation-frame#50"),
            companion_record_index: None,
            governing_companion_record_index: 22,
            byte_offset: 0,
            class_tag: crate::records::references::DesignClassTag::try_from("256".to_owned())
                .unwrap(),
            record_index: 50,
            frame_length: 600,
            operands: vec![operand(0, 24), operand(40, 79), operand(41, 134)],
            entity_genesis: None,
            metadata_absent: false,
            annotation_bytes,
            annotation_byte_offset: 194,
            governing_owner_record_index: 21,
            governing_owner_reference_offset: owner_reference_at,
            return_members: [40, 41]
                .into_iter()
                .zip([owner_reference_at + 55, owner_reference_at + 106])
                .map(|(value, offset)| crate::records::identity::Located {
                    value: std::num::NonZeroU32::new(value).unwrap(),
                    offset,
                })
                .collect(),
            paired_class_tag: crate::records::references::DesignClassTag::try_from(
                "257".to_owned(),
            )
            .unwrap(),
            paired_byte_offset: 600,
            owner_reference: 100,
            owner_reference_offset: 620,
        },
        0,
    )
    .unwrap()
}

/// The presentation frame of the fixture's dimension, with text style
/// `style` after an empty property block.
fn presentation(stream: &str, style: u8) -> DesignDimensionPresentationFrame {
    presentation_of(stream, styled(style))
}

/// The presentation frame of the fixture's dimension, whose measurement and
/// text frame `bytes` follow an empty property block.
fn presentation_of(stream: &str, bytes: Vec<u8>) -> DesignDimensionPresentationFrame {
    let mut presentation_bytes = vec![0];
    presentation_bytes.extend(bytes);
    DesignDimensionPresentationFrame {
        id: format!("{stream}:design-dimension-presentation-frame#60"),
        byte_offset: 0,
        class_tag: crate::records::references::DesignClassTag::try_from("289".to_owned()).unwrap(),
        record_index: 60,
        frame_length: 0,
        operands: [40, 41]
            .into_iter()
            .map(
                |record_index| crate::records::dimensions::DesignDimensionPresentationOperand {
                    geometry_record_index: std::num::NonZeroU32::new(record_index).unwrap(),
                    geometry_reference_offset: 0,
                    role: 0,
                    role_offset: 0,
                },
            )
            .collect(),
        presentation_bytes: presentation_bytes.into(),
        presentation_byte_offset: 0,
        paired_class_tag: crate::records::references::DesignClassTag::try_from("291".to_owned())
            .unwrap(),
        paired_byte_offset: 0,
        owner_reference: 100,
        owner_reference_offset: 0,
        governing_owner_record_index: 21,
        governing_parameter_record_index: 20,
        governing_companion_record_index: 22,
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
        .with_flags(crate::records::parameters::DesignParameterFlags {
            driven: true,
            favorite: false,
        })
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

/// A parameter of a driven dimension is driven: its record's trailer states
/// the driven flag, or its annotation or presentation frame stores the driven
/// text style.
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
        .with_flags(crate::records::parameters::DesignParameterFlags {
            driven: true,
            favorite: false,
        })
        .unwrap();
    let measurement =
        |record: &crate::records::parameters::DesignParameter,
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
            )
            .unwrap();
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

    // The record's literal is 2 mm; the frames measure 2.5 mm. The measured
    // value is the frame's, in mm, whichever frame or flag states the state.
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
    // A driven parameter with no frame states no measured value, and a
    // driving one states none.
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
        .with_flags(crate::records::parameters::DesignParameterFlags {
            driven: true,
            favorite: false,
        })
        .unwrap();
    // Move the second point so the solved distance is 2.5 mm while the raw
    // parameter record still holds its stale 2.0 mm literal.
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

/// A typed-reference frame that measures the solved geometry gives its
/// parameter the stored driven style also where the relation of the parameter
/// comes from another frame.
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
