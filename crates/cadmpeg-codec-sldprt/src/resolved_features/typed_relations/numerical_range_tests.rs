// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_test_support::ids::mint;

fn entity(name: &str, definition: SketchGeometryDefinition) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(format!("f3d:test:entity#{name}")).unwrap(),
        mint::<SketchId>("f3d:test:sketch#1"),
        SketchGeometry::try_from(definition).unwrap(),
    )
}
#[test]
fn numerical_0922_finite_line_midpoint() {
    let e = entity(
        "line",
        SketchGeometryDefinition::Line {
            start: Point2::new(1e308, 0.),
            end: Point2::new(1e308, 2.),
        },
    );
    let point = entity(
        "point",
        SketchGeometryDefinition::Point {
            position: Point2::new(1e308, 1.),
        },
    );
    let definition = SketchConstraintDefinitionInput::Midpoint {
        point: SketchLocus::Entity(point.id().clone()),
        entity: e.id().clone(),
    };
    let (_, relation) = definition.stated();
    let entities = [e.clone(), point];
    let residual = measure::residual(
        &relation,
        None,
        |id| find_profile_entity(&entities, id),
        &MarkerRounding { reach: 1. },
    );
    assert_eq!(residual.map(Residual::off), Some(0.));
}
