//! Sketch-frame, dimensioned-circle, and nested-profile tests.

use super::marker;
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{DimensionDisplay, Parameter, ParameterValue};
use crate::design_read::relations::{SketchConstraint, SketchConstraintDefinitionInput};
use crate::design_read::sketches::{
    Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
};
use crate::records::operand_tag::NativeOperandTag;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature as NativeFeature, FeatureInputLane, FeatureInputName, FeatureInputOperand,
    FeatureInputOperandKind, FeatureInputReference, FeatureInputRelationInstance, SketchInputKind,
};
use crate::resolved_features::profiles::bind_sketch_profiles;
use crate::resolved_features::transforms::sketch_frame_marker_transform;
use crate::resolved_features::transforms::Axes;
use crate::test_support::design::front_sketch;
use crate::test_support::design::point_entity;
use crate::test_support::history::bare_lane;
use crate::test_support::history::history;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_class;
use crate::test_support::records::input_name;
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::AnnotationBuilder;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

const EPS_MARKER_FRAME: f64 = 1.0e-8;

#[test]
fn sketch_frame_translation_requires_representable_grid_cells() {
    const QUANTUM: f64 = 1.0e-8;
    let sketch = |origin_x, u_axis| Sketch {
        id: mint::<SketchId>("synthetic:test:id#sketch"),
        name: None,
        configuration: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(origin_x, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            u_axis,
        )
        .expect("finite orthonormal frame"),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };
    let aligned = Vector3::new(1.0, 0.0, 0.0);
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let rotated = Vector3::new(diagonal, diagonal, 0.0);
    for u_axis in [aligned, rotated] {
        for origin in [-2e12, -1e12, 1e12, 2e12, f64::MAX] {
            assert!(sketch_frame_marker_transform(&sketch(origin, u_axis), QUANTUM).is_none());
        }
        assert!(sketch_frame_marker_transform(&sketch(1.0, u_axis), QUANTUM).is_some());
        for quantum in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(sketch_frame_marker_transform(&sketch(1.0, u_axis), quantum).is_none());
        }
    }

    let boundary = 2.0_f64.powi(63);
    assert_eq!(
        sketch_frame_marker_transform(&sketch(boundary, aligned), 1.0)
            .expect("negative i64 endpoint")
            .transform()
            .apply((0, 0)),
        Some((i64::MIN, 0))
    );
    assert!(sketch_frame_marker_transform(&sketch(-boundary, aligned), 1.0).is_none());
    let inside = f64::from_bits(boundary.to_bits() - 1);
    assert_eq!(
        sketch_frame_marker_transform(&sketch(-inside, aligned), 1.0)
            .expect("largest f64 below positive 2^63")
            .transform()
            .apply((0, 0)),
        Some((9_223_372_036_854_774_784, 0))
    );
}

#[test]
fn rotated_sketch_frame_projects_native_plane_coordinates() {
    let diagonal = std::f64::consts::FRAC_1_SQRT_2;
    let sketch = Sketch {
        id: mint::<SketchId>("synthetic:test:id#sketch"),
        name: None,
        configuration: None,
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            Point3::new(10.0, 3.0, 20.0),
            Vector3::new(0.0, -1.0, 0.0),
            Vector3::new(diagonal, 0.0, -diagonal),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: None,
    };
    let transform = sketch_frame_marker_transform(&sketch, EPS_MARKER_FRAME)
        .expect("rotated frame")
        .transform();

    assert!(matches!(transform.axes, Axes::Affine(_)));
    assert_eq!(
        transform.apply((1_100_000_000, 1_900_000_000)),
        Some((
            cadmpeg_core::convert::truncate_f64_to_i64((std::f64::consts::SQRT_2 / 1.0e-8).round())
                .expect("rounded coordinate fits i64"),
            0
        ))
    );
}

struct DimensionedCircleFixture {
    feature: Node,
    lane: FeatureInputLane,
}

fn dimensioned_circle_fixture() -> DimensionedCircleFixture {
    let feature = super::sketch_node(
        Some(SketchId::mint("synthetic:test:id#sketch").unwrap()),
        "feature-native",
    );
    let mut horizontal = marker("horizontal-marker", Some([0.020, 0.020]));
    horizontal.reclassify(SketchInputKind::LineOrCircle);
    horizontal = horizontal.with_test_position(horizontal.ordinal(), 0);
    let mut vertical = marker("vertical-marker", Some([0.035, 0.030]));
    vertical.reclassify(SketchInputKind::LineOrCircle);
    vertical = vertical.with_test_position(vertical.ordinal(), 32);
    let mut center = marker("circle-center", Some([0.040, 0.015]));
    center.reclassify(SketchInputKind::LineOrCircle);
    center = center.with_test_position(center.ordinal(), 64);
    let mut native_payload = vec![0; 96];
    for offset in [0, 32, 64] {
        native_payload[offset + 23..offset + 27].copy_from_slice(&[0x04, 0x00, 0x02, 0x00]);
    }
    let relation = FeatureInputRelationInstance {
        id: "circle-relation".into(),
        parent: "lane".into(),
        feature_ref: "feature-native".into(),
        ordinal: 0,
        offset: 80,
        family: FeatureInputRelationFamily::CircleDiameter,
        class_ref: "circle-class".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["circle-scalar".into()],
            Some("circle-scalar".into()),
            None,
        )
        .unwrap(),
        operands: vec![FeatureInputOperand {
            offset: 81,
            reference_ref: "circle-reference".into(),
            kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_8AB6),
            entity_index: 0,
            entity_ref: Some("circle-center".into()),
        }],
    };
    let lane = FeatureInputLane {
        relation_instances: vec![relation],
        sketch_entities: vec![horizontal, vertical, center],
        ..feature_lane("lane", native_payload)
    };
    DimensionedCircleFixture { feature, lane }
}

