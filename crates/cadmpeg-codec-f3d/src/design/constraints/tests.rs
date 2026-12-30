// SPDX-License-Identifier: Apache-2.0

use super::{
    exact_circular_pattern, exact_rectangular_pattern, exact_text_relation, fixed_point_losses,
    project_sketch_constraints, scalar_close, spatial_fixed_point_constraints,
    translated_sketch_geometry_matches, RectangularPatternDistanceForm,
};
use crate::design::sketches::{SketchConstraintDefinition, SketchGeometry};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::references::DesignClassTag;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use cadmpeg_f3d_native::records::{
    parameters::DesignParameter,
    sketch_relations::{
        SketchPatternDefinition, SketchRelation, SketchRelationMember, SketchRelationReturnMember,
    },
};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::pcurve::PcurveNurbs;
use cadmpeg_ir::math::Point2;

mod carrier_symmetry;

fn weighted_segment(poles: [Point2; 2]) -> SketchGeometry {
    SketchGeometry::Curve(PlanarCurve::Nurbs(
        PcurveNurbs::from_lanes(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            poles.to_vec(),
            Some(vec![1.0, 2.0]),
            false,
        )
        .unwrap(),
    ))
}

#[test]
fn translated_nurbs_match_borrowed_rational_poles() {
    let source = weighted_segment([Point2::new(1.0, 0.0), Point2::new(2.0, 0.0)]);
    let shifted = weighted_segment([Point2::new(4.0, 5.0), Point2::new(5.0, 5.0)]);
    assert!(translated_sketch_geometry_matches(
        &source,
        &shifted,
        Point2::new(3.0, 5.0),
        0.0,
    ));
}

#[test]
fn rotated_nurbs_match_borrowed_rational_poles() {
    let source = weighted_segment([Point2::new(1.0, 0.0), Point2::new(2.0, 0.0)]);
    let rotated = weighted_segment([Point2::new(0.0, 1.0), Point2::new(0.0, 2.0)]);
    assert!(super::rotated_sketch_geometry_matches(
        &source,
        &rotated,
        Point2::new(0.0, 0.0),
        std::f64::consts::FRAC_PI_2,
        0.0,
    ));
}

#[test]
fn rectangular_pattern_instances_require_exact_translated_geometry() {
    let source = SketchGeometry::line(Point2::new(1.0, 2.0), Point2::new(4.0, 6.0)).unwrap();
    let translated = SketchGeometry::line(Point2::new(11.0, -1.0), Point2::new(14.0, 3.0)).unwrap();
    assert!(translated_sketch_geometry_matches(
        &source,
        &translated,
        Point2::new(10.0, -3.0),
        0.0,
    ));
    let reversed = SketchGeometry::line(Point2::new(14.0, 3.0), Point2::new(11.0, -1.0)).unwrap();
    assert!(!translated_sketch_geometry_matches(
        &source,
        &reversed,
        Point2::new(10.0, -3.0),
        0.0,
    ));
    let resized = SketchGeometry::circle(
        Point2::new(12.0, 0.0),
        cadmpeg_ir::scalar::Length::new(3.1).unwrap(),
    )
    .unwrap();
    assert!(!translated_sketch_geometry_matches(
        &SketchGeometry::circle(
            Point2::new(2.0, 3.0),
            cadmpeg_ir::scalar::Length::new(3.0).unwrap()
        )
        .unwrap(),
        &resized,
        Point2::new(10.0, -3.0),
        0.0,
    ));
}

#[test]
fn a_translated_arc_matches_at_angles_a_whole_turn_apart() {
    let arc = |u: f64, turn: f64| {
        SketchGeometry::arc(
            Point2::new(u, 0.0),
            cadmpeg_ir::scalar::Length::new(2.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(turn).unwrap(),
            cadmpeg_ir::scalar::Angle::new(turn + 1.0).unwrap(),
        )
        .unwrap()
    };
    let matches = |result: &SketchGeometry| {
        translated_sketch_geometry_matches(&arc(0.0, 0.0), result, Point2::new(10.0, 0.0), 0.0)
    };
    assert!(matches(&arc(10.0, std::f64::consts::TAU)));
    assert!(matches(&arc(10.0, -std::f64::consts::TAU)));
    assert!(!matches(&arc(10.0, std::f64::consts::PI)));
}

fn point_entity(id: &str, u: f64) -> crate::design::sketches::SketchEntity {
    crate::design::sketches::SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        SketchGeometry::point(Point2::new(u, 4.0)).unwrap(),
    )
}

fn rectangular_point_relation(
    evaluated_count: u32,
    evaluated_distance: f64,
    distance_form: RectangularPatternDistanceForm,
) -> SketchRelation {
    rectangular_point_relation_with_direction_slots(
        evaluated_count,
        evaluated_distance,
        distance_form,
        0,
    )
}

