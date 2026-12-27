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
        let report = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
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
        "HOLE_OPERATIONS_DATA",
    ];
    for path in corpus_files(&directory) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let named = undecoded_streams(&decode_beside(&bytes, &directory));
        for stream in empty {
            assert!(!named.iter().any(|n| n == stream), "{name}: {stream}");
        }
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
    // HOLE_OPERATIONS_DATA with another count falls back to source.streams-undecoded.
    check_listed(
        &patch_all(
            super::BOX_HOLE,
            b"\x00\x56\x00\x00\x01\x00\x00\x00\x02",
            b"\x00\x56\x00\x00\x02\x00\x00\x00\x02",
        ),
        "HOLE_OPERATIONS_DATA",
    );
}

#[test]
fn part_documents_state_their_color_and_no_document_leaves_settings_out() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/alibre");
    let gray = cadmpeg_ir::topology::Color::new(225.0 / 255.0, 225.0 / 255.0, 225.0 / 255.0, 1.0);
    for path in corpus_files(&directory) {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let result = decode_beside(&bytes, &directory);
        assert_eq!(
            super::assembly::count_loss(
                &result,
                crate::loss::AlibreLossCode::HistoryPresentationUnmapped
            ),
            0,
            "{name}"
        );
        let model = &result.ir().model;
        let colored: std::collections::BTreeSet<_> = model
            .appearance_bindings
            .iter()
            .map(|binding| match &binding.target.entity {
                AppearanceTarget::Definition(id) => id,
                other => panic!("{name}: {other:?}"),
            })
            .collect();
        let parts: std::collections::BTreeSet<_> = model
            .product_definitions
            .iter()
            .filter(|definition| !definition.bodies.is_empty())
            .map(|definition| &definition.id)
            .collect();
        assert_eq!(colored, parts, "{name}");
        assert!(
            model.appearances.iter().all(|a| a.base_color == gray),
            "{name}"
        );
    }
}
