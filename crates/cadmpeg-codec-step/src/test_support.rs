// SPDX-License-Identifier: Apache-2.0
//! Shared STEP Part 21 byte-fixture helpers for `#[cfg(test)]` suites.

pub(crate) mod box_brep;
pub(crate) mod curve_bounded;
pub(crate) mod cylinder_on_spline;
pub(crate) mod exchange;
pub(crate) mod revolved_wedge;
pub(crate) mod two_cubes;
pub(crate) mod validated_part;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

/// A desktop-limit context for a test that drives the writer without an
/// encode plan.
pub(crate) fn write_context() -> &'static DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    Box::leak(Box::new(DecodeContext::new(
        arena,
        &DecodePolicy::default(),
        DecodeDepth::Design,
    )))
}

pub(crate) fn with_service_context<T>(
    bytes: &[u8],
    use_context: impl FnOnce(&[u8], &DecodeContext<'_>) -> T,
) -> T {
    with_policy_context(bytes, &DecodePolicy::service(), use_context)
}

pub(crate) fn with_policy_context<T>(
    bytes: &[u8],
    policy: &DecodePolicy,
    use_context: impl FnOnce(&[u8], &DecodeContext<'_>) -> T,
) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(bytes, &arena, policy)
        .expect("fixture fits selected policy");
    use_context(bytes, &ctx)
}

/// Tokenize one complete clear-text exchange structure.
pub(crate) fn lex(
    input: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<Vec<cadmpeg_ir::part21::lex::Token>, cadmpeg_ir::part21::lex::LexError> {
    let mut lexer = crate::parse::exchange_lexer(input, ctx);
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token()? {
        tokens.push(token);
    }
    Ok(tokens)
}

pub(crate) mod pmi_limits;

/// The `name` attribute the decoder states for the carrier `id`.
pub(crate) fn carrier_name<'a>(ir: &'a cadmpeg_ir::document::CadIr, id: &str) -> Option<&'a str> {
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    ir.model.attributes.iter().find_map(|attribute| {
        let target = match &attribute.target.entity {
            AttributeTarget::Curve(curve) => curve.as_str(),
            AttributeTarget::Point(point) => point.as_str(),
            AttributeTarget::Surface(surface) => surface.as_str(),
            _ => return None,
        };
        if attribute.name != "name" || target != id {
            return None;
        }
        match attribute.values.as_slice() {
            [Some(AttributeValue::String(name))] => Some(name.as_str()),
            _ => None,
        }
    })
}

/// Whether a loss message of the decode report contains `text`.
pub(crate) fn reports_loss(report: &cadmpeg_ir::report::decode::DecodeReport, text: &str) -> bool {
    report.losses.iter().any(|loss| loss.message.contains(text))
}

/// Whether the decode keeps the STEP record `id` as unknown.
#[track_caller]
pub(crate) fn retains_record(ir: &cadmpeg_ir::CadIr, id: &str) -> bool {
    ir.native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| record.id.as_str() == id)
}

/// Whether the decode keeps a STEP record numbered `number`, of any entity, as
/// unknown.
#[track_caller]
pub(crate) fn retains_record_number(ir: &cadmpeg_ir::CadIr, number: u64) -> bool {
    let suffix = format!("#{number}");
    ir.native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .any(|record| record.id.as_str().ends_with(&suffix))
}

/// Fail unless the neutral model validates.
#[track_caller]
pub(crate) fn assert_valid(ir: &cadmpeg_ir::CadIr) {
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(validation.is_ok(), "{:#?}", validation.findings);
}

/// Fail if neutral validation finds the carrier `id` unreachable.
#[track_caller]
pub(crate) fn assert_carrier_reachable(ir: &cadmpeg_ir::CadIr, id: &str) {
    let validation = cadmpeg_ir::validate_neutral(ir).expect("validate the neutral model");
    assert!(!validation.findings.iter().any(|finding| {
        finding.check == cadmpeg_ir::report::check::Check::CarrierReachability
            && finding.entity.as_deref() == Some(id)
    }));
}

/// Fail unless the decode keeps each STEP record of `ids` as unknown.
#[track_caller]
pub(crate) fn assert_retains(ir: &cadmpeg_ir::CadIr, ids: &[&str]) {
    for id in ids {
        assert!(retains_record(ir, id), "missing {id}");
    }
}

/// Fail unless an unknown STEP record retains the source of each of `statements`.
#[track_caller]
pub(crate) fn assert_retains_source(
    result: &cadmpeg_test_support::EditableDecodeResult,
    statements: &[&[u8]],
) {
    let retained = result
        .ir()
        .native_unknowns("step")
        .expect("retained source");
    for bytes in statements {
        assert!(
            retained.iter().any(|record| {
                result
                    .source_fidelity()
                    .retained_record(record.id.as_str())
                    .is_some_and(|source| source.data() == Some(*bytes))
            }),
            "not retained: {}",
            String::from_utf8_lossy(bytes)
        );
    }
}