fn rectangular_point_relation_with_direction_slots(
    evaluated_count: u32,
    evaluated_distance: f64,
    distance_form: RectangularPatternDistanceForm,
    rectangular_counted_reference_count: u32,
) -> SketchRelation {
    let mut auxiliary_references = (0..rectangular_counted_reference_count)
        .map(|index| 100 + index)
        .collect::<Vec<_>>();
    let uses_extent = u8::from(matches!(
        distance_form,
        RectangularPatternDistanceForm::SeedToFinalSpan
    ));
    auxiliary_references.extend([20, 21, 22, 23]);
    let members = (1..=evaluated_count).collect::<Vec<_>>();
    SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:native:sketch-relation#rectangular".into(),
        record_index: 10,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 0,
        state_offset: 0,
        owner_reference: 1,
        owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
            auxiliary_references
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        rectangular_counted_reference_count: Some(rectangular_counted_reference_count),
        members: (members
            .clone()
            .into_iter()
            .map(SketchRelationMember::from_index)
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 0,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x2000_0000,
            Some(
                cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition::Rectangular {
                    directions: [
                        cadmpeg_f3d_native::records::sketch_relations::SketchPatternDirection {
                            count_parameter: Some(20),
                            distance_parameter: Some(21),
                            evaluated_count:
                                cadmpeg_f3d_native::records::sketch_relations::SketchPatternCount::try_from(
                                    evaluated_count,
                                )
                                .unwrap(),
                            direction: [1.0, 0.0, 0.0].try_into().unwrap(),
                            evaluated_distance: cadmpeg_ir::scalar::FiniteReal::new(
                                evaluated_distance,
                            )
                            .unwrap(),
                        },
                        cadmpeg_f3d_native::records::sketch_relations::SketchPatternDirection {
                            count_parameter: Some(22),
                            distance_parameter: Some(23),
                            evaluated_count:
                                cadmpeg_f3d_native::records::sketch_relations::SketchPatternCount::try_from(1)
                                    .unwrap(),
                            direction: [0.0, 1.0, 0.0].try_into().unwrap(),
                            evaluated_distance: cadmpeg_ir::scalar::FiniteReal::ZERO,
                        },
                    ],
                },
            ),
        )
        .expect("valid relation definition"),
        entity_genesis: None,
        return_members: (members
            .iter()
            .copied()
            .map(SketchRelationReturnMember::from_index)
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        raw_bytes: crate::test_support::sketch_relations::rectangular_pattern_record(
            evaluated_count,
            evaluated_distance,
            [uses_extent, 0, 0],
            rectangular_counted_reference_count,
        ),
    })
    .unwrap()
}

fn rectangular_parameter(record_index: u32, value: f64) -> DesignParameter {
    cadmpeg_f3d_native::records::parameters::DesignParameter::try_from(
        cadmpeg_f3d_native::records::parameters::DesignParameterDraft {
            id: format!("native:design-parameter#{record_index}"),
            byte_offset: 0,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("373".to_owned())
                .unwrap(),
            record_index,
            source_ordinal: 0,
            source: cadmpeg_f3d_native::records::parameters::DesignParameterSource::new(
                "R-Pattern1-distance".into(),
                Some(record_index),
                Some(cadmpeg_f3d_native::records::identity::Located {
                    value: cadmpeg_f3d_native::records::parameters::DesignParameterDiscriminator::Code6,
                    offset: 22,
                }),
            )
            .unwrap(),
            expression: value.to_string(),
            expression_offset: 40,
            source_kind_offset: 60,

            unit: Some(cadmpeg_f3d_native::records::identity::RecordedValue {
                value: "mm".into(),
                offset: 70,
            }),
            name: format!("d{record_index}"),
            name_offset: 80,
            evaluated_value: value,
            evaluated_value_offset: 90,
        },
    )
    .unwrap()
}

fn rectangular_parameters(count: u32, distance: f64) -> [DesignParameter; 4] {
    [
        rectangular_parameter(20, f64::from(count)),
        rectangular_parameter(21, distance),
        rectangular_parameter(22, 1.0),
        rectangular_parameter(23, 0.0),
    ]
}

fn grid_point_entity(id: &str, u: f64, v: f64) -> crate::design::sketches::SketchEntity {
    crate::design::sketches::SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        SketchGeometry::point(Point2::new(u, v)).unwrap(),
    )
}

fn rectangular_grid_relation(counts: [u32; 2], distances: [f64; 2]) -> SketchRelation {
    suppressed_grid_relation(counts, distances, &[])
}

/// A [`rectangular_grid_relation`] that stores the suppressed instance
/// ordinals `suppressed` and one member for each other instance.
fn suppressed_grid_relation(
    counts: [u32; 2],
    distances: [f64; 2],
    suppressed: &[u32],
) -> SketchRelation {
    let direction = |count: u32, count_parameter, distance: f64, distance_parameter, axis| {
        cadmpeg_f3d_native::records::sketch_relations::SketchPatternDirection {
            count_parameter: Some(count_parameter),
            distance_parameter: Some(distance_parameter),
            evaluated_count:
                cadmpeg_f3d_native::records::sketch_relations::SketchPatternCount::try_from(count)
                    .unwrap(),
            direction: axis,
            evaluated_distance: cadmpeg_ir::scalar::FiniteReal::new(distance).unwrap(),
        }
    };
    let members = (0..counts[0] * counts[1])
        .filter(|ordinal| !suppressed.contains(ordinal))
        .map(|ordinal| ordinal + 1)
        .collect::<Vec<_>>();
    SketchRelation::try_new(
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
            id: "f3d:native:sketch-relation#rectangular".into(),
            record_index: 10,
            class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from(
                "300".to_owned(),
            )
            .unwrap(),
            byte_offset: 0,
            state_offset: 0,
            owner_reference: 1,
            owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
            auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
                [20, 21, 22, 23]
                    .into_iter()
                    .map(|value| cadmpeg_f3d_native::records::identity::Located {
                        value,
                        offset: 0,
                    })
                    .collect(),
            ),
            rectangular_counted_reference_count: Some(0),
            members: (members
                .iter()
                .copied()
                .map(SketchRelationMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution"),
            owner_reference_offset: 0,
            definition:
                cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
                    0x2000_0000,
                    Some(SketchPatternDefinition::Rectangular {
                        directions: [
                            direction(
                                counts[0],
                                20,
                                distances[0],
                                21,
                                [1.0, 0.0, 0.0].try_into().unwrap(),
                            ),
                            direction(
                                counts[1],
                                22,
                                distances[1],
                                23,
                                [0.0, 1.0, 0.0].try_into().unwrap(),
                            ),
                        ],
                    }),
                )
                .expect("valid relation definition"),
            entity_genesis: None,
            return_members: (members
                .iter()
                .copied()
                .map(SketchRelationReturnMember::from_index)
                .collect::<Vec<_>>())
            .try_into()
            .expect("uniform member resolution"),
            raw_bytes: crate::test_support::sketch_relations::suppressed_grid_pattern_record(
                counts,
                distances,
                [0, 0, 0],
                0,
                suppressed,
            ),
        },
    )
    .unwrap()
}

fn rectangular_grid_parameters(counts: [u32; 2], distances: [f64; 2]) -> [DesignParameter; 4] {
    [
        rectangular_parameter(20, f64::from(counts[0])),
        rectangular_parameter(21, distances[0]),
        rectangular_parameter(22, f64::from(counts[1])),
        rectangular_parameter(23, distances[1]),
    ]
}

