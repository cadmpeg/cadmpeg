// SPDX-License-Identifier: Apache-2.0
//! CC0 Fusion API saves of Chamfers whose sets have a reference face.

use std::io::Cursor;

use cadmpeg_ir::{Codec, DecodeOptions};
use serde_json::Value;

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, rows, scalar, wire};
use crate::F3dCodec;

/// The document and the sets of its one Chamfer. The decode charges no assumed
/// reference face or angle.
fn chamfer(bytes: &[u8]) -> (Value, Vec<Value>) {
    let result = F3dCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let losses = &result.report().losses;
    assert!(
        !losses.iter().any(|loss| [
            F3dLossCode::ChamferReferenceFaceAssumed.kind(),
            F3dLossCode::ChamferAngleReferenceAssumed.kind(),
        ]
        .contains(&loss.code)),
        "{losses:#?}"
    );
    let ir = wire(result.ir());
    let sets = rows(&operation(feature(&ir, "Chamfer1"), "chamfer")["sets"]).to_vec();
    (ir, sets)
}

fn assert_size(ir: &Value, set: &Value, kind: &str, fields: [(&str, f64); 2], flip: bool) {
    let size = &set["size"];
    assert_eq!(size["kind"], kind, "{set}");
    for (field, expected) in fields {
        let stated = scalar(ir, &size["value"][field]);
        assert!((stated - expected).abs() < 1e-9, "{field}: {set}");
    }
    assert_eq!(set["flip"]["value"], flip, "{set}");
}

#[test]
fn each_sided_chamfer_set_states_its_reference_side() {
    let (ir, sets) = chamfer(include_bytes!(
        "../../../../corpus/f3d/chamfer_two_distances_flipped.f3d"
    ));
    let distances = |first, second| [("first", first), ("second", second)];
    assert_size(&ir, &sets[0], "distances", distances(2.0, 4.0), true);

    let (ir, sets) = chamfer(include_bytes!(
        "../../../../corpus/f3d/chamfer_three_set_kinds.f3d"
    ));
    let [equal, two, angle] = sets.as_slice() else {
        panic!("three sets: {sets:#?}")
    };
    assert_eq!(equal["size"]["kind"], "distance", "{equal}");
    assert_size(&ir, two, "distances", distances(1.0, 2.0), false);
    let thirty_degrees = std::f64::consts::FRAC_PI_6;
    let fields = [("distance", 2.0), ("angle", thirty_degrees)];
    assert_size(&ir, angle, "distance_angle", fields, false);
}

#[test]
fn a_chamfer_of_an_oblique_edge_keeps_its_stored_angle() {
    for bytes in [
        &include_bytes!("../../../../corpus/f3d/chamfer_angle_acute_edge.f3d")[..],
        &include_bytes!("../../../../corpus/f3d/chamfer_angle_obtuse_edge.f3d")[..],
    ] {
        let (ir, sets) = chamfer(bytes);
        let fields = [("distance", 2.0), ("angle", std::f64::consts::FRAC_PI_6)];
        assert_size(&ir, &sets[0], "distance_angle", fields, false);
    }
}
