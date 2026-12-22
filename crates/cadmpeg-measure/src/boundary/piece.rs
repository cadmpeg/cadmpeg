// SPDX-License-Identifier: Apache-2.0
//! One boundary piece: a parameter interval with its image in the carrier's
//! parameter plane and in model space.

use crate::{fast_map, FastMap};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use cadmpeg_ir::geometry::pcurve::PcurveGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::topology::Coedge;
use cadmpeg_ir::units::FiniteVector3;

use super::pcurve::Span;
use crate::canonical::column::PcurveSpanPower;
use crate::canonical::curve::CurveChart;
use crate::canonical::surface::{Chart, Partials};
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::reason::UnavailableReason;
use crate::report::UvSource;

/// Samples of one piece's unwrap reference or polyline.
// resource-cap: MAX_NESTING_SAMPLES_PER_PIECE = 4
const MAX_NESTING_SAMPLES_PER_PIECE: usize = 1 << 10;

/// Golden-section steps of the search for a singular point of the carrier
/// between two samples whose parameter image jumps.
// resource-cap: MAX_SINGULAR_APPROACH_STEPS = 4
const MAX_SINGULAR_APPROACH_STEPS: usize = 64;

/// Bisection steps of the search for the parameter where a piece enters the
/// allowance of a singular point of the carrier.
// resource-cap: MAX_SINGULAR_ENTRY_STEPS = 4
const MAX_SINGULAR_ENTRY_STEPS: usize = 64;

/// False-position steps of the search for the parameter where a piece's
/// parameter image crosses a knot value.
// resource-cap: MAX_KNOT_CROSSING_STEPS = 4
const MAX_KNOT_CROSSING_STEPS: usize = 64;

/// The step, relative to the piece's parameter span, at which the search
/// for a knot crossing stops.
const KNOT_CROSSING_RESOLUTION: f64 = 1.0e-9;

/// Passes through singular points of the carrier at which one inverted
/// curve interval splits into pieces.
// resource-cap: MAX_SINGULAR_CROSSINGS_PER_PIECE = 4
const MAX_SINGULAR_CROSSINGS_PER_PIECE: usize = 4;

/// An inverted curve interval: its piece, or the parameter inside it where
/// the curve passes through a singular point of the carrier.
enum Inversion<'ir> {
    Piece(Box<Piece<'ir>>),
    Crossing(f64),
}

/// Where a piece's points come from.
#[derive(Clone)]
pub(crate) enum Source<'ir> {
    /// A 3D curve interval inverted onto the carrier.
    Curve(Arc<CurveChart<'ir>>),
    /// A pcurve use mapped through the carrier.
    Pcurve {
        span: Span<'ir>,
        chart: Arc<Chart<'ir>>,
    },
    /// A straight parameter segment whose image is one model point.
    Segment {
        from: [f64; 2],
        to: [f64; 2],
        point: Point3,
        /// Whether the segment runs along a line where `u` is not defined.
        singular: bool,
    },
}

/// The coedge a piece belongs to and how it is resolved.
#[derive(Clone, Copy)]
pub(crate) struct CoedgeUse<'ir> {
    pub(crate) coedge: &'ir Coedge,
    pub(crate) uv_source: UvSource,
    pub(crate) alpha: f64,
}

/// A piece's point, tangent and parameter-plane image at one parameter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sample {
    pub(crate) uv: [f64; 2],
    pub(crate) duv: [f64; 2],
    /// The uncertainty of `uv`: the Gauss–Newton step that remains from `uv`
    /// to the boundary point, plus the chart's own uncertainty of the
    /// parameters there; infinite for a parameter the chart does not
    /// determine at the sample's point.
    pub(crate) uncertainty: [f64; 2],
    /// The surface area per unit of the piece parameter that the remaining
    /// Gauss–Newton step sweeps: `|N|` times the parameter-plane area the
    /// step spans with `duv`, leaving out the parts of the step that leave
    /// the domain. A step along the path only moves the point along it, and
    /// to first order sweeps nothing.
    pub(crate) swept: f64,
}

/// One piece of a loop, in traversal order from `t0` to `t1`.
pub(crate) struct Piece<'ir> {
    pub(crate) coedge: Option<&'ir Coedge>,
    pub(crate) source: Source<'ir>,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
    /// Whole periods added to the piece's parameter-plane image.
    pub(crate) shift: [f64; 2],
    pub(crate) uv_source: UvSource,
    /// The largest distance between a reference point and its inverted
    /// surface point.
    pub(crate) off_surface: f64,
    /// Unwrapped parameter-plane samples `(t, uv)` from `t0` to `t1`,
    /// without the shift.
    reference: Vec<(f64, [f64; 2])>,
    periods: [Option<f64>; 2],
    /// The distance within which a point is at a singular point of the
    /// chart.
    alpha: f64,
    /// Per end, the parameter where the piece enters the allowance of a
    /// singular point and the lifted `u` it keeps from there to that end.
    held: [Option<(f64, f64)>; 2],
    /// Per axis, the parameters where the piece crosses a knot line.
    knot_crossings: [OnceLock<Vec<f64>>; 2],
    /// Cached unshifted samples keyed by `t.to_bits()` for inverted NURBS /
    /// extrusion curve pieces shared across area and flux quadratures.
    sample_cache: Mutex<FastMap<u64, Sample>>,
    /// Cached unshifted `(uv, work_units)` keyed by `t.to_bits()` for inverted
    /// `Source::Curve` pieces (repaying exact `WorkBudget` on hit).
    uv_cache: Mutex<FastMap<u64, ([f64; 2], usize)>>,
    /// Cached power-basis span coefficients for a NURBS pcurve piece.
    pcurve_power: Mutex<Option<PcurveSpanPower>>,
}

/// Cached sample `(t, raw_uv, singular, distance, work_units)` kept across
/// interval-doubling iterations in `Piece::inverted_interval`.
type PrevIntervalSample = (f64, [f64; 2], bool, f64, Option<usize>);

/// Unshifted samples a piece keeps.
// resource-cap: MAX_KEPT_SAMPLES = N
const MAX_KEPT_SAMPLES: usize = 512;

impl Clone for Piece<'_> {
    fn clone(&self) -> Self {
        Self {
            coedge: self.coedge,
            source: self.source.clone(),
            t0: self.t0,
            t1: self.t1,
            shift: self.shift,
            uv_source: self.uv_source,
            off_surface: self.off_surface,
            reference: self.reference.clone(),
            periods: self.periods,
            alpha: self.alpha,
            held: self.held,
            knot_crossings: self.knot_crossings.clone(),
            sample_cache: Mutex::new(self.samples().clone()),
            uv_cache: Mutex::new(
                self.uv_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            ),
            pcurve_power: Mutex::new(
                *self
                    .pcurve_power
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            ),
        }
    }
}

