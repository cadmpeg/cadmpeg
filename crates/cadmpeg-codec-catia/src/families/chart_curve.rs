// SPDX-License-Identifier: Apache-2.0
//! Lines and circles in the chart of a support surface: the class-`18` and
//! class-`19` records (`docs/formats/catia.md` §6.3 and §6.4).

use cadmpeg_core::decode::View;
use cadmpeg_ir::scalar::{FiniteReal, PositiveLength};
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::wire::bytes::{compact_int, f64_le, finite_f64_lane, read_f64_array};

/// Largest difference of the norm of a stored direction from one.
const UNIT_DIRECTION_TOLERANCE: f64 = 1.0e-9;

/// A curve in the chart of a surface, and its parameter range. The parameter
/// is the arc length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) struct ChartCurve {
    pub(in crate::families) shape: ChartShape,
    pub(in crate::families) range: [f64; 2],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) enum ChartShape {
    Line {
        origin: [f64; 2],
        direction: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        radius: f64,
    },
}

impl ChartCurve {
    pub(in crate::families) fn point(&self, arc_length: f64) -> [f64; 2] {
        match self.shape {
            ChartShape::Line { origin, direction } => {
                std::array::from_fn(|axis| direction[axis].mul_add(arc_length, origin[axis]))
            }
            ChartShape::Circle { center, radius } => {
                let (sine, cosine) = (arc_length / radius).sin_cos();
                [
                    radius.mul_add(cosine, center[0]),
                    radius.mul_add(sine, center[1]),
                ]
            }
        }
    }

    /// The class-`18` line of the payload `tail` after the surface reference
    /// of an addressed record. A two-byte control stores every scalar. A
    /// one-byte control can elide zeros. A line that stores only its constant
    /// has an empty range.
    pub(in crate::families) fn addressed_line(tail: &[u8]) -> Option<Self> {
        if tail.len() % 8 == 2 {
            let control = u32::from(View::u16_le_at(tail, 0)?);
            return Self::controlled_line(control, tail.get(2..)?);
        }
        let (&control, lane) = tail.split_first()?;
        let values = lane_values(lane)?;
        match (control, values.as_slice()) {
            (0x00, &[start, end, u, v, along_u, along_v]) if start < end => {
                Self::directed([u, v], [along_u, along_v], [start, end])
            }
            (0x08, &[start, u, v, along_u, along_v]) if start < 0.0 => {
                Self::directed([u, v], [along_u, along_v], [start, -start])
            }
            _ => {
                const FIXED: u8 = 0x10;
                const START: u8 = 0x04;
                const END: u8 = 0x08;
                const ELIDED: u8 = FIXED | START | END;
                if control & !(ELIDED | 3) != 0 || control & ELIDED == ELIDED {
                    return None;
                }
                let mut stored = values.iter().copied();
                let mut scalar = |bit| {
                    if control & bit == 0 {
                        stored.next()
                    } else {
                        Some(0.0)
                    }
                };
                let fixed = scalar(FIXED)?;
                let range = [scalar(START)?, scalar(END)?];
                stored.next().is_none().then_some(())?;
                Self::isoparametric(u32::from(control & 3), fixed, range)
            }
        }
    }

    /// The class-`18` line of the payload `tail` after the surface reference
    /// of an object record.
    pub(in crate::families) fn object_line(tail: &[u8]) -> Option<Self> {
        let mut at = 0;
        let control = compact_int(tail, &mut at)?;
        Self::controlled_line(control, tail.get(at..)?)
    }

    /// The line of a `control` that elides no scalar.
    fn controlled_line(control: u32, lane: &[u8]) -> Option<Self> {
        match (control, lane_values(lane)?.as_slice()) {
            (0, &[u, v, along_u, along_v, start, end]) => {
                Self::directed([u, v], [along_u, along_v], [start, end])
            }
            (control, &[fixed, start, end]) => Self::isoparametric(control, fixed, [start, end]),
            _ => None,
        }
    }

