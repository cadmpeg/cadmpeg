// SPDX-License-Identifier: Apache-2.0
//! The stretch of a spine that a blend cache covers, and the cache as Bézier
//! patches along it: cubic along the spine, and across it the rational
//! quadratic arc from the contact on the first support to the contact on the
//! second.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
};
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonZeroReal;

use super::evaluate;

/// Largest gap between the ends of a closed spline spine, as a share of the
/// distance of its start from the origin, at least 1.
const CLOSURE_RELATIVE_TOLERANCE: f64 = f64::EPSILON * 1024.0;

/// Largest gap between boundary parameters, as a share of a closed spine's
/// period, that leaves the whole period covered.
const RING_GAP_SHARE: f64 = 0.125;
/// Share of the projected stretch by which each end of it is widened.
const EXTENT_MARGIN: f64 = 0.05;

/// One homogeneous section: the three weighted poles of its arc as
/// `[x·w, y·w, z·w, w]`.
pub(super) type SectionPoles = [[f64; 4]; 3];

/// Whether the spline `nurbs` of a `spine` is closed over its `domain`: it is
/// periodic, or its ends meet within rounding. `None` where an end has no
/// point.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(super) fn spline_closes(
    ctx: &DecodeContext<'_>,
    spine: &CurveGeometry,
    nurbs: &NurbsCurve,
    domain: [f64; 2],
) -> Result<Option<bool>, CodecError> {
    let [start, end] = domain.map(|parameter| evaluate::curve_point(ctx, spine, parameter));
    let (Some(start), Some(end)) = (start?, end?) else {
        return Ok(None);
    };
    let gap = start.get().distance(end.get());
    let scale = start.get().distance(Point3::new(0.0, 0.0, 0.0)).max(1.0);
    Ok(Some(
        nurbs.periodic() || gap <= scale * CLOSURE_RELATIVE_TOLERANCE,
    ))
}

/// A stretch of spine.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct SpineExtent {
    pub(super) range: [f64; 2],
    pub(super) full_period: bool,
}

impl SpineExtent {
    /// The stretch that `parameters` span. On a closed spine, whose parameters
    /// lie in one `period`, it is the period less the largest gap between
    /// them, or the whole period when no gap is large. It starts at the end of
    /// that gap, which is one period on when the gap holds the seam.
    pub(super) fn spanned(parameters: &[f64], period: Option<f64>) -> Option<Self> {
        let mut sorted = parameters.to_vec();
        sorted.sort_by(f64::total_cmp);
        let (&low, &high) = (sorted.first()?, sorted.last()?);
        let mut full_period = false;
        let range = match period {
            None => [low, high],
            Some(period) => {
                let mut gap = (low + period - high, high, low + period);
                for pair in sorted.windows(2) {
                    if let [before, after] = *pair {
                        if after - before > gap.0 {
                            gap = (after - before, before, after);
                        }
                    }
                }
                if gap.0 <= period * RING_GAP_SHARE {
                    full_period = true;
                    [gap.2, gap.2 + period]
                } else {
                    let end = if gap.1 < gap.2 { gap.1 + period } else { gap.1 };
                    [gap.2, end]
                }
            }
        };
        (range[0] < range[1]).then_some(Self { range, full_period })
    }

    /// The stretch widened by `EXTENT_MARGIN` at each end; on a closed spine,
    /// no more than one period.
    pub(super) fn widened(self, period: Option<f64>) -> Self {
        if self.full_period {
            return self;
        }
        let [low, high] = self.range;
        let margin = (high - low) * EXTENT_MARGIN;
        match period {
            Some(period) if high - low + 2.0 * margin >= period => Self {
                range: [low, low + period],
                full_period: true,
            },
            _ => Self {
                range: [low - margin, high + margin],
                full_period: false,
            },
        }
    }

    /// The part of the stretch inside the domain of an open spine.
    pub(super) fn within(self, [first, last]: [f64; 2]) -> Self {
        let [low, high] = self.range;
        Self {
            range: [low.max(first), high.min(last)],
            ..self
        }
    }
}

/// One patch: four sections of poles along the spine over `range`.
pub(super) struct BlendPatch {
    pub(super) range: [f64; 2],
    pub(super) poles: [SectionPoles; 4],
}

impl BlendPatch {
    /// The point at the fractions `along` the spine and `across` the section.
    pub(super) fn point(&self, along: f64, across: f64) -> Option<[f64; 3]> {
        let sum = value(&self.poles.map(|section| value(&section, across)), along);
        (sum[3] > 0.0).then(|| [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]])
    }
}

