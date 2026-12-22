// SPDX-License-Identifier: Apache-2.0
//! `cadmpeg query fidelity` integration tests.

use cadmpeg_core::serde_erase::json;
use std::fs;

use predicates::prelude::{predicate, PredicateBooleanExt};
use tempfile::tempdir;

use crate::binary_support::cadmpeg;
use crate::query_support::write;

const CADIR_DOC: &str = r#"{
  "ir_version": "12",
  "geometry": {"faces": [{"id": "f1"}, {"id": "f2"}], "edges": []},
  "design": {"features": []},
  "native": {"fcstd": {"objects": [1, 2, 3]}}
}"#;

const FIDELITY_SIDECAR: &str = r#"{
  "ir_version": "12",
  "ir_sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
  "report": {"identity": {"kind": "unclassified", "format": "f3d"},
             "transfer": {"kind": "design", "geometry_transferred": true},
             "coverage": {}, "losses": [], "notes": [],
             "transfer_ledger": {"entries": []}},
  "fidelity": {
    "decode_digest": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    "file_digests": {},
    "content_digest": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
    "codec_digests": {"sldprt_native_history_sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"},
    "unrepresented": ["model", "design"],
    "annotations": {"provenance": {"a:b:c#1": {"stream": "Contents/Config-0", "offset": 0}},
                    "exactness": {}},
    "retained_records": {
      "f3d:source:record#r1": {"stream": "Contents/Config-0", "offset": 0,
             "bytes": {"kind": "inline", "data": "QUJDRA=="}, "untyped": []},
      "f3d:source:record#r2": {"stream": "Contents/Config-0", "offset": 4,
             "bytes": {"kind": "inline", "data": "RUY="}, "untyped": ["model"]},
      "f3d:source:record#r3": {"stream": "Other", "offset": 0,
             "bytes": {"kind": "digest", "byte_len": 3, "sha256": "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"},
             "untyped": ["model", "design"]}
    }
  }
}"#;

#[test]
fn fidelity_lists_retained_records_with_annotation_counts() {
    let dir = tempdir().unwrap();
    let sidecar = write(dir.path(), "m.fidelity.json", FIDELITY_SIDECAR);
    cadmpeg()
        .args(["query", "fidelity", sidecar.to_str().unwrap()])
        .assert()
        .success()
        .stdout(
            "stream\toffset\tbytes\tdata\tuntyped\tid\n\
             Contents/Config-0\t0\t4\tyes\t-\tf3d:source:record#r1\n\
             Contents/Config-0\t4\t2\tyes\tmodel\tf3d:source:record#r2\n\
             Other\t0\t3\tno\tmodel,design\tf3d:source:record#r3\n",
        )
        .stderr(
            predicate::str::contains(
                "annotations: 1 streams, 1 provenance entries, 0 exactness notes",
            )
            .and(predicate::str::contains(
                "decoded file sha256 \
                 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855; \
                 0 component file digest(s); unrepresented: model,design",
            )),
        );
}

#[test]
fn fidelity_extracts_a_contiguous_stream_byte_exactly() {
    let dir = tempdir().unwrap();
    let sidecar = write(dir.path(), "m.fidelity.json", FIDELITY_SIDECAR);
    let out = dir.path().join("out.bin");

    cadmpeg()
        .args([
            "query",
            "fidelity",
            sidecar.to_str().unwrap(),
            "--stream",
            "Contents/Config-0",
            "-o",
            out.to_str().unwrap(),
        ])
        .assert()
        .success()
        .stderr(predicate::str::contains("wrote 6 bytes from 2 record(s)"));
    assert_eq!(fs::read(&out).unwrap(), b"ABCDEF");

    let stdout = cadmpeg()
        .args([
            "query",
            "fidelity",
            sidecar.to_str().unwrap(),
            "--stream",
            "Contents/Config-0",
            "--binary-stdout",
        ])
        .output()
        .unwrap();
    assert!(stdout.status.success());
    assert_eq!(stdout.stdout, b"ABCDEF");
}

#[test]
fn fidelity_extracts_source_when_the_report_is_unread() {
    let dir = tempdir().unwrap();
    for report_change in [
        cadmpeg_core::json!({"losses": [{"code": {"kind": "future_loss"}, "severity": "warning", "message": "future"}]}),
        cadmpeg_core::json!({"coverage": "future coverage"}),
    ] {
        let mut sidecar: serde_json::Value = json::from_slice(FIDELITY_SIDECAR.as_bytes()).unwrap();
        for (key, value) in report_change.as_object().unwrap() {
            sidecar["report"][key] = value.clone();
        }
        sidecar["future"] = cadmpeg_core::json!(true);
        let path = write(dir.path(), "unread.fidelity.json", &sidecar.to_string());
        let output = cadmpeg()
            .args([
                "query",
                "fidelity",
                path.to_str().unwrap(),
                "--stream",
                "Contents/Config-0",
                "--binary-stdout",
            ])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(output.stdout, b"ABCDEF");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains("decode sidecar report is unread"),
            "{stderr}"
        );
        assert!(
            stderr.contains("decode sidecar member `future` is ignored"),
            "{stderr}"
        );
        for view in ["losses", "coverage"] {
            let result = cadmpeg()
                .args(["query", view, path.to_str().unwrap()])
                .output()
                .unwrap();
            assert!(!result.status.success());
            assert!(
                String::from_utf8_lossy(&result.stderr).contains("decode sidecar report is unread")
            );
        }
    }
}

