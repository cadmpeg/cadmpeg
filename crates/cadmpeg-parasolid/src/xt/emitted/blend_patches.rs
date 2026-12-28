// SPDX-License-Identifier: Apache-2.0
//! The stretch of a spine that a blend cache covers, and the cache as Bézier
//! patches along it: cubic along the spine, and across it the rational
//! quadratic arc from the contact on the first support to the contact on the
//! second.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::eval::edge_range::{closes_within_rounding, closure};
use cadmpeg_ir::geometry::nurbs::bezier::value;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsPoleGrid, NurbsSurface, NurbsSurfaceAxis, WeightedPole3,
};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::NonZeroReal;

pub(super) const CONTACT_RADIUS_RELATIVE: f64 = 1.0e-6;
const MIN_HALF_TURN_GAP: f64 = 1.0e-6;
const RING_GAP_SHARE: f64 = 0.125;
const EXTENT_MARGIN: f64 = 0.05;
const CONTACT_MARGIN_STEPS: u32 = 16;
const CONTACT_MOTION_SHARE: f64 = 1.0e-4;
const CONTACT_MOTION_ROUNDING: f64 = f64::EPSILON * 1024.0;

pub(super) type SectionPoles = [[f64; 4]; 3];

/// The section of a ball about `center` between its two contacts: the arc as
/// one rational quadratic. `None` where the contacts lie half a turn apart.
pub(super) fn section_arc(center: Point3, [first, last]: [Point3; 2]) -> Option<SectionPoles> {
    let [to_first, to_last] = [first, last].map(|contact| contact.vector_from(center));
    let angle = to_first.cross(to_last).norm().atan2(to_first.dot(to_last));
    if !(angle.is_finite() && angle <= std::f64::consts::PI - MIN_HALF_TURN_GAP) {
        return None;
    }
    let [first_radius, last_radius] = [to_first.norm(), to_last.norm()];
    let bisector =
        (to_first.scale(first_radius.recip()) + to_last.scale(last_radius.recip())).unit()?;
    let weight = (0.5 * angle).cos();
    let middle = center.translated(bisector, 0.5 * (first_radius + last_radius) / weight);
    Some(
        [(first, 1.0), (middle, weight), (last, 1.0)]
            .map(|(pole, weight)| [pole.x * weight, pole.y * weight, pole.z * weight, weight]),
    )
}

/// The two contacts of the ball at one spine station.
#[derive(Clone, Copy, Debug)]
pub(super) enum Contacts {
    At([Point3; 2]),
    /// The ball does not rest on both supports there.
    Missing,
    /// The solve ended at a resource cap, so nothing is known of the station.
    Unsolved,
}

impl From<Option<[Point3; 2]>> for Contacts {
    fn from(found: Option<[Point3; 2]>) -> Self {
        found.map_or(Self::Missing, Self::At)
    }
}

