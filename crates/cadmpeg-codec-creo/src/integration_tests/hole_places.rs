// SPDX-License-Identifier: Apache-2.0
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::HolePositions;
use cadmpeg_ir::math::Vector3;

#[test]
fn nist_ctc_01_definition_frames_reach_the_written_hole_positions() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/nist-pmi/creo/nist_ctc_01_asme1_rd_cr10030.prt.5");
    let bytes = std::fs::read(path).expect("read corpus part");
    let result = super::decode(bytes);
    for (key, expected, direction) in [
        (333, [-160., 45., 0.], [0., 0., -1.]),
        (406, [-160., -45., 0.], [0., 0., -1.]),
        (407, [160., -45., 0.], [0., 0., -1.]),
        (408, [160., 45., 0.], [0., 0., -1.]),
        (2078, [-30., -125., -25.], [0., 1., 0.]),
        (2108, [30., -125., -25.], [0., 1., 0.]),
    ] {
        let id = format!("creo:model:feature#{key}");
        let feature = result
            .ir()
            .design
            .features
            .iter()
            .find(|feature| feature.id.as_str() == id)
            .expect("hole in the model");
        let FeatureOperation::Hole(hole) = &feature.definition.operation else {
            panic!("hole operation");
        };
        let HolePositions::Placed(positions) = &hole.positions else {
            panic!("placed hole");
        };
        let [position] = positions.as_slice() else {
            panic!("one hole position");
        };
        let found: [f64; 3] = position.resolved.expect("stored start").get().into();
        assert!(found
            .into_iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() <= 1.0e-9));
        let found: [f64; 3] = Vector3::from(
            hole.direction
                .as_ref()
                .and_then(|direction| direction.resolved)
                .expect("stored sense"),
        )
        .into();
        assert!(found
            .into_iter()
            .zip(direction)
            .all(|(a, b)| (a - b).abs() <= 1.0e-9));
    }
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::FeatureHoleDirectionAssumed.kind()));
}
