// SPDX-License-Identifier: Apache-2.0

use crate::feature::node::Node;
use crate::feature::operation::Operation;
use crate::feature::{FeatureProjection, PmDcPatternFeature};
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::loss::InventorLossCode;
use crate::test_support::mirror::{pattern, refusal_cases, Fixture};

fn history_of(fixture: &Fixture, source: PmDcPatternFeature) -> FeatureProjection {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    fixture.project_history(&ctx, source).expect("history")
}

fn mirror_node<'a>(projected: &'a FeatureProjection, record: &str) -> &'a Node {
    projected
        .nodes
        .iter()
        .find(|feature| feature.record == record)
        .expect("mirror")
}

#[test]
fn refused_mirror_operands_reach_the_feature_projection_loss_list() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for (name, fixture, source) in refusal_cases() {
        let native = source.id();
        let projected = fixture
            .project_history(&ctx, source)
            .expect("history projection");
        let feature = projected
            .nodes
            .iter()
            .find(|node| node.record == native)
            .expect("retained native mirror");
        assert!(feature.native(&projected.operations).is_some(), "{name}");
        assert_eq!(projected.mirror_losses.len(), 1, "{name}");
        let expected = match crate::test_support::mirror::refusal_code(&name) {
            "feature.mirror-boolean-native" => InventorLossCode::FeatureMirrorBooleanNative,
            "feature.mirror-instance-map-native" => {
                InventorLossCode::FeatureMirrorInstanceMapNative
            }
            _ => InventorLossCode::FeatureMirrorOperandsNative,
        };
        assert_eq!(projected.mirror_losses[0].code, expected.note("test").code);
        if name == "true slot 11" {
            assert_eq!(
                projected.mirror_losses[0].message,
                "Mirror slot 11 has a true Boolean with an unresolved construction role."
            );
        }
        assert_eq!(
            projected.mirror_losses[0].code.local_code(),
            crate::test_support::mirror::refusal_code(&name),
            "{name}"
        );
    }
}

#[test]
fn admitted_mirror_modes_reach_the_history_with_ordered_seeds_and_results() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    for body in [false, true] {
        let fixture = Fixture::new(body);
        let source = pattern(19, body, if body { &[] } else { &[5, 3] }, &[]);
        let native = source.id();
        let projected = fixture
            .project_history(&ctx, source)
            .expect("history projection");
        let feature = projected
            .nodes
            .iter()
            .find(|node| node.record == native)
            .expect("neutral mirror");
        let Some(Operation::Pattern { seeds, .. }) = projected.operations.get(&feature.record)
        else {
            panic!("pattern")
        };
        assert_eq!(seeds.len(), if body { 1 } else { 2 });
        assert_eq!(projected.results.len(), 1);
        assert!(projected.mirror_losses.is_empty());
    }
}

#[test]
fn mirror_body_copy_reaches_history_with_the_generated_result_and_no_loss() {
    let (fixture, source) = crate::test_support::mirror::new_body_form();
    let native = source.id();
    let projected = history_of(&fixture, source);
    let feature = mirror_node(&projected, &native);
    assert!(matches!(
        projected.operations.get(&feature.record),
        Some(Operation::MirrorBodies { .. })
    ));
    assert_eq!(projected.results.len(), 1);
    assert_eq!(
        projected.results[0].bodies[0].as_str(),
        fixture.properties.last().expect("output").id()
    );
    assert!(projected.mirror_losses.is_empty());
    assert!(!projected
        .nodes
        .iter()
        .any(|feature| feature.record == fixture.generated_features[0].id()));
}

#[test]
fn replacement_reaches_history_with_the_selected_body_and_no_loss() {
    let (fixture, source) = crate::test_support::mirror::replacement_form();
    let native = source.id();
    let projected = history_of(&fixture, source);
    let feature = mirror_node(&projected, &native);
    assert!(matches!(
        projected.operations.get(&feature.record),
        Some(Operation::MirrorBodies { .. })
    ));
    assert_eq!(projected.results.len(), 1);
    assert_eq!(
        projected.results[0].bodies[0].as_str(),
        fixture.properties[3].id()
    );
    assert!(projected.mirror_losses.is_empty());
}

#[test]
fn mirror_plane_supplied_by_an_unplaced_or_later_work_plane_stays_native() {
    use crate::test_support::mirror::SupplierPlacement;

    for placement in [SupplierPlacement::After, SupplierPlacement::Unplaced] {
        let (fixture, source) = crate::test_support::mirror::replacement_form();
        let fixture = fixture
            .with_supplying_plane()
            .with_supplier_placement(placement);
        let native = source.id();
        let projected = history_of(&fixture, source);
        let feature = mirror_node(&projected, &native);
        assert!(matches!(
            projected.operations.get(&feature.record),
            Some(Operation::MirrorBodies { plane, .. }) if plane.record == fixture.planes[0].id()
        ));
        assert!(projected.mirror_losses.is_empty());
    }
}

#[test]
fn mirror_plane_supplied_by_preceding_work_plane_links_datum_feature() {
    let (fixture, source) = crate::test_support::mirror::supplied_form();
    let native = source.id();
    let projected = history_of(&fixture, source);
    let feature = mirror_node(&projected, &native);
    let expected = crate::record_identity::history_feature_id(&fixture.planes[1].identity)
        .expect("supplier id");
    assert!(matches!(
        projected.operations.get(&feature.record),
        Some(Operation::MirrorBodies { plane, .. }) if plane.supplier.as_ref() == Some(&expected)
    ));
    assert!(projected.mirror_losses.is_empty());
}
