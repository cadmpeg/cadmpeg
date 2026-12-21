// SPDX-License-Identifier: Apache-2.0
//! A one-operand annotation frame beside the locus group of its parameter.

use super::project_dimension_constraints;
use crate::design::sketches::{
    SketchConstraintDefinition, SketchEntity, SketchGeometry, SketchOffsetPair,
};
use crate::record_ids::neutral_sketch_id;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand, DesignDimensionLocus, DesignDimensionLocusGroup,
};
use crate::records::identity::{DesignEntityId, Located, RecordedValue};
use crate::records::parameters::{
    DesignCompanionPayload, DesignParameter, DesignParameterCompanion,
    DesignParameterDiscriminator, DesignParameterDraft, DesignParameterOwner,
    DesignParameterOwnerWire, DesignParameterSource,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;

const STREAM: &str = "f3d:A";

fn tag(value: &str) -> DesignClassTag {
    DesignClassTag::try_from(value.to_owned()).unwrap()
}

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: DesignEntityId::try_from("0_100".to_owned()).unwrap(),
        visibility: None,
        class_tag: tag("356"),
        record_index: 11,
        paired_class_tag: tag("259"),
    }
}

fn parameter() -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#20"),
        byte_offset: 0,
        class_tag: tag("305"),
        record_index: 20,
        source_ordinal: 4,
        source: DesignParameterSource::new(
            "Linear Dimension-4".into(),
            Some(21),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: "2 mm".into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(RecordedValue {
            value: "mm".into(),
            offset: 70,
        }),
        name: "d4".into(),
        name_offset: 80,
        evaluated_value: 0.2,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

fn owner() -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#21"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: tag("292"),
        record_index: 21,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: 0.2,
        evaluated_value_offset: 40,
        parameter_record_index: 20,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: 22,
    })
    .unwrap()
}

fn companion() -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#22"),
        0,
        tag("408"),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
    .bound(DesignCompanionPayload::new(58, 0, Vec::new()))
}

/// The frame of source curve `40`, governed by the companion of the group.
fn frame() -> DesignDimensionAnnotationFrame {
    let source = std::num::NonZeroU32::new(40).unwrap();
    DesignDimensionAnnotationFrame::try_new(DesignDimensionAnnotationFrameDraft {
        id: format!("{STREAM}:design-dimension-annotation-frame#14"),
        companion_record_index: Some(22),
        governing_companion_record_index: 22,
        byte_offset: 0,
        class_tag: tag("256"),
        record_index: 14,
        frame_length: 100,
        operands: vec![DesignDimensionAnnotationOperand {
            geometry_record_index: Some(source),
            geometry_reference_offset: 25,
            role: 6,
            role_offset: 35,
        }],
        entity_genesis: Some(0x80),
        metadata_absent: false,
        annotation_bytes: Vec::new(),
        annotation_byte_offset: 96,
        governing_owner_record_index: 21,
        governing_owner_reference_offset: 97,
        return_members: vec![Located {
            value: source,
            offset: 112,
        }],
        paired_class_tag: tag("256"),
        paired_byte_offset: 100,
        owner_reference: 100,
        owner_reference_offset: 120,
    })
    .unwrap()
}

/// The group of sources `40` and `42` and their results `41` and `43`.
fn group() -> DesignDimensionLocusGroup {
    let locus = |geometry_record_index, role, returned| DesignDimensionLocus {
        geometry_record_index,
        geometry_reference_offset: 0,
        role,
        role_offset: 0,
        returned: Located {
            value: returned,
            offset: 0,
        },
    };
    DesignDimensionLocusGroup {
        id: format!("{STREAM}:design-dimension-locus-group#30"),
        companion_record_index: 22,
        byte_offset: 0,
        class_tag: tag("277"),
        record_index: 30,
        frame_length: 100,
        loci: vec![
            locus(40, 1, 40),
            locus(42, 1, 41),
            locus(41, 0, 42),
            locus(43, 0, 43),
        ],
        owner_reference: 100,
        owner_reference_offset: 0,
        owner_role: 0,
        owner_role_offset: 0,
        state: 0x20,
        state_offset: 0,
        next_class_tag: tag("273"),
        next_record_index: 31,
        next_byte_offset: 100,
    }
}

