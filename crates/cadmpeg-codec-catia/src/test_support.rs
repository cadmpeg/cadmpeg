// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic CATPart byte-fixture builders for `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.CATPart` byte images and embedded-stream payloads.
//! They construct raw bytes only; decode, native, and family tests own the
//! assertions.

#![allow(clippy::doc_markdown)]

pub(crate) mod test_a5_bound;
pub(crate) mod test_a5a8;
pub(crate) mod test_annotations;
pub(crate) mod test_b2;
pub(crate) mod test_b5;
pub(crate) mod test_bytes;
pub(crate) mod test_class25;
pub(crate) mod test_container;
pub(crate) mod test_e5;
pub(crate) mod test_feature_tree;
pub(crate) mod test_formula;
pub(crate) mod test_geometry;
pub(crate) mod test_object_graph;
pub(crate) mod test_parameter_map;
pub(crate) mod test_parameters;
pub(crate) mod test_rolling_ball_continuation;
pub(crate) mod test_sketch_bindings;
pub(crate) mod test_topology;
pub(crate) mod test_zero_entity;

/// Decodes a CATPart byte image with the default options.
#[track_caller]
pub(crate) fn decode_catpart(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    cadmpeg_ir::codec::Codec::decode(
        &crate::CatiaCodec,
        &mut std::io::Cursor::new(bytes),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .expect("decode the CATPart")
}

/// Asserts the variant the scanner routes `bytes` to, then decodes them.
#[track_caller]
pub(crate) fn decode_catpart_as(
    bytes: Vec<u8>,
    variant: crate::variant::Variant,
) -> cadmpeg_ir::codec::DecodeResult {
    let scanned = with_service_context(|ctx| {
        crate::container::scan_bytes(ctx, bytes.as_slice()).map(|scan| scan.variant)
    })
    .expect("scan the container");
    assert_eq!(scanned, variant);
    decode_catpart(bytes)
}

/// Store `native`, assert that loading gives it back, and return the namespace.
#[track_caller]
pub(crate) fn assert_native_round_trip(
    native: &crate::native::CatiaNative,
) -> cadmpeg_ir::NativeNamespace {
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut namespace)
        .expect("store CATIA native records");
    assert_eq!(
        &crate::native::CatiaNative::load(&namespace).expect("load CATIA native records"),
        native
    );
    namespace
}

/// Store `native` and assert that loading refuses the stored namespace.
#[track_caller]
pub(crate) fn assert_native_load_refuses(native: &crate::native::CatiaNative) {
    let mut namespace = cadmpeg_ir::NativeNamespace::default();
    native
        .store(&mut namespace)
        .expect("store CATIA native records for load validation");
    assert!(crate::native::CatiaNative::load(&namespace).is_err());
}

/// Asserts that the neutral model validates.
#[track_caller]
pub(crate) fn assert_neutral_valid(ir: &cadmpeg_ir::CadIr) {
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

/// Whether a geometry or topology loss blocks the transfer.
pub(crate) fn blocks_shape_transfer(report: &cadmpeg_ir::report::decode::DecodeReport) -> bool {
    use cadmpeg_ir::report::loss::LossCategory;
    report.losses.iter().any(|loss| {
        loss.severity == cadmpeg_ir::report::Severity::Blocking
            && matches!(
                loss.code.category(),
                LossCategory::Geometry | LossCategory::Topology
            )
    })
}

/// Scan a `.CATPart` image under a service context.
pub(crate) fn scan_service<'a>(
    data: impl Into<std::borrow::Cow<'a, [u8]>>,
) -> crate::container::ContainerScan<'a> {
    with_service_context(|ctx| crate::container::scan_bytes(ctx, data)).expect("scan the container")
}

pub(crate) fn with_service_context<T>(
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
        &[],
        &arena,
        &cadmpeg_core::decode::DecodePolicy::service(),
    )
    .expect("build the decode context");
    run(&ctx)
}

/// A fresh standard topology search budget, as the standard route creates one
/// per population.
pub(crate) fn topology_budget() -> cadmpeg_core::decode::WorkBudget {
    cadmpeg_core::decode::WorkBudget::new(crate::solve::mesh_quotient::MAX_MESH_TOPOLOGY_OPERATIONS)
}

thread_local! {
    static STANDARD_TOPOLOGY_LIMIT: std::cell::Cell<Option<usize>> =
        const { std::cell::Cell::new(None) };
}

/// The work limit of each standard population's topology search: the
/// production limit, or the one set by [`with_standard_topology_limit`].
pub(crate) fn standard_topology_limit() -> usize {
    STANDARD_TOPOLOGY_LIMIT
        .get()
        .unwrap_or(crate::solve::mesh_quotient::MAX_MESH_TOPOLOGY_OPERATIONS)
}

/// Runs `run` with every standard topology search on this thread limited to
/// `limit` work units.
pub(crate) fn with_standard_topology_limit<T>(limit: usize, run: impl FnOnce() -> T) -> T {
    let outer = STANDARD_TOPOLOGY_LIMIT.replace(Some(limit));
    let result = run();
    STANDARD_TOPOLOGY_LIMIT.set(outer);
    result
}

pub(crate) fn with_entity_limit<T>(
    max_entities: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_entities = max_entities;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("build the decode context");
    run(&ctx)
}

pub(crate) fn with_retained_limit<T>(
    max_retained_bytes: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_retained_bytes = max_retained_bytes;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty test root fits the retained limit");
    run(&ctx)
}

pub(crate) fn with_depth_limit<T>(
    max_recursion_depth: u64,
    run: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    policy.limits.max_recursion_depth = max_recursion_depth;
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("empty root fits the depth limit");
    run(&ctx)
}
