// SPDX-License-Identifier: Apache-2.0
use crate::design::sketches::{
    SketchConstraintDefinition as Definition, SketchPatternDirection, SketchPatternDistance,
    SketchRectangularPattern,
};
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::SketchEntityId;

#[test]
fn constraint_parameter_iteration_preserves_empty_optional_and_direction_order() {
    let id = |key| ParameterId::mint(format!("test:model:parameter#{key}")).unwrap();
    let first_distance = id("first-distance");
    let first_count = id("first-count");
    let second_distance = id("second-distance");
    let second_count = id("second-count");
    let directions = [
        SketchPatternDirection {
            direction: cadmpeg_ir::units::UnitVector2::new([1.0, 0.0]).unwrap(),
            spacing: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
            distance: Some(SketchPatternDistance::Spacing {
                parameter: first_distance.clone(),
            }),
            count_parameter: Some(first_count.clone()),
        },
        SketchPatternDirection {
            direction: cadmpeg_ir::units::UnitVector2::new([0.0, 1.0]).unwrap(),
            spacing: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
            distance: Some(SketchPatternDistance::Span {
                parameter: second_distance.clone(),
            }),
            count_parameter: Some(second_count.clone()),
        },
    ];
    let pattern = SketchRectangularPattern {
        directions,
        rows: vec![vec![vec![SketchEntityId::mint(
            "test:model:sketch-entity#seed",
        )
        .unwrap()]]],
    };
    let definition = Definition::RectangularPattern { pattern };
    assert_eq!(
        super::super::constraint_parameters(&definition).collect::<Vec<_>>(),
        [
            &first_distance,
            &first_count,
            &second_distance,
            &second_count
        ]
    );
    let offset = |parameter| Definition::Offset {
        pairs: Vec::new(),
        distance: cadmpeg_ir::scalar::Length::new(1.0).unwrap(),
        parameter,
    };
    let definition = offset(None);
    assert_eq!(super::super::constraint_parameters(&definition).count(), 0);
}
