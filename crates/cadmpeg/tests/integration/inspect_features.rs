// SPDX-License-Identifier: Apache-2.0
//! Process tests for `cadmpeg inspect features`.
//!
//! Corpus files exercise readers that scan a native feature listing. Synthetic
//! bytes exercise a missing file, an unrecognized file, a reader with no
//! feature scan, an input cap, and a partial ZIP stop.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::IR_VERSION;
use predicates::prelude::predicate;

use crate::binary_support::cadmpeg;

#[cfg(any(
    feature = "step",
    feature = "sldprt",
    feature = "f3d",
    feature = "inventor"
))]
fn corpus(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus")
        .join(relative)
}

fn write_bytes(name: &str, bytes: &[u8]) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join(name);
    fs::write(&path, bytes).expect("temp file");
    (dir, path)
}

fn run(path: &Path, args: &[&str]) -> Output {
    let mut command = cadmpeg();
    command.args(["inspect", "features"]).arg(path).args(args);
    command.output().expect("run inspect features")
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
struct Listing {
    format: String,
    bytes_read: u64,
    scanned: u64,
    total: Option<u64>,
    complete: String,
    stop: Option<String>,
    rows: Vec<[String; 4]>,
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
fn parse_listing(stdout: &str) -> Listing {
    let mut format = None;
    let mut bytes_read = None;
    let mut scanned = None;
    let mut total = None;
    let mut complete = None;
    let mut stop = None;
    let mut rows = Vec::new();
    let mut header = false;
    for line in stdout.lines() {
        if let Some(value) = line.strip_prefix("format: ") {
            format = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("bytes_read: ") {
            bytes_read = Some(value.parse().expect("bytes_read"));
        } else if let Some(value) = line.strip_prefix("scanned: ") {
            scanned = Some(value.parse().expect("scanned"));
        } else if let Some(value) = line.strip_prefix("total: ") {
            total = Some(value.parse().expect("total"));
        } else if let Some(value) = line.strip_prefix("complete: ") {
            complete = Some(value.to_owned());
        } else if let Some(value) = line.strip_prefix("stop: ") {
            stop = Some(value.to_owned());
        } else if line == "ordinal\tkind\tsuppressed\toperands" {
            header = true;
        } else if header {
            assert!(!line.is_empty(), "blank row after the header");
            let mut columns = line.split('\t');
            let row = [
                columns.next().expect("ordinal").to_owned(),
                columns.next().expect("kind").to_owned(),
                columns.next().expect("suppressed").to_owned(),
                columns.next().expect("operands").to_owned(),
            ];
            assert!(columns.next().is_none(), "extra column in {line}");
            rows.push(row);
        }
    }
    assert!(header, "missing feature table header");
    Listing {
        format: format.expect("format"),
        bytes_read: bytes_read.expect("bytes_read"),
        scanned: scanned.expect("scanned"),
        total,
        complete: complete.expect("complete"),
        stop,
        rows,
    }
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
fn escaped(text: &str) -> String {
    text.replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
fn assert_rows(listing: &Listing) {
    assert_eq!(
        listing.scanned,
        u64::try_from(listing.rows.len()).expect("row count")
    );
    for (index, row) in listing.rows.iter().enumerate() {
        assert_eq!(row[0], index.to_string());
        assert!(!row[1].is_empty());
        assert!(matches!(row[2].as_str(), "yes" | "no" | "unknown"));
        assert_eq!(row[3], "unknown");
    }
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
fn text_listing(path: &Path, args: &[&str]) -> Listing {
    let output = run(path, args);
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("utf-8");
    let listing = parse_listing(&stdout);
    assert_rows(&listing);
    listing
}

#[cfg(any(feature = "sldprt", feature = "f3d", feature = "inventor"))]
fn assert_json_matches(path: &Path, args: &[&str], listing: &Listing) {
    let mut json_args = Vec::from(args);
    json_args.push("--json");
    let output = run(path, &json_args);
    assert_success(&output);
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["ir_version"], IR_VERSION);
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["status"], "ok");
    assert!(value["refusal"].is_null());
    assert_eq!(value["subcommand"], "features");
    assert!(value["generator"]
        .as_str()
        .is_some_and(|generator| generator.starts_with("cadmpeg ")));
    assert_eq!(value["scan"]["format"], listing.format);
    assert_eq!(value["scan"]["bytes_read"], listing.bytes_read);
    let rows = value["scan"]["census"]["rows"].as_array().expect("rows");
    assert_eq!(rows.len(), listing.rows.len());
    assert_eq!(
        value["scan"]["census"]["complete"],
        listing.complete == "yes"
    );
    if listing.complete == "yes" {
        assert_eq!(value["scan"]["census"]["total"], listing.scanned);
        assert_eq!(listing.total, Some(listing.scanned));
        assert!(value["scan"].get("stop_reason").is_none());
        assert_eq!(value["scan"]["readability"]["kind"], "known_yes");
    } else {
        assert!(value["scan"]["census"].get("total").is_none());
        assert!(listing.total.is_none());
    }
    match listing.stop.as_deref() {
        None => assert!(value["scan"].get("stop_reason").is_none()),
        Some(stop) => match stop.split_once(": ") {
            Some((kind, detail)) => {
                assert_eq!(value["scan"]["stop_reason"]["kind"], kind);
                assert_eq!(value["scan"]["stop_reason"]["value"], detail);
            }
            None => {
                assert_eq!(value["scan"]["stop_reason"]["kind"], stop);
                assert!(value["scan"]["stop_reason"].get("value").is_none());
            }
        },
    }
    for (row, expected) in rows.iter().zip(&listing.rows) {
        assert_eq!(
            row["ordinal"].as_u64(),
            Some(expected[0].parse().expect("ordinal"))
        );
        assert_eq!(
            row["kind"].as_str().map(escaped).as_deref(),
            Some(expected[1].as_str())
        );
        assert_eq!(row["suppressed"], expected[2]);
        assert_eq!(row["operands"], "unknown");
    }
}

#[cfg(any(feature = "sldprt", feature = "f3d"))]
fn assert_complete_listing(path: &Path, format: &str) -> Listing {
    let listing = text_listing(path, &[]);
    assert_eq!(listing.format, format);
    assert_eq!(listing.complete, "yes");
    assert_eq!(listing.total, Some(listing.scanned));
    assert!(listing.stop.is_none());
    assert!(listing.scanned >= 1);
    assert_json_matches(path, &[], &listing);
    listing
}

#[test]
fn truncated_zip_prefix_reports_the_partial_stop() {
    let (_dir, path) = write_bytes("source.bin", b"PK\x03\x04");
    let output = run(&path, &["--limits", "service"]);
    assert_success(&output);
    assert_eq!(
        String::from_utf8(output.stdout).expect("utf-8"),
        "\
format: unrecognized
bytes_read: 4
scanned: 0
complete: no
stop: truncated: ZIP end record

ordinal\tkind\tsuppressed\toperands
"
    );

    let output = run(&path, &["--json"]);
    assert_success(&output);
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("json");
    assert_eq!(value["ir_version"], IR_VERSION);
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["status"], "ok");
    assert!(value["refusal"].is_null());
    assert_eq!(value["subcommand"], "features");
    assert!(value["scan"].get("format").is_none());
    assert!(value["scan"].get("census").is_none());
    assert_eq!(value["scan"]["bytes_read"], 4);
    assert_eq!(value["scan"]["stop_reason"]["kind"], "truncated");
    assert_eq!(value["scan"]["stop_reason"]["value"], "ZIP end record");
    assert_eq!(
        value["scan"]["declared_sizes"].as_array().map(Vec::len),
        Some(0)
    );
}

#[test]
fn input_cap_refuses_one_byte_past_the_limit() {
    let (_dir, path) = write_bytes("source.bin", b"abcd");
    cadmpeg()
        .args([
            "inspect",
            "features",
            path.to_str().expect("path"),
            "--max-input-bytes",
            "3",
        ])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains("resource limit on InputBytes"));
}

#[test]
fn input_cap_json_emits_versioned_refusal_report() {
    let (_dir, path) = write_bytes("source.bin", b"abcd");
    let output = run(&path, &["--json", "--max-input-bytes", "3"]);
    assert_eq!(output.status.code(), Some(2));
    let value: serde_json::Value = json::from_slice(&output.stdout).expect("refusal json");
    assert_eq!(value["ir_version"], IR_VERSION);
    assert_eq!(value["command"], "inspect");
    assert_eq!(value["status"], "refused");
    assert_eq!(value["subcommand"], "features");
    assert_eq!(value["refusal"]["code"], "resource_limit");
    assert_eq!(
        value["refusal"]["resource"],
        cadmpeg_core::json!({
            "dimension": "input_bytes",
            "reason": "budget_exceeded",
            "limit": 3,
            "used": 3,
            "requested": 1,
            "operation": "complete input",
        })
    );
}

#[test]
fn inspect_bytes_does_not_expose_features() {
    let output = cadmpeg()
        .args(["inspect", "bytes", "--help"])
        .output()
        .expect("run inspect bytes --help");
    assert_success(&output);
    let stdout = String::from_utf8(output.stdout).expect("utf-8");
    assert!(
        !stdout.contains("features"),
        "format-aware features tool leaked into `inspect bytes`: {stdout}"
    );
}

#[test]
fn missing_file_exits_2() {
    let dir = tempfile::tempdir().expect("temp directory");
    let path = dir.path().join("absent");
    cadmpeg()
        .args(["inspect", "features", path.to_str().expect("path")])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(format!(
            "opening {}",
            path.display()
        )));
}

#[test]
fn unrecognized_bytes_have_no_feature_scan() {
    let (_dir, path) = write_bytes("source.bin", b"unrecognized source");
    cadmpeg()
        .args(["inspect", "features", path.to_str().expect("path")])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(
            "the file format was not recognized, so there is no bounded feature scan",
        ));
}

