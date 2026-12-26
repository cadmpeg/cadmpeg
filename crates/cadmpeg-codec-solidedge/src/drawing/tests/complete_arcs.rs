// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn an_arc_record_of_one_turn_is_the_complete_curve() {
    let mut raw = synthetic_conic(0x74, 1.0, ca::LEN);
    raw[cp::FLAG] = 1;
    raw[ca::START..ca::START + 8].copy_from_slice(&0.5f64.to_le_bytes());
    raw[ca::END..ca::END + 8].copy_from_slice(&(0.5 + std::f64::consts::TAU).to_le_bytes());
    let (_, entries) = curve_record(&raw).expect("one turn");
    assert!(matches!(
        entries[0].geometry,
        DrawingCurveGeometry::Circle { .. }
    ));
}