#[test]
fn rectangular_pattern_rows_group_a_non_square_grid_by_direction_one_index() {
    let entity = |i: u32, j: u32| {
        grid_point_entity(
            &format!("generated:test:point#{i}-{j}"),
            2.0 + 15.0 * f64::from(i),
            4.0 + 10.0 * f64::from(j),
        )
    };
    let grid: Vec<Vec<_>> = (0..2)
        .map(|i| (0..3).map(|j| entity(i, j)).collect())
        .collect();
    let stored: Vec<_> = (0..6usize).map(|p| &grid[p % 2][p / 2]).collect();
    let relation = rectangular_grid_relation([2, 3], [1.5, 1.0]);
    let parameters = rectangular_grid_parameters([2, 3], [1.5, 1.0]);
    let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
        exact_rectangular_pattern(&relation, "native", &parameters, &stored, 0.0).unwrap()
    else {
        panic!("non-square rectangular grid did not resolve");
    };
    let rows = pattern.rows.clone();
    let expected = grid
        .iter()
        .map(|row| {
            row.iter()
                .map(|entity| vec![entity.id().clone()])
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    assert_eq!(rows, expected);

    let direction_two_first: Vec<_> = (0..6usize).map(|p| &grid[p / 3][p % 3]).collect();
    assert!(
        exact_rectangular_pattern(&relation, "native", &parameters, &direction_two_first, 0.0)
            .unwrap()
            .is_none()
    );
}

#[test]
fn rectangular_pattern_single_instance_direction_keeps_its_stored_distance() {
    let seed = grid_point_entity("generated:test:point#seed", 2.0, 4.0);
    let second = grid_point_entity("generated:test:point#second", 2.0, 14.0);
    let relation = rectangular_grid_relation([1, 2], [0.5, 1.0]);
    let parameters = rectangular_grid_parameters([1, 2], [0.5, 1.0]);
    let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
        exact_rectangular_pattern(&relation, "native", &parameters, &[&seed, &second], 0.0)
            .unwrap()
    else {
        panic!("single-instance direction did not resolve");
    };
    assert_eq!(pattern.directions[0].spacing.get(), 5.0);
    assert_eq!(pattern.directions[1].spacing.get(), 10.0);
    assert_eq!(pattern.rows.len(), 1);
    assert_eq!(pattern.rows[0].len(), 2);
}

#[test]
fn rectangular_pattern_projects_adjacent_spacing_and_parameter() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", 17.0);
    let third = point_entity("generated:test:point#third", 32.0);
    let relation =
        rectangular_point_relation(3, 1.5, RectangularPatternDistanceForm::AdjacentSpacing);
    let parameters = rectangular_parameters(3, 1.5);
    let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
        exact_rectangular_pattern(
            &relation,
            "native",
            &parameters,
            &[&seed, &second, &third],
            0.0,
        )
        .unwrap()
    else {
        panic!("rectangular pattern did not resolve");
    };
    let directions = &pattern.directions;
    assert_eq!(directions[0].spacing.get(), 15.0);
    assert_eq!(directions[1].spacing.get(), 0.0);
    assert!(matches!(
        directions[0].distance,
        Some(crate::design::sketches::SketchPatternDistance::Spacing { .. })
    ));
    assert!(directions[0].count_parameter.is_some());
    assert_eq!([pattern.rows.len(), pattern.rows[0].len()], [3, 1]);
}

#[test]
fn rectangular_pattern_projects_total_span_and_keeps_span_parameter() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", 17.0);
    let third = point_entity("generated:test:point#third", 32.0);
    let relation =
        rectangular_point_relation(3, 3.0, RectangularPatternDistanceForm::SeedToFinalSpan);
    let parameters = rectangular_parameters(3, 3.0);
    let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
        exact_rectangular_pattern(
            &relation,
            "native",
            &parameters,
            &[&seed, &second, &third],
            0.0,
        )
        .unwrap()
    else {
        panic!("total-span rectangular pattern did not resolve");
    };
    let directions = &pattern.directions;
    assert_eq!(directions[0].spacing.get(), 15.0);
    assert!(matches!(
        directions[0].distance,
        Some(crate::design::sketches::SketchPatternDistance::Span { .. })
    ));
    assert!(directions[0].count_parameter.is_some());
}

#[test]
fn rectangular_pattern_does_not_change_distance_form_to_match_geometry() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", 17.0);
    let third = point_entity("generated:test:point#third", 32.0);
    for (distance_form, distance) in [
        (RectangularPatternDistanceForm::AdjacentSpacing, 3.0),
        (RectangularPatternDistanceForm::SeedToFinalSpan, 1.5),
    ] {
        let relation = rectangular_point_relation(3, distance, distance_form);
        let parameters = rectangular_parameters(3, distance);
        assert_eq!(
            exact_rectangular_pattern(
                &relation,
                "native",
                &parameters,
                &[&seed, &second, &third],
                0.0,
            )
            .unwrap(),
            None
        );
    }
}

#[test]
fn rectangular_pattern_transfers_two_instances_in_both_distance_forms() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", 17.0);
    for distance_form in [
        RectangularPatternDistanceForm::AdjacentSpacing,
        RectangularPatternDistanceForm::SeedToFinalSpan,
    ] {
        let relation = rectangular_point_relation(2, 1.5, distance_form);
        let parameters = rectangular_parameters(2, 1.5);
        let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
            exact_rectangular_pattern(&relation, "native", &parameters, &[&seed, &second], 0.0)
                .unwrap()
        else {
            panic!("two-instance rectangular pattern did not resolve");
        };
        let directions = &pattern.directions;
        assert_eq!(directions[0].spacing.get(), 15.0);
        match distance_form {
            RectangularPatternDistanceForm::AdjacentSpacing => {
                assert!(matches!(
                    directions[0].distance,
                    Some(crate::design::sketches::SketchPatternDistance::Spacing { .. })
                ));
            }
            RectangularPatternDistanceForm::SeedToFinalSpan => {
                assert!(matches!(
                    directions[0].distance,
                    Some(crate::design::sketches::SketchPatternDistance::Span { .. })
                ));
            }
        }
    }
}

