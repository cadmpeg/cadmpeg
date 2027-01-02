// SPDX-License-Identifier: Apache-2.0
//! Source-adjacent parameter boundaries of consolidated A5 surfaces.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::families::chart_curve::{ChartLine, LineRecord};
use crate::wire::compact_unsigned::CompactUnsigned;
use crate::wire::records::{
    records_are_contiguous, ConsolidatedFamily, ConsolidatedFrameWidth, ConsolidatedRecord,
    WidthCodedToken,
};
use serde::{Deserialize, Serialize};

const AXIS_DIRECTION_TOLERANCE: f64 = 1.0e-12;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ChartAxis {
    U,
    V,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartSide {
    pub(crate) pos: usize,
    pub(crate) source_offset: usize,
    pub(crate) operand: CompactUnsigned,
    pub(crate) axis: ChartAxis,
    pub(crate) fixed: f64,
    pub(crate) interval: [f64; 2],
    pub(crate) reverse_interval: Option<[f64; 2]>,
    pub(crate) line: ChartLine,
}

#[derive(Debug, Clone)]
pub(crate) struct A5ChartBoundary {
    pub(crate) carrier_pos: usize,
    pub(crate) source_index: usize,
    pub(crate) source_offset: usize,
    pub(crate) bounds: [[f64; 2]; 2],
    pub(crate) sides: [ChartSide; 4],
}

/// The charts, and the offsets of the carriers with four chart sides that do not
/// read as a bounded rectangle.
pub(crate) fn a5_chart_boundaries(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> (Vec<A5ChartBoundary>, Vec<usize>) {
    let mut charts = Vec::new();
    let mut unread = Vec::new();
    for window in records.windows(5) {
        let [carrier, a, b, c, d] = window else {
            continue;
        };
        let sides = [a, b, c, d];
        if carrier.family() != ConsolidatedFamily::A
            || carrier.class() != 0x34
            || sides
                .iter()
                .any(|side| side.family() != ConsolidatedFamily::B || side.class() != 0x18)
            || !records_are_contiguous(window)
        {
            continue;
        }
        match chart(data, carrier, sides) {
            Some(chart) => charts.push(chart),
            None => unread.push(carrier.byte_offset()),
        }
    }
    (charts, unread)
}

fn chart(
    data: &[u8],
    carrier: &ConsolidatedRecord,
    records: [&ConsolidatedRecord; 4],
) -> Option<A5ChartBoundary> {
    let mut parsed = Vec::new();
    let mut operand = 0;
    for record in records {
        operand = side_operand(operand, record.width(), record.header_token())?;
        parsed.push(chart_side(data, record, operand)?);
    }
    let sides: [ChartSide; 4] = parsed.try_into().ok()?;
    let bounds = chart_bounds(&sides)?;
    Some(A5ChartBoundary {
        carrier_pos: carrier.byte_offset(),
        source_index: carrier.source_index(),
        source_offset: carrier.source_range().start,
        bounds,
        sides,
    })
}

/// The operand of a chart side: the operand of the side before it plus the
/// positive compact increment in the header of this side.
pub(crate) fn side_operand(
    previous: u32,
    width: ConsolidatedFrameWidth,
    header_token: u32,
) -> Option<u32> {
    let increment = WidthCodedToken::new(width, header_token)
        .ok()?
        .compact_operand()?
        .value();
    previous.checked_add(increment).filter(|_| increment != 0)
}

fn chart_side(data: &[u8], record: &ConsolidatedRecord, expected: u32) -> Option<ChartSide> {
    let mut side =
        chart_side_payload(data.get(record.payload()?)?, record.byte_offset(), expected)?;
    side.source_offset = record.source_range().start;
    Some(side)
}

pub(crate) fn chart_side_payload(bytes: &[u8], pos: usize, expected: u32) -> Option<ChartSide> {
    let mut at = 0;
    let operand = CompactUnsigned::read(bytes, &mut at)?;
    if operand.value() != expected {
        return None;
    }
    let line = LineRecord::read(bytes.get(at..)?)?.line();
    let ChartLine {
        parameter_range: range,
        origin,
        direction,
        sign_ambiguous,
    } = line;
    let along = |axis: usize, other: usize| {
        direction[other].abs() <= AXIS_DIRECTION_TOLERANCE
            && (direction[axis].abs() - 1.0).abs() <= AXIS_DIRECTION_TOLERANCE
    };
    let (axis, varying, fixed_axis) = if along(1, 0) {
        (ChartAxis::U, 1, 0)
    } else if along(0, 1) {
        (ChartAxis::V, 0, 1)
    } else {
        return None;
    };
    let interval = |sign: f64| {
        let [a, b] = range.map(|t| origin[varying] + sign * t);
        [a.min(b), a.max(b)]
    };
    let reverse_interval =
        (sign_ambiguous && range[0] != -range[1]).then(|| interval(-direction[varying]));
    let interval = interval(direction[varying]);
    let finite = |interval: [f64; 2]| interval.iter().all(|limit| limit.is_finite());
    (range[0] < range[1]
        && interval[0] < interval[1]
        && finite(interval)
        && reverse_interval.is_none_or(finite))
    .then_some(ChartSide {
        pos,
        source_offset: 0,
        operand,
        axis,
        fixed: origin[fixed_axis],
        interval,
        reverse_interval,
        line,
    })
}

pub(crate) fn chart_bounds(sides: &[ChartSide; 4]) -> Option<[[f64; 2]; 2]> {
    let mut fixed = [Vec::new(), Vec::new()];
    for side in sides {
        fixed[usize::from(side.axis == ChartAxis::V)].push(side.fixed);
    }
    let [[u0, u1], [v0, v1]] = [fixed[0].as_slice(), fixed[1].as_slice()] else {
        return None;
    };
    let bounds = [[u0.min(*u1), u0.max(*u1)], [v0.min(*v1), v0.max(*v1)]];
    if bounds.iter().any(|[lower, upper]| lower >= upper) {
        return None;
    }
    for side in sides {
        let [lower, upper] = bounds[usize::from(side.axis == ChartAxis::U)];
        let overlaps = |interval: [f64; 2]| interval[1] >= lower && interval[0] <= upper;
        if !overlaps(side.interval) && !side.reverse_interval.is_some_and(overlaps) {
            return None;
        }
    }
    Some(bounds)
}

#[cfg(test)]
mod tests {
    use super::a5_chart_boundaries;
    use crate::test_support::test_a5a8::a5_surface_stream;
    use crate::wire::records::{consolidated_records, consolidated_records_in_ranges};

    fn side(operand: u8, control: u8, scalars: &[f64]) -> Vec<u8> {
        let mut payload = vec![operand * 4 + 1, control];
        for value in scalars {
            payload.extend_from_slice(&value.to_le_bytes());
        }
        let mut frame = vec![
            0xb2,
            3,
            0x18,
            u8::try_from(payload.len()).expect("short side"),
            9,
        ];
        frame.extend(payload);
        frame
    }

    fn chart() -> (Vec<u8>, usize) {
        let mut bytes = a5_surface_stream();
        let split = bytes.len();
        bytes.extend(side(2, 0x15, &[1.0]));
        bytes.extend(side(4, 0x05, &[1.0, 1.0]));
        bytes.extend(side(6, 0x80, &[-0.5, 0.0, 0.5, 0.0]));
        bytes.extend(side(8, 0x00, &[-0.5, 0.5, 0.5, 1.0, -1.0, 0.0]));
        (bytes, split)
    }

    #[test]
    fn side_operands_follow_cumulative_header_values() {
        let (mut bytes, split) = chart();
        let records = consolidated_records(&bytes);
        for (record, (increment, operand)) in
            records[1..].iter().zip([(2, 2), (7, 9), (2, 11), (7, 18)])
        {
            let start = record.byte_offset();
            bytes[start + 4] = increment * 4 + 1;
            bytes[start + 5] = operand * 4 + 1;
        }
        let records = consolidated_records(&bytes);
        assert_eq!(a5_chart_boundaries(&bytes, &records).0.len(), 1);
        bytes[split + 4] = 1;
        let (charts, unread) = a5_chart_boundaries(&bytes, &consolidated_records(&bytes));
        assert!(charts.is_empty());
        assert_eq!(unread.len(), 1);
    }

    #[test]
    fn a_side_with_an_unknown_control_byte_counts_the_chart_as_unread() {
        let (mut bytes, split) = chart();
        // The frame header takes five bytes and the operand one.
        bytes[split + 6] = 0x7f;
        let (charts, unread) = a5_chart_boundaries(&bytes, &consolidated_records(&bytes));
        assert!(charts.is_empty());
        assert_eq!(unread.len(), 1);
    }

    #[test]
    fn a_decode_reports_a_chart_with_a_side_that_does_not_read() {
        let (mut bytes, split) = chart();
        bytes[split + 6] = 0x7f;
        let decoded = crate::test_support::decode_catpart(
            crate::test_support::test_container::standard_catpart_with_outer_body(bytes),
        );

        let unread = crate::loss::CatiaLossCode::GeometryA5ChartUnread.kind();
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|note| note.code == unread),
            "{:?}",
            decoded.report().losses
        );
    }

    #[test]
    fn a_chart_cannot_cross_a_source_boundary_or_a_frame_gap() {
        let (bytes, split) = chart();
        let records = consolidated_records_in_ranges(&bytes, [0..split, split..bytes.len()]);
        assert!(a5_chart_boundaries(&bytes, &records).0.is_empty());
        let mut gap = bytes;
        gap.insert(split, 0xff);
        assert!(a5_chart_boundaries(&gap, &consolidated_records(&gap))
            .0
            .is_empty());
    }
}