fn curve(record_index: u32, secondary_id: u64) -> SketchCurveIdentity {
    SketchCurveIdentity {
        id: format!("{STREAM}:sketch-curve#{record_index}"),
        record_index,
        owner_reference: Some(100),
        geometry_group: None,
        class_tag: tag("262"),
        byte_offset: 0,
        geometry_offset: 0,
        entity_genesis: None,
        primary_id: std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        secondary_id,
        geometry: None,
        planar_z_noise: None,
        tail_marker: None,
        construction: None,
        fixed: None,
    }
}

/// The native reference and pairs of each offset that the frame and `groups`
/// project. The result of source `42` lies at `second_result`.
fn offsets(
    groups: &[DesignDimensionLocusGroup],
    second_result: f64,
) -> Vec<(Option<String>, Vec<SketchOffsetPair>)> {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [curve(40, 0), curve(41, 7), curve(42, 0), curve(43, 8)];
    let entities = curves
        .iter()
        .zip([0.0, 2.0, 10.0, second_result])
        .map(|(curve, v)| {
            SketchEntity::new(
                entity_id(curve.record_index),
                sketch.clone(),
                SketchGeometry::line(Point2::new(0.0, v), Point2::new(10.0, v)).unwrap(),
            )
            .with_native_ref(Some(curve.id.clone()))
        })
        .collect::<Vec<_>>();
    project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: &[placement],
            parameters: &[parameter()],
            owners: &[owner()],
            pairs: &[],
            groups,
            annotation_frames: &[frame()],
            null_pairs: &[],
            companions: &[companion()],
            recipe_records: &[],
            points: &[],
            curves: &curves,
            entities: &entities,
        },
        &[],
    )
    .into_iter()
    .filter_map(|constraint| match constraint.definition {
        SketchConstraintDefinition::Offset {
            pairs,
            parameter: Some(_),
            ..
        } => Some((constraint.native_ref, pairs)),
        _ => None,
    })
    .collect()
}

fn entity_id(record_index: u32) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#curve-{record_index}")).unwrap()
}

fn pair(source: u32, result: u32, source_reversed: bool) -> SketchOffsetPair {
    SketchOffsetPair {
        source: entity_id(source),
        result: entity_id(result),
        source_reversed,
    }
}

#[test]
fn a_one_operand_frame_without_an_offset_group_states_its_offset() {
    assert_eq!(
        offsets(&[], 12.0),
        [(Some(frame().id), vec![pair(40, 41, false)])]
    );
}

#[test]
fn a_one_operand_frame_does_not_repeat_the_offset_of_its_locus_group() {
    for (second_result, second_reversed) in [(12.0, false), (8.0, true)] {
        assert_eq!(
            offsets(&[group()], second_result),
            [(
                Some(group().id),
                vec![pair(40, 41, false), pair(42, 43, second_reversed)]
            )]
        );
    }
}

#[test]
fn a_covered_annotation_frame_does_not_emit_a_redundant_native_constraint() {
    let placement = placement();
    let sketch = neutral_sketch_id(&placement);
    let curves = [curve(40, 0), curve(41, 7), curve(42, 0), curve(43, 8)];
    let entities = curves
        .iter()
        .zip([0.0, 2.0, 10.0, 12.0])
        .map(|(curve, v)| {
            SketchEntity::new(
                entity_id(curve.record_index),
                sketch.clone(),
                SketchGeometry::line(Point2::new(0.0, v), Point2::new(10.0, v)).unwrap(),
            )
            .with_native_ref(Some(curve.id.clone()))
        })
        .collect::<Vec<_>>();
    let constraints = project_dimension_constraints(
        &crate::design::dimensions::DimensionConstraintInputs {
            placements: &[placement],
            parameters: &[parameter()],
            owners: &[owner()],
            pairs: &[],
            groups: &[group()],
            annotation_frames: &[frame()],
            null_pairs: &[],
            companions: &[companion()],
            recipe_records: &[],
            points: &[],
            curves: &curves,
            entities: &entities,
        },
        &[],
    );
    assert!(constraints.iter().any(|constraint| matches!(
        constraint.definition,
        SketchConstraintDefinition::Offset {
            parameter: Some(_),
            ..
        }
    )));
    assert!(constraints.iter().all(|constraint| !matches!(
        constraint.definition,
        SketchConstraintDefinition::Native { .. }
    )));
}
