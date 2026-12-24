// SPDX-License-Identifier: Apache-2.0
//! Knot lanes and the chart limits that carriers state against them.

use cadmpeg_core::decode::View;
use cadmpeg_ir::topology::IncreasingParameterInterval;

use crate::wire::bytes::{allocation_reference, compact_int, f64_le};

/// Excess over the knot range at which a limit still counts as its end.
const LIMIT_TOLERANCE: f64 = 1.0e-6;

// resource-cap: MAX_LANE_KNOTS = 1
const MAX_LANE_KNOTS: usize = 4096;

/// The distinct knots of a stored spline and the ordinal of the first knot of
/// its active range. The knots before that ordinal belong to a leading
/// extension.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct KnotLane {
    pub(in crate::families) knots: Vec<f64>,
    pub(in crate::families) first_active: usize,
}

/// Index of the distinct knot that starts the arc `ordinal`. Arc one starts at
/// the first active knot.
pub(in crate::families) fn arc_start(first_active: usize, ordinal: u32) -> Option<usize> {
    first_active
        .checked_add(usize::try_from(ordinal).ok()?)?
        .checked_sub(1)
}

impl KnotLane {
    /// Resolve a limit pair. Each limit is an offset from the knot that its
    /// ordinal selects, and lies in the knot range. Ordinal one selects the
    /// first active knot.
    pub(in crate::families) fn limits(
        &self,
        ordinals: [u32; 2],
        offsets: [f64; 2],
    ) -> Option<[f64; 2]> {
        let limit = |ordinal: u32, offset: f64| {
            let value = self.knots.get(arc_start(self.first_active, ordinal)?)? + offset;
            let bounded = value.clamp(*self.knots.first()?, *self.knots.last()?);
            ((value - bounded).abs() <= LIMIT_TOLERANCE).then_some(bounded)
        };
        IncreasingParameterInterval::new([
            limit(ordinals[0], offsets[0])?,
            limit(ordinals[1], offsets[1])?,
        ])
        .map(IncreasingParameterInterval::endpoints)
    }

    /// Whether `limits` equal the first and last knot within rounding.
    pub(in crate::families) fn spans(&self, limits: [f64; 2]) -> bool {
        let same = |a: f64, b: f64| (a - b).abs() <= rounding(a, b);
        matches!(
            (self.knots.first(), self.knots.last()),
            (Some(&lo), Some(&hi)) if same(lo, limits[0]) && same(hi, limits[1])
        )
    }

    /// Read the knot lane in the payload of a class-`16`, class-`20`, or
    /// class-`21` curve.
    pub(in crate::families) fn read_curve(payload: &[u8], class: u8) -> Option<Self> {
        let mut at = 0;
        if matches!(class, 0x20 | 0x21) {
            allocation_reference(payload, &mut at)?;
        }
        if class == 0x21 {
            let form = *payload.get(at)?;
            if payload.get(at..at + 2)? == [0, 0] {
                at += 2;
            } else {
                at += 1;
                if form & 0x04 == 0 {
                    compact_int(payload, &mut at)?;
                }
                at += 8;
            }
        }
        let (count, first_active) = if payload.get(at + 1..at + 4)? == [0, 0, 0] {
            let mut view = View::over_retained(payload.get(at + 4..)?);
            let count = view.u32_le()?;
            let first_active = match view.u8()? {
                0x04 => 0,
                0x00 => view.u32_le()?,
                _ => return None,
            };
            at = payload.len() - view.remaining();
            (count, first_active)
        } else {
            compact_int(payload, &mut at)?;
            let count = compact_int(payload, &mut at)?;
            let marker = *payload.get(at)?;
            at += 1;
            let first_active = match marker {
                0x04 | 0x0c => 0,
                0x00 | 0x08 => compact_int(payload, &mut at)?,
                _ => return None,
            };
            (count, first_active)
        };
        Self::read_knots(payload, at, count, first_active)
    }

