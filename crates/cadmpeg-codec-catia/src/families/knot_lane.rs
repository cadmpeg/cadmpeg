// SPDX-License-Identifier: Apache-2.0
//! Knot lanes, the spline axes that store them, and the chart limits that
//! carriers state against them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{index_from_u32, u64_from_index, View};
use cadmpeg_ir::scalar::IncreasingParameterInterval;

use super::spline_record::ChartSplineHead;
use crate::wire::bytes::{allocation_reference, compact_int, compact_uint};

const LIMIT_TOLERANCE: f64 = 1.0e-6;

const IDENTITY_SCALE_TOLERANCE: f64 = 1.0e-12;

const LEAST_POLE_BYTES: usize = 16;

const LARGEST_DEGREE: u32 = 64;

#[derive(Debug, Clone, PartialEq)]
pub(in crate::families) struct KnotLane {
    pub(in crate::families) knots: Vec<f64>,
    pub(in crate::families) first_active: usize,
}

pub(in crate::families) fn arc_start(first_active: usize, ordinal: u32) -> Option<usize> {
    first_active
        .checked_add(usize::try_from(ordinal).ok()?)?
        .checked_sub(1)
}

pub(in crate::families) fn arc_local(
    start: f64,
    end: f64,
    local: f64,
    tolerance: f64,
    clamp: bool,
) -> Option<f64> {
    let width = end - start;
    if !start.is_finite()
        || !end.is_finite()
        || !local.is_finite()
        || !tolerance.is_finite()
        || width <= 0.0
        || local < -tolerance
        || local > width + tolerance
    {
        return None;
    }
    let offset = if clamp {
        local.clamp(0.0, width)
    } else {
        local
    };
    let value = start + offset;
    value.is_finite().then_some(value)
}

/// The limits of a swept profile, from its limit ordinals and offsets. A
/// profile without knots has one span with origin zero, so its offsets are its
/// limits and both ordinals are 1.
pub(in crate::families) fn swept_limits(
    lane: Option<&KnotLane>,
    ordinals: [u32; 2],
    offsets: [f64; 2],
) -> Option<[f64; 2]> {
    match lane {
        Some(lane) => lane.limits(ordinals, offsets),
        None if ordinals == [1, 1] => {
            IncreasingParameterInterval::new(offsets).map(IncreasingParameterInterval::endpoints)
        }
        None => None,
    }
}

/// The part of a profile that a swept surface states: the limits that the
/// ordinals name. A profile without knots also covers the range of its
/// wrapper, `stated`. `None` when the ordinals do not fit the profile.
pub(in crate::families) fn swept_span(
    lane: Option<&KnotLane>,
    ordinals: [u32; 2],
    offsets: [f64; 2],
    stated: Option<[f64; 2]>,
) -> Option<[f64; 2]> {
    let [lower, upper] = swept_limits(lane, ordinals, offsets)?;
    Some(match (lane, stated) {
        (None, Some([start, end])) => [lower.min(start), upper.max(end)],
        _ => [lower, upper],
    })
}

impl KnotLane {
    /// The knot lane of a compact class-`20` jet, whose extrapolation sites
    /// come before the first arc.
    pub(in crate::families) fn of_jet(
        jet: &crate::wire::records::ConsolidatedPcurve,
    ) -> Option<Self> {
        Some(Self {
            knots: jet.sites.iter().map(|site| site.knot.get()).collect(),
            first_active: usize::try_from(jet.extrapolation_sites).ok()?,
        })
    }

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
    pub(in crate::families) knots: Vec<f64>,
    pub(in crate::families) pole_count: usize,
    pub(in crate::families) inferred_degree: Option<u32>,
}

impl SplineAxis {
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
        let end_multiplicity = degree.checked_add(1)?;
        *multiplicities.first_mut()? = end_multiplicity;
        *multiplicities.last_mut()? = end_multiplicity;
        let inferred = lane.knots.len() > 2 && (degree == 4 || degree > 5);
        Some(Self {
            inferred_degree: inferred.then_some(degree),
            ..Self::new(degree, lane, &multiplicities)?
        })
    }

    fn new(degree: u32, lane: KnotLane, multiplicities: &[u32]) -> Option<Self> {
        if !(1..=LARGEST_DEGREE).contains(&degree) {
            return None;
        }
        let order = degree.checked_add(1)?;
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

    pub(in crate::families) fn is_clamped(&self) -> bool {
        let degree = index_from_u32(self.degree);
        let (Some(first), Some(knot_at_degree), Some(last_index), Some(last_knot)) = (
            self.knots.first(),
            self.knots.get(degree),
            self.knots.len().checked_sub(1_usize),
            self.knots.last(),
        ) else {
            return false;
        };
        let Some(left) = last_index
            .checked_sub(degree)
            .and_then(|index| self.knots.get(index))
        else {
            return false;
        };
        first == knot_at_degree && left == last_knot
    }
}

/// Whether the patches and local limits of a NURBS surface select whole patches
/// of its knot domains, and its map to the original parameters is the identity.
/// The loops of a face then state all that the limits do.
pub(in crate::families) fn surface_limits_resolve(
    [u, v]: [&KnotLane; 2],
    patches: [u32; 4],
    parameters: &[f64; 8],
) -> bool {
    let [u_first, u_last, v_first, v_last] = patches;
    let &[u_low, u_high, v_low, v_high, u_scale, u_shift, v_scale, v_shift] = parameters;
    let identity =
        |scale: f64, shift: f64| (scale - 1.0).abs() <= IDENTITY_SCALE_TOLERANCE && shift == 0.0;
    let whole = |lane: &KnotLane, patches, limits| {
        lane.limits(patches, limits).is_some_and(|ends| {
            ends.iter().all(|end| {
                let at_end = |knot: &f64| (knot - end).abs() <= LIMIT_TOLERANCE;
                lane.knots.iter().any(at_end)
            })
        })
    };
    whole(u, [u_first, u_last], [u_low, u_high])
        && whole(v, [v_first, v_last], [v_low, v_high])
        && identity(u_scale, u_shift)
        && identity(v_scale, v_shift)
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
}
