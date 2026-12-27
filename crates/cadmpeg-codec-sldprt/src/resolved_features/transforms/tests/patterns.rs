//! Pattern input and line-reference binding tests.

use super::marker;
use crate::classification::FeatureInputRelationFamily;
use crate::design_read::parameters::{Parameter, ParameterValue};
use crate::design_read::relations::SketchConstraintDefinitionInput;
use crate::design_read::sketches::SketchGeometryDefinition;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputRelationInstance,
};
use crate::resolved_features::relation_geometry::project_relation_bindings;
use crate::resolved_features::relation_geometry::project_relation_point_geometry;
use crate::resolved_features::relation_geometry::project_relation_solved_line_geometry;
use crate::resolved_features::relation_geometry::project_relation_solved_point_geometry;
use crate::resolved_features::relation_loci::profile_loci_by_marker;
use crate::resolved_features::relation_loci::typed_relation_definition;
use crate::test_support::design::front_sketch;
use crate::test_support::design::line_entity;
use crate::test_support::design::point_entity;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;
use std::collections::{BTreeMap, HashMap};

#[test]
fn point_line_projection_uses_the_resolved_point_when_marker_frames_are_ambiguous() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        b"relation test",
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let sketch_id = mint::<SketchId>("synthetic:test:id#sketch");
    let sketch = front_sketch(sketch_id.clone());
    let feature = super::sketch_node(Some(sketch_id.clone()), "feature-native");
    let line = |id: &str, start: [f64; 2], end: [f64; 2]| {
        line_entity(
            id,
            &sketch_id,
            Point2::new(start[0], start[1]),
            Point2::new(end[0], end[1]),
        )
    };
    let mut entities = vec![
        line(
            "synthetic:test:id#profile-bottom",
            [0.0, -20.0],
            [70.0, -20.0],
        ),
        line("synthetic:test:id#profile-top", [0.0, 0.0], [70.0, 0.0]),
        line("synthetic:test:id#profile-left", [0.0, -20.0], [0.0, 0.0]),
        line(
            "synthetic:test:id#profile-right",
            [70.0, 0.0],
            [70.0, -20.0],
        ),
        point_entity(
            "synthetic:test:id#resolved-point",
            &sketch_id,
            Point2::new(85.0, -10.0),
        )
        .with_construction(true)
        .with_native_ref(Some("point-4".into())),
    ];
    let coordinates_m = [
        [0.0, 0.0],
        [0.07, 0.0],
        [0.0, -0.02],
        [0.0, 0.0],
        [0.015, -0.01],
    ];
    let markers = coordinates_m
        .into_iter()
        .enumerate()
        .map(|(index, coordinates_m)| {
            let mut marker = marker(&format!("point-{index}"), Some(coordinates_m));
            marker = marker.with_test_position(
                marker.ordinal(),
                cadmpeg_core::decode::u64_from_index(index),
            );
            marker
        })
        .collect::<Vec<_>>();
    let relation = FeatureInputRelationInstance {
        id: "relation-point-line-ambiguous".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 100,
        family: FeatureInputRelationFamily::PointLineDistance,
        class_ref: "class".into(),
        feature_ref: "feature-native".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap(),
        operands: vec![
            FeatureInputOperand {
                offset: 101,
                reference_ref: "point-reference".into(),
                kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_81DD),
                entity_index: 4,
                entity_ref: Some("point-4".into()),
            },
            FeatureInputOperand {
                offset: 102,
                reference_ref: "line-reference".into(),
                kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_81E7),
                entity_index: 1,
                entity_ref: None,
            },
        ],
    };
    let lane = FeatureInputLane {
        id: "lane#test".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: vec![relation],
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: markers,
    };
    let parameter = Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: Some(feature.id.clone()),
        ordinal: 0,
        name: "D1".into(),
        expression: "15mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(15.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some("scalar".into()),
    };
    let nodes = std::slice::from_ref(&feature);
    let transforms =
        crate::resolved_features::relation_loci::marker_transform_candidates_by_feature(
            nodes,
            std::slice::from_ref(&sketch),
            &entities,
            std::slice::from_ref(&lane),
        );
    assert!(transforms["feature-native"].len() > 1);
    project_relation_solved_line_geometry(
        &mut entities,
        std::slice::from_ref(&sketch),
        std::slice::from_ref(&feature),
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&lane),
    );
    let solver_line = entities
        .iter()
        .find(|entity| entity.geometry_ref.as_deref() == Some("feature-native:solver-line:1"))
        .expect("resolved point selects one solver line");
    assert!(matches!(*solver_line.geometry.definition(),
        SketchGeometryDefinition::Line { start, end }
            if start == Point2::new(70.0, -20.0) && end == Point2::new(70.0, 0.0)
    ));
    let mut constraints = Vec::new();
    project_relation_bindings(
        &ctx,
        &mut constraints,
        std::slice::from_ref(&sketch),
        std::slice::from_ref(&feature),
        &entities,
        std::slice::from_ref(&parameter),
        std::slice::from_ref(&lane),
    )
    .unwrap();
    let [constraint] = constraints.as_slice() else {
        panic!("one point-line constraint");
    };
    assert!(matches!(
        constraint.definition.kind(),
        SketchConstraintDefinitionInput::DistanceLoci { first, second, .. }
            if first == &SketchLocus::Entity(mint::<SketchEntityId>("synthetic:test:id#resolved-point"))
                && second == &SketchLocus::Entity(solver_line.id().clone())
    ));
}