/// The surface of patches in order along the spine, each starting at the last
/// section of the one before. Its `u` is the spine parameter and its oriented
/// normal points away from the ball centre. `None` where a pole has no positive
/// weight or the patches have no side.
pub(super) fn build_surface(patches: &[BlendPatch], periodic: bool) -> Option<NurbsSurface> {
    let normal_reversed = normal_toward_center(patches)?;
    let mut knots = vec![patches.first()?.range[0]; 4];
    let mut rows = Vec::with_capacity(3 * patches.len() + 1);
    for (index, patch) in patches.iter().enumerate() {
        let start = usize::from(index > 0);
        for section in &patch.poles[start..] {
            let mut row = Vec::with_capacity(3);
            for &pole in section {
                let weight = pole[3];
                if weight <= 0.0 {
                    return None;
                }
                row.push(WeightedPole3 {
                    point: point(pole),
                    weight: NonZeroReal::new(weight)?,
                });
            }
            rows.push(row);
        }
        knots.extend([patch.range[1]; 3]);
    }
    knots.push(*knots.last()?);
    NurbsSurface::new(
        NurbsSurfaceAxis::new(3, knots, periodic),
        NurbsSurfaceAxis::new(2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], false),
        NurbsPoleGrid::Rational { rows },
        normal_reversed,
    )
    .ok()
}

/// Whether `∂u × ∂v` points toward the ball centre: whether the arc from the
/// first contact to the second turns with the way of the centre over a patch,
/// read at the widest section between patches. `None` when it has no side.
fn normal_toward_center(patches: &[BlendPatch]) -> Option<bool> {
    let ends = patches.iter().flat_map(|patch| {
        let [first, _, _, last] = &patch.poles;
        [(first, patch), (last, patch)]
    });
    let (section, patch) = ends.max_by(|left, right| {
        let width = |section: &SectionPoles| point(section[2]).distance(point(section[0]));
        width(left.0).total_cmp(&width(right.0))
    })?;
    let center = arc_center(section);
    let motion = arc_center(&patch.poles[3]).vector_from(arc_center(&patch.poles[0]));
    let turn = point(section[0])
        .vector_from(center)
        .cross(point(section[2]).vector_from(center));
    let side = turn.dot(motion);
    (side.is_finite() && side != 0.0).then_some(side > 0.0)
}

fn point([x, y, z, weight]: [f64; 4]) -> Point3 {
    Point3::new(x / weight, y / weight, z / weight)
}

/// The centre of a section's arc. The weight of its middle pole is the cosine
/// of half its angle.
fn arc_center(section: &SectionPoles) -> Point3 {
    let [first, middle, last] = section.map(point);
    let chord_middle = Point3::new(
        first.x.midpoint(last.x),
        first.y.midpoint(last.y),
        first.z.midpoint(last.z),
    );
    let cosine = section[1][3];
    middle.translated(
        chord_middle.vector_from(middle),
        (1.0 - cosine * cosine).recip(),
    )
}

#[cfg(test)]
mod tests {
    use super::SpineExtent;

    const SAME_PARAMETER: f64 = 1.0e-12;

    fn spanned(parameters: &[f64], period: Option<f64>) -> Option<([f64; 2], bool)> {
        SpineExtent::spanned(parameters, period).map(|extent| (extent.range, extent.full_period))
    }

    #[test]
    fn a_closed_spine_is_covered_outside_its_largest_gap() {
        assert_eq!(spanned(&[2.0, 1.0, 4.0], None), Some(([1.0, 4.0], false)));
        assert_eq!(
            spanned(&[1.0, 2.0, 4.0], Some(10.0)),
            Some(([11.0, 14.0], false))
        );
        // The stretch runs over the seam.
        assert_eq!(
            spanned(&[9.0, 1.0, 0.0], Some(10.0)),
            Some(([9.0, 11.0], false))
        );
        // More than half of the turn.
        assert_eq!(
            spanned(&[0.0, 2.0, 4.0, 6.0], Some(10.0)),
            Some(([10.0, 16.0], false))
        );
        let ring: Vec<f64> = (0..10).map(f64::from).collect();
        assert_eq!(spanned(&ring, Some(10.0)), Some(([10.0, 20.0], true)));
        assert_eq!(spanned(&[3.0], Some(10.0)), None);
        assert_eq!(spanned(&[], None), None);
    }

    #[test]
    fn a_margin_stops_at_one_period() {
        let extent = |range| SpineExtent {
            range,
            full_period: false,
        };
        let near = |extent: SpineExtent, range: [f64; 2]| {
            extent
                .range
                .into_iter()
                .zip(range)
                .all(|(left, right)| (left - right).abs() < SAME_PARAMETER)
        };
        let wide = extent([1.0, 3.0]).widened(Some(10.0));
        assert!(near(wide, [0.9, 3.1]) && !wide.full_period);
        let ring = extent([1.0, 10.5]).widened(Some(10.0));
        assert!(near(ring, [1.0, 11.0]) && ring.full_period);
        let open = extent([1.0, 3.0]).widened(None).within([1.0, 9.0]);
        assert!(near(open, [1.0, 3.1]));
    }
}
