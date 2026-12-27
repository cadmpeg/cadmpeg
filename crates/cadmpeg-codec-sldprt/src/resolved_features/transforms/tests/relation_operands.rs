//! Unary, binary, axis, and line operand resolution tests.

use super::marker;
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
};
use crate::resolved_features::relation_loci::profile_loci_by_marker;
use crate::resolved_features::relation_loci::relation_contradicts_geometry;
use crate::resolved_features::relation_loci::single_marker_line_entity;
use crate::resolved_features::relation_loci::{typed_relation_definition, MarkerLoci};
use crate::test_support::design::front_sketch;
use crate::test_support::design::point_entity;
use crate::test_support::history::bare_lane;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

#[test]
fn point_operand_canonicalizes_shared_endpoint_loci() {
    let resource_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let sketch_id = mint::<SketchId>("synthetic:test:id#sketch");
    let sketch = front_sketch(sketch_id.clone());
    let feature = super::sketch_node(Some(sketch_id.clone()), "feature-native");
    let first_id = mint::<SketchEntityId>("synthetic:test:id#a-first");
    let second_id = mint::<SketchEntityId>("synthetic:test:id#z-second");
    let first = SketchEntity::new(
        first_id.clone(),
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(1.0, 0.0),
        })
        .unwrap(),
    )
    .with_endpoint_refs(vec!["first-start".into(), "shared".into()]);
    let second = SketchEntity::new(
        second_id.clone(),
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(1.0, 0.0),
            end: Point2::new(1.0, 1.0),
        })
        .unwrap(),
    )
    .with_endpoint_refs(vec!["shared".into(), "second-end".into()]);
    let mut first_start = marker("first-start", Some([0.0, 0.0]));
    first_start = first_start.with_test_position(first_start.ordinal(), 1);
    let mut shared = marker("shared", Some([0.001, 0.0]));
    shared = shared.with_test_position(shared.ordinal(), 2);
    let mut second_end = marker("second-end", Some([0.001, 0.001]));
    second_end = second_end.with_test_position(second_end.ordinal(), 3);
    let relation = FeatureInputRelationInstance {
        id: "point-relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 4,
        family: FeatureInputRelationFamily::CircleDiameter,
        class_ref: "class".into(),
        feature_ref: "feature-native".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["sldprt:test:scalar#unselected-1".into()],
            None,
            None,
        )
        .unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 5,
            reference_ref: "shared-reference".into(),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_8AB6),
            entity_index: 0,
            entity_ref: Some("shared".into()),
        }],
    };
    let lane = FeatureInputLane {
        relation_instances: vec![relation],
        sketch_entities: vec![first_start, shared, second_end],
        ..bare_lane("lane")
    };

    let loci = profile_loci_by_marker(
        &resource_ctx,
        &[feature],
        std::slice::from_ref(&sketch),
        &[first, second],
        std::slice::from_ref(&lane),
    )
    .expect("find the profile loci for each marker");

    assert_eq!(
        loci["shared"],
        vec![SketchLocus::End(first_id)],
        "shared point markers use the canonical physical endpoint locus"
    );
}

#[test]
fn line_operand_rejects_a_circular_geometry_alias() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let line_id = mint::<SketchEntityId>("synthetic:test:id#line");
    let circle_id = mint::<SketchEntityId>("synthetic:test:id#circle");
    let entities = vec![
        SketchEntity::new(
            line_id.clone(),
            sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        )
        .with_native_ref(Some("line-marker".into())),
        SketchEntity::new(
            circle_id.clone(),
            mint::<SketchId>("synthetic:test:id#sketch"),
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(0.0, 0.0),
                radius: Length::new(1.0).unwrap(),
            })
            .unwrap(),
        )
        .with_native_ref(Some("circle-marker".into())),
    ];
    let loci = HashMap::from([
        (
            "line-marker".into(),
            vec![SketchLocus::Entity(line_id.clone())],
        ),
        (
            "circle-marker".into(),
            vec![SketchLocus::Entity(circle_id.clone())],
        ),
    ]);
    let loci = MarkerLoci::new(loci, &HashMap::new());

    assert_eq!(
        single_marker_line_entity(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "circle-marker",
            &HashMap::new(),
            &loci,
            &entities
        )
        .unwrap(),
        None
    );
    assert_eq!(
        single_marker_line_entity(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "line-marker",
            &HashMap::new(),
            &loci,
            &entities
        )
        .unwrap(),
        Some(line_id)
    );
}

#[test]
fn dimension_preserves_structurally_typed_operands_when_geometry_disagrees() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let entities = [
        point_entity("synthetic:test:id#first", &sketch, Point2::new(0.0, 0.0))
            .with_construction(true),
        point_entity("synthetic:test:id#second", &sketch, Point2::new(3.0, 4.0))
            .with_construction(true),
    ];
    let first = marker("first-marker", None);
    let second = marker("second-marker", None);
    let markers = HashMap::from([(first.id(), &first), (second.id(), &second)]);
    let loci = HashMap::from([
        (
            first.id().to_string(),
            vec![SketchLocus::Entity(entities[0].id().clone())],
        ),
        (
            second.id().to_string(),
            vec![SketchLocus::Entity(entities[1].id().clone())],
        ),
    ]);
    let loci = MarkerLoci::new(loci, &markers);
    let relation = FeatureInputRelationInstance {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::PointPointDistance,
        class_ref: "class".into(),
        feature_ref: "feature".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap(),
        operands: [&first, &second]
            .into_iter()
            .enumerate()
            .map(|(index, marker)| FeatureInputOperand {
                offset: cadmpeg_core::decode::u64_from_index(index),
                reference_ref: format!("reference-{index}"),
                kind: FeatureInputOperandKind::D6,
                entity_index: u16::try_from(index).expect("test index fits u16"),
                entity_ref: Some(marker.id().to_string()),
            })
            .collect(),
    };
    let parameter = super::distance_parameter(4.0);

    let definition = typed_relation_definition(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &relation,
        Some(&parameter),
        &sketch,
        &entities,
        &markers,
        &loci,
    )
    .unwrap()
    .expect("stored relation operands are authoritative");
    assert!(matches!(
        definition,
        SketchConstraintDefinitionInput::DistanceLoci { .. }
    ));
    assert!(relation_contradicts_geometry(
        Some(&parameter),
        &definition,
        &entities
    ));

    let mut exact_entities = entities.clone();
    exact_entities[0].native_ref = Some(first.id().to_string());
    exact_entities[1].native_ref = Some(second.id().to_string());
    assert!(matches!(
        typed_relation_definition(&cadmpeg_core::decode::test_support::service_decode_context(),
            &relation,
            Some(&parameter),
            &sketch,
            &exact_entities,
            &markers,
            &MarkerLoci::default(),
        ).unwrap(),
        Some(SketchConstraintDefinitionInput::DistanceLoci {
            first: SketchLocus::Entity(first),
            second: SketchLocus::Entity(second),
            ..
        }) if first == exact_entities[0].id().clone() && second == exact_entities[1].id().clone()
    ));
}