/// The knot values strictly between the coordinates `a` and `b`. On a
/// periodic axis a knot counts at its first whole-period translate above
/// the lower coordinate; a pair whose coordinates span more than a period
/// may hide further crossings, which only leaves their kinks to the
/// quadrature's subdivision.
fn bracketed(
    values: &[f64],
    period: Option<f64>,
    a: f64,
    b: f64,
) -> impl Iterator<Item = f64> + '_ {
    let low = if a < b { a } else { b };
    let values = if period.is_none() {
        let start = values.partition_point(|&v| v <= low);
        let rest = &values[start..];
        &rest[..rest.partition_point(|&v| v < a.max(b))]
    } else {
        values
    };
    values.iter().filter_map(move |&value| {
        let value = match period {
            Some(period) if period > 0.0 => {
                let mut shifted = value + ((low - value) / period).ceil() * period;
                if shifted <= low {
                    shifted += period;
                }
                shifted
            }
            _ => value,
        };
        ((a < value && value < b) || (b < value && value < a)).then_some(value)
    })
}

impl<'ir> Piece<'ir> {
    /// A synthesized segment from `from` to `to` at one model point.
    pub(crate) fn segment(from: [f64; 2], to: [f64; 2], point: Point3, singular: bool) -> Self {
        Self {
            coedge: None,
            source: Source::Segment {
                from,
                to,
                point,
                singular,
            },
            t0: 0.0,
            t1: 1.0,
            shift: [0.0, 0.0],
            uv_source: UvSource::Synthesized,
            off_surface: 0.0,
            reference: vec![(0.0, from), (1.0, to)],
            periods: [None, None],
            alpha: 0.0,
            held: [None, None],
            knot_crossings: [OnceLock::new(), OnceLock::new()],
            sample_cache: Mutex::new(fast_map()),
            uv_cache: Mutex::new(fast_map()),
            pcurve_power: Mutex::new(None),
        }
    }

    /// A pcurve use on `chart`, traversed from `span.t0` to `span.t1`.
    pub(crate) fn pcurve(
        span: Span<'ir>,
        chart: &Chart<'ir>,
        use_: CoedgeUse<'ir>,
        off_surface: f64,
    ) -> Self {
        Self {
            coedge: Some(use_.coedge),
            source: Source::Pcurve {
                span,
                chart: Arc::new(chart.clone()),
            },
            t0: span.t0,
            t1: span.t1,
            shift: [0.0, 0.0],
            uv_source: use_.uv_source,
            off_surface,
            reference: Vec::new(),
            periods: chart.periods(),
            alpha: use_.alpha,
            held: [None, None],
            knot_crossings: [OnceLock::new(), OnceLock::new()],
            sample_cache: Mutex::new(fast_map()),
            uv_cache: Mutex::new(fast_map()),
            pcurve_power: Mutex::new(None),
        }
    }

    /// The pcurve piece lifted continuously onto a periodic chart when its
    /// stored image takes an angle on its principal branch. A piece that does
    /// not unwrap within the sample cap keeps its stored image.
    pub(crate) fn unwrapped(mut self, eval: &Eval<'_, '_>) -> Measure<Self> {
        let Source::Pcurve { span, .. } = &self.source else {
            return Ok(self);
        };
        if self.periods.iter().all(Option::is_none) || !principal_branch(span.geometry) {
            return Ok(self);
        }
        let mut count = 4_usize;
        while count <= MAX_NESTING_SAMPLES_PER_PIECE {
            let mut samples = Vec::with_capacity(count + 1);
            for index in 0..=count {
                let t = interpolate(self.t0, self.t1, index, count);
                samples.push((t, span.uv(eval, t)?, false));
            }
            let (reference, smooth) = unwrap(self.periods, &samples)?;
            if smooth {
                self.reference = reference;
                return Ok(self);
            }
            count *= 2;
        }
        Ok(self)
    }

    /// The stored pcurve image at `t`, lifted onto the piece's reference.
    fn pcurve_uv(&self, raw: [f64; 2], t: f64) -> [f64; 2] {
        if self.reference.is_empty() {
            raw
        } else {
            nearest(self.periods, raw, self.reference_at(t))
        }
    }

    /// A pole segment of a degenerate coedge from `from` to `to` at `point`.
    pub(crate) fn pole(coedge: &'ir Coedge, from: [f64; 2], to: [f64; 2], point: Point3) -> Self {
        Self {
            coedge: Some(coedge),
            uv_source: UvSource::Pole,
            ..Self::segment(from, to, point, true)
        }
    }

    /// Whether the piece is a synthesized segment along a singular line.
    pub(crate) const fn singular_segment(&self) -> bool {
        matches!(self.source, Source::Segment { singular: true, .. })
    }

    /// Move the end of a synthesized segment by `delta` in `u`.
    pub(crate) fn extend_segment(&mut self, delta: f64) {
        if let Source::Segment { to, .. } = &mut self.source {
            to[0] += delta;
            if let Some((_, end)) = self.reference.last_mut() {
                end[0] += delta;
            }
        }
    }

    /// A curve interval inverted onto `chart` as pieces in traversal order.
    /// The interval splits at each parameter inside it where the curve
    /// passes through a singular point of the carrier, so that the pieces
    /// meet there.
    pub(crate) fn inverted(
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        curve: &Arc<CurveChart<'ir>>,
        interval: [f64; 2],
        use_: CoedgeUse<'ir>,
    ) -> Measure<Vec<Self>> {
        let mut pieces = Vec::new();
        let mut pending = vec![interval];
        let mut crossings = 0_usize;
        while let Some([t0, t1]) = pending.pop() {
            match Self::inverted_interval(eval, chart, Arc::clone(curve), [t0, t1], use_)? {
                Inversion::Piece(piece) => pieces.push(*piece),
                Inversion::Crossing(t) => {
                    crossings += 1;
                    if crossings > MAX_SINGULAR_CROSSINGS_PER_PIECE {
                        return Err(MeasureFailure::unavailable(
                            UnavailableReason::EvaluationWorkExhausted,
                            None,
                            "the curve passes through more singular points of the surface than the crossing cap",
                        ));
                    }
                    pending.push([t, t1]);
                    pending.push([t0, t]);
                }
            }
        }
        Ok(pieces)
    }