/// One minimal Part 21 exchange with the given implementation `level` and
/// post-HEADER `body` sections.
pub(crate) fn p21_exchange(level: &str, body: &str) -> String {
    format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'{level}');FILE_NAME('','',(''),(''),'','','');FILE_SCHEMA(('AP242'));ENDSEC;{body}END-ISO-10303-21;"
    )
}

/// One minimal Part 21 2;1 exchange with `data` as its DATA section.
pub(crate) fn p21_data(data: &str) -> String {
    p21_exchange("2;1", &format!("DATA;{data}ENDSEC;"))
}

/// Run `use_context` under a service policy whose recursion depth limit is
/// `depth_limit`.
pub(crate) fn with_depth_limit<T>(
    source: &[u8],
    depth_limit: u64,
    use_context: impl FnOnce(&DecodeContext<'_>) -> T,
) -> T {
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = depth_limit;
    with_policy_context(source, &policy, |_, ctx| use_context(ctx))
}

/// Fail unless `error` is a recursion-depth refusal for `operation`.
#[track_caller]
pub(crate) fn assert_recursion_limit(error: cadmpeg_core::CodecError, operation: &str) {
    assert!(
        matches!(
            &error,
            cadmpeg_core::CodecError::ResourceLimit(refusal)
                if refusal.dimension == cadmpeg_core::decode::ResourceDimension::RecursionDepth
                    && refusal.operation == operation
        ),
        "expected recursion-depth refusal for {operation}, got {error:?}"
    );
}

/// The error that `walk` returns on the exchange of `source` under the
/// recursion depth limit `depth_limit`.
#[track_caller]
pub(crate) fn depth_refusal<T>(
    source: &[u8],
    depth_limit: u64,
    walk: impl FnOnce(
        &crate::parse::Exchange,
        &DecodeContext<'_>,
    ) -> Result<T, cadmpeg_core::CodecError>,
) -> cadmpeg_core::CodecError {
    let (exchange, _) =
        with_service_context(source, crate::parse::parse_inner).expect("valid exchange");
    with_depth_limit(source, depth_limit, |ctx| match walk(&exchange, ctx) {
        Err(error) => error,
        Ok(_) => panic!("the walk exceeds the limit"),
    })
}

/// Fail unless `walk` on the exchange of `source` refuses at `depth_limit`
/// with a recursion-depth error naming `operation`.
#[track_caller]
pub(crate) fn assert_depth_refusal<T>(
    source: &[u8],
    depth_limit: u64,
    operation: &str,
    walk: impl FnOnce(
        &crate::parse::Exchange,
        &DecodeContext<'_>,
    ) -> Result<T, cadmpeg_core::CodecError>,
) {
    assert_recursion_limit(depth_refusal(source, depth_limit, walk), operation);
}

/// Whether a loss of kind `code` has a message with each of `fragments`.
pub(crate) fn has_loss(
    losses: &[cadmpeg_ir::report::loss::LossNote],
    code: cadmpeg_ir::report::loss::LossKind,
    fragments: &[&str],
) -> bool {
    losses.iter().any(move |loss| {
        loss.code == code
            && fragments
                .iter()
                .all(|fragment| loss.message.contains(fragment))
    })
}

/// The reflection in the plane x = 0 followed by the move by (`tx`, `ty`, `tz`).
pub(crate) fn mirror_x_with_translation(
    tx: f64,
    ty: f64,
    tz: f64,
) -> cadmpeg_ir::transform::Transform {
    cadmpeg_ir::transform::Transform::affine([
        [-1.0, 0.0, 0.0, tx],
        [0.0, 1.0, 0.0, ty],
        [0.0, 0.0, 1.0, tz],
    ])
    .expect("finite mirror")
}

/// The root definition `id`, stored in the root file, that places
/// `occurrences`.
pub(crate) fn root_definition(
    id: &str,
    occurrences: &[&str],
) -> cadmpeg_ir::products::ProductDefinition {
    let mut definition = cadmpeg_ir::products::ProductDefinition::root(
        cadmpeg_ir::ids::ProductDefinitionId::mint(id).expect("identity grammar"),
        cadmpeg_ir::products::ExternalDocument::default(),
    );
    definition.occurrences = occurrences
        .iter()
        .map(|occurrence| {
            cadmpeg_ir::ids::OccurrenceId::mint(*occurrence).expect("identity grammar")
        })
        .collect();
    definition
}
