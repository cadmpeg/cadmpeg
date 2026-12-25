// SPDX-License-Identifier: Apache-2.0
//! One sketch and one length-driven pad, without a source document or evaluated geometry.

use std::env;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_core::serde_erase::json::from_slice;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Operand, PlanarCurve, SketchRelation};
use cadmpeg_ir::units::UnitVector2;
use cadmpeg_test_support::design;
use serde_json::Value;
use zip::ZipArchive;

use crate::binary_support::{cadmpeg, report_on_stdout, run_in};
use crate::f3d_freecad::{pad, verify_pad};
use crate::support::fixture;

fn source_less() -> cadmpeg_ir::CadIr {
    let mut ir = pad();
    ir.geometry = cadmpeg_ir::document::Topology::default();
    ir.model.product_definitions[0].bodies.clear();
    ir.design.scopes[0].current.clear();
    ir.finalize();
    assert!(ir.source.is_none());
    ir
}

fn convert(dir: &Path, input: &str, output: &str) -> PathBuf {
    let result = run_in(dir, &["convert", input, "-o", output, "--report", "-"]).success();
    let report = report_on_stdout(&result);
    let findings = report["check_report"]["findings"].as_array().unwrap();
    assert!(
        findings.iter().all(|f| f["severity"] != "error"),
        "{findings:?}"
    );
    let losses = report["export"]["losses"].as_array().unwrap();
    let has_loss = |code: &str| {
        losses
            .iter()
            .any(|loss| loss["code"]["value"]["code"] == code)
    };
    assert!(!has_loss("parameter.flattened"), "{losses:?}");
    if input.ends_with(".FCStd") {
        assert!(has_loss("writer.spreadsheet-layout-omitted"), "{losses:?}");
    }
    dir.join(output)
}

#[test]
fn cadir_to_freecad() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &source_less());
    verify_pad(&convert(dir.path(), "pad.cadir.json", "pad.FCStd"));
}

#[test]
fn cadir_to_solidcraft() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &source_less());
    verify_solidcraft(&convert(dir.path(), "pad.cadir.json", "pad.sc"), "Depth");
}

#[test]
fn solidcraft_to_freecad() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &source_less());
    convert(dir.path(), "pad.cadir.json", "pad.sc");
    verify_pad(&convert(dir.path(), "pad.sc", "converted.FCStd"));
}

/// Two infinite lines that one point holds together leave the pad as it is.
#[test]
fn solidcraft_infinite_lines_to_freecad() {
    let mut ir = source_less();
    let sketch = design::sketch_id("Sketch");
    let mut helper = |key: &str, curve: PlanarCurve| {
        let mut entity = design::entity(&sketch, key, curve);
        entity.construction = Some(true);
        ir.design.sketch_entities.push(entity);
    };
    helper("joint", PlanarCurve::Point(design::point(3.0, 4.0)));
    for (key, direction) in [("slanted", [0.6, 0.8]), ("level", [1.0, 0.0])] {
        let line = PlanarCurve::InfiniteLine {
            through: design::point(3.0, 4.0),
            direction: UnitVector2::new(direction).unwrap(),
        };
        helper(key, line);
    }
    for key in ["slanted", "level"] {
        let relation = SketchRelation::Coincident {
            a: Operand::Entity(design::entity_id("joint")),
            b: Operand::Entity(design::entity_id(key)),
        };
        design::push_constraint(&mut ir, "Sketch", &format!("on-{key}"), relation);
    }
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &ir);
    convert(dir.path(), "pad.cadir.json", "pad.sc");
    let written = convert(dir.path(), "pad.sc", "converted.FCStd");
    verify_pad(&written);
    let decoded = cadmpeg_codec_freecad::FcstdCodec
        .decode(
            &mut Cursor::new(fs::read(written).unwrap()),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap();
    let lines = decoded.ir().design.sketch_entities.iter().filter(|entity| {
        entity.construction == Some(true)
            && matches!(
                entity.definition,
                EntityDefinition::Free(PlanarCurve::Line { .. })
            )
    });
    assert_eq!(lines.count(), 2);
}

#[test]
fn freecad_to_solidcraft() {
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &source_less());
    convert(dir.path(), "pad.cadir.json", "pad.FCStd");
    verify_solidcraft(&convert(dir.path(), "pad.FCStd", "converted.sc"), "p_1");
}

/// The writer has no form for a suppressed feature, and the design has no body,
/// so the document is empty and the report says why.
#[test]
fn freecad_leaves_out_a_suppressed_pad() {
    let mut ir = source_less();
    design::feature(&mut ir, "Pad").suppressed = Some(Dimension::Literal(true));
    let dir = tempfile::tempdir().unwrap();
    fixture(dir.path(), "pad.cadir.json", &ir);
    let result = run_in(
        dir.path(),
        &[
            "convert",
            "pad.cadir.json",
            "-o",
            "pad.FCStd",
            "--report",
            "-",
        ],
    )
    .success();
    let report = report_on_stdout(&result);
    let losses = report["export"]["losses"].as_array().unwrap();
    let message = |code: &str| {
        losses
            .iter()
            .find(|loss| loss["code"]["value"]["code"] == code)
            .and_then(|loss| loss["message"].as_str())
            .unwrap_or_else(|| panic!("{code}: {losses:?}"))
    };
    message("output.empty");
    let history = message("writer.history-omitted");
    assert!(
        history.contains("Pad") && history.contains("suppressed"),
        "{history}"
    );
    assert!(dir.path().join("pad.FCStd").exists());
}

