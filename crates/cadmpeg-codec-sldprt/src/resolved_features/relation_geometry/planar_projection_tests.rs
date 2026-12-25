use super::ownership_tests::relation_lane;
use super::project_relation_bindings;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::SketchConstraintDefinitionInput;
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
use cadmpeg_ir::design::stated_relation::SketchLocus;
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
mod axis_markers;

mod native_markers;
