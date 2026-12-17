// SPDX-License-Identifier: Apache-2.0
//! The edited-design write: the retained document patched with the typed
//! edits of the neutral model, then packed again.
//!
//! The writer knows one edit family, a parameter's expression. It decodes the
//! retained source image again for its baseline. The edit stands when the
//! edited model, after each changed expression is put back, digests to that
//! baseline, or when applying those expressions to the baseline with the
//! design editor reproduces the edited model. Every other edit is refused
//! by name. A model cache is keyed to the document it was computed for, so a
//! patched container is written without its `cache/`: `SolidCraft` rebuilds
//! it from the history.

use std::collections::BTreeMap;
use std::io::{Cursor, Write};

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    ArenaCoverage, Consumption, EncodeInput, ExportBody, NativeDispositions, PatchConsumption,
    WritePath,
};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::report::export::{CensusBasis, EntityCensus};
use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, System, ZipWriter};

use crate::loss::SolidcraftLossCode;
use crate::package::{Package, DOCUMENT_MEMBER, MARKER_MEMBER};

/// The member prefix of the model cache.
const CACHE_PREFIX: &str = "cache/";

fn refuse(reason: impl Into<String>) -> CodecError {
    CodecError::NotImplemented(reason.into())
}

/// One edited parameter: its name and the expression to write.
struct Edit {
    name: String,
    expression: String,
}

/// The admitted decode of `image`: the document a caller edits.
fn baseline(image: &[u8]) -> Result<CadIr, CodecError> {
    let decoded = crate::SolidcraftCodec
        .decode(
            &mut Cursor::new(image),
            &cadmpeg_ir::DecodeOptions {
                demand: cadmpeg_core::decode::DecodeDepth::Design.into(),
                ..cadmpeg_ir::DecodeOptions::default()
            },
        )
        .map_err(|failure| match failure {
            cadmpeg_ir::DecodeFailure::Codec(error) => error,
            failure => {
                CodecError::malformed(format_args!("SolidCraft document baseline: {failure}"))
            }
        })?;
    Ok(decoded.into_parts().0)
}

/// The parameters whose expression differs from the baseline, proved to be
/// the only change since decode.
fn edits(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    image: &[u8],
    expected: &Sha256Digest,
) -> Result<Vec<Edit>, CodecError> {
    let before = baseline(image)?;
    let original: BTreeMap<_, _> = before
        .design
        .parameters
        .iter()
        .map(|parameter| (parameter.id.as_str(), parameter))
        .collect();
    let mut edits = Vec::new();
    let mut reverted = ir.clone();
    for parameter in &mut reverted.design.parameters {
        let Some(base) = original.get(parameter.id.as_str()) else {
            return Err(refuse(format!(
                "parameter {} is new: this writer edits the expressions of existing parameters only",
                parameter.id
            )));
        };
        if parameter.definition != base.definition {
            let (name, expression) = super::parameter_text(ir, parameter)?;
            edits.push(Edit { name, expression });
            parameter.definition.clone_from(&base.definition);
            parameter.value.clone_from(&base.value);
        }
    }
    if super::document_digest(ctx, &reverted)? == *expected
        || expression_edit_matches(ctx, ir, &before)?
    {
        return Ok(edits);
    }
    Err(refuse(
        "the document changed beyond parameter expressions since decode, and this writer \
         has no serializer for those edits",
    ))
}

/// Whether `ir` is `before` after the design editor replaces each changed
/// parameter expression.
fn expression_edit_matches(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    before: &CadIr,
) -> Result<bool, CodecError> {
    use cadmpeg_ir::design::parameter::ParameterDefinition;

    let original: BTreeMap<_, _> = before
        .design
        .parameters
        .iter()
        .map(|parameter| (parameter.id.clone(), parameter.definition.clone()))
        .collect();
    if ir.design.parameters.len() != original.len() {
        return Ok(false);
    }
    let mut replay = before.clone();
    let Ok(mut editor) = replay.edit(&cadmpeg_ir::report::strictness::Strictness::default()) else {
        return Ok(false);
    };
    let mut changed = false;
    for parameter in &ir.design.parameters {
        let Some(base) = original.get(&parameter.id) else {
            return Ok(false);
        };
        if &parameter.definition == base {
            continue;
        }
        let ParameterDefinition::Expression(expression) = &parameter.definition else {
            return Ok(false);
        };
        changed = true;
        if editor
            .set_parameter_expression(&parameter.id, expression.clone())
            .is_err()
        {
            return Ok(false);
        }
    }
    if !changed {
        return Ok(false);
    }
    Ok(super::document_digest(ctx, editor.document())? == super::document_digest(ctx, ir)?)
}

/// Set each edit in the `params` records of `document`.
fn patch(document: &mut Value, edits: &[Edit]) -> Result<(), CodecError> {
    let params = document
        .get_mut("params")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| refuse("the retained document has no params list"))?;
    for edit in edits {
        let record = params
            .iter_mut()
            .find(|record| record.get("name").and_then(Value::as_str) == Some(&edit.name))
            .ok_or_else(|| {
                refuse(format!(
                    "parameter {} is not a record of the document's params list, so its \
                     expression has no field to write",
                    edit.name
                ))
            })?;
        record["expr"] = Value::String(edit.expression.clone());
    }
    Ok(())
}

