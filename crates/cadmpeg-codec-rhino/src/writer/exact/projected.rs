// SPDX-License-Identifier: Apache-2.0
//! The pcurve of an edge on a cylinder or a cone of circular section, in the
//! parameters of the support's NURBS patch.
//!
//! Within one arc of the patch's angular direction, the NURBS parameter is
//! `s = middle + half / tan(half / 2) · tan(φ / 2)`, with `φ` the angle from
//! the arc's middle direction ([`ArcAxis::parameter`]). A point at `x` along
//! that direction and `y` across it, at the distance `ρ` from the axis, has
//! `tan(φ / 2) = y / (ρ + x)`. At the height `z`, `ρ = r + k z`, with `r` the
//! radius at height zero and `k` the slope, which is zero on a cylinder. For
//! an edge piece with homogeneous Bézier lanes `X`, `Y`, `Z` and `W` in the
//! support frame, `D = r W + k Z + X` gives
//! `s = (middle · D + half / tan(half / 2) · Y) / D` and `v = Z / W`. Over
//! the common denominator `D W`, the pcurve is a rational Bézier curve of
//! twice the edge's degree, at the edge's own parameter. The edge is cut
//! where it crosses the boundary of an arc, and a piece is halved until the
//! Bernstein coefficients of `D W` are positive weights.

use std::cmp::Ordering;
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3, Vector3};

use super::{index_f64, ArcAxis, Spline};

/// The local parameter, as a fraction of a piece, within which the edge
/// meets the boundary of an arc where it is cut.
const BREAK_PARAMETER_TOLERANCE: f64 = 1e-12;
/// The smallest ratio of a weight of the pcurve to its largest weight.
const MIN_WEIGHT_RATIO: f64 = 1e-6;
/// Most halvings of a piece whose denominator has a coefficient below
/// [`MIN_WEIGHT_RATIO`].
// resource-cap: MAX_WEIGHT_HALVINGS = N
const MAX_WEIGHT_HALVINGS: usize = 16;
/// The widest angle about the axis that the control polygon of one piece
/// spans.
const PIECE_SWEEP: f64 = FRAC_PI_2;
/// Most halvings of a piece whose control polygon spans more than
/// [`PIECE_SWEEP`] about the axis, or has a control point at or past the
/// apex of a cone.
// resource-cap: MAX_SWEEP_HALVINGS = N
const MAX_SWEEP_HALVINGS: usize = 16;
/// The distance from the axis, as a fraction of the support's radius at the
/// control point, within which the control point has no angle about the
/// axis.
const AXIS_CLEARANCE: f64 = 1e-6;
/// The relative slack within which a piece's pcurve stays in its arc.
const SPAN_SLACK: f64 = 1e-9;
/// The fractions of a piece at which its pcurve is checked against it.
const SAMPLES: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
/// Most pieces of one projected edge.
// resource-cap: MAX_PROJECTED_PIECES = N
const MAX_PROJECTED_PIECES: usize = 4096;

/// A cylinder or a cone of circular section by its origin, its orthonormal
/// frame, its radius at the origin, and the slope of its radius along `z`.
#[derive(Clone, Copy, Debug)]
pub(in crate::writer) struct Support {
    pub(in crate::writer) origin: Point3,
    pub(in crate::writer) x: Vector3,
    pub(in crate::writer) y: Vector3,
    pub(in crate::writer) z: Vector3,
    pub(in crate::writer) radius: f64,
    pub(in crate::writer) slope: f64,
}

/// One Bézier piece of the edge in the support frame, with homogeneous
/// lanes `[X, Y, Z, W]`, its angle about the axis at its start, and the
/// angles of its control points relative to that start.
#[derive(Clone, Debug)]
struct Piece {
    domain: [f64; 2],
    poles: Vec<[f64; 4]>,
    start: f64,
    sweep: [f64; 2],
    end: f64,
}

/// An edge on a cylinder or a cone cut into Bézier pieces whose control
/// polygons each span at most [`PIECE_SWEEP`] about the axis, with
/// continuous angles from piece to piece.
#[derive(Clone, Debug)]
pub(in crate::writer) struct Projection {
    pieces: Vec<Piece>,
    radius: f64,
    slope: f64,
    tolerance: f64,
}

