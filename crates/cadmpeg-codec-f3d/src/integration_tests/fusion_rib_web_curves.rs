// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a `Rib` and a `Web` that grow from several lines.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::test_support::design_facts::{feature, operation, picks, scalar, wire};
use crate::F3dCodec;

const RIB: &[u8] = include_bytes!("../../../../corpus/f3d/rib_two_lines.f3d");
const WEB: &[u8] = include_bytes!("../../../../corpus/f3d/web_two_chains.f3d");

/// The design of `bytes` and the wall of its feature `name`.
fn wall(bytes: &[u8], name: &str) -> (Value, Value) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let wall = operation(feature(&ir, name), "rib").clone();
    (ir, wall)
}

/// The wall is a join that is `mm` thick, half on each side, grows to the next
/// material, and stands on `lines` distinct sketch curves.
fn assert_wall(ir: &Value, wall: &Value, mm: f64, lines: usize) {
    let curves = picks(&wall["profile"]);
    assert_eq!(curves.len(), lines, "{wall}");
    for (at, curve) in curves.iter().enumerate() {
        assert_eq!(curve["target"]["kind"], "sketch_entity", "{curve}");
        assert!(curves[..at]
            .iter()
            .all(|other| other["target"] != curve["target"]));
    }
    assert_eq!(wall["thickness"]["kind"], "symmetric", "{wall}");
    let thickness = scalar(ir, &wall["thickness"]["value"]);
    assert!((thickness - mm).abs() < 1e-9, "{thickness} mm");
    assert_eq!(wall["extent"]["kind"], "next", "{wall}");
    assert_eq!(wall["boolean"]["op"]["kind"], "join", "{wall}");
}

#[test]
fn a_rib_of_two_connected_lines_states_both_curves() {
    let (ir, wall) = wall(RIB, "Rib1");
    assert_wall(&ir, &wall, 4.0, 2);
    assert_eq!(wall["growth"]["kind"], "in_plane", "{wall}");
    assert_eq!(wall["flipped"]["value"], true, "{wall}");
}

#[test]
fn a_web_of_two_chains_states_the_curves_of_both() {
    let (ir, wall) = wall(WEB, "Web1");
    assert_wall(&ir, &wall, 2.0, 4);
    assert_eq!(wall["growth"]["kind"], "normal", "{wall}");
    assert_eq!(wall["flipped"]["value"], false, "{wall}");
    assert_eq!(wall["extend_profile"]["value"], true, "{wall}");
}