    /// One curve interval inverted onto `chart`, with an unwrap reference
    /// fine enough that consecutive samples differ by less than a quarter
    /// period, or the parameter where the curve passes through a singular
    /// point of the carrier inside the interval.
    fn inverted_interval(
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        curve: Arc<CurveChart<'ir>>,
        [t0, t1]: [f64; 2],
        use_: CoedgeUse<'ir>,
    ) -> Measure<Inversion<'ir>> {
        let alpha = use_.alpha;
        let periods = chart.periods();
        let mut count = 4_usize;
        let mut prev_samples: Vec<PrevIntervalSample> = Vec::new();
        let (mut reference, off_surface) = loop {
            let mut cur_samples: Vec<PrevIntervalSample> = Vec::with_capacity(count + 1);
            let mut raw_samples: Vec<(f64, [f64; 2], bool)> = Vec::with_capacity(count + 1);
            let mut off_surface: f64 = 0.0;
            let mut seed: Option<[f64; 2]> = None;
            for index in 0..=count {
                if index % 2 == 0 {
                    if let Some(&(t, raw, singular, distance, Some(units))) =
                        prev_samples.get(index / 2)
                    {
                        if eval.work.repay(eval.ctx, units) {
                            seed = Some(raw);
                            off_surface = off_surface.max(distance);
                            raw_samples.push((t, raw, singular));
                            cur_samples.push((t, raw, singular, distance, Some(units)));
                            continue;
                        }
                    }
                }
                let t = interpolate(t0, t1, index, count);
                let (result, units) = eval.work.charged(eval.ctx, || -> Measure<_> {
                    let point = curve.point(eval, t)?;
                    let Some((raw, maybe_partials)) =
                        chart.invert_with_partials(eval, point, seed, alpha)?
                    else {
                        return Err(MeasureFailure::unavailable(
                            UnavailableReason::BoundaryInversionFailed,
                            None,
                            "a boundary point does not invert onto the surface",
                        ));
                    };
                    let surface_point = match maybe_partials {
                        Some(partials) => partials.point,
                        None => chart.partials(eval, raw[0], raw[1])?.point,
                    };
                    let distance = surface_point.distance(point);
                    if distance.is_nan() || distance > alpha {
                        return Err(MeasureFailure::unavailable(
                            UnavailableReason::BoundaryInversionFailed,
                            None,
                            format!("a boundary point lies {distance} mm off the surface"),
                        ));
                    }
                    Ok((raw, distance, chart.singular_at(point, alpha)))
                });
                let (raw, distance, singular) = result?;
                seed = Some(raw);
                off_surface = off_surface.max(distance);
                raw_samples.push((t, raw, singular));
                cur_samples.push((t, raw, singular, distance, units));
            }
            if let Some(bracket) = interior_singular_bracket(&raw_samples) {
                return crossing(eval, chart, &curve, bracket, [t0, t1], alpha)
                    .map(Inversion::Crossing);
            }
            let (reference, smooth) = unwrap(periods, &raw_samples)?;
            if smooth {
                break (reference, off_surface);
            }
            if count >= MAX_NESTING_SAMPLES_PER_PIECE {
                if let Some(bracket) = singular_jump(eval, chart, &curve, &raw_samples, alpha)? {
                    return crossing(eval, chart, &curve, bracket, [t0, t1], alpha)
                        .map(Inversion::Crossing);
                }
                return Err(MeasureFailure::unavailable(
                    UnavailableReason::EvaluationWorkExhausted,
                    None,
                    "the piece's parameter image could not be unwrapped within the sample cap",
                ));
            }
            prev_samples = cur_samples;
            count *= 2;
        };
        let held = held_ends(eval, chart, &curve, &mut reference, alpha)?;
        Ok(Inversion::Piece(Box::new(Self {
            coedge: Some(use_.coedge),
            source: Source::Curve(curve),
            t0,
            t1,
            shift: [0.0, 0.0],
            uv_source: use_.uv_source,
            off_surface,
            reference,
            periods,
            alpha,
            held,
            knot_crossings: [OnceLock::new(), OnceLock::new()],
            sample_cache: Mutex::new(fast_map()),
            uv_cache: Mutex::new(fast_map()),
            pcurve_power: Mutex::new(None),
        })))
    }

    /// The `u` the piece keeps at `t` inside the allowance of a singular
    /// point at one of its ends.
    fn held_u(&self, t: f64) -> Option<f64> {
        let [start, end] = self.held;
        let forward = self.t1 >= self.t0;
        start
            .filter(|(entry, _)| (t <= *entry) == forward)
            .or_else(|| end.filter(|(entry, _)| (t >= *entry) == forward))
            .map(|(_, u)| u)
    }

    /// The reference lift at `t`, interpolated between samples.
    fn reference_at(&self, t: f64) -> [f64; 2] {
        let span = self.t1 - self.t0;
        let fraction = if span == 0.0 {
            0.0
        } else {
            ((t - self.t0) / span).clamp(0.0, 1.0)
        };
        let first = self.reference.first().map_or([0.0; 2], |(_, uv)| *uv);
        let Some(last) = self.reference.len().checked_sub(1) else {
            return first;
        };
        let Some(last_f) = cadmpeg_core::convert::f64_from_index(last) else {
            return first;
        };
        let position = fraction * last_f;
        let Some(index) = cadmpeg_core::convert::truncate_f64_to_usize(position.floor()) else {
            return first;
        };
        let index = match last.checked_sub(1) {
            Some(limit) => index.min(limit),
            None => 0,
        };
        let (Some((ta, a)), Some((tb, b))) =
            (self.reference.get(index), self.reference.get(index + 1))
        else {
            return self.reference.first().map_or([0.0; 2], |(_, uv)| *uv);
        };
        let local = if tb == ta {
            0.0
        } else {
            ((t - ta) / (tb - ta)).clamp(0.0, 1.0)
        };
        [a[0] + (b[0] - a[0]) * local, a[1] + (b[1] - a[1]) * local]
    }

    /// The lifted parameters of a curve point at `t`, whether the point is
    /// singular, and the surface partials at the inverted parameters when
    /// already computed. At a singular point `u` is the reference lift.
    fn lifted_with_partials(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        t: f64,
        point: Point3,
    ) -> Measure<([f64; 2], bool, Option<Partials>)> {
        let reference = self.reference_at(t);
        let (raw, maybe_partials) = self.inversion(eval, chart, reference, point)?;
        Ok(if let Some(u) = self.held_u(t) {
            let partials = maybe_partials.filter(|_| u == raw[0]);
            ([u, raw[1]], true, partials)
        } else if chart.singular_at(point, self.alpha) {
            let partials = maybe_partials.filter(|_| reference[0] == raw[0]);
            ([reference[0], raw[1]], true, partials)
        } else {
            (nearest(self.periods, raw, reference), false, maybe_partials)
        })
    }

    /// The parameters the chart inverts `point` to from the seed of the
    /// `reference` lift, and the surface partials there when computed.
    fn inversion(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        reference: [f64; 2],
        point: Point3,
    ) -> Measure<([f64; 2], Option<Partials>)> {
        let seed = domain_seed(chart, self.periods, reference);
        chart
            .invert_with_partials(eval, point, Some(seed), self.alpha)?
            .ok_or_else(|| {
                MeasureFailure::unavailable(
                    UnavailableReason::BoundaryInversionFailed,
                    None,
                    "a boundary point does not invert onto the surface",
                )
            })
    }

    /// The magnitude of the Gauss–Newton step, per parameter, that remains
    /// from the inversion of the curve point at `t` to that point; zero on
    /// a synthesized or pcurve piece, whose parameters are not inverted.
    /// Where the partials have no full rank, each parameter takes the
    /// projection onto its own partial. A `u` held at a singular point is
    /// not inverted and takes none.
    pub(crate) fn inversion_step(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        t: f64,
    ) -> Measure<[f64; 2]> {
        let Source::Curve(curve) = &self.source else {
            return Ok([0.0; 2]);
        };
        let point = curve.point(eval, t)?;
        let (raw, maybe_partials) = self.inversion(eval, chart, self.reference_at(t), point)?;
        let partials = match maybe_partials {
            Some(partials) => partials,
            None => chart.partials(eval, raw[0], raw[1])?,
        };
        let residual = point.vector_from(partials.point);
        let step = parameter_velocity(partials.du, partials.dv, residual).unwrap_or_else(|_| {
            [
                projection(residual, partials.du),
                projection(residual, partials.dv),
            ]
        });
        let [du, dv] = boxed(
            chart.domain(),
            self.periods,
            raw,
            step,
            [partials.du, partials.dv],
            residual,
        )
        .map(f64::abs);
        let held = self.held_u(t).is_some() || chart.singular_at(point, self.alpha);
        Ok([if held { 0.0 } else { du }, dv])
    }

    /// The lifted parameters of a curve point at `t`, and whether the point
    /// is singular. At a singular point `u` is the reference lift.
    fn lifted(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        t: f64,
        point: Point3,
    ) -> Measure<([f64; 2], bool)> {
        let (uv, singular, _) = self.lifted_with_partials(eval, chart, t, point)?;
        Ok((uv, singular))
    }

    /// The piece at parameter `t`.
    pub(crate) fn sample(&self, eval: &Eval<'_, '_>, chart: &Chart<'_>, t: f64) -> Measure<Sample> {
        match &self.source {
            Source::Segment { from, to, .. } => Ok(Sample {
                uv: self.segment_uv(*from, *to, t),
                duv: [to[0] - from[0], to[1] - from[1]],
                uncertainty: [0.0; 2],
                swept: 0.0,
            }),
            Source::Pcurve { span, .. } => {
                let mut cache = self
                    .pcurve_power
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let (uv, duv) = span.uv_duv_cached(eval, t, &mut cache)?;
                drop(cache);
                let uv = self.pcurve_uv(uv, t);
                Ok(Sample {
                    uv: [uv[0] + self.shift[0], uv[1] + self.shift[1]],
                    duv,
                    uncertainty: [0.0; 2],
                    swept: 0.0,
                })
            }
            Source::Curve(curve) => {
                let cached = self.samples().get(&t.to_bits()).copied();
                let unshifted = match cached {
                    Some(cached) => cached,
                    None => {
                        let computed = self.curve_sample(eval, chart, curve, t)?;
                        self.keep_sample(t, computed);
                        computed
                    }
                };
                Ok(self.shifted(unshifted))
            }
        }
    }

    /// The samples the piece keeps.
    fn samples(&self) -> std::sync::MutexGuard<'_, FastMap<u64, Sample>> {
        self.sample_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Keep `sample`, the unshifted sample at `t`, while the piece keeps
    /// fewer than [`MAX_KEPT_SAMPLES`].
    pub(crate) fn keep_sample(&self, t: f64, sample: Sample) {
        let mut samples = self.samples();
        if samples.len() < MAX_KEPT_SAMPLES {
            samples.insert(t.to_bits(), sample);
        }
    }

    /// Whether [`Self::sample`] at `t` reads a sample the piece keeps.
    pub(crate) fn keeps_sample(&self, t: f64) -> bool {
        matches!(self.source, Source::Curve(_)) && self.samples().contains_key(&t.to_bits())
    }

    /// [`Self::sample`] at `t` without the samples the piece keeps: the
    /// sample, and for a curve piece the unshifted sample that
    /// [`Self::sample`] would keep.
    pub(crate) fn sample_ahead(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        t: f64,
    ) -> Measure<(Sample, Option<Sample>)> {
        match &self.source {
            Source::Curve(curve) => {
                let unshifted = self.curve_sample(eval, chart, curve, t)?;
                Ok((self.shifted(unshifted), Some(unshifted)))
            }
            _ => Ok((self.sample(eval, chart, t)?, None)),
        }
    }

    fn shifted(&self, sample: Sample) -> Sample {
        Sample {
            uv: [sample.uv[0] + self.shift[0], sample.uv[1] + self.shift[1]],
            ..sample
        }
    }

    /// The unshifted sample of the inverted curve `curve` at `t`.
    fn curve_sample(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        curve: &CurveChart<'_>,
        t: f64,
    ) -> Measure<Sample> {
        let (point, tangent) = curve.point_and_tangent(eval, t)?;
        let (lifted, singular, maybe_partials) =
            self.lifted_with_partials(eval, chart, t, point)?;
        let (partials, foot_velocity) = match (chart, maybe_partials) {
            (_, Some(partials)) => (partials, None),
            (Chart::Canal(canal), None) if !singular => {
                canal.foot_partials(eval, lifted, point, tangent)?
            }
            (_, None) => (chart.partials(eval, lifted[0], lifted[1])?, None),
        };
        let duv = match foot_velocity {
            Some(duv) => duv,
            None if singular => singular_velocity(partials.dv, tangent)?,
            None => parameter_velocity(partials.du, partials.dv, tangent)?,
        };
        let residual = point.vector_from(partials.point);
        let remaining = if singular {
            singular_velocity(partials.dv, residual)
        } else {
            parameter_velocity(partials.du, partials.dv, residual)
        }
        .unwrap_or([f64::INFINITY; 2]);
        let chart_uncertainty = match chart {
            Chart::Canal(canal) => canal.parameter_uncertainty(eval, lifted, &partials)?,
            _ => [0.0; 2],
        };
        let uncertainty = [
            remaining[0].abs() + chart_uncertainty[0],
            remaining[1].abs() + chart_uncertainty[1],
        ];
        let swept = if remaining.iter().all(|step| step.is_finite()) {
            let [du, dv] = boxed(
                chart.domain(),
                self.periods,
                lifted,
                remaining,
                [partials.du, partials.dv],
                residual,
            );
            partials.du.cross(partials.dv).norm() * (du * duv[1] - dv * duv[0]).abs()
        } else {
            f64::INFINITY
        };
        Ok(Sample {
            uv: lifted,
            duv,
            uncertainty,
            swept,
        })
    }

    fn segment_uv(&self, from: [f64; 2], to: [f64; 2], t: f64) -> [f64; 2] {
        [
            from[0] + (to[0] - from[0]) * t + self.shift[0],
            from[1] + (to[1] - from[1]) * t + self.shift[1],
        ]
    }

    /// The lifted parameters at `t`, without the parameter velocity.
    pub(crate) fn uv(&self, eval: &Eval<'_, '_>, chart: &Chart<'_>, t: f64) -> Measure<[f64; 2]> {
        match &self.source {
            Source::Segment { from, to, .. } => Ok(self.segment_uv(*from, *to, t)),
            Source::Pcurve { span, .. } => {
                let mut cache = self
                    .pcurve_power
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                let uv = span.uv_cached(eval, t, &mut cache)?;
                drop(cache);
                let uv = self.pcurve_uv(uv, t);
                Ok([uv[0] + self.shift[0], uv[1] + self.shift[1]])
            }
            Source::Curve(curve) => {
                let key = t.to_bits();
                let cached = self
                    .uv_cache
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .get(&key)
                    .copied();
                if let Some((lifted, units)) = cached {
                    if eval.work.repay(eval.ctx, units) {
                        return Ok([lifted[0] + self.shift[0], lifted[1] + self.shift[1]]);
                    }
                }
                let (result, units) = eval.work.charged(eval.ctx, || -> Measure<_> {
                    let point = curve.point(eval, t)?;
                    let (lifted, _) = self.lifted(eval, chart, t, point)?;
                    Ok(lifted)
                });
                let lifted = result?;
                if let Some(units) = units {
                    let mut cache = self.uv_cache.lock().unwrap_or_else(PoisonError::into_inner);
                    if cache.len() < MAX_KEPT_SAMPLES {
                        cache.insert(key, (lifted, units));
                    }
                }
                Ok([lifted[0] + self.shift[0], lifted[1] + self.shift[1]])
            }
        }
    }

    pub(crate) fn start_uv(&self, eval: &Eval<'_, '_>, chart: &Chart<'_>) -> Measure<[f64; 2]> {
        self.uv(eval, chart, self.t0)
    }

    pub(crate) fn end_uv(&self, eval: &Eval<'_, '_>, chart: &Chart<'_>) -> Measure<[f64; 2]> {
        self.uv(eval, chart, self.t1)
    }

    pub(crate) fn start_point(&self, eval: &Eval<'_, '_>) -> Measure<Point3> {
        self.point(eval, self.t0)
    }

    pub(crate) fn end_point(&self, eval: &Eval<'_, '_>) -> Measure<Point3> {
        self.point(eval, self.t1)
    }

    /// The model point at `t`.
    pub(crate) fn point(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<Point3> {
        match &self.source {
            Source::Segment { point, .. } => Ok(*point),
            Source::Curve(curve) => curve.point(eval, t),
            Source::Pcurve { span, chart } => {
                let uv = span.uv(eval, t)?;
                chart.point(eval, uv[0], uv[1])
            }
        }
    }

    /// Parameters inside the piece where its curve's smoothness may break.
    pub(crate) fn breaks(&self) -> Vec<f64> {
        match &self.source {
            Source::Curve(curve) => {
                let mut breaks = curve.breaks();
                breaks.extend(self.held.iter().flatten().map(|(entry, _)| *entry));
                breaks
            }
            Source::Pcurve { span, .. } => span.breaks(),
            Source::Segment { .. } => Vec::new(),
        }
    }

    /// The parameters where the piece's `axis` coordinate crosses a knot
    /// line of a NURBS chart, computed once per piece and axis. The interior
    /// knots count on an open axis; on a periodic axis every knot of one
    /// period counts at each of its whole-period translates.
    pub(crate) fn knot_crossings(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        axis: usize,
    ) -> Measure<Vec<f64>> {
        if let Some(crossings) = self.knot_crossings[axis].get() {
            return Ok(crossings.clone());
        }
        let Chart::Nurbs(nurbs) = chart else {
            return Ok(Vec::new());
        };
        let [low, high] = nurbs.domain[axis];
        let period = nurbs.periods[axis];
        let mut knots = if axis == 0 {
            nurbs.u_breaks()
        } else {
            nurbs.v_breaks()
        };
        knots.retain(|knot| (low < *knot || (period.is_some() && low == *knot)) && *knot < high);
        knots.dedup();
        let crossings = self.crossings(eval, chart, axis, &knots, period)?;
        Ok(self.knot_crossings[axis].get_or_init(|| crossings).clone())
    }

    /// The parameters where the piece's `axis` coordinate crosses one of
    /// `values`, by Illinois false-position steps between consecutive
    /// reference samples, breaks and ends whose coordinates bracket the
    /// value.
    fn crossings(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        axis: usize,
        values: &[f64],
        period: Option<f64>,
    ) -> Measure<Vec<f64>> {
        let (low, high) = (self.t0.min(self.t1), self.t0.max(self.t1));
        let resolution = KNOT_CROSSING_RESOLUTION * (high - low);
        let mut scan: Vec<f64> = [self.t0, self.t1]
            .into_iter()
            .chain(self.reference.iter().map(|(t, _)| *t))
            .chain(self.breaks())
            .filter(|t| (low..=high).contains(t))
            .collect();
        scan.sort_by(f64::total_cmp);
        scan.dedup();
        let mut samples = Vec::with_capacity(scan.len());
        let mut references = fast_map();
        for (t, uv) in &self.reference {
            references.entry(t.to_bits()).or_insert(uv[axis]);
        }
        for t in scan {
            let value = if let Some(&coordinate) = references.get(&t.to_bits()) {
                coordinate + self.shift[axis]
            } else {
                self.uv(eval, chart, t)?[axis]
            };
            samples.push((t, value));
        }
        let mut crossings = Vec::new();
        for pair in samples.windows(2) {
            let [(ta, a), (tb, b)] = [pair[0], pair[1]];
            for value in bracketed(values, period, a, b) {
                let (mut t_old, mut f_old) = (ta, a - value);
                let (mut t_new, mut f_new) = (tb, b - value);
                for _ in 0..MAX_KNOT_CROSSING_STEPS {
                    let t = t_new - f_new * (t_new - t_old) / (f_new - f_old);
                    if !(t.is_finite() && (ta.min(tb)..=ta.max(tb)).contains(&t)) {
                        break;
                    }
                    let f = self.uv(eval, chart, t)?[axis] - value;
                    let moved = (t - t_new).abs();
                    if f * f_new < 0.0 {
                        (t_old, f_old) = (t_new, f_new);
                    } else {
                        f_old *= 0.5;
                    }
                    (t_new, f_new) = (t, f);
                    if f == 0.0 || moved <= resolution {
                        break;
                    }
                }
                crossings.push(t_new);
            }
        }
        Ok(crossings)
    }

    /// Whether the piece is a synthesized segment.
    pub(crate) const fn synthesized(&self) -> bool {
        matches!(self.source, Source::Segment { .. })
    }

    /// The parameter-plane polyline of the piece, refined until each chord's
    /// midpoint deviates from the piece by at most `deviation`.
    pub(crate) fn polyline(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        deviation: f64,
    ) -> Measure<Vec<[f64; 2]>> {
        Ok(self
            .parameter_polyline(eval, chart, deviation)?
            .into_iter()
            .map(|(_, uv)| uv)
            .collect())
    }

    /// The polyline of [`Piece::polyline`] with the piece parameter of each
    /// point.
    pub(crate) fn parameter_polyline(
        &self,
        eval: &Eval<'_, '_>,
        chart: &Chart<'_>,
        deviation: f64,
    ) -> Measure<Vec<(f64, [f64; 2])>> {
        if self.synthesized() {
            let start = self.uv(eval, chart, self.t0)?;
            let end = self.uv(eval, chart, self.t1)?;
            return Ok(vec![(self.t0, start), (self.t1, end)]);
        }
        let mut points: Vec<(f64, [f64; 2])> = match &self.source {
            Source::Pcurve { span, .. } => {
                let mut parameters = vec![self.t0];
                let mut inner = span.breaks();
                inner.sort_by(f64::total_cmp);
                if self.t1 < self.t0 {
                    inner.reverse();
                }
                parameters.extend(inner);
                parameters.push(self.t1);
                let mut points = Vec::with_capacity(parameters.len());
                for t in parameters {
                    points.push((t, self.uv(eval, chart, t)?));
                }
                points
            }
            _ => self
                .reference
                .iter()
                .map(|(t, uv)| (*t, [uv[0] + self.shift[0], uv[1] + self.shift[1]]))
                .collect(),
        };
        if let [(t0, start), (t1, end)] = points[..] {
            if t0 != t1 {
                points = vec![(t0, start)];
                for index in 1..CLOSED_PIECE_SEED_SAMPLES {
                    let t = interpolate(t0, t1, index, CLOSED_PIECE_SEED_SAMPLES);
                    points.push((t, self.uv(eval, chart, t)?));
                }
                points.push((t1, end));
            }
        }
        if points.len() < 2 {
            return Ok(points);
        }
        let mut pending = points.split_off(1);
        pending.reverse();
        while let Some((tb, b)) = pending.pop() {
            let (ta, a) = points[points.len() - 1];
            let middle_t = ta.midpoint(tb);
            let middle = self.uv(eval, chart, middle_t)?;
            let chord = [a[0].midpoint(b[0]), a[1].midpoint(b[1])];
            let off = (middle[0] - chord[0]).hypot(middle[1] - chord[1]);
            if off > deviation && points.len() + pending.len() + 1 < MAX_NESTING_SAMPLES_PER_PIECE {
                pending.push((tb, b));
                pending.push((middle_t, middle));
            } else {
                points.push((tb, b));
            }
        }
        Ok(points)
    }
}

