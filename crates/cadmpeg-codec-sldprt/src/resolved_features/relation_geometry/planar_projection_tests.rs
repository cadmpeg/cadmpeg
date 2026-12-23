use super::ownership_tests::relation_lane;
use super::{
    project_relation_bindings, project_relation_point_geometry,
    project_relation_solved_line_geometry, project_relation_solved_point_geometry,
};
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::relations::{SketchConstraintDefinitionInput, SketchLocus};
use crate::design_read::sketches::{Sketch, SketchPlacement, SketchProfiles};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind};
use crate::records::{
    FeatureInputRelationFamily, SketchInputEntity, SketchInputKind, SketchRelationKind,
};
use crate::test_support::sketch_records::marker_links;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ids::{ParameterId, SketchEntityId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use std::collections::BTreeMap;

fn planar_fixture() -> (Sketch, Node, FeatureInputLane) {
    let sketch = Sketch {
        id: SketchId::mint("synthetic:test:id#sketch").unwrap(),
        name: None,
        configuration: None,
        placement: SketchPlacement::Unresolved {},
        profiles: SketchProfiles::default(),
        native_ref: Some("lane".into()),
    };
    let feature = Node {
        id: FeatureId::mint("synthetic:test:id#feature").unwrap(),
        name: None,
        suppressed: false,
        native_ref: "feature".into(),
        role: Role::Sketch(Some(sketch.id.clone())),
        references: Vec::new(),
        repeats: None,
    };
    let mut lane = relation_lane();
    lane.relation_instances[0].operands = vec![FeatureInputOperand {
        offset: 0,
        reference_ref: "reference".into(),
        kind: FeatureInputOperandKind::D6,
        entity_index: 0,
        entity_ref: None,
    }];
    (sketch, feature, lane)
}

/// The marker `id` of the feature `feature` in the lane `"lane"`.
fn planar_marker(id: &str, ordinal: u32, offset: u64, kind: SketchInputKind) -> SketchInputEntity {
    let mut marker = SketchInputEntity::new(id, "lane", ordinal, offset, kind);
    marker.feature_ref = Some("feature".into());
    marker
}

/// The point marker `id` at ordinal and offset `ordinal`, at `coordinates_m`.
fn planar_point_marker(id: &str, ordinal: u32, coordinates_m: [f64; 2]) -> SketchInputEntity {
    let mut marker = planar_marker(id, ordinal, u64::from(ordinal), SketchInputKind::Point);
    marker.coordinates_m = cadmpeg_ir::units::FiniteVector::new(coordinates_m);
    marker
}

/// The entity `id` of `sketch` with the geometry `geometry`.
fn sketch_entity(id: &str, sketch: &Sketch, geometry: SketchGeometryDefinition) -> SketchEntity {
    SketchEntity::new(
        SketchEntityId::mint(id).unwrap(),
        sketch.id.clone(),
        SketchGeometry::try_from(geometry).unwrap(),
    )
}

/// Operands `0` and `1` of the kind `kind`.
fn operand_pair(kind: FeatureInputOperandKind) -> Vec<FeatureInputOperand> {
    (0u16..2)
        .map(|index| FeatureInputOperand {
            offset: u64::from(index),
            reference_ref: format!("reference-{index}"),
            kind,
            entity_index: index,
            entity_ref: None,
        })
        .collect()
}

fn native_operand_kind() -> FeatureInputOperandKind {
    FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x812a).unwrap())
}

/// The parameter `id` of `2` mm that the native record `scalar` drives.
fn scalar_dimension(id: &str) -> Parameter {
    Parameter {
        id: ParameterId::mint(id).unwrap(),
        owner: None,
        ordinal: 0,
        name: "D1".into(),
        expression: "2mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(2.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some("scalar".into()),
    }
}

/// The distance between the first two of `entities` that `parameter` drives.
fn point_distance(
    entities: &[SketchEntity],
    parameter: &Parameter,
) -> SketchConstraintDefinitionInput {
    SketchConstraintDefinitionInput::DistanceLoci {
        first: SketchLocus::Entity(entities[0].id().clone()),
        second: SketchLocus::Entity(entities[1].id().clone()),
        parameter: parameter.id.clone(),
    }
}

