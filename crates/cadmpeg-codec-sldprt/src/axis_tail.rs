// SPDX-License-Identifier: Apache-2.0
//! The seven numbers of a stored line or axis (sldprt.md §2): its length, its
//! start and its unit direction.

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::layout::revolution_line_reference_record_tail as record_tail;

/// How far the squared length of a stored direction can lie from one.
const EPS_UNIT_DIRECTION: f64 = 1e-9;

/// The segment that the tail of a line or axis reference states, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AxisTail {
    pub(crate) length: f64,
    pub(crate) point: [f64; 3],
    pub(crate) direction: [f64; 3],
}

impl AxisTail {
    /// The tail at `at`: a positive length, a finite point and a unit
    /// direction.
    pub(crate) fn at(bytes: &[u8], at: usize) -> Option<Self> {
        let at = |offset: usize| at.checked_add(offset);
        Some(Self {
            length: View::f64_le_at(bytes, at(record_tail::LENGTH)?)
                .filter(|length| length.is_finite() && *length > 0.0)?,
            point: triple(bytes, at(record_tail::POINT)?)?,
            direction: unit_direction(bytes, at(record_tail::DIRECTION)?)?,
        })
    }

    /// The start of the segment, in millimetres.
    pub(crate) fn origin(self) -> Option<FinitePoint3> {
        let [x, y, z] = self.point.map(|value| value * 1000.0);
        FinitePoint3::new(Point3::new(x, y, z))
    }

    /// The line of the segment, in millimetres.
    pub(crate) fn axis(self) -> Option<AxisValue> {
        Some(AxisValue {
            origin: self.origin()?,
            direction: UnitVector3::normalized(Vector3::from(self.direction))?,
        })
    }

    /// The tail that states `length`, a point and a direction.
    #[cfg(test)]
    pub(crate) fn of([length, x, y, z, along @ ..]: [f64; 7]) -> Self {
        Self {
            length,
            point: [x, y, z],
            direction: along,
        }
    }
}

/// The three numbers at `at`, where they are a direction of unit length.
pub(crate) fn unit_direction(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    let direction = triple(bytes, at)?;
    let square: f64 = direction.iter().map(|value| value * value).sum();
    ((square - 1.0).abs() <= EPS_UNIT_DIRECTION).then_some(direction)
}

/// The three finite numbers at `at`.
fn triple(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    let value = |index: usize| {
        View::f64_le_at(bytes, at.checked_add(8 * index)?).filter(|value| value.is_finite())
    };
    Some([value(0)?, value(1)?, value(2)?])
}

#[cfg(test)]
mod tests {
    use super::AxisTail;

    fn stored(values: [f64; 7]) -> Vec<u8> {
        let mut bytes = vec![0xff; 3];
        bytes.extend(values.iter().flat_map(|value| value.to_le_bytes()));
        bytes
    }

    #[test]
    fn a_tail_is_a_positive_length_a_point_and_a_unit_direction() {
        let values = [0.25, 1.0, -2.0, 3.0, 0.6, 0.0, -0.8];
        assert_eq!(AxisTail::at(&stored(values), 3), Some(AxisTail::of(values)));
        for (index, value) in [
            (0, 0.0),
            (0, -0.25),
            (0, f64::NAN),
            (2, f64::INFINITY),
            (4, 0.601),
        ] {
            let mut values = values;
            values[index] = value;
            assert_eq!(AxisTail::at(&stored(values), 3), None, "{index}: {value}");
        }
        let bytes = stored(values);
        assert_eq!(AxisTail::at(&bytes[..bytes.len() - 1], 3), None);
        assert_eq!(AxisTail::at(&bytes, usize::MAX - 4), None);
    }
}