/// Whether a pcurve's stored image takes an angle on its principal branch,
/// so that it jumps by a period where the angle crosses the branch cut.
fn principal_branch(geometry: &PcurveGeometry) -> bool {
    match geometry {
        PcurveGeometry::PolarHarmonic(_) => true,
        PcurveGeometry::Transformed(placed) => principal_branch(placed.basis()),
        PcurveGeometry::Offset(offset) => principal_branch(offset.basis()),
        PcurveGeometry::Trimmed(trimmed) => principal_branch(trimmed.basis()),
        _ => false,
    }
}

/// Intervals a two-point polyline starts from: the ends of a closed piece
/// coincide, and a polyline of them alone bounds no area.
const CLOSED_PIECE_SEED_SAMPLES: usize = 4;

/// `t0 + (t1 − t0)·index/count`, exact at both ends.
fn interpolate(t0: f64, t1: f64, index: usize, count: usize) -> f64 {
    if index == 0 {
        return t0;
    }
    if index == count {
        return t1;
    }
    let (Some(index), Some(count)) = (
        cadmpeg_core::convert::f64_from_index(index),
        cadmpeg_core::convert::f64_from_index(count),
    ) else {
        return t0;
    };
    t0 + (t1 - t0) * (index / count)
}

/// Parameter-plane samples `(t, uv)` in parameter order.
type Reference = Vec<(f64, [f64; 2])>;