/// Projects the relations of the one lane of `fixture` and asserts that they
/// give the one constraint `expected`.
#[track_caller]
fn assert_projects(
    policy: &DecodePolicy,
    fixture: (Sketch, Node, FeatureInputLane),
    entities: &[SketchEntity],
    parameter: Parameter,
    expected: &SketchConstraintDefinitionInput,
) -> Result<(), CodecError> {
    let (sketch, feature, lane) = fixture;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        entities,
        &[parameter],
        &[lane],
    )?;
    assert_eq!(constraints.len(), 1);
    assert_eq!(constraints[0].definition.kind(), expected);
    Ok(())
}

/// Gives `lane` the horizontal marker `axis-root` at `root_offset`, linked to a
/// horizontal marker over two point markers, and returns the points of those
/// markers in `sketch`.
fn nested_axis_markers(
    lane: &mut FeatureInputLane,
    sketch: &Sketch,
    root_offset: u64,
) -> Vec<SketchEntity> {
    lane.relation_instances.clear();
    lane.sketch_entities.clear();
    let horizontal = SketchInputKind::Relation(SketchRelationKind::Horizontal);
    let mut root = planar_marker("axis-root", 0, root_offset, horizontal);
    root.links = marker_links(0, &[(1, "axis-child")]);
    let mut child = planar_marker("axis-child", 1, 1, horizontal);
    child.links = marker_links(0, &[(2, "axis-point-0"), (3, "axis-point-1")]);
    lane.sketch_entities.extend([root, child]);
    (0u32..2)
        .map(|index| {
            let marker_id = format!("axis-point-{index}");
            lane.sketch_entities.push(planar_point_marker(
                &marker_id,
                index + 2,
                [f64::from(index) * 0.002, 0.0],
            ));
            sketch_entity(
                &format!("synthetic:test:id#axis-point-{index}"),
                sketch,
                SketchGeometryDefinition::Point {
                    position: Point2::new(f64::from(index) * 2.0, 0.0),
                },
            )
            .with_native_ref(Some(marker_id))
        })
        .collect()
}

fn project_with_policy(policy: DecodePolicy) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(b"planar relation", &arena, &policy)?;
    let (sketch, feature, lane) = planar_fixture();
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &[],
        &[],
        &[lane],
    )?;
    assert_eq!(constraints.len(), 1);
    Ok(())
}

#[test]
fn planar_relation_projection_succeeds() {
    project_with_policy(DecodePolicy::service()).unwrap();
}

fn project_solved_point_with_policy(policy: DecodePolicy) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(b"solved point", &arena, &policy)?;
    let (sketch, feature, lane) = planar_fixture();
    let mut entities = Vec::new();
    project_relation_solved_point_geometry(
        &ctx,
        &mut entities,
        &[sketch],
        &[feature],
        &[],
        &[lane],
    )?;
    assert!(entities.is_empty());
    Ok(())
}

#[test]
fn solved_point_projection_succeeds() {
    project_solved_point_with_policy(DecodePolicy::service()).unwrap();
}

fn project_solved_line_with_policy() -> Result<(), CodecError> {
    let (sketch, feature, lane) = planar_fixture();
    let mut entities = Vec::new();
    project_relation_solved_line_geometry(&mut entities, &[sketch], &[feature], &[], &[lane])?;
    assert!(entities.is_empty());
    Ok(())
}

#[test]
fn solved_line_projection_succeeds() {
    project_solved_line_with_policy().unwrap();
}

fn project_relation_point_with_policy() {
    let (sketch, feature, lane) = planar_fixture();
    let mut entities = Vec::new();
    project_relation_point_geometry(
        &mut entities,
        &[sketch],
        &[feature],
        &[lane],
        &crate::resolved_features::stream_readings::SolidEdges::default(),
    );
    assert!(entities.is_empty());
}

#[test]
fn relation_point_projection_succeeds() {
    project_relation_point_with_policy();
}

