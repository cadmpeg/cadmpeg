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

    use super::build_encoder;
    use crate::Format;

    #[test]
    fn every_catalog_names_declared_dialects() {
        for format in Format::all() {
            let encoder = build_encoder(format);
            let targets = encoder.targets();
            if targets.is_empty() {
                assert_eq!(
                    encoder.id(),
                    cadmpeg_ir::format_id!("cadir"),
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
