// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::records::feature::patterns::{
    DesignRectangularPatternConstruction, DesignRectangularPatternConstructionWire,
    DesignRectangularPatternDirection,
};
use crate::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::features::geometry::FeatureDirection3;
use cadmpeg_ir::features::patterns::{LinearPatternDirection, PatternKind};
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::PositiveLength;

fn project(operation: &LegacyOperation, scope: &DesignParameterScope) -> Option<FeatureOperation> {
    super::project(operation, scope, &mut Vec::new())
}

fn scope(
    counts: [u32; 2],
    distances: [f64; 2],
    distance_type: u32,
    symmetric: bool,
) -> DesignParameterScope {
    let directions = counts
        .into_iter()
        .zip(distances)
        .enumerate()
        .filter(|(_, (count, distance))| *count > 1 && *distance != 0.0)
        .map(|(axis, _)| DesignRectangularPatternDirection {
            record_index: if axis == 0 { 20 } else { 30 },
            selection_record_index: if axis == 0 { 23 } else { 33 },
            selection_kind: 8,
            distance_type,
            origin: crate::test_support::reals([0.0; 3]),
            origin_offset: 25,
            displacement: crate::test_support::reals(if axis == 0 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            }),
            displacement_offset: 49,
        })
        .collect();
    let construction =
        DesignRectangularPatternConstruction::try_from(DesignRectangularPatternConstructionWire {
            u_count: counts[0],
            v_count: counts[1],
            u_extent: distances[0],
            v_extent: distances[1],
            owner_record_indices: [11, 12, 13, 14],
            value_offsets: [100, 108, 116, 124],
            instances: None,
            instance_search_cap: None,
            directions,
            secondary_direction: None,
            distribution: Some(
                json::from_value(cadmpeg_core::json!({
                    "record_index": 15,
                    "symmetric": { "value": symmetric, "offset": 109 },
                    "symmetric_two": { "value": false, "offset": 110 },
                    "total_extent": { "value": distance_type != 7, "offset": 158 },
                    "compute_option": { "value": 2, "offset": 146 },
                    "seed_kind": { "value": 1, "offset": 150 },
                    "body_references": { "value": 0, "offset": 134 },
                    "untyped_body_references": 0,
                    "suppressed": { "value": [], "offset": 162 }
                }))
                .unwrap(),
            ),
        })
        .unwrap();
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::RPattern,
        10,
    );
    let DesignScopePayloadMut::RPattern(slot) = scope.payload_mut() else {
        panic!("rectangular pattern scope");
    };
    *slot = Some(construction);
    scope
}

fn operation(
    direction: Option<Vector3>,
    second: Option<LinearPatternDirection>,
    symmetric: bool,
) -> LegacyOperation {
    operation_with_count(direction, 3, second, symmetric)
}

fn operation_with_count(
    direction: Option<Vector3>,
    count: u32,
    second: Option<LinearPatternDirection>,
    symmetric: bool,
) -> LegacyOperation {
    LegacyOperation::Pattern {
        seeds: vec![PatternSeed::Feature(
            FeatureId::mint("f3d:model:feature#seed").unwrap(),
        )],
        pattern: PatternKind::new(PatternTransform::Linear {
            direction: direction.map(|value| FeatureDirection3::new(value).unwrap()),
            spacing: PositiveLength::new(5.0).unwrap(),
            count,
            second,
            omitted_instances: Vec::new(),
            symmetric,
        })
        .unwrap(),
    }
}

fn linear(operation: FeatureOperation) -> (LinearRun, Option<LinearRun>) {
    let FeatureOperation::Pattern(pattern) = operation else {
        panic!("typed pattern");
    };
    let PatternSeeds::Features { features, .. } = pattern.seeds else {
        panic!("feature seeds");
    };
    let Picks::Named(picks) = features.picks else {
        panic!("named feature seeds");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::FeatureResult(FeatureId::mint("f3d:model:feature#seed").unwrap())
    );
    let PatternLayout::Linear(LinearLayout {
        first,
        second,
        seed_only,
    }) = pattern.layout
    else {
        panic!("linear layout");
    };
    assert_eq!(seed_only.is_some(), second.is_some());
    (first, second)
}

