// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::decode::WorkBudget;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::sketches::{
    SketchConstraint, SketchConstraintDefinitionInput, SketchConstraintId, SketchEntity,
    SketchEntityUse, SketchGeometry, SketchGeometryDefinition, SketchId, SketchLocus,
};

fn build_profiles(
    entities: &[SketchEntity],
    constraints: &[SketchConstraint],
) -> Vec<Vec<SketchEntityUse>> {
    super::build_profiles(
        entities,
        constraints,
        &WorkBudget::new(super::MAX_PROFILE_ENDPOINT_CANDIDATES),
    )
    .expect("profile matching within the sketch limit")
}

fn entity(id: &str, geometry: SketchGeometry) -> SketchEntity {
    SketchEntity::new(
        cadmpeg_ir::sketches::SketchEntityId::mint(id).unwrap(),
        SketchId::mint("test:test:sketch#curved").unwrap(),
        geometry,
    )
}

#[test]
fn unconstrained_curves_keep_separate_profiles() {
    let entities = [
        entity(
            "test:test:entity#line",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(-1.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#arc",
            SketchGeometry::try_from(SketchGeometryDefinition::Arc {
                center: Point2::new(0.0, 0.0),
                radius: Length::new(1.0).unwrap(),
                start_angle: cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
                end_angle: cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).unwrap(),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#line-after-arc",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 1.0),
                end: Point2::new(1.0, 1.0),
            })
            .unwrap(),
        ),
    ];
    let profiles = build_profiles(&entities, &[]);
    assert_eq!(profiles.len(), 3);
    assert!(profiles.iter().all(|profile| profile.len() == 1));
}

#[test]
fn disconnected_profile_seeds_follow_persisted_entity_order() {
    let entities = (1..=11)
        .map(|ordinal| {
            entity(
                &format!("test:test:entity#{ordinal}"),
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(f64::from(ordinal) * 10.0, 0.0),
                    end: Point2::new(f64::from(ordinal) * 10.0 + 1.0, 0.0),
                })
                .unwrap(),
            )
        })
        .collect::<Vec<_>>();

    let profiles = build_profiles(&entities, &[]);

    assert_eq!(profiles.len(), entities.len());
    assert!(profiles
        .iter()
        .zip(&entities)
        .all(|(profile, entity)| profile[0].entity == entity.id().clone()));
}

#[test]
fn disconnected_profile_seeds_skip_construction_in_persisted_order() {
    let mut construction = entity(
        "test:test:entity#1",
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(-1.0, 0.0),
            end: Point2::new(1.0, 0.0),
        })
        .unwrap(),
    );
    construction.construction = true;
    let entities = vec![
        construction,
        entity(
            "test:test:entity#2",
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(0.0, 0.0),
                radius: Length::new(2.0).unwrap(),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#3",
            SketchGeometry::try_from(SketchGeometryDefinition::Circle {
                center: Point2::new(10.0, 0.0),
                radius: Length::new(2.0).unwrap(),
            })
            .unwrap(),
        ),
    ];

    let profiles = build_profiles(&entities, &[]);

    assert_eq!(
        profiles
            .iter()
            .map(|profile| profile[0].entity.clone())
            .collect::<Vec<_>>(),
        vec![entities[1].id().clone(), entities[2].id().clone()]
    );
}

#[test]
fn coincident_constraint_connects_numerically_separate_endpoints() {
    let entities = [
        entity(
            "test:test:entity#1",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#2",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(2.0, 0.0),
                end: Point2::new(3.0, 0.0),
            })
            .unwrap(),
        ),
    ];
    let constraint = SketchConstraint {
        id: SketchConstraintId::mint("test:test:constraint#1").unwrap(),
        sketch: entities[0].sketch.clone(),
        definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
            SketchConstraintDefinitionInput::CoincidentLoci {
                loci: vec![
                    SketchLocus::End(entities[0].id().clone()),
                    SketchLocus::Start(entities[1].id().clone()),
                ],
            },
        )
        .unwrap(),
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: None,
    };

    let profiles = build_profiles(&entities, &[constraint]);

    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0].len(), 2);
}

#[test]
fn explicit_endpoint_relations_precede_nearby_geometry() {
    let entities = [
        entity(
            "test:test:entity#anchor",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(-1.0, 0.0),
                end: Point2::new(0.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#nearby",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(32.0 * f64::EPSILON, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#constrained",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(2.0, 0.0),
                end: Point2::new(3.0, 0.0),
            })
            .unwrap(),
        ),
    ];
    let constraint = SketchConstraint {
        id: SketchConstraintId::mint("test:test:constraint#explicit-precedence").unwrap(),
        sketch: entities[0].sketch.clone(),
        definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
            SketchConstraintDefinitionInput::CoincidentLoci {
                loci: vec![
                    SketchLocus::End(entities[0].id().clone()),
                    SketchLocus::Start(entities[2].id().clone()),
                ],
            },
        )
        .unwrap(),
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: None,
    };

    let profiles = build_profiles(&entities, &[constraint]);

    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].len(), 2);
    assert_eq!(profiles[0][0].entity, entities[0].id().clone());
    assert_eq!(profiles[0][1].entity, entities[2].id().clone());
    assert_eq!(
        profiles[1],
        vec![SketchEntityUse {
            entity: entities[1].id().clone(),
            reversed: false,
        }]
    );
}

