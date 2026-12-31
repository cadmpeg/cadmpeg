// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::design_v11::body::tests::{
    entity, group, names, occurrence, reference, scope_at, Document,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::serde_erase::json;
use cadmpeg_f3d_native::records::feature::patterns::{
    DesignPatternAxisEntity, DesignRectangularPatternConstruction,
    DesignRectangularPatternConstructionWire, DesignRectangularPatternDirection,
};
use cadmpeg_f3d_native::records::feature::scope::{DesignFeatureKind, DesignScopePayloadMut};
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{InstanceChange, PatternInstances};
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::Vector3;

mod named_direction;

fn scope(
    counts: [u32; 2],
    distances: [f64; 2],
    entity_kind: u32,
    symmetric: bool,
) -> DesignParameterScope {
    scope_with(counts, distances, entity_kind, symmetric, |_, _| {})
}

fn scope_with(
    counts: [u32; 2],
    distances: [f64; 2],
    entity_kind: u32,
    symmetric: bool,
    edit: impl Fn(usize, &mut DesignRectangularPatternDirection),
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
            entity_kind,
            origin: crate::test_support::reals([0.0; 3]),
            origin_offset: 25,
            displacement: crate::test_support::reals(if axis == 0 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            }),
            displacement_offset: 49,
            selection_entity: None,
        })
        .enumerate()
        .map(|(axis, mut direction)| {
            edit(axis, &mut direction);
            direction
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
                    "total_extent": { "value": entity_kind != 7, "offset": 158 },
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
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::RPattern,
        10,
    )
    .unwrap();
    let DesignScopePayloadMut::RPattern(slot) = scope.payload_mut() else {
        panic!("rectangular pattern scope");
    };
    *slot = Some(construction);
    scope
}

fn document(scope: DesignParameterScope) -> Document {
    let seed = {
        let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
        seed.try_edit(|draft| draft.history_state_id = Some(3))
            .unwrap();
        seed
    };
    Document::new([scope, seed])
        .groups([group(0, 100, &[101], DesignOperandRole::BODIES_A)])
        .entities([entity(101, 40, None)])
}

fn linear(operation: &FeatureOperation) -> (&LinearRun, &LinearRun) {
    let FeatureOperation::Pattern(pattern) = operation else {
        panic!("typed pattern");
    };
    let PatternSeeds::Features { features, method } = &pattern.seeds else {
        panic!("feature seeds");
    };
    assert_eq!(*method, Some(PatternMethod::Adjust { against: None }));
    assert_eq!(names(features), [40]);
    let PatternLayout::Linear(LinearLayout {
        first,
        second: Some(second),
        seed_only,
    }) = &pattern.layout
    else {
        panic!("linear layout");
    };
    assert_eq!(*seed_only, Some(Dimension::Literal(false)));
    (first, second)
}

#[test]
fn pattern_runs_bind_their_native_owners_and_type_counts_as_integers() {
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    let scope = scope([3, 2], [1.5, -1.0], 8, false);
    let feature = crate::record_ids::neutral_feature_id(&scope);
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap();
    let mut places = HashMap::new();
    let mut legacy = Vec::new();
    for (ordinal, value) in [3.0, 2.0, 15.0, -10.0].into_iter().enumerate() {
        let key = format!("p{ordinal}");
        let raw = if ordinal < 2 { value } else { value / 10.0 };
        let unit = if ordinal < 2 { "" } else { "mm" };
        let mut parameter = super::super::tests::parameter(
            &key,
            Some(feature.as_str()),
            &value_string(ordinal),
            unit,
            raw,
        );
        parameter.record = format!("{stream}:design-parameter#{key}");
        places.insert(
            parameter.record.clone(),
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
    places
        .get_mut(parameters[0].native_ref.as_ref().unwrap().as_str())
        .unwrap()
        .ordinal = 4;
    let mut document = document(scope);
    let feature = pattern_feature(feature);
    type_counts(
        &[feature],
        &document.records.design_parameter_scopes,
        &mut parameters,
        &places,
    );
    assert_eq!(parameters[0].kind, Some(ValueKind::Integer));
    assert_eq!(parameters[0].value, Some(ParameterValue::Integer(3)));
    document.parameters.clone_from(&parameters);
    document.places = places;
    let stated = document.stated();
    let (first, second) = linear(&stated.operation);
    assert_eq!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(parameters[0].id.clone())),
            span: Some(Dimension::Parameter(parameters[2].id.clone()))
        }
    );
    assert_eq!(
        second.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Parameter(parameters[1].id.clone())),
            span: Some(Dimension::Negated(parameters[3].id.clone()))
        }
    );
    let dimension = json::to_value(&first.run.spacing).unwrap()["value"]["count"].clone();
    let mut edited = cadmpeg_core::json!({"design": {"parameters": parameters}});
    assert_eq!(
        crate::test_support::design_facts::scalar(&edited, &dimension),
        3.0
    );
    edited["design"]["parameters"][0]["value"]["value"] = cadmpeg_core::json!(5);
    assert_eq!(
        crate::test_support::design_facts::scalar(&edited, &dimension),
        5.0
    );
    let mut duplicate = parameters[0].clone();
    duplicate.id =
        cadmpeg_ir::design::ids::ParameterId::mint("f3d:model:parameter#duplicate").unwrap();
    document.parameters.push(duplicate);
    let stated = document.stated();
    let (first, _) = linear(&stated.operation);
    assert!(matches!(
        first.run.spacing,
        Spacing::Span {
            count: Some(Dimension::Literal(3)),
            ..
        }
    ));
}

