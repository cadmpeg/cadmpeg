// SPDX-License-Identifier: Apache-2.0
//! The line of each angle that a design states for a Fold along several lines.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{pick_records, rows, scalar, wire};
use crate::test_support::fold_fixture::{f3d_with_fold, Line};
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

/// The design and the one sheet-metal operation of a Fold along `lines`.
fn fold(lines: &[Line]) -> (Value, Value) {
    let bytes = f3d_with_fold(&synthetic_geometry_smbh(), lines);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let ir = wire(result.ir());
    let mut operations = rows(&ir["design"]["features"])
        .iter()
        .map(|feature| &feature["definition"]["operation"])
        .filter(|operation| operation["kind"] == "sheet_metal");
    let operation = operations
        .next()
        .unwrap_or_else(|| {
            panic!(
                "a Fold: {} {:#?}",
                ir["design"]["features"],
                result.report().losses
            )
        })
        .clone();
    assert!(operations.next().is_none(), "one Fold");
    (ir, operation["value"].clone())
}

/// The record that selects each listed line, with its angle in degrees.
fn pairs(ir: &Value, fold: &Value) -> Vec<(u64, f64)> {
    let options = &fold["native_options"];
    let lines = pick_records(&options["f3d:bend_lines"]["value"]);
    let angles = rows(&options["f3d:bend_angle"]["value"]);
    assert_eq!(lines.len(), angles.len(), "{options}");
    lines
        .iter()
        .zip(angles)
        .map(|(line, angle)| (line[0], scalar(ir, &angle["value"]).to_degrees().round()))
        .collect()
}

#[test]
fn each_angle_of_a_fold_stands_with_its_line() {
    let [low, high] = [(1551, 60.0), (1552, 30.0)].map(|(pick, degrees)| Line { pick, degrees });
    let (ir, bend) = fold(&[high, low]);
    assert_eq!(pairs(&ir, &bend), [(1552, 30.0), (1551, 60.0)]);
    let (ir, bend) = fold(&[low, high]);
    assert_eq!(pairs(&ir, &bend), [(1551, 60.0), (1552, 30.0)]);
}

#[test]
fn a_fold_along_one_line_types_its_angle() {
    let (ir, bend) = fold(&[Line {
        pick: 1551,
        degrees: 30.0,
    }]);
    let angle = scalar(&ir, &bend["kind"]["value"]["angle"]);
    assert!((angle - 30_f64.to_radians()).abs() < 1e-12, "{angle}");
    assert!(bend["native_options"]["f3d:bend_lines"].is_null(), "{bend}");
}
