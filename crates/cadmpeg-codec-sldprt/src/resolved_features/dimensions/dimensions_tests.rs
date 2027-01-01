//! Tests for the `dimensions` module.

use super::project_relation_point_dimensioned_circles;
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::sketches::{SketchEntity, SketchGeometry, SketchGeometryDefinition};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
    SketchInputKind, SketchInputLink, SketchRelationKind,
};
use crate::test_support::design::front_sketch;
use crate::test_support::history::bare_lane;
use crate::test_support::sketch_records::lane_marker;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

const EPS_RADIUS: f64 = 1.0e-9;
const EPS_ANGLE: f64 = 1.0e-9;

#[test]
fn transformed_dimensioned_arc_swaps_endpoint_identity_with_minor_geometry() {
    const EPS_FRAME: f64 = 1.0e-8;
    let sketch = front_sketch(mint::<SketchId>("synthetic:test:id#sketch"));
    let transform = super::super::transforms::sketch_frame_marker_transform(&sketch, EPS_FRAME)
        .expect("axis-aligned sketch has a marker transform")
        .transform();
    let arc = super::DimensionedArcNative {
        center: [0.0, 0.0],
        start: [0.001, 0.0],
        end: [0.0, -0.001],
        endpoints: Some(["start".into(), "end".into()]),
    };

    let arc = super::transformed_dimensioned_arc(transform, &arc).expect("valid dimensioned arc");
    assert_eq!(arc.endpoint_refs, vec!["end", "start"]);
    let SketchGeometryDefinition::Arc {
        start_angle,
        end_angle,
        radius,
        ..
    } = arc.geometry.definition()
    else {
        panic!("dimensioned carrier should remain an arc");
    };
    assert!((radius.get() - arc.radius).abs() < EPS_RADIUS);
    let sweep = (end_angle.get() - start_angle.get()).rem_euclid(std::f64::consts::TAU);
    assert!(sweep <= std::f64::consts::PI + EPS_ANGLE);
}