#[test]
fn cadir_object_has_no_feature_scan() {
    let (_dir, path) = write_bytes("source.json", b"{}");
    cadmpeg()
        .args(["inspect", "features", path.to_str().expect("path")])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(
            "cadir has no bounded feature scan: reader has no design scan",
        ));
}

#[cfg(feature = "step")]
#[test]
fn step_file_has_no_feature_scan() {
    let path = corpus("alibre/box.stp");
    cadmpeg()
        .args(["inspect", "features", path.to_str().expect("path")])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(
            "step has no bounded feature scan: reader has no design scan",
        ));
}

#[cfg(feature = "step")]
#[test]
fn forced_step_on_unrecognized_bytes_names_step() {
    let (_dir, path) = write_bytes("source.bin", b"unrecognized source");
    cadmpeg()
        .args([
            "inspect",
            "features",
            path.to_str().expect("path"),
            "--from",
            "step",
        ])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(
            "step has no bounded feature scan: reader has no design scan",
        ));
}

#[cfg(feature = "sldprt")]
#[test]
fn sldprt_corpus_lists_features_as_text_and_json() {
    let path = corpus("sldprt/cut_blind_default.SLDPRT");
    let listing = assert_complete_listing(&path, "sldprt");
    let forced = text_listing(&path, &["--input-format", "sldprt"]);
    assert_eq!(forced.format, listing.format);
    assert_eq!(forced.rows, listing.rows);
    assert_eq!(forced.complete, "yes");
    let service = text_listing(&path, &["--limits", "service"]);
    assert_eq!(service.rows, listing.rows);
    assert_eq!(service.complete, "yes");
}

