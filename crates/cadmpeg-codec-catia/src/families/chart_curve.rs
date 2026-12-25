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
/// is the arc length when the direction of a line is unit.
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
        clockwise: bool,
    },
}

impl ChartCurve {
    pub(in crate::families) fn point(&self, arc_length: f64) -> [f64; 2] {
        match self.shape {
            ChartShape::Line { origin, direction } => {
                std::array::from_fn(|axis| direction[axis].mul_add(arc_length, origin[axis]))
            }
            ChartShape::Circle {
                center,
                radius,
                clockwise,
            } => {
                let angle = arc_length / radius;
                let (sine, cosine) = if clockwise { -angle } else { angle }.sin_cos();
                [
                    radius.mul_add(cosine, center[0]),
                    radius.mul_add(sine, center[1]),
                ]
            }
        }
    }

    /// The class-`18` line of the payload `tail` after the surface reference
    /// of an addressed record. A line that stores only its constant has an
    /// empty range.
    pub(in crate::families) fn addressed_line(tail: &[u8]) -> Option<Self> {
        Self::directed_line(LineRecord::read(tail)?)
    }

    /// The class-`18` line of the payload `tail` after the surface reference
    /// of an object record. Its direction can have any length.
    pub(in crate::families) fn object_line(tail: &[u8]) -> Option<Self> {
        let mut at = 0;
        let control = compact_int(tail, &mut at)?;
        let (scalars, count) = line_scalars(tail.get(at..)?)?;
        let line = LineRecord::wide(control, &scalars[..count])?.line();
        (line.direction != [0.0; 2]).then(|| line.into())
    }