/// Two samples `(t, uv)` on either side of a pass near a singular point.
type Bracket = [(f64, [f64; 2]); 2];

/// Unwrap raw samples `(t, uv, singular)` into a continuous lift. A
/// singular sample takes `u` from its nearest regular neighbour, preferring
/// the previous one. The second value is whether consecutive lifted samples
/// differ by less than a quarter period in every periodic direction.
fn unwrap(
    periods: [Option<f64>; 2],
    samples: &[(f64, [f64; 2], bool)],
) -> Measure<(Reference, bool)> {
    let regular: Vec<usize> = samples
        .iter()
        .enumerate()
        .filter(|(_, (_, _, singular))| !singular)
        .map(|(index, _)| index)
        .collect();
    let (Some(&first), Some(&last)) = (regular.first(), regular.last()) else {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::BoundaryInversionFailed,
            None,
            "the piece lies at a singular point of the surface",
        ));
    };
    if regular.windows(2).any(|pair| pair[1] != pair[0] + 1) {
        return Err(MeasureFailure::unavailable(
            UnavailableReason::BoundaryInversionFailed,
            None,
            "the curve passes through a singular point of the surface inside its interval",
        ));
    }
    let mut lifted: Vec<(f64, [f64; 2])> = Vec::with_capacity(samples.len());
    let mut smooth = true;
    for &(t, raw, _) in &samples[first..=last] {
        let next = match lifted.last() {
            Some((_, previous)) => {
                let next = nearest(periods, raw, *previous);
                for direction in 0..2 {
                    if let Some(period) = periods[direction] {
                        smooth &= (next[direction] - previous[direction]).abs() < period / 4.0;
                    }
                }
                next
            }
            None => raw,
        };
        lifted.push((t, next));
    }
    let head = lifted.first().map_or([0.0; 2], |(_, uv)| *uv);
    let tail = lifted.last().map_or([0.0; 2], |(_, uv)| *uv);
    let mut reference: Vec<(f64, [f64; 2])> = samples[..first]
        .iter()
        .map(|&(t, raw, _)| (t, [head[0], raw[1]]))
        .collect();
    reference.extend(lifted);
    reference.extend(
        samples[last + 1..]
            .iter()
            .map(|&(t, raw, _)| (t, [tail[0], raw[1]])),
    );
    Ok((reference, smooth))
}