fn options(method: CompressionMethod) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .system(System::Unix)
}

fn json_error(error: &serde_json::Error) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft document: {error}"))
}

fn zip_error(error: &zip::result::ZipError) -> CodecError {
    CodecError::malformed(format_args!("SolidCraft container: {error}"))
}

/// Write the edited design.
pub(super) fn write(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    image: &[u8],
    baseline: &Sha256Digest,
) -> Result<ExportBody, CodecError> {
    let edits = edits(ctx, input.ir, image, baseline)?;
    let mut losses = Vec::new();
    let bytes = if image.starts_with(b"PK") {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(image, &arena, &policy)?;
        let package = Package::open(&ctx, root)?;
        let mut document: Value = cadmpeg_core::serde_erase::json::from_slice(
            package.member(&ctx, DOCUMENT_MEMBER)?.window(),
        )
        .map_err(|error| json_error(&error))?;
        patch(&mut document, &edits)?;
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let mut dropped = 0_usize;
        let mut put = |name: &str, method, bytes: &[u8]| -> Result<(), CodecError> {
            zip.start_file(name, options(method))
                .map_err(|error| zip_error(&error))?;
            zip.write_all(bytes)?;
            Ok(())
        };
        put(
            MARKER_MEMBER,
            CompressionMethod::Stored,
            package.member(&ctx, MARKER_MEMBER)?.window(),
        )?;
        put(
            DOCUMENT_MEMBER,
            CompressionMethod::Deflated,
            &serde_json::to_vec(&document).map_err(|error| json_error(&error))?,
        )?;
        for name in package.roles().keys() {
            if name == MARKER_MEMBER || name == DOCUMENT_MEMBER {
                continue;
            }
            if name.starts_with(CACHE_PREFIX) {
                dropped += 1;
                continue;
            }
            put(
                name,
                CompressionMethod::Stored,
                package.member(&ctx, name)?.window(),
            )?;
        }
        if dropped > 0 {
            losses.push(SolidcraftLossCode::ModelCacheStale.note(format!(
                "{dropped} model cache members were not written: the cache is keyed to the \
                 unedited document, and SolidCraft rebuilds it from the history"
            )));
        }
        let out = zip
            .finish()
            .map_err(|error| zip_error(&error))?
            .into_inner();
        ctx.finish_session()?;
        out
    } else {
        const BOM: &[u8] = &[0xef, 0xbb, 0xbf];
        let (has_bom, json_bytes) = match image.strip_prefix(BOM) {
            Some(stripped) => (true, stripped),
            None => (false, image),
        };
        let mut document: Value = cadmpeg_core::serde_erase::json::from_slice(json_bytes)
            .map_err(|error| json_error(&error))?;
        patch(&mut document, &edits)?;
        let mut out = Vec::new();
        if has_bom {
            out.extend_from_slice(BOM);
        }
        serde_json::to_writer_pretty(&mut out, &document).map_err(|error| json_error(&error))?;
        if image.ends_with(b"\n") {
            out.push(b'\n');
        }
        out
    };
    let mut body = ExportBody::new(
        bytes,
        EntityCensus {
            basis: CensusBasis::IrArenas,
            counts: input.ir.census(),
        },
        WritePath::Patched {
            consumption: PatchConsumption::Independent(Consumption::NotConsumed),
        },
        ArenaCoverage::Complete,
        NativeDispositions::written(),
    );
    body.losses = losses;
    body.notes = vec![format!(
        "{} parameter expressions were patched in the retained document",
        edits.len()
    )];
    Ok(body)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::DecodeDepth;
    use cadmpeg_core::json;
    use cadmpeg_ir::codec::write::target::TargetRequest;
    use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::edit::{DependencyNode, Literal};
    use cadmpeg_ir::design::evaluation::EvaluationStatus;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::design::units::{Unit, UnitFactor, UnitSymbol};
    use cadmpeg_ir::report::strictness::Strictness;
    use cadmpeg_ir::scalar::FiniteReal;

    fn rectangle() -> serde_json::Value {
        json!({
            "format":"solidcraft/87", "name":"Rectangle", "units":"mm",
            "params":[{"name":"w","expr":"20 mm","unit":"mm","model":false},
                      {"name":"h","expr":"10 mm","unit":"mm","model":false},
                      {"name":"d","expr":"2 * w + 5 mm","unit":"mm","model":false}],
            "features":[
                {"id":1,"name":"Sketch","type":"sketch","plane":{"type":"origin","name":"XY"},
                 "sketch":{"points":[{"id":"origin","pos":[0.0,0.0],"fixed":true},
                     {"id":"p1","pos":[0.0,0.0]}, {"id":"p2","pos":[20.0,0.0]},
                     {"id":"p3","pos":[20.0,10.0]}, {"id":"p4","pos":[0.0,10.0]}],
                     "curves":[{"id":"l1","type":"line","a":1,"b":2},
                         {"id":"l2","type":"line","a":2,"b":3},
                         {"id":"l3","type":"line","a":3,"b":4},
                         {"id":"l4","type":"line","a":4,"b":1}],
                     "constraints":[{"id":"k1","type":"coincident","p":0,"q":1},
                         {"id":"k2","type":"horizontal","l":0},{"id":"k3","type":"vertical","l":1},
                         {"id":"k4","type":"horizontal","l":2},{"id":"k5","type":"vertical","l":3},
                         {"id":"k6","type":"distance_x","p":1,"q":2,"value":20.0,"param":"w"},
                         {"id":"k7","type":"distance_y","p":2,"q":3,"value":10.0,"param":"h"}]}},
                {"id":2,"name":"Extrude1","type":"extrude","sketch":1,"profiles":{"type":"all"},
                 "extent":{"distance":"d","direction":"positive"},"operation":"new_body"}
            ]
        })
    }

    fn design_options() -> DecodeOptions {
        DecodeOptions {
            demand: DecodeDepth::Design.into(),
            ..DecodeOptions::default()
        }
    }

    #[test]
    fn a_parameter_edit_marks_dependents_stale_and_patches_the_container() {
        let source = crate::test_support::container(
            &rectangle(),
            &[
                ("notes.txt", b"sentinel\n"),
                ("cache/model.json", br#"{"document":"stale"}"#),
            ],
        );
        let (mut ir, _, fidelity) = crate::SolidcraftCodec
            .decode(&mut Cursor::new(&source), &design_options())
            .unwrap()
            .into_parts();
        assert!(
            ir.design
                .sketches
                .iter()
                .all(|sketch| sketch.solve.status == EvaluationStatus::Current),
            "sketch solve starts current"
        );
        assert!(
            ir.design.scopes.iter().any(|scope| {
                scope
                    .current
                    .iter()
                    .any(|state| state.status == EvaluationStatus::Current)
            }),
            "a current state starts current"
        );
        let width = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "w")
            })
            .unwrap()
            .id
            .clone();
        let depth = ir
            .design
            .parameters
            .iter()
            .find(|parameter| {
                parameter
                    .name
                    .as_ref()
                    .is_some_and(|name| name.as_str() == "d")
            })
            .unwrap()
            .id
            .clone();
        ir.edit(&Strictness::default())
            .unwrap()
            .set_dimension(
                &width,
                Literal::Number {
                    value: FiniteReal::new(30.0).unwrap(),
                    unit: Unit(vec![UnitFactor {
                        symbol: UnitSymbol::Mm,
                        power: std::num::NonZeroI8::new(1).unwrap(),
                    }]),
                },
            )
            .unwrap();
        assert!(
            ir.design
                .sketches
                .iter()
                .any(|sketch| sketch.solve.status == EvaluationStatus::Stale),
            "the sketch solve is stale"
        );
        assert!(
            ir.design.scopes.iter().any(|scope| {
                scope
                    .current
                    .iter()
                    .any(|state| state.status == EvaluationStatus::Stale)
            }),
            "a current state is stale"
        );
        let driven = ir
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.id == depth)
            .unwrap();
        assert_eq!(
            driven.value,
            Some(ParameterValue::Number(FiniteReal::new(65.0).unwrap()))
        );
        let sketch = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Sketch"))
            .unwrap()
            .id
            .clone();
        let extrude = ir
            .design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some("Extrude1"))
            .unwrap()
            .id
            .clone();
        let impact = ir
            .design_dependencies()
            .unwrap()
            .dependents([DependencyNode::Parameter(width)]);
        assert!(impact.features.contains(&sketch));
        assert!(impact.features.contains(&extrude));
        let plan = crate::test_support::encoder()
            .plan(EncodeInput::new(&ir, Some(&fidelity)).with_target(TargetRequest::Inherit))
            .unwrap();
        assert!(
            plan.report()
                .losses
                .iter()
                .any(|loss| loss.code.to_string().ends_with("cache.model-stale")),
            "{:?}",
            plan.report().losses
        );
        let mut out = Vec::new();
        plan.write_to(&mut out).unwrap();
        let members = crate::test_support::members(&out);
        assert!(members
            .iter()
            .any(|(name, bytes)| name == "notes.txt" && bytes == b"sentinel\n"));
        assert!(members.iter().all(|(name, _)| !name.starts_with("cache/")));
        let document = members
            .iter()
            .find(|(name, _)| name == "document.json")
            .unwrap();
        let document: serde_json::Value =
            cadmpeg_core::serde_erase::json::from_slice(&document.1).unwrap();
        let expression = |name: &str| {
            document["params"]
                .as_array()
                .unwrap()
                .iter()
                .find(|parameter| parameter["name"] == name)
                .unwrap()["expr"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        assert_eq!(expression("w"), "30 mm");
        assert_eq!(expression("d"), "2 * w + 5 mm");
    }
}
