// SPDX-License-Identifier: Apache-2.0
//! STEP payloads for generated import features.

use cadmpeg_core::{json, CodecError};
#[cfg(test)]
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::document::CadIr;
#[cfg(test)]
use cadmpeg_ir::report::{
    loss::{LossCategory, LossTaxonomy},
    Severity,
};
use serde_json::Value;

use super::builder::Encoding;

pub(super) fn boundary_ir(
    source: &CadIr,
    topology: &cadmpeg_ir::document::Topology,
    scope: &cadmpeg_ir::ids::ProductDefinitionId,
) -> CadIr {
    let mut ir = CadIr::empty();
    ir.tolerances = source.tolerances;
    ir.geometry = topology.clone();
    let mut root = cadmpeg_ir::products::ProductDefinition::root(
        scope.clone(),
        cadmpeg_ir::products::ExternalDocument::default(),
    );
    root.bodies = topology.bodies.iter().map(|body| body.id.clone()).collect();
    ir.model.product_definitions.push(root);
    ir
}

#[cfg(test)]
pub(crate) fn test_step_exporter(ir: &CadIr) -> Result<Vec<u8>, CodecError> {
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(ir, None))
        .map_err(|error| CodecError::NotImplemented(format!("STEP export failed: {error}")))?;
    for loss in &plan.report().losses {
        if loss.severity >= Severity::Error
            || (loss.severity >= Severity::Warning
                && (matches!(
                    loss.code.category(),
                    LossCategory::Geometry | LossCategory::Topology
                ) || matches!(
                    loss.code.taxonomy(),
                    LossTaxonomy::GeometryNotTransferred
                        | LossTaxonomy::TopologyNotTransferred
                        | LossTaxonomy::MissingGeometryStream
                        | LossTaxonomy::SourceTopologyInvalid
                        | LossTaxonomy::NoExportableSolids
                        | LossTaxonomy::HiddenBodyOmitted
                        | LossTaxonomy::BodyTransformNotApplied
                )))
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
    Ok(bytes)
}

pub(super) type Blob = (String, Vec<u8>);

pub(super) fn record(
    ir: &CadIr,
    encoding: Encoding,
    id: u64,
    name: &str,
    names: &[String],
    step_exporter: Option<crate::StepExporter>,
) -> Result<(Value, Option<Blob>), CodecError> {
    let bytes = step_exporter.ok_or_else(|| {
        CodecError::NotImplemented(
            "STEP export is unavailable in this encoder configuration".into(),
        )
    })?(ir)?;
    let text = std::str::from_utf8(&bytes)
        .map_err(|_| CodecError::NotImplemented("STEP export is not UTF-8".into()))?;
    if !text.starts_with("ISO-10303-21;") || !text.trim_end().ends_with("END-ISO-10303-21;") {
        return Err(CodecError::NotImplemented(
            "STEP export is not a Part 21 document".into(),
        ));
    }
    let mut feature = json!({"id": id, "name": name, "type": "import", "file": "imported.step", "step": "", "body_names": names});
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_carriers_allow_step_import_only_at_info_severity() {
        use cadmpeg_ir::topology::{CoedgeUseCurve, ParameterInterval};

        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let mut local = ir.geometry.curves[0].clone();
        local.id = "solidcraft:test:curve#construction".try_into().unwrap();
        ir.geometry.coedges[0].use_curve = Some(CoedgeUseCurve {
            curve: local.id.clone(),
            parameter_range: ParameterInterval::new([0.0, 1.0]).unwrap(),
        });
        ir.geometry.curves.push(local);

        let check_loss = |ir: &CadIr, code: &str, severity: Severity| {
            let plan = cadmpeg_codec_step::StepCodec::default()
                .plan(EncodeInput::new(ir, None))
                .unwrap();
            assert!(plan.report().losses.iter().any(|loss| {
                loss.code.local_code() == code
                    && loss.severity == severity
                    && loss.code.taxonomy() == LossTaxonomy::GeometryNotTransferred
            }));
        };
        check_loss(
            &ir,
            "geometry.construction-carrier-not-written",
            Severity::Info,
        );
        test_step_exporter(&ir).unwrap();

        let edge = &ir.geometry.coedges[0].edge;
        ir.geometry
            .edges
            .iter_mut()
            .find(|candidate| &candidate.id == edge)
            .unwrap()
            .set_curve(None)
            .unwrap();
        check_loss(&ir, "geometry.carrier-not-written", Severity::Warning);
        assert!(matches!(
            test_step_exporter(&ir),
            Err(CodecError::NotImplemented(_))
        ));
    }

    #[test]
    fn rejects_missing_and_invalid_exporters() {
        let ir = CadIr::empty();
        let error = record(&ir, Encoding::Json, 1, "Import1", &[], None).unwrap_err();
        assert!(error.to_string().contains("STEP export is unavailable"));
        let exporters: [crate::StepExporter; 2] =
            [|_| Ok(vec![0xff]), |_| Ok(b"ISO-10303-21;".to_vec())];
        for exporter in exporters {
            assert!(record(&ir, Encoding::Json, 1, "Import1", &[], Some(exporter)).is_err());
        }
    }
}
