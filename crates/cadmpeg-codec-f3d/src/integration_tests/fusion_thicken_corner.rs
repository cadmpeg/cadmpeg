// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion API save of four box sides thickened with rounded corners.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};

use crate::test_support::design_facts::{feature, operation, rows, wire};
use crate::F3dCodec;

const THICKNESS_MM: f64 = 2.0;
const TOLERANCE_MM: f64 = 1e-6;

#[test]
fn a_thicken_states_the_rounded_corners_that_its_body_has() {
    let result = F3dCodec
        .decode(
            &mut Cursor::new(include_bytes!(
                "../../../../corpus/f3d/thicken_corner_rounded.f3d"
            )),
            &DecodeOptions::default(),
        )
        .expect("decode the corpus file");
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let thicken = operation(feature(&ir, "Thicken1"), "thicken");
    assert_eq!(thicken["join"]["kind"], "round", "{thicken}");
    let corners = rows(&ir["geometry"]["surfaces"])
        .iter()
        .map(|surface| &surface["geometry"]["value"])
        .filter(|geometry| geometry["kind"] == "cylinder")
        .filter_map(|geometry| geometry["radius"].as_f64())
        .filter(|radius| (radius - THICKNESS_MM).abs() < TOLERANCE_MM)
        .count();
    assert_eq!(corners, 4);
}
