// SPDX-License-Identifier: Apache-2.0
//! The point index of a 22-byte operand entry (§5.5).
#![allow(clippy::unwrap_used)]

use super::*;

const HOLE: u32 = 205;

/// A dimension whose entries hold `(curve, point index)`, with `reference` in
/// the word before the value.
fn indexed_dim(orientation: u8, operands: [(u32, u32); 2], value: f64, reference: u32) -> Vec<u8> {
    let entities = operands.map(|(entity, _)| (entity, 0));
    let mut body = older_dim((88, 22), 1, orientation, &entities, value);
    put_u32(&mut body, 92 + 18, operands[0].1);
    put_u32(&mut body, 92 + 22 + 18, operands[1].1);
    put_u32(&mut body, 92 + 2 * 22 + 8, reference);
    body
}

fn indexed(orientation: u8, operands: [(u32, u32); 2], value: f64) -> DecodeResult {
    older_doc(indexed_dim(orientation, operands, value, 0))
}

fn points_assumed(result: &DecodeResult) -> bool {
    charges(result, SolidEdgeLossCode::SketchDimensionPointsAssumed)
}

/// The flat line runs from (0, 0) to (10, 0) mm and the slanted line from
/// (0, 0) to (3, 4) mm. An axis distance starts at its lower point.
#[test]
fn the_indices_name_the_start_and_the_end_of_each_line() {
    use DefiningRole::{End, Start};
    use DistanceAxis::{Aligned, Horizontal, Vertical};
    let diagonal = 0.007_f64.hypot(0.004);
    for (orientation, operands, value, axis, first, second) in [
        (
            HORIZONTAL,
            [(FLAT, 0), (SLANTED, 1)],
            0.003,
            Horizontal,
            (FLAT, Start),
            (SLANTED, End),
        ),
        (
            VERTICAL,
            [(FLAT, 0), (SLANTED, 1)],
            0.004,
            Vertical,
            (FLAT, Start),
            (SLANTED, End),
        ),
        (
            ALIGNED,
            [(FLAT, 0), (SLANTED, 1)],
            0.005,
            Aligned,
            (FLAT, Start),
            (SLANTED, End),
        ),
        (
            HORIZONTAL,
            [(FLAT, 1), (SLANTED, 1)],
            0.007,
            Horizontal,
            (SLANTED, End),
            (FLAT, End),
        ),
        (
            VERTICAL,
            [(FLAT, 1), (SLANTED, 1)],
            0.004,
            Vertical,
            (FLAT, End),
            (SLANTED, End),
        ),
        (
            ALIGNED,
            [(FLAT, 1), (SLANTED, 1)],
            diagonal,
            Aligned,
            (FLAT, End),
            (SLANTED, End),
        ),
        (
            HORIZONTAL,
            [(FLAT, 1), (SLANTED, 0)],
            0.01,
            Horizontal,
            (SLANTED, Start),
            (FLAT, End),
        ),
        (
            HORIZONTAL,
            [(SLANTED, 1), (FLAT, 0)],
            0.003,
            Horizontal,
            (FLAT, Start),
            (SLANTED, End),
        ),
        (
            VERTICAL,
            [(SLANTED, 1), (FLAT, 0)],
            0.004,
            Vertical,
            (FLAT, Start),
            (SLANTED, End),
        ),
    ] {
        let result = indexed(orientation, operands, value);
        let (stated, length, [a, b]) = distance(&result);
        assert_eq!(stated, axis);
        assert!((length - value * 1000.0).abs() < 1e-9);
        assert_point(&result, a, first.0, &first.1);
        assert_point(&result, b, second.0, &second.1);
        assert!(!points_assumed(&result));
        assert!(charges(
            &result,
            SolidEdgeLossCode::SketchDimensionDrivingAssumed
        ));
        assert_checks(&result);
    }
}

/// Bit `0x01` at offset 17 selects an axis distance only in the form with the
/// count at 112.
#[test]
fn the_measure_flag_does_not_change_the_axis() {
    for (orientation, value, axis) in [
        (ALIGNED, 0.005, DistanceAxis::Aligned),
        (HORIZONTAL, 0.003, DistanceAxis::Horizontal),
    ] {
        let operands = [(FLAT, 0), (SLANTED, 1)];
        let mut dimension = indexed_dim(orientation, operands, value, 0);
        dimension[17 - 8] = 1;
        assert_eq!(distance(&older_doc(dimension)).0, axis);
    }
}