#[test]
fn pattern_runs_bind_their_native_owners_and_type_counts_as_integers() {
    use cadmpeg_ir::features::parameters::ParameterValue as LegacyValue;
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::{BTreeSet, HashMap};
    let scope = scope([3, 2], [1.5, -1.0], 8, false);
    let feature = FeatureId::mint("f3d:model:feature#pattern").unwrap();
    let stream = crate::ids::native_stream(&scope.id).unwrap();
    let mut places = HashMap::new();
    let mut legacy = Vec::new();
    for (ordinal, value) in [4.0, 2.0, 18.0, -10.0].into_iter().enumerate() {
        let key = format!("p{ordinal}");
        let raw = if ordinal < 2 { value } else { value / 10.0 };
        let value = if ordinal < 2 {
            LegacyValue::Real(FiniteReal::new(value).unwrap())
        } else {
            LegacyValue::Length(Length::new(value).unwrap())
        };
        let mut parameter = super::super::tests::parameter(
            &key,
            Some(feature.as_str()),
            &value_string(ordinal),
            Some(value),
            &[],
            &[],
        );
        parameter.native_ref = Some(format!("{stream}:design-parameter#{key}"));
        places.insert(
            parameter.native_ref.clone().unwrap(),
            OwnerPlace {
                list: (stream.to_owned(), scope.record_index),
                ordinal: u32::try_from(ordinal).unwrap(),
                owner_index: 11 + u32::try_from(ordinal).unwrap(),
                evaluated: FiniteReal::new(raw).unwrap(),
            },
        );
        legacy.push(parameter);
    }
    let mut parameters = super::super::parameters::project(
        &legacy,
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([feature.as_str()]),
        &mut Vec::new(),
    );
    let mut projected = project(
        &operation(
            Some(Vector3::new(1.0, 0.0, 0.0)),
            Some(LinearPatternDirection {
                direction: FeatureDirection3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap(),
                spacing: PositiveLength::new(10.0).unwrap(),
                count: 2,
                symmetric: false,
            }),
            false,
        ),
        &scope,
    )
    .unwrap();
    let mut ambiguous = parameters.clone();
    let mut duplicate = ambiguous[0].clone();
    duplicate.id =
        cadmpeg_ir::features::ParameterId::mint("f3d:model:parameter#duplicate").unwrap();
    ambiguous.push(duplicate);
    let mut ambiguous_operation = projected.clone();
    bind(
        &feature,
        &mut ambiguous_operation,
        &scope,
        &mut ambiguous,
        &places,
    );
    let (first, _) = linear(ambiguous_operation);
    assert!(matches!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            ..
        }
    ));
    bind(&feature, &mut projected, &scope, &mut parameters, &places);
    assert_eq!(parameters[0].kind, ValueKind::Integer);
    assert_eq!(parameters[0].value, Some(ParameterValue::Integer(4)));
    let (first, second) = linear(projected);
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(parameters[0].id.clone())),
            span: Some(Dimension::Parameter(parameters[2].id.clone()))
        }
    );
    assert_eq!(
        second.unwrap().run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(parameters[1].id.clone())),
            span: Some(Dimension::Negated(parameters[3].id.clone()))
        }
    );
}

fn value_string(ordinal: usize) -> String {
    ["4", "2", "18 mm", "-10 mm"][ordinal].to_owned()
}

#[test]
fn circular_pattern_count_keeps_its_integer_kind() {
    use crate::records::feature::patterns::{
        DesignCircularPatternAxis, DesignCircularPatternConstruction,
    };
    use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, OperationFamily};
    use cadmpeg_ir::features::parameters::ParameterValue as LegacyValue;
    use cadmpeg_ir::scalar::{FiniteReal, PositiveAngle};
    use std::collections::{BTreeSet, HashMap};
    let mut scope = DesignParameterScope::empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::CPattern,
        10,
    );
    let DesignScopePayloadMut::CPattern(slot) = scope.payload_mut() else {
        panic!("circular pattern")
    };
    *slot = Some(DesignCircularPatternConstruction {
        count: std::num::NonZeroU32::new(3).unwrap(),
        count_record_index: 11,
        count_offset: 0,
        angle: PositiveAngle::new(std::f64::consts::TAU).unwrap(),
        angle_record_index: 12,
        angle_offset: 0,
        axis: DesignCircularPatternAxis::Inline {
            origin: crate::test_support::reals([0.0; 3]),
            origin_offset: 0,
            direction: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            direction_offset: 0,
        },
        axis_record_index: 13,
        selection_record_index: 14,
        axis_separator_flag_offset: None,
        symmetric: None,
        suppressed: None,
    });
    let feature_id = FeatureId::mint("f3d:model:feature#circular").unwrap();
    let stream = crate::ids::native_stream(&scope.id).unwrap();
    let mut row = super::super::tests::parameter(
        "count",
        Some(feature_id.as_str()),
        "3",
        Some(LegacyValue::Real(FiniteReal::new(3.0).unwrap())),
        &[],
        &[],
    );
    row.native_ref = Some(format!("{stream}:design-parameter#count"));
    let places = HashMap::from([(
        row.native_ref.clone().unwrap(),
        OwnerPlace {
            list: (stream.to_owned(), 10),
            ordinal: 0,
            owner_index: 11,
            evaluated: FiniteReal::new(3.0).unwrap(),
        },
    )]);
    let mut parameters = super::super::parameters::project(
        &[row],
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([feature_id.as_str()]),
        &mut Vec::new(),
    );
    let feature = Feature {
        unstated: None,
        id: feature_id,
        name: None,
        suppressed: None,
        definition: FeatureDefinition {
            operation: FeatureOperation::unresolved(OperationFamily::Pattern),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        native_ref: Some(scope.id.clone()),
    };
    bind_all(&mut [feature], &[scope], &mut parameters, &places);
    assert_eq!(parameters[0].kind, ValueKind::Integer);
    assert_eq!(parameters[0].value, Some(ParameterValue::Integer(3)));
}

