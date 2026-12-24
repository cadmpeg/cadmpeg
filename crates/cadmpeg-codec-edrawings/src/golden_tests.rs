// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic packages built in code.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::test_support::hsf::{box_shells, matrix, Item, ModelSpec};
use crate::test_support::models::{
    annotation_stream, assembly_fixture, cube_fixture, cube_part, solidworks_assembly,
    solidworks_fixture,
};
use crate::test_support::{assembly_package_of, part_package};
use crate::EdrawingsCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-edrawings golden";
/// The unit of the fixtures' length: metres per centimetre.
const CENTIMETRE: f32 = 0.01;

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "eprt", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&EdrawingsCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&EdrawingsCodec, bytes)),
    ]
}

fn single(items: Vec<Item>, placement: Option<[f32; 12]>) -> Vec<u8> {
    part_package(
        &ModelSpec::one_part("single.sldprt", "instance0", "single", items, placement).stream(),
    )
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    let moved = matrix(
        [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        [CENTIMETRE, 0.0, 0.0],
    );
    let mut trailing = cube_part().stream();
    trailing.push(0);
    let mut bad_shell = box_shells([CENTIMETRE; 3]);
    bad_shell.push(Item::Shell {
        points: vec![[0.0; 3]; 3],
        strips: vec![vec![0, 1, 7]],
    });
    vec![
        ("synthetic_cube".to_owned(), cube_fixture()),
        ("synthetic_assembly".to_owned(), assembly_fixture()),
        ("synthetic_sw_assembly".to_owned(), solidworks_fixture()),
        (
            "part_with_matrix".to_owned(),
            single(box_shells([CENTIMETRE; 3]), Some(moved)),
        ),
        (
            "open_sheet".to_owned(),
            single(
                box_shells([CENTIMETRE; 3]).into_iter().take(2).collect(),
                None,
            ),
        ),
        ("part_with_bad_shell".to_owned(), single(bad_shell, None)),
        (
            "stream_with_trailing_byte".to_owned(),
            part_package(&trailing),
        ),
        ("stream_without_instances".to_owned(), part_package(b"z")),
        (
            "late_sw_assembly".to_owned(),
            assembly_package_of("19.00", &solidworks_assembly().stream()),
        ),
        (
            "annotation_records".to_owned(),
            part_package(&annotation_stream()),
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
