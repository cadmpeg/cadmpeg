// SPDX-License-Identifier: Apache-2.0
use super::super::presentation_frame;
use super::{
    neutral_sketch_id, ConstructionRecipeKind, DesignDimensionRecipeRecord,
    DesignParameterCompanion, DesignSketchPlacement, Point2, SketchConstraintDefinition,
    SketchCurveIdentity, SketchEntity, SketchEntityId, SketchGeometry,
};
use crate::design::dimensions::project_dimension_constraints;
use crate::test_support::sketch_curve_identity;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame;

const STREAM: &str = "f3d:A";

fn class(tag: &str) -> cadmpeg_f3d_native::records::references::DesignClassTag {
    cadmpeg_f3d_native::records::references::DesignClassTag::try_from(tag.to_owned()).unwrap()
}

fn curve(record_index: u32) -> SketchCurveIdentity {
    sketch_curve_identity(
        format!("{STREAM}:sketch-curve#{record_index}"),
        record_index,
        100,
        "300",
        u64::from(record_index),
        0,
    )
}

fn frame(operands: [u32; 2]) -> DesignDimensionPresentationFrame {
    let id = format!("{STREAM}:design-dimension-presentation-frame#90");
    DesignDimensionPresentationFrame {
        record_index: 90,
        owner_reference: 100,
        governing_owner_record_index: 21,
        governing_parameter_record_index: 20,
        governing_companion_record_index: 22,
        ..presentation_frame(id, operands)
    }
}

#[test]
fn measuring_presentation_frame_precedes_recipe_candidates() {
    let placement = DesignSketchPlacement {
        display_name: None,
        frame: cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrame::new(
            0,
            cadmpeg_f3d_native::records::sketch_placement::DesignSketchFrameForm::ScopeCompact,
        )
        .unwrap(),
        id: format!("{STREAM}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: cadmpeg_f3d_native::records::identity::DesignEntityId::try_from(
            "0_100".to_owned(),
        )
        .expect("valid entity ID"),
        visibility: None,
        class_tag: class("356"),
        record_index: 11,
        paired_class_tag: class("259"),
    };
    let parameter = cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("{STREAM}:design-parameter#20"),
            byte_offset: 0,
            class_tag: class("305"),
            record_index: 20,
            source_ordinal: 4,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "Linear Dimension-4".into(),
                Some(21),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code0,
                    offset: 22,
                }),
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
    .unwrap();
    let owner = cadmpeg_f3d_native::records::parameters::DesignParameterOwner::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterOwnerWire {
            id: format!("{STREAM}:design-parameter-owner#21"),
            byte_offset: 0,
            frame_length: 104,
            class_tag: class("292"),
            record_index: 21,
            scope_record_index: 10,
            local_ordinal: 0,
            evaluated_value: cadmpeg_ir::scalar::FiniteReal::new(0.2).unwrap(),
            evaluated_value_offset: 40,
            parameter_record_index: 20,
            owned_ordinal: 0,
            variant: Some(0),
            companion_record_index: 22,
        },
    )
    .unwrap();
    let companion = DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#22"),
        0,
        class("408"),
        22,
        21,
        std::num::NonZeroU64::new(1).unwrap(),
        0,
    )
    .bound(
        cadmpeg_f3d_native::records::parameters::DesignCompanionPayload::new(58, 200, Vec::new()),
    );
    let recipe = DesignDimensionRecipeRecord {
        id: format!("{STREAM}:design-dimension-recipe-record#30"),
        companion_record_index: 22,
        recipe_ordinal: 0,
        recipe_id: format!("{STREAM}:construction-recipe#30"),
        recipe_kind: ConstructionRecipeKind::Edge,
        byte_offset: 0,
        class_tag: class("423"),
        record_index: 30,
        frame_length: 10,
        prefix_offset: 0,
        prefix_bytes: Vec::new().into(),
        references: Vec::new(),
        program_offset: 0,
        program: vec![-1],
        matching_edge_operand_ids: Vec::new(),
    };
    let sketch = neutral_sketch_id(&placement);
    let line = |record_index: u32, start, end| {
        SketchEntity::new(
            SketchEntityId::mint(format!("synthetic:test:id#line-{record_index}")).unwrap(),
            sketch.clone(),
            SketchGeometry::line(start, end).unwrap(),
        )
        .with_native_ref(Some(curve(record_index).id))
    };
    let entities = [
        line(41, Point2::new(0.0, 0.0), Point2::new(4.0, 0.0)),
        line(42, Point2::new(0.0, 2.0), Point2::new(4.0, 2.0)),
        line(43, Point2::new(10.0, 0.0), Point2::new(10.0, 4.0)),
        line(44, Point2::new(12.0, 0.0), Point2::new(12.0, 4.0)),
    ];
    let curves = [41, 42, 43, 44].map(curve);
    let project = |frames: &[DesignDimensionPresentationFrame]| {
        project_dimension_constraints(
            &crate::design::dimensions::DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&parameter),
                owners: std::slice::from_ref(&owner),
                pairs: &[],
                groups: &[],
                annotation_frames: &[],
                null_pairs: &[],
                companions: std::slice::from_ref(&companion),
                recipe_records: std::slice::from_ref(&recipe),
                points: &[],
                curves: &curves,
                entities: &entities,
            },
            frames,
            &[],
            1.0e-6,
        )
        .0
    };
    let definition = |frames: &[DesignDimensionPresentationFrame]| {
        let constraints = project(frames);
        let [constraint] = constraints.as_slice() else {
            panic!("expected one recipe-backed dimension")
        };
        constraint.definition.clone()
    };

    assert!(matches!(
        definition(&[]),
        SketchConstraintDefinition::RepeatedDistance { .. }
    ));
    assert!(matches!(
        definition(&[frame([43, 44])]),
        SketchConstraintDefinition::Distance { entities: selected, .. }
            if selected == [entities[2].id().clone(), entities[3].id().clone()]
    ));
    assert!(matches!(
        definition(&[frame([41, 43])]),
        SketchConstraintDefinition::RepeatedDistance { .. }
    ));
}
