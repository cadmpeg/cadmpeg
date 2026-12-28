// SPDX-License-Identifier: Apache-2.0
//! Writing a `SolidCraft` design.
//!
//! An unedited design is written back byte for byte from the retained source
//! image. [`semantic`] patches edits of parameter expressions into the retained
//! document. [`builder`] generates every other design as `solidcraft/87`: one
//! without its source, one for another dialect, and one with an edit that the
//! patch does not write. Where no generated file is of the source's dialect, or
//! the generator refuses the design, the patched file is written and names each
//! edit that it does not hold.

use std::io::{Cursor, Write};

use cadmpeg_container::member_options;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::kept_source::{new_or_patched, KeptSource};
use cadmpeg_ir::codec::write::target::ResolvedWrite;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, Consumption, EncodeInput, ExportBody, NativeDispositions, PatchConsumption,
    WritePath,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::units::UnitSymbol::{Cm, Deg, Ft, In, Mm, Rad, M};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};
use cadmpeg_lower::lowering::lowering_report;
use serde_json::Value;
use zip::{CompressionMethod, ZipWriter};

use crate::decode::source_image_id;
use crate::package::{DOCUMENT_MEMBER, MARKER_MEMBER};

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
mod swept;

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

/// The container that holds `document` and `members` behind its `marker`.
fn container<'a>(
    marker: &[u8],
    document: &Value,
    members: impl IntoIterator<Item = Result<(&'a str, CompressionMethod, &'a [u8]), CodecError>>,
) -> Result<Vec<u8>, CodecError> {
    let document = serde_json::to_vec(document)
        .map_err(|error| CodecError::malformed(format_args!("SolidCraft document: {error}")))?;
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    let mut add = |(name, method, bytes): (&str, CompressionMethod, &[u8])| {
        zip.start_file(name, member_options(method))
            .map_err(|error| zip_error(&error))?;
        zip.write_all(bytes).map_err(CodecError::from)
    };
    add((MARKER_MEMBER, CompressionMethod::Stored, marker))?;
    add((DOCUMENT_MEMBER, CompressionMethod::Deflated, &document))?;
    for member in members {
        add(member?)?;
    }
    Ok(zip
        .finish()
        .map_err(|error| zip_error(&error))?
        .into_inner())
}

const LABEL: &str = "SolidCraft";

fn single_unit(unit: &Unit) -> Option<UnitSymbol> {
    unit.symbol()
        .filter(|symbol| matches!(symbol, Mm | Cm | M | In | Ft | Rad | Deg))
}

fn parameter_unit(parameter: &DesignParameter) -> Option<UnitSymbol> {
    parameter
        .unit
        .as_ref()
        .and_then(single_unit)
        .or(match parameter.kind.as_ref() {
            Some(ValueKind::Quantity(Quantity::LENGTH)) => Some(UnitSymbol::Mm),
            Some(ValueKind::Quantity(Quantity::ANGLE)) => Some(UnitSymbol::Rad),
            _ => None,
        })
}

fn expression_text(ir: &CadIr, parameter: &DesignParameter) -> Result<String, CodecError> {
    let refuse = |what: &str| {
        CodecError::NotImplemented(format!(
            "parameter {} {what}, which this writer cannot spell",
            parameter.id
        ))
    };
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
    expr::translate(expression, &names, &names, false)
        .map(|rendered| rendered.text)
        .map_err(|reason| refuse(&format!("has an unsupported expression edit ({reason})")))
}