#[cfg(all(feature = "sldprt", feature = "step"))]
#[test]
fn forced_step_on_an_sldprt_file_names_step() {
    let path = corpus("sldprt/cut_blind_default.SLDPRT");
    cadmpeg()
        .args([
            "inspect",
            "features",
            path.to_str().expect("path"),
            "--from",
            "step",
        ])
        .assert()
        .code(2)
        .stdout("")
        .stderr(predicate::str::contains(
            "step has no bounded feature scan: reader has no design scan",
        ));
}

#[cfg(feature = "f3d")]
#[test]
fn f3d_corpus_lists_features_as_text_and_json() {
    let path = corpus("f3d/cylinder_primitive_prefixed_489.f3d");
    assert_complete_listing(&path, "f3d");
}

#[cfg(feature = "inventor")]
#[test]
fn inventor_corpus_keeps_the_partial_census() {
    let path = corpus("nist-pmi/inventor/INV_nist_ctc_01_asme1_2021.ipt");
    let listing = text_listing(&path, &[]);
    assert_eq!(listing.format, "inventor");
    assert_eq!(listing.complete, "no");
    assert_eq!(
        listing.stop.as_deref(),
        Some("malformed: Inventor bulk trailer")
    );
    assert!(listing.scanned >= 1);
    assert_json_matches(&path, &[], &listing);
}
