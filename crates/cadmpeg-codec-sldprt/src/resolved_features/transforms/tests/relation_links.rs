//! Relation link identity tests.

use super::marker;
use crate::records::operand_tag::NativeOperandTag;
use crate::records::{
    FeatureInputLane, FeatureInputOperand, FeatureInputOperandKind, FeatureInputScalar,
    FeatureInputScalarRole, SketchInputKind, SketchInputLink, SketchRelationKind,
};
use crate::resolved_features::endpoints::inferred_point_coordinates_by_index;
use crate::resolved_features::relation_loci::MarkerLoci;
use crate::resolved_features::typed_relations::marker_owns_constraint;
use crate::resolved_features::typed_relations::typed_marker_relation_definition;
use crate::test_support::history::bare_lane;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

#[test]
fn self_link_does_not_make_a_relation_operand_bearing() {
    let mut relation = marker("relation", Some([0.0, 0.0]));
    relation.reclassify(SketchInputKind::Relation(SketchRelationKind::Perpendicular));
    relation.links = crate::records::SketchInputLinks::new(
        0,
        vec![SketchInputLink {
            local_id: 0,
            entity_ref: relation.id().to_string(),
        }],
    );
    let markers = HashMap::from([(relation.id(), &relation)]);

    assert!(!marker_owns_constraint(&relation, &markers));
    assert_eq!(
        typed_marker_relation_definition(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &relation,
            &markers,
            &MarkerLoci::default()
        )
        .unwrap(),
        None
    );

    let mut collision = marker("collision", Some([1.0, 0.0]));
    collision = collision.with_test_identity(collision.object_index(), Some(7));
    let mut relation = marker("relation", None);
    relation.reclassify(SketchInputKind::Relation(SketchRelationKind::Tangent));
    relation = relation.with_test_identity(relation.object_index(), Some(7));
    relation = relation.with_test_identity(Some(8), relation.local_id());
    relation.links = crate::records::SketchInputLinks::new(
        0,
        vec![
            SketchInputLink {
                local_id: 7,
                entity_ref: collision.id().to_string(),
            },
            SketchInputLink {
                local_id: 7,
                entity_ref: collision.id().to_string(),
            },
        ],
    );
    let markers = HashMap::from([(relation.id(), &relation), (collision.id(), &collision)]);

    assert!(!marker_owns_constraint(&relation, &markers));
    assert_eq!(
        typed_marker_relation_definition(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &relation,
            &markers,
            &MarkerLoci::default()
        )
        .unwrap(),
        None
    );
}

#[test]
fn ambiguous_driving_point_distance_does_not_assign_solver_points() {
    let mut first = marker("first", Some([0.0, 0.0]));
    first = first.with_test_position(first.ordinal(), 0);
    let mut second = marker("second", Some([1.0, 0.0]));
    second = second.with_test_position(second.ordinal(), 1);
    let mut third = marker("third", Some([2.0, 0.0]));
    third = third.with_test_position(third.ordinal(), 2);
    let operand = |index| FeatureInputOperand {
        offset: u64::from(index),
        reference_ref: format!("reference-{index}"),
        kind: FeatureInputOperandKind::Native(NativeOperandTag::TAG_8100),
        entity_index: index,
        entity_ref: None,
    };
    let lane = FeatureInputLane {
        scalars: vec![FeatureInputScalar {
            id: "distance".into(),
            parent: "lane".into(),
            feature_ref: Some("feature-native".into()),
            ordinal: 0,
            offset: 0,
            object_id: Some(0),
            name: "name".into(),
            value: Some(cadmpeg_ir::scalar::FiniteReal::new(1.0).expect("finite test scalar")),
            role: FeatureInputScalarRole::Driving,
            operands: vec![operand(12), operand(13)],
            archive_class: None,
            archive_object_id: None,
        }],
        sketch_entities: vec![first, second, third],
        ..bare_lane("lane")
    };

    assert!(inferred_point_coordinates_by_index(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &lane,
        "feature-native",
        &mut Vec::new(),
    )
    .unwrap()
    .is_empty());
}