    fn directed(origin: [f64; 2], direction: [f64; 2], range: [f64; 2]) -> Option<Self> {
        let norm = direction[0].hypot(direction[1]);
        ((norm - 1.0).abs() <= UNIT_DIRECTION_TOLERANCE).then_some(Self {
            shape: ChartShape::Line { origin, direction },
            range,
        })
    }

    /// The line at the constant U `fixed` for control 1, or at the constant V
    /// for control 2.
    fn isoparametric(control: u32, fixed: f64, range: [f64; 2]) -> Option<Self> {
        let (origin, direction) = match control {
            1 => ([fixed, 0.0], [0.0, 1.0]),
            2 => ([0.0, fixed], [1.0, 0.0]),
            _ => return None,
        };
        Some(Self {
            shape: ChartShape::Line { origin, direction },
            range,
        })
    }

    /// The class-`19` circle of the payload `tail` after the surface reference
    /// of an addressed record: the center, the radius, the range, the byte
    /// one, and the range origin.
    pub(in crate::families) fn addressed_circle(tail: &[u8]) -> Option<Self> {
        if tail.len() != 49 || tail[40] != 0x01 {
            return None;
        }
        f64_le(tail, 41)?;
        Self::circle(
            read_f64_array::<2>(tail, 0)?,
            read_f64_array::<3>(tail, 16)?,
        )
    }

    /// The class-`19` circle of the payload `tail` after the surface reference
    /// of an object record: the center and its knot spans, the radius, the
    /// range, the sense, and the range origin.
    pub(in crate::families) fn object_circle(tail: &[u8]) -> Option<Self> {
        if tail.len() != 58 || tail[16..18] != [0x05, 0x05] || f64_le(tail, 42)?.get() != 1.0 {
            return None;
        }
        Self::circle(
            read_f64_array::<2>(tail, 0)?,
            read_f64_array::<3>(tail, 18)?,
        )
    }

    fn circle(center: [FiniteReal; 2], radii: [FiniteReal; 3]) -> Option<Self> {
        let [radius, start, end] = radii.map(FiniteReal::get);
        PositiveLength::new(radius)?;
        Some(Self {
            shape: ChartShape::Circle {
                center: center.map(FiniteReal::get),
                radius,
            },
            range: IncreasingParameterInterval::new([start, end])?.endpoints(),
        })
    }

    /// The part of the curve over `range`, and its increasing range. A
    /// decreasing range reverses a line.
    pub(in crate::families) fn increasing(self, range: [f64; 2]) -> (Self, [f64; 2]) {
        match self.shape {
            ChartShape::Line { origin, direction } if range[0] > range[1] => {
                let direction = direction.map(|component| -component);
                let range = range.map(|limit| -limit);
                let shape = ChartShape::Line { origin, direction };
                (Self { shape, range }, range)
            }
            _ => (self, range),
        }
    }
}

