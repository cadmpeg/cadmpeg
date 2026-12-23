// SPDX-License-Identifier: Apache-2.0
//! Stored synthetic bundle editing and validation adapters.
use cadmpeg_core::json;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions, DecodeResult};
use serde_json::Value;
use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

pub(crate) fn members(bytes: &[u8], edit: impl FnOnce(&mut BTreeMap<String, Vec<u8>>)) -> Vec<u8> {
    members_with(
        bytes,
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored),
        edit,
    )
}
/// The bundle `bytes` with its members edited and written with `options`.
pub(crate) fn members_with(
    bytes: &[u8],
    options: zip::write::SimpleFileOptions,
    edit: impl FnOnce(&mut BTreeMap<String, Vec<u8>>),
) -> Vec<u8> {
    let mut source = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut members = BTreeMap::new();
    for index in 0..source.len() {
        let mut member = source.by_index(index).unwrap();
        let mut bytes = Vec::new();
        member.read_to_end(&mut bytes).unwrap();
        members.insert(member.name().unwrap().into_owned(), bytes);
    }
    edit(&mut members);
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in members {
        output.start_file(name, options).unwrap();
        output.write_all(&bytes).unwrap();
    }
    output.finish().unwrap().into_inner()
}
pub(crate) fn edit(bytes: &[u8], mut edit: impl FnMut(&str, &mut Value)) -> Vec<u8> {
    members(bytes, |members| {
        for (path, bytes) in members.iter_mut().filter(|(path, _)| {
            path.rsplit_once('.')
                .is_some_and(|(_, extension)| extension == "json")
        }) {
            let mut value = json::from_slice(bytes).unwrap();
            edit(path, &mut value);
            *bytes = json::to_vec(&value).unwrap();
        }
    })
}
/// The `plate-fillet` bundle with its third feature replaced by `kind` and
/// `parameters`.
pub(crate) fn plate_bundle(kind: &str, parameters: &Value) -> Vec<u8> {
    edit(&super::fixture("plate-fillet"), |path, value| {
        if path.ends_with("/features.json") {
            value["features"][2]["featureType"] = json!(kind);
            value["features"][2]["parameters"] = parameters.clone();
        }
    })
}
pub(crate) fn decode(bytes: &[u8]) -> DecodeResult {
    super::codec()
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap()
}
pub(crate) fn wire(result: &DecodeResult) -> Value {
    json::to_value(result.ir()).expect("serialize decoded CADIR")
}

pub(crate) fn validate(result: DecodeResult) {
    let (ir, _report, fidelity) = result.into_parts();
    let validation = cadmpeg_ir::validate_neutral_with_source_fidelity(&ir, &fidelity).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
}
pub(crate) fn parameter<'a>(feature: &'a mut Value, name: &str) -> &'a mut Value {
    feature["parameters"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|p| p["parameterId"] == name)
        .unwrap()
}
pub(crate) fn variable(name: &str, id: &str, kind: &str, expression: &str) -> Value {
    let key = if kind == "ANGLE" {
        "angleValue"
    } else {
        "lengthValue"
    };
    json!({"featureId":id,"featureType":"assignVariable","parameters":[
        {"parameterId":"name","value":name},{"parameterId":"variableType","value":kind},
        {"parameterId":key,"expression":expression}]})
}
pub(crate) fn two_body_step() -> Vec<u8> {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let geometry = json::to_value(&ir.geometry).unwrap();
    let mut other = geometry.clone();
    rename_geometry(&mut other);
    let mut geometry = geometry;
    for (arena, values) in other.as_object().unwrap() {
        geometry[arena]
            .as_array_mut()
            .unwrap()
            .extend(values.as_array().unwrap().iter().cloned());
    }
    ir.geometry = json::from_value(geometry).unwrap();
    let plan = cadmpeg_codec_step::StepCodec::default()
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("step:ap214")))
        .unwrap();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    bytes
}

fn rename_geometry(value: &mut Value) {
    match value {
        Value::String(text) => *text = text.replacen(":cube:", ":second-cube:", 1),
        Value::Array(values) => {
            for value in values {
                rename_geometry(value);
            }
        }
        Value::Object(values) => {
            for value in values.values_mut() {
                rename_geometry(value);
            }
        }
        _ => {}
    }
}
/// The wire form of the design operation of the feature `native`.
pub(crate) fn design_operation(ir: &cadmpeg_ir::CadIr, native: &str) -> Value {
    let id = crate::reader::id("feature", native);
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.id.as_str() == id)
        .unwrap_or_else(|| panic!("{native} has no design feature"));
    json::to_value(&feature.definition.operation).unwrap()
}
/// The family of the `Unresolved` operation `operation`.
pub(crate) fn family(operation: &Value) -> Option<&str> {
    (operation["kind"] == "unresolved")
        .then(|| operation["value"]["family"].as_str())
        .flatten()
}
/// The document a CADIR write of `result` writes, read back, and the write's
/// losses.
pub(crate) fn cadir_round_trip(
    result: &DecodeResult,
) -> (cadmpeg_ir::CadIr, Vec<cadmpeg_ir::report::loss::LossNote>) {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
    let plan = CadirEncoder
        .plan(EncodeInput::new(result.ir(), None))
        .unwrap();
    let losses = plan.report().losses.clone();
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let written = cadmpeg_ir::CadIr::from_json(std::str::from_utf8(&bytes).unwrap()).unwrap();
    (written, losses)
}
/// The `arena.omitted` losses of a write that name `id`.
pub(crate) fn omitted<'l>(
    losses: &'l [cadmpeg_ir::report::loss::LossNote],
    id: &str,
) -> Vec<&'l cadmpeg_ir::report::loss::LossNote> {
    losses
        .iter()
        .filter(|loss| loss.code.local_code() == "arena.omitted" && loss.message.contains(id))
        .collect()
}
