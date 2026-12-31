// SPDX-License-Identifier: Apache-2.0

use super::fixtures::base_definition;
use crate::decode::section::relation::SectionRelationKind;
use crate::decode::with_service_context;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_test_support::ids::mint;

#[test]
fn unequal_axis_distances_reject_contradicting_parameter_bindings() {
    use crate::decode::sketch_transfer::constraints::section_dimension_constraints_with_losses;
    use crate::feature::definitions::{DimensionValue, FeatureSectionPoint};

    let sketch = mint::<SketchId>("creo:model:sketch#917");
    for (horizontal, expected) in [(true, 7.0), (false, 11.0)] {
        for contradicts in [false, true] {
            let mut definition = super::fixtures::distance_definition(&base_definition());
            crate::feature::definitions::test_support::replace_points(
                definition.variables.as_mut().expect("variables"),
                vec![
                    FeatureSectionPoint {
                        point_id: 1,
                        u: Some(0.0),
                        v: Some(0.0),
                    },
                    FeatureSectionPoint {
                        point_id: 2,
                        u: Some(if horizontal { 7.0 } else { 0.0 }),
                        v: Some(if horizontal { 0.0 } else { 11.0 }),
                    },
                ],
            );
            definition
                .segments
                .as_mut()
                .expect("segments")
                .rows
                .edit_ordinary(|rows| {
                    rows[0].vertical_horizontal = Some(u32::from(horizontal));
                });
            definition.dimensions.as_mut().expect("dimensions").rows[0].value =
                DimensionValue::Resolved(if contradicts {
                    if horizontal {
                        11.0
                    } else {
                        7.0
                    }
                } else {
                    expected
                });
            let mut losses = Vec::new();
            let constraints = with_service_context(|ctx| {
                section_dimension_constraints_with_losses(ctx, &definition, &sketch, &mut losses)
            })
            .expect("constraints");
            assert_eq!(constraints.len(), 1);
            assert_eq!(losses.len(), usize::from(contradicts));
            if contradicts {
                assert_eq!(
                    losses[0].code,
                    crate::loss::CreoLossCode::SectionDimensionBindingContradiction.kind()
                );
                assert_eq!(losses[0].entity.as_deref(), Some(sketch.as_str()));
                assert!(matches!(
                    &constraints[0].0.kind,
                    SectionRelationKind::Native {
                        parameter: None,
                        ..
                    }
                ));
            } else if horizontal {
                assert!(matches!(
                    &constraints[0].0.kind,
                    SectionRelationKind::HorizontalDistance { .. }
                ));
            } else {
                assert!(matches!(
                    &constraints[0].0.kind,
                    SectionRelationKind::VerticalDistance { .. }
                ));
            }
        }
    }
}

/// The distance between the ends of a horizontal line of length 7 whose
/// dimension has `value`, with one joined incidence of `status`. The incidence
/// table lacks `missing_rows` of its rows.
fn joined_distance(
    value: f64,
    status: u32,
    missing_rows: u32,
) -> (
    crate::decode::section::relation::SectionRelation,
    Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    use crate::decode::sketch_transfer::constraints::section_dimension_constraints_with_losses;
    use crate::feature::definitions::{
        DimensionValue, FeatureRelationTriple, FeatureSectionPoint, FeatureSkampItem,
        FeatureSolverTableHeader, SolverSubtable,
    };

    let mut definition = super::fixtures::distance_definition(&base_definition());
    crate::feature::definitions::test_support::replace_points(
        definition.variables.as_mut().expect("variables"),
        [(1, 0.0), (2, 7.0)]
            .map(|(point_id, u)| FeatureSectionPoint {
                point_id,
                u: Some(u),
                v: Some(0.0),
            })
            .to_vec(),
    );
    definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows[0].vertical_horizontal = Some(1));
    definition.dimensions.as_mut().expect("dimensions").rows[0].value =
        DimensionValue::Resolved(value);
    let relations = definition.relations.as_mut().expect("relations");
    let skamps = relations.skamps.as_mut().expect("incidences");
    skamps.header_mut().expect("header").declared_count += missing_rows;
    let incidence = skamps
        .rows_mut()
        .iter_mut()
        .find(|row| row.id == 8)
        .expect("incidence");
    incidence.status = status;
    incidence.items = [2, 3]
        .map(|sense| FeatureSkampItem {
            entity_id: 12,
            sense,
        })
        .to_vec();
    relations.triples = Some(SolverSubtable::Declared {
        header: FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 1,
            offset: 90,
        },
        rows: vec![FeatureRelationTriple {
            relation_id: Some(8),
            equation_id: None,
            skamp_id: Some(8),
            offset: 91,
        }],
        rows_end: None,
    });
    let mut losses = Vec::new();
    let constraints = with_service_context(|ctx| {
        section_dimension_constraints_with_losses(
            ctx,
            &definition,
            &mint::<SketchId>("creo:model:sketch#917"),
            &mut losses,
        )
    })
    .expect("constraints");
    let [(constraint, ..)] = <[_; 1]>::try_from(constraints).expect("one relation");
    (constraint, losses)
}

#[test]
fn an_inactive_distance_keeps_a_parameter_that_does_not_hold() {
    let (constraint, losses) = joined_distance(11.0, 0, 0);
    assert_eq!(constraint.active, Some(false));
    assert!(matches!(
        constraint.kind,
        SectionRelationKind::HorizontalDistance { .. }
    ));
    assert!(losses.is_empty());

    let (constraint, losses) = joined_distance(11.0, 1, 0);
    assert_eq!(constraint.active, Some(true));
    assert!(matches!(
        constraint.kind,
        SectionRelationKind::Native {
            parameter: None,
            ..
        }
    ));
    assert_eq!(losses.len(), 1);
}