/// The scalars that fill `lane`.
pub(in crate::families) fn lane_values(lane: &[u8]) -> Option<Vec<f64>> {
    Some(
        finite_f64_lane(lane)?
            .into_iter()
            .map(FiniteReal::get)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::{ChartCurve, ChartShape};

    fn bytes(head: &[u8], scalars: &[f64]) -> Vec<u8> {
        let mut bytes = head.to_vec();
        bytes.extend(scalars.iter().flat_map(|value| value.to_le_bytes()));
        bytes
    }

    fn line(control: &[u8], scalars: &[f64]) -> Option<ChartCurve> {
        ChartCurve::addressed_line(&bytes(control, scalars))
    }

    fn stated(origin: [f64; 2], direction: [f64; 2], range: [f64; 2]) -> ChartCurve {
        ChartCurve {
            shape: ChartShape::Line { origin, direction },
            range,
        }
    }

    #[test]
    fn a_control_selects_the_constant_coordinate_and_the_elided_zeros() {
        let along_v = Some(stated([7.0, 0.0], [0.0, 1.0], [1.0, 2.0]));
        assert_eq!(line(&[0x01], &[7.0, 1.0, 2.0]), along_v);
        assert_eq!(line(&[1, 0], &[7.0, 1.0, 2.0]), along_v);
        assert_eq!(
            line(&[0x06], &[7.0, 2.0]),
            Some(stated([0.0, 7.0], [1.0, 0.0], [0.0, 2.0]))
        );
        assert_eq!(
            line(&[0x16], &[2.0]),
            Some(stated([0.0, 0.0], [1.0, 0.0], [0.0, 2.0]))
        );
        // The constant alone, and no scalar at all.
        assert_eq!(
            line(&[0x0d], &[7.0]),
            Some(stated([7.0, 0.0], [0.0, 1.0], [0.0, 0.0]))
        );
        assert_eq!(line(&[0x1d], &[]), None);
        assert_eq!(line(&[1, 0], &[7.0, 1.0, 2.0, 0.0]), None);
    }

    #[test]
    fn an_explicit_direction_has_the_field_order_of_its_control() {
        let oblique = |range| Some(stated([1.0, 2.0], [0.6, 0.8], range));
        assert_eq!(
            line(&[0, 0], &[1.0, 2.0, 0.6, 0.8, 0.0, 5.0]),
            oblique([0.0, 5.0])
        );
        assert_eq!(
            line(&[0x00], &[0.0, 5.0, 1.0, 2.0, 0.6, 0.8]),
            oblique([0.0, 5.0])
        );
        assert_eq!(
            line(&[0x08], &[-5.0, 1.0, 2.0, 0.6, 0.8]),
            oblique([-5.0, 5.0])
        );
        let along = stated([1.0, 2.0], [0.6, 0.8], [0.0, 5.0]);
        assert_eq!(along.point(5.0), [4.0, 6.0]);
        // A direction that is not unit, and limits that do not increase.
        assert_eq!(line(&[0, 0], &[1.0, 2.0, 0.6, 0.6, 0.0, 5.0]), None);
        assert_eq!(line(&[0x00], &[0.0, 5.0, 1.0, 2.0, 0.6, 0.6]), None);
        assert_eq!(line(&[0x08], &[-5.0, 1.0, 2.0, 0.6, 0.6]), None);
        assert_eq!(line(&[0x00], &[5.0, 0.0, 1.0, 2.0, 0.6, 0.8]), None);
        assert_eq!(line(&[0x08], &[5.0, 1.0, 2.0, 0.6, 0.8]), None);
    }

    #[test]
    fn a_decreasing_range_reverses_the_line() {
        let decreasing = line(&[1], &[3.0, 2.0, -1.0]).expect("line");
        let (line, range) = decreasing.increasing(decreasing.range);
        assert_eq!(range, [-2.0, 1.0]);
        assert_eq!(range.map(|t| line.point(t)), [[3.0, 2.0], [3.0, -1.0]]);
    }

    #[test]
    fn a_circle_runs_by_arc_length() {
        let addressed = |range: [f64; 2]| {
            let mut tail = bytes(&[], &[1.0, 2.0, 4.0, range[0], range[1]]);
            tail.push(1);
            bytes(&tail, &[0.0])
        };
        let object = |sense: f64| {
            let mut tail = bytes(&[], &[1.0, 2.0]);
            tail.extend([0x05, 0x05]);
            bytes(&tail, &[4.0, 0.0, 20.0, sense, 0.0])
        };
        for circle in [
            ChartCurve::addressed_circle(&addressed([0.0, 20.0])),
            ChartCurve::object_circle(&object(1.0)),
        ] {
            let circle = circle.expect("circle");
            assert_eq!(circle.range, [0.0, 20.0]);
            let [u, v] = circle.point(2.0 * std::f64::consts::PI);
            assert!((u - 1.0).abs() < 1.0e-12 && (v - 6.0).abs() < 1.0e-12);
        }
        assert_eq!(ChartCurve::addressed_circle(&addressed([20.0, 0.0])), None);
        assert_eq!(ChartCurve::object_circle(&object(-1.0)), None);
    }
}
