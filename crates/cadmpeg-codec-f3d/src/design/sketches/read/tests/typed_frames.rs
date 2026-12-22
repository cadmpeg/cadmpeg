// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::{line, placement, read, Sources};
use crate::design::sketches::{SketchConstraint, SketchConstraintDefinition as Definition};
use crate::design::test_support::{annotation_frame, typed_annotation_of, AnnotationFrameSpec};
use crate::loss::F3dLossCode;
use crate::records::dimensions::{DesignDimensionAnnotationFrame, DesignDimensionRecipeRecord};
use crate::records::identity::{Located, RecordedValue};
use crate::records::parameters::{
    DesignCompanionPayload, DesignParameter, DesignParameterCompanion,
    DesignParameterDiscriminator, DesignParameterDraft, DesignParameterOwner,
    DesignParameterOwnerWire, DesignParameterSource,
};
use crate::records::recipes::ConstructionRecipeKind;
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use crate::records::sketch_placement::DesignSketchPlacement;

const STREAM: &str = "f3d:A";
const SKETCH_ENTITY: u32 = 100;
const COMPANION: u32 = 22;

fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

/// A 2 mm linear dimension `d4`.
fn parameter() -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#20"),
        byte_offset: 0,
        class_tag: class_tag("305"),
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
        class_tag: class_tag("292"),
        record_index: 21,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: 0.2,
        evaluated_value_offset: 40,
        parameter_record_index: 20,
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
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        0,
    )
    .bound(DesignCompanionPayload::new(58, 200, Vec::new()))
}

fn recipe() -> DesignDimensionRecipeRecord {
    DesignDimensionRecipeRecord {
        id: format!("{STREAM}:design-dimension-recipe-record#30"),
        companion_record_index: COMPANION,
        recipe_ordinal: 0,
        recipe_id: format!("{STREAM}:construction-recipe#30"),
        recipe_kind: ConstructionRecipeKind::Edge,
        byte_offset: 0,
        class_tag: class_tag("423"),
        record_index: 30,
        frame_length: 10,
        prefix_offset: 0,
        prefix_bytes: Vec::new().into(),
        references: Vec::new(),
        program_offset: 0,
        program: vec![-1],
        matching_edge_operand_ids: Vec::new(),
    }
}

/// The horizontal line `record_index` of `length` mm at height `v`.
fn horizontal(record_index: u32, v: f64, length: f64) -> SketchCurveIdentity {
    SketchCurveIdentity {
        geometry: Some(
            SketchCurveGeometry::line(
                Point3::new(0.0, v, 0.0),
                Point3::new(length, v, 0.0),
                Vector3::new(1.0, 0.0, 0.0).unit().unwrap(),
                Vector3::new(0.0, 0.0, 1.0),
            )
            .unwrap(),
        ),
        ..line(STREAM, record_index, SKETCH_ENTITY, false)
    }
}

/// The dimension relations of the sketch with `curves` and the dimension `d4`.
fn dimensions(
    curves: &[SketchCurveIdentity],
    frames: &[DesignDimensionAnnotationFrame],
    recipes: &[DesignDimensionRecipeRecord],
) -> (Vec<SketchConstraint>, Vec<LossNote>) {
    let foot_origin = BTreeSet::new();
    let placement = DesignSketchPlacement {
        scope_record_index: Some(10),
        entity_id: format!("Sketch_{SKETCH_ENTITY}").try_into().unwrap(),
        ..placement(STREAM)
    };
    let sources = Sources {
        features: &[],
        placements: &[placement],
        foot_origin: &foot_origin,
        points: &[],
        curves,
        texts: &[],
        surfaces: &[],
        relations: &[],
        parameters: &[parameter()],
        owners: &[owner()],
        companions: &[companion()],
        pairs: &[],
        null_pairs: &[],
        groups: &[],
        annotation_frames: frames,
        presentation_frames: &[],
        recipe_records: recipes,
        linear_tolerance: 1.0e-6,
    };
    let mut losses = Vec::new();
    let sketches = crate::test_support::with_decode_context(|ctx| read(ctx, &sources, &mut losses))
        .expect("sketches read");
    losses.retain(|loss| {
        [
            F3dLossCode::DimensionCompanionRelationAssumed.kind(),
            F3dLossCode::DimensionFrameRelationAssumed.kind(),
        ]
        .contains(&loss.code)
    });
    (sketches.constraints, losses)
}

