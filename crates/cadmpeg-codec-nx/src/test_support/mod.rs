// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic byte-fixture builders for the crate's `#[cfg(test)]` suites.
//!
//! Helpers hand-build `.prt` byte images and embedded-stream payloads.
//! Native projection fixtures use checked source tokens.

use cadmpeg_core::decode::test_support::with_decode_context_over;

pub(crate) mod deltas_stream;
pub(crate) mod final_member_registry;
pub(crate) mod move_face;
pub(crate) mod native_references;
pub(crate) mod rmfastload;
pub(crate) mod studio_surface;
pub(crate) mod test_bytes;
pub(crate) mod test_cfb;
pub(crate) mod test_datums;
pub(crate) mod test_deltas;
pub(crate) mod test_materials;
pub(crate) mod test_occurrences;
pub(crate) mod test_om;
pub(crate) mod test_prt;
pub(crate) mod test_sections;
pub(crate) mod test_streams;
pub(crate) mod test_wire;

pub(crate) fn with_decode_context<T>(
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    cadmpeg_core::decode::test_support::with_decode_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy::service(),
        f,
    )
}

/// The features of a part in the order of its one timeline.
pub(crate) fn timeline_features(
    design: &cadmpeg_ir::document::Design,
) -> Vec<&cadmpeg_ir::design::feature::Feature> {
    let [cadmpeg_ir::design::container::Container::Ordered { members, .. }] =
        design.containers.as_slice()
    else {
        panic!("one timeline");
    };
    members
        .iter()
        .map(|member| {
            let features = design.features.iter();
            let mut same = features.filter(|feature| {
                *member == cadmpeg_ir::design::refs::Member::Feature(feature.id.clone())
            });
            same.next().expect("a timeline of features")
        })
        .collect()
}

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

pub(crate) fn placeholder_data_blocks(
    ordinals: std::ops::RangeInclusive<u32>,
) -> std::collections::BTreeMap<String, (&'static [u8], u64)> {
    ordinals
        .map(|ordinal| {
            (
                format!("nx:om-data-blocks-0:block#{ordinal}"),
                (b"A".as_slice(), u64::from(ordinal)),
            )
        })
        .collect()
}

#[track_caller]
pub(crate) fn assert_valid_ir(ir: &cadmpeg_ir::CadIr) {
    let validation =
        cadmpeg_check::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "findings: {:?}", validation.findings);
}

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

pub(crate) fn listed_ids<'a>(
    loss: &'a cadmpeg_ir::report::loss::LossNote,
    opening: &str,
) -> Vec<&'a str> {
    loss.message
        .split_once(opening)
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(ids, _)| ids.split(", ").filter(|id| !id.is_empty()).collect())
        .unwrap_or_default()
}

pub(crate) fn validate_native(ir: &cadmpeg_ir::CadIr) -> Vec<cadmpeg_ir::report::check::Finding> {
    with_decode_context(|ctx| native_findings(ctx, ir))
}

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
            crate::parasolid::extract_streams(ctx, root, &container, &mut Vec::new())
                .expect("test Parasolid streams")
        },
    )
}

pub(crate) mod blend_history;

pub(crate) mod sweep_history;
