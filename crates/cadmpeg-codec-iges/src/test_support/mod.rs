// SPDX-License-Identifier: Apache-2.0
//! Shared synthetic IGES byte-fixture builders for crate tests.

use cadmpeg_core::serde_erase::json;

pub(crate) mod test_cards;
pub(crate) mod test_closed_cylinder;
pub(crate) mod test_curves_and_surfaces;
pub(crate) mod test_drawing_and_trimming;
pub(crate) mod test_lookups;
pub(crate) mod test_neutral_topology;
pub(crate) mod test_owned;
pub(crate) mod test_procedural_surfaces;
pub(crate) mod test_solids_and_structure;
pub(crate) mod test_surface_fixtures;
pub(crate) mod test_tabulated_surfaces;

/// A Global section that declares version 4.0, in millimetres.
pub(crate) const GLOBAL_V4_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";

/// As [`GLOBAL_V4_0`], with a receiver product identifier.
pub(crate) const GLOBAL_V4_0_NAMED_RECEIVER: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,7Hproduct,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";

/// A Global section that declares version 5.0, in millimetres.
pub(crate) const GLOBAL_V5_0: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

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

/// Decodes a synthesized stream at container depth.
pub(crate) fn decode_container(bytes: Vec<u8>) -> cadmpeg_ir::codec::DecodeResult {
    use cadmpeg_ir::codec::Codec as _;

    crate::IgesCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Container.into(),
                ..cadmpeg_ir::codec::DecodeOptions::default()
            },
        )
        .unwrap()
}

/// The refusal of a decode of `bytes` under `options`.
#[track_caller]
pub(crate) fn strict_rejection(
    bytes: Vec<u8>,
    options: &cadmpeg_ir::codec::DecodeOptions,
) -> cadmpeg_ir::codec::StrictDecodeRejection {
    use cadmpeg_ir::codec::Codec as _;

    match crate::IgesCodec.decode(&mut std::io::Cursor::new(bytes), options) {
        Err(cadmpeg_ir::codec::DecodeFailure::StrictRejected { rejection }) => rejection,
        other => panic!("expected a strict refusal, got {other:?}"),
    }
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

/// The records of the arena `name` in the IGES native namespace of `result`.
#[track_caller]
pub(crate) fn iges_arena<'a>(
    result: &'a cadmpeg_ir::codec::DecodeResult,
    name: &str,
) -> &'a [cadmpeg_ir::native::NativeRecord] {
    &result.ir().native.namespace_any("iges").unwrap().arenas()[name]
}

/// The NURBS carrier of the first surface of `result`.
#[track_caller]
pub(crate) fn first_nurbs_surface(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> &cadmpeg_ir::geometry::nurbs::NurbsSurface {
    let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(surface)) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected a NURBS surface carrier");
    };
    surface
}

/// The NURBS carrier of the first curve of `result`.
#[track_caller]
pub(crate) fn first_nurbs_curve(
    result: &cadmpeg_ir::codec::DecodeResult,
) -> &cadmpeg_ir::geometry::nurbs::NurbsCurve {
    let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(curve)) =
        result.ir().geometry.curves[0].geometry.solved()
    else {
        panic!("expected a NURBS curve carrier");
    };
    curve
}

/// The point of `surface` at `(u, v)` under standard admission.
pub(crate) fn nurbs_surface_at(
    surface: &cadmpeg_ir::geometry::nurbs::NurbsSurface,
    u: f64,
    v: f64,
) -> Result<cadmpeg_ir::math::Point3, cadmpeg_ir::eval::EvaluationFailure<cadmpeg_ir::math::Point3>>
{
    cadmpeg_ir::eval::decode::nurbs_surface_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        surface,
        u,
        v,
    )
    .map(cadmpeg_ir::units::FinitePoint3::get)
}

/// The point of `curve` at `parameter` under standard admission.
pub(crate) fn nurbs_curve_at(
    curve: &cadmpeg_ir::geometry::nurbs::NurbsCurve,
    parameter: f64,
) -> Result<cadmpeg_ir::math::Point3, cadmpeg_ir::eval::EvaluationFailure<cadmpeg_ir::math::Point3>>
{
    cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
        curve,
        parameter,
    )
    .map(cadmpeg_ir::units::FinitePoint3::get)
}

