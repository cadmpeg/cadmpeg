// SPDX-License-Identifier: Apache-2.0
//! STEP payloads for generated import features.

use cadmpeg_core::{json, CodecError};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::{
    loss::{LossCategory, LossTaxonomy},
    Severity,
};
use serde_json::Value;

use super::builder::Encoding;

pub(super) fn export_step(ir: &CadIr) -> Result<Vec<u8>, CodecError> {
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(ir, None))
        .map_err(|error| CodecError::NotImplemented(format!("STEP export failed: {error}")))?;
    for loss in &plan.report().losses {
        if loss.severity >= Severity::Error
            || (loss.severity >= Severity::Warning
                && matches!(
                    loss.code.category(),
                    LossCategory::Geometry | LossCategory::Topology
                ))
            || matches!(
                loss.code.taxonomy(),
                LossTaxonomy::GeometryNotTransferred
                    | LossTaxonomy::TopologyNotTransferred
                    | LossTaxonomy::MissingGeometryStream
                    | LossTaxonomy::SourceTopologyInvalid
                    | LossTaxonomy::NoExportableSolids
                    | LossTaxonomy::HiddenBodyOmitted
                    | LossTaxonomy::BodyTransformNotApplied
            )
        {
            return Err(CodecError::NotImplemented(format!(
                "STEP export loss: {}",
                loss.message
            )));
        }
    }
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)
        .map_err(|error| CodecError::NotImplemented(format!("STEP export failed: {error}")))?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| CodecError::NotImplemented("STEP export is not UTF-8".into()))?;
    if !text.starts_with("ISO-10303-21;") || !text.trim_end().ends_with("END-ISO-10303-21;") {
        return Err(CodecError::NotImplemented(
            "STEP export is not a Part 21 document".into(),
        ));
    }
    Ok(bytes)
}

pub(super) type Blob = (String, Vec<u8>);

pub(super) fn record(
    ir: &CadIr,
    encoding: Encoding,
    names: &[String],
) -> Result<(Value, Option<Blob>), CodecError> {
    let bytes = export_step(ir)?;
    let mut feature = json!({"id": 1, "name": "Import1", "type": "import", "file": "imported.step", "step": "", "body_names": names});
    let blob = match encoding {
        Encoding::Container => {
            let path = format!("blobs/{}.step", cadmpeg_ir::hash::sha256_hex(&bytes));
            feature["step_blob"] = json!(path);
            Some((path, bytes))
        }
        Encoding::Json => {
            feature["step"] = json!(String::from_utf8(bytes)
                .map_err(|_| CodecError::NotImplemented("STEP export is not UTF-8".into()))?);
            None
        }
    };
    Ok((feature, blob))
}
