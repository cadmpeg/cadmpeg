// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over the committed `IronCAD` scenes.
//!
//! Shared harness: [`cadmpeg_test_support::golden`]. `UPDATE_GOLDEN=1` rewrites
//! goldens only.

use cadmpeg_core::serde_erase::json;

use cadmpeg_test_support::golden::{decode_snapshot_with, inspect_snapshot, Branch, Harness};

use crate::IronCadCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-ironcad golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "ics", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&IronCadCodec, bytes)),
        Branch::named("decode", |bytes| {
            decode_snapshot_with(&IronCadCodec, bytes, |_, fidelity| {
                json::to_value(fidelity).expect("serialize source_fidelity")
            })
        }),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/ironcad");
    let mut inputs: Vec<_> = std::fs::read_dir(&dir)
        .expect("corpus/ironcad")
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "ics"))
        .map(|path| {
            let stem = path
                .file_stem()
                .and_then(|stem| stem.to_str())
                .expect("UTF-8 file stem")
                .to_owned();
            (stem, std::fs::read(&path).expect("scene bytes"))
        })
        .collect();
    inputs.sort();
    inputs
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
fn geometry_depth_agrees_with_full_depth() {
    let inputs = inputs();
    let summary = cadmpeg_test_support::depth::assert_geometry_agrees_with_full_omitting(
        &IronCadCodec,
        &inputs,
        // A stored state is a design record, so a geometry decode holds no
        // attribute of one.
        |_, _, full_outside| {
            if let Some(attributes) = full_outside
                .pointer_mut("/model/attributes")
                .and_then(|attributes| attributes.as_array_mut())
            {
                attributes.retain(|attribute| attribute.pointer("/target/state").is_none());
            }
        },
    );
    assert_eq!(summary.cut, inputs.len(), "{summary:?}");
}