/// The first record of `records` whose field `key` equals `value`.
#[track_caller]
pub(crate) fn record_where<'a, T>(
    records: &'a [cadmpeg_ir::native::NativeRecord],
    key: &str,
    value: T,
) -> &'a cadmpeg_ir::native::NativeRecord
where
    T: Copy + std::fmt::Debug,
    serde_json::Value: PartialEq<T>,
{
    records
        .iter()
        .find(|record| record.fields().unwrap()[key] == value)
        .unwrap_or_else(|| panic!("no record with {key} {value:?}"))
}

/// Asserts one side of a resolution bracket. An admitted case holds its
/// carrier and does not charge `refusal`; a refused case does the reverse.
#[track_caller]
pub(crate) fn assert_resolution_bracket(
    result: &cadmpeg_ir::codec::DecodeResult,
    holds_carrier: bool,
    refusal: &str,
    admitted: bool,
    case: &str,
) {
    assert_eq!(holds_carrier, admitted, "{case}");
    assert_eq!(mentions(result.report(), refusal), !admitted, "{case}");
    assert_valid_model(result.ir());
}

/// Asserts that the decode of `result` reported no loss.
#[track_caller]
pub(crate) fn assert_lossless(result: &cadmpeg_ir::codec::DecodeResult) {
    assert!(
        result.report().losses.is_empty(),
        "{:#?}",
        result.report().losses
    );
}

/// Asserts that `result` reported one loss, with the code `code`.
#[track_caller]
pub(crate) fn assert_single_loss(
    result: &cadmpeg_ir::codec::DecodeResult,
    code: crate::loss::IgesLossCode,
) {
    assert_eq!(
        result.report().losses.len(),
        1,
        "{:#?}",
        result.report().losses
    );
    assert_eq!(result.report().losses[0].code, code.kind());
}

/// Asserts that neutral validation of `ir` finds no fault.
#[track_caller]
pub(crate) fn assert_valid_model(ir: &cadmpeg_ir::CadIr) {
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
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

/// De Casteljau's split that keeps every level.
pub(crate) fn split_keeping_levels(
    controls: &[[f64; 4]],
    parameter: f64,
) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let mut levels = vec![controls.to_vec()];
    while levels.last().unwrap().len() > 1 {
        let next = levels
            .last()
            .unwrap()
            .windows(2)
            .map(|pair| {
                std::array::from_fn(|axis| {
                    (1.0 - parameter) * pair[0][axis] + parameter * pair[1][axis]
                })
            })
            .collect();
        levels.push(next);
    }
    (
        levels.iter().map(|level| level[0]).collect(),
        levels
            .iter()
            .rev()
            .map(|level| *level.last().unwrap())
            .collect(),
    )
}

/// The source tag of `loss`, when it records one.
pub(crate) fn source_tag(loss: &cadmpeg_ir::report::loss::LossNote) -> Option<&str> {
    loss.provenance
        .as_ref()
        .and_then(|provenance| provenance.tag.as_deref())
}

/// Whether a loss of `report` has the code `code` and the source tag `tag`.
pub(crate) fn code_has_tag(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    code: crate::loss::IgesLossCode,
    tag: &str,
) -> bool {
    report
        .losses
        .iter()
        .any(|loss| loss.code == code.kind() && source_tag(loss) == Some(tag))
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

/// The number of losses of `report` that have exactly the code `code`.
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

/// Whether a loss of `report` reports `code`, as [`reports`] decides it, with
/// `text` in its message.
pub(crate) fn reports_text(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    code: crate::loss::IgesLossCode,
    text: &str,
) -> bool {
    report
        .losses
        .iter()
        .any(|loss| reports(loss, code) && loss.message.contains(text))
}

/// Whether a loss of exactly `code` has `text` in its message.
pub(crate) fn code_has_text(
    report: &cadmpeg_ir::report::decode::DecodeReport,
    code: crate::loss::IgesLossCode,
    text: &str,
) -> bool {
    report
        .losses
        .iter()
        .any(|loss| loss.code == code.kind() && loss.message.contains(text))
}

/// Whether the message of any loss of `report` has `text`.
pub(crate) fn mentions(report: &cadmpeg_ir::report::decode::DecodeReport, text: &str) -> bool {
    report.losses.iter().any(|loss| loss.message.contains(text))
}

/// Asserts that each loss of `result` has exactly the code `code`.
#[track_caller]
pub(crate) fn assert_only_code(
    result: &cadmpeg_ir::codec::DecodeResult,
    code: crate::loss::IgesLossCode,
) {
    assert!(
        result
            .report()
            .losses
            .iter()
            .all(|loss| loss.code == code.kind()),
        "{:#?}",
        result.report().losses
    );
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