fn project_owned_loci_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
    use crate::records::{SketchInputEntity, SketchInputKind, SketchInputLink, SketchInputLinks};
    use cadmpeg_ir::design::ids::SketchEntityId;
    use cadmpeg_ir::math::Point2;
    let sketch = SketchId::mint("synthetic:test:id#owned-sketch").unwrap();
    let mut entities = Vec::new();
    let mut markers = Vec::new();
    for (name, start, end) in [
        ("first", Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)),
        ("second", Point2::new(1.0, 0.0), Point2::new(1.0, 1.0)),
        (
            "third",
            Point2::new(1.0, 0.0),
            Point2::new(1.000_000_001, 0.0),
        ),
    ] {
        let mut entity = SketchEntity::new(
            SketchEntityId::mint(format!(
                "synthetic:test:id#owned-line-{name}-with-retained-identity"
            ))
            .unwrap(),
            sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line { start, end }).unwrap(),
        );
        entity.native_ref = Some(name.into());
        if name == "third" {
            entity.endpoint_refs = vec!["canonical-point".into(), "canonical-point".into()];
        }
        entities.push(entity);
        markers.push(SketchInputEntity::new(
            name,
            "lane",
            0,
            0,
            SketchInputKind::LineOrCircle,
        ));
    }
    let mut point = SketchInputEntity::new("linked-point", "lane", 0, 0, SketchInputKind::Point);
    point.links = SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 1,
                entity_ref: "first".into(),
            },
            SketchInputLink {
                local_id: 2,
                entity_ref: "second".into(),
            },
        ],
    );
    markers.push(point);
    markers.push(SketchInputEntity::new(
        "canonical-point",
        "lane",
        0,
        0,
        SketchInputKind::Point,
    ));
    let mut lane = relation_lane();
    lane.relation_instances[0].operands = vec![FeatureInputOperand {
        offset: 0,
        reference_ref: "canonical-reference".into(),
        kind: FeatureInputOperandKind::D6,
        entity_index: 0,
        entity_ref: Some("canonical-point".into()),
    }];
    lane.relation_instances[0].feature_ref = "unowned-feature".into();
    markers[0].feature_ref = Some("feature".into());
    markers[0].coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.0, 0.0]);
    let mut translated =
        SketchInputEntity::new("translated-point", "lane", 0, 0, SketchInputKind::Point);
    translated.feature_ref = Some("feature".into());
    translated.coordinates_m = cadmpeg_ir::units::FiniteVector::new([0.001, 0.0]);
    markers.push(translated);
    for (name, coordinates) in [("pair-start", [0.0, 0.0]), ("pair-end", [0.001, 0.0])] {
        let mut endpoint = SketchInputEntity::new(name, "lane", 0, 0, SketchInputKind::Point);
        endpoint.coordinates_m = cadmpeg_ir::units::FiniteVector::new(coordinates);
        markers.push(endpoint);
    }
    let mut handle = SketchInputEntity::new(
        "pair-line-handle",
        "lane",
        0,
        0,
        SketchInputKind::LineOrCircle,
    );
    handle.feature_ref = Some("feature".into());
    handle.links = SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 1,
                entity_ref: "pair-start".into(),
            },
            SketchInputLink {
                local_id: 2,
                entity_ref: "pair-end".into(),
            },
        ],
    );
    markers.push(handle);
    lane.sketch_entities = markers;
    let (mut owner_sketch, mut owner, _) = planar_fixture();
    owner_sketch.id = sketch.clone();
    owner.role = Role::Sketch(Some(sketch));
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[owner_sketch],
        &[owner],
        &entities,
        &[],
        &[lane],
    )?;
    assert!(constraints.is_empty());
    Ok(())
}

#[test]
fn planar_relation_owned_loci_succeeds() {
    project_owned_loci_with_policy(&DecodePolicy::service()).unwrap();
}

fn assert_owned_loci_refusal(project: impl Fn(&DecodePolicy) -> Result<(), CodecError>) {
    let set_limit =
        |policy: &mut DecodePolicy, limit: u64| policy.limits.max_recursion_depth = limit;
    project(&DecodePolicy::service()).unwrap();
    let mut upper = 1u64;
    loop {
        let mut policy = DecodePolicy::service();
        set_limit(&mut policy, upper);
        match project(&policy) {
            Ok(()) => break,
            Err(CodecError::ResourceLimit(limit)) => {
                assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
            }
            Err(error) => panic!("unexpected projection error: {error}"),
        }
        upper = upper.checked_mul(2).unwrap();
    }
    let mut lower = 0;
    while lower < upper {
        let middle = lower + (upper - lower) / 2;
        let mut policy = DecodePolicy::service();
        set_limit(&mut policy, middle);
        match project(&policy) {
            Ok(()) => upper = middle,
            Err(CodecError::ResourceLimit(limit)) => {
                assert_eq!(limit.dimension, ResourceDimension::RecursionDepth);
                lower = middle + 1;
            }
            Err(error) => panic!("unexpected projection error: {error}"),
        }
    }
    assert!(upper > 0);
    let mut policy = DecodePolicy::service();
    set_limit(&mut policy, upper);
    project(&policy).unwrap();
    set_limit(&mut policy, upper - 1);
    assert!(matches!(
        project(&policy),
        Err(CodecError::ResourceLimit(limit)) if limit.dimension == ResourceDimension::RecursionDepth
    ));
}