#[test]
fn a_layered_marker_link_graph_resolves_each_marker_once() {
    const LAYERS: usize = 24;
    const WIDTH: usize = 3;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let id = |layer: usize, column: usize| format!("marker-{layer}-{column}");
    let mut markers = Vec::new();
    for layer in 0..LAYERS {
        for column in 0..WIDTH {
            let mut node = marker(&id(layer, column), None);
            if layer + 1 < LAYERS {
                node.links = crate::records::SketchInputLinks::new(
                    0,
                    (0..WIDTH)
                        .map(|next| SketchInputLink {
                            local_id: u16::try_from(next).unwrap(),
                            entity_ref: id(layer + 1, next),
                        })
                        .collect(),
                );
            }
            markers.push(node);
        }
    }
    let first = mint::<SketchEntityId>("synthetic:test:id#first");
    let second = mint::<SketchEntityId>("synthetic:test:id#second");
    let loci_by_marker = (0..WIDTH)
        .map(|column| {
            (
                id(LAYERS - 1, column),
                vec![
                    SketchLocus::Start(first.clone()),
                    SketchLocus::End(second.clone()),
                ],
            )
        })
        .collect::<HashMap<_, _>>();
    let markers_by_id = markers
        .iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let entities = crate::resolved_features::transforms::marker_entities(
        &ctx,
        "marker-0-0",
        &markers_by_id,
        &loci_by_marker,
        crate::resolved_features::transforms::MarkerEntityFilter::All,
    )
    .unwrap();
    assert_eq!(entities, vec![first, second]);
}

#[test]
fn a_marker_link_graph_that_is_too_large_to_walk_names_no_entity() {
    const MARKERS: usize = 10;
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let id = |index: usize| format!("marker-{index}");
    let markers = (0..MARKERS)
        .map(|index| {
            let mut node = marker(&id(index), None);
            node.links = crate::records::SketchInputLinks::new(
                0,
                (0..MARKERS)
                    .filter(|other| *other != index)
                    .map(|other| SketchInputLink {
                        local_id: u16::try_from(other).unwrap(),
                        entity_ref: id(other),
                    })
                    .collect(),
            );
            node
        })
        .collect::<Vec<_>>();
    let entity = mint::<SketchEntityId>("synthetic:test:id#first");
    let loci_by_marker = HashMap::from([(id(1), vec![SketchLocus::Start(entity)])]);
    let markers_by_id = markers
        .iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let entities = crate::resolved_features::transforms::marker_entities(
        &ctx,
        "marker-0",
        &markers_by_id,
        &loci_by_marker,
        crate::resolved_features::transforms::MarkerEntityFilter::All,
    )
    .unwrap();
    assert!(entities.is_empty(), "{entities:?}");
}

#[test]
fn a_marker_whose_links_contradict_through_another_marker_names_no_entity() {
    let linked = |name: &str, links: &[&str]| {
        let mut node = marker(name, None);
        node.links = crate::records::SketchInputLinks::new(
            0,
            links
                .iter()
                .map(|target| SketchInputLink {
                    local_id: 0,
                    entity_ref: (*target).to_string(),
                })
                .collect(),
        );
        node
    };
    let markers = [
        linked("start", &["sole", "fork"]),
        linked("fork", &["left", "right"]),
    ];
    let loci_by_marker = ["sole", "left", "right"]
        .map(|name| {
            let entity = mint::<SketchEntityId>(&format!("synthetic:test:id#{name}"));
            (name.to_string(), vec![SketchLocus::Start(entity)])
        })
        .into_iter()
        .collect::<HashMap<_, _>>();
    let markers_by_id = markers
        .iter()
        .map(|marker| (marker.id(), marker))
        .collect::<HashMap<_, _>>();
    let entities = crate::resolved_features::transforms::marker_entities(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        "start",
        &markers_by_id,
        &loci_by_marker,
        crate::resolved_features::transforms::MarkerEntityFilter::All,
    )
    .unwrap();
    assert!(entities.is_empty(), "{entities:?}");
}
