// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeSet;

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::{line, placement, read, Sources};
use crate::design::dimensions::TypedFrameConflicts;
use crate::design::sketches::{
    SketchConstraint, SketchConstraintDefinition as Definition,
    SpatialSketchConstraintDefinition as SpatialDefinition,
};
use crate::design::test_support::{
    annotation_frame, annotation_frame_of, millimetre_parameter, typed_annotation_of,
    AnnotationFrameSpec,
};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionRecipeRecord,
};
use cadmpeg_f3d_native::records::parameters::{
    DesignCompanionPayload, DesignParameter, DesignParameterCompanion, DesignParameterOwner,
    DesignParameterOwnerWire,
};
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveGeometry, SketchCurveIdentity, SketchSurface, SketchSurfaceGeometry,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

const STREAM: &str = "f3d:A";
const SKETCH_ENTITY: u32 = 100;
const OTHER_SKETCH_ENTITY: u32 = 200;
const COMPANION: u32 = 22;

fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

fn parameter() -> DesignParameter {
    millimetre_parameter(4, "Linear Dimension-4", "2 mm", "d4", 0.2)
}

fn owner() -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        parameter_record_index: 20,
        companion_record_index: COMPANION,
        ..crate::design::test_support::parameter_owner_wire(STREAM, 10, 21)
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

fn dimensions(
    curves: &[SketchCurveIdentity],
    frames: &[DesignDimensionAnnotationFrame],
    recipes: &[DesignDimensionRecipeRecord],
) -> (Vec<SketchConstraint>, Vec<LossNote>) {
    let (sketches, losses) = sketches(curves, &[], frames, recipes);
    (sketches.constraints, losses)
}

/// The sketches with the losses that report an assumed frame relation.
fn sketches(
    curves: &[SketchCurveIdentity],
    surfaces: &[SketchSurface],
    frames: &[DesignDimensionAnnotationFrame],
    recipes: &[DesignDimensionRecipeRecord],
) -> (super::super::Sketches, Vec<LossNote>) {
    let (sketches, mut losses) = read_sketches(curves, surfaces, frames, recipes);
    losses.retain(|loss| {
        [
            F3dLossCode::DimensionCompanionRelationAssumed.kind(),
            F3dLossCode::DimensionFrameRelationAssumed.kind(),
        ]
        .contains(&loss.code)
    });
    (sketches, losses)
}

fn read_sketches(
    curves: &[SketchCurveIdentity],
    surfaces: &[SketchSurface],
    frames: &[DesignDimensionAnnotationFrame],
    recipes: &[DesignDimensionRecipeRecord],
) -> (super::super::Sketches, Vec<LossNote>) {
    let foot_origin = BTreeSet::new();
    let owning_placement = DesignSketchPlacement {
        scope_record_index: Some(10),
        entity_id: format!("Sketch_{SKETCH_ENTITY}").try_into().unwrap(),
        ..placement(STREAM)
    };
    let other_placement = DesignSketchPlacement {
        id: format!("{STREAM}:design-sketch-placement#other"),
        scope_record_index: Some(12),
        entity_id: format!("Sketch_{OTHER_SKETCH_ENTITY}").try_into().unwrap(),
        record_index: 13,
        ..placement(STREAM)
    };
    let sources = Sources {
        features: &[],
        placements: &[owning_placement, other_placement],
        foot_origin: &foot_origin,
        points: &[],
        curves,
        texts: &[],
        surfaces,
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
    (sketches, losses)
}

fn line_id(constraint: &SketchConstraint, record_index: u64, secondary: u64) -> SketchEntityId {
    cadmpeg_f3d_native::ids::neutral_sketch_curve_id(&constraint.sketch, record_index, secondary)
}

fn assert_replaces(
    frame: &DesignDimensionAnnotationFrame,
    repeated: &SketchConstraint,
    members: &str,
    (constraints, losses): (Vec<SketchConstraint>, Vec<LossNote>),
) {
    let [constraint] = constraints.as_slice() else {
        panic!("one frame relation: {constraints:?}");
    };
    assert!(matches!(
        &constraint.definition,
        Definition::Distance { entities, .. }
            if *entities == [line_id(constraint, 40, 0), line_id(constraint, 41, 0)]
    ));
    assert_eq!(constraint.native_ref.as_deref(), Some(frame.id.as_str()));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::DimensionFrameRelationAssumed.kind());
    assert!(loss.message.contains(&format!("frame {} ", frame.id)));
    assert!(loss
        .message
        .contains(&format!("{} over {members}.", repeated.id.as_str())));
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
    assert_replaces(
        &frame,
        repeated,
        "3 lines that are each as long as the value",
        read,
    );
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
    assert_replaces(
        &frame,
        repeated,
        "2 pairs that each measure the value",
        read,
    );
}

