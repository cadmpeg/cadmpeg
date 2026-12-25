//! Compact edge-selection and reference-list tests.

use super::edge_vector_payload;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{Feature, FeatureHistory, FeatureInputLane, FeatureInputName};
use crate::resolved_features::selections::compact_edge_component_path_at;
use crate::resolved_features::selections::compact_edge_selection_at;
use crate::resolved_features::selections::compact_surface_selection_at;
use crate::resolved_features::selections::COMPACT_EDGE_VECTOR_MARKER;
use crate::test_support::history::bare_feature;
use crate::test_support::history::history;
use crate::test_support::records::feature_lane;
use crate::test_support::records::input_name;

#[test]
fn compact_edge_selection_rejects_unbounded_counts_and_short_headers() {
    let reference_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let edge_ids_ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut payload = edge_vector_payload(40, u32::MAX);
    assert_eq!(
        compact_edge_selection_at(&edge_ids_ctx, &payload, 12).unwrap(),
        None
    );
    assert_eq!(
        compact_edge_component_path_at(&reference_ctx, &payload, 12).unwrap(),
        None
    );

    payload[..16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    assert_eq!(
        compact_edge_selection_at(&edge_ids_ctx, &payload, 0).unwrap(),
        None
    );
    assert_eq!(
        compact_edge_component_path_at(&reference_ctx, &payload, 0).unwrap(),
        None
    );
    assert_eq!(compact_surface_selection_at(&payload, 0), None);
}

/// An extrusion and a chamfer whose lane holds one compact edge vector of one entry.
fn chamfer_after_extrusion() -> (FeatureHistory, FeatureInputLane) {
    let native_feature =
        |id: &str, name: &str, source_id: Option<u32>, ordinal: u32, input_class: &str| Feature {
            name: name.into(),
            source_id: source_id.and_then(FeatureSource::from_value),
            ordinal,
            input_class: Some(input_class.into()),
            ..bare_feature(id)
        };
    let history = history(vec![
        native_feature("producer", "Producer", None, 0, "moExtrusion_c"),
        native_feature("consumer", "Consumer", Some(2), 1, "Chamfer_c"),
    ]);
    let marker = 52;
    let mut payload = vec![0; 96];
    payload[marker - 12..marker - 8].copy_from_slice(&1u32.to_le_bytes());
    payload[marker - 8..marker - 4].copy_from_slice(&[0, 2, 0, 0]);
    payload[marker..marker + 16].copy_from_slice(&COMPACT_EDGE_VECTOR_MARKER);
    let entry = marker + 18;
    payload[entry..entry + 2].copy_from_slice(&0x8130u16.to_le_bytes());
    payload[entry + 4..entry + 8].copy_from_slice(&[0x2a, 0x81, 0x2c, 1]);
    payload[entry + 8..entry + 12].copy_from_slice(&1u32.to_le_bytes());
    payload[entry + 12..entry + 16].copy_from_slice(&[0x24, 1, 0xd3, 0x48]);
    payload[entry + 16..entry + 20].copy_from_slice(&7u32.to_le_bytes());
    let lane = FeatureInputLane {
        names: vec![
            FeatureInputName {
                object_id: ObjectId::from_value(1),
                ..input_name("producer-name", "lane", 0, "Producer")
            },
            FeatureInputName {
                ordinal: 1,
                object_id: ObjectId::from_value(2),
                ..input_name("consumer-name", "lane", 24, "Consumer")
            },
        ],
        ..feature_lane("lane", payload)
    };
    (history, lane)
}

#[test]
fn scalar_binding_refuses_sparse_path_nesting_limit() {
    let (history, lane) = chamfer_after_extrusion();

    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error = crate::resolved_features::bindings::bind_scalar_operands(
        &ctx,
        &[history],
        &mut [lane],
        cadmpeg_ir::units::Tolerances::default().linear,
    )
    .unwrap_err();
    assert!(
        matches!(error, cadmpeg_core::CodecError::ResourceLimit(limit)
        if limit.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
            && limit.operation == "decode SLDPRT sparse component path")
    );
}
