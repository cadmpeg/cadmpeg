// SPDX-License-Identifier: Apache-2.0
//! The line of each angle that a design states for a Fold along several lines.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::design_facts::{pick_records, rows, scalar, wire};
use crate::test_support::fold_fixture::{f3d_with_fold, Line, Links};
use crate::test_support::native_fixture::f3d_native;
use crate::test_support::smbh_geometry_fixture::synthetic_geometry_smbh;
use crate::F3dCodec;

const ORDER_ASSUMED: &str = "feature.bend-line-owner-order-assumed";

/// The design and the one sheet-metal operation of a Fold along `lines` with
/// `links`. The pairing from the reference table alone is charged where
/// `assumed`.
fn fold(lines: &[Line], links: Links, assumed: bool) -> (Value, Value) {
    let bytes = f3d_with_fold(&synthetic_geometry_smbh(), lines, links);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let mut codes = result.report().losses.iter().map(|loss| &loss.code);
    assert_eq!(
        codes.any(|code| code.to_string().ends_with(ORDER_ASSUMED)),
        assumed
    );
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

fn line(pick: u32, degrees: f64) -> Line {
    Line {
        pick,
        degrees,
        position: 1,
    }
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
    let [low, high] = [(1551, 60.0), (1552, 30.0)].map(|(pick, degrees)| line(pick, degrees));
    let (ir, bend) = fold(&[high, low], Links::Agreeing, false);
    assert_eq!(pairs(&ir, &bend), [(1552, 30.0), (1551, 60.0)]);
    let (ir, bend) = fold(&[low, high], Links::Agreeing, false);
    assert_eq!(pairs(&ir, &bend), [(1551, 60.0), (1552, 30.0)]);
}

#[test]
fn a_fold_without_agreeing_bend_line_records_keeps_the_table_under_a_loss() {
    let lines = [(1552, 30.0), (1551, 60.0)].map(|(pick, degrees)| line(pick, degrees));
    for links in [Links::Missing, Links::Shifted] {
        let (ir, bend) = fold(&lines, links, true);
        assert_eq!(pairs(&ir, &bend), [(1552, 30.0), (1551, 60.0)]);
    }
}

#[test]
fn a_fold_along_one_line_types_its_angle() {
    for links in [Links::Agreeing, Links::Missing] {
        let (ir, bend) = fold(&[line(1551, 30.0)], links, false);
        let angle = scalar(&ir, &bend["kind"]["value"]["angle"]);
        assert!((angle - 30_f64.to_radians()).abs() < 1e-12, "{angle}");
        assert!(bend["native_options"]["f3d:bend_lines"].is_null(), "{bend}");
    }
}

#[test]
fn a_fold_states_its_zone_from_the_position_of_its_lines() {
    let zone = |positions: &[u32], links: Links| {
        let lines = [1551, 1552]
            .into_iter()
            .zip(positions)
            .map(|(pick, position)| Line {
                pick,
                degrees: 30.0,
                position: *position,
            })
            .collect::<Vec<_>>();
        let (_, bend) = fold(&lines, links, links == Links::Missing && lines.len() > 1);
        bend["kind"]["value"]["zone"].clone()
    };
    for (position, stated) in [(0, "moving_side"), (1, "centered"), (2, "fixed_side")] {
        assert_eq!(zone(&[position], Links::Agreeing), stated);
        assert_eq!(zone(&[position; 2], Links::Agreeing), stated);
    }
    assert!(zone(&[0, 2], Links::Agreeing).is_null());
    assert!(zone(&[3], Links::Agreeing).is_null());
    assert!(zone(&[1], Links::Missing).is_null());
}

#[test]
fn a_fold_keeps_the_position_of_each_line_in_its_bend() {
    let lines = [(1551, 0), (1552, 2)].map(|(pick, position)| Line {
        pick,
        degrees: 30.0,
        position,
    });
    let bytes = f3d_with_fold(&synthetic_geometry_smbh(), &lines, Links::Agreeing);
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the generated design");
    let native = f3d_native(result.ir());
    let bend = native
        .design_parameter_scopes
        .iter()
        .find_map(DesignParameterScope::bend_operation)
        .expect("bend-line records");
    let positions = bend.lines.iter().map(|line| line.line_position.value);
    assert!(positions.eq([0, 2]));
}