/// `angle` moved by whole turns into `(-π, π]`.
fn wrapped(angle: f64) -> f64 {
    let wrapped = (angle + PI).rem_euclid(TAU) - PI;
    if wrapped <= -PI {
        wrapped + TAU
    } else {
        wrapped
    }
}

/// The Bernstein coefficients of `poles` over `[0, at]` and `[at, 1]`.
fn split<const N: usize>(poles: &[[f64; N]], at: f64) -> (Vec<[f64; N]>, Vec<[f64; N]>) {
    let mut work = poles.to_vec();
    let count = work.len();
    let mut left = Vec::with_capacity(count);
    let mut right = Vec::with_capacity(count);
    for level in 0..count {
        left.push(work[0]);
        right.push(work[count - 1 - level]);
        for index in 0..count - 1 - level {
            work[index] = std::array::from_fn(|lane| {
                (1.0 - at) * work[index][lane] + at * work[index + 1][lane]
            });
        }
    }
    right.reverse();
    (left, right)
}

/// The value of the Bernstein polynomial `poles` at `at`.
fn value<const N: usize>(poles: &[[f64; N]], at: f64) -> [f64; N] {
    let mut work = poles.to_vec();
    for level in 1..work.len() {
        for index in 0..work.len() - level {
            work[index] = std::array::from_fn(|lane| {
                (1.0 - at) * work[index][lane] + at * work[index + 1][lane]
            });
        }
    }
    work.first().copied().unwrap_or([0.0; N])
}

/// The binomial coefficients of `degree`.
fn binomials(degree: usize) -> Vec<f64> {
    let mut row = vec![1.0];
    for _ in 0..degree {
        let mut next = vec![1.0; row.len() + 1];
        for index in 1..row.len() {
            next[index] = row[index - 1] + row[index];
        }
        row = next;
    }
    row
}

/// The Bernstein coefficients of the product of two Bernstein polynomials.
fn product(left: &[f64], right: &[f64]) -> Vec<f64> {
    let (first, second) = (left.len() - 1, right.len() - 1);
    let (left_binomials, right_binomials, binomials) = (
        binomials(first),
        binomials(second),
        binomials(first + second),
    );
    (0..=first + second)
        .map(|index| {
            (0..=index.min(first))
                .filter(|i| index - i <= second)
                .map(|i| {
                    left_binomials[i] * right_binomials[index - i] / binomials[index]
                        * left[i]
                        * right[index - i]
                })
                .sum()
        })
        .collect()
}

/// Adds to `roots` each parameter in `[lo, hi]` at which the Bernstein
/// polynomial `coefficients` over that interval changes sign, each to
/// within [`BREAK_PARAMETER_TOLERANCE`].
fn sign_changes(
    coefficients: &[f64],
    [lo, hi]: [f64; 2],
    roots: &mut Vec<f64>,
) -> Result<(), String> {
    let signs = coefficients
        .iter()
        .filter(|coefficient| **coefficient != 0.0)
        .map(|coefficient| *coefficient > 0.0)
        .collect::<Vec<_>>();
    let variations = signs.windows(2).filter(|pair| pair[0] != pair[1]).count();
    if variations == 0 {
        return Ok(());
    }
    if roots.len() >= MAX_PROJECTED_PIECES {
        return Err(format!(
            "the edge crosses the arcs of its surface more than the writer's limit of \
             {MAX_PROJECTED_PIECES} times"
        ));
    }
    let (first, last) = (coefficients[0], coefficients[coefficients.len() - 1]);
    if hi - lo <= BREAK_PARAMETER_TOLERANCE {
        roots.push(f64::midpoint(lo, hi));
        return Ok(());
    }
    let lanes = coefficients
        .iter()
        .map(|value| [*value])
        .collect::<Vec<_>>();
    if variations == 1 && first != 0.0 && last != 0.0 {
        let (mut below, mut above) = (0.0, 1.0);
        while (above - below) * (hi - lo) > BREAK_PARAMETER_TOLERANCE {
            let middle = f64::midpoint(below, above);
            let [at] = value(&lanes, middle);
            if at != 0.0 && (at > 0.0) == (first > 0.0) {
                below = middle;
            } else {
                above = middle;
            }
        }
        roots.push(lo + (hi - lo) * f64::midpoint(below, above));
        return Ok(());
    }
    let (left, right) = split(&lanes, 0.5);
    let middle = f64::midpoint(lo, hi);
    sign_changes(
        &left.iter().map(|[value]| *value).collect::<Vec<_>>(),
        [lo, middle],
        roots,
    )?;
    sign_changes(
        &right.iter().map(|[value]| *value).collect::<Vec<_>>(),
        [middle, hi],
        roots,
    )
}

