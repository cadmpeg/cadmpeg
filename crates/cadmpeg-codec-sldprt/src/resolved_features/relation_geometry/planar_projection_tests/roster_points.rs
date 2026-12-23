use super::{
    assert_projects, native_operand_kind, operand_pair, planar_fixture, point_distance,
    scalar_dimension, sketch_entity,
};
use crate::design_read::sketches::SketchGeometryDefinition;
use crate::records::FeatureInputRelationFamily;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point2;

fn project_roster_points_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::PointPointDistance;
    lane.relation_instances[0].operands = operand_pair(native_operand_kind());
    let entities: Vec<_> = (0..2)
        .map(|index| {
            sketch_entity(
                &format!("synthetic:test:id#roster-point-{index}"),
                &sketch,
                SketchGeometryDefinition::Point {
                    position: Point2::new(f64::from(index) * 2.0, 0.0),
                },
            )
        })
        .collect();
    let parameter = scalar_dimension("synthetic:test:id#roster-dimension");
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
fn planar_roster_points_succeeds() {
    project_roster_points_with_policy(&DecodePolicy::service()).unwrap();
}

fn project_roster_point_line_with_policy(policy: &DecodePolicy) -> Result<(), CodecError> {
    let (sketch, feature, mut lane) = planar_fixture();
    lane.relation_instances[0].family = FeatureInputRelationFamily::PointLineDistance;
    lane.relation_instances[0].operands = operand_pair(native_operand_kind());
    let point = sketch_entity(
        "synthetic:test:id#roster-point",
        &sketch,
        SketchGeometryDefinition::Point {
            position: Point2::new(0.0, 0.0),
        },
    );
    let line = sketch_entity(
        "synthetic:test:id#roster-line",
        &sketch,
        SketchGeometryDefinition::Line {
            start: Point2::new(-1.0, 2.0),
            end: Point2::new(1.0, 2.0),
        },
    );
    let entities = [point, line];
    let parameter = scalar_dimension("synthetic:test:id#roster-dimension");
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
fn planar_roster_point_line_succeeds() {
    project_roster_point_line_with_policy(&DecodePolicy::service()).unwrap();
}
