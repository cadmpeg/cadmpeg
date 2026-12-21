// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of a box with one Fillet of each set law.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};
use crate::F3dCodec;

/// The document and the sets of its one Fillet. The decode charges no assumed
/// offset side.
fn fillet(bytes: &[u8]) -> (Value, Vec<Value>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == F3dLossCode::FeatureFilletOffsetSideAssumed.kind()),
        "{losses:#?}"
    );
    let ir = wire(result.ir());
    let sets = rows(&operation(feature(&ir, "Fillet1"), "fillet")["sets"]).to_vec();
    (ir, sets)
}

fn size<'a>(set: &'a Value, kind: &str) -> &'a Value {
    let size = &set["value"]["section"]["size"];
    assert_eq!(size["kind"], kind, "{set}");
    &size["value"]
}

fn assert_offsets(ir: &Value, set: &Value, expected: [f64; 2]) {
    let size = size(set, "offsets");
    let stated = ["first", "second"].map(|side| scalar(ir, &size[side]));
    for (stated, expected) in stated.into_iter().zip(expected) {
        assert!((stated - expected).abs() < 1e-9, "{set}");
    }
    assert_eq!(
        set["value"]["section"]["profile"]["kind"], "curvature_continuous",
        "{set}"
    );
}

fn assert_stations(ir: &Value, set: &Value, expected: &[f64]) {
    let points = rows(&size(set, "variable")["points"]);
    assert_eq!(points.len(), expected.len(), "{set}");
    for (point, expected) in points.iter().zip(expected) {
        assert!(
            (scalar(ir, &point["value"]) - expected).abs() < 1e-9,
            "{set}"
        );
    }
}

#[test]
fn a_flipped_two_offset_fillet_exchanges_its_support_faces() {
    let (ir, sets) = fillet(include_bytes!(
        "../../../../corpus/f3d/fillet_two_offsets.f3d"
    ));
    assert_offsets(&ir, &sets[0], [2.0, 4.0]);
    let (ir, sets) = fillet(include_bytes!(
        "../../../../corpus/f3d/fillet_two_offsets_flipped.f3d"
    ));
    assert_offsets(&ir, &sets[0], [4.0, 2.0]);
}

#[test]
fn a_variable_fillet_states_its_one_midpoint() {
    let (ir, sets) = fillet(include_bytes!(
        "../../../../corpus/f3d/fillet_variable_one_midpoint.f3d"
    ));
    assert_eq!(sets.len(), 1);
    assert_stations(&ir, &sets[0], &[1.0, 4.0, 3.0]);
}

#[test]
fn one_fillet_states_each_of_its_set_laws() {
    let (ir, sets) = fillet(include_bytes!(
        "../../../../corpus/f3d/fillet_four_set_kinds.f3d"
    ));
    let [radius, chord, variable, offsets] = sets.as_slice() else {
        panic!("four sets: {sets:#?}")
    };
    assert!((scalar(&ir, size(radius, "radius")) - 1.0).abs() < 1e-9);
    assert!((scalar(&ir, size(chord, "chord")) - 2.0).abs() < 1e-9);
    assert_stations(&ir, variable, &[1.0, 2.0]);
    assert_offsets(&ir, offsets, [1.0, 2.0]);
}