#[test]
fn declared_entity_handle_circular_carrier_replaces_nested_support_geometry() {
    let native_feature = NativeFeature {
        id: "feature-native".into(),
        parent: "history".into(),
        xml_tag: "Feature".into(),
        tree_parent: None,
        source_id: FeatureSource::from_value(7),
        ordinal: 7,
        name: "Sketch1".into(),
        kind: String::new(),
        input_class: None,
        suppressed: false,
        parameters: BTreeMap::new(),
        dimension_properties: BTreeMap::new(),
        properties: BTreeMap::new(),
        text: None,
        content: Vec::new(),
    };
    let history = history(vec![native_feature]);
    let mut features = vec![Node {
        id: mint::<FeatureId>("synthetic:test:id#feature"),
        name: None,
        suppressed: false,
        native_ref: "feature-native".into(),
        role: Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    }];
    let parameter = Parameter {
        id: mint::<ParameterId>("synthetic:test:id#diameter"),
        owner: Some(features[0].id.clone()),
        ordinal: 0,
        name: "diameter".into(),
        expression: "10".into(),
        display: Some(DimensionDisplay::Diameter),
        value: Some(ParameterValue::Length(Length::new(10.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some("parameter-scalar".into()),
    };
    let kind = FeatureInputOperandKind::Native(NativeOperandTag::try_from(0x81d5).unwrap());
    let operand = FeatureInputOperand {
        offset: 300,
        reference_ref: "reference".into(),
        kind,
        entity_index: 0,
        entity_ref: None,
    };
    let class = input_class("class", "lane", 312, "sgEntHandle");
    let mut center = marker("center", Some([0.010, 0.020]));
    center = center.with_test_position(center.ordinal(), 400);
    center = center.with_test_identity(Some(50), Some(49));
    let mut radial = marker("radial", Some([0.013, 0.024]));
    radial = radial.with_test_position(radial.ordinal(), 410);
    radial = radial.with_test_identity(Some(49), Some(0));
    let lane = FeatureInputLane {
        classes: vec![class.clone()],
        names: vec![FeatureInputName {
            object_id: ObjectId::from_value(7),
            ..input_name("feature-name", "lane", 100, "Sketch1")
        }],
        relation_instances: vec![FeatureInputRelationInstance {
            id: "circle-dimension".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 280,
            family: FeatureInputRelationFamily::CircleDiameter,
            class_ref: class.id.clone(),
            feature_ref: "feature-native".into(),
            scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                vec!["parameter-scalar".into()],
                Some("parameter-scalar".into()),
                None,
            )
            .unwrap(),
            operands: vec![operand.clone()],
        }],
        references: vec![FeatureInputReference {
            id: operand.reference_ref,
            parent: "lane".into(),
            feature_ref: Some("feature-native".into()),
            ordinal: 0,
            offset: operand.offset,
            kind,
            class_ref: Some(class.id),
            object_index: 0,
        }],
        sketch_entities: vec![center, radial],
        ..bare_lane("lane")
    };
    let sketch_id = mint::<SketchId>("synthetic:test:id#support-sketch");
    let entity_id = mint::<SketchEntityId>("synthetic:test:id#support-entity");
    let constraint_id = mint::<SketchConstraintId>("synthetic:test:id#support-constraint");
    let mut sketches = vec![Sketch {
        native_ref: Some("lane".into()),
        ..front_sketch(sketch_id.clone())
    }];
    let mut entities = vec![SketchEntity::new(
        entity_id.clone(),
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(1.0, 0.0),
        })
        .unwrap(),
    )];
    let mut constraints = vec![SketchConstraint {
        id: constraint_id.clone(),
        sketch: sketch_id.clone(),
        definition: crate::design_read::relations::SketchConstraintDefinition::try_from(
            SketchConstraintDefinitionInput::Native {
                native_kind: cadmpeg_core::text::NonBlankString::new("endpoint").unwrap(),
                native_flags: None,
                native_properties: BTreeMap::new(),
                entities: vec![entity_id.clone()],
                parameter: None,
                operands: Vec::new(),
            },
        )
        .unwrap(),
        driving: None,
        native_ref: None,
    }];
    let mut builder = AnnotationBuilder::new();
    let stream =
        cadmpeg_ir::annotations::StreamHandle::new(cadmpeg_ir::stream_name!("test:support"));
    builder.note(&sketch_id, &stream, 200, Some("support"));
    let mut annotations = builder.build();
    let mut builder = AnnotationBuilder::resume(annotations);
    for id in [
        cadmpeg_ir::annotations::AnnotationKey::from(&sketch_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&entity_id),
        cadmpeg_ir::annotations::AnnotationKey::from(&constraint_id),
    ] {
        builder.exactness(id, cadmpeg_ir::Exactness::Derived);
    }
    annotations = builder.build();

    bind_sketch_profiles(
        &mut features,
        crate::resolved_features::profiles::SketchArenas {
            sketches: &mut sketches,
            sketch_entities: &mut entities,
            sketch_constraints: &mut constraints,
            annotations: &mut annotations,
        },
        &[parameter],
        &[history],
        &[lane],
        &crate::resolved_features::profiles::ExactProfiles::default(),
    );

    assert!(sketches.is_empty());
    assert!(entities.is_empty());
    assert!(constraints.is_empty());
    assert!(annotations.provenance.is_empty());
    assert!(annotations.exactness().is_empty());
    assert!(matches!(&features[0].role, Role::Sketch(None)));
}