impl Projection {
    /// The edge `spline`, a clamped spline over the edge's range, on
    /// `support`, which its pcurve meets within `tolerance`.
    pub(in crate::writer) fn new(
        spline: &Spline,
        support: &Support,
        tolerance: f64,
    ) -> Result<Self, String> {
        if spline
            .poles
            .iter()
            .any(|pole| pole[3].partial_cmp(&0.0) != Some(Ordering::Greater))
        {
            return Err("the edge has a weight that is not positive".into());
        }
        let origin = support.origin;
        let local = Spline {
            degree: spline.degree,
            knots: spline.knots.clone(),
            poles: spline
                .poles
                .iter()
                .map(|pole| {
                    let weight = pole[3];
                    let relative = Vector3::new(
                        pole[0] - weight * origin.x,
                        pole[1] - weight * origin.y,
                        pole[2] - weight * origin.z,
                    );
                    [
                        relative.dot(support.x),
                        relative.dot(support.y),
                        relative.dot(support.z),
                        weight,
                    ]
                })
                .collect(),
            rational: true,
        };
        let [lo, hi] = local.domain();
        let mut breaks = vec![lo];
        for knot in &local.knots[local.degree + 1..local.poles.len()] {
            if *knot > lo && *knot < hi && breaks.last() != Some(knot) {
                breaks.push(*knot);
            }
        }
        breaks.push(hi);
        if breaks.len() > MAX_PROJECTED_PIECES {
            return Err(format!(
                "the edge has {} knot spans, and the writer takes fewer than {MAX_PROJECTED_PIECES}",
                breaks.len() - 1
            ));
        }
        let mut projection = Self {
            pieces: Vec::new(),
            radius: support.radius,
            slope: support.slope,
            tolerance,
        };
        let mut start = None;
        for pair in breaks.windows(2) {
            let segment = local.window(pair[0], pair[1]).clamped(pair[0], pair[1])?;
            let first = segment.poles[0];
            let start_angle = match start {
                Some(angle) => angle,
                None => first[1].atan2(first[0]),
            };
            start = Some(projection.fit(segment.poles, [pair[0], pair[1]], start_angle, 0)?);
        }
        Ok(projection)
    }

