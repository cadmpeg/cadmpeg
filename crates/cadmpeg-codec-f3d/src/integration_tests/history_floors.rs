// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde::Deserialize;

use crate::F3dCodec;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Floor {
    features: usize,
    design_errors: usize,
}

#[test]
fn public_fusion_history_and_design_floors() {
    let floors: BTreeMap<String, Floor> =
        toml::from_str(include_str!("../../tests/golden/history-floors.toml"))
            .expect("history floors");
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/f3d");
    let mut files = std::fs::read_dir(&corpus)
        .expect("Fusion corpus")
        .map(|entry| entry.expect("corpus entry").path())
        .filter(|path| {
            matches!(
                path.extension().and_then(|s| s.to_str()),
                Some("f3d" | "f3z")
            )
        })
        .collect::<Vec<_>>();
    files.sort();
    assert!(!files.is_empty(), "Fusion corpus is empty");
    assert_eq!(
        files.len(),
        floors.len(),
        "table must cover the Fusion corpus"
    );
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap();
        let floor = floors
            .get(name)
            .unwrap_or_else(|| panic!("missing floor: {name}"));
        let bytes = std::fs::read(&path).expect("corpus bytes");
        let decoded = F3dCodec
            .decode(
                &mut Cursor::new(bytes),
                &DecodeOptions {
                    depth: DecodeDepth::Full,
                    ..DecodeOptions::default()
                },
            )
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        let report = cadmpeg_ir::validate_neutral_with_source_fidelity(
            decoded.ir(),
            decoded.source_fidelity(),
            decoded.report().losses.clone(),
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
        let errors = report
            .findings
            .iter()
            .filter(|finding| {
                finding.severity == Severity::Error && finding.rule.as_str().starts_with("design.")
            })
            .count();
        assert!(
            errors <= floor.design_errors,
            "{name}: {errors} design errors exceed {}; {report:#?}",
            floor.design_errors
        );
        let features = decoded.ir().design.features.len();
        assert!(
            features >= floor.features,
            "{name}: {features} features below {}",
            floor.features
        );
    }
}