/// Whether the spline `nurbs` of a `spine` is closed over its `domain`: it is
/// periodic, or its ends meet within rounding. `None` where an end has no
/// point.
///
/// # Errors
///
/// Propagates an evaluator's resource refusal.
pub(super) fn spline_closes(
    ctx: &DecodeContext<'_>,
    spine: &SolvedCurveGeometry,
    nurbs: &NurbsCurve,
    domain: [f64; 2],
) -> Result<Option<bool>, CodecError> {
    let Some((start, gap)) = closure(ctx, spine, domain)? else {
        return Ok(None);
    };
    Ok(Some(
        nurbs.periodic() || closes_within_rounding(start.get(), gap),
    ))
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct SpineExtent {
    pub(super) range: [f64; 2],
    pub(super) full_period: bool,
}

impl SpineExtent {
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

    pub(super) fn within(self, [first, last]: [f64; 2]) -> Self {
        let [low, high] = self.range;
        Self {
            range: [low.max(first), high.min(last)],
            ..self
        }
    }

    /// Keep an end margin only while both contacts that move inside the face
    /// continue to move outwards. A failed check removes that end's margin. A
    /// station that a resource cap left unsolved is no failed check.
    pub(super) fn contact_margin<E>(
        self,
        mut widened: Self,
        mut contacts: impl FnMut(f64) -> Result<Contacts, E>,
    ) -> Result<Self, E> {
        if self.full_period {
            return Ok(widened);
        }
        widened.range = [
            widened.range[0].min(self.range[0]),
            widened.range[1].max(self.range[1]),
        ];
        for end in 0..2 {
            let boundary = self.range[end];
            let margin = widened.range[end] - boundary;
            if margin == 0.0 {
                continue;
            }
            let step = margin / f64::from(CONTACT_MARGIN_STEPS);
            let (Contacts::At(inner), Contacts::At(mut previous)) =
                (contacts(boundary - step)?, contacts(boundary)?)
            else {
                continue;
            };
            let reference = [0, 1].map(|side| previous[side].vector_from(inner[side]));
            let active = [0, 1].map(|side| {
                let scale = previous[side]
                    .distance(Point3::new(0.0, 0.0, 0.0))
                    .max(inner[side].distance(Point3::new(0.0, 0.0, 0.0)))
                    .max(1.0);
                reference[side].norm() > scale * CONTACT_MOTION_ROUNDING
            });
            let mut direction = reference;
            for station in 1..=CONTACT_MARGIN_STEPS {
                let parameter =
                    boundary + margin * f64::from(station) / f64::from(CONTACT_MARGIN_STEPS);
                let next = match contacts(parameter)? {
                    Contacts::At(next) => Some(next),
                    Contacts::Missing => None,
                    Contacts::Unsolved => break,
                };
                let advances = next.is_some_and(|next| {
                    (0..2).all(|side| {
                        let motion = next[side].vector_from(previous[side]);
                        !active[side]
                            || (motion.norm() > reference[side].norm() * CONTACT_MOTION_SHARE
                                && motion.dot(direction[side]) > 0.0)
                    })
                });
                if !advances {
                    widened.range[end] = boundary;
                    widened.full_period = false;
                    break;
                }
                if let Some(next) = next {
                    direction = [0, 1].map(|side| next[side].vector_from(previous[side]));
                    previous = next;
                }
            }
        }
        Ok(widened)
    }
}

pub(super) struct BlendPatch {
    pub(super) range: [f64; 2],
    pub(super) poles: [SectionPoles; 4],
}

impl BlendPatch {
    pub(super) fn point(&self, along: f64, across: f64) -> Option<[f64; 3]> {
        let sum = value(&self.poles.map(|section| value(&section, across)), along);
        (sum[3] > 0.0).then(|| [sum[0] / sum[3], sum[1] / sum[3], sum[2] / sum[3]])
    }
}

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
    use super::{Contacts, SpineExtent};
    use cadmpeg_ir::math::Point3;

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
        assert_eq!(
            spanned(&[9.0, 1.0, 0.0], Some(10.0)),
            Some(([9.0, 11.0], false))
        );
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
    fn blend_contact_margins_preserve_the_face_and_moving_contacts() {
        type Case = (fn(f64) -> f64, [f64; 2]);

        let face = SpineExtent {
            range: [0.0, 10.0],
            full_period: false,
        };
        let cases: [Case; 8] = [
            (|s| 2.0 * s, [-0.5, 10.5]),
            (|s| s.max(0.0), [0.0, 10.5]),
            (|s| s.min(10.0), [-0.5, 10.0]),
            (|s| if s > 10.0 { 20.0 - s } else { s }, [-0.5, 10.0]),
            (
                |s| {
                    if s > 10.0 {
                        10.0 + (s - 10.0) * 1.0e-8
                    } else {
                        s
                    }
                },
                [-0.5, 10.0],
            ),
            (|s| s.min(10.25), [-0.5, 10.0]),
            (|_| 0.0, [-0.5, 10.5]),
            (
                |s| {
                    if s < 3.0 {
                        s
                    } else if s <= 7.0 {
                        3.0
                    } else {
                        s - 4.0
                    }
                },
                [-0.5, 10.5],
            ),
        ];
        for (track, expected) in cases {
            for side in [0, 1] {
                let extent = face
                    .contact_margin(face.widened(None), |s| {
                        let mut contacts =
                            [Point3::new(0.0, track(s), 0.0), Point3::new(1.0, s, 0.0)];
                        if side == 1 {
                            contacts.swap(0, 1);
                        }
                        Ok::<_, std::convert::Infallible>(Contacts::At(contacts))
                    })
                    .unwrap();
                assert_eq!(extent.range, expected);
                assert!(!extent.full_period);
                assert!(extent.range[0] <= face.range[0] && extent.range[1] >= face.range[1]);
            }
        }
        let corner = SpineExtent {
            range: [0.0, 11.0],
            full_period: false,
        };
        let extent = corner
            .contact_margin(corner.widened(None), |s| {
                Ok::<_, std::convert::Infallible>(Contacts::At([
                    Point3::new(0.0, s.min(10.0), 0.0),
                    Point3::new(1.0, s, 0.0),
                ]))
            })
            .unwrap();
        assert_eq!(extent.range, corner.widened(None).range);
    }

    #[test]
    fn an_unsolved_station_keeps_a_margin_that_a_missing_contact_removes() {
        let face = SpineExtent {
            range: [0.0, 10.0],
            full_period: false,
        };
        for (beyond, expected) in [
            (Contacts::Missing, [-0.5, 10.0]),
            (Contacts::Unsolved, [-0.5, 10.5]),
        ] {
            let extent = face
                .contact_margin(face.widened(None), |s| {
                    Ok::<_, std::convert::Infallible>(if s > 10.25 {
                        beyond
                    } else {
                        Contacts::At([Point3::new(0.0, s, 0.0), Point3::new(1.0, s, 0.0)])
                    })
                })
                .unwrap();
            assert_eq!(extent.range, expected);
        }
    }
}
