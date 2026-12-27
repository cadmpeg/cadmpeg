//! Tests for the `relation_loci` module.

use super::{relation_contradicts_geometry, typed_relation_definition, MarkerLoci};
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance, SketchInputEntity,
    SketchInputKind,
};
use crate::test_support::design::{line_entity, point_entity};
use crate::test_support::sketch_records::unstated_marker;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashMap};
mod relation_geometry;

fn marker(
    id: &str,
    ordinal: u32,
    offset: u64,
    kind: SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> SketchInputEntity {
    unstated_marker(id, "feature", ordinal, offset, kind, coordinates_m)
}

fn dynamic_relation(
    family: FeatureInputRelationFamily,
    indices: [u16; 2],
) -> FeatureInputRelationInstance {
    FeatureInputRelationInstance {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family,
        class_ref: "class".into(),
        feature_ref: "feature".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap(),
        operands: indices
            .into_iter()
            .enumerate()
            .map(|(index, entity_index)| FeatureInputOperand {
                offset: cadmpeg_core::decode::u64_from_index(index),
                reference_ref: format!("reference-{index}"),
                kind: FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x812a).unwrap()),
                entity_index,
                entity_ref: None,
            })
            .collect(),
    }
}

fn dimension_parameter(expression: impl Into<String>, value: ParameterValue) -> Parameter {
    Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: None,
        ordinal: 0,
        name: "D1".into(),
        expression: expression.into(),
        display: None,
        value: Some(value),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    }
}

fn length_parameter(value: f64) -> Parameter {
    dimension_parameter(
        value.to_string(),
        ParameterValue::Length(Length::new(value).unwrap()),
    )
}

#[track_caller]
fn marked_definition(
    relation: &FeatureInputRelationInstance,
    parameter: &Parameter,
    sketch: &SketchId,
    entities: &[SketchEntity],
    markers: &[SketchInputEntity],
    loci_by_marker: &HashMap<String, Vec<SketchLocus>>,
) -> Option<SketchConstraintDefinitionInput> {
    let markers_by_id = markers.iter().map(|marker| (marker.id(), marker)).collect();
    typed_relation_definition(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        relation,
        Some(parameter),
        sketch,
        entities,
        &markers_by_id,
        &MarkerLoci::new(loci_by_marker.clone(), &markers_by_id),
    )
    .unwrap()
}

#[track_caller]
fn unmarked_definition(
    relation: &FeatureInputRelationInstance,
    parameter: &Parameter,
    sketch: &SketchId,
    entities: &[SketchEntity],
) -> Option<SketchConstraintDefinitionInput> {
    marked_definition(relation, parameter, sketch, entities, &[], &HashMap::new())
}

fn circle_entity(id: &str, sketch: &SketchId, center: Point2, radius: f64) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Circle {
            center,
            radius: Length::new(radius).unwrap(),
        })
        .unwrap(),
    )
}

#[test]
fn dynamic_point_distance_with_ambiguous_complete_roster_stays_native() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let point = |id: &str, position| point_entity(id, &sketch, position);
    let entities = vec![
        point("synthetic:test:id#origin", Point2::new(0.0, 0.0)),
        point("synthetic:test:id#horizontal", Point2::new(10.0, 0.0)),
        point("synthetic:test:id#vertical", Point2::new(0.0, 10.0)),
    ];
    let relation = dynamic_relation(FeatureInputRelationFamily::PointPointDistance, [7, 9]);

    assert_eq!(
        unmarked_definition(&relation, &length_parameter(10.0), &sketch, &entities),
        None
    );
}

#[test]
fn a_point_distance_allows_the_rounding_of_both_sketch_points() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let entities = [
        point_entity("synthetic:test:id#first", &sketch, Point2::new(0.0, 0.0)),
        point_entity(
            "synthetic:test:id#second",
            &sketch,
            Point2::new(3.000_000_012, 0.0),
        ),
    ];
    let relation = dynamic_relation(FeatureInputRelationFamily::PointPointDistance, [0, 1]);

    assert!(matches!(
        unmarked_definition(&relation, &length_parameter(3.0), &sketch, &entities),
        Some(SketchConstraintDefinitionInput::DistanceLoci { .. })
    ));
}

#[test]
fn a_corner_on_the_border_of_two_grid_cells_is_one_point() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let entities = [
        line_entity(
            "synthetic:test:id#left-of-border",
            &sketch,
            Point2::new(0.499_99e-8, 0.0),
            Point2::new(3.0, 4.0),
        ),
        line_entity(
            "synthetic:test:id#right-of-border",
            &sketch,
            Point2::new(0.500_01e-8, 0.0),
            Point2::new(-1.0, -2.0),
        ),
        point_entity("synthetic:test:id#far", &sketch, Point2::new(10.0, 0.0)),
    ];
    let relation = dynamic_relation(FeatureInputRelationFamily::PointPointDistance, [0, 1]);

    assert!(matches!(
        unmarked_definition(&relation, &length_parameter(10.0), &sketch, &entities),
        Some(SketchConstraintDefinitionInput::DistanceLoci { .. })
    ));
}

