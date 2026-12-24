// SPDX-License-Identifier: Apache-2.0
//! The match of a timeline item to the feature of a scope.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::ids::ProductDefinitionId;

use super::{documents, scope, tail_flags, timeline, STREAM};
use crate::records::entity_header::DesignTimelineItemTail;
use crate::records::feature::scope::{
    DesignFeatureKind, DesignParameterScope, DesignScopeTailFlags,
};

const MEMBER: &str =
    "f3d:0574d3e0-934b-4a4e-a78b-7f54f53c2287.f3d@FusionAssetName[Active]/Design1/BulkStream.dat";

/// The features of one timeline of `items` in `stream`.
fn items_of(stream: &str, scopes: &[DesignParameterScope], items: &[u64]) -> Vec<Feature> {
    documents(scopes, &[timeline(stream, 0, items)], &[])
        .0
        .into_values()
        .next()
        .unwrap()
        .features
}

fn is_timeline_item(feature: &Feature) -> bool {
    matches!(
        &feature.definition.operation,
        FeatureOperation::Native { kind, .. } if kind.as_str() == "f3d:timeline-item"
    )
}

/// The id of a feature is the id of the archive member's own feature, with the
/// key of the member in front of its scope.
#[test]
fn an_item_is_matched_to_the_feature_of_its_record() {
    for (stream, key) in [
        (MEMBER, "0574d3e0-934b-4a4e-a78b-7f54f53c2287.f3d@"),
        (STREAM, ""),
    ] {
        let scopes = [
            scope(stream, DesignFeatureKind::Extrude, 20),
            scope(stream, DesignFeatureKind::Extrude, 10),
        ];
        let got = items_of(stream, &scopes, &[10, 20]);
        let ids = got
            .iter()
            .map(|feature| feature.id.as_str().to_owned())
            .collect::<Vec<_>>();
        let expected = [10, 20].map(|record| {
            let alone = crate::ids::neutral_feature_id_parts(STREAM, "Extrude", 1, record);
            alone.as_str().replacen("f3d:", &format!("f3d:{key}"), 1)
        });
        assert_eq!(ids, expected, "{stream}");
        assert!(got.iter().all(|feature| !is_timeline_item(feature)));
    }
}

/// The item of an `Assemble` envelope takes the feature of the `JointOrigin`
/// it binds: the scope order places the scope at the item's position. The
/// record of the item states no feature.
#[test]
fn an_item_takes_the_feature_that_the_order_places_at_its_position() {
    let origin = scope(STREAM, DesignFeatureKind::JointOrigin, 501);
    let own = scope(STREAM, DesignFeatureKind::Extrude, 10);
    let mut stored = crate::design::features::read(
        std::slice::from_ref(&origin),
        &crate::design::feature_project::scope_order::ScopeOrder {
            positions: [((STREAM, 501), 1)].into_iter().collect(),
            ..Default::default()
        },
        &[],
        &mut Vec::new(),
    );
    stored.extend(crate::design::features::read(
        std::slice::from_ref(&own),
        &crate::design::feature_project::scope_order::ScopeOrder {
            positions: [((STREAM, 10), 0)].into_iter().collect(),
            ..Default::default()
        },
        &[],
        &mut Vec::new(),
    ));
    let got = crate::test_support::with_decode_context(|ctx| {
        crate::design_v11::timeline::project(
            ctx,
            &stored,
            &[own.clone(), origin.clone()],
            &[timeline(STREAM, 0, &[10, 500])],
            &[],
            &[],
            &mut Vec::new(),
        )
    })
    .unwrap();
    let ids = got[""]
        .features
        .iter()
        .map(|feature| &feature.id)
        .collect::<Vec<_>>();
    assert_eq!(ids, [&stored[1].id, &stored[0].id]);
}