fn circular_entity(id: &str, geometry: SketchGeometry) -> crate::design::sketches::SketchEntity {
    crate::design::sketches::SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        SketchId::mint("generated:test:sketch#0").unwrap(),
        geometry,
    )
}

fn circular_center() -> crate::design::sketches::SketchEntity {
    circular_entity(
        "generated:test:point#center",
        SketchGeometry::point(Point2::new(2.0, -3.0)).unwrap(),
    )
}

fn orbit_circle(id: &str, angle: f64) -> crate::design::sketches::SketchEntity {
    circular_entity(
        id,
        SketchGeometry::circle(
            Point2::new(2.0 + 5.0 * angle.cos(), -3.0 + 5.0 * angle.sin()),
            cadmpeg_ir::scalar::Length::new(0.75).unwrap(),
        )
        .unwrap(),
    )
}

fn circular_relation(angle: f64) -> SketchRelation {
    suppressed_circular_relation(angle, 3, &[])
}

/// A circular pattern relation of `count` instances of one entity that stores
/// `angle` and the suppressed instance ordinals `suppressed`. Member 1 is the
/// center.
fn suppressed_circular_relation(angle: f64, count: u32, suppressed: &[u32]) -> SketchRelation {
    let last = count + 1 - u32::try_from(suppressed.len()).unwrap();
    SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:native:sketch-relation#circular".into(),
        record_index: 10,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("300".to_owned()).unwrap(),
        byte_offset: 0,
        state_offset: 0,
        owner_reference: 1,
        owner_entity_id: Some(cadmpeg_core::text::NonBlankString::new("0_1").unwrap()),
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
            vec![20, 21]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        rectangular_counted_reference_count: None,
        members: ((1..=last)
            .map(SketchRelationMember::from_index)
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 0,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x1000_0000,
            Some(
                cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition::Circular {
                    angle_parameter: Some(20),
                    count_parameter: Some(21),
                    evaluated_angle: cadmpeg_ir::scalar::FiniteReal::new(angle).unwrap(),
                    evaluated_count:
                        cadmpeg_f3d_native::records::sketch_relations::SketchPatternCount::try_from(count)
                            .unwrap(),
                },
            ),
        )
        .expect("valid relation definition"),
        entity_genesis: None,
        return_members: ((2..=last)
            .chain([1])
            .map(SketchRelationReturnMember::from_index)
            .collect::<Vec<_>>())
        .try_into()
        .expect("uniform member resolution"),
        raw_bytes: crate::test_support::sketch_relations::circular_pattern_record(
            angle, count, suppressed,
        ),
    })
    .unwrap()
}

#[test]
fn circular_pattern_resolves_full_and_partial_instance_distributions() {
    let center = circular_center();
    let seed = orbit_circle("generated:test:circle#seed", 0.0);
    let middle = orbit_circle("generated:test:circle#middle", std::f64::consts::FRAC_PI_2);
    let last = orbit_circle("generated:test:circle#last", std::f64::consts::PI);
    let members = [&center, &seed, &middle, &last];
    let returned = [&seed, &middle, &last, &center];
    let Some(SketchConstraintDefinition::CircularPattern { pattern }) = exact_circular_pattern(
        &circular_relation(std::f64::consts::PI),
        "native",
        &[],
        &members,
        &returned,
        0.0,
    ) else {
        panic!("partial circular pattern did not resolve");
    };
    assert_eq!(&pattern.center, center.id());
    assert_eq!(pattern.angle.get(), std::f64::consts::PI);
    assert_eq!((pattern.instances.len() + 1), 3);
    assert_eq!(pattern.seed, std::slice::from_ref(seed.id()));
    assert_eq!(
        pattern
            .instances
            .iter()
            .map(|instance| instance.angle.get())
            .collect::<Vec<_>>(),
        [std::f64::consts::FRAC_PI_2, std::f64::consts::PI]
    );

    let full_middle = orbit_circle(
        "generated:test:circle#full-middle",
        std::f64::consts::TAU / 3.0,
    );
    let full_last = orbit_circle(
        "generated:test:circle#full-last",
        2.0 * std::f64::consts::TAU / 3.0,
    );
    let full_members = [&center, &seed, &full_middle, &full_last];
    let full_returned = [&seed, &full_middle, &full_last, &center];
    assert!(matches!(
        exact_circular_pattern(&circular_relation(std::f64::consts::TAU), "native", &[], &full_members, &full_returned, 0.0),
        Some(SketchConstraintDefinition::CircularPattern { ref pattern })
            if scalar_close(pattern.instances[0].angle.get(), std::f64::consts::TAU / 3.0)
    ));
}

#[test]
fn a_circular_pattern_holds_within_the_document_tolerance() {
    let third = std::f64::consts::TAU / 3.0;
    let center = circular_center();
    let seed = orbit_circle("generated:test:circle#seed", 0.0);
    let last = orbit_circle("generated:test:circle#last", 2.0 * third);
    let resolves = |middle: f64, linear_tolerance: f64| {
        let middle = orbit_circle("generated:test:circle#middle", middle);
        exact_circular_pattern(
            &circular_relation(std::f64::consts::TAU),
            "native",
            &[],
            &[&center, &seed, &middle, &last],
            &[&seed, &middle, &last, &center],
            linear_tolerance,
        )
        .is_some()
    };
    assert!(!resolves(third + 2.0e-7, 0.0));
    assert!(resolves(third + 2.0e-7, 1.0e-5));
    assert!(!resolves(third + 2.0e-5, 1.0e-5));
}

