// SPDX-License-Identifier: Apache-2.0
//! Knot lanes, the spline axes that store them, and the chart limits that
//! carriers state against them.

use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_ir::topology::IncreasingParameterInterval;

use super::spline_record::ChartSplineHead;
use crate::wire::bytes::{allocation_reference, compact_int, compact_uint};

/// Excess over the knot range at which a limit still counts as its end.
const LIMIT_TOLERANCE: f64 = 1.0e-6;

/// Bytes of a chart pole, the smallest pole that a spline axis can count.
const LEAST_POLE_BYTES: usize = 16;

/// Largest degree of a stored spline.
const LARGEST_DEGREE: u32 = 64;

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
        let mut view = View::over_retained(payload.get(at..)?);
        if class == 0x21 {
            ChartSplineHead::read(&mut view)?;
        }
        let width = HeaderWidth::of(view)?;
        Some(LaneHeader::read(&mut view, width)?.lane)
    }
}

/// Integer width of the header of a spline or a jet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::families) enum HeaderWidth {
    Compact,
    U32,
}

impl HeaderWidth {
    /// The width of the header that starts at `view`. A degree fits one byte,
    /// so a `u32le` degree has three zero bytes, and no compact integer has a
    /// zero lead.
    pub(in crate::families) fn of(view: View<'_>) -> Option<Self> {
        Some(if view.unread().get(1..4)? == [0; 3] {
            Self::U32
        } else {
            Self::Compact
        })
    }

    fn integer(self, view: &mut View<'_>) -> Option<u32> {
        match self {
            Self::Compact => compact_uint(view),
            Self::U32 => view.u32_le(),
        }
    }
}

/// The degree, the marker, and the knots that start a spline axis or a jet.
struct LaneHeader {
    degree: u32,
    marker: u8,
    lane: KnotLane,
}

impl LaneHeader {
    fn read(view: &mut View<'_>, width: HeaderWidth) -> Option<Self> {
        let degree = width.integer(view)?;
        let count = width.integer(view)?;
        let marker = view.u8()?;
        let first_active = match (width, marker) {
            (_, 0x04) | (HeaderWidth::Compact, 0x0c) => 0,
            (_, 0x00) | (HeaderWidth::Compact, 0x08) => index_from_u32(width.integer(view)?),
            _ => return None,
        };
        let count = view.counted(u64::from(count), 8)?.get();
        if count < 2 {
            return None;
        }
        let mut knots = Vec::with_capacity(count);
        for _ in 0..count {
            knots.push(view.f64_le().filter(|knot| knot.is_finite())?);
        }
        cadmpeg_ir::geometry::nurbs::knots_strictly_increasing(&knots).then_some(Self {
            degree,
            marker,
            lane: KnotLane {
                knots,
                first_active,
            },
        })
    }
}

/// One axis of a stored spline (`docs/formats/catia.md` §6.3).
#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct SplineAxis {
    pub(in crate::families) degree: u32,
    pub(in crate::families) lane: KnotLane,
    /// Each knot of the lane, repeated by its multiplicity.
    pub(in crate::families) knots: Vec<f64>,
    pub(in crate::families) pole_count: usize,
    /// The degree, when the header has interior knots and no multiplicities and
    /// the degree gives them by an assumption.
    pub(in crate::families) inferred_degree: Option<u32>,
}

impl SplineAxis {
    /// Read the axis at `view`. The poles that it counts must fit the bytes
    /// after it.
    pub(in crate::families) fn read(view: &mut View<'_>, width: HeaderWidth) -> Option<Self> {
        let LaneHeader {
            degree,
            marker,
            lane,
        } = LaneHeader::read(view, width)?;
        let stored = match width {
            HeaderWidth::Compact => marker & 0x08 == 0,
            HeaderWidth::U32 => match view.u8()? {
                0 => true,
                1 => false,
                _ => return None,
            },
        };
        let axis = if stored {
            let mut multiplicities = Vec::with_capacity(lane.knots.len());
            for _ in 0..lane.knots.len() {
                multiplicities.push(width.integer(view)?);
            }
            Self::new(degree, lane, &multiplicities)?
        } else {
            Self::with_implied_multiplicities(degree, lane)?
        };
        view.counted(u64_from_index(axis.pole_count), LEAST_POLE_BYTES)?;
        Some(axis)
    }

    /// The axis of a lane that states no multiplicities. The end knots are
    /// clamped, and the curve has two continuous derivatives at the interior
    /// knots of a degree above two. This is an assumption for the degree 4 and
    /// for the degrees above 5.
    pub(in crate::families) fn with_implied_multiplicities(
        degree: u32,
        lane: KnotLane,
    ) -> Option<Self> {
        let interior = degree.checked_sub(2).map_or(1, |smooth| smooth.max(1));
        let mut multiplicities = lane.knots.iter().map(|_| interior).collect::<Vec<_>>();
        *multiplicities.first_mut()? = degree.checked_add(1)?;
        *multiplicities.last_mut()? = degree + 1;
        let inferred = lane.knots.len() > 2 && !matches!(degree, 1..=3 | 5);
        Some(Self {
            inferred_degree: inferred.then_some(degree),
            ..Self::new(degree, lane, &multiplicities)?
        })
    }

    fn new(degree: u32, lane: KnotLane, multiplicities: &[u32]) -> Option<Self> {
        if !(1..=LARGEST_DEGREE).contains(&degree) {
            return None;
        }
        let order = degree + 1;
        if multiplicities.iter().any(|m| !(1..=order).contains(m)) {
            return None;
        }
        let knot_count = multiplicities
            .iter()
            .try_fold(0_usize, |sum, &m| sum.checked_add(index_from_u32(m)))?;
        let pole_count = knot_count.checked_sub(index_from_u32(order))?;
        if pole_count < index_from_u32(order) {
            return None;
        }
        let mut knots = Vec::with_capacity(knot_count);
        for (&knot, &multiplicity) in lane.knots.iter().zip(multiplicities) {
            knots.extend(std::iter::repeat_n(knot, index_from_u32(multiplicity)));
        }
        Some(Self {
            degree,
            inferred_degree: None,
            lane,
            knots,
            pole_count,
        })
    }

    /// Whether each end knot has the multiplicity `degree + 1`.
    pub(in crate::families) fn is_clamped(&self) -> bool {
        let degree = index_from_u32(self.degree);
        let last = self.knots.len() - 1;
        self.knots[0] == self.knots[degree] && self.knots[last - degree] == self.knots[last]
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
    fn the_degree_implies_the_multiplicities_that_a_lane_omits() {
        let axis = |degree, knots: &[f64]| {
            SplineAxis::with_implied_multiplicities(
                degree,
                KnotLane {
                    knots: knots.to_vec(),
                    first_active: 0,
                },
            )
        };
        let span = axis(3, &[0.0, 4.0]).expect("one span");
        assert_eq!(span.knots, [0.0, 0.0, 0.0, 0.0, 4.0, 4.0, 4.0, 4.0]);
        assert_eq!(span.pole_count, 4);
        for (degree, interior) in [(1, 1), (2, 1), (3, 1), (4, 2), (5, 3), (6, 4), (7, 5)] {
            let axis = axis(degree, &[0.0, 1.0, 4.0]).expect("two spans");
            assert_eq!(axis.pole_count, index_from_u32(degree) + 1 + interior);
            let inferred = matches!(degree, 4 | 6 | 7);
            assert_eq!(axis.inferred_degree, inferred.then_some(degree));
        }
        let span = axis(6, &[0.0, 4.0]).expect("one span");
        assert_eq!((span.pole_count, span.inferred_degree), (7, None));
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