/// The suppression of the feature of `feature`, which the order places at the
/// item 500 of the scope `item`, where the record of the item ends with `tail`.
fn placed_suppression(
    item: Option<DesignParameterScope>,
    feature: &DesignParameterScope,
    tail: DesignScopeTailFlags,
) -> Option<Dimension<bool>> {
    let stored = crate::design::features::read(
        std::slice::from_ref(feature),
        &crate::design::feature_project::scope_order::ScopeOrder {
            positions: [((STREAM, feature.record_index), 0)].into_iter().collect(),
            ..Default::default()
        },
        &[],
        &mut Vec::new(),
    );
    let scopes = item
        .into_iter()
        .chain([feature.clone()])
        .collect::<Vec<_>>();
    let timeline = timeline(STREAM, 0, &[500])
        .with_item_tails(vec![DesignTimelineItemTail {
            record_index: 500,
            flags: tail,
            parameter_owner_record_indices: Vec::new(),
            unlinked_derive: false,
        }])
        .expect("the tail names the item");
    let mut got = crate::test_support::with_decode_context(|ctx| {
        crate::design_v11::timeline::project(
            ctx,
            &stored,
            &scopes,
            &[timeline],
            &[],
            &[],
            &mut Vec::new(),
        )
    })
    .unwrap();
    let mut features = got.remove("").expect("the root document").features;
    assert_eq!(features.len(), 1);
    assert_eq!(features[0].id, stored[0].id);
    features.remove(0).suppressed
}

#[test]
fn the_active_configuration_of_a_placed_feature_stands_over_the_item_tail() {
    let clear = tail_flags([false; 2], false, false);
    let suppressed = tail_flags([false, true], true, false);
    let envelope = scope(STREAM, DesignFeatureKind::Assemble, 500);
    let mut origin = scope(STREAM, DesignFeatureKind::JointOrigin, 501);
    for (configured, tail, expected) in [
        (Some(true), clear, true),
        (Some(false), suppressed, false),
        (None, clear, false),
        (None, suppressed, true),
    ] {
        origin.configured_suppression = configured;
        assert_eq!(
            placed_suppression(Some(envelope.clone()), &origin, tail),
            Some(Dimension::Literal(expected)),
            "{configured:?}, {tail:?}"
        );
    }
}

#[test]
fn a_suppressed_item_suppresses_the_feature_of_the_scope_it_owns() {
    let mut owned = scope(STREAM, DesignFeatureKind::BaseFeature, 501);
    for (own, tail, expected) in [
        (false, true, true),
        (true, false, true),
        (false, false, false),
    ] {
        owned.tail_flags = Some(tail_flags([false, own], own, false));
        assert_eq!(
            placed_suppression(None, &owned, tail_flags([false, tail], tail, false)),
            Some(Dimension::Literal(expected)),
            "scope {own}, item {tail}"
        );
    }
}

#[test]
fn an_item_with_no_scope_of_its_record_is_a_timeline_item() {
    for scopes in [
        Vec::new(),
        vec![scope(STREAM, DesignFeatureKind::Extrude, 100)],
    ] {
        let got = items_of(STREAM, &scopes, &[10]);
        assert_eq!(got.len(), 1);
        assert!(got.iter().all(is_timeline_item));
    }
}

#[test]
fn only_a_feature_of_the_root_document_names_its_owner_as_component() {
    let own =
        ProductDefinitionId::mint("f3d:0574d3e0-934b-4a4e-a78b-7f54f53c2287.f3d@model:component#c")
            .unwrap();
    let root = ProductDefinitionId::mint("f3d:model:component#a").unwrap();
    let item = |stream| {
        let extrude = scope(stream, DesignFeatureKind::Extrude, 10);
        items_of(stream, &[extrude], &[10]).remove(0)
    };
    let member = item(MEMBER);
    assert_eq!(crate::design_v11::member_component(&member, &own), None);
    assert_eq!(crate::design_v11::member_component(&member, &root), None);
    assert_eq!(
        crate::design_v11::member_component(&item(STREAM), &root),
        Some(root.clone())
    );
}