    /// The line of a record that states its direction and a coordinate.
    fn directed_line(record: LineRecord) -> Option<Self> {
        match record {
            LineRecord::Directed { direction, .. } => {
                let norm = direction[0].hypot(direction[1]);
                ((norm - 1.0).abs() <= UNIT_DIRECTION_TOLERANCE).then_some(())?;
            }
            LineRecord::Constant {
                fields: [None, None, None],
                ..
            }
            | LineRecord::Axial { .. } => return None,
            LineRecord::Constant { .. } => {}
        }
        Some(record.line().into())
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
            false,
        )
    }

    /// The class-`19` circle of the payload `tail` after the surface reference
    /// of an object record: the center and its knot spans, the radius, the
    /// range, the sense, and the range origin.
    pub(in crate::families) fn object_circle(tail: &[u8]) -> Option<Self> {
        if tail.len() != 58 || tail[16..18] != [0x05, 0x05] {
            return None;
        }
        let [radius, start, end, sense, _] = read_f64_array::<5>(tail, 18)?;
        let clockwise = match sense.get() {
            1.0 => false,
            -1.0 => true,
            _ => return None,
        };
        Self::circle(
            read_f64_array::<2>(tail, 0)?,
            [radius, start, end],
            clockwise,
        )
    }

    fn circle(
        center: [FiniteReal; 2],
        [radius, start, end]: [FiniteReal; 3],
        clockwise: bool,
    ) -> Option<Self> {
        let radius = radius.get();
        PositiveLength::new(radius)?;
        Some(Self {
            shape: ChartShape::Circle {
                center: center.map(FiniteReal::get),
                radius,
                clockwise,
            },
            range: IncreasingParameterInterval::new([start.get(), end.get()])?.endpoints(),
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

/// A class-`18` record: a line in the chart of its support, by arc length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::families) enum LineRecord {
    /// A line at a constant coordinate.
    Constant {
        /// Chart axis of the constant: 0 for U, 1 for V.
        axis: usize,
        /// The constant and the two limits on the other axis. The control
        /// elides a field that is `None`.
        fields: [Option<f64>; 3],
    },
    /// The line `origin + t · direction` for `t` in `range`.
    Directed {
        origin: [f64; 2],
        direction: [f64; 2],
        range: [f64; 2],
    },
    /// A line along chart axis `axis`. The record does not state the sign of
    /// its direction.
    Axial {
        origin: [f64; 2],
        axis: usize,
        range: [f64; 2],
    },
}

impl LineRecord {
    /// The record of the payload `tail` after the support reference. A
    /// two-byte control stores every scalar.
    pub(in crate::families) fn read(tail: &[u8]) -> Option<Self> {
        let (control, lane) = tail.split_at(tail.len() % 8);
        let (scalars, count) = line_scalars(lane)?;
        let scalars = &scalars[..count];
        match *control {
            [control] => Self::compact(control, scalars),
            [_, _] => Self::wide(View::u16_le_at(control, 0)?.into(), scalars),
            _ => None,
        }
    }

    /// The record of a one-byte `control`, which can elide scalars.
    pub(in crate::families) fn compact(control: u8, scalars: &[f64]) -> Option<Self> {
        const FIXED: u8 = 0x10;
        const FIRST: u8 = 0x04;
        const LAST: u8 = 0x08;
        let axial = |axis, origin, range| Self::Axial {
            origin,
            axis,
            range,
        };
        let record = match (control, scalars) {
            (0x00, &[first, last, u, v, along_u, along_v]) => Self::Directed {
                origin: [u, v],
                direction: [along_u, along_v],
                range: [first, last],
            },
            (0x08, &[first, u, v, along_u, along_v]) => Self::Directed {
                origin: [u, v],
                direction: [along_u, along_v],
                range: [first, -first],
            },
            (0x40, &[first, last, u, v]) => axial(1, [u, v], [first, last]),
            (0x48, &[first, u, v]) => axial(1, [u, v], [first, -first]),
            (0x80, &[first, last, u, v]) => axial(0, [u, v], [first, last]),
            (0x88, &[first, u, v]) => axial(0, [u, v], [first, -first]),
            _ => {
                let axis = match control & !(FIXED | FIRST | LAST) {
                    1 => 0,
                    2 => 1,
                    _ => return None,
                };
                let mut stored = scalars.iter().copied();
                let mut fields = [None; 3];
                for (field, bit) in fields.iter_mut().zip([FIXED, FIRST, LAST]) {
                    if control & bit == 0 {
                        *field = Some(stored.next()?);
                    }
                }
                return stored
                    .next()
                    .is_none()
                    .then_some(Self::Constant { axis, fields });
            }
        };
        let [first, last] = record.line().parameter_range;
        (first < last).then_some(record)
    }

    /// The record of a `control` that elides no scalar.
    pub(in crate::families) fn wide(control: u32, scalars: &[f64]) -> Option<Self> {
        match (control, scalars) {
            (0, &[u, v, along_u, along_v, first, last]) => Some(Self::Directed {
                origin: [u, v],
                direction: [along_u, along_v],
                range: [first, last],
            }),
            (1 | 2, &[fixed, first, last]) => Some(Self::Constant {
                axis: usize::from(control == 2),
                fields: [Some(fixed), Some(first), Some(last)],
            }),
            _ => None,
        }
    }

    /// The line with zero for each elided field, and in the direction of the
    /// axis when the record does not state the sign.
    pub(in crate::families) fn line(&self) -> ChartLine {
        let on_axis = |axis: usize, value| {
            let mut point = [0.0; 2];
            point[axis] = value;
            point
        };
        let (origin, direction, parameter_range) = match *self {
            Self::Constant { axis, fields } => {
                let [fixed, first, last] = fields.map(|field| field.unwrap_or(0.0));
                (on_axis(axis, fixed), on_axis(1 - axis, 1.0), [first, last])
            }
            Self::Directed {
                origin,
                direction,
                range,
            } => (origin, direction, range),
            Self::Axial {
                origin,
                axis,
                range,
            } => (origin, on_axis(axis, 1.0), range),
        };
        ChartLine {
            parameter_range,
            origin,
            direction,
            sign_ambiguous: matches!(self, Self::Axial { .. }),
        }
    }

    /// The points of [`Self::line`] at both limits.
    pub(in crate::families) fn ends(&self) -> [[f64; 2]; 2] {
        let curve = ChartCurve::from(self.line());
        curve.range.map(|t| curve.point(t))
    }
}

/// The line `origin + t · direction` for `t` in `parameter_range`.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChartLine {
    pub(crate) parameter_range: [f64; 2],
    pub(crate) origin: [f64; 2],
    pub(crate) direction: [f64; 2],
    /// Whether the line can run against `direction`.
    pub(crate) sign_ambiguous: bool,
}

impl ChartLine {
    /// The line, and the line against `direction` if the sign is ambiguous.
    pub(in crate::families) fn readings(self) -> impl Iterator<Item = ChartCurve> {
        let along = ChartCurve::from(self);
        let against = ChartCurve::from(Self {
            direction: self.direction.map(|component| -component),
            ..self
        });
        std::iter::once(along).chain(self.sign_ambiguous.then_some(against))
    }
}

impl From<ChartLine> for ChartCurve {
    fn from(line: ChartLine) -> Self {
        Self {
            shape: ChartShape::Line {
                origin: line.origin,
                direction: line.direction,
            },
            range: line.parameter_range,
        }
    }
}

/// The scalars that fill the lane of a class-`18` record, and their count.
fn line_scalars(lane: &[u8]) -> Option<([f64; 6], usize)> {
    let count = lane.len() / 8;
    let mut scalars = [0.0; 6];
    for (index, scalar) in scalars.get_mut(..count)?.iter_mut().enumerate() {
        *scalar = f64_le(lane, 8 * index)?.get();
    }
    (lane.len() == 8 * count).then_some((scalars, count))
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
    use super::{ChartCurve, ChartShape, LineRecord};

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
    fn a_wide_record_states_every_scalar() {
        let wide = |control: u8, scalars: &[f64]| {
            let line = LineRecord::read(&bytes(&[control, 0], scalars)).expect("wide line");
            (line.ends(), line.line().parameter_range)
        };
        assert_eq!(
            wide(2, &[2.0, 0.0, 4.0]),
            ([[0.0, 2.0], [4.0, 2.0]], [0.0, 4.0])
        );
        assert_eq!(
            wide(1, &[3.0, -1.0, 5.0]),
            ([[3.0, -1.0], [3.0, 5.0]], [-1.0, 5.0])
        );
        let (ends, range) = wide(0, &[1.0, 2.0, 0.6, 0.8, 0.0, 5.0]);
        assert!((ends[1][0] - 4.0).abs() < 1e-12);
        assert!((ends[1][1] - 6.0).abs() < 1e-12);
        assert_eq!(range, [0.0, 5.0]);
    }

    #[test]
    fn an_axial_record_states_no_direction_sign() {
        let axial = |axis, range| {
            Some(LineRecord::Axial {
                origin: [1.0, 2.0],
                axis,
                range,
            })
        };
        let read = |control: u8, scalars: &[f64]| LineRecord::read(&bytes(&[control], scalars));
        assert_eq!(read(0x48, &[-4.0, 1.0, 2.0]), axial(1, [-4.0, 4.0]));
        assert_eq!(read(0x88, &[-4.0, 1.0, 2.0]), axial(0, [-4.0, 4.0]));
        assert_eq!(read(0x40, &[-4.0, 3.0, 1.0, 2.0]), axial(1, [-4.0, 3.0]));
        assert_eq!(read(0x80, &[-4.0, 3.0, 1.0, 2.0]), axial(0, [-4.0, 3.0]));
        assert_eq!(read(0x48, &[4.0, 1.0, 2.0]), None);
        assert_eq!(line(&[0x48], &[-4.0, 1.0, 2.0]), None);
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
        let clockwise = ChartCurve::object_circle(&object(-1.0)).expect("clockwise circle");
        let [u, v] = clockwise.point(2.0 * std::f64::consts::PI);
        assert!((u - 1.0).abs() < 1.0e-12 && (v + 2.0).abs() < 1.0e-12);
        assert_eq!(ChartCurve::object_circle(&object(0.5)), None);
    }

    #[test]
    fn an_object_line_has_a_direction_of_any_length() {
        let directed = |direction: [f64; 2]| {
            ChartCurve::object_line(&bytes(
                &[0x01],
                &[2.0, 3.0, direction[0], direction[1], 1.0, 5.0],
            ))
        };
        let line = directed([4.0, -2.0]).expect("line");
        assert_eq!(line.point(5.0), [22.0, -7.0]);
        assert_eq!(directed([0.0, 0.0]), None);
    }
}