#[test]
fn a_translated_arc_holds_within_the_document_tolerance() {
    let arc = |u: f64, radius: f64, end: f64| {
        SketchGeometry::arc(
            Point2::new(u, 0.0),
            cadmpeg_ir::scalar::Length::new(radius).unwrap(),
            cadmpeg_ir::scalar::Angle::new(0.0).unwrap(),
            cadmpeg_ir::scalar::Angle::new(end).unwrap(),
        )
        .unwrap()
    };
    let source = arc(0.0, 2.0, 1.0);
    let matches = |result: &SketchGeometry, linear_tolerance: f64| {
        translated_sketch_geometry_matches(
            &source,
            result,
            Point2::new(10.0, 0.0),
            linear_tolerance,
        )
    };
    let near = arc(10.000_002, 2.000_002, 1.000_002);
    assert!(!matches(&near, 0.0));
    assert!(matches(&near, 1.0e-5));
    // An arc end of radius 2 moves 2e-5 for an angle of 1e-5.
    assert!(!matches(&arc(10.0, 2.0, 1.000_01), 1.0e-5));
}

/// The entity count of each instance of the circular pattern that the
/// relation of `count` instances over a whole turn states with `suppressed`,
/// where `turns` holds the angle of each member after the center.
fn suppressed_turn(
    count: u32,
    suppressed: &[u32],
    turns: &[f64],
    linear_tolerance: f64,
) -> Option<Vec<usize>> {
    let center = circular_center();
    let circles = turns
        .iter()
        .enumerate()
        .map(|(index, angle)| orbit_circle(&format!("generated:test:circle#{index}"), *angle))
        .collect::<Vec<_>>();
    let members = std::iter::once(&center).chain(&circles).collect::<Vec<_>>();
    let returned = circles.iter().chain([&center]).collect::<Vec<_>>();
    match exact_circular_pattern(
        &suppressed_circular_relation(std::f64::consts::TAU, count, suppressed),
        "native",
        &[],
        &members,
        &returned,
        linear_tolerance,
    )? {
        SketchConstraintDefinition::CircularPattern { pattern } => Some(
            pattern
                .instances
                .iter()
                .map(|instance| instance.entities.len())
                .collect(),
        ),
        definition => panic!("a circular pattern: {definition:#?}"),
    }
}

#[test]
fn a_circular_pattern_keeps_the_place_of_a_suppressed_instance() {
    use std::f64::consts::{FRAC_PI_2, PI};
    assert_eq!(
        suppressed_turn(4, &[3], &[0.0, FRAC_PI_2, PI], 0.0),
        Some(vec![1, 1, 0])
    );
    assert_eq!(
        suppressed_turn(4, &[1], &[0.0, PI, 3.0 * FRAC_PI_2], 0.0),
        Some(vec![0, 1, 1])
    );
}

#[test]
fn a_circular_pattern_whose_suppressed_ordinals_contradict_its_geometry_stays_native() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let turns = [0.0, FRAC_PI_2, PI];
    for suppressed in [&[1][..], &[0], &[4]] {
        assert_eq!(suppressed_turn(4, suppressed, &turns, 0.0), None);
    }
    assert_eq!(suppressed_turn(5, &[3, 3], &turns, 0.0), None);
    assert_eq!(suppressed_turn(2, &[1], &[0.0], 0.0), None);
}

#[test]
fn a_circular_pattern_with_a_suppressed_instance_holds_within_the_document_tolerance() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let turns = [0.0, FRAC_PI_2 + 2.0e-7, PI];
    assert_eq!(suppressed_turn(4, &[3], &turns, 0.0), None);
    assert_eq!(
        suppressed_turn(4, &[3], &turns, 1.0e-5),
        Some(vec![1, 1, 0])
    );
    let apart = [0.0, FRAC_PI_2 + 2.0e-5, PI];
    assert_eq!(suppressed_turn(4, &[3], &apart, 1.0e-5), None);
}

#[test]
fn a_rectangular_pattern_keeps_the_place_of_a_suppressed_instance() {
    let seed = grid_point_entity("generated:test:point#seed", 0.0, 0.0);
    let second = grid_point_entity("generated:test:point#second", 0.0, 10.0);
    let diagonal = grid_point_entity("generated:test:point#diagonal", 15.0, 10.0);
    let parameters = rectangular_grid_parameters([2, 2], [1.5, 1.0]);
    let rows = |suppressed: &[u32]| match exact_rectangular_pattern(
        &suppressed_grid_relation([2, 2], [1.5, 1.0], suppressed),
        "native",
        &parameters,
        &[&seed, &second, &diagonal],
        0.0,
    )
    .unwrap()
    {
        Some(SketchConstraintDefinition::RectangularPattern { pattern }) => Some(pattern.rows),
        None => None,
        definition => panic!("a rectangular pattern: {definition:#?}"),
    };
    assert_eq!(
        rows(&[1]),
        Some(vec![
            vec![vec![seed.id().clone()], vec![second.id().clone()]],
            vec![Vec::new(), vec![diagonal.id().clone()]],
        ])
    );
    assert_eq!(rows(&[2]), None);
}

