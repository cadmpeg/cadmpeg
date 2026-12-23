//! Relations whose operands are dynamic sketch markers rather than stated
//! operand records.

use super::{
    class, dynamic_scalar, lane, linear, relation_instances, relation_uses_dynamic_operands,
    sketch_history, FeatureInputLane, FeatureInputOperandKind, FeatureInputRelationFamily,
    FeatureInputScalar, FeatureInputScalarRole, NativeOperandTag,
};
use crate::records::FeatureInputRelationInstance;

fn sketch_marker(
    id: &str,
    ordinal: u32,
    offset: u64,
    kind: crate::records::SketchInputKind,
    coordinates_m: Option<[f64; 2]>,
) -> crate::records::SketchInputEntity {
    let mut marker = crate::records::SketchInputEntity::new(id, "lane", ordinal, offset, kind);
    marker.feature_ref = Some("sketch".into());
    marker.coordinates_m = coordinates_m.and_then(cadmpeg_ir::units::FiniteVector::new);
    marker
}

fn relation_marker() -> crate::records::SketchInputEntity {
    sketch_marker(
        "relation",
        0,
        1,
        crate::records::SketchInputKind::Relation(crate::records::SketchRelationKind::Distance),
        None,
    )
}

/// Point markers with ordinals from `first_ordinal`, at offsets 10, 20 and so on.
fn point_markers(
    first_ordinal: u32,
    points: &[(&str, [f64; 2])],
) -> Vec<crate::records::SketchInputEntity> {
    points
        .iter()
        .zip((first_ordinal..).zip((10..).step_by(10)))
        .map(|((id, coordinates_m), (ordinal, offset))| {
            sketch_marker(
                id,
                ordinal,
                offset,
                crate::records::SketchInputKind::Point,
                Some(*coordinates_m),
            )
        })
        .collect()
}

/// A distance relation marker followed by the point markers `points`.
fn distance_markers(points: &[(&str, [f64; 2])]) -> Vec<crate::records::SketchInputEntity> {
    let mut markers = vec![relation_marker()];
    markers.extend(point_markers(1, points));
    markers
}

fn dynamic_point_markers() -> Vec<crate::records::SketchInputEntity> {
    distance_markers(&[("p0", [0.0, 0.0]), ("p1", [1.0, 0.0]), ("p2", [3.0, 0.0])])
}

/// A driving scalar at `offset` whose operands are dynamic markers.
fn dynamic_tag_scalar(offset: u64, indices: &[u16], value: f64) -> FeatureInputScalar {
    dynamic_scalar(
        offset,
        FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x812a).unwrap()),
        indices,
        value,
    )
}

#[track_caller]
fn single_relation(lane: &FeatureInputLane) -> FeatureInputRelationInstance {
    let instances = relation_instances(&sketch_history(), lane, linear())
        .unwrap()
        .instances;
    let [relation] = <[_; 1]>::try_from(instances).expect("one dynamically tagged relation");
    relation
}

fn operand_entities(relation: &FeatureInputRelationInstance) -> Vec<Option<&str>> {
    relation
        .operands
        .iter()
        .map(|operand| operand.entity_ref.as_deref())
        .collect()
}

#[test]
fn dynamic_relation_tags_are_admitted_by_family_scope() {
    let lane = lane(
        vec![class(10, "sgPntPntDist")],
        vec![dynamic_tag_scalar(40, &[0, 1], 2.0)],
    );

    let relation = single_relation(&lane);
    assert_eq!(
        relation.family,
        FeatureInputRelationFamily::PointPointDistance
    );
    assert!(relation_uses_dynamic_operands(&relation));
}

#[test]
fn dynamic_point_relation_uses_unique_geometry_match_across_address_tiers() {
    let mut lane = lane(
        vec![class(10, "sgPntPntDist")],
        vec![dynamic_tag_scalar(40, &[1, 2], 2.0)],
    );
    lane.sketch_entities = dynamic_point_markers();

    let relation = single_relation(&lane);
    assert_eq!(operand_entities(&relation), vec![Some("p1"), Some("p2")]);
}

#[test]
fn dynamic_point_relation_preserves_explicit_driving_operand_reference() {
    let mut driving = dynamic_tag_scalar(40, &[1, 2], 2.0);
    driving.operands[0].entity_ref = Some("p1".into());
    let mut lane = lane(vec![class(10, "sgPntPntDist")], vec![driving]);
    lane.sketch_entities = dynamic_point_markers();

    let relation = single_relation(&lane);
    assert_eq!(operand_entities(&relation), vec![Some("p1"), Some("p2")]);
}

