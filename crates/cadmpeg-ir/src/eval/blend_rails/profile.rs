// SPDX-License-Identifier: Apache-2.0
//! The faces beside an edge in the section across the edge, and the ball that
//! touches both.
//!
//! Two faces that are swept along one line, or turned about one axis, have the
//! same section everywhere along the edge between them: two profiles, each a
//! line or a circle. The centre of a ball that touches both faces lies in the
//! section of its two contacts, because the normals of both faces do. A rail of
//! a rolling-ball blend is the track of one contact, so each point of a rail
//! gives the radius there without the other rail.

#[cfg(test)]
mod tests;

use crate::math::portable::Portable;

/// How far from one the absolute cosine of the normals of two faces that meet
/// in an edge is at the least.
const ACROSS: f64 = 1.0e-8;

/// The least determinant of the unit normals of two profiles that cross.
const LEAST_DETERMINANT: f64 = 1.0e-8;

/// The Newton steps to the point where two profiles meet.
const MEETING_STEPS: u8 = 32;

/// The two sides of two profiles on which a ball can lie.
const SIDES: [[f64; 2]; 4] = [[1.0, 1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, -1.0]];

/// A point of the section.
pub(super) type Place = [f64; 2];

fn dot(one: Place, other: Place) -> f64 {
    one[0] * other[0] + one[1] * other[1]
}

/// `point` moved by `distance` times `direction`.
fn moved(point: Place, direction: Place, distance: f64) -> Place {
    [
        point[0] + direction[0] * distance,
        point[1] + direction[1] * distance,
    ]
}

/// The distance between two places.
pub(super) fn apart(one: Place, other: Place) -> f64 {
    (one[0] - other[0]).portable_hypot(one[1] - other[1])
}

/// The section of a face.
#[derive(Debug, Clone, Copy)]
pub(super) enum Profile {
    /// The places whose product with the unit `normal` is `-offset`.
    Line {
        /// The unit normal.
        normal: Place,
        /// The signed distance of the origin from the line.
        offset: f64,
    },
    /// A circle.
    Circle {
        /// The centre.
        center: Place,
        /// The positive radius.
        radius: f64,
    },
}

impl Profile {
    /// How far `point` lies from the profile, positive on the side of the
    /// normal.
    pub(super) fn distance(self, point: Place) -> f64 {
        match self {
            Self::Line { normal, offset } => dot(point, normal) + offset,
            Self::Circle { center, radius } => apart(point, center) - radius,
        }
    }

    /// The unit normal at `point`, away from the centre of a circle.
    fn normal(self, point: Place) -> Option<Place> {
        match self {
            Self::Line { normal, .. } => Some(normal),
            Self::Circle { center, .. } => {
                let size = apart(point, center);
                (size > 0.0).then(|| {
                    [
                        (point[0] - center[0]) / size,
                        (point[1] - center[1]) / size,
                    ]
                })
            }
        }
    }

    /// Whether the two profiles cross at `point`.
    pub(super) fn crosses(self, other: Self, point: Place) -> bool {
        let normals = self.normal(point).zip(other.normal(point));
        normals.is_some_and(|(one, other)| dot(one, other).abs() < 1.0 - ACROSS)
    }

    /// The place near `near` where the two profiles meet.
    pub(super) fn meeting(self, other: Self, near: Place) -> Option<Place> {
        let mut point = near;
        for _ in 0..MEETING_STEPS {
            let (one, two) = (self.normal(point)?, other.normal(point)?);
            let determinant = one[0] * two[1] - one[1] * two[0];
            if determinant.abs() < LEAST_DETERMINANT {
                return None;
            }
            let (from_one, from_two) = (self.distance(point), other.distance(point));
            point = [
                point[0] - (from_one * two[1] - from_two * one[1]) / determinant,
                point[1] - (from_two * one[0] - from_one * two[0]) / determinant,
            ];
        }
        point.iter().all(|value| value.is_finite()).then_some(point)
    }
}

/// A profile and the side of it that a ball lies on: `1` on the side of the
/// normal, `-1` on the other.
type Sided = (Profile, f64);