#[test]
fn text_path_relation_projects_typed_entities_and_scaled_glyph_placements() {
    use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::math::Point2;

    let sketch = SketchId::mint("synthetic:test:id#sketch").unwrap();
    let path = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#path").unwrap(),
        sketch.clone(),
        SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(10.0, 0.0)).unwrap(),
    );
    let text = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:id#text").unwrap(),
        sketch,
        SketchGeometry::Text(Box::new(
            crate::test_support::sketch_text::neutral_text_record(),
        )),
    );
    let mut glyph = [[0.0; 4]; 4];
    for ordinal in 0..4 {
        glyph[ordinal][ordinal] = 1.0;
    }
    glyph[0][3] = 0.5;
    let relation = SketchRelation::try_new(cadmpeg_f3d_native::records::sketch_relations::SketchRelationDraft {
        id: "f3d:Design/BulkStream.dat:sketch-relation#3".into(),
        record_index: 3,
        class_tag: cadmpeg_f3d_native::records::references::DesignClassTag::try_from("413".to_owned()).unwrap(),
        byte_offset: 0,
        state_offset: 0,
        owner_reference: 1,
        owner_entity_id: None,
        auxiliary_references: cadmpeg_f3d_native::records::identity::ReferenceRun::located(
            vec![2]
                .into_iter()
                .map(|value| cadmpeg_f3d_native::records::identity::Located { value, offset: 0 })
                .collect(),
        ),
        rectangular_counted_reference_count: None,
        members: (vec![
            SketchRelationMember::from_index(1),
            SketchRelationMember::from_index(2),
        ])
        .try_into()
        .expect("uniform member resolution"),
        owner_reference_offset: 0,
        definition: cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x200_0000_0000,
            Some(
                cadmpeg_f3d_native::records::sketch_relations::SketchPatternDefinition::TextPath {
                    text_reference: 2,
                    glyph_transforms: vec![
                        cadmpeg_f3d_native::records::sketch_relations::SketchGlyphTransform::try_from(glyph)
                            .expect("finite native glyph"),
                    ],
                },
            ),
        )
        .expect("valid relation definition"),
        entity_genesis: Some(2),
        return_members: (vec![SketchRelationReturnMember::from_index(1)])
            .try_into()
            .expect("uniform member resolution"),
        raw_bytes: vec![0; 160],
    })
    .unwrap();
    let projected = std::collections::HashMap::from([(("scope", 1), &path), (("scope", 2), &text)]);
    let definition = exact_text_relation(&relation, "scope", &projected)
        .unwrap()
        .expect("typed text path");
    assert!(matches!(
        definition,
        SketchConstraintDefinition::TextPath {
            text: ref text_id,
            path: ref path_id,
            ref glyph_transforms,
        } if text_id == text.id()
            && path_id == path.id()
            && glyph_transforms[0].rows()[0][3] == 5.0
    ));
    let mut relation = relation;
    let mut overflow = glyph;
    overflow[0][3] = f64::MAX;
    relation.definition =
        cadmpeg_f3d_native::records::sketch_relations::SketchRelationDefinition::new(
            0x200_0000_0000,
            Some(SketchPatternDefinition::TextPath {
                text_reference: 2,
                glyph_transforms: vec![
                    cadmpeg_f3d_native::records::sketch_relations::SketchGlyphTransform::try_from(
                        glyph,
                    )
                    .unwrap(),
                    cadmpeg_f3d_native::records::sketch_relations::SketchGlyphTransform::try_from(
                        overflow,
                    )
                    .unwrap(),
                ],
            }),
        )
        .unwrap();
    assert!(exact_text_relation(&relation, "scope", &projected)
        .unwrap()
        .is_none());
}

#[test]
fn rectangular_pattern_distance_mode_is_independent_of_direction_reference_slots() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", 17.0);
    let third = point_entity("generated:test:point#third", 32.0);
    for slots in 0..=2 {
        for (mode, distance) in [
            (RectangularPatternDistanceForm::AdjacentSpacing, 1.5),
            (RectangularPatternDistanceForm::SeedToFinalSpan, 3.0),
        ] {
            let relation =
                rectangular_point_relation_with_direction_slots(3, distance, mode, slots);
            let parameters = rectangular_parameters(3, distance);
            let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
                exact_rectangular_pattern(
                    &relation,
                    "native",
                    &parameters,
                    &[&seed, &second, &third],
                    0.0,
                )
                .unwrap()
            else {
                panic!("serialized mode did not resolve");
            };
            assert_eq!(pattern.directions[0].spacing.get(), 15.0);
            assert_eq!(pattern.rows.len(), 3);
        }
    }
}

#[test]
fn rectangular_pattern_preserves_signed_spacing_and_extent() {
    let seed = point_entity("generated:test:point#seed", 2.0);
    let second = point_entity("generated:test:point#second", -13.0);
    let third = point_entity("generated:test:point#third", -28.0);
    for (mode, distance) in [
        (RectangularPatternDistanceForm::AdjacentSpacing, -1.5),
        (RectangularPatternDistanceForm::SeedToFinalSpan, -3.0),
    ] {
        let relation = rectangular_point_relation(3, distance, mode);
        let parameters = rectangular_parameters(3, distance);
        let Some(SketchConstraintDefinition::RectangularPattern { pattern }) =
            exact_rectangular_pattern(
                &relation,
                "native",
                &parameters,
                &[&seed, &second, &third],
                0.0,
            )
            .unwrap()
        else {
            panic!("signed source distance did not resolve");
        };
        assert_eq!(pattern.directions[0].spacing.get(), -15.0);
    }
}

fn fixed_form_point(scope: &str, record_index: u32, lane_three: bool) -> SketchPoint {
    fixed_lane_point(scope, record_index, lane_three, Some(2))
}

fn fixed_lane_point(
    scope: &str,
    record_index: u32,
    lane_three: bool,
    entity_genesis: Option<u64>,
) -> SketchPoint {
    let lanes: &[usize] = if lane_three { &[3] } else { &[] };
    genesis_lane_point(scope, record_index, lanes, entity_genesis)
}

fn lane_point(scope: &str, record_index: u32, lanes: &[usize]) -> SketchPoint {
    genesis_lane_point(scope, record_index, lanes, Some(2))
}

fn genesis_lane_point(
    scope: &str,
    record_index: u32,
    lanes: &[usize],
    entity_genesis: Option<u64>,
) -> SketchPoint {
    point_with_curves(scope, record_index, lanes, entity_genesis, Vec::new())
}

fn point_with_curves(
    scope: &str,
    record_index: u32,
    lanes: &[usize],
    entity_genesis: Option<u64>,
    incident_curves: Vec<u32>,
) -> SketchPoint {
    let mut record_form = SketchPointRecordForm::version11(
        std::num::NonZeroU64::new(u64::from(record_index)).unwrap(),
        SketchPointClosure::Selector2State1,
        entity_genesis,
        0.0,
    );
    if let SketchPointRecordForm::Version11 { flags, .. } = &mut record_form {
        for lane in lanes {
            flags[*lane] = true;
        }
    }
    SketchPoint::try_from(SketchPointDraft {
        id: format!("{scope}:sketch-point#{record_index}"),
        record_index,
        owner_reference: Some(42),
        geometry_group: None,
        class_tag: DesignClassTag::try_from("256".to_owned()).unwrap(),
        byte_offset: u64::from(record_index),
        coordinate_offset: 141,
        companion: SketchPointCompanion { incident_curves },
        record_form,
        paired_reference: 0,
        coordinates: Point2::new(f64::from(record_index), 1.0),
    })
    .unwrap()
}