#[test]
fn dynamic_point_relation_falls_back_to_unique_geometry_after_address_miss() {
    let mut driving = dynamic_tag_scalar(40, &[3, 1], 1.0);
    driving.operands[0].entity_ref = Some("p0".into());
    let mut lane = lane(vec![class(10, "sgPntPntDist")], vec![driving]);
    lane.sketch_entities =
        distance_markers(&[("p0", [0.0, 0.0]), ("p1", [1.0, 1.0]), ("p2", [1.0, 0.0])]);

    let relation = single_relation(&lane);
    assert_eq!(operand_entities(&relation), vec![Some("p0"), Some("p2")]);
}

#[test]
fn relation_instance_keeps_first_scalar_operands_when_grouping_display_and_driver() {
    let mut display = dynamic_tag_scalar(20, &[1, 2], 2.0);
    display.role = FeatureInputScalarRole::Display;
    display.operands[0].entity_ref = Some("p1".into());
    let mut driving = dynamic_tag_scalar(30, &[1, 2], 2.0);
    driving.operands[0].entity_ref = Some("p0".into());
    let mut lane = lane(
        vec![class(10, "sgPntPntDist")],
        vec![display, driving.clone()],
    );
    lane.sketch_entities = dynamic_point_markers();

    let relation = single_relation(&lane);
    assert_eq!(
        relation.parameter_scalar_ref().map(str::to_owned),
        Some(driving.id)
    );
    assert_eq!(operand_entities(&relation), vec![Some("p1"), Some("p2")]);
}

#[test]
fn dynamic_display_relation_uses_display_value_without_driver() {
    let mut display = dynamic_tag_scalar(40, &[1, 2], 2.0);
    display.role = FeatureInputScalarRole::Display;
    let mut lane = lane(vec![class(10, "sgPntPntDist")], vec![display]);
    lane.sketch_entities = dynamic_point_markers();

    let relation = single_relation(&lane);
    assert!(relation.parameter_scalar_ref().is_none());
    assert_eq!(operand_entities(&relation), vec![Some("p1"), Some("p2")]);
}

#[test]
fn dynamic_point_relation_with_ambiguous_geometry_stays_unbound() {
    let mut lane = lane(
        vec![class(10, "sgPntPntDist")],
        vec![dynamic_tag_scalar(40, &[1, 2], 1.0)],
    );
    lane.sketch_entities = dynamic_point_markers();
    lane.sketch_entities[3].coordinates_m = cadmpeg_ir::units::FiniteVector::new([1.0, 0.0]);

    let relation = single_relation(&lane);
    assert!(relation
        .operands
        .iter()
        .all(|operand| operand.entity_ref.is_none()));
}

#[test]
fn dynamic_point_line_relation_resolves_solver_line_by_exact_distance() {
    let mut driving = dynamic_tag_scalar(40, &[0, 1], 1.0);
    driving.operands[1].entity_ref = Some("p0".into());
    let mut lane = lane(vec![class(10, "sgPntLineDist")], vec![driving]);
    lane.sketch_entities = distance_markers(&[
        ("p0", [0.0, 0.0]),
        ("p1", [1.0, 0.0]),
        ("p2", [0.0, 1.0]),
        ("p3", [1.0, 1.0]),
    ]);

    let relation = single_relation(&lane);
    assert_eq!(relation.operands[0].entity_ref.as_deref(), Some("p0"));
    assert!(relation.operands[1].entity_ref.is_none());
}

#[test]
fn dynamic_line_relation_validates_solver_line_pair() {
    let mut driving = dynamic_tag_scalar(40, &[0, 1], 1.0);
    driving.operands[0].entity_ref = Some("p0".into());
    let mut lane = lane(vec![class(10, "sgLLDist")], vec![driving]);
    lane.sketch_entities = point_markers(
        0,
        &[
            ("p0", [0.0, 0.0]),
            ("p1", [1.0, 0.0]),
            ("p2", [0.0, 1.0]),
            ("p3", [1.0, 1.0]),
        ],
    );

    let relation = single_relation(&lane);
    assert!(relation
        .operands
        .iter()
        .all(|operand| operand.entity_ref.is_none()));
}

#[test]
fn dynamic_angle_accepts_reversed_solver_line_direction() {
    let driving = dynamic_tag_scalar(40, &[0, 1], std::f64::consts::FRAC_PI_4);
    let mut lane = lane(vec![class(10, "sgAnglDim")], vec![driving]);
    lane.sketch_entities = point_markers(
        0,
        &[
            ("first-start", [0.0, 0.0]),
            ("first-end", [1.0, 0.0]),
            ("second-start", [0.0, 0.0]),
            ("second-end", [-1.0, 1.0]),
        ],
    );

    let relation = single_relation(&lane);
    assert!(relation
        .operands
        .iter()
        .all(|operand| operand.entity_ref.is_none()));
}