#[test]
fn two_directions_keep_their_source_spans_and_resolved_axes() {
    let scope = scope([3, 2], [1.5, -1.0], 8, false);
    let operation = operation(
        Some(Vector3::new(1.0, 0.0, 0.0)),
        Some(LinearPatternDirection {
            direction: FeatureDirection3::new(Vector3::new(0.0, -1.0, 0.0)).unwrap(),
            spacing: PositiveLength::new(10.0).unwrap(),
            count: 2,
            symmetric: false,
        }),
        false,
    );
    let (first, second) = linear(project(&operation, &scope).unwrap());
    assert_eq!(
        first.direction.resolved,
        UnitVector3::new(Vector3::new(1.0, 0.0, 0.0))
    );
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            span: Some(Dimension::Literal(Length::new(15.0).unwrap()))
        }
    );
    let second = second.unwrap();
    assert_eq!(
        second.direction.resolved,
        UnitVector3::new(Vector3::new(0.0, -1.0, 0.0))
    );
    assert_eq!(
        second.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(2)),
            span: Some(Dimension::Literal(Length::new(10.0).unwrap()))
        }
    );
    assert_eq!(first.direction.inputs.len(), 1);
    assert_eq!(second.direction.inputs.len(), 1);
}

#[test]
fn an_inactive_u_direction_keeps_its_run_before_v() {
    let scope = scope([1, 3], [1.0, 2.0], 7, false);
    let operation = operation(Some(Vector3::new(0.0, 1.0, 0.0)), None, false);
    let (first, second) = linear(project(&operation, &scope).unwrap());
    assert_eq!(first.direction.resolved, None);
    assert!(matches!(
        first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(1)),
            ..
        }
    ));
    let second = second.unwrap();
    assert_eq!(
        second.direction.resolved,
        UnitVector3::new(Vector3::new(0.0, 1.0, 0.0))
    );
    assert_eq!(
        second.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            pitch: Some(Dimension::Literal(Length::new(20.0).unwrap()))
        }
    );
}

#[test]
fn a_one_sided_distribution_states_one_side() {
    let scope = scope([3, 1], [2.0, 0.0], 8, false);
    let operation = operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, false);
    let (first, _) = linear(project(&operation, &scope).unwrap());
    assert_eq!(first.run.sides, Some(RunSides::One));
}

#[test]
fn a_symmetric_extent_keeps_the_total_count_and_per_side_span() {
    let scope = scope([3, 1], [2.0, 0.0], 8, true);
    let operation = operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, true);
    let (first, _) = linear(project(&operation, &scope).unwrap());
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            span: Some(Dimension::Literal(Length::new(20.0).unwrap()))
        }
    );
    assert_eq!(
        first.run.sides,
        Some(RunSides::Symmetric {
            count: Some(SymmetricMeasure::Total),
            extent: Some(SymmetricMeasure::PerSide)
        })
    );
}

#[test]
fn an_unresolved_direction_keeps_the_native_operation() {
    let scope = scope([3, 1], [1.0, 0.0], 8, false);
    assert!(project(&operation(None, None, false), &scope).is_none());
}

#[test]
fn a_count_mismatch_keeps_the_native_operation() {
    let scope = scope([4, 1], [1.0, 0.0], 8, false);
    assert!(project(
        &operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, false),
        &scope
    )
    .is_none());
}