/// `uv` taken into `chart`'s domain along its periodic directions.
fn domain_seed(chart: &Chart<'_>, periods: [Option<f64>; 2], uv: [f64; 2]) -> [f64; 2] {
    match chart.domain() {
        Some(domain) => std::array::from_fn(|axis| match periods[axis] {
            Some(period) => domain[axis][0] + (uv[axis] - domain[axis][0]).rem_euclid(period),
            None => uv[axis],
        }),
        None => uv,
    }
}

/// The remaining inversion step from `uv` to the point `residual` away,
/// with surface partials `[du, dv]` there, for an inversion that keeps the
/// parameters of an open axis inside `domain`: where `step` would take such
/// a parameter out through the bound it lies on, the parameter stays and
/// the other one takes its own projection step, and no parameter of an
/// open axis steps past a bound.
fn boxed(
    domain: Option<[[f64; 2]; 2]>,
    periods: [Option<f64>; 2],
    uv: [f64; 2],
    step: [f64; 2],
    [du, dv]: [Vector3; 2],
    residual: Vector3,
) -> [f64; 2] {
    let Some(domain) = domain else {
        return step;
    };
    let pinned = |axis: usize, step: f64| {
        let [low, high] = domain[axis];
        periods[axis].is_none()
            && ((uv[axis] <= low && step < 0.0) || (uv[axis] >= high && step > 0.0))
    };
    let step = match [pinned(0, step[0]), pinned(1, step[1])] {
        [false, false] => step,
        [true, true] => [0.0; 2],
        [true, false] => [0.0, projection(residual, dv)],
        [false, true] => [projection(residual, du), 0.0],
    };
    std::array::from_fn(|axis| {
        let [low, high] = domain[axis];
        match periods[axis] {
            Some(_) => step[axis],
            None => step[axis].max(low - uv[axis]).min(high - uv[axis]),
        }
    })
}

