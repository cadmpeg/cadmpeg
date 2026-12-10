// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};

#[test]
fn polycurve_states_continuity_where_adjacent_pieces_meet() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    let children = [
        (
            support::LINE_CLASS,
            support::line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([1.0, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([1.0, 1.5, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let bytes = support::archive(&[support::object_record(
        4,
        support::POLYCURVE_CLASS,
        &support::polycurve_payload(&[0.0, 1.0, 2.0, 3.0], &children),
    )]);
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
            CompositeCurveTransition::Continuous,
        ]
    );
}

#[test]
fn polycurve_tests_continuity_on_file_unit_coordinates() {
    use crate::test_support::test_archive as support;
    use cadmpeg_ir::geometry::CompositeCurveTransition;

    // In inches the pieces meet 2^-33 apart, within the 2^-32 absolute
    // coincidence tolerance; in millimetres they are 25.4 times as far.
    let join = 1.0 + 2.0_f64.powi(-33);
    let children = [
        (
            support::LINE_CLASS,
            support::line_payload([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0]),
        ),
        (
            support::LINE_CLASS,
            support::line_payload([join, 0.0, 0.0], [1.0, 1.0, 0.0], [0.0, 1.0]),
        ),
    ];
    let inches = 8;
    let bytes = support::archive_unit(
        inches,
        &[support::object_record(
            4,
            support::POLYCURVE_CLASS,
            &support::polycurve_payload(&[0.0, 1.0, 2.0], &children),
        )],
    );
    assert_eq!(
        composite_transitions(bytes),
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
        ]
    );
}

/// The segment transitions of the composite curve that `bytes` decodes to.
fn composite_transitions(bytes: Vec<u8>) -> Vec<cadmpeg_ir::geometry::CompositeCurveTransition> {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let decoded = crate::RhinoCodec
        .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
        .expect("the polycurve archive decodes");
    decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => Some(
                segments
                    .iter()
                    .map(|segment| segment.transition)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .expect("the polycurve decodes to a composite curve")
}
