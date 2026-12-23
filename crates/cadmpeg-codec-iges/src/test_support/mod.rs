// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic IGES byte-fixture builders for crate tests.

use cadmpeg_core::serde_erase::json;

pub(crate) mod test_cards;
pub(crate) mod test_closed_cylinder;
pub(crate) mod test_curves_and_surfaces;
pub(crate) mod test_drawing_and_trimming;
pub(crate) mod test_owned;
pub(crate) mod test_procedural_surfaces;
pub(crate) mod test_solids_and_structure;
pub(crate) mod test_surface_fixtures;
pub(crate) mod test_tabulated_surfaces;

/// Asserts that `loss` is the give-up of `part`: the part of kind `part.0`
/// of the record of Directory sequence `part.1`.
pub(crate) fn assert_given_up(loss: &cadmpeg_ir::report::loss::LossNote, part: (&str, u32)) {
    assert!(cadmpeg_ir::unknown::part::gives_up(&loss.code), "{loss:#?}");
    let (kind, sequence) = part;
    assert!(
        loss.message
            .starts_with(&format!("part {kind} \"D{sequence}\" ")),
        "{}",
        loss.message
    );
}

/// Asserts that the give-ups of `report` give up `parts`, in report order.
pub(crate) fn assert_gives_up(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    parts: &[(&str, u32)],
) {
    let given_up = report
        .losses
        .iter()
        .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
        .collect::<Vec<_>>();
    assert_eq!(given_up.len(), parts.len(), "{given_up:#?}");
    for (loss, part) in given_up.into_iter().zip(parts) {
        assert_given_up(loss, *part);
    }
}

/// The retained bytes of the part that `result` gives up for `part`, as
/// [`assert_given_up`] names it, after asserting that the document holds the
/// part's stub and no native quarantine arena.
pub(crate) fn given_up_part_bytes(
    result: &cadmpeg_ir::codec::DecodeResult,
    part: (&str, u32),
) -> Vec<u8> {
    let (kind, sequence) = part;
    let head = format!("part {kind} \"D{sequence}\" ");
    let loss = result
        .report()
        .losses
        .iter()
        .find(|loss| {
            cadmpeg_ir::unknown::part::gives_up(&loss.code) && loss.message.starts_with(&head)
        })
        .unwrap_or_else(|| panic!("no give-up of {head}: {:#?}", result.report().losses));
    let stub = loss
        .message
        .split(" record=")
        .nth(1)
        .and_then(|rest| rest.split(": ").next())
        .unwrap();
    let native = result.ir().native.namespace_any("iges").unwrap();
    assert!(native.arenas()["unknowns"]
        .iter()
        .any(|record| record.id() == stub));
    assert!(!native
        .arenas()
        .keys()
        .any(|arena| arena.as_str().starts_with("quarantined_")));
    result
        .source_fidelity()
        .retained_record(stub)
        .unwrap()
        .data()
        .unwrap()
        .to_vec()
}

/// Parses a scanned Global section with a test-owned decode session.
pub(crate) fn parse_global(
    scan: &crate::card::CardScan<'_>,
) -> Result<
    (
        crate::global::ResolvedGlobal,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ),
    cadmpeg_core::CodecError,
> {
    crate::global::parse(scan)
}

/// Plans a write at one Fixed ASCII target, the request the command line
/// builds for an explicit `--to`.
///
/// The tests here assert what the writer produces at a version, not how the
/// request that names it is spelled, so the spelling lives in one place.
pub(crate) fn plan_at(
    version: crate::IgesVersion,
    ir: &cadmpeg_ir::CadIr,
    fidelity: Option<&cadmpeg_ir::SourceFidelity>,
) -> Result<cadmpeg_ir::codec::write::ExportPlan, cadmpeg_ir::codec::write::EncodeError> {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};

    crate::IgesCodec.plan(
        EncodeInput::new(ir, fidelity)
            .with_target(TargetRequest::Explicit(version.descriptor().id.as_str())),
    )
}

/// Decode options in strict mode.
pub(crate) fn strict_options() -> cadmpeg_ir::codec::DecodeOptions {
    let mut options = cadmpeg_ir::codec::DecodeOptions::default();
    options.strictness.pinned = true;
    options
}

/// Decodes a synthesized stream with default options.
#[track_caller]
pub(crate) fn decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec as _;

    crate::IgesCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap()
}

/// The document that the written file `bytes` reads back as. The reader
/// charges a loss of each code in `expected` and no other loss.
pub(crate) fn decoded_with(bytes: &[u8], expected: &[&str]) -> cadmpeg_ir::CadIr {
    let decoded = decode(bytes.to_vec());
    let losses = &decoded.report().losses;
    let mut codes = losses
        .iter()
        .map(|loss| loss.code.to_string())
        .collect::<Vec<_>>();
    codes.sort();
    codes.dedup();
    assert_eq!(
        codes, expected,
        "the written file reads back with {losses:#?}"
    );
    decoded.ir().clone()
}

/// Decodes a synthesized stream that must also detect at high confidence.
pub(crate) fn detect_and_decode(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec as _;

    assert_eq!(
        cadmpeg_test_support::detection::confidence(&crate::IgesCodec, &bytes),
        cadmpeg_ir::codec::Confidence::High
    );
    crate::IgesCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .expect("synthesized IGES stream should decode")
}

