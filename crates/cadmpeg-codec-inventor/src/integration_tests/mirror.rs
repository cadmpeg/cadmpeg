// SPDX-License-Identifier: Apache-2.0

use crate::feature::node::NodeKind;
use crate::feature::operation::Operation;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::serde_erase::json;

use crate::loss::InventorLossCode;
use crate::test_support::mirror::{pattern, refusal_cases, Fixture};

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
fn mirrors_without_a_history_or_with_multiple_segments_keep_the_pinned_loss() {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let design = crate::design::DesignInventory {
        parameters: Vec::new(),
        expressions: Vec::new(),
        units: Vec::new(),
        parameter_tables: Vec::new(),
        model_roots: Vec::new(),
        brep_segments: Vec::new(),
        issues: Vec::new(),
        opaque_base_units: std::collections::HashMap::default(),
        assembly: crate::design::AssemblyDesignRecords::default(),
        display_units: crate::design::DocumentDisplayUnits::default(),
    };
    let sketch = crate::sketch::SketchInventory {
        projection_links: Vec::new(),
        edge_items: Vec::new(),
        selector_sources: Vec::new(),
        sketches: Vec::new(),
        entities: Vec::new(),
        transforms: Vec::new(),
        directions: Vec::new(),
        constraints: Vec::new(),
        text_members: Vec::new(),
        issues: Vec::new(),
    };
    for count in [1, 2] {
        let mut inventory = crate::feature::FeatureInventory::default();
        for index in 0..count {
            let mut source = pattern(19, false, &[3], &[]);
            source.identity.segment_token =
                cadmpeg_ir::ids::IdentityKey::try_new(format!("segment-{index}"))
                    .expect("segment key");
            inventory.pattern_features.push(source);
        }
        let projected = crate::feature::project(
            &ctx,
            &inventory,
            &design,
            &sketch,
            &crate::sketch::spatial::Inventory::default(),
            &[],
            &crate::feature::ProjectedSketches {
                sketches: &[],
                entities: &[],
                open_sketches: &[],
                open_entities: &[],
                profile_bodies: &[],
                result_model: None,
                result_states: None,
            },
        )
        .expect("native history");
        assert!(projected.nodes.is_empty());
        assert_eq!(projected.unresolved_features, count);
        assert_eq!(projected.mirror_losses.len(), count);
        assert!(projected
            .mirror_losses
            .iter()
            .all(|loss| { loss.code.local_code() == "feature.mirror-operands-native" }));
    }
}

#[test]
fn mirror_body_copy_reaches_history_with_the_generated_result_and_no_loss() {
    let (fixture, source) = crate::test_support::mirror::new_body_form();
    let native = source.id();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projected = fixture.project_history(&ctx, source).expect("history");
    let feature = projected
        .nodes
        .iter()
        .find(|feature| feature.record == native)
        .expect("mirror");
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
fn mirror_unproved_generated_flags_emit_the_pinned_instance_map_loss() {
    let (mut fixture, source) = crate::test_support::mirror::new_body_form();
    let mut node = json::to_value(&fixture.generated_features[0]).expect("node");
    node["header"]["flags"] = cadmpeg_core::json!(0x86200);
    fixture.generated_features[0] = json::from_value(node).expect("unproved node");
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projected = fixture.project_history(&ctx, source).expect("history");
    assert_eq!(projected.mirror_losses.len(), 1);
    assert_eq!(
        projected.mirror_losses[0].code,
        InventorLossCode::FeatureMirrorInstanceMapNative
            .note("test")
            .code
    );
    assert!(projected.results.is_empty());
}

#[test]
fn replacement_reaches_history_with_the_selected_body_and_no_loss() {
    let (fixture, source) = crate::test_support::mirror::replacement_form();
    let native = source.id();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projected = fixture.project_history(&ctx, source).expect("history");
    let feature = projected
        .nodes
        .iter()
        .find(|feature| feature.record == native)
        .expect("replacement");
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
fn mirror_plane_supplied_by_a_work_plane_keeps_its_native_reference() {
    let (fixture, source) = crate::test_support::mirror::replacement_form();
    let supplied = fixture.with_supplying_plane();
    let native = source.id();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projected = supplied.project_history(&ctx, source).expect("history");
    let feature = projected
        .nodes
        .iter()
        .find(|feature| feature.record == native)
        .expect("mirror");
    assert!(matches!(
        projected.operations.get(&feature.record),
        Some(Operation::MirrorBodies { plane: Some(_), .. })
    ));
    let plane = projected
        .nodes
        .iter()
        .find(|candidate| candidate.record == supplied.planes[1].id())
        .expect("supplying work plane in the history");
    assert!(matches!(plane.kind, NodeKind::WorkPlane(Some(_))));
    assert!(plane.ordinal < feature.ordinal);
    assert!(projected.mirror_losses.is_empty());
}

#[test]
fn mirror_plane_without_a_proving_reference_has_no_plane_dependency() {
    let (fixture, source) = crate::test_support::mirror::replacement_form();
    let native = source.id();
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
    let projected = fixture.project_history(&ctx, source).expect("history");
    let feature = projected
        .nodes
        .iter()
        .find(|feature| feature.record == native)
        .expect("mirror");
    assert!(matches!(
        projected.operations.get(&feature.record),
        Some(Operation::MirrorBodies { plane: Some(_), .. })
    ));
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
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let projected = fixture.project_history(&ctx, source).expect("history");
        let feature = projected
            .nodes
            .iter()
            .find(|feature| feature.record == native)
            .expect("mirror");
        assert!(matches!(
            projected.operations.get(&feature.record),
            Some(Operation::MirrorBodies { plane: Some(_), .. })
        ));
        assert!(projected.mirror_losses.is_empty());
    }
}