#[test]
fn out_of_range_grid_points_cannot_be_transformed_as_saturated_cells() {
    use crate::resolved_features::{
        grid::quantize,
        transforms::{Axes, MarkerTransform, Sign},
    };
    let transform = MarkerTransform {
        axes: Axes::Aligned {
            swap: false,
            u: Sign::Positive,
            v: Sign::Positive,
        },
        translation: (0, 0),
    };
    assert_eq!(
        transform.apply(quantize(cadmpeg_ir::math::Point2::new(1e14, 0.), 1e-6)),
        None
    );
    assert_eq!(
        transform.apply(quantize(cadmpeg_ir::math::Point2::new(1., 2.), 0.5)),
        Some((2, 4))
    );
}

#[test]
fn numerical_ranges_sketch_matrix_refuses_unrepresentable_axes() {
    for (scale, accepted) in [(1.0, true), (1e8, false)] {
        let sketch = Sketch {
            id: mint::<SketchId>("synthetic:test:sketch#scaled-frame"),
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(scale, 0., 0.),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        };
        assert_eq!(
            sketch_frame_marker_transform(&sketch, 1.0).is_some(),
            accepted
        );
    }
}

#[test]
fn direct_marker_votes_do_not_build_unused_fallback_matches() {
    let DimensionedCircleFixture {
        mut lane, feature, ..
    } = dimensioned_circle_fixture();
    lane.sketch_entities.truncate(2);
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let mut entities = Vec::new();
    for (i, marker) in lane.sketch_entities.iter_mut().enumerate() {
        marker.reclassify(SketchInputKind::Point);
        let [u, v] = marker.coordinates_m.unwrap().get();
        entities.push(
            point_entity(
                format!("synthetic:test:point#{i}"),
                &sketch,
                Point2::new(u * 1000.0 + 7.0, v * 1000.0 + 11.0),
            )
            .with_native_ref(Some(marker.id().into())),
        );
    }
    for i in 0..4096 {
        entities.push(point_entity(
            format!("synthetic:test:unbound#{i}"),
            &sketch,
            Point2::new(f64::from(i), f64::from(i * i)),
        ));
    }
    let nodes = [feature];
    let result = crate::resolved_features::relation_loci::marker_transform_candidates_by_feature(
        &nodes,
        &[],
        &entities,
        &[lane],
    );
    let candidates = &result["feature-native"];
    assert_eq!(candidates.len(), 1);
    assert_eq!(
        candidates[0].apply((0, 0)),
        Some((700_000_000, 1_100_000_000))
    );
}

#[test]
fn compatible_marker_transform_scores_all_axis_mappings() {
    use crate::resolved_features::grid::GridPoint;
    use crate::resolved_features::transforms::compatible_marker_transform_candidates;
    use std::collections::{HashMap, HashSet};
    let markers = [(0, 0), (5, 0), (2, 7), (11, 3)];
    let mut compatible = HashMap::<GridPoint, HashSet<GridPoint>>::new();
    for &(u, v) in &markers {
        let loci = markers
            .iter()
            .map(|&(lu, lv)| GridPoint::from((lu, -lv)))
            .collect();
        compatible.insert(GridPoint::from((u, v)), loci);
    }
    let candidates = compatible_marker_transform_candidates(&compatible);
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0].apply((2, 7)), Some((2, -7)));
}
