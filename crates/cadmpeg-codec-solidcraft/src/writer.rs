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

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    kept_source::KeptSource, lowering::lowering_report, target::ResolvedWrite, ArenaCoverage,
    Consumption, EncodeInput, ExportBody, NativeDispositions, PatchConsumption, WritePath,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition};
use cadmpeg_ir::design::units::UnitSymbol::{Cm, Deg, Ft, In, Mm, Rad, M};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::UnknownId;
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};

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

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

/// The identity of the retained source image record.
pub(crate) fn source_image_id() -> UnknownId {
    UnknownId::compose(
        &cadmpeg_ir::identity_namespace!("solidcraft", "native", "source-image"),
        cadmpeg_ir::identity_key!("0"),
    )
}

/// The name of the format in the reasons of a report.
const LABEL: &str = "SolidCraft";

fn single_unit(unit: &Unit) -> Option<UnitSymbol> {
    unit.symbol()
        .filter(|symbol| matches!(symbol, Mm | Cm | M | In | Ft | Rad | Deg))
}

/// The unit a document parameter declares.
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

/// The expression text of a parameter: its source text with each reference as
/// the name that `ir` gives the referenced parameter, or its one literal.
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
    let patch = semantic::patch(ctx, input.ir, image);
    let reason = match &patch {
        Ok(patch) if patch.dropped.is_empty() => None,
        Ok(patch) => Some(patch.declined()),
        Err(CodecError::ResourceLimit(_)) => None,
        Err(error) => Some(error.to_string()),
    };
    let mut ungenerated = None;
    if let Some(reason) = reason.filter(|_| target.entry().is_some()) {
        match generate(Consumption::Degraded { reason }) {
            Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
            Err(error) if patch.is_err() => return Err(error),
            Err(error) => ungenerated = Some(error),
            written => return written,
        }
    }
    let mut body = retained_body(input.ir, image, Some(patch?))?;
    body.notes.extend(ungenerated.map(|error| {
        format!("generation from the neutral model does not write this document: {error}")
    }));
    Ok(body)
}

/// The file that keeps the retained document's features, each editable under
/// its own name: the source `image` itself, or its `patch`, which names each
/// edit it does not hold.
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
            basis: CensusBasis::IrArenas,
            counts: ir.census(),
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