#[test]
fn a_typed_frame_of_lines_of_another_sketch_keeps_the_repeated_length() {
    let other = |record_index, v| SketchCurveIdentity {
        owner_reference: Some(OTHER_SKETCH_ENTITY),
        ..horizontal(record_index, v, 4.0)
    };
    let curves = [
        other(40, 0.0),
        other(41, 2.0),
        horizontal(42, 0.0, 2.0),
        horizontal(43, 7.0, 2.0),
    ];
    let frame = typed_annotation_of(STREAM, vec![0; 148]);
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
}

fn surface(owner: u32) -> SketchSurface {
    SketchSurface {
        id: format!("{STREAM}:sketch-surface#60"),
        record_index: 60,
        owner_reference: Some(owner),
        class_tag: class_tag("376"),
        byte_offset: 0,
        entity_genesis: None,
        persistent_id: std::num::NonZeroU64::new(60).unwrap(),
        geometry: SketchSurfaceGeometry::from_parts(
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
                vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
            ],
        )
        .unwrap(),
    }
}

#[test]
fn a_typed_frame_of_a_spatial_sketch_replaces_the_companion_relation() {
    let curves = [
        horizontal(40, 0.0, 2.0),
        horizontal(41, 2.0, 2.0),
        horizontal(42, 9.0, 2.0),
    ];
    let frame = typed_annotation_of(STREAM, vec![0; 148]);
    let surfaces = &[surface(SKETCH_ENTITY)];
    let (unread, losses) = sketches(&curves, surfaces, &[], &[]);
    assert_eq!(unread.spatial.len(), 1);
    assert_eq!(unread.spatial_constraints.len(), 1);
    assert!(losses.is_empty());
    let (read, losses) = sketches(&curves, surfaces, std::slice::from_ref(&frame), &[]);
    assert!(read.constraints.is_empty());
    let [relation] = read.spatial_constraints.as_slice() else {
        panic!("one relation: {:?}", read.spatial_constraints);
    };
    assert_eq!(relation.native_ref.as_ref(), Some(&frame.id));
    assert!(matches!(
        relation.definition,
        SpatialDefinition::ParallelLineDistance { .. }
    ));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::DimensionFrameRelationAssumed.kind());
    assert_eq!(relation.driving, None);

    let mut annotation = vec![0; 148];
    annotation[97..105].copy_from_slice(&0.2_f64.to_le_bytes());
    annotation[129] = 1;
    annotation[146] = 1;
    let driven = typed_annotation_of(STREAM, annotation);
    let (read, _) = sketches(&curves, surfaces, &[driven], &[]);
    let [relation] = read.spatial_constraints.as_slice() else {
        panic!("one relation: {:?}", read.spatial_constraints);
    };
    assert_eq!(relation.driving, Some(false));
}

#[test]
fn a_typed_frame_of_a_spatial_sketch_keeps_the_repeated_length_of_another_sketch() {
    let other = |record_index, v| SketchCurveIdentity {
        owner_reference: Some(OTHER_SKETCH_ENTITY),
        ..horizontal(record_index, v, 4.0)
    };
    let curves = [
        other(40, 0.0),
        other(41, 2.0),
        horizontal(42, 0.0, 2.0),
        horizontal(43, 7.0, 2.0),
    ];
    let surfaces = &[surface(OTHER_SKETCH_ENTITY)];
    let mut frame = typed_annotation_of(STREAM, vec![0; 148]);
    frame.owner_reference = OTHER_SKETCH_ENTITY;
    let (unread, _) = sketches(&curves, surfaces, &[], &[]);
    assert!(matches!(
        unread.constraints.as_slice(),
        [SketchConstraint {
            definition: Definition::RepeatedLength { .. },
            ..
        }]
    ));
    let (read, losses) = sketches(&curves, surfaces, std::slice::from_ref(&frame), &[]);
    assert_eq!(read.constraints, unread.constraints);
    assert!(read.spatial_constraints.is_empty());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::DimensionCompanionRelationAssumed.kind()
    );
}

const ONE_LINE: AnnotationFrameSpec<'_> = AnnotationFrameSpec {
    stream: STREAM,
    typed: true,
    container: 31,
    governed_companion: COMPANION,
    governing_owner: 21,
    sketch: SKETCH_ENTITY,
    member: 40,
};