fn projected_point_entity(point: &SketchPoint) -> crate::design::sketches::SketchEntity {
    point_entity(
        &format!("generated:test:entity#{}", point.record_index),
        0.0,
    )
    .with_native_ref(Some(point.id.clone()))
}

fn fixed_relations(
    points: &[SketchPoint],
    entities: &[crate::design::sketches::SketchEntity],
) -> Vec<crate::design::sketches::SketchConstraint> {
    crate::test_support::with_decode_context(|ctx| {
        project_sketch_constraints(ctx, &[], &[], (points, &[], &[]), &[], entities, 0.0)
    })
    .expect("constraints project")
}

#[test]
fn a_fixed_point_that_projects_states_a_fixed_relation_and_its_assumed_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let points = [
        fixed_form_point(&scope, 20, true),
        fixed_form_point(&scope, 21, false),
    ];
    let entities = points.each_ref().map(projected_point_entity);
    let constraints = fixed_relations(&points, &entities);
    let [fixed] = constraints.as_slice() else {
        panic!("one relation: {constraints:#?}");
    };
    assert!(
        matches!(&fixed.definition, SketchConstraintDefinition::Fixed { entity } if entity == entities[0].id()),
        "{:#?}",
        fixed.definition
    );
    assert_eq!(fixed.native_ref.as_deref(), Some(points[0].id.as_str()));
    let losses = fixed_point_losses(&points, &[], &entities, &[]);
    let [assumed] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(assumed.code, F3dLossCode::SketchFixedPointAssumed.kind());
    assert!(assumed.message.contains(&points[0].id));
    assert!(!assumed.message.contains(&points[1].id));
}

#[test]
fn a_fixed_point_that_projects_to_no_entity_keeps_its_unprojected_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let points = [fixed_form_point(&scope, 20, true)];
    let entities = [point_entity("generated:test:entity#other", 0.0)
        .with_native_ref(Some(format!("{scope}:sketch-point#21")))];
    assert!(fixed_relations(&points, &entities).is_empty());
    let losses = fixed_point_losses(&points, &[], &entities, &[]);
    let [unprojected] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        unprojected.code,
        F3dLossCode::SketchFixedPointUnprojected.kind()
    );
    assert!(unprojected.message.contains(&points[0].id));
}

#[test]
fn a_point_that_sets_lane_three_outside_the_fixed_form_keeps_its_unassigned_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let points = [fixed_lane_point(&scope, 20, true, None)];
    let entities = points.each_ref().map(projected_point_entity);
    assert!(fixed_relations(&points, &entities).is_empty());
    let losses = fixed_point_losses(&points, &[], &entities, &[]);
    let [unassigned] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        unassigned.code,
        F3dLossCode::SketchFixedLaneUnassigned.kind()
    );
    assert!(unassigned.message.contains(&points[0].id));
}

#[test]
fn a_lane_three_point_that_ends_only_fixed_curves_has_no_unassigned_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let other =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design2/BulkStream.dat");
    let curve = |scope: &str, record_index: u32, fixed: Option<bool>| {
        cadmpeg_f3d_native::records::sketch_geometry::SketchCurveIdentity {
            fixed,
            ..crate::test_support::sketch_curve_identity(
                format!("{scope}:sketch-curve-identity#{record_index}"),
                record_index,
                42,
                "375",
                u64::from(record_index),
                0,
            )
        }
    };
    let curves = [
        curve(&scope, 30, Some(true)),
        curve(&scope, 31, Some(true)),
        curve(&scope, 32, Some(false)),
        curve(&scope, 33, None),
        curve(&other, 34, Some(true)),
    ];
    for (incident, charged) in [
        (vec![30], false),
        (vec![30, 31], false),
        (vec![], true),
        (vec![30, 32], true),
        (vec![30, 33], true),
        (vec![34], true),
        (vec![35], true),
    ] {
        let point = point_with_curves(&scope, 20, &[3], None, incident.clone());
        let losses = fixed_point_losses(&[point], &curves, &[], &[]);
        assert_eq!(
            losses.len(),
            usize::from(charged),
            "{incident:?}: {losses:#?}"
        );
        assert!(losses
            .iter()
            .all(|loss| loss.code == F3dLossCode::SketchFixedLaneUnassigned.kind()));
    }
}

fn spatial_point(point: &SketchPoint) -> crate::design::sketches::SpatialSketchEntity {
    spatial_entity(
        point.record_index,
        crate::design::sketches::SpatialSketchGeometry::Point {
            position: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                1.0, 2.0, 1.5,
            ))
            .unwrap(),
        },
    )
    .with_native_ref(Some(point.id.clone()))
}

fn spatial_entity(
    index: u32,
    geometry: crate::design::sketches::SpatialSketchGeometry,
) -> crate::design::sketches::SpatialSketchEntity {
    crate::design::sketches::SpatialSketchEntity::new(
        cadmpeg_ir::design::ids::SpatialSketchEntityId::mint(format!(
            "synthetic:test:spatial-entity#{index}"
        ))
        .unwrap(),
        cadmpeg_ir::design::ids::SpatialSketchId::mint("synthetic:test:spatial-sketch#fixed")
            .unwrap(),
        geometry,
    )
}

fn spatial_constraint(
    definition: crate::design::sketches::SpatialSketchConstraintDefinition,
) -> crate::design::sketches::SpatialSketchConstraint {
    crate::design::sketches::SpatialSketchConstraint {
        id: cadmpeg_f3d_native::ids::neutral_sketch_constraint_id("synthetic:test:relation#1", 1),
        sketch: cadmpeg_ir::design::ids::SpatialSketchId::mint(
            "synthetic:test:spatial-sketch#fixed",
        )
        .unwrap(),
        definition,
        driving: None,
        native_ref: Some("synthetic:test:relation#1".to_owned()),
    }
}

