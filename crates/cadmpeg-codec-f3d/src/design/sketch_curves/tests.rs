// SPDX-License-Identifier: Apache-2.0
use super::{CurveName, SketchCurveIndex};
use crate::records::sketch_geometry::SketchCurveIdentity;
use crate::test_support::region_selection::{fixture_with_pieces, line, sketch_placement};

const STREAM: &str = "f3d:Design/BulkStream.dat";

/// Curve records of the Sketch 42 with these primary and secondary numbers.
fn curves(names: &[(u64, u64)]) -> Vec<SketchCurveIdentity> {
    let geometry = vec![line((0.0, 0.0), (1.0, 0.0)); names.len()];
    let (_, _, mut curves, _) = fixture_with_pieces(geometry, &[], &[]);
    for (curve, (primary, secondary)) in curves.iter_mut().zip(names) {
        curve.primary_id = std::num::NonZeroU64::new(*primary).unwrap();
        curve.secondary_id = *secondary;
    }
    curves
}

fn record(curve: Option<&SketchCurveIdentity>) -> Option<u32> {
    curve.map(|curve| curve.record_index)
}

#[test]
fn a_name_without_a_secondary_number_takes_the_only_curve_with_its_primary_number() {
    let curves = curves(&[(5, 0), (6, 1), (6, 2)]);
    let index = SketchCurveIndex::new(&curves);
    for (primary, secondary, expected) in [
        (5, 0, Some(1)),
        (5, 3, None),
        (6, 0, None),
        (6, 2, Some(3)),
        (7, 0, None),
    ] {
        let name = CurveName::of_entry(STREAM, 42, primary, secondary);
        assert_eq!(record(index.sole(name)), expected, "{name:?}");
        assert_eq!(record(name.sole_of(&curves)), expected, "{name:?}");
    }
}

#[test]
fn a_name_belongs_to_one_sketch_of_one_stream() {
    let curves = curves(&[(5, 0)]);
    let index = SketchCurveIndex::new(&curves);
    for (stream, owner) in [(STREAM, 41), ("f3d:Other/BulkStream.dat", 42)] {
        let name = CurveName::of_entry(stream, owner, 5, 0);
        assert_eq!(record(index.sole(name)), None);
        assert_eq!(record(name.sole_of(&curves)), None);
    }
}

#[test]
fn curves_that_share_both_numbers_give_entities_by_their_records() {
    let curves = curves(&[(6, 1), (6, 1), (6, 2)]);
    let index = SketchCurveIndex::new(&curves);
    let sketch = crate::record_ids::neutral_sketch_id(&sketch_placement());
    let entities = curves
        .iter()
        .map(|curve| index.entity_id(&sketch, curve))
        .collect::<Vec<_>>();
    assert_eq!(
        entities,
        [
            crate::ids::neutral_sketch_record_id(&sketch, 1),
            crate::ids::neutral_sketch_record_id(&sketch, 2),
            crate::ids::neutral_sketch_curve_id(&sketch, 6, 2),
        ]
    );
}
