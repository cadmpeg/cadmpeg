// SPDX-License-Identifier: Apache-2.0
//! Every committed Alibre file decodes to a model that validates.

use std::path::{Path, PathBuf};

use cadmpeg_core::decode::{Companion, Companions, DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::{Codec, DecodeResult};
use cadmpeg_ir::report::Severity;
use cadmpeg_test_support::EditableDecodeResult;

use crate::AlibreCodec;

const EXTENSIONS: [&str; 3] = ["AD_PRT", "AD_ASM", "AD_SMP"];

/// The component files beside the input, as an assembly resolves its parts.
#[derive(Debug)]
struct Beside(PathBuf);

impl Companions for Beside {
    fn open(&self, _anchor: Option<&str>, path: &str, _max: u64) -> Result<Companion, String> {
        let file = self.0.join(path);
        let bytes = std::fs::read(&file).map_err(|error| format!("{path}: {error}"))?;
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
    let files = Beside(directory.to_owned());
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy).unwrap();
    let ctx = ctx.with_companions(&files);
    let result = AlibreCodec
        .decode_with_context(
            &ctx,
            root,
            &cadmpeg_ir::report::strictness::Strictness::default(),
            cadmpeg_ir::codec::ContentDigest::Record,
        )
        .unwrap();
    ctx.finish_session().unwrap();
    result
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

/// The streams that `alibre/source.streams-undecoded` names for a corpus file.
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

/// `GLOBAL_PARAMETER_DATA_CACHE`, `CUSTOM_ITEM_PROP_DATA`,
/// `STANDARD_DESIGN_PROP_DATA`, `EXTERNAL_THREAD_OPERATIONS_DATA`, and the
/// 20-byte `HOLE_OPERATIONS_DATA` store one constant form in every corpus
/// file that carries them. The decode names the 362-byte hole stream of
/// `box_hole.AD_PRT` and `P03a.AD_PRT` and keeps naming `PROP_DATA`,
/// `VERSION`, and `LIGHT_CONFIGURATION_DATA`.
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
        for stream in ["PROP_DATA", "VERSION", "LIGHT_CONFIGURATION_DATA"] {
            assert!(named.iter().any(|n| n == stream), "{name}: {stream}");
        }
    }
}