/// A ball that touches two profiles.
#[derive(Debug, Clone, Copy)]
pub(super) struct Ball {
    /// The radius of the ball.
    pub(super) radius: f64,
    /// Where the ball touches the other profile.
    pub(super) contact: Place,
}

/// The ball that touches `own` at `point` and touches `other`.
///
/// Let `u` be the unit normal of `own` at the contact `p`, toward the ball. The
/// centre is `c = p + r u`.
///
/// - `other` is a line with the unit normal `m`, `g` is the signed distance of
///   `p` from it, and `s` is the side of the ball. The centre lies at the
///   distance `s r`, so `g + r (u·m) = s r` and `r = g / (s - u·m)`.
/// - `other` is a circle with the centre `k` and the radius `R`, `w = p - k`,
///   and `s` is `1` for a ball outside and `-1` for a ball inside. The centre
///   lies `R + s r` from `k`, so `w² + 2 r (w·u) + r² = R² + 2 s R r + r²` and
///   `r = (w² - R²) / (2 (s R - w·u))`.
///
/// For a plane through the axis of a cylinder and a ball inside both, a border
/// on the plane at `x` from the axis gives `r = (R² - x²) / 2R`, and a border
/// on the cylinder at the height `c` below the plane gives `r = R c / (R + c)`.
///
/// `None` where no such ball exists. A ball inside a circle is smaller than the
/// circle. A radius down to `-resolution` is a ball that closes to a point.
pub(super) fn ball(point: Place, own: Sided, other: Sided, resolution: f64) -> Option<Ball> {
    let (own, own_side) = own;
    let (other, side) = other;
    let normal = own.normal(point)?;
    let toward = [normal[0] * own_side, normal[1] * own_side];
    let radius = match other {
        Profile::Line { normal, .. } => other.distance(point) / (side - dot(toward, normal)),
        Profile::Circle { center, radius } => {
            let arm = [point[0] - center[0], point[1] - center[1]];
            // The product of the sum and the difference keeps the digits that
            // the difference of two squares near each other loses.
            let size = apart(point, center);
            (size - radius) * (size + radius) / (2.0 * (side * radius - dot(arm, toward)))
        }
    };
    let fits = |(profile, side): Sided| match profile {
        Profile::Circle {
            radius: around, ..
        } if side < 0.0 => radius < around,
        _ => true,
    };
    if !radius.is_finite() || radius < -resolution || !fits((own, own_side)) || !fits((other, side))
    {
        return None;
    }
    let center = moved(point, toward, radius);
    let contact = moved(center, other.normal(center)?, -side * radius);
    Some(Ball { radius, contact })
}

/// A point of a rail: how far along the edge it lies, and where in the section.
#[derive(Debug, Clone, Copy)]
pub(super) struct Sample {
    /// The length along the edge from its start.
    pub(super) station: f64,
    /// The place in the section.
    pub(super) point: Place,
}

/// A border between a blend and a face beside the edge.
#[derive(Debug)]
pub(super) struct Rail {
    /// The section of the face.
    pub(super) profile: Profile,
    /// The points of the border.
    pub(super) samples: Vec<Sample>,
}

/// The rails of an edge in positions along it, each with one measure of the
/// radius.
#[derive(Debug)]
pub(super) struct Measured {
    /// Each a position along the edge and the measure there.
    pub(super) places: Vec<(f64, f64)>,
    /// The factor from the measure to the radius, where the rails tell the
    /// sides that the ball lies on.
    pub(super) to_radius: Option<f64>,
}

/// The rails of the two faces beside an edge.
#[derive(Debug)]
pub(super) struct Rails {
    sides: [Vec<Rail>; 2],
    /// The place of the edge.
    edge: Place,
}

impl Rails {
    /// The rails of an edge at `edge`, where they lie on two faces that cross
    /// there.
    pub(super) fn new(rails: Vec<Rail>, edge: Place) -> Option<Self> {
        let first = rails.first()?.profile;
        let (others, own): (Vec<_>, Vec<_>) = rails
            .into_iter()
            .partition(|rail| rail.profile.crosses(first, edge));
        (!others.is_empty()).then_some(Self {
            sides: [own, others],
            edge,
        })
    }

