// SPDX-License-Identifier: Apache-2.0
//! Every committed Alibre file decodes to a model that validates.

use super::assembly::decode_with;
use std::path::{Path, PathBuf};

use cadmpeg_core::decode::{Companion, CompanionError, Companions};
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::report::Severity;
use cadmpeg_test_support::EditableDecodeResult;

const EXTENSIONS: [&str; 3] = ["AD_PRT", "AD_ASM", "AD_SMP"];

#[derive(Debug)]
struct Beside(PathBuf);

impl Companions for Beside {
    fn open(
        &self,
        _anchor: Option<&str>,
        path: &str,
        _max: u64,
    ) -> Result<Companion, CompanionError> {
        let file = self.0.join(path);
        let bytes = std::fs::read(&file)?;
        Ok(Companion {
            id: path.to_owned(),
            bytes,
        })
    }
}

pub(super) fn corpus_files(directory: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = std::fs::read_dir(directory)
        .expect("the corpus directory")
        .map(|entry| entry.expect("a corpus entry").path())
        .filter(|path| {
            path.extension()
                .and_then(|extension| extension.to_str())
                .is_some_and(|extension| EXTENSIONS.contains(&extension))
        })
        .collect();
    files.sort();
    files
}

pub(super) fn decode_beside(bytes: &[u8], directory: &Path) -> DecodeResult {
    decode_with(bytes, &Beside(directory.to_owned()))
}

#[test]
fn every_corpus_file_validates_without_errors() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let files = corpus_files(&directory);
    assert!(!files.is_empty());
    let mut failures = Vec::new();
    for path in files {
        let bytes = std::fs::read(&path).unwrap();
        let result = EditableDecodeResult::from(decode_beside(&bytes, &directory));
        let report = cadmpeg_ir::validate_neutral_with_source_fidelity(
            result.ir(),
            result.source_fidelity(),
        )
        .unwrap();
        failures.extend(
            report
                .findings
                .iter()
                .filter(|finding| finding.severity >= Severity::Error)
                .map(|finding| format!("{}: {finding:?}", path.display())),
        );
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

fn undecoded_streams(result: &DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::AlibreLossCode::SourceStreamsUndecoded.kind())
        .flat_map(|loss| {
            let list = loss
                .message
                .strip_prefix("streams without a decoder: ")
                .unwrap_or_default();
            list.split(';')
                .next()
                .unwrap_or_default()
                .split(", ")
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn empty_auxiliary_streams_are_not_charged() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let empty = [
        "GLOBAL_PARAMETER_DATA_CACHE",
        "CUSTOM_ITEM_PROP_DATA",
        "STANDARD_DESIGN_PROP_DATA",
        "EXTERNAL_THREAD_OPERATIONS_DATA",
    ];
    for path in corpus_files(&directory) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let named = undecoded_streams(&decode_beside(&bytes, &directory));
        for stream in empty {
            assert!(!named.iter().any(|n| n == stream), "{name}: {stream}");
        }
        let populated_hole = name == "box_hole.AD_PRT" || name == "P03a.AD_PRT";
        assert_eq!(
            named.iter().any(|n| n == "HOLE_OPERATIONS_DATA"),
            populated_hole,
            "{name}: {named:?}"
        );
        assert!(
            !named.iter().any(|n| n == "CONSTITUENTS"),
            "{name}: {named:?}"
        );
        for stream in ["PROP_DATA", "VERSION", "LIGHT_CONFIGURATION_DATA"] {
            assert!(!named.iter().any(|n| n == stream), "{name}: {stream}");
        }
    }
}

#[test]
fn mutated_auxiliary_streams_fall_back_to_streams_undecoded() {
    let patch_all = |bytes: &[u8], from: &[u8], to: &[u8]| -> Vec<u8> {
        assert_eq!(from.len(), to.len());
        let mut out = bytes.to_vec();
        let mut hits = 0;
        let mut start = 0;
        while let Some(rel) = out[start..].windows(from.len()).position(|w| w == from) {
            let at = start + rel;
            out[at..at + to.len()].copy_from_slice(to);
            hits += 1;
            start = at + to.len();
        }
        assert!(hits > 0, "needle absent from fixture");
        out
    };
    let check_listed = |bytes: &[u8], expected_stream: &str| {
        let result = super::decode(bytes);
        let named = undecoded_streams(&result);
        assert!(
            named.iter().any(|stream| stream == expected_stream),
            "expected {expected_stream} in {named:?}"
        );
    };
    // VERSION with non-1 trailing integer falls back to source.streams-undecoded.
    check_listed(&patch_all(super::BOX, b"||1|1", b"||1|2"), "VERSION");
    // LIGHT_CONFIGURATION_DATA with mutated RGBA byte falls back to source.streams-undecoded.
    check_listed(
        &patch_all(
            super::BOX,
            b"\x01\xe1\xe1\xe1\xff\x37\x37\x37\xff",
            b"\x01\xe0\xe1\xe1\xff\x37\x37\x37\xff",
        ),
        "LIGHT_CONFIGURATION_DATA",
    );
    // PROP_DATA with mismatched TransferSize falls back to source.streams-undecoded.
    check_listed(
        &patch_all(
            super::BOX,
            b"TransferSize\x00\x00\x00\x00\x14\x00\x00\x00\x01\x00\x00\x00\x00\x0533071",
            b"TransferSize\x00\x00\x00\x00\x14\x00\x00\x00\x01\x00\x00\x00\x00\x0533070",
        ),
        "PROP_DATA",
    );
}