#[test]
fn dynamic_line_distance_does_not_bypass_explicit_operands() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let first = line_entity(
        "synthetic:test:id#first-line",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
    );
    let second = line_entity(
        "synthetic:test:id#second-line",
        &sketch,
        Point2::new(0.0, 2.000_000_01),
        Point2::new(10.0, 2.000_000_01),
    );
    let mut relation = dynamic_relation(FeatureInputRelationFamily::LineLineDistance, [1, 11]);
    relation.operands[0].entity_ref = Some("explicit-line".into());

    assert_eq!(
        unmarked_definition(
            &relation,
            &length_parameter(2.0),
            &sketch,
            &[first.clone(), second.clone()]
        ),
        None
    );

    let known_marker = marker("known-marker", 0, 10, SketchInputKind::LineOrCircle, None);
    let loci_by_marker = HashMap::from([(
        known_marker.id().to_string(),
        vec![SketchLocus::Entity(first.id().clone())],
    )]);
    relation.operands[0].entity_ref = Some(known_marker.id().to_string());
    assert!(matches!(
        marked_definition(&relation, &length_parameter(2.0), &sketch, &[first, second], std::slice::from_ref(&known_marker), &loci_by_marker),
        Some(SketchConstraintDefinitionInput::Distance { entities, .. })
            if entities == vec![mint::<SketchEntityId>("synthetic:test:id#first-line"), mint::<SketchEntityId>("synthetic:test:id#second-line")]
    ));
}

mod dynamic_angles;
mod physical_loci;
mod repeated_circle_dimensions;

#[test]
fn authoritative_line_distance_requires_defined_parallel_supports() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let markers = [
        marker("first-marker", 0, 0, SketchInputKind::LineOrCircle, None),
        marker("second-marker", 1, 1, SketchInputKind::LineOrCircle, None),
    ];
    let mut relation = dynamic_relation(FeatureInputRelationFamily::LineLineDistance, [0, 1]);
    for (operand, marker) in relation.operands.iter_mut().zip(&markers) {
        operand.kind = FeatureInputOperandKind::E1;
        operand.entity_ref = Some(marker.id().to_owned());
    }
    let first = line_entity(
        "synthetic:test:id#first",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(10.0, 0.0),
    );
    for (second_end, expected, admitted) in [
        (Point2::new(10.0, 6.0), 5.0, false),
        (Point2::new(10.0, 5.0), 5.0, true),
        (Point2::new(10.0, 5.0), 6.0, true),
    ] {
        let second = line_entity(
            "synthetic:test:id#second",
            &sketch,
            Point2::new(0.0, 5.0),
            second_end,
        );
        let loci = HashMap::from([
            (
                markers[0].id().to_owned(),
                vec![SketchLocus::Entity(first.id().clone())],
            ),
            (
                markers[1].id().to_owned(),
                vec![SketchLocus::Entity(second.id().clone())],
            ),
        ]);
        let result = marked_definition(
            &relation,
            &length_parameter(expected),
            &sketch,
            &[first.clone(), second.clone()],
            &markers,
            &loci,
        );
        if admitted {
            assert!(
                matches!(result, Some(SketchConstraintDefinitionInput::Distance { entities, .. })
                if entities == vec![first.id().clone(), second.id().clone()])
            );
        } else {
            assert_eq!(result, None);
        }
    }
}

#[test]
fn an_angle_between_two_lines_holds_for_either_supplement() {
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let vertical = line_entity(
        "synthetic:test:id#vertical",
        &sketch,
        Point2::new(0.0, -1.0),
        Point2::new(0.0, 1.0),
    );
    let diagonal = line_entity(
        "synthetic:test:id#diagonal",
        &sketch,
        Point2::new(0.0, 0.0),
        Point2::new(-1.0, -1.0),
    );
    let entities = [vertical.clone(), diagonal.clone()];
    let mut parameter = length_parameter(1.0);
    let definition = SketchConstraintDefinitionInput::Angle {
        first: vertical.id().clone(),
        second: diagonal.id().clone(),
        parameter: parameter.id.clone(),
    };
    for (degrees, contradicted) in [(45.0_f64, false), (135.0, false), (30.0, true)] {
        parameter.value = Some(ParameterValue::Angle(
            Angle::new(degrees.to_radians()).unwrap(),
        ));
        assert_eq!(
            relation_contradicts_geometry(Some(&parameter), &definition, &entities),
            contradicted,
            "{degrees} degrees"
        );
    }
}