#[test]
fn a_value_that_fits_only_another_point_disagrees() {
    for (orientation, value) in [
        (ALIGNED, 0.005),
        (HORIZONTAL, 0.003),
        (VERTICAL, 0.004),
        (ALIGNED, 0.0061),
    ] {
        let result = indexed(orientation, [(FLAT, 0), (SLANTED, 0)], value);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
        assert!(!charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
    }
}

/// The hole position is at (5, 6) mm.
#[test]
fn the_index_zero_names_a_hole_position() {
    let document = |orientation, index, value| {
        let mut hole = vec![0_u8; 48 - 8];
        put_f64(&mut hole, 8, 0.005);
        put_f64(&mut hole, 16, 0.006);
        let operands = [(HOLE, index), (FLAT, 1)];
        decode(build_doc(
            &[FLAT, HOLE, DIMENSION],
            vec![
                (FLAT, "CLSID_JLine2d", line_body(0.0, 0.0, 0.01, 0.0)),
                (HOLE, "CLSID_JHole2d", hole),
                (
                    DIMENSION,
                    "CLSID_JDim",
                    indexed_dim(orientation, operands, value, 0),
                ),
            ],
        ))
    };
    let result = document(HORIZONTAL, 0, 0.005);
    let (axis, _, [a, b]) = distance(&result);
    assert_eq!(axis, DistanceAxis::Horizontal);
    assert_curve(a, HOLE);
    assert_point(&result, b, FLAT, &DefiningRole::End);
    assert_checks(&result);

    let result = document(VERTICAL, 0, 0.006);
    let (axis, _, [a, b]) = distance(&result);
    assert_eq!(axis, DistanceAxis::Vertical);
    assert_point(&result, a, FLAT, &DefiningRole::End);
    assert_curve(b, HOLE);

    let result = document(HORIZONTAL, 1, 0.005);
    assert!(charges(&result, SolidEdgeLossCode::SketchRelationsUnread));
    assert!(result.ir().design.sketch_constraints.is_empty());
}

/// The end of the flat line is 8 mm from the slanted line, and the end of the
/// slanted line is 4 mm from the flat line.
#[test]
fn a_reference_line_measures_to_the_indexed_point() {
    let state = |indices: [u32; 2], value, reference| {
        let operands = [(SLANTED, indices[0]), (FLAT, indices[1])];
        older_doc(indexed_dim(HORIZONTAL, operands, value, reference))
    };
    for (indices, value, line, point) in [
        ([0, 1], 0.008, SLANTED, FLAT),
        ([1, 0], 0.004, FLAT, SLANTED),
    ] {
        let result = state(indices, value, line);
        let (axis, length, [a, b]) = distance(&result);
        assert_eq!(axis, DistanceAxis::Aligned);
        assert!((length - value * 1000.0).abs() < 1e-9);
        assert_curve(a, line);
        assert_point(&result, b, point, &DefiningRole::End);
        assert_checks(&result);
    }
    let result = state([0, 0], 0.008, SLANTED);
    assert_refused(&result, SolidEdgeLossCode::SketchRelationDisagrees);
    let result = state([0, 1], 0.008, 999);
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

#[test]
fn whole_parallel_lines_precede_the_points_and_the_reference_line() {
    for (indices, reference) in [([0, 0], 0), ([1, 1], 0), ([0, 1], SLANTED), ([7, 2], 0)] {
        let operands = [(SLANTED, indices[0]), (PARALLEL, indices[1])];
        let result = older_doc(indexed_dim(ALIGNED, operands, 0.002, reference));
        let (_, _, [a, b]) = distance(&result);
        assert_curve(a, SLANTED);
        assert_curve(b, PARALLEL);
        assert!(!points_assumed(&result));
    }
}

#[test]
fn an_index_that_names_no_point_is_unread() {
    for (index, value) in [(3, 0.005), (7, 0.01), (u32::MAX, 0.0061)] {
        let result = indexed(ALIGNED, [(FLAT, 0), (SLANTED, index)], value);
        assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
        assert!(!charges(
            &result,
            SolidEdgeLossCode::SketchRelationDisagrees
        ));
    }
    let result = indexed(ALIGNED, [(SLANTED, 0), (SLANTED, 7)], 0.0061);
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
}

/// The stored end of the arc is at (40, 46) mm, and the middle of the flat line
/// at (5, 0) mm.
#[test]
fn the_index_two_reads_by_assumption_where_the_geometry_gives_the_value() {
    let result = indexed(HORIZONTAL, [(FLAT, 0), (ARC, 2)], 0.04);
    let (axis, _, [a, b]) = distance(&result);
    assert_eq!(axis, DistanceAxis::Horizontal);
    assert_point(&result, a, FLAT, &DefiningRole::Start);
    assert_point(&result, b, ARC, &DefiningRole::End);
    assert!(points_assumed(&result));
    assert_checks(&result);

    let result = indexed(HORIZONTAL, [(FLAT, 2), (SLANTED, 1)], 0.002);
    let constraints = &result.ir().design.sketch_constraints;
    let count = |test: fn(&SketchRelation<Planar>) -> bool| {
        constraints
            .iter()
            .filter(|constraint| test(&constraint.relation))
            .count()
    };
    assert_eq!(constraints.len(), 2);
    assert_eq!(
        count(|relation| matches!(relation, SketchRelation::Midpoint { .. })),
        1
    );
    assert_eq!(
        count(|relation| matches!(relation, SketchRelation::Distance { .. })),
        1
    );
    assert!(points_assumed(&result));
    assert_checks(&result);

    let result = indexed(HORIZONTAL, [(FLAT, 2), (SLANTED, 1)], 0.003);
    assert_refused(&result, SolidEdgeLossCode::SketchRelationsUnread);
    assert!(!points_assumed(&result));
}