#[test]
fn reused_point_handle_gets_one_solved_locus_per_dimension_relation() {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        b"relation test",
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .unwrap();
    let sketch = mint::<SketchId>("synthetic:test:id#sketch");
    let feature = super::sketch_node(Some(sketch.clone()), "feature-native");
    let point = |id: &str, marker: Option<&str>, u: f64| {
        point_entity(id, &sketch, Point2::new(u, 0.0)).with_native_ref(marker.map(str::to_owned))
    };
    let mut entities = vec![
        point("synthetic:test:id#origin", Some("known-a"), 0.0),
        point("synthetic:test:id#middle", Some("known-b"), 5.0),
        point("synthetic:test:id#far", None, 12.0),
    ];
    let known_a = marker("known-a", Some([0.0, 0.0]));
    let known_b = marker("known-b", Some([0.005, 0.0]));
    let missing = marker("missing", None);
    let operand = |index: usize, marker: &str| FeatureInputOperand {
        offset: cadmpeg_core::decode::u64_from_index(index),
        reference_ref: format!("reference-{index}"),
        kind: FeatureInputOperandKind::D6,
        entity_index: u16::try_from(index).expect("test index fits u16"),
        entity_ref: Some(marker.into()),
    };
    let relation =
        |id: &str, offset: u64, family: FeatureInputRelationFamily, known: &str, scalar: &str| {
            FeatureInputRelationInstance {
                id: id.into(),
                parent: "lane".into(),
                ordinal: 0,
                offset,
                family,
                class_ref: "class".into(),
                feature_ref: "feature-native".into(),
                scalars: crate::records::relation_scalars::RelationScalars::from_refs(
                    vec![scalar.into()],
                    Some(scalar.into()),
                    None,
                )
                .unwrap(),
                operands: vec![operand(0, known), operand(1, "missing")],
            }
        };
    let relations = vec![
        relation(
            "relation-a",
            10,
            FeatureInputRelationFamily::PointPointDistance,
            "known-a",
            "scalar-a",
        ),
        relation(
            "relation-b",
            20,
            FeatureInputRelationFamily::PointPointDistance,
            "known-b",
            "scalar-b",
        ),
        relation(
            "relation-c",
            30,
            FeatureInputRelationFamily::PointPointHorizontalDistance,
            "known-b",
            "scalar-c",
        ),
    ];
    let lane = FeatureInputLane {
        id: "lane#test".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: Vec::new(),
        names: Vec::new(),
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: relations.clone(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: vec![known_a, known_b, missing],
    };
    let parameter = |id: &str, scalar: &str, distance: f64| Parameter {
        id: ParameterId::mint(id).expect("identity grammar"),
        owner: Some(feature.id.clone()),
        ordinal: 0,
        name: id.to_string(),
        expression: format!("{distance}mm"),
        display: None,
        value: Some(ParameterValue::Length(Length::new(distance).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: Some(scalar.into()),
    };
    let parameters = vec![
        parameter("synthetic:test:id#distance-a", "scalar-a", 5.0),
        parameter("synthetic:test:id#distance-b", "scalar-b", 7.0),
        parameter("synthetic:test:id#distance-c", "scalar-c", 7.0),
    ];

    project_relation_point_geometry(
        &mut entities,
        &[],
        std::slice::from_ref(&feature),
        std::slice::from_ref(&lane),
        &crate::resolved_features::stream_readings::SolidEdges::default(),
    );
    project_relation_solved_point_geometry(
        &ctx,
        &mut entities,
        &[],
        std::slice::from_ref(&feature),
        &parameters,
        std::slice::from_ref(&lane),
        &mut Vec::new(),
    )
    .unwrap();

    let solved = entities
        .iter()
        .filter(|entity| entity.id().as_str().contains("dimension-point:"))
        .collect::<Vec<_>>();
    assert_eq!(solved.len(), 3);
    assert!(matches!(*solved[0].geometry.definition(),
        SketchGeometryDefinition::Point { position } if position == Point2::new(5.0, 0.0)
    ));
    assert!(matches!(*solved[1].geometry.definition(),
        SketchGeometryDefinition::Point { position } if position == Point2::new(12.0, 0.0)
    ));
    assert!(matches!(*solved[2].geometry.definition(),
        SketchGeometryDefinition::Point { position } if position == Point2::new(12.0, 0.0)
    ));
    assert_ne!(solved[0].geometry_ref, solved[1].geometry_ref);
    assert_ne!(solved[1].geometry_ref, solved[2].geometry_ref);

    let markers = lane
        .sketch_entities
        .iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let loci = profile_loci_by_marker(
        &ctx,
        std::slice::from_ref(&feature),
        &[],
        &entities,
        std::slice::from_ref(&lane),
    )
    .expect("find the profile loci for each marker");
    for (index, relation) in relations.iter().enumerate() {
        let definition = typed_relation_definition(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            relation,
            Some(&parameters[index]),
            &sketch,
            &entities,
            &markers,
            &loci,
        )
        .unwrap();
        let second = match definition {
            Some(
                SketchConstraintDefinitionInput::DistanceLoci { second, .. }
                | SketchConstraintDefinitionInput::HorizontalDistance { second, .. },
            ) => second,
            other => panic!("unexpected relation definition: {other:?}"),
        };
        assert_eq!(second, SketchLocus::Entity(solved[index].id().clone()));
    }
}