#[test]
fn a_fixed_point_of_a_spatial_sketch_states_a_fixed_relation_and_its_assumed_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let points = [
        fixed_form_point(&scope, 20, true),
        fixed_form_point(&scope, 21, false),
    ];
    let entities = points.each_ref().map(spatial_point);
    let fixed = spatial_fixed_point_constraints(&points, &[], &entities, &[]);
    let [relation] = fixed.as_slice() else {
        panic!("one relation: {fixed:#?}");
    };
    assert!(
        matches!(
            &relation.definition,
            crate::design::sketches::SpatialSketchConstraintDefinition::Fixed { entity }
                if entity == entities[0].id()
        ),
        "{:#?}",
        relation.definition
    );
    assert_eq!(relation.native_ref.as_deref(), Some(points[0].id.as_str()));
    let losses = fixed_point_losses(&points, &[], &[], &fixed);
    let [assumed] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(assumed.code, F3dLossCode::SketchFixedPointAssumed.kind());
}

#[test]
fn a_spatial_fixed_point_that_sets_another_flag_lane_keeps_its_unprojected_loss() {
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let point = lane_point(&scope, 20, &[0, 3]);
    assert!(point.fixed_form());
    let points = [point];
    let entities = points.each_ref().map(spatial_point);
    let fixed = spatial_fixed_point_constraints(&points, &[], &entities, &[]);
    assert!(fixed.is_empty(), "{fixed:#?}");
    let losses = fixed_point_losses(&points, &[], &[], &fixed);
    let [unprojected] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        unprojected.code,
        F3dLossCode::SketchFixedPointUnprojected.kind()
    );
    assert!(unprojected.message.contains(&points[0].id));
}

#[test]
fn a_spatial_fixed_point_that_a_relation_uses_keeps_its_unprojected_loss() {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;
    let scope =
        cadmpeg_f3d_native::ids::native_scope("FusionAssetName[Active]/Design1/BulkStream.dat");
    let points = [fixed_form_point(&scope, 20, true)];
    let entities = points.each_ref().map(spatial_point);
    let line = spatial_entity(
        99,
        crate::design::sketches::SpatialSketchGeometry::Line {
            start: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                0.0, 0.0, 0.0,
            ))
            .unwrap(),
            end: cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(
                2.0, 4.0, 3.0,
            ))
            .unwrap(),
        },
    );
    let coincident = spatial_constraint(Definition::Coincident {
        first: entities[0].id().clone(),
        second: line.id().clone(),
    });
    assert!(spatial_fixed_point_constraints(&points, &[], &entities, &[coincident]).is_empty());
    let native = spatial_constraint(Definition::Native {
        native_kind: cadmpeg_core::text::NonBlankString::new("symmetry").unwrap(),
        native_state: None,
        parameter: None,
        operands: vec![crate::design::sketches::SketchNativeOperand {
            native_kind: cadmpeg_core::text::NonBlankString::new("point").unwrap(),
            field: None,
            object_index: Some(20),
            native_ref: Some(points[0].id.clone()),
        }],
    });
    let fixed = spatial_fixed_point_constraints(&points, &[], &entities, &[native]);
    assert!(fixed.is_empty(), "{fixed:#?}");
    let losses = fixed_point_losses(&points, &[], &[], &fixed);
    let [unprojected] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        unprojected.code,
        F3dLossCode::SketchFixedPointUnprojected.kind()
    );
    assert!(unprojected.message.contains(&points[0].id));
}

#[test]
fn a_spatial_fixed_point_that_a_relation_names_keeps_its_unprojected_loss() {
    let relation =
        rectangular_point_relation(3, 1.0, RectangularPatternDistanceForm::SeedToFinalSpan);
    let scope = cadmpeg_f3d_native::ids::native_stream(&relation.id)
        .unwrap()
        .to_owned();
    let points = [fixed_form_point(&scope, 2, true)];
    let entities = points.each_ref().map(spatial_point);
    let fixed = spatial_fixed_point_constraints(&points, &[relation], &entities, &[]);
    assert!(fixed.is_empty(), "{fixed:#?}");
    let losses = fixed_point_losses(&points, &[], &[], &fixed);
    let [unprojected] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(
        unprojected.code,
        F3dLossCode::SketchFixedPointUnprojected.kind()
    );
    assert!(unprojected.message.contains(&points[0].id));
}

#[test]
fn circular_pattern_resolves_when_seed_is_not_first_slot() {
    let half = std::f64::consts::FRAC_PI_2;
    let center = circular_center();
    let seed = orbit_circle("generated:test:circle#seed", 0.0);
    let middle = orbit_circle("generated:test:circle#middle", half);
    let last = orbit_circle("generated:test:circle#last", std::f64::consts::PI);
    // Stored member order puts a rotated copy first on a non-TAU PerGap arc.
    let members = [&center, &middle, &last, &seed];
    let returned = [&middle, &last, &seed, &center];
    let resolved = exact_circular_pattern(
        &circular_relation(std::f64::consts::PI),
        "native",
        &[],
        &members,
        &returned,
        0.0,
    );
    assert!(
        matches!(
            resolved,
            Some(SketchConstraintDefinition::CircularPattern {
                pattern: cadmpeg_ir::design::sketches::SketchCircularPattern {
                    step: cadmpeg_ir::design::sketches::CircularStep::PerGap,
                    ..
                }
            })
        ),
        "PerGap circular pattern with rotated copy first should resolve, got {resolved:?}"
    );
}

#[test]
fn circular_pattern_rejects_ambiguous_nonzero_seed_slots() {
    let third = std::f64::consts::TAU / 3.0;
    let center = circular_center();
    let first = orbit_circle("generated:test:circle#first", third);
    let second = orbit_circle("generated:test:circle#second", 2.0 * third);
    let relation = suppressed_circular_relation(std::f64::consts::TAU, 3, &[0]);
    let members = [&center, &first, &second];
    let returned = [&first, &second, &center];
    let resolved = exact_circular_pattern(&relation, "native", &[], &members, &returned, 0.0);
    assert!(
        resolved.is_none(),
        "ambiguous symmetric pattern with suppressed slot 0 must return None, got {resolved:?}"
    );
}
