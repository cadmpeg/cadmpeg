// SPDX-License-Identifier: Apache-2.0
//! The match of a timeline item to the feature of a scope.

use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::ids::ProductDefinitionId;

use super::{documents, scope, timeline, STREAM};
use crate::records::feature::scope::{DesignFeatureKind, DesignParameterScope};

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
