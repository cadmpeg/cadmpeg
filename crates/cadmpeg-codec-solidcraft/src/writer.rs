// SPDX-License-Identifier: Apache-2.0
//! Writing a `SolidCraft` design.
//!
//! An unedited design is written back byte for byte from the retained source
//! image. The document digest recorded at decode is the edit oracle: while the
//! document still digests to it, nothing outside the image changed and the
//! image is the whole answer. Parameter-expression edits are patched into the
//! retained document by [`semantic`], and a source-less model or an explicit
//! target dialect is generated as `solidcraft/87` by [`builder`]; unsupported
//! edits and features are refused by name instead of written wrong.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    target::ResolvedWrite, ArenaCoverage, Consumption, EncodeInput, ExportBody, NativeDispositions,
    WritePath,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::export::{
    CensusBasis, EntityCensus, FeatureLowering, FeatureOperationKind, LoweringOutcome,
    LoweringReport,
};

use crate::dialect::FORMAT;

mod assembly;
mod body_ops;
mod builder;
mod dressup;
mod expr;
mod extrude;
pub(crate) mod import;
mod lower;
mod planes;
mod references;
mod revolve;
mod semantic;
mod sketch;
mod split;
mod stored;

/// The identity of the retained source image record.
pub(crate) fn source_image_id() -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "native", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

/// The codec digest under which a decode records [`document_digest`] and a
/// write compares it.
pub(crate) const DOCUMENT_DIGEST: &str = "solidcraft_document_local_sha256";

/// The digest a write compares: every neutral arena, the source metadata, and
/// every native record except the source image.
pub(crate) fn document_digest(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
) -> Result<Sha256Digest, CodecError> {
    let digest = cadmpeg_ir::hash::document_local_sha256(
        ctx,
        ir,
        ir.source.as_ref(),
        FORMAT,
        source_image_id().as_str(),
    )?;
    Sha256Digest::try_from(digest)
        .map_err(|_| CodecError::malformed("the SolidCraft document digest is no SHA-256 digest"))
}

/// The digest the decode of this design recorded.
fn recorded_digest(input: EncodeInput<'_>) -> Result<Sha256Digest, CodecError> {
    input
        .fidelity
        .and_then(|fidelity| fidelity.codec_digests.get(DOCUMENT_DIGEST))
        .cloned()
        .ok_or_else(|| {
            CodecError::NotImplemented("the document carries no SolidCraft write baseline".into())
        })
}

/// The document text of a unit factor.
fn symbol_text(symbol: UnitSymbol) -> Option<&'static str> {
    Some(match symbol {
        UnitSymbol::Mm => "mm",
        UnitSymbol::Cm => "cm",
        UnitSymbol::M => "m",
        UnitSymbol::In => "in",
        UnitSymbol::Ft => "ft",
        UnitSymbol::Rad => "rad",
        UnitSymbol::Deg => "deg",
        _ => return None,
    })
}

/// The document text of a unit of one factor to the first power.
fn single_unit(unit: &Unit) -> Option<&'static str> {
    match unit.0.as_slice() {
        [factor] if factor.power.get() == 1 => symbol_text(factor.symbol),
        _ => None,
    }
}

/// The unit a document parameter declares.
fn unit_text(parameter: &DesignParameter) -> Option<&'static str> {
    parameter
        .unit
        .as_ref()
        .and_then(single_unit)
        .or(match parameter.kind.as_ref() {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => Some("mm"),
            Some(ValueKind::Quantity(Quantity::ANGLE)) => Some("rad"),
            _ => None,
        })
}

/// The name and expression text of a parameter: its source text with each
/// reference as the referenced name, or its one literal.
fn parameter_text(ir: &CadIr, parameter: &DesignParameter) -> Result<(String, String), CodecError> {
    let refuse = |what: &str| {
        CodecError::NotImplemented(format!(
            "parameter {} {what}, which this writer cannot spell",
            parameter.id
        ))
    };
    let name = parameter
        .name
        .as_ref()
        .ok_or_else(|| refuse("has no name"))?
        .as_str()
        .to_owned();
    let ParameterDefinition::Expression(expression) = &parameter.definition else {
        return Err(refuse("has no expression"));
    };
    let names = ir
        .design
        .parameters
        .iter()
        .filter_map(|other| {
            other
                .name
                .as_ref()
                .map(|name| (other.id.clone(), name.as_str().to_owned()))
        })
        .collect();
    let text = expr::translate(expression, &names, &names)?;
    Ok((name, text))
}

/// Plan the export the resolved request names.
///
/// A request that preserves the source (an inherited target, or the source's
/// own dialect) replays or patches the retained image. Any other request, or a
/// source-less model, is generated from the neutral model by [`builder`].
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    target: &ResolvedWrite<'_>,
    step_exporter: Option<crate::StepExporter>,
) -> Result<ExportBody, CodecError> {
    let image = input
        .fidelity
        .and_then(|fidelity| fidelity.retained_record(source_image_id().as_str()))
        .and_then(|record| record.data());
    if target.entry().is_none() || target.preserves_source() {
        match image {
            Some(image) => return preserve(ctx, input, image),
            None if target.entry().is_none() => {
                return Err(target.unavailable(
                    "its retained source image is unavailable, and the dialect is not one this \
                     writer generates",
                ))
            }
            None => {}
        }
    }
    let encoding = if *target.target_id() == crate::dialect::SOLIDCRAFT_JSON_V87 {
        builder::Encoding::Json
    } else {
        builder::Encoding::Container
    };
    let consumption = if image.is_none() && target.source_preservation_eligible() {
        Consumption::Degraded {
            reason: "the retained SolidCraft source image is unavailable".into(),
        }
    } else {
        Consumption::NotConsumed
    };
    builder::write(input, encoding, consumption, step_exporter)
}

/// Replay the image of an unedited design, or patch an edited one. Both
/// write each feature of the retained document as it is.
fn preserve(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    image: &[u8],
) -> Result<ExportBody, CodecError> {
    let baseline = recorded_digest(input)?;
    let mut body = if document_digest(ctx, input.ir)? == baseline {
        let mut body = ExportBody::new(
            image.to_vec(),
            EntityCensus {
                basis: CensusBasis::IrArenas,
                counts: input.ir.census(),
            },
            WritePath::VerbatimReplay,
            ArenaCoverage::Complete,
            NativeDispositions::written(),
        );
        body.notes = vec!["the retained SolidCraft source image was replayed unchanged".into()];
        body
    } else {
        semantic::write(ctx, input, image, &baseline)?
    };
    body.lowering = Some(retained_lowering(input.ir));
    Ok(body)
}

/// The lowering of a write that keeps the retained document's features:
/// each feature stays editable under its own name.
fn retained_lowering(ir: &CadIr) -> LoweringReport {
    LoweringReport {
        features: ir
            .design
            .features
            .iter()
            .map(|feature| {
                let name = feature.name.as_deref().and_then(NonBlankString::new);
                FeatureLowering {
                    source_feature: feature.id.clone(),
                    source_name: name.clone(),
                    source_operation: FeatureOperationKind::from_operation(
                        &feature.definition.operation,
                    ),
                    outcome: LoweringOutcome::Editable,
                    target_features: name.into_iter().collect(),
                }
            })
            .collect(),
        freeze_boundaries: Vec::new(),
    }
}