fn project_dimensional_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, lane) = planar_fixture();
    let entity = sketch_entity(
        "synthetic:test:id#dimension-circle",
        &sketch,
        SketchGeometryDefinition::Circle {
            center: Point2::new(0.0, 0.0),
            radius: Length::new(1.0).unwrap(),
        },
    )
    .with_geometry_ref(Some("relation".into()));
    let parameter = Parameter {
        display: Some(DimensionDisplay::Diameter),
        ..scalar_dimension("synthetic:test:id#dimension")
    };
    let expected = SketchConstraintDefinitionInput::Diameter {
        entity: entity.id().clone(),
        parameter: parameter.id.clone(),
    };
    assert_projects(
        policy,
        (sketch, feature, lane),
        &[entity],
        parameter,
        &expected,
    )
}

#[test]
fn planar_dimensional_relation_succeeds() {
    project_dimensional_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_dimensional_points_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::PointPointDistance;
    lane.relation_instances[0].operands = operand_pair(FeatureInputOperandKind::D6);
    let entities: Vec<_> = (0..2)
        .map(|index| {
            sketch_entity(
                &format!("synthetic:test:id#dimension-point-{index}"),
                &sketch,
                SketchGeometryDefinition::Point {
                    position: Point2::new(f64::from(index) * 2.0, 0.0),
                },
            )
            .with_geometry_ref(Some(format!("relation:operand:{index}")))
        })
        .collect();
    let parameter = scalar_dimension("synthetic:test:id#point-dimension");
    let expected = point_distance(&entities, &parameter);
    assert_projects(
        policy,
        (sketch, feature, lane),
        &entities,
        parameter,
        &expected,
    )
}

#[test]
fn planar_dimensional_points_succeeds() {
    project_dimensional_points_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_dimensional_lines_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::LineLineDistance;
    lane.relation_instances[0].operands = operand_pair(FeatureInputOperandKind::D6);
    let entities: Vec<_> = (0..2)
        .map(|index| {
            sketch_entity(
                &format!("synthetic:test:id#dimension-line-{index}"),
                &sketch,
                SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, f64::from(index) * 2.0),
                    end: Point2::new(1.0, f64::from(index) * 2.0),
                },
            )
            .with_geometry_ref(None)
        })
        .collect();
    let parameter = scalar_dimension("synthetic:test:id#line-dimension");
    let expected = SketchConstraintDefinitionInput::Distance {
        entities: vec![entities[0].id().clone(), entities[1].id().clone()],
        parameter: parameter.id.clone(),
    };
    assert_projects(
        policy,
        (sketch, feature, lane),
        &entities,
        parameter,
        &expected,
    )
}

#[test]
fn planar_dimensional_lines_succeeds() {
    project_dimensional_lines_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_repeated_circles_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].scalars =
        crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into(), "scalar-other".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap();
    let entities: Vec<_> = (0..2)
        .map(|index| {
            sketch_entity(
                &format!("synthetic:test:id#repeated-circle-{index}"),
                &sketch,
                SketchGeometryDefinition::Circle {
                    center: Point2::new(f64::from(index) * 3.0, 0.0),
                    radius: Length::new(1.0).unwrap(),
                },
            )
            .with_geometry_ref(Some("scalar".into()))
        })
        .collect();
    let parameter = Parameter {
        display: Some(DimensionDisplay::Diameter),
        ..scalar_dimension("synthetic:test:id#dimension")
    };
    let expected = SketchConstraintDefinitionInput::RepeatedDiameter {
        entities: entities.iter().map(|entity| entity.id().clone()).collect(),
        parameter: parameter.id.clone(),
    };
    assert_projects(
        policy,
        (sketch, feature, lane),
        &entities,
        parameter,
        &expected,
    )
}