    /// The measure of each point of the rails.
    ///
    /// Between two lines the distance of a contact from the edge is the radius
    /// divided by one factor, so that distance is the measure. Any other pair
    /// has no such factor, and the measure is the radius of the ball at the
    /// contact. Where the faces form a sharp wedge the radius is less than the
    /// distance, and the measure is the radius divided by the factor of the
    /// wedge at the edge: a tolerance on the measure is then no wider than the
    /// same tolerance on the distance.
    pub(super) fn measure(&self, resolution: f64) -> Option<Measured> {
        let profiles = self.profiles()?;
        let signs = self.ball_sides(profiles, resolution);
        let wedge = signs.and_then(|signs| self.wedge(profiles, signs));
        if let [Profile::Line { .. }, Profile::Line { .. }] = profiles {
            let samples = self.sides.iter().flatten().flat_map(|rail| &rail.samples);
            return Some(Measured {
                places: samples
                    .map(|sample| (sample.station, apart(sample.point, self.edge)))
                    .collect(),
                to_radius: wedge,
            });
        }
        let (signs, scale) = (signs?, wedge?.min(1.0));
        let mut places = Vec::new();
        for (at, other) in [(0, 1), (1, 0)] {
            for rail in &self.sides[at] {
                for sample in &rail.samples {
                    let own = (rail.profile, signs[at]);
                    let ball = ball(
                        sample.point,
                        own,
                        (profiles[other], signs[other]),
                        resolution,
                    )?;
                    places.push((sample.station, ball.radius / scale));
                }
            }
        }
        Some(Measured {
            places,
            to_radius: Some(scale),
        })
    }

    fn profiles(&self) -> Option<[Profile; 2]> {
        let [one, other] = &self.sides;
        Some([one.first()?.profile, other.first()?.profile])
    }

    /// The radius of a small ball divided by the distance of its contacts from
    /// the edge: `tan(a / 2)`, where the faces open by the angle `a` around the
    /// ball. The normals toward the ball then have the cosine `-cos a`.
    fn wedge(&self, profiles: [Profile; 2], signs: [f64; 2]) -> Option<f64> {
        let [one, other] = profiles;
        let cosine =
            signs[0] * signs[1] * dot(one.normal(self.edge)?, other.normal(self.edge)?);
        Some(((1.0 + cosine) / (1.0 - cosine)).sqrt())
    }

    /// The sides of the two profiles that the ball lies on: of the sides whose
    /// ball exists at every point, those whose balls touch the other face
    /// nearest to its rail.
    fn ball_sides(&self, profiles: [Profile; 2], resolution: f64) -> Option<[f64; 2]> {
        let mut nearest: Option<(f64, [f64; 2])> = None;
        for signs in SIDES {
            let gap = [(0, 1), (1, 0)].into_iter().try_fold(0.0, |sum, (at, other)| {
                let gap = self.gap(at, other, profiles, signs, resolution)?;
                Some(sum + gap)
            });
            let Some(gap) = gap else {
                continue;
            };
            if nearest.is_none_or(|(least, _)| gap < least) {
                nearest = Some((gap, signs));
            }
        }
        nearest.map(|(_, signs)| signs)
    }

    /// The sum of the distances between the contacts that the rails of one side
    /// give on the other and the nearest points of the rails there.
    fn gap(
        &self,
        at: usize,
        other: usize,
        profiles: [Profile; 2],
        signs: [f64; 2],
        resolution: f64,
    ) -> Option<f64> {
        let mut sum = 0.0;
        for rail in &self.sides[at] {
            for sample in &rail.samples {
                let ball = ball(
                    sample.point,
                    (rail.profile, signs[at]),
                    (profiles[other], signs[other]),
                    resolution,
                )?;
                let across = self.sides[other].iter().flat_map(|rail| &rail.samples);
                let beside = across.min_by(|one, two| {
                    let from = |place: &Sample| (place.station - sample.station).abs();
                    from(one).total_cmp(&from(two))
                })?;
                sum += apart(ball.contact, beside.point);
            }
        }
        Some(sum)
    }
}