/// Asserts that `frame` gives the one relation, between the lines 40 and 41,
/// and that one loss names it and the constraint `repeated`.
fn assert_replaces(
    frame: &DesignDimensionAnnotationFrame,
    repeated: &SketchConstraint,
    members: usize,
    (constraints, losses): (Vec<SketchConstraint>, Vec<LossNote>),
) {
    let [constraint] = constraints.as_slice() else {
        panic!("one frame relation: {constraints:?}");
    };
    assert!(matches!(
        &constraint.definition,
        Definition::Distance { entities, .. } if entities.len() == 2
    ));
    assert_eq!(constraint.native_ref.as_deref(), Some(frame.id.as_str()));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::DimensionFrameRelationAssumed.kind());
    assert!(loss.message.contains(&format!("frame {} ", frame.id)));
    assert!(loss
        .message
        .contains(&format!("{} over {members} members", repeated.id.as_str())));
}

#[test]
fn a_typed_frame_of_two_lines_replaces_the_repeated_length() {
    let curves = [
        horizontal(40, 0.0, 2.0),
        horizontal(41, 2.0, 2.0),
        horizontal(42, 9.0, 2.0),
    ];
    let frame = typed_annotation_of(STREAM, vec![0; 148]);
    let (unread, losses) = dimensions(&curves, &[], &[]);
    let [repeated] = unread.as_slice() else {
        panic!("one companion relation: {unread:?}");
    };
    assert!(matches!(
        &repeated.definition,
        Definition::RepeatedLength { entities, .. } if entities.len() == 3
    ));
    assert!(losses.is_empty());
    let read = dimensions(&curves, std::slice::from_ref(&frame), &[]);
    assert_replaces(&frame, repeated, 3, read);
}

#[test]
fn a_typed_frame_of_two_lines_replaces_the_repeated_distance_of_a_recipe() {
    let curves = [
        horizontal(40, 0.0, 4.0),
        horizontal(41, 2.0, 4.0),
        horizontal(42, 20.0, 5.0),
        horizontal(43, 22.0, 5.0),
    ];
    let frame = typed_annotation_of(STREAM, vec![0; 148]);
    let (unread, losses) = dimensions(&curves, &[], &[recipe()]);
    let [repeated] = unread.as_slice() else {
        panic!("one recipe relation: {unread:?}");
    };
    assert!(matches!(
        &repeated.definition,
        Definition::RepeatedDistance { measurements, .. } if measurements.len() == 2
    ));
    assert!(losses.is_empty());
    let read = dimensions(&curves, std::slice::from_ref(&frame), &[recipe()]);
    assert_replaces(&frame, repeated, 2, read);
}

/// The frame names line 40, whose length is the value of the dimension. A
/// search for the offset of line 40 finds line 41.
#[test]
fn a_typed_frame_of_one_line_keeps_the_repeated_length() {
    let mut curves = [horizontal(40, 0.0, 2.0), horizontal(41, 2.0, 2.0)];
    curves[1].secondary_id = 7;
    let frame = annotation_frame(&AnnotationFrameSpec {
        stream: STREAM,
        typed: true,
        container: 31,
        governed_companion: COMPANION,
        governing_owner: 21,
        sketch: SKETCH_ENTITY,
        member: 40,
    });
    let (unread, _) = dimensions(&curves, &[], &[]);
    assert!(matches!(
        unread.as_slice(),
        [SketchConstraint {
            definition: Definition::RepeatedLength { .. },
            ..
        }]
    ));
    let (constraints, losses) = dimensions(&curves, std::slice::from_ref(&frame), &[]);
    assert_eq!(constraints, unread);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::DimensionCompanionRelationAssumed.kind()
    );
    assert!(loss.message.contains(&format!("frame {} ", frame.id)));
}
