// SPDX-License-Identifier: Apache-2.0
//! Numbers as the records store them: f64 values, lengths in metres.

use crate::layout::mate_operand_head as layout;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;

/// The millimetres in a stored metre.
pub(crate) const NATIVE_TO_IR: f64 = 1000.0;
/// The factor from the millimetres of the model to stored metres.
pub(crate) const IR_TO_NATIVE: f64 = 0.001;

pub(crate) fn finite_f64(bytes: &[u8], at: usize) -> Option<f64> {
    View::f64_le_at(bytes, at).filter(|value| value.is_finite())
}

/// The three finite numbers at `at`.
pub(crate) fn triple(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    View::finite_f64s_le_at(bytes, at)
}

pub(crate) fn vector(bytes: &[u8], at: usize) -> Option<Vector3> {
    triple(bytes, at).map(Vector3::from)
}

/// The point at `at`, in millimetres.
pub(crate) fn point(bytes: &[u8], at: usize) -> Option<Point3> {
    millimetres(triple(bytes, at)?).map(FinitePoint3::get)
}

/// The point that `metres` states, in millimetres.
pub(crate) fn millimetres(metres: [f64; 3]) -> Option<FinitePoint3> {
    FinitePoint3::new(Point3::from(metres.map(|value| value * NATIVE_TO_IR)))
}

/// The alignment and the operand count of the mate operand-list head at the
/// start of `bytes` (`sldprt.md` §11.3): a u16 alignment, a flag byte of `0`
/// or `1`, two zero bytes, a u32 count of at least one and the first operand
/// index `0`.
pub(crate) fn mate_operand_head(bytes: &[u8]) -> Option<(u16, u32)> {
    let head = bytes.get(..layout::LEN)?;
    if *head.get(layout::FLAG)? > 1
        || head.get(layout::ZERO_PAIR..layout::COUNT)? != layout::ZERO_PAIR_VALUE
    {
        return None;
    }
    mate_operand_counts(head)
}

/// The alignment and entity count of a mate operand head, without the test of its flag bytes: a
/// zero u32 follows a non-zero count.
pub(crate) fn mate_operand_counts(bytes: &[u8]) -> Option<(u16, u32)> {
    let head = bytes.get(..layout::LEN)?;
    if View::u32_le_at(head, layout::ZERO)? != layout::ZERO_VALUE {
        return None;
    }
    let count = View::u32_le_at(head, layout::COUNT).filter(|count| *count != 0)?;
    Some((View::u16_le_at(head, layout::ALIGNMENT)?, count))
}
