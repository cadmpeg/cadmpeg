// SPDX-License-Identifier: Apache-2.0
//! The seven numbers of a stored line or axis (sldprt.md §2): its length, its
//! start and its unit direction.

use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use crate::layout::revolution_line_reference_record_tail as record_tail;
use crate::stored::{finite_f64, millimetres, triple};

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
        let length = finite_f64(bytes, at.checked_add(record_tail::LENGTH)?)?;
        let point = triple(bytes, at.checked_add(record_tail::POINT)?)?;
        let direction = triple(bytes, at.checked_add(record_tail::DIRECTION)?)?;
        Self::from_values([
            length,
            point[0],
            point[1],
            point[2],
            direction[0],
            direction[1],
            direction[2],
        ])
    }

    /// The tail that has these seven values: a positive length, a finite point
    /// and a unit direction.
    pub(crate) fn from_values(values: [f64; 7]) -> Option<Self> {
        Self::from_values_checked(values, false)
    }

    /// Like [`Self::from_values`], also accepting `+0.0` length for an
    /// infinite axis that stores no finite segment.
    pub(crate) fn from_axis_values(values: [f64; 7]) -> Option<Self> {
        Self::from_values_checked(values, true)
    }

    fn from_values_checked(
        [length, px, py, pz, dx, dy, dz]: [f64; 7],
        allow_zero_length: bool,
    ) -> Option<Self> {
        let point = [px, py, pz];
        let valid_length = length.is_finite()
            && (length > 0.0 || (allow_zero_length && length == 0.0 && !length.is_sign_negative()));
        (valid_length && point.iter().all(|value| value.is_finite())).then_some(Self {
            length,
            point,
            direction: unit_direction_values([dx, dy, dz])?,
        })
    }

    /// The start of the segment, in millimetres.
    pub(crate) fn origin(self) -> Option<FinitePoint3> {
        millimetres(self.point)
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

/// `direction`, where its three numbers are finite and of unit length.
pub(crate) fn unit_direction_values(direction: [f64; 3]) -> Option<[f64; 3]> {
    unit_direction_within(direction, EPS_UNIT_DIRECTION)
}

/// `direction`, where its three numbers are finite and their squared length
/// lies within `tolerance` of one.
pub(crate) fn unit_direction_within(direction: [f64; 3], tolerance: f64) -> Option<[f64; 3]> {
    if !direction.iter().all(|value| value.is_finite()) {
        return None;
    }
    let square: f64 = direction.iter().map(|value| value * value).sum();
    ((square - 1.0).abs() <= tolerance).then_some(direction)
}

/// The three numbers at `at`, where they are a direction of unit length.
pub(crate) fn unit_direction(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    unit_direction_values(triple(bytes, at)?)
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