/// Count of report losses carrying one loss code.
/// Whether `loss` reports the codec loss `code`: a loss of `code`, or the
/// give-up that carries the text of a loss of `code`.
pub(crate) fn reports(
    loss: &cadmpeg_ir::report::loss::LossNote,
    code: crate::loss::IgesLossCode,
) -> bool {
    loss.code == code.kind()
        || (cadmpeg_ir::unknown::part::gives_up(&loss.code)
            && loss.message.contains(&format!("{}: ", code.kind())))
}

/// The number of losses of `report` that report the codec loss `code`.
pub(crate) fn reported_count(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    code: crate::loss::IgesLossCode,
) -> usize {
    report
        .losses
        .iter()
        .filter(|loss| reports(loss, code))
        .count()
}

pub(crate) fn code_count(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    code: crate::loss::IgesLossCode,
) -> usize {
    report
        .losses
        .iter()
        .filter(|loss| loss.code == code.kind())
        .count()
}

/// The coedges of `loop_` in traversal order.
#[track_caller]
pub(crate) fn coedges_of<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    loop_: &cadmpeg_ir::topology::Loop,
) -> Vec<&'a cadmpeg_ir::topology::Coedge> {
    loop_
        .coedges()
        .iter()
        .map(|id| {
            ir.geometry
                .coedges
                .iter()
                .find(|coedge| coedge.id == *id)
                .expect("the loop coedge")
        })
        .collect()
}

/// A Directory Entry whose fields are zero apart from the two named here.
pub(crate) fn directory_target(
    sequence: u32,
    entity_type: i64,
) -> crate::directory::DirectoryEntry {
    crate::directory::DirectoryEntry {
        source_offset: 0,
        source_length: Some(160),
        sequence,
        entity_type,
        parameter_start: 1,
        structure: 0,
        line_font: Some(0),
        level: Some(0),
        view: Some(0),
        transform: 0,
        label_display: Some(0),
        status_padding_recovered: false,
        status: crate::directory::SourceStatus::from_codes([0, 0, 0, 0]),
        line_weight: Some(0),
        color: Some(0),
        parameter_line_count: 1,
        form: 0,
        reserved: [[b' '; 8]; 2],
        label: [b' '; 8],
        subscript: Some(0),
    }
}

/// A 26-field Global record carrying `version_flag` in field 23.
///
/// Field 23 is the version flag of IGES 5.3 Table 1. An empty string omits the
/// field, which is the specification's own default case.
pub(crate) fn global_with_version_flag(version_flag: &str) -> Vec<u8> {
    format!(
        "1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,\
         2HMM,1,1.0,15H20260714.000000,0.001,1000.0,6Hauthor,3Horg,{version_flag},0,0H,0H;"
    )
    .into_bytes()
}

/// The one dialect match of a report. The primary-layer invariant makes it the
/// primary layer, so no consumer here indexes by position for any other reason.
pub(crate) fn only_match(
    dialects: Option<&cadmpeg_core::dialect::DialectLayers>,
) -> &cadmpeg_core::dialect::DialectMatch {
    let layers = dialects.expect("IGES reports dialect layers");
    assert_eq!(layers.iter().count(), 1, "{dialects:#?}");
    assert_eq!(layers.primary().format(), "iges");
    layers.primary()
}

pub(crate) fn with_service_context<T>(
    input: &[u8],
    use_context: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    with_policy_context(
        input,
        &cadmpeg_core::decode::DecodePolicy::service(),
        use_context,
    )
}

pub(crate) fn with_policy_context<T>(
    input: &[u8],
    policy: &cadmpeg_core::decode::DecodePolicy,
    use_context: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(input, &arena, policy)
        .expect("test input is within policy limits");
    use_context(&ctx)
}

/// Runs `use_context` in one session under the desktop resource limits.
pub(crate) fn with_desktop_context<T>(
    use_context: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> T,
) -> T {
    with_policy_context(
        &[],
        &cadmpeg_core::decode::DecodePolicy {
            limits: cadmpeg_core::decode::ResourceLimits::desktop(),
        },
        use_context,
    )
}

/// Decodes the exact bytes of a native wire payload for byte assertions.
pub(crate) fn native_bytes(value: &serde_json::Value) -> Vec<u8> {
    json::from_value::<cadmpeg_ir::native::bytes::NativeBytes>(value.clone())
        .expect("native hexadecimal byte string")
        .into_inner()
}

/// The Parameter Data tokens of the native entity `record` of `result`, read
/// from its `parameter_bytes` under the Global context of the retained
/// source image, as JSON of the decoder's token form.
pub(crate) fn native_parameters(
    result: &cadmpeg_ir::codec::DecodeResult,
    record: &cadmpeg_ir::native::NativeRecord,
) -> serde_json::Value {
    let image = result
        .source_fidelity()
        .retained_record(crate::SOURCE_IMAGE_ID)
        .and_then(cadmpeg_ir::RetainedSourceRecord::data)
        .expect("retained IGES source image");
    let scan = crate::card::scan(image).expect("scan the source image");
    let (global, _) = parse_global(&scan).expect("parse the source Global section");
    let bytes = <cadmpeg_ir::native::bytes::NativeBytes as serde::Deserialize>::deserialize(
        record.field("parameter_bytes").expect("parameter bytes"),
    )
    .expect("parameter bytes are hex");
    let tokens = crate::parameter::reread(&bytes, &global).unwrap_or_default();
    json::to_value(&tokens).expect("serialize tokens")
}