#[test]
fn a_negative_dimension_states_the_magnitude_of_a_distance() {
    let (constraint, losses) = joined_distance(-7.0, 1, 0);
    assert!(matches!(
        constraint.kind,
        SectionRelationKind::HorizontalDistance { .. }
    ));
    assert!(losses.is_empty());
}

#[test]
fn an_incomplete_incidence_table_leaves_the_activity_unspecified() {
    let (constraint, _) = joined_distance(7.0, 0, 1);
    assert_eq!(constraint.active, None);
}

#[test]
fn unindexed_zero_sign_orientation_relation_ignores_unrelated_dim_zero() {
    use crate::decode::sketch_transfer::constraints::section_dimension_constraints_with_losses;
    use crate::feature::definitions::{
        DimensionValue, FeatureRelationTriple, FeatureSectionPoint, FeatureSkampItem,
        FeatureSolverTableHeader, SolverSubtable,
    };

    let mut definition = super::fixtures::distance_definition(&base_definition());
    crate::feature::definitions::test_support::replace_points(
        definition.variables.as_mut().expect("variables"),
        [(1, 0.0), (2, 7.0)]
            .map(|(point_id, u)| FeatureSectionPoint {
                point_id,
                u: Some(u),
                v: Some(3.0),
            })
            .to_vec(),
    );
    definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows[0].vertical_horizontal = Some(1));
    // dimtab_ptr[0] is an unrelated nonzero length dimension.
    definition.dimensions.as_mut().expect("dimensions").rows[0].value =
        DimensionValue::Resolved(-12.5);
    let relations = definition.relations.as_mut().expect("relations");
    relations.rows[0].sign = 0;
    relations.rows[0].dimension_id = Some(0);
    let skamps = relations.skamps.as_mut().expect("incidences");
    let incidence = skamps
        .rows_mut()
        .iter_mut()
        .find(|row| row.id == 8)
        .expect("incidence");
    incidence.kind = 1; // horizontal (fixes V)
    incidence.status = 1; // active
    incidence.items = vec![FeatureSkampItem {
        entity_id: 12,
        sense: 0,
    }];
    relations.triples = Some(SolverSubtable::Declared {
        header: FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 1,
            offset: 90,
        },
        rows: vec![FeatureRelationTriple {
            relation_id: Some(8),
            equation_id: None,
            skamp_id: Some(8),
            offset: 91,
        }],
        rows_end: None,
    });
    let mut losses = Vec::new();
    let constraints = with_service_context(|ctx| {
        section_dimension_constraints_with_losses(
            ctx,
            &definition,
            &mint::<SketchId>("creo:model:sketch#917"),
            &mut losses,
        )
    })
    .expect("constraints");
    let [(constraint, ..)] = <[_; 1]>::try_from(constraints).expect("one relation");
    assert!(matches!(
        constraint.kind,
        SectionRelationKind::Horizontal { .. }
    ));
    assert!(losses.is_empty());
}

#[test]
fn unindexed_zero_sign_non_orientation_relation_falls_through_to_distance() {
    use crate::decode::sketch_transfer::constraints::section_dimension_constraints_with_losses;
    use crate::feature::definitions::{
        DimensionValue, FeatureRelationTriple, FeatureSectionPoint, FeatureSkampItem,
        FeatureSolverTableHeader, SolverSubtable,
    };

    let mut definition = super::fixtures::distance_definition(&base_definition());
    crate::feature::definitions::test_support::replace_points(
        definition.variables.as_mut().expect("variables"),
        [(1, 0.0), (2, 7.0)]
            .map(|(point_id, u)| FeatureSectionPoint {
                point_id,
                u: Some(u),
                v: Some(3.0),
            })
            .to_vec(),
    );
    definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows[0].vertical_horizontal = None);
    definition.dimensions.as_mut().expect("dimensions").rows[0].value =
        DimensionValue::Resolved(7.0);
    let relations = definition.relations.as_mut().expect("relations");
    relations.rows[0].sign = 0;
    relations.rows[0].dimension_id = Some(0);
    let skamps = relations.skamps.as_mut().expect("incidences");
    let incidence = skamps
        .rows_mut()
        .iter_mut()
        .find(|row| row.id == 8)
        .expect("incidence");
    incidence.kind = 1; // horizontal
    incidence.status = 1; // active
    incidence.items = vec![FeatureSkampItem {
        entity_id: 12,
        sense: 0,
    }];
    relations.triples = Some(SolverSubtable::Declared {
        header: FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 1,
            offset: 90,
        },
        rows: vec![FeatureRelationTriple {
            relation_id: Some(8),
            equation_id: None,
            skamp_id: Some(8),
            offset: 91,
        }],
        rows_end: None,
    });
    // Without an agreeing `vertical_horizontal` selector on the line, the row
    // must not be dropped out of the distance fallback.
    let mut losses = Vec::new();
    let constraints = with_service_context(|ctx| {
        section_dimension_constraints_with_losses(
            ctx,
            &definition,
            &mint::<SketchId>("creo:model:sketch#917"),
            &mut losses,
        )
    })
    .expect("constraints");
    let [(constraint, ..)] = <[_; 1]>::try_from(constraints).expect("one relation");
    assert!(
        matches!(
            constraint.kind,
            SectionRelationKind::HorizontalDistance { .. }
        ),
        "expected distance fallback, got {:?}",
        constraint.kind
    );
    assert!(losses.is_empty());
}