#[test]
fn unconstrained_equal_and_nearby_endpoints_do_not_join() {
    let entities = |gap| {
        [
            entity(
                "test:test:entity#anchor",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                })
                .unwrap(),
            ),
            entity(
                "test:test:entity#continuation",
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(1.0 + gap, 0.0),
                    end: Point2::new(2.0, 0.0),
                })
                .unwrap(),
            ),
        ]
    };

    for gap in [0.0, 32.0 * f64::EPSILON, 128.0 * f64::EPSILON] {
        let profiles = build_profiles(&entities(gap), &[]);
        assert_eq!(profiles.len(), 2);
        assert!(profiles.iter().all(|profile| profile.len() == 1));
    }
}

#[test]
fn multiple_explicit_coincident_continuations_remain_separate_seeds() {
    let entities = [
        entity(
            "test:test:entity#anchor",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(-1.0, 0.0),
                end: Point2::new(0.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#first-continuation",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(1.0, 0.0),
            })
            .unwrap(),
        ),
        entity(
            "test:test:entity#second-continuation",
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: Point2::new(0.0, 0.0),
                end: Point2::new(0.0, 1.0),
            })
            .unwrap(),
        ),
    ];
    let constraint = SketchConstraint {
        id: SketchConstraintId::mint("test:test:constraint#ambiguous-explicit").unwrap(),
        sketch: entities[0].sketch.clone(),
        definition: cadmpeg_ir::sketches::SketchConstraintDefinition::try_from(
            SketchConstraintDefinitionInput::CoincidentLoci {
                loci: vec![
                    SketchLocus::End(entities[0].id().clone()),
                    SketchLocus::Start(entities[1].id().clone()),
                    SketchLocus::Start(entities[2].id().clone()),
                ],
            },
        )
        .unwrap(),
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: None,
    };

    let profiles = build_profiles(&entities, &[constraint]);

    assert_eq!(profiles.len(), 3);
    assert!(profiles.iter().all(|profile| profile.len() == 1));
}

#[test]
fn ambiguous_profile_junctions_remain_separate() {
    let entities = (0..3)
        .map(|ordinal| {
            entity(
                &format!("test:test:entity#{}", ordinal + 1),
                SketchGeometry::try_from(SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(f64::from(ordinal) + 1.0, 1.0),
                })
                .unwrap(),
            )
        })
        .collect::<Vec<_>>();

    let profiles = build_profiles(&entities, &[]);

    assert_eq!(profiles.len(), 3);
    assert!(profiles.iter().all(|profile| profile.len() == 1));
}

fn line(id: &str, start: Point2, end: Point2) -> SketchEntity {
    entity(
        id,
        SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
    )
}

fn coincidence(entities: &[SketchEntity], index: usize, start: bool) -> SketchConstraint {
    SketchConstraint {
        id: SketchConstraintId::mint(format!("test:test:constraint#{index}")).unwrap(),
        sketch: entities[0].sketch.clone(),
        definition: SketchConstraintDefinitionInput::CoincidentLoci {
            loci: vec![
                SketchLocus::End(entities[index].id().clone()),
                if start {
                    SketchLocus::Start(entities[index + 1].id().clone())
                } else {
                    SketchLocus::End(entities[index + 1].id().clone())
                },
            ],
        }
        .try_into()
        .unwrap(),
        name: None,
        driving: None,
        active: None,
        virtual_space: None,
        visible: None,
        orientation: None,
        label_distance: None,
        label_position: None,
        metadata: None,
        native_ref: None,
    }
}

#[test]
fn explicit_endpoint_chain_reverses_the_matching_end() {
    let entities = [
        line(
            "test:test:entity#a",
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        ),
        line(
            "test:test:entity#b",
            Point2::new(2.0, 0.0),
            Point2::new(1.0, 0.0),
        ),
    ];
    let profiles = build_profiles(&entities, &[coincidence(&entities, 0, false)]);
    assert_eq!(profiles.len(), 1);
    assert!(!profiles[0][0].reversed);
    assert!(profiles[0][1].reversed);
}

#[test]
fn inactive_endpoint_constraint_does_not_join() {
    let entities = [
        line(
            "test:test:entity#a",
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
        ),
        line(
            "test:test:entity#b",
            Point2::new(1.0, 0.0),
            Point2::new(2.0, 0.0),
        ),
    ];
    let mut constraint = coincidence(&entities, 0, true);
    constraint.active = Some(false);
    assert_eq!(build_profiles(&entities, &[constraint]).len(), 2);
}

#[test]
fn coincident_coordinate_population_does_not_require_pairwise_matching() {
    let entities = (0..1024)
        .map(|ordinal| {
            line(
                &format!("test:test:entity#{ordinal}"),
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
            )
        })
        .collect::<Vec<_>>();
    let profiles = super::build_profiles(&entities, &[], &WorkBudget::new(0)).unwrap();
    assert_eq!(profiles.len(), entities.len());
}

#[test]
fn profile_chaining_stops_when_the_work_limit_is_spent() {
    let entities = (0..4)
        .map(|ordinal| {
            line(
                &format!("test:test:entity#{ordinal}"),
                Point2::new(f64::from(ordinal), 0.0),
                Point2::new(f64::from(ordinal) + 1.0, 0.0),
            )
        })
        .collect::<Vec<_>>();
    let constraints = (0..3)
        .map(|index| coincidence(&entities, index, true))
        .collect::<Vec<_>>();
    assert!(super::build_profiles(&entities, &constraints, &WorkBudget::new(2)).is_none());
    assert_eq!(build_profiles(&entities, &constraints).len(), 1);
}