    /// Adds the Bézier piece `poles` over `domain`, starting at the angle
    /// `start`, halved until each part spans at most [`PIECE_SWEEP`] and has
    /// each control point on the near side of the apex; the angle at its
    /// end.
    fn fit(
        &mut self,
        poles: Vec<[f64; 4]>,
        domain: [f64; 2],
        start: f64,
        depth: usize,
    ) -> Result<f64, String> {
        let local = |pole: &[f64; 4]| self.radius * pole[3] + self.slope * pole[2];
        let past_apex = poles
            .iter()
            .any(|pole| local(pole).partial_cmp(&0.0) != Some(Ordering::Greater));
        let relative = poles
            .iter()
            .map(|pole| {
                (!past_apex && pole[0].hypot(pole[1]) > AXIS_CLEARANCE * local(pole))
                    .then(|| wrapped(pole[1].atan2(pole[0]) - start))
            })
            .collect::<Option<Vec<_>>>();
        if let Some(relative) = relative {
            let sweep = relative
                .iter()
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], angle| {
                    [low.min(*angle), high.max(*angle)]
                });
            if sweep[1] - sweep[0] <= PIECE_SWEEP {
                if self.pieces.len() >= MAX_PROJECTED_PIECES {
                    return Err(format!(
                        "the edge needs more pieces than the writer's limit of \
                         {MAX_PROJECTED_PIECES}"
                    ));
                }
                let end = start + relative.last().copied().unwrap_or(0.0);
                self.pieces.push(Piece {
                    domain,
                    poles,
                    start,
                    sweep,
                    end,
                });
                return Ok(end);
            }
        }
        if depth >= MAX_SWEEP_HALVINGS {
            return Err(if past_apex {
                "the edge has a piece that keeps a control point at or past the apex of its cone"
            } else {
                "the edge has a piece that keeps a control polygon about or through the axis"
            }
            .into());
        }
        let (left, right) = split(&poles, 0.5);
        let middle = f64::midpoint(domain[0], domain[1]);
        let turned = self.fit(left, [domain[0], middle], start, depth + 1)?;
        self.fit(right, [middle, domain[1]], turned, depth + 1)
    }

    /// The angle and the height of the edge's start and end.
    pub(in crate::writer) fn ends(&self) -> [Point2; 2] {
        let height = |pole: Option<&[f64; 4]>| pole.map_or(0.0, |pole| pole[2] / pole[3]);
        let (first, last) = (self.pieces.first(), self.pieces.last());
        [
            Point2::new(
                first.map_or(0.0, |piece| piece.start),
                height(first.and_then(|piece| piece.poles.first())),
            ),
            Point2::new(
                last.map_or(0.0, |piece| piece.end),
                height(last.and_then(|piece| piece.poles.last())),
            ),
        ]
    }

    /// The box in angle and height that holds the control polygons.
    pub(in crate::writer) fn hull(&self) -> ([f64; 2], [f64; 2]) {
        let mut u = [f64::INFINITY, f64::NEG_INFINITY];
        let mut v = [f64::INFINITY, f64::NEG_INFINITY];
        for piece in &self.pieces {
            u = [
                u[0].min(piece.start + piece.sweep[0]),
                u[1].max(piece.start + piece.sweep[1]),
            ];
            for pole in &piece.poles {
                let height = pole[2] / pole[3];
                v = [v[0].min(height), v[1].max(height)];
            }
        }
        (u, v)
    }

    /// Moves every angle by `turns` whole turns.
    pub(in crate::writer) fn shift(&mut self, turns: f64) {
        for piece in &mut self.pieces {
            piece.start += turns * TAU;
            piece.end += turns * TAU;
        }
    }

    /// The pcurve in the parameters of the support's NURBS patch over the
    /// angular interval `angles`, whose height is its own parameter, running
    /// along the edge, or backward when `reversed`.
    pub(in crate::writer) fn pcurve(
        &self,
        angles: [f64; 2],
        reversed: bool,
    ) -> Result<Spline, String> {
        let axis = &ArcAxis::new(angles[0], angles[1], false)?;
        let breaks = (1..axis.spans)
            .map(|index| Ok(axis.lo + 2.0 * axis.half * index_f64(index)?))
            .collect::<Result<Vec<_>, String>>()?;
        let mut built = Built {
            radius: self.radius,
            slope: self.slope,
            tolerance: self.tolerance,
            axis,
            joined: None,
            count: 0,
        };
        for piece in &self.pieces {
            let mut roots = Vec::new();
            let (low, high) = (piece.start + piece.sweep[0], piece.start + piece.sweep[1]);
            for angle in breaks
                .iter()
                .filter(|angle| low < **angle && **angle < high)
            {
                let (cos, sin) = (angle.portable_cos(), angle.portable_sin());
                let across = piece
                    .poles
                    .iter()
                    .map(|pole| cos * pole[1] - sin * pole[0])
                    .collect::<Vec<_>>();
                sign_changes(&across, [0.0, 1.0], &mut roots)?;
            }
            roots.retain(|root| {
                *root > BREAK_PARAMETER_TOLERANCE && *root < 1.0 - BREAK_PARAMETER_TOLERANCE
            });
            roots.sort_by(f64::total_cmp);
            roots.dedup_by(|later, earlier| *later - *earlier <= BREAK_PARAMETER_TOLERANCE);
            let width = piece.domain[1] - piece.domain[0];
            let mut rest = piece.poles.clone();
            let mut done = 0.0;
            let mut parts = Vec::with_capacity(roots.len() + 1);
            for root in roots {
                let (part, after) = split(&rest, (root - done) / (1.0 - done));
                parts.push((
                    part,
                    [
                        piece.domain[0] + width * done,
                        piece.domain[0] + width * root,
                    ],
                ));
                rest = after;
                done = root;
            }
            parts.push((rest, [piece.domain[0] + width * done, piece.domain[1]]));
            for (poles, domain) in parts {
                let [x, y, ..] = value(&poles, 0.5);
                let middle = piece.start + wrapped(y.atan2(x) - piece.start);
                let span = axis.span_start(middle);
                built.add(&poles, domain, span, 0)?;
            }
        }
        let spline = built.joined.ok_or("the edge has no piece")?;
        Ok(if reversed { spline.reversed() } else { spline })
    }
}

