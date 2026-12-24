use super::super::relation_contradicts_geometry;
use super::{circle_entity, dimension_parameter, unmarked_definition};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::relation_scalars::RelationScalars;
use crate::records::{
    FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationFamily,
    FeatureInputRelationInstance,
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

/// The parameter of the diameter `5` that the native record `driver` drives.
fn driver_diameter_parameter() -> Parameter {
    Parameter {
        native_ref: Some("driver".into()),
        ..diameter_parameter("<MOD-DIAM>5", 5.0)
    }
}

fn diameter_parameter(expression: &str, diameter: f64) -> Parameter {
    Parameter {
        display: Some(DimensionDisplay::Diameter),
        ..dimension_parameter(
            expression,
            ParameterValue::Length(Length::new(diameter).unwrap()),
        )
    }
}

/// A diameter relation whose one operand has the tag `tag`.
fn circle_diameter_relation(
    scalar_refs: Vec<String>,
    driver: Option<String>,
    display: Option<String>,
    tag: u16,
    entity_index: u16,
) -> FeatureInputRelationInstance {
    FeatureInputRelationInstance {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::CircleDiameter,
        class_ref: "class".into(),
        feature_ref: "feature".into(),
        scalars: RelationScalars::from_refs(scalar_refs, driver, display).unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 0,
            reference_ref: "reference".into(),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::try_from(tag).unwrap()),
            entity_index,
            entity_ref: None,
        }],
    }
}

#[test]
fn repeated_circle_dimension_binds_generated_circles_by_parameter_identity() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let circle = |id: &str, center: Point2| {
        circle_entity(id, &sketch, center, 2.5).with_geometry_ref(Some("driver".into()))
    };
    let entities = vec![
        circle("synthetic:test:id#first", Point2::new(-12.0, -12.0)),
        circle("synthetic:test:id#second", Point2::new(12.0, -12.0)),
    ];
    let relation = circle_diameter_relation(
        vec!["display".into(), "driver".into()],
        Some("driver".into()),
        Some("display".into()),
        0x8129,
        1,
    );
    let parameter = driver_diameter_parameter();

    assert!(matches!(
        unmarked_definition(&relation, &parameter, &sketch, &entities),
        Some(crate::design_read::relations::SketchConstraintDefinitionInput::RepeatedDiameter {
            entities: repeated,
            parameter: parameter_id,
        }) if repeated == vec![SketchEntityId::mint("synthetic:test:id#first").unwrap(), SketchEntityId::mint("synthetic:test:id#second").unwrap()]
            && parameter_id == parameter.id
    ));
}

#[test]
fn repeated_circle_dimension_binds_reference_display_run_by_radius() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let circle = |id: &str, radius| {
        circle_entity(id, &sketch, Point2::new(0.0, 0.0), radius)
            .with_geometry_ref(Some(format!("geometry-{id}")))
    };
    let entities = vec![
        circle("synthetic:test:id#first", 2.0),
        circle("synthetic:test:id#second", 2.0),
        circle("synthetic:test:id#third", 2.0),
    ];
    let relation = circle_diameter_relation(
        vec!["scalar-0".into(), "scalar-1".into(), "scalar-2".into()],
        None,
        None,
        0x8207,
        0,
    );
    let mut parameter = diameter_parameter("<MOD-DIAM>4", 4.0);
    parameter.properties.insert(
        cadmpeg_core::nonblank_literal!("sldprt_relation_parameter_role"),
        "reference".into(),
    );
    parameter.properties.insert(
        cadmpeg_core::nonblank_literal!("sldprt_relation_id"),
        relation.id.clone(),
    );

    assert_eq!(
        unmarked_definition(&relation, &parameter, &sketch, &entities),
        Some(SketchConstraintDefinitionInput::RepeatedDiameter {
            entities: entities.iter().map(|entity| entity.id().clone()).collect(),
            parameter: parameter.id,
        })
    );
}
#[test]
fn repeated_circle_dimension_is_contradicted_when_any_radius_differs() {
    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let entity = |id: &str, radius| {
        circle_entity(id, &sketch, Point2::new(0.0, 0.0), radius)
            .with_geometry_ref(Some("driver".into()))
    };
    let entities = vec![
        entity("synthetic:test:id#first", 2.5),
        entity("synthetic:test:id#second", 2.5),
    ];
    let parameter = driver_diameter_parameter();
    let definition =
        crate::design_read::relations::SketchConstraintDefinitionInput::RepeatedDiameter {
            entities: entities.iter().map(|entity| entity.id().clone()).collect(),
            parameter: parameter.id.clone(),
        };
    assert!(!relation_contradicts_geometry(
        Some(&parameter),
        &definition,
        &entities,
    ));

    let mut mismatched = entities;
    mismatched[1].geometry = SketchGeometry::try_from(SketchGeometryDefinition::Circle {
        center: Point2::new(0.0, 0.0),
        radius: Length::new(2.0).unwrap(),
    })
    .unwrap();
    assert!(relation_contradicts_geometry(
        Some(&parameter),
        &definition,
        &mismatched,
    ));
}
