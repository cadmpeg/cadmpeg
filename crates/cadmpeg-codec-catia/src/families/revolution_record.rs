// SPDX-License-Identifier: Apache-2.0
//! The class-`2d` surface of revolution record of the B family and the
//! class-`0f` spatial circle record (`docs/formats/catia.md` §5.15).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::View;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;

use crate::checked::{
    ExactDeviation, ExactHypotUnitVector3, ExactUnitVector3, SquaredLength, UnitFrame3,
};
use crate::families::knot_lane::limit_ordinals;
use crate::wire::bytes::read_f64_array;

/// The smallest span of a turn that sweeps a surface.
const MIN_TURN_SPAN_RAD: f64 = 1.0e-9;
/// The allowance of a stored angular bound past a full turn or past a pole.
pub(crate) const ANGULAR_BOUND_TOLERANCE_RAD: f64 = 1.0e-6;

/// Whether the stored angular `bounds` sweep more than nothing and at most one
/// full turn.
pub(in crate::families) fn is_turn(bounds: [f64; 2], angular_scale: f64) -> bool {
    let span = (bounds[1] - bounds[0]) / angular_scale;
    span > MIN_TURN_SPAN_RAD && span <= std::f64::consts::TAU + ANGULAR_BOUND_TOLERANCE_RAD
}

/// The bytes that follow the profile reference of the compact layout.
pub(in crate::families) const COMPACT_REVOLUTION_LEN: usize = 171;

/// A class-`2d` record in its compact or wide layout, after the profile
/// reference, which each family writes in its own reference encoding.
pub(in crate::families) struct RevolutionRecord {
    pub(in crate::families) origin: Point3,
    pub(in crate::families) frame: UnitFrame3<ExactDeviation, SquaredLength>,
    pub(in crate::families) axis: ExactUnitVector3,
    pub(in crate::families) angular_bounds: [f64; 2],
    /// Offsets from the knots that `ordinals` select, or arc lengths on a
    /// profile without knots.
    pub(in crate::families) profile_bounds: [f64; 2],
    /// The knot ordinals that the profile limits count from.
    pub(in crate::families) ordinals: [u32; 2],
    pub(in crate::families) angular_scale: f64,
    pub(in crate::families) mean_angle: f64,
}

impl RevolutionRecord {
    /// Reads the record from the byte `at`, which follows the profile
    /// reference.
    pub(in crate::families) fn read(payload: &[u8], at: usize) -> Option<Self> {
        let values = read_f64_array::<16>(payload, at)?.map(cadmpeg_ir::scalar::FiniteReal::get);
        let mut view = View::over_retained(payload.get(at.checked_add(128)?..)?);
        let [ox, oy, oz, xx, xy, xz, yx, yy, yz, ax, ay, az, lo, hi, first, last] = values;
        let dir_x = ExactUnitVector3::new([xx, xy, xz])?;
        let dir_y = ExactUnitVector3::new([yx, yy, yz])?;
        let axis = ExactUnitVector3::new([ax, ay, az])?;
        let frame = UnitFrame3::right_handed(dir_x, dir_y, axis)?;
        let angular_bounds = IncreasingParameterInterval::new([lo, hi])?.endpoints();
        // Two ordinals come before four scalars, a flag, and the mean angle.
        // The flag has the width of a compact or `u32le` value.
        let wide = view.remaining() == 52;
        let ordinal_len = if wide {
            8
        } else {
            view.remaining().checked_sub(41)?
        };
        let ordinals = limit_ordinals(view.take(ordinal_len)?)?;
        let angular_scale = view.f64_le()?;
        let units = [view.f64_le()?, view.f64_le()?, view.f64_le()?];
        let flag_is_valid = if wide {
            view.u32_le()? <= 1
        } else {
            view.u8()? == 0x01
        };
        let mean_angle = view.f64_le()?;
        (units.map(f64::to_bits) == [1.0_f64, 1.0, 0.0].map(f64::to_bits)
            && flag_is_valid
            && angular_scale.is_finite()
            && angular_scale > 0.0
            && mean_angle.is_finite())
        .then_some(Self {
            origin: Point3::new(ox, oy, oz),
            frame,
            axis,
            angular_bounds,
            profile_bounds: [first, last],
            ordinals,
            angular_scale,
            mean_angle,
        })
    }
}

/// A 112-byte circle in model space, whose parameter is arc length.
pub(in crate::families) struct SpatialCircle {
    pub(in crate::families) center: Point3,
    pub(in crate::families) x: ExactHypotUnitVector3,
    pub(in crate::families) y: ExactHypotUnitVector3,
    pub(in crate::families) radius: f64,
    pub(in crate::families) range: [f64; 2],
    pub(in crate::families) shift: cadmpeg_ir::scalar::FiniteReal,
}

impl SpatialCircle {
    pub(in crate::families) fn read(payload: &[u8]) -> Option<Self> {
        if payload.len() != 112 {
            return None;
        }
        let values = read_f64_array::<14>(payload, 0)?;
        let shift = values[13];
        let [cx, cy, cz, xx, xy, xz, yx, yy, yz, radius, lo, hi, scale, _] =
            values.map(cadmpeg_ir::scalar::FiniteReal::get);
        if scale.to_bits() != 1.0_f64.to_bits() || radius <= 0.0 {
            return None;
        }
        Some(Self {
            center: Point3::new(cx, cy, cz),
            x: ExactHypotUnitVector3::new([xx, xy, xz])?,
            y: ExactHypotUnitVector3::new([yx, yy, yz])?,
            radius,
            range: IncreasingParameterInterval::new([lo, hi])?.endpoints(),
            shift,
        })
    }
}
