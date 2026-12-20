// SPDX-License-Identifier: Apache-2.0
//! Encoder construction at the CLI boundary.
//!
//! One function, total over the output formats this build carries, and no
//! per-format request type. What an encoder writes is a target, and
//! `TargetRequest` carries it. Export-loss rejection is an application decision
//! over the completed plan, not an encoder-construction option.

use cadmpeg_ir::codec::write::Encoder;

use crate::Format;

/// Builds the encoder for an export format.
///
/// Total and infallible: `Format` is the set of formats this build can write,
/// and nothing an encoder needs at construction can be wrong by then. What can
/// be wrong is the dialect, and that is `plan`'s question, not this one's.
pub fn build_encoder(format: Format) -> Box<dyn Encoder> {
    let constructor = format.descriptor().1.encoder;
    constructor()
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeDemand, DecodeDepth, NativeDemand, Product};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::codec::FormatId;

    use super::build_encoder;
    use crate::Format;

    /// Every request an encoder catalog can be asked for, checked against the
    /// identity registry and against the catalog's own rules.
    ///
    /// The catalog is a claim about what a format's writer produces, so a typo
    /// in an id or a row that names no declared dialect is a failure of the
    /// claim, not of style. CADIR is the one encoder with no catalog: it writes
    /// the neutral document, which has no dialect.
    #[test]
    fn every_catalog_names_declared_dialects() {
        for format in Format::all() {
            let encoder = build_encoder(format);
            let targets = encoder.targets();
            if targets.is_empty() {
                assert_eq!(
                    encoder.id(),
                    FormatId::new("cadir"),
                    "{}: only the neutral encoder may have no synthesis catalog",
                    encoder.id()
                );
                continue;
            }
            for target in targets {
                assert!(
                    target
                        .id
                        .as_str()
                        .starts_with(&format!("{}:", encoder.id())),
                    "{}: target {} is outside this encoder's own namespace",
                    encoder.id(),
                    target.id
                );
            }
        }
    }

    /// Each encoder's decode demand, pinned: a geometry writer that starts
    /// reading a design arena, or a writer that starts reading a product its
    /// demand skips, must widen its demand here, where review sees it.
    #[test]
    fn every_encoder_declares_its_decode_demand() {
        for format in Format::all() {
            let encoder = build_encoder(format);
            let expected = match encoder.id().as_str() {
                "step" | "iges" | "rhino" | "xt" => DecodeDemand::at(DecodeDepth::Geometry),
                "cadir" => DecodeDemand::everything(),
                "f3d" | "sldprt" | "fcstd" | "solidcraft" => DecodeDemand::at(DecodeDepth::Design),
                "usd" => DecodeDemand::at(DecodeDepth::Design)
                    .without(Product::StoredStates)
                    .without(Product::ModelingHistory)
                    .with_native(NativeDemand::None),
                other => panic!("{other}: no pinned decode demand"),
            };
            assert_eq!(encoder.demand(), expected, "{}", encoder.id());
        }
    }

    /// Each encoder's edit support, pinned: a geometry writer that starts
    /// admitting parameter edits, or a history writer whose cache-free edit
    /// reopen becomes verified, must change the pin here, where review sees it.
    #[test]
    fn every_encoder_declares_its_edit_support() {
        use cadmpeg_ir::codec::write::EditSupport;
        for format in Format::all() {
            let encoder = build_encoder(format);
            let expected = match encoder.id().as_str() {
                "step" | "iges" | "rhino" | "xt" | "usd" => EditSupport::EvaluatedOnly,
                "f3d" | "sldprt" | "fcstd" => EditSupport::UnverifiedHistory,
                "cadir" | "solidcraft" => EditSupport::VerifiedHistory,
                other => panic!("{other}: no pinned edit support"),
            };
            assert_eq!(encoder.edit_support(), expected, "{}", encoder.id());
        }
    }

    /// An explicit id the catalog does not carry is refused, and the refusal
    /// names the catalog so the caller can correct the request.
    ///
    /// Asked of `plan`, not of a request-level helper: catalog membership is
    /// the first step of every encoder's resolution, so an empty document is
    /// enough to reach it and the assertion covers the resolution each encoder
    /// actually runs.
    #[test]
    fn an_unknown_explicit_target_is_refused_with_the_catalog() {
        let ir = cadmpeg_ir::CadIr::empty();
        for format in Format::all() {
            let encoder = build_encoder(format);
            let requested = format!("{}:nonesuch", encoder.id());
            let error = encoder
                .plan(
                    cadmpeg_ir::codec::write::EncodeInput::new(&ir, None)
                        .with_target(TargetRequest::Explicit(&requested)),
                )
                .expect_err("an id outside the catalog is refused");
            let cadmpeg_ir::codec::write::EncodeError::UnsupportedTarget(refusal) = &error else {
                panic!("{}: expected a target refusal, got {error}", encoder.id());
            };
            assert_eq!(refusal.format(), encoder.id().as_str());
            assert_eq!(
                ({
                    let wire = json::to_value(refusal).expect("serialize refusal");
                    wire["refusal"]
                        .get("requested")
                        .or_else(|| wire["refusal"].get("source"))
                        .and_then(serde_json::Value::as_str)
                        .map(str::to_owned)
                })
                .as_deref(),
                Some(requested.as_str())
            );
            for target in encoder.targets() {
                assert!(
                    refusal
                        .available()
                        .iter()
                        .any(|available| available == target),
                    "{}: the refusal omits {}",
                    encoder.id(),
                    target.id
                );
            }
        }
    }

    /// No accepted target token collides with an output-format name.
    ///
    /// The Rust half of the checker rule that keeps `--to VALUE` unambiguous:
    /// a bare value is read as a format first and as a dialect alias second,
    /// so a local id or alias that is also a format name would be unreachable.
    /// `registry::tests::compiled_write_catalogs_match_registry_policy` applies
    /// the same rule to every catalog compiled into the current build.
    #[test]
    fn no_target_token_is_an_output_format_name() {
        for format in Format::all() {
            let encoder = build_encoder(format);
            for target in encoder.targets() {
                for token in target.accepted_tokens() {
                    assert!(
                        !Format::is_known_name(token).expect("embedded registry loads"),
                        "{}: accepted token {token} of {} is also an output format name",
                        encoder.id(),
                        target.id
                    );
                }
            }
        }
    }

    #[test]
    fn every_exportable_format_builds_an_encoder() {
        for format in Format::all() {
            let encoder = build_encoder(format);
            assert_eq!(encoder.id(), format.name());
        }
    }
}