#[test]
fn fidelity_refuses_to_overwrite_without_force() {
    let dir = tempdir().unwrap();
    let sidecar = write(dir.path(), "m.fidelity.json", FIDELITY_SIDECAR);
    let out = dir.path().join("existing.bin");
    fs::write(&out, b"precious").unwrap();

    cadmpeg()
        .args([
            "query",
            "fidelity",
            sidecar.to_str().unwrap(),
            "--stream",
            "Contents/Config-0",
            "-o",
            out.to_str().unwrap(),
        ])
        .assert()
        .code(2)
        .stderr(predicate::str::contains(
            "exists; pass --force to overwrite",
        ));
    assert_eq!(fs::read(&out).unwrap(), b"precious");

    cadmpeg()
        .args([
            "query",
            "fidelity",
            sidecar.to_str().unwrap(),
            "--stream",
            "Contents/Config-0",
            "-o",
            out.to_str().unwrap(),
            "--force",
        ])
        .assert()
        .success();
    assert_eq!(fs::read(&out).unwrap(), b"ABCDEF");
}

#[test]
fn fidelity_extraction_teaches_on_every_failure_shape() {
    let dir = tempdir().unwrap();
    let sidecar = write(dir.path(), "m.fidelity.json", FIDELITY_SIDECAR);
    let path = sidecar.to_str().unwrap();

    // No -o and no --binary-stdout: the house binary-stdout guard.
    let guard = cadmpeg()
        .args(["query", "fidelity", path, "--stream", "Contents/Config-0"])
        .output()
        .unwrap();
    assert_eq!(guard.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&guard.stderr).contains("--binary-stdout"));

    // Unknown stream lists the real ones.
    let miss = cadmpeg()
        .args([
            "query",
            "fidelity",
            path,
            "--stream",
            "Nope",
            "--binary-stdout",
        ])
        .output()
        .unwrap();
    assert_eq!(miss.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&miss.stderr);
    assert!(stderr.contains("Contents/Config-0"), "{stderr}");

    // Extent-only retention is a named refusal, not a silent empty file.
    let nodata = cadmpeg()
        .args([
            "query",
            "fidelity",
            path,
            "--stream",
            "Other",
            "--binary-stdout",
        ])
        .output()
        .unwrap();
    assert_eq!(nodata.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&nodata.stderr).contains("without bytes"));

    // A gap between extents refuses the concat instead of splicing bytes.
    let gapped = FIDELITY_SIDECAR.replace("\"offset\": 4", "\"offset\": 8");
    let gap_file = write(dir.path(), "gap.fidelity.json", &gapped);
    let gap = cadmpeg()
        .args([
            "query",
            "fidelity",
            gap_file.to_str().unwrap(),
            "--stream",
            "Contents/Config-0",
            "--binary-stdout",
        ])
        .output()
        .unwrap();
    assert_eq!(gap.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&gap.stderr).contains("not contiguous"));
}

#[test]
fn fidelity_rejects_non_sidecar_kinds_and_wraps_json() {
    let dir = tempdir().unwrap();
    let doc = write(dir.path(), "doc.cadir.json", CADIR_DOC);
    let cadir = cadmpeg()
        .args(["query", "fidelity", doc.to_str().unwrap()])
        .output()
        .unwrap();
    assert_eq!(cadir.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&cadir.stderr).contains(".fidelity.json"));

    let sidecar = write(dir.path(), "m.fidelity.json", FIDELITY_SIDECAR);
    let json = cadmpeg()
        .args(["query", "fidelity", "--json", sidecar.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(json.status.success());
    let value: serde_json::Value = json::from_slice(&json.stdout).unwrap();
    assert_eq!(value["command"], "query");
    assert_eq!(value["payload"]["annotations"]["provenance"], 1);
    assert_eq!(
        value["payload"]["retained_records"][2]["data_retained"],
        false
    );
    assert_eq!(
        value["payload"]["decode_digest"],
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(value["payload"]["file_digests"], cadmpeg_core::json!({}));
    assert_eq!(
        value["payload"]["content_digest"],
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(
        value["payload"]["codec_digests"],
        cadmpeg_core::json!({
            "sldprt_native_history_sha256":
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        })
    );
    assert_eq!(
        value["payload"]["unrepresented"],
        cadmpeg_core::json!(["model", "design"])
    );
    assert_eq!(
        value["payload"]["retained_records"][1]["untyped"],
        cadmpeg_core::json!(["model"])
    );
}