    fn read_knots(payload: &[u8], at: usize, count: u32, first_active: u32) -> Option<Self> {
        let count = usize::try_from(count).ok()?;
        if !(2..=MAX_LANE_KNOTS).contains(&count) {
            return None;
        }
        let knots = (0..count)
            .map(|index| Some(f64_le(payload, at + index * 8)?.get()))
            .collect::<Option<Vec<_>>>()?;
        cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&knots).then_some(Self {
            knots,
            first_active: usize::try_from(first_active).ok()?,
        })
    }
}

/// The two knot ordinals after the limits of a swept surface: two `u32le`
/// values, or two compact integers. They fill `bytes`.
pub(in crate::families) fn limit_ordinals(bytes: &[u8]) -> Option<[u32; 2]> {
    if bytes.len() == 8 {
        return Some([View::u32_le_at(bytes, 0)?, View::u32_le_at(bytes, 4)?]);
    }
    let mut at = 0;
    let ordinals = [compact_int(bytes, &mut at)?, compact_int(bytes, &mut at)?];
    (at == bytes.len()).then_some(ordinals)
}

fn rounding(a: f64, b: f64) -> f64 {
    64.0 * f64::EPSILON * 1.0_f64.max(a.abs()).max(b.abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_count_active_knots_from_one() {
        let lane = KnotLane {
            knots: vec![-7.0, 1.0, 2.0, 4.0, 5.0, 12.0],
            first_active: 2,
        };
        assert_eq!(lane.limits([1, 1], [0.0, 2.0]), Some([2.0, 4.0]));
        assert_eq!(lane.limits([0, 2], [1.0, 0.5]), Some([2.0, 4.5]));
        assert_eq!(lane.limits([2, 1], [0.0, 0.0]), None);
        assert_eq!(lane.limits([1, 5], [0.0, 0.0]), None);
        assert_eq!(lane.limits([1, 4], [0.0, 0.1]), None);
        assert!(lane.spans([-7.0, 12.0]));
        assert!(!lane.spans([2.0, 4.0]));
        let clamped = KnotLane {
            first_active: 0,
            ..lane
        };
        assert_eq!(clamped.limits([0, 1], [0.0, 1.0]), None);
    }

    #[test]
    fn curve_headers_state_the_first_active_knot() {
        let knots = [-1.0_f64, 0.0, 2.0].map(f64::to_le_bytes).concat();
        let lane = |first_active| {
            Some(KnotLane {
                knots: vec![-1.0, 0.0, 2.0],
                first_active,
            })
        };
        let chord = 2.0_f64.to_le_bytes();
        let wide = [&[5, 0, 0, 0, 3, 0, 0, 0][..]].concat();
        for (class, header, first_active) in [
            (0x16, vec![0x15, 0x0d, 0x0c], 0),
            (0x16, [&wide[..], &[0x04]].concat(), 0),
            (0x20, [&[0x05][..], &wide, &[0, 1, 0, 0, 0]].concat(), 1),
            (0x21, [&[0x05, 0, 0][..], &wide, &[0x04]].concat(), 0),
            (
                0x21,
                [&[0x05, 0x7a, 0x05][..], &chord, &[0x15, 0x0d, 0x08, 0x05]].concat(),
                1,
            ),
            (
                0x21,
                [&[0x05, 0x1e][..], &chord, &[0x15, 0x0d, 0x0c]].concat(),
                0,
            ),
        ] {
            let payload = [&header[..], &knots].concat();
            assert_eq!(KnotLane::read_curve(&payload, class), lane(first_active));
            assert_eq!(
                KnotLane::read_curve(&payload[..payload.len() - 1], class),
                None
            );
        }
    }

    #[test]
    fn ordinals_fill_their_field() {
        assert_eq!(limit_ordinals(&[2, 0, 0, 0, 6, 0, 0, 0]), Some([2, 6]));
        assert_eq!(limit_ordinals(&[0x05, 0x29]), Some([1, 10]));
        assert_eq!(limit_ordinals(&[0x01, 0x04, 0x50]), Some([0, 80]));
        assert_eq!(limit_ordinals(&[0x05, 0x05, 0x05]), None);
        assert_eq!(limit_ordinals(&[0x05]), None);
    }
}