#[test]
fn radial_dimensions_normalize_radius_and_diameter_displays() {
    let parameter = |display, value| Parameter {
        id: mint::<ParameterId>("synthetic:test:id#radial"),
        owner: Some(mint::<FeatureId>("synthetic:test:id#sketch")),
        ordinal: 0,
        name: "radial".into(),
        expression: String::new(),
        display,
        value: Some(ParameterValue::Length(Length::new(value).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    };

    assert_eq!(
        parameter(Some(DimensionDisplay::Radius), 2.0).radius(),
        Some(2.0)
    );
    assert_eq!(
        parameter(Some(DimensionDisplay::Diameter), 4.0).radius(),
        Some(2.0)
    );
    assert_eq!(parameter(None, 2.0).radius(), None);
    assert_eq!(
        parameter(Some(DimensionDisplay::Radius), -2.0).radius(),
        None
    );
}

#[test]
fn point_dimension_projects_only_from_one_same_sketch_center_witness() {
    let feature_id = mint::<FeatureId>("synthetic:test:id#feature");
    let feature_ref = "feature";
    let sketch_id = mint::<SketchId>("synthetic:test:id#sketch");
    let marker_id = "marker";
    let relation = FeatureInputRelationInstance {
        id: "relation".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 42,
        family: FeatureInputRelationFamily::CircleDiameter,
        class_ref: "class".into(),
        feature_ref: feature_ref.into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 0,
            reference_ref: "reference".into(),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x829a).unwrap()),
            entity_index: 0,
            entity_ref: Some(marker_id.into()),
        }],
    };
    let lane = FeatureInputLane {
        relation_instances: vec![relation],
        sketch_entities: vec![{
            lane_marker(
                marker_id,
                feature_ref,
                0,
                10,
                SketchInputKind::Point,
                Some([0.001, 0.002]),
            )
            .with_test_identity(Some(0), Some(0))
        }],
        ..bare_lane("lane")
    };
    let feature = Node {
        id: feature_id.clone(),
        name: None,
        suppressed: false,
        native_ref: feature_ref.into(),
        role: Role::Sketch(Some(sketch_id.clone())),
        references: Vec::new(),
        repeats: None,
    };
    let parameter = Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: Some(feature_id),
        ordinal: 0,
        name: "D1".into(),
        expression: "<MOD-DIAM>4".into(),
        display: Some(DimensionDisplay::Diameter),
        value: Some(ParameterValue::Length(Length::new(4.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some("scalar".into()),
    };
    let center = SketchEntity::new(
        mint::<SketchEntityId>("synthetic:test:id#center"),
        sketch_id,
        SketchGeometry::try_from(SketchGeometryDefinition::Point {
            position: Point2::new(1.0, 2.0),
        })
        .unwrap(),
    )
    .with_construction(true)
    .with_native_ref(Some(marker_id.into()));
    let mut entities = vec![center];

    project_relation_point_dimensioned_circles(
        &mut entities,
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&lane),
    )
    .unwrap();

    assert!(matches!(
        entities.get(1).map(|entity| entity.geometry.definition()),
        Some(SketchGeometryDefinition::Circle { center, radius: actual_radius })
            if (*center == Point2::new(1.0, 2.0)) && actual_radius.get() == 2.0
    ));
    assert_eq!(entities[1].geometry_ref.as_deref(), Some("relation"));

    let border = 1.000_000_005;
    let mut drawn = [
        SketchGeometryDefinition::Point {
            position: Point2::new(border + 1.0e-12, 2.0),
        },
        SketchGeometryDefinition::Circle {
            center: Point2::new(border - 1.0e-12, 2.0),
            radius: Length::new(2.0).unwrap(),
        },
    ]
    .into_iter()
    .zip(["center", "circle"])
    .map(|(geometry, name)| {
        SketchEntity::new(
            mint::<SketchEntityId>(&format!("synthetic:test:id#{name}")),
            entities[0].sketch.clone(),
            SketchGeometry::try_from(geometry).unwrap(),
        )
        .with_construction(true)
        .with_native_ref((name == "center").then(|| marker_id.into()))
    })
    .collect::<Vec<_>>();
    project_relation_point_dimensioned_circles(
        &mut drawn,
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&lane),
    )
    .unwrap();
    assert_eq!(drawn.len(), 2);

    let mut ambiguous = entities[..1].to_vec();
    ambiguous.push(
        SketchEntity::new(
            mint::<SketchEntityId>("synthetic:test:id#second-center"),
            entities[0].sketch.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Point {
                position: Point2::new(1.0, 2.0),
            })
            .unwrap(),
        )
        .with_construction(true)
        .with_native_ref(Some(marker_id.into())),
    );
    project_relation_point_dimensioned_circles(
        &mut ambiguous,
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&lane),
    )
    .unwrap();
    assert_eq!(ambiguous.len(), 2);

    let mut missing = entities[..1].to_vec();
    let mut missing_lane = lane.clone();
    missing_lane.relation_instances[0].operands[0].entity_ref = None;
    project_relation_point_dimensioned_circles(
        &mut missing,
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&missing_lane),
    )
    .unwrap();
    assert_eq!(missing.len(), 1);

    let implicit_markers = |stream: &str| {
        let center = format!("{stream}implicit-center");
        [
            {
                lane_marker(
                    &center,
                    feature_ref,
                    1,
                    20,
                    SketchInputKind::Point,
                    Some([0.0, 0.0]),
                )
                .with_test_identity(Some(1), Some(0))
            },
            {
                let mut constructed_marker = lane_marker(
                    &format!("{stream}implicit-relation"),
                    feature_ref,
                    2,
                    25,
                    SketchInputKind::Relation(SketchRelationKind::Distance),
                    None,
                )
                .with_test_identity(Some(1), None);
                constructed_marker.links = crate::records::SketchInputLinks::new(
                    0,
                    vec![
                        SketchInputLink {
                            local_id: 0,
                            entity_ref: center.clone(),
                        },
                        SketchInputLink {
                            local_id: 0,
                            entity_ref: center.clone(),
                        },
                    ],
                );
                constructed_marker
            },
            lane_marker(
                &format!("{stream}implicit-radial"),
                feature_ref,
                3,
                30,
                SketchInputKind::Point,
                Some([0.002, 0.0]),
            )
            .with_test_identity(Some(2), None),
        ]
    };
    let mut implicit_lane = lane.clone();
    implicit_lane.relation_instances[0].operands[0].entity_ref = None;
    implicit_lane.sketch_entities.extend(implicit_markers(""));
    let other_stream = FeatureInputLane {
        sketch_entities: implicit_markers("other-").into(),
        ..bare_lane("other-lane")
    };
    let mut implicit_entities = vec![SketchEntity::new(
        mint::<SketchEntityId>("synthetic:test:id#implicit-center"),
        entities[0].sketch.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Point {
            position: Point2::new(3.0, 4.0),
        })
        .unwrap(),
    )
    .with_construction(true)
    .with_native_ref(Some("implicit-center".into()))];
    project_relation_point_dimensioned_circles(
        &mut implicit_entities,
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        &[implicit_lane, other_stream],
    )
    .unwrap();
    assert!(matches!(
        implicit_entities.get(1).map(|entity| entity.geometry.definition()),
        Some(SketchGeometryDefinition::Circle { center, radius: actual_radius })
            if (*center == Point2::new(3.0, 4.0)) && actual_radius.get() == 2.0
    ));
}

mod direct_circle_carrier;
mod duplicate_link_arc;
mod marker_circle_inputs;
mod point_identity;
mod radial_geometry_tests;
