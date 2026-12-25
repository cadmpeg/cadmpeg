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

const ACROSS: f64 = 1.0e-8;

/// The least determinant of the unit normals of two profiles that cross.
const LEAST_DETERMINANT: f64 = 1.0e-8;

/// The Newton steps to the point where two profiles meet.
const MEETING_STEPS: u8 = 32;

const SIDES: [[f64; 2]; 4] = [[1.0, 1.0], [1.0, -1.0], [-1.0, 1.0], [-1.0, -1.0]];

pub(super) type Place = [f64; 2];

fn dot(one: Place, other: Place) -> f64 {
    one[0] * other[0] + one[1] * other[1]
}

fn moved(point: Place, direction: Place, distance: f64) -> Place {
    [
        point[0] + direction[0] * distance,
        point[1] + direction[1] * distance,
    ]
}

pub(super) fn apart(one: Place, other: Place) -> f64 {
    (one[0] - other[0]).portable_hypot(one[1] - other[1])
}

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
    pub(super) fn distance(self, point: Place) -> f64 {
        match self {
            Self::Line { normal, offset } => dot(point, normal) + offset,
            Self::Circle { center, radius } => apart(point, center) - radius,
        }
    }

    fn normal(self, point: Place) -> Option<Place> {
        match self {
            Self::Line { normal, .. } => Some(normal),
            Self::Circle { center, .. } => {
                let size = apart(point, center);
                (size > 0.0).then(|| [(point[0] - center[0]) / size, (point[1] - center[1]) / size])
            }
        }
    }

    pub(super) fn crosses(self, other: Self, point: Place) -> bool {
        let normals = self.normal(point).zip(other.normal(point));
        normals.is_some_and(|(one, other)| dot(one, other).abs() < 1.0 - ACROSS)
    }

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

type Sided = (Profile, f64);

#[derive(Debug, Clone, Copy)]
pub(super) struct Ball {
    pub(super) radius: f64,
    pub(super) contact: Place,
}

pub(super) fn ball(point: Place, own: Sided, other: Sided, resolution: f64) -> Option<Ball> {
    let (own, own_side) = own;
    let (other, side) = other;
    let normal = own.normal(point)?;
    let toward = [normal[0] * own_side, normal[1] * own_side];
    let radius = match other {
        Profile::Line { normal, .. } => other.distance(point) / (side - dot(toward, normal)),
        Profile::Circle { center, radius } => {
            let arm = [point[0] - center[0], point[1] - center[1]];
            let size = apart(point, center);
            (size - radius) * (size + radius) / (2.0 * (side * radius - dot(arm, toward)))
        }
    };
    let fits = |(profile, side): Sided| match profile {
        Profile::Circle { radius: around, .. } if side < 0.0 => radius < around,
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

#[derive(Debug, Clone, Copy)]
pub(super) struct Sample {
    pub(super) station: f64,
    pub(super) point: Place,
}

#[derive(Debug)]
pub(super) struct Rail {
    pub(super) profile: Profile,
    pub(super) samples: Vec<Sample>,
}

#[derive(Debug)]
pub(super) struct Measured {
    pub(super) places: Vec<(f64, f64)>,
    pub(super) to_radius: Option<f64>,
}

#[derive(Debug)]
pub(super) struct Rails {
    sides: [Vec<Rail>; 2],
    /// The place of the edge.
    edge: Place,
}

impl Rails {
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
        let cosine = signs[0] * signs[1] * dot(one.normal(self.edge)?, other.normal(self.edge)?);
        Some(((1.0 + cosine) / (1.0 - cosine)).sqrt())
    }

    fn ball_sides(&self, profiles: [Profile; 2], resolution: f64) -> Option<[f64; 2]> {
        let mut nearest: Option<(f64, [f64; 2])> = None;
        for signs in SIDES {
            let gap = [(0, 1), (1, 0)]
                .into_iter()
                .try_fold(0.0, |sum, (at, other)| {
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
                    let one = (one.station - sample.station).abs();
                    let two = (two.station - sample.station).abs();
                    one.total_cmp(&two)
                })?;
                sum += apart(ball.contact, beside.point);
            }
        }
        Some(sum)
    }
}
