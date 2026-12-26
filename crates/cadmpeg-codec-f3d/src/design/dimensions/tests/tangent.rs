// SPDX-License-Identifier: Apache-2.0
//! Tangent dimensions between a line and a circle, and between two circles.

use super::frame_fixtures::{
    annotation_frame, companion, owner, placement, OWNER, SKETCH_ENTITY, STREAM,
};
use super::{millimetre_parameter, presentation_frame, EPS_DIMENSION_PROJECTION_LINEAR};
use crate::design::dimensions::{tangent_side, TangentSide, TANGENT_KIND};
use crate::design::sketches::{
    SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
};
use crate::record_ids::neutral_sketch_id;
use crate::test_support::sketch_curve_identity;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionPresentationFrame,
};
use cadmpeg_f3d_native::records::parameters::DesignCompanionPayload;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

const LINE: u32 = 40;
const CIRCLE: u32 = 41;
const OTHER_CIRCLE: u32 = 42;
const STYLE_DRIVEN: u8 = 1;

fn circle(u: f64, radius: f64) -> SketchGeometry {
    SketchGeometry::circle(Point2::new(u, 0.0), Length::new(radius).unwrap()).unwrap()
}

/// A vertical line through `u`.
fn line(u: f64) -> SketchGeometry {
    SketchGeometry::line(Point2::new(u, -5.0), Point2::new(u, 5.0)).unwrap()
}

/// The annotation part of a tangent frame that stores `value_cm`.
fn annotation(value_cm: f64, style: u8, mask: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&2u32.to_le_bytes());
    bytes.extend_from_slice(&0.0f64.to_le_bytes());
    bytes.extend_from_slice(&1.0f64.to_le_bytes());
    bytes.extend_from_slice(&1u32.to_le_bytes());
    bytes.extend_from_slice(&[0; 96]);
    bytes.extend_from_slice(&[0, 1]);
    bytes.extend_from_slice(&[0; 97]);
    bytes.extend_from_slice(&value_cm.to_le_bytes());
    bytes.extend_from_slice(&[0; 24]);
    bytes.push(style);
    bytes.extend_from_slice(&[0; 90]);
    bytes.extend_from_slice(&[0; 8]);
    bytes.extend_from_slice(&[0; 24]);
    bytes.extend_from_slice(&mask.to_le_bytes());
    bytes
}

/// The constraints of a tangent dimension of `value_mm` with these frames, in
/// a sketch of a line through the origin, a circle of radius 5 whose centre is
/// 8 from it, and `other`.
fn constraints(
    value_mm: f64,
    other: Option<SketchGeometry>,
    annotation_frames: &[DesignDimensionAnnotationFrame],
    presentation_frames: &[DesignDimensionPresentationFrame],
) -> Vec<SketchConstraint> {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let members = [(LINE, line(0.0)), (CIRCLE, circle(8.0, 5.0))]
        .into_iter()
        .chain(other.map(|other| (OTHER_CIRCLE, other)))
        .collect::<Vec<_>>();
    let curves = members
        .iter()
        .map(|&(record_index, _)| {
            sketch_curve_identity(
                format!("{STREAM}:sketch-curve#{record_index}"),
                record_index,
                SKETCH_ENTITY,
                "262",
                u64::from(record_index),
                0,
            )
        })
        .collect::<Vec<_>>();
    let entities = members
        .into_iter()
        .zip(&curves)
        .map(|((record_index, geometry), curve)| {
            SketchEntity::new(
                SketchEntityId::mint(format!("synthetic:test:id#curve-{record_index}")).unwrap(),
                sketch.clone(),
                geometry,
            )
            .with_native_ref(Some(curve.id.clone()))
        })
        .collect::<Vec<_>>();
    crate::design::dimensions::project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: &[placement],
            parameters: &[millimetre_parameter(
                1,
                "Tangent Dimension-2",
                "value",
                "d1",
                value_mm / 10.0,
            )],
            owners: &[owner(value_mm / 10.0)],
            pairs: &[],
            groups: &[],
            annotation_frames,
            null_pairs: &[],
            companions: &[companion().bound(DesignCompanionPayload::new(58, 0, Vec::new()))],
            recipe_records: &[],
            points: &[],
            curves: &curves,
            entities: &entities,
        },
        presentation_frames,
        &[],
        EPS_DIMENSION_PROJECTION_LINEAR,
    )
    .0
}

/// The one constraint of a tangent dimension of `value_mm` whose annotation
/// frame has the annotation part `frame`.
fn project(value_mm: f64, frame: Vec<u8>) -> SketchConstraint {
    let frame = annotation_frame(frame, [LINE, CIRCLE], [LINE, CIRCLE]);
    let mut constraints = constraints(value_mm, None, &[frame], &[]);
    assert_eq!(constraints.len(), 1);
    constraints.remove(0)
}

/// The definitions of a tangent dimension of `value_mm` that one presentation
/// frame and no annotation frame describes.
fn presented(value_mm: f64) -> Vec<SketchConstraintDefinition> {
    definitions(value_mm, None, &[&[LINE, CIRCLE]])
}

