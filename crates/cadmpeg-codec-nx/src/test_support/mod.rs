// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads.
//! Native projection fixtures use checked source tokens.

pub(crate) mod deltas_stream;
pub(crate) mod final_member_registry;
pub(crate) mod move_face;
pub(crate) mod native_references;
pub(crate) mod rmfastload;
pub(crate) mod studio_surface;
pub(crate) mod test_bytes;
pub(crate) mod test_cfb;
pub(crate) mod test_deltas;
pub(crate) mod test_om;
pub(crate) mod test_prt;
pub(crate) mod test_streams;
pub(crate) mod test_wire;

pub(crate) fn with_decode_context<T>(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    with_decode_context_over(&[], |_| {}, f)
}

pub(crate) fn with_decode_context_over<T>(
    root: &[u8],
    adjust: impl FnOnce(&mut cadmpeg_core::decode::DecodePolicy),
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let mut policy = cadmpeg_core::decode::DecodePolicy::service();
    adjust(&mut policy);
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(root, &arena, &policy)
        .expect("test root is admitted");
    f(&ctx)
}

/// Decode a synthesized part image with default options.
#[track_caller]
pub(crate) fn decode_prt(file: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec;

    crate::NxCodec
        .decode(
            &mut std::io::Cursor::new(file),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("synthesized NX part should decode")
}

/// A registry that defines `names` in order.
pub(crate) fn type_definitions<'a>(
    names: impl IntoIterator<Item = &'a str>,
) -> Vec<crate::om::TypeDefinition<'a>> {
    names
        .into_iter()
        .enumerate()
        .map(|(offset, name)| crate::om::TypeDefinition {
            offset,
            name,
            registry_tail: &[],
        })
        .collect()
}

/// The findings of the NX native check on `ir`, without source fidelity.
#[track_caller]
pub(crate) fn native_findings(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
) -> Vec<cadmpeg_ir::report::check::Finding> {
    <crate::NxCodec as cadmpeg_ir::codec::CodecBackend>::validate_native(
        ctx,
        cadmpeg_ir::codec::Codec::native_token(&crate::NxCodec),
        ir,
        None,
    )
    .expect("native check runs")
}

/// Make `records` the NX arena `arena` of `ir`.
#[track_caller]
pub(crate) fn set_nx_arena(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    arena: &str,
    records: &[&serde_json::Value],
) {
    ir.native
        .namespace_any_mut(cadmpeg_ir::codec_id!("nx"))
        .set_arena(ctx, arena, records)
        .expect("NX arena is admitted");
}

/// `findings` is one native-link error whose message contains `message`.
#[track_caller]
pub(crate) fn assert_native_link_error(
    findings: &[cadmpeg_ir::report::check::Finding],
    message: &str,
) {
    assert_eq!(findings.len(), 1);
    assert_eq!(
        findings[0].check,
        cadmpeg_ir::report::check::Check::NativeLinks
    );
    assert_eq!(findings[0].severity, cadmpeg_ir::report::Severity::Error);
    assert!(findings[0].message.contains(message), "{findings:?}");
}

#[track_caller]
pub(crate) fn nx_arena<T: serde::de::DeserializeOwned>(
    ir: &cadmpeg_ir::CadIr,
    arena: &str,
) -> Vec<T> {
    ir.native
        .namespace_any("nx")
        .expect("NX namespace")
        .arena_as::<T>(arena)
        .expect("typed NX arena")
}

pub(crate) fn extract_streams(bytes: &[u8]) -> Vec<crate::parasolid::Stream> {
    with_decode_context_over(
        bytes,
        |_| {},
        |ctx| {
            let root = cadmpeg_core::decode::View::over_retained(bytes);
            let container =
                crate::container::scan_bytes(bytes.to_vec()).expect("test SPLMSSTR container");
            crate::parasolid::extract_streams(ctx, root, &container)
                .expect("test Parasolid streams")
        },
    )
}

pub(crate) mod blend_history;

pub(crate) mod sweep_history;