#[test]
fn an_unread_distribution_keeps_the_known_run_and_charges_a_pinned_loss() {
    let mut scope = scope([3, 1], [1.0, 0.0], 8, false);
    let DesignScopePayloadMut::RPattern(Some(construction)) = scope.payload_mut() else {
        panic!("rectangular pattern");
    };
    construction.set_distribution(None);
    let mut losses = Vec::new();
    let (first, _) = linear(
        super::project(
            &operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, false),
            &scope,
            &mut losses,
        )
        .unwrap(),
    );
    assert_eq!(first.run.sides, None);
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            span: Some(Dimension::Literal(Length::new(10.0).unwrap())),
        }
    );
    assert!(losses
        .iter()
        .any(|loss| loss.code == F3dLossCode::FeatureRectangularPatternDesignNative.kind()));
}

#[test]
fn an_unread_inactive_direction_charges_a_pinned_loss_and_keeps_both_runs() {
    let scope = scope([3, 1], [1.0, 0.0], 8, false);
    let mut losses = Vec::new();
    let projected = super::project(
        &operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, false),
        &scope,
        &mut losses,
    )
    .unwrap();
    let (_, second) = linear(projected);
    let second = second.unwrap();
    assert_eq!(second.direction.resolved, None);
    assert_eq!(
        second.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(1)),
            span: Some(Dimension::Literal(Length::new(0.0).unwrap())),
        }
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        F3dLossCode::FeatureRectangularPatternDesignNative.kind()
    );
}

#[test]
fn face_and_body_seed_groups_keep_their_native_selections_beside_the_typed_layout() {
    use cadmpeg_ir::features::selections::{BodySelection, FaceSelection};
    let scope = scope([3, 1], [1.0, 0.0], 8, false);
    for seed in [
        PatternSeed::Faces(FaceSelection::Native("f3d:seed-group#1".into())),
        PatternSeed::Bodies(BodySelection::Native("f3d:seed-group#1".into())),
    ] {
        let mut operation = operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, false);
        let LegacyOperation::Pattern { seeds, .. } = &mut operation else {
            panic!("legacy pattern");
        };
        *seeds = vec![seed];
        let mut losses = Vec::new();
        let FeatureOperation::Pattern(pattern) =
            super::project(&operation, &scope, &mut losses).unwrap()
        else {
            panic!("typed pattern");
        };
        let selection = match &pattern.seeds {
            PatternSeeds::Faces(faces) => faces,
            PatternSeeds::Bodies { bodies, join } => {
                assert_eq!(*join, None);
                bodies
            }
            PatternSeeds::Features { .. } => panic!("geometric seeds"),
        };
        let Picks::Named(picks) = &selection.picks else {
            panic!("native selection");
        };
        assert_eq!(
            picks.as_slice()[0].native.as_ref().unwrap().value,
            NativeNameValue::Text(cadmpeg_core::nonblank_literal!("f3d:seed-group#1"))
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureRectangularPatternDesignNative.kind()));
    }
}

#[test]
fn a_pitch_run_states_no_symmetric_extent() {
    let scope = scope([3, 1], [2.0, 0.0], 7, true);
    let operation = operation(Some(Vector3::new(1.0, 0.0, 0.0)), None, true);
    let (first, _) = linear(project(&operation, &scope).unwrap());
    assert!(matches!(first.run.spacing, Spacing::Pitch { .. }));
    assert_eq!(
        first.run.sides,
        Some(RunSides::Symmetric {
            count: Some(SymmetricMeasure::Total),
            extent: None
        })
    );
}

#[test]
fn a_direction_two_only_pattern_projects_from_the_two_run_definition() {
    let scope = scope([1, 3], [1.0, 2.0], 7, false);
    let second = LinearPatternDirection {
        direction: FeatureDirection3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
        spacing: PositiveLength::new(5.0).unwrap(),
        count: 3,
        symmetric: false,
    };
    let operation = operation_with_count(Some(Vector3::new(1.0, 0.0, 0.0)), 1, Some(second), false);
    let (first, second) = linear(project(&operation, &scope).unwrap());
    assert!(matches!(
        first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(1)),
            ..
        }
    ));
    let second = second.unwrap();
    assert_eq!(
        second.direction.resolved,
        UnitVector3::new(Vector3::new(0.0, 1.0, 0.0))
    );
    assert!(matches!(
        second.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            ..
        }
    ));
}
