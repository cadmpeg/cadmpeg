use super::{
    assert_owned_loci_refusal, nested_axis_markers, planar_fixture, planar_marker,
    planar_point_marker, project_relation_bindings, sketch_entity,
};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::SketchGeometryDefinition;
use crate::records::{SketchInputKind, SketchRelationKind};
use crate::test_support::sketch_records::marker_links;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::design::stated_relation::{FixedCoordinate, SameCoordinate};

fn project_nested_axis_markers_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    let entities = nested_axis_markers(&mut lane, &sketch, 0);
    let expected = SketchConstraintDefinitionInput::SameCoordinate {
        relation: SameCoordinate::try_new(
            SketchLocus::Entity(entities[0].id().clone()),
            SketchLocus::Entity(entities[1].id().clone()),
            FixedCoordinate::V,
        )
        .unwrap(),
    };
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &entities,
        &[],
        &[lane],
    )?;
    let root = constraints
        .iter()
        .find(|constraint| constraint.native_ref.as_deref() == Some("axis-root"))
        .unwrap();
    assert_eq!(root.definition.kind(), &expected);
    Ok(())
}

#[test]
fn planar_nested_axis_markers_refuse_nesting_limit() {
    assert_owned_loci_refusal(project_nested_axis_markers_with_policy);
}

#[test]
fn a_horizontal_relation_its_points_contradict_stays_native() {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances.clear();
    lane.sketch_entities.clear();
    let mut relation = planar_marker(
        "axis-relation",
        0,
        0,
        SketchInputKind::Relation(SketchRelationKind::Horizontal),
    );
    relation.links = marker_links(0, &[(2, "axis-point-0"), (3, "axis-point-1")]);
    lane.sketch_entities.push(relation);
    let entities: Vec<_> = (0u32..2)
        .map(|index| {
            let marker_id = format!("axis-point-{index}");
            let position = f64::from(index);
            lane.sketch_entities.push(planar_point_marker(
                &marker_id,
                index + 2,
                [2.0 * position * 0.001, position * 0.001],
            ));
            sketch_entity(
                &format!("synthetic:test:id#axis-point-{index}"),
                &sketch,
                SketchGeometryDefinition::Point {
                    position: cadmpeg_ir::math::Point2::new(2.0 * position, position),
                },
            )
            .with_native_ref(Some(marker_id))
        })
        .collect();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        &[sketch],
        &[feature],
        &entities,
        &[],
        &[lane],
    )
    .unwrap();
    let constraint = constraints
        .iter()
        .find(|constraint| constraint.native_ref.as_deref() == Some("axis-relation"))
        .unwrap();
    assert!(matches!(
        constraint.definition.kind(),
        SketchConstraintDefinitionInput::Native { native_kind, .. }
            if native_kind.as_str() == "sldprt:marker-relation:4"
    ));
}
