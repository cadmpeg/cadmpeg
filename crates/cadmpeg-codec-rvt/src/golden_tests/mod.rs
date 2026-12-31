// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic `.rvt` and `.rfa` inputs
//! built in code.

use cadmpeg_test_support::golden::{
    decode_snapshot, inspect_snapshot, snapshots_agree, Branch, Harness,
};

mod fixtures;

use crate::golden_tests::fixtures::{
    synthetic_family_extrusion_param, synthetic_family_legacy_2013,
    synthetic_project_32bit_wall_door_family_material, synthetic_project_legacy_2008,
};
use crate::test_support::synthetic_project_with_schema;
use crate::RvtCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -q -p cadmpeg-codec-rvt --lib -- golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "rvt", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&RvtCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&RvtCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "project_32bit_wall_door_family_material".to_owned(),
            synthetic_project_32bit_wall_door_family_material(),
        ),
        (
            "project_64bit_embedded_family".to_owned(),
            synthetic_project_with_schema(2024, Some([0x11_u8; 16])),
        ),
        (
            "family_extrusion_param".to_owned(),
            synthetic_family_extrusion_param(),
        ),
        (
            "project_legacy_2008".to_owned(),
            synthetic_project_legacy_2008(),
        ),
        (
            "family_legacy_2013".to_owned(),
            synthetic_family_legacy_2013(),
        ),
        (
            "invalid_wrong_format".to_owned(),
            b"NOT_A_REVIT_CONTAINER".to_vec(),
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

#[test]
fn golden_detects_changed_input_value() {
    let baseline = synthetic_project_with_schema(2024, Some([0x11_u8; 16]));
    let changed = synthetic_project_with_schema(2025, Some([0x11_u8; 16]));
    assert!(
        snapshots_agree(
            &inspect_snapshot(&RvtCodec, &baseline),
            &inspect_snapshot(&RvtCodec, &changed),
        )
        .is_err(),
        "changing the release year must diverge the inspect snapshot"
    );
    assert!(
        snapshots_agree(
            &decode_snapshot(&RvtCodec, &baseline),
            &decode_snapshot(&RvtCodec, &changed),
        )
        .is_err(),
        "changing the release year must diverge the decode snapshot"
    );
}

#[test]
fn a_family_with_faces_states_transferred_geometry() {
    let decoded = cadmpeg_ir::codec::Codec::decode(
        &RvtCodec,
        &mut std::io::Cursor::new(synthetic_family_extrusion_param()),
        &cadmpeg_ir::codec::DecodeOptions::default(),
    )
    .expect("decode succeeds");
    assert!(!decoded.ir().geometry.faces.is_empty());
    assert!(decoded.report().geometry_transferred());
}
