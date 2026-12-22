// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of each hem form that Fusion builds on a plate.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, picks, scalar, wire};
use crate::F3dCodec;

const FLAT: &[u8] = include_bytes!("../../../../corpus/f3d/hem_flat.f3d");
const OPEN: &[u8] = include_bytes!("../../../../corpus/f3d/hem_open_tangent.f3d");
const ROLLED: &[u8] = include_bytes!("../../../../corpus/f3d/hem_rolled.f3d");
const TEARDROP: &[u8] = include_bytes!("../../../../corpus/f3d/hem_teardrop_flipped.f3d");
const DOUBLE: &[u8] = include_bytes!("../../../../corpus/f3d/hem_double.f3d");

/// A decoded design and the operation of its feature `Hem1`.
struct Hem {
    ir: Value,
    operation: Value,
}

impl Hem {
    fn decode(bytes: &[u8]) -> Self {
        let result = F3dCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode the corpus file");
        let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
        assert!(validation.is_ok(), "{validation:#?}");
        let ir = wire(result.ir());
        let operation = feature(&ir, "Hem1")["definition"]["operation"]["value"].clone();
        assert_eq!(operation["kind"]["kind"], "hem", "{operation}");
        Self { ir, operation }
    }

    fn hem(&self) -> &Value {
        &self.operation["kind"]["value"]
    }

    fn assert_placed(&self, position: &str, side: &str) {
        assert_eq!(picks(&self.hem()["edges"]).len(), 1, "{}", self.hem());
        assert_eq!(self.hem()["position"], position, "{}", self.hem());
        assert_eq!(self.hem()["side"], side, "{}", self.hem());
    }

    /// The hem has the form `kind`, whose dimensions are `values`.
    fn assert_form(&self, kind: &str, values: &[(&str, f64)]) {
        let form = &self.hem()["form"];
        assert_eq!(form["kind"], kind, "{form}");
        for (name, expected) in values {
            let actual = scalar(&self.ir, &form["value"][name]);
            assert!((actual - expected).abs() < 1e-9, "{name}: {actual}");
        }
    }
}

#[test]
fn a_flat_hem_states_its_length() {
    let hem = Hem::decode(FLAT);
    hem.assert_placed("at_edge", "selected_edge_face");
    hem.assert_form("flat", &[("length", 8.0)]);
    assert_eq!(hem.hem()["form"]["value"]["length_basis"], "outer_apex");
}

#[test]
fn an_open_hem_states_its_gap_and_its_tangent_position() {
    let hem = Hem::decode(OPEN);
    hem.assert_placed("tangent_to_side", "selected_edge_face");
    hem.assert_form("open", &[("length", 8.0), ("gap", 2.0)]);
    assert_eq!(hem.hem()["form"]["value"]["length_basis"], "outer_apex");
}

#[test]
fn a_rolled_hem_states_its_radius_and_angle() {
    let hem = Hem::decode(ROLLED);
    hem.assert_placed("at_edge", "selected_edge_face");
    hem.assert_form(
        "rolled",
        &[("radius", 3.0), ("angle", 1.5 * std::f64::consts::PI)],
    );
}

#[test]
fn a_flipped_teardrop_hem_folds_over_the_opposite_face() {
    let hem = Hem::decode(TEARDROP);
    hem.assert_placed("at_edge", "opposite_face");
    hem.assert_form(
        "teardrop",
        &[("radius", 2.0), ("length", 12.0), ("gap", 0.5)],
    );
}

#[test]
fn a_double_hem_keeps_its_dimensions_as_options() {
    let hem = Hem::decode(DOUBLE);
    hem.assert_placed("at_edge", "selected_edge_face");
    assert_eq!(hem.hem()["form"]["kind"], "native", "{}", hem.hem());
    for (name, expected) in [("gap", 1.0), ("length", 8.0), ("setback", 2.0)] {
        let option = &hem.operation["native_options"][format!("f3d:hem_{name}")];
        let actual = scalar(&hem.ir, &option["value"]);
        assert!((actual - expected).abs() < 1e-9, "{name}: {actual}");
    }
}
