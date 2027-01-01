// SPDX-License-Identifier: Apache-2.0
//! Numbers as the records store them: f64 values, lengths in metres.

use crate::layout::component_vector_header as vector_header;
use crate::layout::identity_reference_header::MARKER_VALUE;
use crate::layout::mate_operand_head as layout;
use crate::layout::scale_tail;
use cadmpeg_core::decode::View;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FinitePoint3;

/// The millimetres in a stored metre.
pub(crate) const NATIVE_TO_IR: f64 = cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get();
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

/// The point a `moScale_c` object scales about, by its center word
/// (sldprt.md §2.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScaleCenter {
    Centroid,
    Origin,
}

impl ScaleCenter {
    pub(crate) fn from_word(word: u32) -> Option<Self> {
        match word {
            0 => Some(Self::Centroid),
            1 => Some(Self::Origin),
            _ => None,
        }
    }

    pub(crate) fn property(self) -> &'static str {
        match self {
            Self::Centroid => "Centroid",
            Self::Origin => "Origin",
        }
    }
}

/// The fixed part of a `moScale_c` tail, from its lead word.
pub(crate) struct ScaleFields {
    pub(crate) at: usize,
    pub(crate) lead: u32,
    pub(crate) factors: [f64; 3],
    pub(crate) center: ScaleCenter,
    pub(crate) bodies: u16,
}

/// The fixed part at `at`, when it has a center word and a zero u16. Its caller tests the lead
/// word and the factors.
pub(crate) fn fixed_tail(payload: &[u8], at: usize) -> Option<ScaleFields> {
    if at.checked_add(scale_tail::LEN)? > payload.len() {
        return None;
    }
    let lead = View::u32_le_at(payload, at)?;
    let factor = |index: usize| {
        let offset = scale_tail::FACTORS.checked_add(index.checked_mul(8)?)?;
        View::f64_le_at(payload, at.checked_add(offset)?)
    };
    let factors = [factor(0)?, factor(1)?, factor(2)?];
    let center = ScaleCenter::from_word(View::u32_le_at(
        payload,
        at.checked_add(scale_tail::CENTER)?,
    )?)?;
    if View::u16_le_at(payload, at.checked_add(scale_tail::ZERO)?)? != 0 {
        return None;
    }
    Some(ScaleFields {
        at,
        lead,
        factors,
        center,
        bodies: View::u16_le_at(payload, at.checked_add(scale_tail::BODY_COUNT)?)?,
    })
}

/// The count word twelve bytes before the marker at `marker`, when the marker stands there.
pub(crate) fn marker_count(payload: &[u8], marker: usize) -> Option<u32> {
    let end = marker.checked_add(MARKER_VALUE.len())?;
    if payload.get(marker..end)? != MARKER_VALUE {
        return None;
    }
    let start = marker.checked_sub(vector_header::COMPONENT_MARKER)?;
    View::u32_le_at(payload, start.checked_add(vector_header::CELL_COUNT)?)
}

/// [`marker_count`] for a header whose marker has a zero u16 after it, as a component vector
/// and an identity reference header write it.
pub(crate) fn marker_header(payload: &[u8], marker: usize) -> Option<u32> {
    let start = marker.checked_sub(vector_header::COMPONENT_MARKER)?;
    if View::u16_le_at(payload, start.checked_add(vector_header::MARKER_TAIL)?)? != 0 {
        return None;
    }
    marker_count(payload, marker)
}
