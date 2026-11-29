// SPDX-License-Identifier: Apache-2.0

use super::super::{declared_solver_rows, synchronize_segment_count};
use super::fixtures::base_definition;
use crate::decode::sketch::coordinates::resolved_section_points;
use crate::decode::sketch_transfer::constraints::section_dimension_constraints;
use crate::decode::with_service_context;
use crate::feature::definitions::test_support::append_points;
use crate::feature::definitions::{ScalarLane, VariableType};
use cadmpeg_ir::features::ParameterId;
use cadmpeg_ir::sketches::{
    SketchConstraintDefinitionInput, SketchEntityId, SketchId, SketchLocus,
};

#[test]
fn section_solver_linear_dimensions_require_complete_unique_semantics() {
    let definition = base_definition();
    let mut distance_definition = super::fixtures::distance_definition(&definition);
    let mut unspanned_distance = distance_definition.clone();
    unspanned_distance
        .variables
        .as_mut()
        .expect("variables")
        .rows
        .iter_mut()
        .find(|row| row.key == 5 && row.variable_type == VariableType::U)
        .expect("point 5")
        .value = ScalarLane::Undefined;
    unspanned_distance
        .relations
        .as_mut()
        .expect("relations")
        .rows[0]
        .operand_vectors = Some([
        [Some(1), Some(5), None, Some(1)],
        [Some(0), Some(0), Some(0), Some(0)],
        [Some(15), Some(16), Some(15), Some(1)],
    ]);
    assert_eq!(
        with_service_context(|ctx| resolved_section_points(ctx, &unspanned_distance))
            .expect("test section solve")
            .get(&5),
        Some(&[3.0, 2.0])
    );
    let mut disabled_distance = distance_definition.clone();
    let disabled_relations = disabled_distance.relations.as_mut().expect("relations");
    disabled_relations.skamps = Some(crate::feature::definitions::SolverSubtable::Declared {
        rows_end: None,
        header: crate::feature::definitions::FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 901,
            offset: 900,
        },
        rows: vec![crate::feature::definitions::FeatureSkamp {
            id: 900,
            kind: 0,
            flags: 0,
            status: 0,
            items: vec![
                crate::feature::definitions::FeatureSkampItem {
                    entity_id: 12,
                    sense: 2,
                },
                crate::feature::definitions::FeatureSkampItem {
                    entity_id: 12,
                    sense: 3,
                },
            ],
            offset: 900,
        }],
    });
    disabled_relations.triples = Some(crate::feature::definitions::SolverSubtable::Declared {
        rows_end: None,
        header: crate::feature::definitions::FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 903,
            offset: 902,
        },
        rows: vec![crate::feature::definitions::FeatureRelationTriple {
            relation_id: Some(8),
            equation_id: None,
            skamp_id: Some(900),
            offset: 902,
        }],
    });
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &disabled_distance))
            .expect("test section solve")
            .contains_key(&2)
    );
    declared_solver_rows(
        &mut distance_definition
            .relations
            .as_mut()
            .expect("relations")
            .skamps,
    )
    .clear();
    assert_eq!(
        *(with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &distance_definition,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition)
            .kind(),
        SketchConstraintDefinitionInput::VerticalDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            second: SketchLocus::End(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            parameter: ParameterId::mint("creo:featdefs:parameter#917:42".to_string())
                .expect("identity grammar"),
        }
    );
    let mut conflicting_spanning_distance = distance_definition.clone();
    append_points(
        conflicting_spanning_distance
            .variables
            .as_mut()
            .expect("variables"),
        vec![crate::feature::definitions::FeatureSectionPoint {
            point_id: 2,
            u: Some(4.0),
            v: Some(3.0),
        }],
    );
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &conflicting_spanning_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut conflicting_saved_spanning_distance = distance_definition.clone();
    conflicting_saved_spanning_distance.order_table =
        Some(crate::feature::definitions::FeatureOrderTable {
            declared_count: 1,
            has_prototype: false,
            entity_ref: None,
            rows: vec![crate::feature::definitions::FeatureOrderRow {
                external_id: 12,
                internal_id: 20,
                bitmask: 1,
                offset: 95,
            }],
            offset: 94,
        });
    conflicting_saved_spanning_distance.saved_section =
        Some(crate::feature::definitions::FeatureSavedSection {
            entities: vec![crate::feature::definitions::FeatureSavedEntity::Line(
                crate::feature::definitions::FeatureSavedLine {
                    entity_id: 20,
                    references: Vec::new(),
                    attributes: Vec::new(),
                    endpoints: [
                        [Some(0.0), Some(2.0), Some(0.0)],
                        [Some(4.0), Some(3.0), Some(0.0)],
                    ],
                    body: Vec::new(),
                    offset: 96,
                },
            )],
            offset: 96,
        });
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &conflicting_saved_spanning_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut agreeing_saved_spanning_distance = conflicting_saved_spanning_distance.clone();
    let crate::feature::definitions::FeatureSavedEntity::Line(line) =
        agreeing_saved_spanning_distance
            .saved_section
            .as_mut()
            .expect("saved section")
            .entities
            .first_mut()
            .expect("saved line")
    else {
        panic!("saved line entity");
    };
    line.endpoints[1][0] = Some(0.0);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &agreeing_saved_spanning_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::VerticalDistance { .. }
    ));
    let mut schema_orientation = distance_definition.clone();
    let schema_dimension = &mut schema_orientation
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows[0];
    schema_dimension.dimension_type = 0;
    schema_dimension.value = crate::feature::definitions::DimensionValue::Resolved(0.0);
    let schema_relations = schema_orientation.relations.as_mut().expect("relations");
    let relation_id = schema_relations.rows[0].relation_id;
    schema_relations.skamps = Some(crate::feature::definitions::SolverSubtable::Declared {
        rows_end: None,
        header: crate::feature::definitions::FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 902,
            offset: 900,
        },
        rows: vec![crate::feature::definitions::FeatureSkamp {
            id: 900,
            kind: 2,
            flags: 0,
            status: 35,
            items: vec![crate::feature::definitions::FeatureSkampItem {
                entity_id: 12,
                sense: 0,
            }],
            offset: 901,
        }],
    });
    schema_relations.triples = Some(crate::feature::definitions::SolverSubtable::Declared {
        rows_end: None,
        header: crate::feature::definitions::FeatureSolverTableHeader {
            declared_count: 1,
            entity_ref: 903,
            offset: 902,
        },
        rows: vec![crate::feature::definitions::FeatureRelationTriple {
            relation_id: Some(relation_id),
            equation_id: None,
            skamp_id: Some(900),
            offset: 902,
        }],
    });
    assert_eq!(
        *(with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &schema_orientation,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition)
            .kind(),
        SketchConstraintDefinitionInput::Vertical {
            entity: SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                .expect("valid test fixture"),
        }
    );
    schema_orientation
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows[0]
        .value = crate::feature::definitions::DimensionValue::Resolved(1.0);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &schema_orientation,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut separate_point_distance = distance_definition.clone();
    separate_point_distance
        .relations
        .as_mut()
        .expect("relations")
        .rows[0]
        .operand_vectors = Some([
        [Some(1), Some(5), None, Some(1)],
        [Some(0), Some(0), Some(0), Some(0)],
        [Some(15), Some(16), Some(15), Some(1)],
    ]);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &separate_point_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut coincident_point_keys = separate_point_distance.clone();
    coincident_point_keys
        .variables
        .as_mut()
        .expect("variables")
        .rows
        .iter_mut()
        .find(|row| row.key == 5 && row.variable_type == VariableType::U)
        .expect("point 5")
        .value = ScalarLane::Value(0.0);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &coincident_point_keys,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    separate_point_distance
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows.retain(|segment| !segment.point_ids().contains(&5)));
    synchronize_segment_count(&mut separate_point_distance);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &separate_point_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut incidence_oriented_distance = distance_definition.clone();
    incidence_oriented_distance
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| rows[0].vertical_horizontal = None);
    declared_solver_rows(
        &mut incidence_oriented_distance
            .relations
            .as_mut()
            .expect("relations")
            .skamps,
    )
    .push(crate::feature::definitions::FeatureSkamp {
        id: 18,
        kind: 1,
        flags: 0,
        status: 1,
        items: vec![crate::feature::definitions::FeatureSkampItem {
            entity_id: 12,
            sense: 0,
        }],
        offset: 83,
    });
    incidence_oriented_distance
        .relations
        .as_mut()
        .expect("relations")
        .skamps
        .as_mut()
        .and_then(|table| table.header_mut())
        .expect("skamp header")
        .declared_count = 1;
    assert_eq!(
        *(with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &incidence_oriented_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition)
            .kind(),
        SketchConstraintDefinitionInput::HorizontalDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            second: SketchLocus::End(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            parameter: ParameterId::mint("creo:featdefs:parameter#917:42".to_string())
                .expect("identity grammar"),
        }
    );
    let mut incomplete_skamps = incidence_oriented_distance.clone();
    *incomplete_skamps
        .relations
        .as_mut()
        .expect("relations")
        .skamps
        .as_mut()
        .and_then(|table| table.header_mut())
        .expect("skamp header") = crate::feature::definitions::FeatureSolverTableHeader {
        declared_count: 2,
        entity_ref: 1,
        offset: 82,
    };
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &incomplete_skamps,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut conflicting_orientation = incidence_oriented_distance.clone();
    let mut vertical = conflicting_orientation
        .relations
        .as_ref()
        .expect("relations")
        .skamps()[0]
        .clone();
    vertical.id = 19;
    vertical.kind = 2;
    vertical.offset = 84;
    declared_solver_rows(
        &mut conflicting_orientation
            .relations
            .as_mut()
            .expect("relations")
            .skamps,
    )
    .push(vertical);
    conflicting_orientation
        .relations
        .as_mut()
        .expect("relations")
        .skamps
        .as_mut()
        .and_then(|table| table.header_mut())
        .expect("skamp header")
        .declared_count = 2;
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &conflicting_orientation,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native { .. }
    ));
    let mut solver_definition = distance_definition.clone();
    declared_solver_rows(
        &mut solver_definition
            .relations
            .as_mut()
            .expect("relations")
            .skamps,
    )
    .clear();
    assert_eq!(
        with_service_context(|ctx| resolved_section_points(ctx, &solver_definition))
            .expect("test section solve")
            .get(&2),
        Some(&[0.0, 5.0])
    );
    let mut incomplete_relations = solver_definition.clone();
    incomplete_relations
        .relations
        .as_mut()
        .expect("relations")
        .declared_count = 4;
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &incomplete_relations))
            .expect("test section solve")
            .contains_key(&2)
    );
    let mut equivalent_relation = solver_definition.clone();
    let duplicate = equivalent_relation
        .relations
        .as_ref()
        .expect("relations")
        .rows[0]
        .clone();
    equivalent_relation
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .push(duplicate);
    equivalent_relation
        .relations
        .as_mut()
        .expect("relations")
        .declared_count = 4;
    assert_eq!(
        with_service_context(|ctx| resolved_section_points(ctx, &equivalent_relation))
            .expect("test section solve")
            .get(&2),
        Some(&[0.0, 5.0])
    );
    let conflicting_relation = equivalent_relation
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .last_mut()
        .expect("duplicate relation");
    conflicting_relation.sign = 0xf6;
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &equivalent_relation))
            .expect("test section solve")
            .contains_key(&2)
    );
    let mut duplicate_identity = solver_definition.clone();
    let mut duplicate = duplicate_identity
        .segments
        .as_ref()
        .expect("segments")
        .rows
        .ordinary()
        .cloned()
        .collect::<Vec<_>>()[0]
        .clone();
    duplicate.offset = 500;
    duplicate_identity
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Ordinary(
            duplicate,
        ));
    synchronize_segment_count(&mut duplicate_identity);
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &duplicate_identity))
            .expect("test section solve")
            .contains_key(&2)
    );
    let mut duplicate_endpoint_segment = solver_definition;
    let mut duplicate = duplicate_endpoint_segment
        .segments
        .as_ref()
        .expect("segments")
        .rows
        .ordinary()
        .cloned()
        .collect::<Vec<_>>()[0]
        .clone();
    duplicate.external_id = 99;
    duplicate.offset = 501;
    duplicate_endpoint_segment
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Ordinary(
            duplicate,
        ));
    synchronize_segment_count(&mut duplicate_endpoint_segment);
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &duplicate_endpoint_segment))
            .expect("test section solve")
            .contains_key(&2)
    );
    let mut shared_vertex_definition = distance_definition.clone();
    let mut incident = shared_vertex_definition
        .segments
        .as_ref()
        .expect("segments")
        .rows
        .ordinary()
        .cloned()
        .collect::<Vec<_>>()[1]
        .clone();
    incident.external_id = 2;
    incident.kind = crate::feature::definitions::FeatureSegmentKind::Arc([9, 1]);
    shared_vertex_definition
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Ordinary(incident));
    synchronize_segment_count(&mut shared_vertex_definition);
    assert_eq!(
        *(with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &shared_vertex_definition,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition)
            .kind(),
        SketchConstraintDefinitionInput::VerticalDistance {
            first: SketchLocus::Start(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            second: SketchLocus::End(
                SketchEntityId::mint("creo:featdefs:sketch_entity#917:12".to_string())
                    .expect("valid test fixture")
            ),
            parameter: ParameterId::mint("creo:featdefs:parameter#917:42".to_string())
                .expect("identity grammar"),
        }
    );
    let mut duplicate_relation_id = distance_definition.clone();
    let mut duplicate = duplicate_relation_id
        .relations
        .as_ref()
        .expect("relations")
        .rows[0]
        .clone();
    duplicate.offset = 500;
    duplicate_relation_id
        .relations
        .as_mut()
        .expect("relations")
        .rows
        .push(duplicate);
    // Keep the table complete so duplicate identity, rather than a stale
    // allocation count, is the sole reason source-row ownership is ambiguous.
    duplicate_relation_id
        .relations
        .as_mut()
        .expect("relations")
        .declared_count = 4;
    assert!(
        crate::decode::feature_history::dimensions::feature_relation_table_complete(
            duplicate_relation_id.relations.as_ref().expect("relations")
        )
    );
    let duplicate_constraints = with_service_context(|ctx| {
        section_dimension_constraints(
            ctx,
            &duplicate_relation_id,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture"),
        )
    })
    .expect("test section solve");
    assert!(
        duplicate_constraints.is_empty(),
        "ambiguous source rows without uniquely owned operands or entities cannot form admitted Native constraints"
    );
    let retained_rows = &duplicate_relation_id
        .relations
        .as_ref()
        .expect("relations")
        .rows;
    assert_eq!(retained_rows.len(), 2);
    assert_eq!(
        retained_rows
            .iter()
            .map(|row| row.relation_id)
            .collect::<Vec<_>>(),
        vec![8, 8]
    );
    assert_eq!(
        retained_rows
            .iter()
            .map(|row| row.offset)
            .collect::<Vec<_>>(),
        vec![80, 500]
    );
    assert!(retained_rows
        .iter()
        .all(|row| row.operand_vectors.is_some()));
    let mut duplicate_measured_segment = distance_definition.clone();
    let duplicate = duplicate_measured_segment
        .segments
        .as_ref()
        .expect("segments")
        .rows
        .ordinary()
        .cloned()
        .collect::<Vec<_>>()[0]
        .clone();
    duplicate_measured_segment
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .insert(crate::feature::segment_rows::SegmentRow::Ordinary(
            duplicate,
        ));
    synchronize_segment_count(&mut duplicate_measured_segment);
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(ctx,
            &duplicate_measured_segment,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        )).expect("test section solve")[0]
            .0
            .definition.kind(),
        SketchConstraintDefinitionInput::Native {
            ref native_kind,
            ..
        } if native_kind == "creo:relation:0"
    ));
    duplicate_measured_segment
        .segments
        .as_mut()
        .expect("segments")
        .rows
        .edit_ordinary(|rows| {
            rows.last_mut().expect("duplicate").kind =
                crate::feature::definitions::FeatureSegmentKind::Line([8, 9]);
        });
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(ctx,
            &duplicate_measured_segment,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        )).expect("test section solve")[0]
            .0
            .definition.kind(),
        SketchConstraintDefinitionInput::Native {
            ref native_kind,
            ..
        } if native_kind == "creo:relation:0"
    ));
    let mut angular_distance = distance_definition.clone();
    angular_distance
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows[0]
        .dimension_type = 10;
    assert!(matches!(
        with_service_context(|ctx| section_dimension_constraints(
            ctx,
            &angular_distance,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture")
        ))
        .expect("test section solve")[0]
            .0
            .definition
            .kind(),
        SketchConstraintDefinitionInput::Native {
            ref native_kind,
            ..
        } if native_kind == "creo:relation:0"
    ));
    assert!(
        !with_service_context(|ctx| resolved_section_points(ctx, &angular_distance))
            .expect("test section solve")
            .contains_key(&2)
    );
    let mut duplicate_dimension = distance_definition.clone();
    let duplicate = duplicate_dimension
        .dimensions
        .as_ref()
        .expect("dimensions")
        .rows[0]
        .clone();
    duplicate_dimension
        .dimensions
        .as_mut()
        .expect("dimensions")
        .rows
        .push(duplicate);
    let duplicate_constraint = with_service_context(|ctx| {
        section_dimension_constraints(
            ctx,
            &duplicate_dimension,
            &SketchId::mint("creo:model:sketch#917").expect("valid test fixture"),
        )
    })
    .expect("test section solve");
    assert!(matches!(
        duplicate_constraint[0].0.definition.kind(),
        SketchConstraintDefinitionInput::Native {
            native_kind,
            native_properties,
            parameter: None,
            entities,
            operands,
            ..
        } if native_kind == "creo:relation:0"
            && entities.is_empty()
            && native_properties == &std::collections::BTreeMap::from([
                ("dimension_id".to_string(), "0".to_string()),
                ("sign".to_string(), "1".to_string()),
            ])
            && matches!(operands.as_slice(), [operand]
                if operand.native_kind == "relat_ptr"
                    && operand.object_index == Some(8)
                    && operand.field.is_none()
                    && operand.native_ref.as_deref() == Some("creo:featdefs:sketch#917"))
    ));
}

#[test]
fn unequal_axis_distances_reject_contradicting_parameter_bindings() {
    use crate::decode::sketch_transfer::constraints::section_dimension_constraints_with_losses;
    use crate::feature::definitions::{DimensionValue, FeatureSectionPoint};

    let sketch = SketchId::mint("creo:model:sketch#917").expect("sketch");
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
                assert!(matches!(
                    constraints[0].0.definition.kind(),
                    SketchConstraintDefinitionInput::Native {
                        parameter: None,
                        ..
                    }
                ));
            } else if horizontal {
                assert!(matches!(
                    constraints[0].0.definition.kind(),
                    SketchConstraintDefinitionInput::HorizontalDistance { .. }
                ));
            } else {
                assert!(matches!(
                    constraints[0].0.definition.kind(),
                    SketchConstraintDefinitionInput::VerticalDistance { .. }
                ));
            }
        }
    }
}