fn pattern_feature(id: FeatureId) -> Feature {
    use cadmpeg_ir::design::feature::{FeatureDefinition, OperationFamily};
    Feature {
        native_ref: cadmpeg_ir::native::native_record_id(
            "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        ),
        ..Feature::new(
            id,
            FeatureDefinition::new(FeatureOperation::unresolved(OperationFamily::Pattern)),
        )
    }
}

fn value_string(ordinal: usize) -> String {
    ["3", "2", "15 mm", "-10 mm"][ordinal].to_owned()
}

#[test]
fn circular_pattern_count_keeps_its_integer_kind() {
    use cadmpeg_f3d_native::records::feature::patterns::{
        DesignCircularPatternAxis, DesignCircularPatternConstruction,
    };
    use cadmpeg_ir::scalar::{FiniteReal, NonZeroAngle};
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    let mut scope = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::CPattern,
        10,
    )
    .unwrap();
    let DesignScopePayloadMut::CPattern(slot) = scope.payload_mut() else {
        panic!("circular pattern")
    };
    *slot = Some(DesignCircularPatternConstruction {
        axis_entity: None,
        count: std::num::NonZeroU32::new(3).unwrap(),
        count_record_index: 11,
        count_offset: 0,
        angle: NonZeroAngle::new(std::f64::consts::TAU).unwrap(),
        angle_record_index: 12,
        angle_offset: 0,
        axis: DesignCircularPatternAxis::Inline {
            origin: crate::test_support::reals([0.0; 3]),
            origin_offset: 0,
            direction: UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
            direction_offset: 0,
            entity_kind: None,
            record_length: None,
        },
        axis_record_index: 13,
        selection_record_index: 14,
        axis_separator_flag_offset: None,
        symmetric: None,
        suppressed: None,
        compute_option: None,
        seed_kind: None,
    });
    let feature_id = FeatureId::mint("f3d:model:feature#circular").unwrap();
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap();
    let mut row = super::super::tests::parameter("count", Some(feature_id.as_str()), "3", "", 3.0);
    row.record = format!("{stream}:design-parameter#count");
    let places = HashMap::from([(
        row.record.clone(),
        OwnerPlace {
            list: (stream.to_owned(), 10),
            ordinal: 0,
            owner_index: 11,
            evaluated: FiniteReal::new(3.0).unwrap(),
        },
    )]);
    let parameters = super::super::parameters::project(
        &[row],
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([feature_id.as_str()]),
        &mut Vec::new(),
    );
    for ordinal in [0, 2] {
        let mut places = places.clone();
        places
            .get_mut(parameters[0].native_ref.as_ref().unwrap().as_str())
            .unwrap()
            .ordinal = ordinal;
        let mut parameters = parameters.clone();
        type_counts(
            &[pattern_feature(feature_id.clone())],
            &[scope.clone()],
            &mut parameters,
            &places,
        );
        assert_eq!(parameters[0].kind, Some(ValueKind::Integer));
        assert_eq!(parameters[0].value, Some(ParameterValue::Integer(3)));
    }
}

