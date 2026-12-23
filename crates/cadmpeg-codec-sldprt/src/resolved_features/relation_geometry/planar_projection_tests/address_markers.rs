use super::{
    assert_projects, operand_pair, planar_fixture, planar_point_marker, point_distance,
    scalar_dimension, sketch_entity,
};
use crate::design_read::nodes::Role;
use crate::design_read::sketches::SketchGeometryDefinition;
use crate::records::{FeatureInputOperandKind, FeatureInputRelationFamily};
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::math::Point2;

fn project_compact_operand_markers_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (mut sketch, mut feature, mut lane) = planar_fixture();
    sketch.id = SketchId::mint("sldprt:model:sketch#compact:lane:1").unwrap();
    feature.role = Role::Sketch(Some(sketch.id.clone()));
    lane.sketch_entities.clear();
    lane.relation_instances[0].family = FeatureInputRelationFamily::PointPointDistance;
    lane.relation_instances[0].operands = operand_pair(FeatureInputOperandKind::D6);
    let mut entities = Vec::new();
    for index in 0u32..2 {
        let marker_id = format!("point-{index}");
        lane.sketch_entities.push(planar_point_marker(
            &marker_id,
            index,
            [f64::from(index) * 0.002, 0.0],
        ));
        entities.push(
            sketch_entity(
                &format!("synthetic:test:id#compact-point-{index}"),
                &sketch,
                SketchGeometryDefinition::Point {
                    position: Point2::new(f64::from(index) * 2.0, 0.0),
                },
            )
            .with_native_ref(Some(marker_id)),
        );
    }
    let parameter = scalar_dimension("synthetic:test:id#compact-dimension");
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
fn planar_compact_operand_markers_succeeds() {
    project_compact_operand_markers_with_policy(&DecodePolicy::service()).unwrap();
}
