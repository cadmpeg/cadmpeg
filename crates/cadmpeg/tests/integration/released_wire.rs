// SPDX-License-Identifier: Apache-2.0
//! Documents that release 0.7.19 wrote in CADIR version 11 (§3.6).

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::binary_support::{cadmpeg, read_json};
use crate::support::corpus;

fn released(dir: &Path) -> PathBuf {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/released_wire_11");
    let document = dir.join("PartRev.cadir.json");
    let sidecar = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    for path in [&document, &sidecar] {
        fs::copy(fixtures.join(path.file_name().unwrap()), path).unwrap();
    }
    document
}

fn run(command: &str, input: &Path, output: &Path) -> serde_json::Value {
    let report = output.with_extension("report.json");
    cadmpeg()
        .arg(command)
        .arg(input)
        .arg("-o")
        .arg(output)
        .arg("--report")
        .arg(&report)
        .assert()
        .success();
    read_json(report)
}

#[test]
fn a_released_document_is_read_without_a_loss_and_written_unchanged() {
    let dir = tempdir().unwrap();
    let document = released(dir.path());
    let written = dir.path().join("written.cadir.json");
    let report = run("dump", &document, &written);
    assert!(report["read_report"].is_null(), "{}", report["read_report"]);
    assert_eq!(
        fs::read(&written).unwrap(),
        fs::read(&document).unwrap(),
        "the canonical form of a released document changed inside version 11"
    );
}

/// The release kept no archive framing, so its document is patched as a
/// document of this build without that record is.
#[test]
fn a_released_document_is_unedited_for_a_native_write() {
    let dir = tempdir().unwrap();
    let from_release = dir.path().join("released.FCStd");
    let report = run("convert", &released(dir.path()), &from_release);
    assert_eq!(report["export"]["write_path"]["kind"], "patched");
    assert_eq!(report["export"]["losses"].as_array(), Some(&Vec::new()));

    let document = dir.path().join("current.cadir.json");
    run(
        "dump",
        &corpus("freecad_fcstd/fixtures/PartRev.FCStd"),
        &document,
    );
    let sidecar = cadmpeg_ir::decode_sidecar_path(&document).unwrap();
    let mut decode = read_json(sidecar.clone());
    decode["fidelity"]["retained_records"]
        .as_object_mut()
        .unwrap()
        .remove("fcstd:file:archive-framing#0")
        .expect("a decode keeps the archive framing");
    fs::write(&sidecar, serde_json::to_vec(&decode).unwrap()).unwrap();
    let from_source = dir.path().join("source.FCStd");
    run("convert", &document, &from_source);
    assert_eq!(
        fs::read(from_release).unwrap(),
        fs::read(from_source).unwrap()
    );
}

/// A query names an arena that the document omits because it is empty.
#[test]
fn a_query_reads_an_omitted_arena_as_empty() {
    let dir = tempdir().unwrap();
    let document = released(dir.path());
    let source = corpus("freecad_fcstd/fixtures/PartRev.FCStd");
    let counts = |file: &Path| {
        let output = cadmpeg()
            .args(["query", "counts"])
            .arg(file)
            .assert()
            .success();
        String::from_utf8(output.get_output().stdout.clone()).unwrap()
    };
    let counted = counts(&document);
    assert!(counted.contains("design\twelds\t0\n"), "{counted}");
    assert!(counted.contains("model\tsaved_views\t0\n"), "{counted}");
    assert_eq!(counted, counts(&source));

    for arena in ["design.welds", "saved_views"] {
        for file in [&document, &source] {
            cadmpeg()
                .args(["query", "item"])
                .arg(file)
                .arg(arena)
                .assert()
                .success()
                .stdout("")
                .stderr("(no matching records)\n");
        }
        cadmpeg()
            .args(["query", "schema", "file"])
            .arg(&document)
            .arg(arena)
            .assert()
            .success();
    }
}