#[test]
fn a_sketch_circular_pattern_types_its_count_as_an_integer() {
    use crate::design::sketches::{
        CircularStep, SketchCircularPattern, SketchCircularPatternInstance, SketchConstraint,
        SketchConstraintDefinition, Sketches,
    };
    use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::scalar::{Angle, FiniteReal, NonZeroAngle};
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    let feature_id = FeatureId::mint("f3d:model:feature#sketch").unwrap();
    let stream = "f3d:Design/BulkStream.dat";
    let mut row = super::super::tests::parameter("count", Some(feature_id.as_str()), "4", "", 4.0);
    row.record = format!("{stream}:design-parameter#count");
    let places = HashMap::from([(
        row.record.clone(),
        OwnerPlace {
            list: (stream.to_owned(), 10),
            ordinal: 0,
            owner_index: 11,
            evaluated: FiniteReal::new(4.0).unwrap(),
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
    let entity =
        |key: &str| SketchEntityId::mint(format!("f3d:model:sketch-entity#{key}")).unwrap();
    let sketches = Sketches {
        constraints: vec![SketchConstraint {
            id: SketchConstraintId::mint("f3d:model:sketch-constraint#pattern").unwrap(),
            sketch: SketchId::mint("f3d:model:sketch#1").unwrap(),
            definition: SketchConstraintDefinition::CircularPattern {
                pattern: SketchCircularPattern {
                    center: entity("center"),
                    angle: Angle::FULL_TURN,
                    step: CircularStep::PerInstance,
                    angle_parameter: None,
                    count_parameter: Some(parameters[0].id.clone()),
                    seed: vec![entity("seed")],
                    instances: vec![SketchCircularPatternInstance {
                        angle: NonZeroAngle::new(std::f64::consts::PI).unwrap(),
                        entities: vec![entity("copy")],
                    }],
                },
            },
            driving: None,
            native_ref: None,
        }],
        ..Sketches::default()
    };
    type_sketch_counts(&sketches, &mut parameters, &places);
    assert_eq!(parameters[0].kind, Some(ValueKind::Integer));
    assert_eq!(parameters[0].value, Some(ParameterValue::Integer(4)));
}

fn direction_targets(
    identities: [Option<u64>; 2],
    kind: u32,
    entities: Vec<
        cadmpeg_f3d_native::records::topology::entity_selection::DesignEntitySelectionOperand,
    >,
) -> ([PickTarget; 2], bool, bool) {
    use crate::design_v11::body::tests::picks;
    use crate::test_support::origin_types::{component_row, origin_design_types};
    use cadmpeg_f3d_native::records::identity::Located;
    let scope = scope_with([3, 2], [1.5, -1.0], 8, false, |axis, direction| {
        direction.selection_kind = kind;
        direction.selection_entity = identities[axis].map(|value| DesignPatternAxisEntity {
            identity: Located { value, offset: 0 },
            curve: None,
            curve_secondary: None,
        });
    });
    let mut document = document(scope).entities(entities);
    document.records.design_types = origin_design_types("f3d:Design/MetaStream.dat", 40);
    document
        .records
        .design_types
        .push(component_row("f3d:Design/MetaStream.dat", [1]));
    let stated = document.stated();
    let (first, second) = linear(&stated.operation);
    let target = |run: &LinearRun| picks(reference(&run.direction.inputs[0]))[0].target.clone();
    (
        [target(first), target(second)],
        stated.native("layout"),
        stated.noted(F3dLossCode::FeatureRectangularPatternDirectionRecordDisagrees),
    )
}

#[test]
fn a_direction_selection_that_names_an_origin_axis_picks_that_axis() {
    let axis = |entity| PickTarget::Principal {
        entity,
        container: None,
    };
    let native = || PickTarget::Native { within: None };
    let targets = |identities, kind| direction_targets(identities, kind, Vec::new());
    assert_eq!(
        targets([Some(40), Some(41)], 8),
        (
            [axis(PrincipalEntity::XAxis), axis(PrincipalEntity::YAxis)],
            false,
            false
        )
    );
    assert_eq!(
        targets([None, None], 8),
        ([native(), native()], true, false)
    );
    assert_eq!(
        targets([Some(42), Some(41)], 8),
        ([native(), axis(PrincipalEntity::YAxis)], true, true)
    );
    assert_eq!(
        targets([Some(43), Some(39)], 8),
        ([native(), native()], true, false)
    );
    assert_eq!(
        targets([Some(40), Some(41)], 16),
        targets([Some(40), Some(41)], 8)
    );
    let named = |identities| {
        direction_targets(
            identities,
            8,
            vec![crate::design_v11::body::tests::entity(23, 43, None)],
        )
    };
    assert_eq!(
        named([Some(40), Some(41)]),
        (
            [axis(PrincipalEntity::XyPlane), axis(PrincipalEntity::YAxis)],
            false,
            false
        )
    );
    assert_eq!(
        named([Some(42), Some(41)]),
        (
            [axis(PrincipalEntity::XyPlane), axis(PrincipalEntity::YAxis)],
            false,
            false
        )
    );
}

#[test]
fn a_symmetric_extent_keeps_the_total_count_and_per_side_span() {
    let stated = document(scope([3, 1], [2.0, 0.0], 8, true)).stated();
    let (first, _) = linear(&stated.operation);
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

fn stored(scope: &mut DesignParameterScope) -> &mut DesignRectangularPatternConstruction {
    let DesignScopePayloadMut::RPattern(Some(construction)) = scope.payload_mut() else {
        panic!("rectangular pattern");
    };
    construction
}

#[test]
fn an_unread_distribution_keeps_the_known_run_under_the_mark() {
    let mut scope = scope([3, 1], [1.0, 0.0], 8, false);
    stored(&mut scope).set_distribution(None);
    let stated = document(scope).stated();
    assert!(stated.noted(F3dLossCode::FeatureRectangularPatternDistanceFormAssumed));
    assert!(stated.marked && stated.lost("the sides of the runs"));
    assert!(stated.lost("the Compute option"));
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("typed pattern");
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear layout");
    };
    assert_eq!(layout.first.run.sides, None);
    assert_eq!(
        layout.first.run.spacing,
        Spacing::Pitch {
            count: Some(Dimension::Literal(3)),
            pitch: Some(Dimension::Literal(Length::new(10.0).unwrap())),
        }
    );
}

#[test]
fn a_distance_without_distribution_is_charged_once_for_both_runs() {
    for entity_kind in [7, 8, 10] {
        let mut scope = scope([3, 3], [1.0, 1.0], entity_kind, false);
        stored(&mut scope).set_distribution(None);
        let stated = document(scope).stated();
        assert_eq!(
            stated
                .losses
                .iter()
                .filter(|loss| loss.code
                    == F3dLossCode::FeatureRectangularPatternDistanceFormAssumed.kind())
                .count(),
            1
        );
    }
}

fn skipped(counts: [u32; 2], symmetric: bool, keys: Vec<u32>) -> Vec<Vec<i32>> {
    let mut scope = scope(counts, [1.0, 1.0], 8, symmetric);
    let construction = stored(&mut scope);
    let mut distribution = construction.distribution().unwrap().clone();
    distribution.suppressed.value = keys;
    construction.set_distribution(Some(distribution));
    let stated = document(scope).stated();
    assert!(stated.complete());
    let FeatureOperation::Pattern(pattern) = stated.operation else {
        panic!("typed pattern");
    };
    let PatternInstances::Implicit(instances) = pattern.instances else {
        panic!("implicit instances");
    };
    instances
        .into_iter()
        .map(|instance| {
            assert_eq!(instance.change, InstanceChange::Skipped);
            instance.index.0
        })
        .collect()
}

#[test]
fn a_suppressed_instance_is_skipped_at_its_steps_from_the_seed() {
    assert_eq!(skipped([3, 3], false, vec![5, 13]), [[1, 1], [2, 2]]);
    assert_eq!(skipped([3, 3], true, vec![5, 13]), [[1, 1], [-1, 2]]);
}

#[test]
fn face_and_body_seed_groups_name_their_operand_records() {
    for role in [DesignOperandRole::BODIES_A, DesignOperandRole::BODIES_B] {
        let stated = Document::new([scope([3, 1], [1.0, 0.0], 8, false)])
            .groups([group(0, 100, &[101, 102], role)])
            .stated();
        assert!(stated.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
        assert!(!stated.marked);
        let FeatureOperation::Pattern(pattern) = &stated.operation else {
            panic!("typed pattern");
        };
        let option = cadmpeg_ir::codec_name!("f3d:compute_option");
        let stored = NativeOption::Integer(Dimension::Literal(2));
        match &pattern.seeds {
            PatternSeeds::Faces(faces) => {
                assert_eq!(names(faces), [101, 102]);
                assert_eq!(pattern.native_options[&option], stored);
                assert!(!pattern.source_settings.contains_key(&option));
                assert!(stated.native("f3d:compute_option"));
            }
            PatternSeeds::Bodies { bodies, join } => {
                assert_eq!(*join, None);
                assert_eq!(pattern.source_settings[&option], stored);
                assert!(!pattern.native_options.contains_key(&option));
                assert!(!stated.native("f3d:compute_option"));
                assert_eq!(names(bodies), [101, 102]);
            }
            PatternSeeds::Features { .. } => panic!("geometric seeds"),
        }
    }
}

fn component_instances(offsets: [f64; 3]) -> DesignRectangularPatternInstances {
    let x = |offset: f64| {
        cadmpeg_core::json!([
            [1.0, 0.0, 0.0, offset],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0]
        ])
    };
    json::from_value(cadmpeg_core::json!({
        "record_indices": [41, 42, 43],
        "transforms": offsets.map(x),
        "transform_offsets": [0, 128, 256],
        "component_occurrences": {
            "component_guid": "11111111-2222-4333-8444-555555555555",
            "seed_occurrence_guid": "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee0",
            "generated_occurrence_guids": [
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee1",
                "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee2"
            ]
        }
    }))
    .unwrap()
}

#[test]
fn the_frames_of_a_component_pattern_show_the_sides_of_its_run() {
    for (last, sided, second) in [
        (1.0, RunSides::One, 2),
        (
            -0.5,
            RunSides::Symmetric {
                count: Some(SymmetricMeasure::Total),
                extent: Some(SymmetricMeasure::PerSide),
            },
            -1,
        ),
    ] {
        let mut scope = scope([3, 1], [1.0, 0.0], 8, false);
        let construction = stored(&mut scope);
        construction.set_distribution(None);
        construction
            .try_set_instances(Some(component_instances([0.0, 0.5, last])))
            .unwrap();
        scope.placed_occurrences = Some(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences {
                occurrences: ["seed", "a", "b"].map(occurrence).to_vec(),
                unjoined: Vec::new(),
                mirror_seed: None,
            },
        );
        let stated = document(scope).occurrences(&["seed", "a", "b"]).stated();
        let FeatureOperation::ComponentPattern(ref pattern) = stated.operation else {
            panic!("component pattern");
        };
        assert_eq!(
            pattern
                .instances
                .iter()
                .map(|instance| instance.index.0.clone())
                .collect::<Vec<_>>(),
            [vec![1, 0], vec![second, 0]]
        );
        let PatternLayout::Linear(layout) = &pattern.layout else {
            panic!("linear layout");
        };
        assert_eq!(layout.first.run.sides, Some(sided));
        assert_eq!(
            layout.first.direction.resolved,
            UnitVector3::new(Vector3::new(1.0, 0.0, 0.0))
        );
        assert!(
            !stated.lost("the sides of the runs"),
            "unexpected unread sides loss when generated instances settled sides: {:?}",
            stated.losses
        );
        assert!(stated.marked && stated.lost("the Compute option"));
        assert!(pattern.native_options.is_empty());
    }
}

#[test]
fn the_frames_of_a_body_pattern_show_its_sides_and_not_its_compute_option() {
    let mut scope = scope([3, 1], [1.0, 0.0], 8, false);
    let construction = stored(&mut scope);
    construction.set_distribution(None);
    let frames = component_instances([0.0, 0.5, 1.0])
        .frames()
        .copied()
        .collect();
    construction
        .try_set_instances(Some(DesignRectangularPatternInstances::Bodies(frames)))
        .unwrap();
    let stated = document(scope).stated();
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("typed pattern");
    };
    let PatternLayout::Linear(layout) = &pattern.layout else {
        panic!("linear layout");
    };
    assert_eq!(layout.first.run.sides, Some(RunSides::One));
    assert!(!stated.lost("the sides of the runs"));
    assert!(stated.marked && stated.lost("the Compute option"));
    assert!(pattern.native_options.is_empty());
    assert!(pattern.source_settings.is_empty());
}

#[test]
fn a_component_pattern_names_its_seed_and_the_occurrences_of_its_instances() {
    use super::super::body::tests::picks;
    use cadmpeg_ir::design::selection::{PickContext, PickTarget, StepRef};
    for symmetric in [false, true] {
        let mut scope = scope([3, 1], [1.0, 0.0], 8, symmetric);
        stored(&mut scope)
            .try_set_instances(Some(component_instances([0.0, 0.5, 1.0])))
            .unwrap();
        scope.placed_occurrences = Some(
            cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences {
                occurrences: ["seed", "a", "b"].map(occurrence).to_vec(),
                unjoined: Vec::new(),
                mirror_seed: None,
            },
        );
        let stated = document(scope.clone())
            .occurrences(&["seed", "a", "b"])
            .stated();
        assert!(!stated.marked && !stated.lost("a direction"));
        let FeatureOperation::ComponentPattern(ref pattern) = stated.operation else {
            panic!("component pattern");
        };
        let [seed] = picks(&pattern.seeds) else {
            panic!("one seed");
        };
        assert_eq!(seed.target, PickTarget::Component);
        let Some(PickContext::Occurrence(path)) = &seed.context else {
            panic!("an occurrence path");
        };
        assert_eq!(
            path.0[0].occurrence,
            StepRef::Occurrence(occurrence("seed"))
        );
        let second = if symmetric { -1 } else { 2 };
        assert_eq!(
            pattern
                .instances
                .iter()
                .map(|instance| (instance.index.0.clone(), instance.occurrences.clone()))
                .collect::<Vec<_>>(),
            [
                (vec![1, 0], vec![occurrence("a")]),
                (vec![second, 0], vec![occurrence("b")])
            ]
        );
        scope.placed_occurrences = None;
        let stated = document(scope).stated();
        assert!(stated.marked && stated.lost("the seed component, an instance of the pattern"));
    }
}

fn list_components(scope: &mut DesignParameterScope, seeds: usize, keys: &[u32], held: &[&str]) {
    use cadmpeg_f3d_native::records::feature::patterns::{
        DesignComponentPatternCopy, DesignComponentPatternInstance, DesignComponentPatternRun,
    };
    use cadmpeg_f3d_native::records::mesh::DesignOccurrenceKey;
    let guid = DesignOccurrenceKey::try_from("aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeee0".to_owned());
    let guid = guid.unwrap();
    let copy = DesignComponentPatternCopy {
        step_record_index: 41,
        occurrence_guid: guid.clone(),
    };
    scope.component_pattern = Some(DesignComponentPatternRun {
        seeds: vec![guid; seeds],
        instances: keys
            .iter()
            .map(|key| DesignComponentPatternInstance {
                key: *key,
                copies: vec![copy.clone(); seeds],
            })
            .collect(),
        unlisted_steps: Vec::new(),
    });
    let mut placed =
        cadmpeg_f3d_native::records::feature::assembly_features::DesignPlacedOccurrences::default();
    placed
        .occurrences
        .extend(held.iter().map(|key| occurrence(key)));
    scope.placed_occurrences = Some(placed);
}

fn component_instances_of(operation: &FeatureOperation) -> Vec<(Vec<i32>, Vec<OccurrenceId>)> {
    let FeatureOperation::ComponentPattern(pattern) = operation else {
        panic!("component pattern");
    };
    pattern
        .instances
        .iter()
        .map(|instance| (instance.index.0.clone(), instance.occurrences.clone()))
        .collect()
}

#[test]
fn the_keys_of_a_component_pattern_place_its_copies_on_the_grid() {
    let held = ["seed", "a", "b", "c"];
    let mut listed = scope([2, 2], [1.0, 1.0], 8, false);
    list_components(&mut listed, 1, &[2, 3, 5], &held);
    let stated = document(listed.clone()).occurrences(&held).stated();
    assert!(!stated.marked);
    assert!(!stated.noted(F3dLossCode::FeaturePatternPayloadSeedUnconfirmed));
    assert_eq!(
        component_instances_of(&stated.operation),
        [
            (vec![0, 1], vec![occurrence("a")]),
            (vec![1, 0], vec![occurrence("b")]),
            (vec![1, 1], vec![occurrence("c")])
        ]
    );
    list_components(&mut listed, 1, &[2, 3, 6], &held);
    let stated = document(listed).occurrences(&held).stated();
    assert_eq!(component_instances_of(&stated.operation).len(), 2);
    assert!(stated.lost("an instance of the pattern"));
}

#[test]
fn a_component_pattern_repeats_several_seeds_together() {
    use super::super::body::tests::picks;
    let held = ["seed", "other", "a", "b"];
    let mut listed = scope([2, 1], [1.0, 0.0], 8, false);
    list_components(&mut listed, 2, &[3], &held);
    let stated = document(listed).occurrences(&held).stated();
    let FeatureOperation::ComponentPattern(pattern) = &stated.operation else {
        panic!("component pattern");
    };
    assert_eq!(picks(&pattern.seeds).len(), 2);
    assert_eq!(
        component_instances_of(&stated.operation),
        [(vec![1, 0], vec![occurrence("a"), occurrence("b")])]
    );
}

#[test]
fn a_circular_component_pattern_counts_its_copies_from_the_seed() {
    use super::super::body::tests::circular_with;
    let held = ["seed", "a", "b"];
    let mut listed = circular_with(3, std::f64::consts::TAU, Some((false, vec![])), false);
    let construction = listed.circular_pattern_construction_mut().unwrap();
    construction.compute_option = Some(cadmpeg_f3d_native::records::identity::Located {
        value: 1,
        offset: 0,
    });
    list_components(&mut listed, 1, &[2, 3], &held);
    let stated = Document::new([listed]).occurrences(&held).stated();
    assert!(stated.complete());
    let FeatureOperation::ComponentPattern(pattern) = &stated.operation else {
        panic!("component pattern");
    };
    let option = cadmpeg_ir::codec_name!("f3d:compute_option");
    assert!(pattern.native_options.contains_key(&option));
    assert_eq!(
        component_instances_of(&stated.operation),
        [
            (vec![1], vec![occurrence("a")]),
            (vec![2], vec![occurrence("b")])
        ]
    );
    let mut listed = circular_with(3, std::f64::consts::TAU, Some((false, vec![3])), false);
    list_components(&mut listed, 1, &[2, 3], &held);
    let stated = Document::new([listed]).occurrences(&held).stated();
    assert!(stated.lost("a suppressed instance"));
}

#[test]
fn circular_component_pattern_reports_unkeyed_suppressed_and_dr925_assumption() {
    use super::super::body::tests::circular_with;
    let held = ["seed", "a", "b"];
    let mut unkeyed = circular_with(3, std::f64::consts::TAU, Some((true, vec![99])), false);
    list_components(&mut unkeyed, 1, &[2, 3], &held);
    let stated = Document::new([unkeyed]).occurrences(&held).stated();
    assert!(
        stated.lost("a suppressed instance"),
        "unkeyed suppressed key must report 'a suppressed instance'"
    );

    let mut keyed = circular_with(4, std::f64::consts::FRAC_PI_2, Some((true, vec![3])), false);
    list_components(&mut keyed, 1, &[2, 4], &held);
    let stated = Document::new([keyed]).occurrences(&held).stated();
    assert!(
        stated.losses.iter().any(|loss| {
            loss.code == F3dLossCode::FeatureCircularPatternControlsAssumed.kind()
                && loss.message.contains("suppressed instances are assumed to alternate")
        }),
        "symmetric circular component pattern with keyed suppressed instance must emit DR-925 assumption: {:?}",
        stated.losses
    );
}

#[test]
fn the_assumed_sense_of_travel_is_charged_where_it_exchanges_the_copies() {
    use super::super::body::tests::{circular_with, noted_with};
    use cadmpeg_f3d_native::records::feature::patterns::DesignCircularPatternAxis;
    let code = F3dLossCode::FeatureCircularPatternControlsAssumed;
    let names = ["seed", "a", "b", "c"];
    let stated = |count, degrees: f64, symmetric, keys: &[u32], placed: bool| {
        let payload = Some((symmetric, Vec::new()));
        let mut listed = circular_with(count, degrees.to_radians(), payload, false);
        let construction = listed.circular_pattern_construction_mut().unwrap();
        let DesignCircularPatternAxis::Inline { record_length, .. } = &mut construction.axis else {
            panic!("expected a stored line")
        };
        *record_length = Some(241);
        let held = &names[..=keys.len()];
        list_components(&mut listed, 1, keys, held);
        let document = Document::new([listed]);
        if placed {
            document.occurrences(held).stated()
        } else {
            document.stated()
        }
    };
    for (count, degrees, symmetric, keys, charged) in [
        (4, 360.0, false, vec![2, 3, 4], true),
        (3, 360.0, false, vec![2, 3], true),
        (3, 240.0, false, vec![2, 3], true),
        (3, 90.0, true, vec![2, 3], true),
        (2, 90.0, false, vec![2], true),
        (2, 360.0, false, vec![2], false),
        (2, 180.0, false, vec![2], false),
        (4, 360.0, false, vec![3], false),
        (4, 360.0, true, vec![2, 3, 4], false),
    ] {
        let label = format!("{count} over {degrees}, {symmetric}, {keys:?}");
        let pattern = stated(count, degrees, symmetric, &keys, true);
        let text = "counterclockwise about the direction of the axis";
        assert_eq!(noted_with(&pattern, code, text), charged, "{label}");
        let alternate = noted_with(&pattern, code, "alternate between the two sides");
        assert_eq!(alternate, symmetric && charged, "{label}");
    }
    assert!(!stated(4, 360.0, false, &[2, 3, 4], false).noted(code));
}

#[test]
fn a_rectangular_body_group_that_names_a_scope_seeds_the_feature_unless_its_kind_is_bodies() {
    for (kind, features) in [(0, true), (1, true), (2, false)] {
        let mut pattern = scope([3, 1], [1.0, 0.0], 8, false);
        let construction = stored(&mut pattern);
        let mut distribution = construction.distribution().unwrap().clone();
        distribution.seed_kind.value = kind;
        construction.set_distribution(Some(distribution));
        let mut seed = scope_at(DesignFeatureKind::Extrude, 40);
        seed.try_edit(|draft| draft.history_state_id = Some(3))
            .unwrap();
        let stated = Document::new([pattern, seed])
            .groups([group(0, 100, &[101], DesignOperandRole::BODIES_B)])
            .entities([entity(101, 40, None)])
            .stated();
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("typed pattern");
        };
        assert_eq!(
            matches!(pattern.seeds, PatternSeeds::Features { .. }),
            features,
            "{kind}"
        );
    }
}

#[test]
fn bodies_b_face_operands_emit_face_seeds() {
    use crate::design_v11::body::tests::face_operand;
    use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;

    for recipe_kind in [
        ConstructionRecipeKind::Face,
        ConstructionRecipeKind::BoundedFace,
    ] {
        let mut first = face_operand(101, 5);
        let mut second = face_operand(102, 6);
        first.recipe_kind = recipe_kind;
        second.recipe_kind = recipe_kind;
        let mut document = Document::new([scope([3, 1], [1.0, 0.0], 8, false)]).groups([group(
            0,
            100,
            &[101, 102],
            DesignOperandRole::BODIES_B,
        )]);
        document
            .records
            .design_face_operands
            .extend([first, second]);
        let stated = document.stated();
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("typed pattern");
        };
        let PatternSeeds::Faces(faces) = &pattern.seeds else {
            panic!("expected face seeds for {recipe_kind:?}");
        };
        assert_eq!(names(faces), [101, 102]);
    }
}

#[test]
fn a_face_seed_group_after_the_parameter_owners_gives_face_seeds() {
    use crate::design_v11::body::tests::face_operand;

    let circular = DesignParameterScope::try_empty(
        "f3d:Design/BulkStream.dat:design-parameter-scope#10",
        DesignFeatureKind::CPattern,
        10,
    )
    .unwrap();
    for (pattern_scope, ordinal) in [
        (circular.clone(), 1),
        (circular, 4),
        (scope([3, 1], [1.0, 0.0], 8, false), 5),
    ] {
        let mut document = Document::new([pattern_scope]).groups([group(
            ordinal,
            100,
            &[101, 102],
            DesignOperandRole::ROLE_0X10,
        )]);
        document
            .records
            .design_face_operands
            .extend([face_operand(101, 5), face_operand(102, 6)]);
        let stated = document.stated();
        assert!(!stated.lost("the seeds"));
        let FeatureOperation::Pattern(pattern) = stated.operation else {
            panic!("typed pattern");
        };
        let PatternSeeds::Faces(faces) = &pattern.seeds else {
            panic!("expected face seeds at ordinal {ordinal}");
        };
        assert_eq!(names(faces), [101, 102]);
    }
}

#[test]
fn the_optimized_compute_option_of_feature_seeds_is_read_as_adjust() {
    let mut scope = scope([3, 1], [1.0, 0.0], 8, false);
    let construction = stored(&mut scope);
    let mut distribution = construction.distribution().unwrap().clone();
    distribution.compute_option.value = 0;
    construction.set_distribution(Some(distribution));
    let stated = document(scope).stated();
    assert!(stated.noted(F3dLossCode::FeaturePatternOptimizedComputeAssumed));
    assert!(!stated.native("f3d:compute_option"));
    assert!(stated.complete());
    let FeatureOperation::Pattern(pattern) = &stated.operation else {
        panic!("typed pattern");
    };
    let PatternSeeds::Features { method, .. } = &pattern.seeds else {
        panic!("feature seeds");
    };
    assert_eq!(*method, Some(PatternMethod::Adjust { against: None }));
    assert!(pattern.native_options.is_empty());
}

#[test]
fn dimensioned_pattern_count_is_not_retyped_to_integer() {
    use cadmpeg_ir::scalar::FiniteReal;
    use std::collections::{BTreeMap, BTreeSet, HashMap};

    let scope = scope([3, 1], [1.5, 0.0], 8, false);
    let feature = crate::record_ids::neutral_feature_id(&scope);
    let stream = cadmpeg_f3d_native::ids::native_stream(&scope.id).unwrap();
    let mut parameter =
        super::super::tests::parameter("count", Some(feature.as_str()), "3 mm", "mm", 0.3);
    parameter.record = format!("{stream}:design-parameter#count");
    let places = HashMap::from([(
        parameter.record.clone(),
        OwnerPlace {
            list: (stream.to_owned(), scope.record_index),
            ordinal: 0,
            owner_index: 11,
            evaluated: FiniteReal::new(3.0).unwrap(),
        },
    )]);
    let mut parameters = super::super::parameters::project(
        &[parameter],
        &places,
        &BTreeMap::from([(String::new(), crate::tree::file_root_id())]),
        &BTreeSet::new(),
        &BTreeSet::from([feature.as_str()]),
        &mut Vec::new(),
    );
    assert_eq!(
        parameters[0].kind,
        Some(ValueKind::Quantity(Quantity::LENGTH))
    );
    type_counts(
        &[pattern_feature(feature)],
        &[scope],
        &mut parameters,
        &places,
    );
    assert_ne!(
        parameters[0].kind,
        Some(ValueKind::Integer),
        "dimensioned count parameter must not be re-typed to Integer: {:?}",
        parameters[0]
    );
}

#[test]
fn two_axis_pattern_without_distribution_leaves_instance_index_unknown() {
    let mut scope = scope([2, 2], [1.0, 1.0], 8, false);
    let construction = stored(&mut scope);
    construction.set_distribution(None);
    assert_eq!(symmetric(construction, 0), None);
    assert_eq!(symmetric(construction, 1), None);
    assert_eq!(
        instance(construction, [1, 1]),
        None,
        "unknown symmetry must not default to one-sided positive indices"
    );
}
