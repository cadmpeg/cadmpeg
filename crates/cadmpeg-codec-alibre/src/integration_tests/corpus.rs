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
