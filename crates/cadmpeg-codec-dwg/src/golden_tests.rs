// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic `.dwg` inputs built in code.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::legacy::tests::{build_synthetic_ac1009, build_synthetic_ac140};
use crate::test_support::{
    build_db_dwg, build_r13_dwg, build_r2004_dwg, DbFault, R2004FixtureSpec,
};
use crate::DwgCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-dwg golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "dwg", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&DwgCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&DwgCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        ("legacy_ac140".to_owned(), build_synthetic_ac140()),
        ("legacy_ac1009".to_owned(), build_synthetic_ac1009(false)),
        (
            "r13_minimal_preview".to_owned(),
            build_r13_dwg(*b"AC1012", true, false),
        ),
        (
            "r2000_db_mm".to_owned(),
            build_db_dwg(*b"AC1015", 4, Some(1), DbFault::None),
        ),
        (
            "r2004_metadata_preview".to_owned(),
            build_r2004_dwg(&R2004FixtureSpec {
                version_tag: b"AC1018",
                utf16_metadata: false,
                ..R2004FixtureSpec::default()
            }),
        ),
        (
            "r2007_db_inches".to_owned(),
            build_db_dwg(*b"AC1021", 1, Some(0), DbFault::None),
        ),
        (
            "r2018_db_unparsed_class".to_owned(),
            build_db_dwg(*b"AC1032", 4, Some(1), DbFault::UnparsedClass),
        ),
        (
            "r2018_db_unstated_units".to_owned(),
            build_db_dwg(*b"AC1032", 0, None, DbFault::None),
        ),
        (
            "invalid_wrong_format".to_owned(),
            b"NOT_A_DWG_HEADER".to_vec(),
        ),
    ]
}

#[test]
fn golden_snapshots_hold() {
    harness().check_inputs(&inputs(), &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}
