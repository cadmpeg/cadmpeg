// SPDX-License-Identifier: Apache-2.0
//! Code-built `SolidCraft` designs for the unit, integration, and golden tests.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::process::Command;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::json;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_test_support::zip_fixture::{archive, RawEntry};
use cadmpeg_test_support::EditableDecodeResult;
use serde_json::Value;

pub(crate) fn encoder() -> crate::SolidcraftEncoder {
    crate::SolidcraftEncoder::with_step_exporter(crate::writer::import::test_step_exporter)
}

/// The STEP text of the import fixtures.
pub(crate) const STEP_TEXT: &[u8] =
    b"ISO-10303-21;\nHEADER;\nENDSEC;\nDATA;\nENDSEC;\nEND-ISO-10303-21;\n";

/// `losses` without the notes that the writer joins curve ends of a sketch.
///
/// The curves of a code-built sketch meet by position only.
pub(crate) fn without_assumed_joints(mut losses: Vec<LossNote>) -> Vec<LossNote> {
    losses.retain(|loss| loss.code.local_code() != "writer.sketch-joint-assumed");
    losses
}

/// The blob member name of `bytes` with `extension`.
pub(crate) fn blob_name(bytes: &[u8], extension: &str) -> String {
    format!("blobs/{}.{extension}", cadmpeg_ir::hash::sha256_hex(bytes))
}

/// A design document of `format` with one parameter and a box feature.
pub(crate) fn box_document(format: &str) -> Value {
    json!({
        "format": format,
        "name": "Block",
        "units": "mm",
        "params": [{"name": "w", "expr": "20 mm", "unit": "mm", "model": false}],
        "features": [{
            "id": 1,
            "name": "Box1",
            "suppressed": false,
            "type": "box",
            "corner": [0.0, 0.0, 0.0],
            "length": "w",
            "width": "10 mm",
            "height": "5 mm",
            "operation": "new_body"
        }],
        "appearances": {"bodies": {}}
    })
}

/// A design document with one STEP import whose blob is `step_blob`.
pub(crate) fn import_document(step_blob: &str) -> Value {
    json!({
        "format": "solidcraft/57",
        "name": "Imported",
        "units": "mm",
        "params": [],
        "features": [{
            "id": 1,
            "name": "Import1",
            "suppressed": false,
            "type": "import",
            "file": "part.step",
            "step": "",
            "step_blob": step_blob
        }]
    })
}

/// The editable document that a design-depth decode of `document` gives.
pub(crate) fn design_ir(document: &Value) -> CadIr {
    let options = DecodeOptions {
        demand: DecodeDepth::Design.into(),
        ..DecodeOptions::default()
    };
    let decoded = crate::SolidcraftCodec
        .decode(
            &mut Cursor::new(serde_json::to_vec(document).unwrap()),
            &options,
        )
        .unwrap();
    EditableDecodeResult::from(decoded).ir().clone()
}

/// The `solidcraft-cli` that `SOLIDCRAFT_CLI` names, or else the installed one.
pub(crate) fn solidcraft_cli() -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("SOLIDCRAFT_CLI") {
        let path = PathBuf::from(explicit);
        assert!(
            path.is_file(),
            "SOLIDCRAFT_CLI not found: {}",
            path.display()
        );
        return Some(path);
    }
    std::env::var_os("HOME")
        .map(|home| PathBuf::from(home).join(".local/bin/solidcraft-cli"))
        .filter(|path| path.is_file())
}

/// Runs `cli eval` on `design` and returns the JSON report and the standard error.
#[track_caller]
pub(crate) fn run_eval(cli: &Path, name: &str, design: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let path = std::env::temp_dir().join(format!("solidcraft-{name}-{}.sc", std::process::id()));
    let report =
        std::env::temp_dir().join(format!("solidcraft-{name}-{}.json", std::process::id()));
    std::fs::write(&path, design).unwrap();
    let output = Command::new(cli)
        .args([
            "eval",
            &path.to_string_lossy(),
            "--json-out",
            &report.to_string_lossy(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{name} eval failed {}\n{}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    (std::fs::read(&report).unwrap(), output.stderr)
}

/// A version 1 container with `document` and the extra members.
pub(crate) fn container(document: &Value, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let document = serde_json::to_vec(document).unwrap();
    let mut entries: Vec<RawEntry> = extra
        .iter()
        .map(|(name, bytes)| RawEntry::stored(name, bytes))
        .collect();
    entries.push(RawEntry::stored("document.json", &document));
    entries.push(RawEntry::stored(
        "container.json",
        br#"{"format":"solidcraft-container/1"}"#,
    ));
    archive(&entries)
}

/// A container whose import blob is present and matches its name.
pub(crate) fn import_container() -> Vec<u8> {
    let name = blob_name(STEP_TEXT, "step");
    container(&import_document(&name), &[(&name, STEP_TEXT)])
}

/// The cached v57 design fixture: a block with a hole and a round, saved
/// with its model cache.
pub(crate) const CACHED_DESIGN: &[u8] =
    include_bytes!("../tests/golden/fixtures/design-container-v57-cached.sc");

/// The result of `body` with a context of the default limits.
pub(crate) fn with_context<T>(body: impl FnOnce(&DecodeContext<'_>) -> T) -> T {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
    body(&ctx)
}

/// The expanded members of a container, in name order.
pub(crate) fn members(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    let arena = DecodeArena::new();
    let (ctx, root) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).unwrap();
    let package = crate::package::Package::open(&ctx, root).unwrap();
    package
        .roles()
        .keys()
        .map(|name| {
            let view = package.member(&ctx, name).unwrap();
            (name.clone(), view.window().to_vec())
        })
        .collect()
}

/// The cached design with the members `replace` substituted.
pub(crate) fn cached_design_with(replace: &[(&str, &[u8])]) -> Vec<u8> {
    let members = members(CACHED_DESIGN);
    let entries: Vec<RawEntry> = members
        .iter()
        .map(|(name, bytes)| {
            let bytes = replace
                .iter()
                .find(|(replaced, _)| replaced == name)
                .map_or(bytes.as_slice(), |(_, bytes)| *bytes);
            RawEntry::stored(name, bytes)
        })
        .collect();
    archive(&entries)
}

/// The cached design with `edit` applied to its document, the cache
/// manifest keyed to the edited document.
pub(crate) fn cached_design_editing(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let members = members(CACHED_DESIGN);
    let member = |name: &str| {
        members
            .iter()
            .find(|(member, _)| member == name)
            .map(|(_, bytes)| bytes.clone())
            .unwrap()
    };
    let mut document: Value =
        cadmpeg_core::serde_erase::json::from_slice(&member("document.json")).unwrap();
    edit(&mut document);
    let document = serde_json::to_vec(&document).unwrap();
    let mut manifest: Value =
        cadmpeg_core::serde_erase::json::from_slice(&member("cache/model.json")).unwrap();
    manifest["document"] = Value::String(cadmpeg_ir::hash::sha256_hex(&document));
    let manifest = serde_json::to_vec(&manifest).unwrap();
    cached_design_with(&[
        ("document.json", &document),
        ("cache/model.json", &manifest),
    ])
}

/// `document` with the parameter `name` stating `expr`.
pub(crate) fn with_expr(document: &Value, name: &str, expr: &str) -> Value {
    let mut document = document.clone();
    let parameter = document["params"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|parameter| parameter["name"] == name)
        .unwrap();
    parameter["expr"] = json!(expr);
    document
}
