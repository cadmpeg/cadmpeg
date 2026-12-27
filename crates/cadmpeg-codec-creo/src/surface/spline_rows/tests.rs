// SPDX-License-Identifier: Apache-2.0

use super::super::BoundaryType;
use super::*;

use crate::test_support::spline_rows::body;

const TWO: [f64; 2] = [0.0, 1.0];
const THREE: [f64; 3] = [0.0, 0.5, 1.0];
const EXTENTS: Extents = [4, 4, 4, 4, 2, 2];

fn read(bytes: &[u8], previous: Option<Extents>) -> Option<(SplineRow, Extents)> {
    read_row(bytes, previous).expect("grid validation")
}

#[test]
fn stored_extents_define_named_and_positional_grids() {
    for named in [false, true] {
        let bytes = body(named, [true; 6], &TWO, &THREE);
        let (row, extents) = read(&bytes, None).expect("complete grid");
        assert_eq!(row.named, named);
        assert!(!row.inherited_extents);
        assert_eq!(extents, [6, 6, 4, 4, 2, 3]);
        assert_eq!(
            row.grid.points(),
            &[
                [0.0, 0.0, 0.0],
                [0.0, 0.5, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 0.0, 0.0],
                [1.0, 0.5, 0.0],
                [1.0, 1.0, 0.0]
            ]
        );
        assert_eq!(row.grid.u_parameters(), TWO);
        assert_eq!(row.grid.v_parameters(), THREE);
        for end in 0..bytes.len() {
            assert!(read(bytes.get(..end).expect("prefix"), None).is_none());
        }
    }
}

#[test]
fn omitted_extents_require_a_preceding_complete_row() {
    for stated in [[false; 6], [true, false, true, false, true, false]] {
        let bytes = body(false, stated, &TWO, &TWO);
        assert!(read(&bytes, None).is_none());
        let (row, extents) = read(&bytes, Some(EXTENTS)).expect("inherited grid");
        assert_eq!(extents, EXTENTS);
        assert!(row.inherited_extents);
        for end in 0..bytes.len() {
            assert!(read(bytes.get(..end).expect("prefix"), Some(EXTENTS)).is_none());
        }
    }
    let bytes = body(false, [true, true, false, false, false, true], &TWO, &THREE);
    let (_, extents) = read(&bytes, Some(EXTENTS)).expect("changed counts");
    assert_eq!(extents, [6, 6, 4, 4, 2, 3]);
    assert!(read(
        &body(
            false,
            [true, false, false, false, false, true],
            &TWO,
            &THREE
        ),
        Some(EXTENTS)
    )
    .is_none());
}

#[test]
fn inconsistent_counts_unordered_parameters_and_outside_points_are_refused() {
    for named in [false, true] {
        assert!(read(&body(named, [true; 6], &[1.0, 0.0], &TWO), None).is_none());
        assert!(read(&body(named, [true; 6], &TWO, &[0.0, 0.0]), None).is_none());
        assert!(read(&body(named, [true; 6], &TWO, &[0.0, 2.0]), None).is_none());
        let bytes = body(named, [true; 6], &TWO, &TWO);
        let marker = if named { 0xf9 } else { 0xfc };
        let at = bytes
            .iter()
            .position(|b| *b == marker)
            .expect("count marker");
        let mut impossible = bytes.clone();
        impossible.splice(at + 1..at + 2, [0xdf, 0xff, 0xff, 0xff, 0xff]);
        assert!(read(&impossible, None).is_none());
        let mut mismatch = bytes;
        *mismatch.get_mut(at + 1).expect("count") = 5;
        assert!(read(&mismatch, None).is_none());
    }
}

#[test]
fn extent_chain_stops_at_a_refused_row_and_restarts_with_stored_counts() {
    let mut payload = Vec::new();
    let mut rows = Vec::new();
    for (id, bytes) in [
        (1, body(true, [true; 6], &TWO, &TWO)),
        (2, body(false, [false; 6], &TWO, &TWO)),
        (3, body(false, [false; 6], &[1.0, 0.0], &TWO)),
        (4, body(false, [false; 6], &TWO, &TWO)),
        (5, body(false, [true; 6], &TWO, &TWO)),
    ] {
        rows.push(SurfaceRow {
            id: u32::from(id),
            kind: SurfaceKind::Spline,
            feature_id: 4,
            reversed: false,
            boundary_type: BoundaryType::Code00,
            next_surface: 0,
            offset: payload.len(),
        });
        payload.extend([id, 0x28, 4, 1, 0, 0]);
        payload.extend(bytes);
    }
    let complete =
        complete_rows(&payload, std::iter::once(0..payload.len()), &rows).expect("row walk");
    assert_eq!(
        rows.iter()
            .filter(|row| complete.get(&row.offset).is_some_and(Option::is_some))
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [1, 2, 5]
    );
    let split = rows.get(1).expect("second row").offset;
    let complete = complete_rows(
        &payload,
        [0..split, split..payload.len()].into_iter(),
        &rows,
    )
    .expect("frame walk");
    assert_eq!(
        rows.iter()
            .filter(|row| complete.get(&row.offset).is_some_and(Option::is_some))
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [1, 5]
    );
}

#[test]
fn scalar_lane_has_field_local_repeats_and_bounded_expansion() {
    use super::super::fillet::ScalarLane;
    for (bytes, expected) in [
        (vec![0x0b], vec![0.06]),
        (vec![0x0c], vec![0.1]),
        (
            vec![0x00, 0x0d, 1],
            vec![f64::from_bits(0.25_f64.to_bits() | 1)],
        ),
        (vec![0x12, 0xe6], vec![std::f64::consts::FRAC_PI_2; 4]),
        (vec![0x18, 0xe7, 127], vec![0.0; 128]),
    ] {
        let (values, end) = read_scalars_with(&bytes, 0, expected.len(), ScalarLane::SurfaceRow)
            .expect("scalar run");
        assert_eq!(values, expected);
        assert_eq!(end, bytes.len());
        for end in 0..bytes.len() {
            assert!(read_scalars_with(
                bytes.get(..end).expect("prefix"),
                0,
                expected.len(),
                ScalarLane::SurfaceRow
            )
            .is_none());
        }
    }
    for bytes in [
        &[0xe4][..],
        &[0x18, 0xe7, 0],
        &[0x18, 0xe7, 0x80, 0x80],
        &[0x18, 0xe6],
    ] {
        assert!(read_scalars_with(bytes, 0, 2, ScalarLane::SurfaceRow).is_none());
    }
    assert!(read_scalars_with(&[0x18], 0, usize::MAX, ScalarLane::SurfaceRow).is_none());
    assert!(read_scalars_with(&[0x0b], 0, 1, ScalarLane::Fillet).is_none());
}