#[test]
fn planar_repeated_circles_succeeds() {
    project_repeated_circles_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_dynamic_lines_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::LineLineDistance;
    lane.relation_instances[0].operands = operand_pair(native_operand_kind());
    let entities: Vec<_> = (0..2)
        .map(|index| {
            sketch_entity(
                &format!("synthetic:test:id#dimension-line-{index}"),
                &sketch,
                SketchGeometryDefinition::Line {
                    start: Point2::new(0.0, f64::from(index) * 2.0),
                    end: Point2::new(1.0, f64::from(index) * 2.0),
                },
            )
            .with_geometry_ref(Some(format!("feature:solver-line:{index}")))
        })
        .collect();
    let parameter = scalar_dimension("synthetic:test:id#line-dimension");
    let expected = SketchConstraintDefinitionInput::Distance {
        entities: vec![entities[0].id().clone(), entities[1].id().clone()],
        parameter: parameter.id.clone(),
    };
    assert_projects(
        policy,
        (sketch, feature, lane),
        &entities,
        parameter,
        &expected,
    )
}

#[test]
fn planar_dynamic_lines_succeeds() {
    project_dynamic_lines_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_dynamic_marker_points_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::PointPointDistance;
    lane.relation_instances[0].operands = operand_pair(native_operand_kind());
    for (index, operand) in lane.relation_instances[0].operands.iter_mut().enumerate() {
        operand.entity_ref = Some(format!("root-{index}"));
    }
    let mut entities = Vec::new();
    for index in 0u32..2 {
        let mut root = planar_marker(
            &format!("root-{index}"),
            index,
            u64::from(index),
            SketchInputKind::Point,
        );
        root.links = marker_links(0, &[(1, &format!("child-{index}"))]);
        let child = SketchInputEntity::new(
            format!("child-{index}"),
            "lane",
            index + 2,
            u64::from(index) + 2,
            SketchInputKind::Point,
        );
        lane.sketch_entities.extend([root, child]);
        let entity = sketch_entity(
            &format!("synthetic:test:id#marker-point-{index}"),
            &sketch,
            SketchGeometryDefinition::Point {
                position: Point2::new(f64::from(index) * 2.0, 0.0),
            },
        );
        entities.push(entity.with_native_ref(Some(format!("child-{index}"))));
    }
    let parameter = scalar_dimension("synthetic:test:id#marker-dimension");
    let expected = point_distance(&entities, &parameter);
    assert_projects(
        policy,
        (sketch, feature, lane),
        &entities,
        parameter,
        &expected,
    )
}

#[test]
fn planar_dynamic_marker_points_refuse_nesting_limit() {
    assert_owned_loci_refusal(project_dynamic_marker_points_with_policy);
}

fn project_native_marker_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    use crate::records::{
        SketchInputEntity, SketchInputKind, SketchInputLink, SketchInputLinks, SketchRelationKind,
    };
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances.clear();
    let mut relation = SketchInputEntity::new(
        "opaque-relation",
        "lane",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::OffsetEdge),
    );
    relation.feature_ref = Some("feature".into());
    relation.links = SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 3,
            entity_ref: "opaque-point".into(),
        }],
    );
    lane.sketch_entities = vec![
        relation,
        SketchInputEntity::new("opaque-point", "lane", 1, 1, SketchInputKind::Point),
    ];
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &[],
        &[],
        &[lane],
    )?;
    assert_eq!(constraints.len(), 1);
    let crate::design_read::relations::SketchConstraintDefinitionInput::Native {
        entities,
        operands,
        ..
    } = constraints[0].definition.kind()
    else {
        panic!("native marker relation");
    };
    assert!(entities.is_empty());
    assert_eq!(
        operands,
        &vec![crate::design_read::relations::SketchNativeOperand {
            native_kind: cadmpeg_core::nonblank_literal!("sldprt:marker-local-id"),
            object_index: Some(3),
            native_ref: Some("opaque-point".into()),
        }]
    );
    Ok(())
}
mod roster_points;

mod address_markers;

mod axis_markers;

mod curve_records;

mod native_markers;
