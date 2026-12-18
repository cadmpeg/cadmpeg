// SPDX-License-Identifier: Apache-2.0

use std::num::NonZeroU32;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::project_dimension_constraints;
use crate::design::dimensions::DimensionConstraintInputs;
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use crate::layout::dimension_annotation_absent_metadata as absent_metadata;
use crate::record_ids::neutral_sketch_id;
use crate::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionAnnotationFrameDraft,
    DesignDimensionAnnotationOperand,
};
use crate::records::identity::Located;
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterDiscriminator, DesignParameterDraft,
    DesignParameterOwner, DesignParameterOwnerWire, DesignParameterSource,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

const STREAM: &str = "f3d:A";
const SKETCH_ENTITY: u32 = 100;
const PARAMETER: u32 = 20;
const OWNER: u32 = 21;
const COMPANION: u32 = 22;
const CONTAINER: u32 = 30;
const POINT: u32 = 40;
/// The length of a typed local reference.
const TYPED_REFERENCE: u64 = 51;

fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}"))
            .unwrap(),
        visibility: None,
        class_tag: class_tag("356"),
        record_index: 11,
        paired_class_tag: class_tag("259"),
    }
}

/// A 10 mm diameter dimension `d2`.
fn parameter() -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#{PARAMETER}"),
        byte_offset: 0,
        class_tag: class_tag("305"),
        record_index: PARAMETER,
        source_ordinal: 2,
        source: DesignParameterSource::new(
            "Diameter Dimension-2".into(),
            Some(21),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: "10 mm".into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(crate::records::identity::RecordedValue {
            value: "mm".into(),
            offset: 70,
        }),
        name: "d2".into(),
        name_offset: 80,
        evaluated_value: 1.0,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

fn owner() -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{OWNER}"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: class_tag("292"),
        record_index: OWNER,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: 1.0,
        evaluated_value_offset: 40,
        parameter_record_index: PARAMETER,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: COMPANION,
    })
    .unwrap()
}

fn companion() -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#{COMPANION}"),
        0,
        class_tag("408"),
        COMPANION,
        OWNER,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
}

fn point() -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        id: format!("{STREAM}:sketch-point#{POINT}"),
        record_index: POINT,
        owner_reference: Some(SKETCH_ENTITY),
        geometry_group: None,
        class_tag: class_tag("300"),
        byte_offset: 0,
        coordinate_offset: 0,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            u64::from(POINT),
            SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap()
}

/// A typed-reference diameter frame in the payload of companion `CONTAINER`
/// that names the point `POINT`, which no diameter measures.
fn typed_frame() -> DesignDimensionAnnotationFrame {
    let base = 100;
    let operand = |ordinal: u64| base + 24 + ordinal * (TYPED_REFERENCE + 4);
    let annotation_byte_offset = operand(2) + u64_from_index(absent_metadata::LEN);
    let governing_owner_reference_offset = annotation_byte_offset + 2 + 1;
    let draft = DesignDimensionAnnotationFrameDraft {
        id: format!("{STREAM}:design-dimension-annotation-frame#{base}"),
        companion_record_index: Some(CONTAINER),
        governing_companion_record_index: COMPANION,
        byte_offset: base,
        class_tag: class_tag("263"),
        record_index: 3,
        frame_length: 400,
        operands: [None, NonZeroU32::new(POINT)]
            .into_iter()
            .zip(0..)
            .map(
                |(geometry_record_index, ordinal)| DesignDimensionAnnotationOperand {
                    geometry_record_index,
                    geometry_reference_offset: operand(ordinal) + 1,
                    role: 1,
                    role_offset: operand(ordinal) + TYPED_REFERENCE,
                },
            )
            .collect(),
        entity_genesis: None,
        metadata_absent: true,
        annotation_bytes: vec![7, 8],
        annotation_byte_offset,
        governing_owner_record_index: OWNER,
        governing_owner_reference_offset,
        return_members: vec![Located {
            value: NonZeroU32::new(POINT).unwrap(),
            offset: governing_owner_reference_offset + TYPED_REFERENCE + 4,
        }],
        paired_class_tag: class_tag("259"),
        paired_byte_offset: base + 400,
        owner_reference: SKETCH_ENTITY,
        owner_reference_offset: base + 420,
    };
    DesignDimensionAnnotationFrame::try_new_typed(draft, 0).unwrap()
}

#[test]
fn a_typed_frame_without_an_exact_definition_keeps_the_companion_relation() {
    let placement = placement();
    let parameter = parameter();
    let owner = owner();
    let companion = companion();
    let points = [point()];
    let sketch = neutral_sketch_id(&placement);
    let circle = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#circle").unwrap(),
        sketch.clone(),
        SketchGeometry::circle(Point2::new(3.0, 0.0), Length::new(5.0).unwrap()).unwrap(),
    );
    let entities = [
        SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#point").unwrap(),
            sketch,
            SketchGeometry::point(points[0].coordinates()).unwrap(),
        )
        .with_native_ref(Some(points[0].id.clone())),
        circle.clone(),
    ];
    let frames = [typed_frame()];
    let project = |annotation_frames: &[DesignDimensionAnnotationFrame]| {
        project_dimension_constraints(
            &DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: &[],
                groups: &[],
                annotation_frames,
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: &[],
                points: &points,
                curves: &[],
                entities: &entities,
            },
            &[],
        )
    };
    let main = project(&[]);
    let [constraint] = main.as_slice() else {
        panic!("one companion relation: {main:?}");
    };
    assert!(matches!(
        &constraint.definition,
        SketchConstraintDefinition::Diameter { entity, .. } if entity == circle.id()
    ));
    assert_eq!(project(&frames), main);
}