fn solidcraft_cli() -> Option<PathBuf> {
    if let Some(explicit) = env::var_os("SOLIDCRAFT_CLI") {
        let path = PathBuf::from(explicit);
        assert!(path.is_file(), "SOLIDCRAFT_CLI not found: {path:?}");
        return Some(path);
    }
    env::split_paths(&env::var_os("PATH").unwrap_or_default())
        .chain(env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/bin")))
        .map(|dir| dir.join("solidcraft-cli"))
        .find(|path| path.is_file())
}

fn assert_solidcraft_binding(path: &Path, driver: &str, expected: &str) {
    let mut archive = ZipArchive::new(fs::File::open(path).unwrap()).unwrap();
    for index in 0..archive.len() {
        assert!(!archive
            .by_index(index)
            .unwrap()
            .name()
            .unwrap()
            .starts_with("cache/"));
    }
    let mut bytes = Vec::new();
    archive
        .by_name("document.json")
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    let document: Value = from_slice(&bytes).unwrap();
    let features = document["features"].as_array().unwrap();
    assert_eq!(features.len(), 2, "{document}");
    assert_eq!(features[0]["type"], "sketch");
    assert_eq!(features[0]["sketch"]["curves"].as_array().unwrap().len(), 4);
    assert_eq!(features[1]["type"], "extrude");
    assert_eq!(features[1]["sketch"], features[0]["id"]);
    assert_eq!(features[1]["operation"], "new_body");
    let params = document["params"].as_array().unwrap();
    let expression = |name: &str| {
        params
            .iter()
            .find(|p| p["name"] == name)
            .unwrap_or_else(|| panic!("missing {name}: {document}"))["expr"]
            .as_str()
            .unwrap()
    };
    let distance = features[1]["extent"]["distance"].as_str().unwrap();
    if distance != driver {
        assert_eq!(expression(distance), driver);
    }
    assert_eq!(expression(driver), expected);
}

fn verify_solidcraft(path: &Path, driver: &str) {
    assert_solidcraft_binding(path, driver, "10 mm");
    let edited = path.with_extension("edited.sc");
    cadmpeg()
        .arg("edit")
        .arg(path)
        .args(["--set", &format!("{driver}=20mm"), "-o"])
        .arg(&edited)
        .assert()
        .success();
    assert_solidcraft_binding(&edited, driver, "20 mm");

    let Some(cli) = solidcraft_cli() else {
        eprintln!("SolidCraft unavailable; checked only the cache-free documents and CLI edit");
        return;
    };
    evaluate(&cli, path, 10.0, None);
    evaluate(&cli, &edited, 20.0, None);
    let saved = path.with_extension("saved.sc");
    evaluate(&cli, path, 20.0, Some((driver, &saved)));
    let mut archive = ZipArchive::new(fs::File::open(saved).unwrap()).unwrap();
    let cold = path.with_extension("cold.sc");
    let mut writer = zip::ZipWriter::new(fs::File::create(&cold).unwrap());
    for index in 0..archive.len() {
        let member = archive.by_index_raw(index).unwrap();
        if !member.name().unwrap().starts_with("cache/") {
            writer.raw_copy_file(member).unwrap();
        }
    }
    writer.finish().unwrap();
    evaluate(&cli, &cold, 20.0, None);
}

fn evaluate(cli: &Path, path: &Path, depth: f64, edit: Option<(&str, &Path)>) {
    let report = path.with_extension(format!("{depth}.json"));
    let mut command = assert_cmd::Command::new(cli);
    if let Some((driver, saved)) = edit {
        command
            .arg("run")
            .arg(path)
            .args(["--param", &format!("{driver}={depth} mm"), "--save"])
            .arg(saved);
    } else {
        command.arg("eval").arg(path);
    }
    command
        .args(["--quiet", "--json-out"])
        .arg(&report)
        .assert()
        .success();
    let result: Value = from_slice(&fs::read(report).unwrap()).unwrap();
    if edit.is_none() {
        let timeline = result["timeline"].as_array().unwrap();
        assert_eq!(timeline.len(), 2);
        for step in timeline {
            assert!(
                step["error"].is_null()
                    && step["rolled_back"] == false
                    && step["suppressed"] == false,
                "{step}"
            );
        }
    }
    let [body] = result["bodies"].as_array().unwrap().as_slice() else {
        panic!("expected one solid: {result}");
    };
    let close = |actual: &Value, expected: f64| {
        assert!(
            (actual.as_f64().unwrap() - expected).abs() < 1e-6,
            "{actual} != {expected}"
        );
    };
    close(&body["volume_mm3"], 100.0 * depth);
    for (axis, limit) in [10.0, 10.0, depth].into_iter().enumerate() {
        close(&body["bbox"]["min"][axis], 0.0);
        close(&body["bbox"]["max"][axis], limit);
    }
}