/// The parameter step along `partial` alone that best reaches `residual`;
/// zero where the partial vanishes.
fn projection(residual: Vector3, partial: Vector3) -> f64 {
    let norm = partial.dot(partial);
    if norm.is_finite() && norm > 0.0 {
        residual.dot(partial) / norm
    } else {
        0.0
    }
}

/// The entry parameter and lifted `u` for each end of an inverted piece
/// whose reference samples there lie within `alpha` of a singular point.
/// The piece and its reference samples keep that `u` from the entry to the
/// end, so the junction at the end starts from the `u` that the piece's
/// integrals reach.
fn held_ends(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    curve: &CurveChart<'_>,
    reference: &mut Reference,
    alpha: f64,
) -> Measure<[Option<(f64, f64)>; 2]> {
    let inside = |t: f64| -> Measure<bool> { Ok(chart.singular_at(curve.point(eval, t)?, alpha)) };
    let mut flags = Vec::with_capacity(reference.len());
    for (t, _) in reference.iter() {
        flags.push(inside(*t)?);
    }
    let count = reference.len();
    let leading = flags.iter().take_while(|flag| **flag).count();
    if leading == count {
        return Ok([None, None]);
    }
    let trailing = flags.iter().rev().take_while(|flag| **flag).count();
    let periods = chart.periods();
    let mut held = [None, None];
    let ends = [
        (leading > 0).then(|| (leading - 1, leading, 0..leading)),
        (trailing > 0).then(|| {
            (
                count - trailing,
                count - trailing - 1,
                count - trailing..count,
            )
        }),
    ];
    for (side, end) in ends.into_iter().enumerate() {
        let Some((singular_index, regular_index, run)) = end else {
            continue;
        };
        let (Some(&(mut low, _)), Some(&(mut high, anchor))) =
            (reference.get(singular_index), reference.get(regular_index))
        else {
            continue;
        };
        for _ in 0..MAX_SINGULAR_ENTRY_STEPS {
            eval.charge(1)?;
            let middle = low.midpoint(high);
            if inside(middle)? {
                low = middle;
            } else {
                high = middle;
            }
        }
        let point = curve.point(eval, high)?;
        let seed = domain_seed(chart, periods, anchor);
        let Some(raw) = chart.invert(eval, point, Some(seed), alpha)? else {
            return Err(MeasureFailure::unavailable(
                UnavailableReason::BoundaryInversionFailed,
                None,
                "a boundary point does not invert onto the surface",
            ));
        };
        let u = nearest(periods, raw, anchor)[0];
        for index in run {
            if let Some((_, uv)) = reference.get_mut(index) {
                uv[0] = u;
            }
        }
        if let Some(slot) = held.get_mut(side) {
            *slot = Some((high, u));
        }
    }
    Ok(held)
}

/// The regular samples `(t, uv)` on either side of the first run of
/// singular samples inside `samples`, when a regular sample precedes and
/// follows that run.
fn interior_singular_bracket(samples: &[(f64, [f64; 2], bool)]) -> Option<Bracket> {
    let first = samples.iter().position(|(_, _, singular)| !singular)?;
    let entry = first
        + samples[first..]
            .iter()
            .position(|(_, _, singular)| *singular)?;
    let exit = entry
        + samples[entry..]
            .iter()
            .position(|(_, _, singular)| !singular)?;
    let (before, after) = (samples.get(entry - 1)?, samples.get(exit)?);
    Some([(before.0, before.1), (after.0, after.1)])
}

/// The first pair of consecutive samples `(t, uv, singular)` whose nearest
/// lifts differ by a quarter period or more, and between which the curve
/// passes within `alpha` of a singular point of `chart`. Near a singular
/// point the parameter image turns by up to half a period over a vanishing
/// curve length, so such a pair brackets the point; a golden-section search
/// of the distance to the singular points decides.
fn singular_jump(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    curve: &CurveChart<'_>,
    samples: &[(f64, [f64; 2], bool)],
    alpha: f64,
) -> Measure<Option<Bracket>> {
    let singular: Vec<Point3> = chart.singular_points().collect();
    if singular.is_empty() {
        return Ok(None);
    }
    let periods = chart.periods();
    let distance = |t: f64| singular_distance(eval, curve, &singular, t);
    for pair in samples.windows(2) {
        let ((ta, a, _), (tb, b, _)) = (pair[0], pair[1]);
        let lifted = nearest(periods, b, a);
        let jumps = (0..2).any(|axis| {
            periods[axis].is_some_and(|period| (lifted[axis] - a[axis]).abs() >= period / 4.0)
        });
        if jumps && golden_minimum(eval, &distance, [ta, tb])?.1 <= alpha {
            return Ok(Some([(ta, a), (tb, b)]));
        }
    }
    Ok(None)
}

/// The distance from the curve point at `t` to the nearest of `singular`.
fn singular_distance(
    eval: &Eval<'_, '_>,
    curve: &CurveChart<'_>,
    singular: &[Point3],
    t: f64,
) -> Measure<f64> {
    let point = curve.point(eval, t)?;
    Ok(singular
        .iter()
        .map(|candidate| candidate.distance(point))
        .fold(f64::INFINITY, f64::min))
}

/// The parameter between the samples `bracket` where the curve passes
/// through a singular point of `chart`: the minimum of the distance to the
/// singular points by a golden-section search. The parameter lies inside
/// `interval` and its point within `alpha` of a singular point. On a cone
/// the samples lie on one side of the apex, so the curve stays on one
/// nappe.
fn crossing(
    eval: &Eval<'_, '_>,
    chart: &Chart<'_>,
    curve: &CurveChart<'_>,
    [(ta, a), (tb, b)]: Bracket,
    [t0, t1]: [f64; 2],
    alpha: f64,
) -> Measure<f64> {
    let failed = |message: &str| {
        MeasureFailure::unavailable(
            UnavailableReason::BoundaryInversionFailed,
            None,
            message.to_owned(),
        )
    };
    if let Some((apex, _)) = chart.apex() {
        if (a[1] - apex) * (b[1] - apex) < 0.0 {
            return Err(failed(
                "the curve passes through the cone apex onto the opposite nappe",
            ));
        }
    }
    let singular: Vec<Point3> = chart.singular_points().collect();
    let distance = |t: f64| singular_distance(eval, curve, &singular, t);
    let (t, distance) = golden_minimum(eval, &distance, [ta, tb])?;
    let inside = t0.min(t1) < t && t < t0.max(t1);
    if !inside || distance > alpha {
        return Err(failed(
            "the curve's pass near a singular point of the surface has no parameter inside its interval within the allowance",
        ));
    }
    Ok(t)
}

