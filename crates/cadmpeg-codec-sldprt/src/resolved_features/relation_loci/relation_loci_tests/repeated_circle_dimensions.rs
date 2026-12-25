use super::super::relation_contradicts_geometry;
use super::{circle_entity, dimension_parameter};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{SketchGeometry, SketchGeometryDefinition};
use cadmpeg_ir::design::ids::SketchId;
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
