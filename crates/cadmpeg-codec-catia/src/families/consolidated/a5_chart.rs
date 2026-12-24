// SPDX-License-Identifier: Apache-2.0
//! Source-adjacent parameter boundaries of consolidated A5 surfaces.

use crate::families::chart_curve::{ChartLine, LineRecord};
use crate::wire::compact_unsigned::CompactUnsigned;
use crate::wire::records::{
    records_are_contiguous, ConsolidatedFamily, ConsolidatedRecord, WidthCodedToken,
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

pub(crate) fn a5_chart_boundaries(
    data: &[u8],
    records: &[ConsolidatedRecord],
) -> Vec<A5ChartBoundary> {
    records
        .windows(5)
        .filter_map(|window| {
            let [carrier, a, b, c, d] = window else {
                return None;
            };
            if carrier.family() != ConsolidatedFamily::A
                || carrier.class() != 0x34
                || !records_are_contiguous(window)
            {
                return None;
            }
            let sides = [a, b, c, d];
            let mut parsed = Vec::new();
            let mut operand = 0u32;
            for record in sides {
                if record.family() != ConsolidatedFamily::B || record.class() != 0x18 {
                    return None;
                }
                let increment = WidthCodedToken::new(record.width(), record.header_token())
                    .ok()?
                    .compact_operand()?
                    .value();
                if increment == 0 {
                    return None;
                }
                operand = operand.checked_add(increment)?;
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
        })
        .collect()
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
    let along = |axis: usize| {
        direction[1 - axis].abs() <= AXIS_DIRECTION_TOLERANCE
            && (direction[axis].abs() - 1.0).abs() <= AXIS_DIRECTION_TOLERANCE
    };
    let (axis, varying) = if along(1) {
        (ChartAxis::U, 1)
    } else if along(0) {
        (ChartAxis::V, 0)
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
        fixed: origin[1 - varying],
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
    fn adjacent_sides_define_chart_with_a_partial_boundary() {
        let (bytes, _) = chart();
        let records = consolidated_records(&bytes);
        let charts = a5_chart_boundaries(&bytes, &records);
        let [chart] = charts.as_slice() else {
            panic!("one source-adjacent chart");
        };
        assert_eq!(chart.carrier_pos, 0);
        assert_eq!(chart.source_index, 0);
        assert!(chart.sides.windows(2).all(|pair| pair[0].pos < pair[1].pos));
        for [lower, upper] in chart.bounds {
            assert!(lower.abs() < 1.0e-12);
            assert!((upper - 1.0).abs() < 1.0e-12);
        }
        assert!((chart.sides[2].interval[1] - 0.5).abs() < 1.0e-12);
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
        assert_eq!(a5_chart_boundaries(&bytes, &records).len(), 1);
        bytes[split + 4] = 1;
        assert!(a5_chart_boundaries(&bytes, &consolidated_records(&bytes)).is_empty());
    }

    #[test]
    fn a_chart_cannot_cross_a_source_boundary_or_a_frame_gap() {
        let (bytes, split) = chart();
        let records = consolidated_records_in_ranges(&bytes, [0..split, split..bytes.len()]);
        assert!(a5_chart_boundaries(&bytes, &records).is_empty());
        let mut gap = bytes;
        gap.insert(split, 0xff);
        assert!(a5_chart_boundaries(&gap, &consolidated_records(&gap)).is_empty());
    }

    #[test]
    fn chart_rejects_wrong_operand_and_diagonal_direction() {
        let (mut bytes, split) = chart();
        bytes[split + 5] = 13;
        assert!(a5_chart_boundaries(&bytes, &consolidated_records(&bytes)).is_empty());
        let mut bytes = a5_surface_stream();
        bytes.extend(side(2, 0x15, &[1.0]));
        bytes.extend(side(4, 0x05, &[1.0, 1.0]));
        bytes.extend(side(6, 0x08, &[-0.5, 0.5, 0.0, 0.6, 0.8]));
        bytes.extend(side(8, 0x06, &[1.0, 1.0]));
        assert!(a5_chart_boundaries(&bytes, &consolidated_records(&bytes)).is_empty());
    }
}
