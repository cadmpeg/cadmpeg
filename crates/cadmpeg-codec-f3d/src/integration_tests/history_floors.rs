// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;

use cadmpeg_core::decode::DecodeDepth;
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::{Codec, DecodeOptions};
use serde::Deserialize;
use sha2::{Digest, Sha256};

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
    let present = files
        .iter()
        .filter_map(|path| path.file_name()?.to_str())
        .collect::<std::collections::BTreeSet<_>>();
    for name in floors.keys() {
        assert!(
            present.contains(name.as_str()),
            "missing corpus file: {name}"
        );
    }
    for path in files {
        let name = path.file_name().unwrap().to_str().unwrap();
        let Some(floor) = floors.get(name) else {
            continue;
        };
        let bytes = std::fs::read(&path).expect("corpus bytes");
        check_floor(name, &bytes, floor);
    }
}

fn check_floor(name: &str, bytes: &[u8], floor: &Floor) {
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(bytes),
            &DecodeOptions {
                demand: DecodeDepth::Design.into(),
                ..DecodeOptions::default()
            },
        )
        .unwrap_or_else(|error| panic!("{name}: {error}"));
    let report = cadmpeg_check::validate::validate_neutral_with_source_fidelity(
        decoded.ir(),
        decoded.source_fidelity(),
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalFixture {
    name: String,
    url: String,
    sha256: String,
    source_repo: String,
    source_commit: String,
    license: String,
    features: usize,
    design_errors: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExternalFixtures {
    fixture: Vec<ExternalFixture>,
}

#[test]
fn external_fusion_history_and_design_floors() {
    let manifest: ExternalFixtures = toml::from_str(include_str!(
        "../../tests/golden/external-history-floors.toml"
    ))
    .expect("external history floors");
    let directory = std::env::var_os("CADMPEG_EXTERNAL_FIXTURES");
    for fixture in manifest.fixture {
        assert_eq!(fixture.source_commit.len(), 40);
        assert!(fixture.url.starts_with(&format!(
            "https://raw.githubusercontent.com/{}/{}/",
            fixture.source_repo, fixture.source_commit
        )));
        let path = directory
            .as_ref()
            .map(|dir| Path::new(dir).join(&fixture.name));
        let bytes = match path.as_ref().map(std::fs::read) {
            Some(Ok(bytes)) => bytes,
            None => {
                external_fixture_notice(&fixture);
                continue;
            }
            Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                external_fixture_notice(&fixture);
                continue;
            }
            Some(Err(error)) => panic!("{}: {error}", fixture.name),
        };
        assert_eq!(
            Sha256::digest(&bytes)
                .iter()
                .fold(String::new(), |mut hex, byte| {
                    use std::fmt::Write as _;
                    write!(hex, "{byte:02x}").expect("writing to a String does not fail");
                    hex
                }),
            fixture.sha256,
            "{}: SHA-256 mismatch",
            fixture.name
        );
        check_floor(
            &fixture.name,
            &bytes,
            &Floor {
                features: fixture.features,
                design_errors: fixture.design_errors,
            },
        );
    }
}

fn external_fixture_notice(fixture: &ExternalFixture) {
    eprintln!(
        "EXTERNAL FIXTURE SKIPPED: {} ({}). Fetch with curl --fail --location --retry 3 '{}' -o '{}'; set CADMPEG_EXTERNAL_FIXTURES to the containing directory.",
        fixture.name, fixture.license, fixture.url, fixture.name
    );
}
