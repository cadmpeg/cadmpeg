// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of one Fold along two sketch lines, 30 degrees at
//! x = 20 mm and 60 degrees at x = 40 mm, with the lines added in either order.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::records::feature::scope::DesignParameterScope;
use crate::test_support::design_facts::{feature, operation, picks, rows, scalar, wire};
use crate::test_support::native_fixture::f3d_native;
use crate::F3dCodec;

const FORWARD: &[u8] = include_bytes!("../../../../corpus/f3d/fold_two_angles.f3d");
const REVERSED: &[u8] = include_bytes!("../../../../corpus/f3d/fold_two_angles_rev.f3d");

const EPS_FOLD: f64 = 1e-6;
/// The stored position of a line at the center of its bend.
const CENTER: u32 = 1;
const ORDER_ASSUMED: &str = "feature.bend-line-owner-order-assumed";

fn record<'a>(ir: &'a Value, arena: &str, id: &Value) -> &'a Value {
    rows(&ir["design"][arena])
        .iter()
        .find(|record| record["id"] == *id)
        .unwrap_or_else(|| panic!("{arena} record {id}"))
}

/// The model x of the start of the sketch line that `pick` names.
fn line_x(ir: &Value, pick: &Value) -> f64 {
    assert_eq!(pick["target"]["kind"], "sketch_entity", "{pick}");
    let entity = record(ir, "sketch_entities", &pick["target"]["value"]);
    let start = &entity["definition"]["value"]["value"]["start"];
    let plane = &record(ir, "sketches", &entity["sketch"])["plane"]["resolved"];
    let (axis, normal) = (&plane["x_axis"], &plane["z_axis"]);
    let at = |value: &Value, key: &str| value[key].as_f64().expect("coordinate");
    let y_axis_x = at(normal, "y") * at(axis, "z") - at(normal, "z") * at(axis, "y");
    at(&plane["origin"], "x") + at(start, "u") * at(axis, "x") + at(start, "v") * y_axis_x
}

/// The x and the angle in degrees of each fold line, in listed order.
fn folds(bytes: &[u8]) -> Vec<(f64, f64)> {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let mut codes = result.report().losses.iter().map(|loss| &loss.code);
    assert!(!codes.any(|code| code.to_string().ends_with(ORDER_ASSUMED)));
    let native = f3d_native(result.ir());
    let bend = native
        .design_parameter_scopes
        .iter()
        .find_map(DesignParameterScope::bend_operation)
        .expect("bend-line records");
    let stored = bend.lines.iter().map(|line| {
        (
            line.control_bytes.value.into_inner(),
            line.line_position.value,
        )
    });
    assert!(stored.eq([([1, 0], CENTER); 2]));
    let ir = wire(result.ir());
    let fold = operation(feature(&ir, "Fold1"), "sheet_metal");
    assert_eq!(fold["kind"]["value"]["zone"], "centered");
    let options = &fold["native_options"];
    let lines = picks(&options["f3d:bend_lines"]["value"]);
    let angles = rows(&options["f3d:bend_angle"]["value"]);
    assert_eq!(lines.len(), angles.len());
    lines
        .iter()
        .zip(angles)
        .map(|(line, angle)| (line_x(&ir, line), scalar(&ir, &angle["value"]).to_degrees()))
        .collect()
}

fn assert_folds(actual: &[(f64, f64)], expected: [(f64, f64); 2]) {
    assert_eq!(actual.len(), expected.len());
    for (actual, expected) in actual.iter().zip(expected) {
        assert!(
            (actual.0 - expected.0).abs() < EPS_FOLD && (actual.1 - expected.1).abs() < EPS_FOLD,
            "{actual:?} != {expected:?}"
        );
    }
}

#[test]
fn each_fold_line_keeps_its_own_angle() {
    assert_folds(&folds(FORWARD), [(20.0, 30.0), (40.0, 60.0)]);
    assert_folds(&folds(REVERSED), [(40.0, 60.0), (20.0, 30.0)]);
}