fn one_line_frame() -> DesignDimensionAnnotationFrame {
    annotation_frame(&ONE_LINE)
}

#[test]
fn a_typed_frame_of_two_lines_beside_a_searched_offset_keeps_the_repeated_length() {
    let mut curves = [
        horizontal(40, 0.0, 2.0),
        horizontal(41, 2.0, 2.0),
        horizontal(42, 9.0, 2.0),
    ];
    curves[1].secondary_id = 7;
    let frames = [typed_annotation_of(STREAM, vec![0; 148]), one_line_frame()];
    let (unread, _) = dimensions(&curves, &[], &[]);
    assert!(matches!(
        unread.as_slice(),
        [SketchConstraint {
            definition: Definition::RepeatedLength { .. },
            ..
        }]
    ));
    let (constraints, losses) = dimensions(&curves, &frames, &[]);
    assert_eq!(constraints, unread);
    assert_eq!(losses.len(), frames.len());
    for frame in &frames {
        assert!(losses.iter().any(|loss| {
            loss.code == F3dLossCode::DimensionCompanionRelationAssumed.kind()
                && loss.message.contains(&format!("frame {} ", frame.id))
        }));
    }
}

#[test]
fn a_distance_of_two_named_lines_replaces_the_repeated_length() {
    let mut curves = [horizontal(40, 0.0, 2.0), horizontal(41, 2.0, 2.0)];
    curves[1].secondary_id = 7;
    let mut annotation = vec![0; 148];
    annotation[97..105].copy_from_slice(&0.2_f64.to_le_bytes());
    annotation[129] = 1;
    annotation[146] = 1;
    let frame = typed_annotation_of(STREAM, annotation);
    let (constraints, losses) = dimensions(&curves, std::slice::from_ref(&frame), &[]);
    let [constraint] = constraints.as_slice() else {
        panic!("one frame relation: {constraints:?}");
    };
    assert!(matches!(
        &constraint.definition,
        Definition::Distance { entities, .. }
            if *entities == [line_id(constraint, 40, 0), line_id(constraint, 41, 7)]
    ));
    assert_eq!(constraint.native_ref.as_deref(), Some(frame.id.as_str()));
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(loss.code, F3dLossCode::DimensionFrameRelationAssumed.kind());
}

#[test]
fn a_typed_frame_of_one_line_keeps_the_repeated_length() {
    let mut curves = [horizontal(40, 0.0, 2.0), horizontal(41, 2.0, 2.0)];
    curves[1].secondary_id = 7;
    let frame = one_line_frame();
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

/// The relations of a document stay when it stores a frame outside the payloads;
/// a native constraint and a repeated measure can yield.
#[test]
fn a_frame_outside_the_payloads_keeps_each_linear_relation_of_the_document() {
    let other = |record_index, v| SketchCurveIdentity {
        owner_reference: Some(OTHER_SKETCH_ENTITY),
        ..horizontal(record_index, v, 4.0)
    };
    let documents = [
        vec![horizontal(40, 0.0, 2.0), horizontal(41, 2.0, 2.0)],
        vec![horizontal(40, 0.0, 4.0), horizontal(41, 2.0, 4.0)],
        vec![horizontal(40, 0.0, 2.0), horizontal(41, 7.0, 2.0)],
        vec![horizontal(40, 0.0, 4.0), horizontal(42, 2.0, 4.0)],
        vec![other(40, 0.0), other(41, 2.0), horizontal(42, 0.0, 2.0)],
        vec![
            horizontal(40, 0.0, 4.0),
            other(41, 2.0),
            horizontal(42, 2.0, 4.0),
        ],
        vec![
            horizontal(40, 0.0, 4.0),
            horizontal(41, 2.0, 4.0),
            horizontal(42, 20.0, 5.0),
            horizontal(43, 22.0, 5.0),
        ],
    ];
    let outside = [typed_annotation_of(STREAM, vec![0; 148]), one_line_frame()].map(|mut frame| {
        frame.companion_record_index = None;
        frame
    });
    let mut read = 0;
    for curves in &documents {
        for recipes in [vec![], vec![recipe()]] {
            let (settled, _) = dimensions(curves, &[], &recipes);
            for frame in &outside {
                let (found, _) = dimensions(curves, std::slice::from_ref(frame), &recipes);
                let added = found
                    .iter()
                    .filter(|constraint| constraint.native_ref.as_ref() == Some(&frame.id))
                    .count();
                for constraint in &settled {
                    let yields = matches!(
                        constraint.definition,
                        Definition::Native { .. }
                            | Definition::RepeatedLength { .. }
                            | Definition::RepeatedDistance { .. }
                            | Definition::ParallelLineSetDistance { .. }
                    );
                    assert!(
                        yields && added > 0 || found.contains(constraint),
                        "{constraint:#?} {found:#?}"
                    );
                }
                read += added;
            }
        }
    }
    assert!(read > 0);
}

#[test]
fn a_searched_offset_of_a_frame_outside_the_payloads_keeps_the_repeated_length() {
    let mut curves = [horizontal(40, 0.0, 2.0), horizontal(41, 2.0, 2.0)];
    curves[1].secondary_id = 7;
    let mut frame = one_line_frame();
    frame.companion_record_index = None;
    let (unread, _) = dimensions(&curves, &[], &[]);
    let (constraints, losses) = dimensions(&curves, std::slice::from_ref(&frame), &[]);
    assert_eq!(constraints, unread);
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:?}");
    };
    assert_eq!(
        loss.code,
        F3dLossCode::DimensionCompanionRelationAssumed.kind()
    );
}