/// Plan the export the resolved request names (§3.4, Paths).
///
/// A request that preserves the source (an inherited target, or the source's
/// own dialect) replays the retained image of an unedited document, patches
/// the edits of another, and generates the document where the patch does not
/// write each edit. The patched file is the last form: it is written where no
/// generated file is of the source's dialect or the generator refuses the
/// document. Any other request, or a source-less model, is generated.
pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    target: &ResolvedWrite<'_>,
    step_exporter: Option<crate::StepExporter>,
) -> Result<ExportBody, CodecError> {
    let encoding = if *target.target_id() == crate::dialect::SOLIDCRAFT_JSON_V87 {
        builder::Encoding::Json
    } else {
        builder::Encoding::Container
    };
    let generate = |consumption| builder::write(ctx, input, encoding, consumption, step_exporter);
    let source_image = source_image_id();
    if target.entry().is_some() && !target.preserves_source() {
        return generate(input.without_source(target, source_image.as_str(), LABEL));
    }
    let image = match input.kept_source(ctx, source_image.as_str())? {
        KeptSource::Unavailable => return generate(Consumption::source_unavailable(LABEL)),
        KeptSource::Unedited(image) => return retained_body(input.ir, image, None),
        KeptSource::Edited(image) => image,
    };
    let in_catalog = target.entry().is_some();
    let patch = match semantic::patch(ctx, input.ir, image) {
        Ok(patch) => patch,
        Err(error) if in_catalog && !matches!(error, CodecError::ResourceLimit(_)) => {
            return generate(Consumption::Degraded {
                reason: error.to_string(),
            });
        }
        Err(error) => return Err(error),
    };
    if !in_catalog || patch.dropped.is_empty() {
        return retained_body(input.ir, image, Some(patch));
    }
    new_or_patched(patch.declined(), generate, || {
        retained_body(input.ir, image, Some(patch))
    })
}

fn retained_body(
    ir: &CadIr,
    image: &[u8],
    patch: Option<semantic::Patch>,
) -> Result<ExportBody, CodecError> {
    let (losses, patched) = patch.map_or((Vec::new(), None), |patch| {
        let mut losses = patch.losses;
        losses.extend(patch.dropped);
        (losses, patch.written)
    });
    let (bytes, write_path, note) = match patched {
        Some(patched) => (
            patched.bytes,
            WritePath::Patched {
                consumption: PatchConsumption::Independent(Consumption::NotConsumed),
            },
            format!(
                "{} parameter expressions were patched in the retained document",
                patched.expressions
            ),
        ),
        None => (
            image.to_vec(),
            WritePath::VerbatimReplay,
            if losses.is_empty() {
                "the retained SolidCraft source image was replayed unchanged"
            } else {
                "the retained SolidCraft source image was replayed without the document's edits"
            }
            .to_owned(),
        ),
    };
    let mut body = ExportBody::new(
        bytes,
        EntityCensus {
            counts: ir.census(),
            ..EntityCensus::new(CensusBasis::IrArenas)
        },
        write_path,
        ArenaCoverage::Complete,
        NativeDispositions::written(),
    );
    body.losses = losses;
    body.notes = vec![note];
    body.lowering = Some(lowering_report(
        ir,
        ir.design.features.iter().map(|feature| {
            let name = feature.name.as_deref().and_then(NonBlankString::new);
            (feature, Some(name.into_iter().collect()))
        }),
        [],
    )?);
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_ir::codec::write::target::{
        target_loss_kind, TargetRequest, SOURCE_DIALECT_DISPLACED,
    };
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    #[test]
    fn an_off_catalog_source_with_a_dropped_edit_synthesizes_and_charges_displacement() {
        let source = crate::test_support::container(
            &crate::test_support::box_document("solidcraft/57"),
            &[],
        );
        let (mut ir, _, fidelity) = crate::SolidcraftCodec
            .decode(
                &mut Cursor::new(&source),
                &DecodeOptions {
                    demand: DecodeDepth::Design.into(),
                    ..DecodeOptions::default()
                },
            )
            .unwrap()
            .into_parts();
        ir.design.features[0].name = Some("RenamedBox".to_owned());
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .expect("off-catalog dropped edit synthesizes to default target");
        let displaced = target_loss_kind(
            cadmpeg_ir::loss_namespace!("solidcraft"),
            SOURCE_DIALECT_DISPLACED,
        );
        assert!(
            plan.report()
                .losses
                .iter()
                .any(|loss| loss.code == displaced),
            "{:?}",
            plan.report().losses
        );
    }
}
