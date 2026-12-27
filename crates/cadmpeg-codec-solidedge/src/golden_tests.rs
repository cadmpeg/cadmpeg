// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over documents built in code.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::sheet_metal::tests::insert_bend_file;
use crate::test_support::{
    body_record, document, live_section_record, owner_streams, role_partition_with_identifier,
    Member2d,
};
use crate::SolidEdgeCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-solidedge golden";
const LIVE_SECTION_BODY: u32 = 105;

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "par", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&SolidEdgeCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&SolidEdgeCodec, bytes)),
    ]
}

/// A part whose owner lists a live section beside its design body.
fn live_section() -> Vec<u8> {
    let mut streams = vec![(
        "PARASOLID/STREAM0.P_B",
        role_partition_with_identifier("MONIKER/BODY_ID_ATTRIB", "SE 1.0.0.1 Type86", Some(1.0)),
    )];
    streams.extend(owner_streams(&[
        body_record(1, 0x0c, 10, &[10], ""),
        live_section_record(LIVE_SECTION_BODY, 0x8000_0003, b"LIVE_SECTION"),
    ]));
    document(&streams)
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    let lines = [
        Member2d::Line([0.0, 0.01, 0.05, 0.01]),
        Member2d::Line([0.0, 0.0, 0.05, 0.0]),
    ];
    vec![
        (
            "insert_bend_beside_construction_line".to_owned(),
            insert_bend_file(&lines, &[0], None),
        ),
        ("live_section".to_owned(), live_section()),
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