/// The pcurve of a projected edge as its pieces are added.
struct Built<'a> {
    radius: f64,
    slope: f64,
    tolerance: f64,
    axis: &'a ArcAxis,
    joined: Option<Spline>,
    count: usize,
}

impl Built<'_> {
    /// Appends the pcurve of the edge piece `poles` over `domain`, which
    /// lies in the arc that starts at `span`, halved until its weights are
    /// positive.
    fn add(
        &mut self,
        poles: &[[f64; 4]],
        domain: [f64; 2],
        span: f64,
        depth: usize,
    ) -> Result<(), String> {
        let axis = self.axis;
        let middle = span + axis.half;
        let (cos, sin) = (middle.portable_cos(), middle.portable_sin());
        let denominator = poles
            .iter()
            .map(|pole| {
                self.radius * pole[3] + self.slope * pole[2] + cos * pole[0] + sin * pole[1]
            })
            .collect::<Vec<_>>();
        let weights = poles.iter().map(|pole| pole[3]).collect::<Vec<_>>();
        let common = product(&denominator, &weights);
        let largest = common
            .iter()
            .fold(0.0_f64, |largest, weight| largest.max(weight.abs()));
        if common.iter().any(|weight| {
            weight.partial_cmp(&(MIN_WEIGHT_RATIO * largest)) != Some(Ordering::Greater)
        }) {
            if depth >= MAX_WEIGHT_HALVINGS {
                return Err(
                    "the denominator of the projected pcurve keeps a weight that is not positive"
                        .into(),
                );
            }
            let (left, right) = split(poles, 0.5);
            let half = f64::midpoint(domain[0], domain[1]);
            self.add(&left, [domain[0], half], span, depth + 1)?;
            return self.add(&right, [half, domain[1]], span, depth + 1);
        }
        if self.count >= MAX_PROJECTED_PIECES {
            return Err(format!(
                "the projected pcurve needs more pieces than the writer's limit of \
                 {MAX_PROJECTED_PIECES}"
            ));
        }
        self.count += 1;
        let tangent = (axis.half / 2.0).portable_tan();
        let scale = axis.half / tangent;
        let numerator = poles
            .iter()
            .zip(&denominator)
            .map(|(pole, denominator)| {
                middle * denominator + scale * (cos * pole[1] - sin * pole[0])
            })
            .collect::<Vec<_>>();
        let heights = poles.iter().map(|pole| pole[2]).collect::<Vec<_>>();
        let along = product(&numerator, &weights);
        let up = product(&heights, &denominator);
        let degree = 2 * (poles.len() - 1);
        let pcurve = (0..=degree)
            .map(|index| [along[index], up[index], 0.0, common[index]])
            .collect::<Vec<_>>();
        for fraction in SAMPLES {
            let edge = value(poles, fraction);
            let patch = value(&pcurve, fraction);
            let (along, height) = (patch[0] / patch[3], patch[1] / patch[3]);
            let ratio = (along - span) / axis.half - 1.0;
            if ratio.abs() > 1.0 + SPAN_SLACK {
                return Err(format!(
                    "the projected pcurve leaves its arc at the edge parameter {}",
                    domain[0] + (domain[1] - domain[0]) * fraction
                ));
            }
            let angle = middle + 2.0 * (ratio * tangent).portable_atan();
            let radius = self.radius + self.slope * height;
            let miss = Vector3::new(
                edge[0] / edge[3] - radius * angle.portable_cos(),
                edge[1] / edge[3] - radius * angle.portable_sin(),
                edge[2] / edge[3] - height,
            )
            .norm();
            if !matches!(
                miss.partial_cmp(&self.tolerance),
                Some(Ordering::Less | Ordering::Equal)
            ) {
                return Err(format!(
                    "the projected pcurve misses its edge by {miss} at the edge parameter {}",
                    domain[0] + (domain[1] - domain[0]) * fraction
                ));
            }
        }
        let spline = Spline {
            degree,
            knots: std::iter::repeat_n(domain[0], degree + 1)
                .chain(std::iter::repeat_n(domain[1], degree + 1))
                .collect(),
            poles: pcurve,
            rational: true,
        };
        self.joined = Some(match self.joined.take() {
            None => spline,
            Some(previous) => previous.join(spline)?,
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests;