fn definitions(
    value_mm: f64,
    other: Option<SketchGeometry>,
    frames: &[&[u32]],
) -> Vec<SketchConstraintDefinition> {
    let frames = frames
        .iter()
        .enumerate()
        .map(|(ordinal, members)| DesignDimensionPresentationFrame {
            governing_owner_record_index: OWNER,
            ..presentation_frame(
                format!("{STREAM}:design-dimension-presentation-frame#{ordinal}"),
                members.iter().copied(),
            )
        })
        .collect::<Vec<_>>();
    constraints(value_mm, other, &[], &frames)
        .into_iter()
        .map(|constraint| constraint.definition)
        .collect()
}

fn is_line_circle_distance(definition: &SketchConstraintDefinition) -> bool {
    matches!(
        definition,
        SketchConstraintDefinition::Distance { entities, .. }
            if entities.iter().map(SketchEntityId::as_str).eq([
                "synthetic:test:id#curve-40",
                "synthetic:test:id#curve-41",
            ])
    )
}

#[test]
fn a_presentation_frame_to_the_near_side_states_the_distance() {
    let definitions = presented(3.0);
    let [definition] = definitions.as_slice() else {
        panic!("one definition: {definitions:#?}");
    };
    assert!(is_line_circle_distance(definition));
}

#[test]
fn a_presentation_frame_to_the_far_side_stays_native_and_names_the_side() {
    let definitions = presented(13.0);
    let [SketchConstraintDefinition::Native {
        native_properties,
        parameter,
        entities,
        operands,
        ..
    }] = definitions.as_slice()
    else {
        panic!("one native definition: {definitions:#?}");
    };
    assert_eq!(
        native_properties.get("tangent_side").map(String::as_str),
        Some("far")
    );
    assert!(parameter.is_some());
    assert_eq!(entities.len(), 2);
    assert_eq!(
        operands
            .iter()
            .map(|operand| operand.object_index)
            .collect::<Vec<_>>(),
        [Some(LINE), Some(CIRCLE)]
    );
}

#[test]
fn a_tangent_frame_states_the_distance_to_the_near_side() {
    let constraint = project(3.0, annotation(0.3, 0, TANGENT_KIND));
    assert!(is_line_circle_distance(&constraint.definition));
    assert_ne!(constraint.driving, Some(false));
}

#[test]
fn a_driven_tangent_frame_measures_its_stored_value() {
    let constraint = project(9.0, annotation(0.3, STYLE_DRIVEN, TANGENT_KIND));
    assert!(is_line_circle_distance(&constraint.definition));
    assert_eq!(constraint.driving, Some(false));
}

#[test]
fn a_tangent_frame_to_the_far_side_stays_native_and_names_the_side() {
    let constraint = project(13.0, annotation(1.3, 0, TANGENT_KIND));
    let SketchConstraintDefinition::Native {
        native_properties,
        parameter,
        entities,
        ..
    } = &constraint.definition
    else {
        panic!("a native tangent dimension");
    };
    assert_eq!(
        native_properties.get("tangent_side").map(String::as_str),
        Some("far")
    );
    assert!(parameter.is_some());
    assert_eq!(entities.len(), 2);
}

#[test]
fn a_tangent_frame_with_another_mask_or_value_stays_native() {
    for (value_mm, mask) in [(3.0, 0x4000), (8.0, TANGENT_KIND)] {
        let constraint = project(value_mm, annotation(value_mm / 10.0, 0, mask));
        let SketchConstraintDefinition::Native {
            native_properties, ..
        } = &constraint.definition
        else {
            panic!("a native tangent dimension");
        };
        assert!(!native_properties.contains_key("tangent_side"));
    }
}

#[test]
fn the_near_side_of_two_circles_is_their_smallest_boundary_distance() {
    let side = |second: &SketchGeometry, value| tangent_side(&circle(0.0, 5.0), second, value, 0.0);
    let apart = circle(12.0, 3.0);
    assert_eq!(side(&apart, 4.0), Some(TangentSide::Near));
    for far in [20.0, 14.0, 10.0] {
        assert_eq!(side(&apart, far), Some(TangentSide::Far));
    }
    let nested = circle(1.0, 3.0);
    assert_eq!(side(&nested, 1.0), Some(TangentSide::Near));
    for far in [9.0, 7.0, 3.0] {
        assert_eq!(side(&nested, far), Some(TangentSide::Far));
    }
    assert_eq!(side(&circle(12.0, 5.0), 12.0), None);
    assert_eq!(side(&apart, 5.0), None);
    assert_eq!(tangent_side(&line(0.0), &line(3.0), 3.0, 0.0), None);
}

#[test]
fn two_presentation_frames_that_match_one_owner_state_no_relation() {
    let near = circle(18.0, 5.0);
    let radius = circle(30.0, 13.0);
    for (other, frame) in [
        (&near, &[LINE, OTHER_CIRCLE][..]),
        (&radius, &[OTHER_CIRCLE][..]),
    ] {
        assert_eq!(definitions(13.0, Some(other.clone()), &[frame]).len(), 1);
        for frames in [[&[LINE, CIRCLE][..], frame], [frame, &[LINE, CIRCLE][..]]] {
            let stated = definitions(13.0, Some(other.clone()), &frames);
            assert!(stated.is_empty(), "{stated:#?}");
        }
    }
}