#[test]
fn a_driven_frame_outside_the_payloads_reports_a_value_that_the_kept_relation_does_not_measure() {
    let mut curves = [horizontal(40, 0.0, 2.0), horizontal(41, 5.0, 2.0)];
    curves[1].secondary_id = 7;
    let (unread, _) = dimensions(&curves, &[], &[]);
    for (measured, reported) in [(0.3_f64, true), (0.2, false)] {
        let mut annotation = vec![0; 148];
        annotation[97..105].copy_from_slice(&measured.to_le_bytes());
        annotation[129] = 1;
        annotation[146] = 1;
        let mut frame = annotation_frame_of(&ONE_LINE, &[ONE_LINE.member], annotation);
        frame.companion_record_index = None;
        // No line lies 2 mm from the line of the frame, so it states no relation.
        let (constraints, losses) = dimensions(&curves, std::slice::from_ref(&frame), &[]);
        assert_eq!(constraints.len(), 1);
        assert_eq!(constraints[0].definition, unread[0].definition);
        let codes = losses.into_iter().map(|loss| loss.code).collect::<Vec<_>>();
        let expected = reported.then(|| F3dLossCode::DimensionCompanionRelationAssumed.kind());
        assert_eq!(codes, expected.into_iter().collect::<Vec<_>>());
    }
}

#[test]
fn each_conflict_of_a_typed_frame_charges_its_loss() {
    let frames = vec!["frame".to_owned()];
    for conflicts in [
        TypedFrameConflicts {
            kept: frames.clone(),
            ..TypedFrameConflicts::default()
        },
        TypedFrameConflicts {
            other_values: frames.clone(),
            ..TypedFrameConflicts::default()
        },
        TypedFrameConflicts {
            unused_sectors: frames.clone(),
            ..TypedFrameConflicts::default()
        },
    ] {
        let mut losses = Vec::new();
        super::super::charge_typed_frame_conflicts(&conflicts, &mut losses);
        let [loss] = losses.as_slice() else {
            panic!("one loss: {losses:?}");
        };
        assert_eq!(
            loss.code,
            F3dLossCode::DimensionCompanionRelationAssumed.kind()
        );
    }
}

#[test]
fn a_dimension_without_operands_reports_that_its_operands_were_found_by_size() {
    let (read, losses) = read_sketches(&[horizontal(1, 0.0, 2.0)], &[], &[], &[]);
    let constraints = read.constraints;
    assert!(
        matches!(
            constraints.as_slice(),
            [SketchConstraint {
                definition: Definition::DistanceLoci { .. },
                ..
            }]
        ),
        "{constraints:#?}"
    );
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [F3dLossCode::DimensionOperandsFoundBySize.kind()]
    );
}

#[test]
fn a_recipe_group_dimension_reports_that_its_operands_were_found_by_size() {
    let (read, losses) = read_sketches(
        &[horizontal(1, 0.0, 5.0), horizontal(2, 2.0, 5.0)],
        &[],
        &[],
        &[recipe()],
    );
    assert!(
        matches!(
            read.constraints.as_slice(),
            [SketchConstraint {
                definition: Definition::Distance { .. },
                ..
            }]
        ),
        "{:#?}",
        read.constraints
    );
    assert_eq!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .collect::<Vec<_>>(),
        [F3dLossCode::DimensionOperandsFoundBySize.kind()]
    );
}