/// The parameter and value of the smallest value of `value` that a
/// golden-section search finds on `[low, high]`, including both ends.
fn golden_minimum(
    eval: &Eval<'_, '_>,
    value: &dyn Fn(f64) -> Measure<f64>,
    [low, high]: [f64; 2],
) -> Measure<(f64, f64)> {
    let ratio = (5.0_f64.sqrt() - 1.0) / 2.0;
    let (mut lower, mut upper) = (low, high);
    let keep = |best: (f64, f64), t: f64, at: f64| if at < best.1 { (t, at) } else { best };
    let mut best = keep((lower, value(lower)?), upper, value(upper)?);
    let mut left = upper - ratio * (upper - lower);
    let mut right = lower + ratio * (upper - lower);
    let (mut at_left, mut at_right) = (value(left)?, value(right)?);
    for _ in 0..MAX_SINGULAR_APPROACH_STEPS {
        eval.charge(1)?;
        best = keep(keep(best, left, at_left), right, at_right);
        if at_left <= at_right {
            upper = right;
            right = left;
            at_right = at_left;
            left = upper - ratio * (upper - lower);
            at_left = value(left)?;
        } else {
            lower = left;
            left = right;
            at_left = at_right;
            right = lower + ratio * (upper - lower);
            at_right = value(right)?;
        }
    }
    Ok(keep(keep(best, left, at_left), right, at_right))
}

/// `raw` lifted by whole periods to the value nearest `reference`.
fn nearest(periods: [Option<f64>; 2], raw: [f64; 2], reference: [f64; 2]) -> [f64; 2] {
    std::array::from_fn(|direction| match periods[direction] {
        Some(period) => {
            raw[direction] + ((reference[direction] - raw[direction]) / period).round() * period
        }
        None => raw[direction],
    })
}

/// The parameter velocity at a singular point, where `S_u` vanishes: the
/// minimum-norm solution `u' = 0`, `v' = C'·S_v / |S_v|²`.
fn singular_velocity(dv: Vector3, tangent: Vector3) -> Measure<[f64; 2]> {
    let norm = dv.dot(dv);
    if norm.is_finite() && norm > 0.0 {
        Ok([0.0, tangent.dot(dv) / norm])
    } else {
        Err(MeasureFailure::unavailable(
            UnavailableReason::EvaluationNoValue,
            None,
            "the surface partials vanish at a boundary point",
        ))
    }
}

/// The parameter velocity whose surface image is the curve tangent: the
/// least-squares solution of `S_u·u' + S_v·v' = C'`.
fn parameter_velocity(du: Vector3, dv: Vector3, tangent: Vector3) -> Measure<[f64; 2]> {
    let no_value = || {
        MeasureFailure::unavailable(
            UnavailableReason::EvaluationNoValue,
            None,
            "the surface partials are singular at a boundary point",
        )
    };
    let (Some(du), Some(dv)) = (FiniteVector3::new(du), FiniteVector3::new(dv)) else {
        return Err(no_value());
    };
    crate::canonical::surface::fast_least_squares_step(du, dv, tangent)
        .map(|(u, v)| [u.get(), v.get()])
        .ok_or_else(no_value)
}

#[cfg(test)]
mod tests {
    use super::{boxed, unwrap};
    use cadmpeg_ir::math::Vector3;

    const TAU: f64 = std::f64::consts::TAU;
    const PI: f64 = std::f64::consts::PI;

    #[test]
    fn unwrapping_lifts_samples_across_the_period() {
        let samples = [
            (0.0, [PI - 0.2, 0.0], false),
            (0.5, [PI - 0.1, 0.0], false),
            (1.0, [-PI + 0.1, 0.0], false),
        ];
        let (reference, smooth) = unwrap([Some(TAU), None], &samples).unwrap();
        assert!(smooth);
        assert!((reference[2].1[0] - (PI + 0.1)).abs() < 1.0e-15);
    }

    #[test]
    fn singular_end_samples_take_u_from_their_neighbour() {
        let samples = [
            (0.0, [0.0, 7.0], true),
            (0.5, [1.2, 3.0], false),
            (1.0, [1.2, 1.0], false),
        ];
        let (reference, _) = unwrap([Some(TAU), None], &samples).unwrap();
        assert_eq!(reference[0], (0.0, [1.2, 7.0]));
        let samples = [(0.0, [1.2, 1.0], false), (1.0, [0.0, 7.0], true)];
        let (reference, _) = unwrap([Some(TAU), None], &samples).unwrap();
        assert_eq!(reference[1], (1.0, [1.2, 7.0]));
    }

    #[test]
    fn a_singular_sample_inside_the_interval_is_refused() {
        let samples = [
            (0.0, [1.0, 1.0], false),
            (0.5, [0.0, 0.0], true),
            (1.0, [1.0 + PI, 1.0], false),
        ];
        assert!(unwrap([Some(TAU), None], &samples).is_err());
        let all_singular = [(0.0, [0.0, 0.0], true), (1.0, [0.0, 0.0], true)];
        assert!(unwrap([Some(TAU), None], &all_singular).is_err());
    }

    /// Skewed partials, so that the joint step's `v` part differs from the
    /// projection onto `dv` alone.
    fn skewed() -> [Vector3; 2] {
        [Vector3::new(1.0, 0.0, 0.0), Vector3::new(1.0, 1.0, 0.0)]
    }

    #[test]
    fn a_step_out_through_a_bound_leaves_the_other_parameter_its_own_projection() {
        let domain = Some([[0.0, 1.0], [0.0, 1.0]]);
        let residual = Vector3::new(-0.2, 0.1, 0.0);
        let joint = [-0.3, 0.1];
        let step = boxed(domain, [None, None], [0.0, 0.5], joint, skewed(), residual);
        assert_eq!(step[0], 0.0);
        assert!((step[1] + 0.05).abs() < 1.0e-15);
        let inward = boxed(domain, [None, None], [1.0, 0.5], joint, skewed(), residual);
        assert_eq!(inward, joint);
        let periodic = boxed(
            domain,
            [Some(1.0), None],
            [0.0, 0.5],
            joint,
            skewed(),
            residual,
        );
        assert_eq!(periodic, joint);
    }

    #[test]
    fn a_step_stops_at_the_bound_it_would_pass() {
        let domain = Some([[0.0, 1.0], [0.0, 1.0]]);
        let residual = Vector3::new(0.0, 0.0, 0.0);
        let step = boxed(
            domain,
            [None, None],
            [0.9, 0.05],
            [0.5, -0.5],
            skewed(),
            residual,
        );
        assert!((step[0] - 0.1).abs() < 1.0e-15);
        assert!((step[1] + 0.05).abs() < 1.0e-15);
        assert_eq!(
            boxed(
                None,
                [None, None],
                [0.9, 0.05],
                [0.5, -0.5],
                skewed(),
                residual
            ),
            [0.5, -0.5]
        );
    }
}
