// SPDX-License-Identifier: Apache-2.0
//! Pcurve uses of a coedge: their intervals and the witness against the
//! coedge's 3D curve.
//!
//! A single use takes the first candidate interval whose mapped endpoints
//! lie within the allowance of the coedge's traversal ends: the use's stored
//! range, the pcurve's stored range, its trim range, the edge interval and
//! its negation, the pcurve's domain, then an interval recovered by a
//! search along the mapped pcurve. A closed coedge's direction comes from the
//! tangent of its 3D curve at the traversal start, compared with the image
//! tangent that each reading of the span leaves the vertex along, else from
//! the stored use range. Several uses form a chain in their stated order or
//! in reverse; a chain in reverse is listed backward.
//!
//! The witness maps the pcurve image at the Gauss–Kronrod nodes of every
//! breakpoint interval onto the 3D curve. The matched curve parameters must
//! advance monotonically from one end of the 3D interval to the other.

use cadmpeg_ir::eval::decode::pcurve_uv;
use cadmpeg_ir::eval::end_order::{chain_follows, EndMisses, EndOrder};
use cadmpeg_ir::eval::foot::{curve_foot, nearest_starts, FootAxis, FootJet, FootSearch};
use cadmpeg_ir::eval::pcurve_interval::{
    across_closing_point, candidate_intervals, chain_interval, closes, follows_middle,
    search_seeds, untrimmed, untrimmed_domain,
};
use cadmpeg_ir::eval::{pcurve_point_and_tangent, EvaluationFailure};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::math::period::nearest_lift;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::topology::{PcurveUse, Sense};

use crate::budget::Reusable;
use crate::canonical::column::{pcurve_fast_eval, PcurveSpanPower};
use crate::canonical::curve::CurveChart;
use crate::canonical::surface::Chart;
use crate::context::Eval;
use crate::failure::{Measure, MeasureFailure};
use crate::geom::combine;
use crate::owners::Owners;
use crate::quadrature::gauss_kronrod_nodes;
use crate::reason::UnavailableReason;

// resource-cap: MAX_PCURVE_RECOVERY_STEPS = 4
const MAX_PCURVE_RECOVERY_STEPS: usize = 32;
const PCURVE_RECOVERY_TRIALS: usize = 8;
/// The most seeds, the nearest first, that a search of all seeds starts from.
const PCURVE_RECOVERY_STARTS: usize = 4;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Span<'ir> {
    pub(crate) geometry: &'ir PcurveGeometry,
    pub(crate) t0: f64,
    pub(crate) t1: f64,
    pub(crate) fit: f64,
}

impl Span<'_> {
    pub(crate) fn uv(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<[f64; 2]> {
        let mut cache = None;
        self.uv_cached(eval, t, &mut cache)
    }

    pub(crate) fn uv_cached(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        cache: &mut Option<PcurveSpanPower>,
    ) -> Measure<[f64; 2]> {
        if let Some((uv, _)) = pcurve_fast_eval(eval, self.geometry, t, false, cache)? {
            return Ok(uv);
        }
        let call = Reusable::PcurvePoint(self.address(), t.to_bits());
        let point = eval
            .work
            .evaluate_reusable(eval.ctx, call, |admission| {
                pcurve_uv(admission, self.geometry, t)
            })?
            .get();
        Ok([point.u, point.v])
    }

    pub(crate) fn uv_duv(&self, eval: &Eval<'_, '_>, t: f64) -> Measure<([f64; 2], [f64; 2])> {
        let mut cache = None;
        self.uv_duv_cached(eval, t, &mut cache)
    }

    pub(crate) fn uv_duv_cached(
        &self,
        eval: &Eval<'_, '_>,
        t: f64,
        cache: &mut Option<PcurveSpanPower>,
    ) -> Measure<([f64; 2], [f64; 2])> {
        if let Some(pair) = pcurve_fast_eval(eval, self.geometry, t, true, cache)? {
            return Ok(pair);
        }
        let call = Reusable::PcurvePointTangent(self.address(), t.to_bits());
        let evaluated = eval.work.evaluate_reusable(eval.ctx, call, |admission| {
            Ok::<_, EvaluationFailure<Point2>>(pcurve_point_and_tangent(
                admission,
                self.geometry,
                t,
            ))
        })?;
        let point = evaluated.point.map_err(MeasureFailure::from)?.get();
        let tangent = evaluated.tangent.map_err(MeasureFailure::from)?.get();
        Ok(([point.u, point.v], [tangent.u, tangent.v]))
    }

    fn address(&self) -> usize {
        std::ptr::from_ref(self.geometry).addr()
    }

    pub(crate) fn breaks(&self) -> Vec<f64> {
        let (low, high) = (self.t0.min(self.t1), self.t0.max(self.t1));
        let breaks = self.geometry.breaks().iter().copied();
        breaks.filter(|t| *t > low && *t < high).collect()
    }
}

pub(crate) struct UseFrame<'a, 'ir> {
    pub(crate) owners: &'a Owners<'a, 'ir>,
    pub(crate) surface: &'a Surface,
    pub(crate) chart: &'a Chart<'ir>,
    pub(crate) alpha: f64,
    pub(crate) start: Point3,
    pub(crate) end: Point3,
    pub(crate) closed: bool,
    pub(crate) curve: Option<(&'a CurveChart<'ir>, [f64; 2])>,
    pub(crate) edge_range: Option<[f64; 2]>,
}

pub(crate) struct Resolved<'ir> {
    pub(crate) spans: Vec<Span<'ir>>,
    pub(crate) directed: bool,
    pub(crate) listed_backward: bool,
}

fn failure(reason: UnavailableReason, message: &str) -> MeasureFailure {
    MeasureFailure::unavailable(reason, None, message.to_owned())
}

fn soft<T>(result: Measure<T>) -> Measure<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(MeasureFailure::Refusal(limit)) => Err(MeasureFailure::Refusal(limit)),
        Err(MeasureFailure::Unavailable { .. }) => Ok(None),
    }
}

#[derive(Debug, Clone, Copy)]
struct Candidate {
    range: [f64; 2],
    declared: bool,
}

impl<'ir> UseFrame<'_, 'ir> {
    fn pcurve(&self, use_: &'ir PcurveUse) -> Measure<&'ir Pcurve> {
        self.owners.pcurve(use_.pcurve.as_str()).ok_or_else(|| {
            MeasureFailure::unavailable(
                UnavailableReason::BoundaryCoedgeUnresolved,
                Some(use_.pcurve.as_str()),
                "the coedge's pcurve does not resolve",
            )
        })
    }

    fn map(&self, eval: &Eval<'_, '_>, uv: [f64; 2]) -> Measure<Point3> {
        Ok(self.chart.partials(eval, uv[0], uv[1])?.point)
    }

    fn mapped_jet(
        &self,
        eval: &Eval<'_, '_>,
        span: &Span<'_>,
        t: f64,
    ) -> Measure<(Point3, Vector3)> {
        let (uv, duv) = span.uv_duv(eval, t)?;
        let partials = self.chart.partials(eval, uv[0], uv[1])?;
        let velocity = combine(&[(duv[0], partials.du), (duv[1], partials.dv)]);
        Ok((partials.point, velocity))
    }

    pub(crate) fn resolve(
        &self,
        eval: &Eval<'_, '_>,
        uses: &'ir [PcurveUse],
        direction_optional: bool,
    ) -> Measure<Resolved<'ir>> {
        match uses {
            [] => Err(failure(
                UnavailableReason::BoundaryCoedgeUnresolved,
                "the coedge has no pcurve",
            )),
            [use_] => self.single(eval, use_, direction_optional),
            _ => self.chain(eval, uses),
        }
    }

    fn single(
        &self,
        eval: &Eval<'_, '_>,
        use_: &'ir PcurveUse,
        direction_optional: bool,
    ) -> Measure<Resolved<'ir>> {
        let pcurve = self.pcurve(use_)?;
        let fit = pcurve
            .fit_tolerance()
            .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get);
        let span = |[t0, t1]: [f64; 2]| Span {
            geometry: &pcurve.geometry,
            t0,
            t1,
            fit,
        };
        let use_range = use_
            .parameter_range
            .map(cadmpeg_ir::scalar::DirectedParameterRange::endpoints);
        let candidates: Vec<Candidate> =
            candidate_intervals(eval.ctx.into(), pcurve, use_range, self.edge_range)?
                .into_iter()
                .enumerate()
                .map(|(order, range)| Candidate {
                    range,
                    declared: order == 0 && use_range.is_some(),
                })
                .collect();
        let mut qualified: Vec<(Candidate, Option<Sense>)> = Vec::new();
        for candidate in &candidates {
            if let Some(order) = self.qualify(eval, &span(candidate.range))? {
                qualified.push((*candidate, order.sense()));
            }
        }
        if qualified.is_empty() {
            if let Some(range) = self.recover(eval, &span([0.0, 0.0]), &candidates)? {
                if let Some(order) = self.qualify(eval, &span(range))? {
                    qualified.push((
                        Candidate {
                            range,
                            declared: false,
                        },
                        order.sense(),
                    ));
                }
            }
        }
        let Some(&(chosen, direction)) = qualified
            .iter()
            .find(|(candidate, _)| candidate.declared)
            .or_else(|| qualified.first())
        else {
            return Err(failure(
                UnavailableReason::BoundaryInversionFailed,
                "no pcurve interval maps onto the coedge's vertices",
            ));
        };
        let (chosen, direction) = if chosen.declared {
            (chosen, direction)
        } else {
            self.disambiguate(eval, &span, (chosen, direction), &qualified)?
        };
        let direction = match direction {
            Some(direction) => Some(direction),
            None => self.closed_direction(
                eval,
                &span(chosen.range),
                &span(chosen.range),
                chosen.declared,
            )?,
        };
        let [a, b] = chosen.range;
        if let Some(sense) = direction {
            if let Some(spans) = self.across_closing_point(eval, &span, sense.along([a, b]))? {
                return Ok(Resolved {
                    spans,
                    directed: true,
                    listed_backward: false,
                });
            }
        }
        match direction {
            Some(Sense::Forward) => Ok(Resolved {
                spans: vec![span([a, b])],
                directed: true,
                listed_backward: false,
            }),
            Some(Sense::Reversed) => Ok(Resolved {
                spans: vec![span([b, a])],
                directed: true,
                listed_backward: false,
            }),
            None if direction_optional => Ok(Resolved {
                spans: vec![span([a, b])],
                directed: false,
                listed_backward: false,
            }),
            None => Err(failure(
                UnavailableReason::BoundaryPcurveDirectionAmbiguous,
                "a closed pcurve-only coedge has no direction",
            )),
        }
    }

    fn qualify(&self, eval: &Eval<'_, '_>, span: &Span<'_>) -> Measure<Option<EndOrder>> {
        if span.t0 == span.t1 {
            return Ok(None);
        }
        let (Some(a), Some(b)) = (soft(span.uv(eval, span.t0))?, soft(span.uv(eval, span.t1))?)
        else {
            return Ok(None);
        };
        let (Some(a), Some(b)) = (soft(self.map(eval, a))?, soft(self.map(eval, b))?) else {
            return Ok(None);
        };
        let misses = EndMisses::new([a, b], [self.start, self.end]);
        Ok(match misses.within(self.alpha.max(span.fit)) {
            Some(EndOrder::Either) if !self.closed && self.curve.is_none() => {
                Some(match misses.nearer() {
                    Some(Sense::Reversed) => EndOrder::Against,
                    Some(Sense::Forward) | None => EndOrder::Along,
                })
            }
            order => order,
        })
    }

    fn disambiguate(
        &self,
        eval: &Eval<'_, '_>,
        span: &impl Fn([f64; 2]) -> Span<'ir>,
        chosen: (Candidate, Option<Sense>),
        qualified: &[(Candidate, Option<Sense>)],
    ) -> Measure<(Candidate, Option<Sense>)> {
        let midpoint = |candidate: &Candidate| -> Measure<Point3> {
            let [a, b] = candidate.range;
            self.map(eval, span(candidate.range).uv(eval, a.midpoint(b))?)
        };
        let reference = midpoint(&chosen.0)?;
        let mut differs = false;
        for (candidate, _) in qualified {
            if midpoint(candidate)?.distance(reference) > self.alpha {
                differs = true;
            }
        }
        if !differs {
            return Ok(chosen);
        }
        let Some((curve, [c0, c1])) = self.curve else {
            return Err(failure(
                UnavailableReason::BoundaryPcurveIntervalAmbiguous,
                "two pcurve intervals qualify with different images",
            ));
        };
        let target = curve.point(eval, c0.midpoint(c1))?;
        let mut best = (f64::INFINITY, chosen);
        for &(candidate, direction) in qualified {
            let distance = midpoint(&candidate)?.distance(target);
            if distance < best.0 {
                best = (distance, (candidate, direction));
            }
        }
        Ok(best.1)
    }

    fn closed_direction(
        &self,
        eval: &Eval<'_, '_>,
        first: &Span<'_>,
        last: &Span<'_>,
        declared: bool,
    ) -> Measure<Option<Sense>> {
        if let Some((curve, [c0, c1])) = self.curve {
            let sign = if c1 >= c0 { 1.0 } else { -1.0 };
            let tangent = curve.tangent(eval, c0)?.scale(sign);
            let forward_sign = if first.t1 >= first.t0 { 1.0 } else { -1.0 };
            let backward_sign = if last.t1 >= last.t0 { -1.0 } else { 1.0 };
            let forward = self
                .mapped_jet(eval, first, first.t0)?
                .1
                .scale(forward_sign);
            let backward = self.mapped_jet(eval, last, last.t1)?.1.scale(backward_sign);
            let product = forward.dot(tangent) - backward.dot(tangent);
            if product > 0.0 {
                return Ok(Some(Sense::Forward));
            }
            if product < 0.0 {
                return Ok(Some(Sense::Reversed));
            }
        }
        Ok(declared.then_some(Sense::Forward))
    }

    /// The two pieces that lead from parameter `from` to parameter `to` of a
    /// closed pcurve through its closing point, where the direct interval
    /// between them does not follow the edge's curve and they do.
    fn across_closing_point(
        &self,
        eval: &Eval<'_, '_>,
        span: &impl Fn([f64; 2]) -> Span<'ir>,
        [from, to]: [f64; 2],
    ) -> Measure<Option<Vec<Span<'ir>>>> {
        let Some((curve, [c0, c1])) = self.curve else {
            return Ok(None);
        };
        let Some([low, high]) = untrimmed_domain(eval.ctx, span([from, to]).geometry)? else {
            return Ok(None);
        };
        let ends = span([low, high]);
        if !closes(
            [low, high],
            self.alpha.max(ends.fit),
            |parameter| match soft(ends.uv(eval, parameter))? {
                Some(uv) => self.map(eval, uv).map(Some),
                None => Ok(None),
            },
        )? {
            return Ok(None);
        }
        // The direct interval decides where its middle is the nearer one to
        // the middle of the edge's curve. The witness reads the whole interval.
        let middle = curve.point(eval, c0.midpoint(c1))?;
        let direct = follows_middle([low, high], [from, to], middle, |parameter| {
            let uv = span([from, to]).uv(eval, parameter)?;
            self.map(eval, uv).map(Some)
        })?;
        if direct || soft(self.witness(eval, &[span([from, to])]))?.is_some() {
            return Ok(None);
        }
        let pieces: Vec<Span<'ir>> = across_closing_point([low, high], [from, to])
            .into_iter()
            .filter(|[start, end]| start != end)
            .map(span)
            .collect();
        Ok(soft(self.witness(eval, &pieces))?.map(|_| pieces))
    }

    fn recover(
        &self,
        eval: &Eval<'_, '_>,
        template: &Span<'ir>,
        candidates: &[Candidate],
    ) -> Measure<Option<[f64; 2]>> {
        let mut seeds: Vec<f64> = candidates
            .iter()
            .flat_map(|candidate| candidate.range)
            .collect();
        if let Some([low, high]) = candidates.last().map(|candidate| candidate.range) {
            seeds.push(low.midpoint(high));
        }
        let mut images = None;
        let Some(start) = self.solve(eval, template, self.start, &seeds, &mut images)? else {
            return Ok(None);
        };
        let end = self.solve(eval, template, self.end, &seeds, &mut images)?;
        Ok(end.filter(|&end| end != start).map(|end| [start, end]))
    }

    /// The parameter of the mapped pcurve's point nearest `target`, from the
    /// first of `seeds` whose search ends within the allowance, else from the
    /// seeds of [`search_seeds`] whose images are the nearest to `target`.
    /// `images` holds those images once one search has needed them.
    fn solve(
        &self,
        eval: &Eval<'_, '_>,
        template: &Span<'ir>,
        target: Point3,
        seeds: &[f64],
        images: &mut Option<Vec<(Point3, f64)>>,
    ) -> Measure<Option<f64>> {
        if let Some(parameter) = self.solve_from(eval, template, target, seeds)? {
            return Ok(Some(parameter));
        }
        let images = match images {
            Some(images) => images,
            None => {
                let mut mapped = Vec::new();
                for seed in search_seeds(
                    eval.ctx,
                    &self.owners.index,
                    &self.surface.id,
                    &self.surface.geometry,
                    template.geometry,
                )? {
                    if let Some((point, _)) = soft(self.mapped_jet(eval, template, seed))? {
                        mapped.push((point, seed));
                    }
                }
                images.insert(mapped)
            }
        };
        let nearest = nearest_starts(
            images
                .iter()
                .map(|&(point, seed)| (point.distance(target), seed)),
            PCURVE_RECOVERY_STARTS,
        );
        self.solve_from(eval, template, target, &nearest)
    }

    /// The parameter of the mapped pcurve's point nearest `target`, from the
    /// first seed whose search ends within the allowance. A search does not
    /// stop at the first place within the allowance: that place moves with
    /// every rounding of the map.
    fn solve_from(
        &self,
        eval: &Eval<'_, '_>,
        template: &Span<'ir>,
        target: Point3,
        seeds: &[f64],
    ) -> Measure<Option<f64>> {
        let axis = untrimmed(template.geometry)
            .parameter_domain(eval.ctx)?
            .map_or(FootAxis::Free, |domain| FootAxis::Within(domain.into()));
        let search = FootSearch {
            axes: [axis],
            steps: MAX_PCURVE_RECOVERY_STEPS,
            trials: PCURVE_RECOVERY_TRIALS,
            reach: 0.0,
        };
        for seed in seeds.iter().copied().filter_map(FiniteReal::new) {
            let foot = curve_foot(&search, target, seed, |t| {
                let Some((point, velocity)) = soft(self.mapped_jet(eval, template, t.get()))?
                else {
                    return Ok(None);
                };
                Ok::<_, MeasureFailure>(FinitePoint3::new(point).map(|point| FootJet {
                    partials: FiniteVector3::new(velocity).map(|velocity| [velocity]),
                    ..FootJet::new(point)
                }))
            })?;
            if let Some(foot) = foot.filter(|foot| foot.distance <= self.alpha.max(template.fit)) {
                return Ok(Some(foot.parameters[0].get()));
            }
        }
        Ok(None)
    }

    fn chain(&self, eval: &Eval<'_, '_>, uses: &'ir [PcurveUse]) -> Measure<Resolved<'ir>> {
        let mut spans = Vec::with_capacity(uses.len());
        for use_ in uses {
            let pcurve = self.pcurve(use_)?;
            let range = match chain_interval(eval.ctx, pcurve, use_)? {
                Some(range) => range,
                None => match pcurve.geometry.parameter_domain(eval.ctx)? {
                    Some(domain) => domain.endpoints(),
                    None => {
                        return Err(failure(
                            UnavailableReason::BoundaryPcurveChainBroken,
                            "a pcurve use of the chain has no interval",
                        ))
                    }
                },
            };
            spans.push(Span {
                geometry: &pcurve.geometry,
                t0: range[0],
                t1: range[1],
                fit: pcurve
                    .fit_tolerance()
                    .map_or(0.0, cadmpeg_ir::geometry::legacy_cache::FitTolerance::get),
            });
        }
        let reversed: Vec<Span<'ir>> = spans
            .iter()
            .rev()
            .map(|span| Span {
                t0: span.t1,
                t1: span.t0,
                ..*span
            })
            .collect();
        let Some(order) = EndOrder::of(self.joins(eval, &spans)?, self.joins(eval, &reversed)?)
        else {
            return Err(failure(
                UnavailableReason::BoundaryPcurveChainBroken,
                "the coedge's pcurve uses do not join from its start to its end",
            ));
        };
        let direction = match (order.sense(), spans.first(), spans.last()) {
            (None, Some(first), Some(last)) => self.closed_direction(eval, first, last, true)?,
            (direction, _, _) => direction,
        };
        let listed_backward = direction == Some(Sense::Reversed);
        Ok(Resolved {
            spans: if listed_backward { reversed } else { spans },
            directed: true,
            listed_backward,
        })
    }

    fn joins(&self, eval: &Eval<'_, '_>, spans: &[Span<'_>]) -> Measure<bool> {
        let mut images = Vec::with_capacity(spans.len());
        for span in spans {
            let (Some(a), Some(b)) = (soft(span.uv(eval, span.t0))?, soft(span.uv(eval, span.t1))?)
            else {
                return Ok(false);
            };
            let (Some(a), Some(b)) = (soft(self.map(eval, a))?, soft(self.map(eval, b))?) else {
                return Ok(false);
            };
            images.push([a, b]);
        }
        let fit = |joint: Option<usize>| joint.and_then(|at| spans.get(at)).map(|span| span.fit);
        Ok(chain_follows(
            &images,
            [self.start, self.end],
            |joint, left, right| {
                let fits = [fit(joint.checked_sub(1)), fit(Some(joint))];
                left.distance(right) <= fits.into_iter().flatten().fold(self.alpha, f64::max)
            },
        ))
    }

    pub(crate) fn witness(&self, eval: &Eval<'_, '_>, spans: &[Span<'_>]) -> Measure<f64> {
        let Some((curve, [c0, c1])) = self.curve else {
            return Ok(0.0);
        };
        let mut inverter = curve.inverter();
        let delta = spans.iter().map(|span| span.fit).fold(self.alpha, f64::max);
        let (Some(first), Some((last_index, last))) =
            (spans.first(), spans.iter().enumerate().next_back())
        else {
            return Ok(0.0);
        };
        let mut nodes: Vec<(usize, f64)> = vec![(0, first.t0)];
        for (index, span) in spans.iter().enumerate() {
            let mut cuts = vec![span.t0];
            let mut inner = span.breaks();
            if span.t1 < span.t0 {
                inner.reverse();
            } else {
                inner.sort_by(f64::total_cmp);
            }
            cuts.extend(inner);
            cuts.push(span.t1);
            for pair in cuts.windows(2) {
                for t in gauss_kronrod_nodes(pair[0], pair[1]) {
                    nodes.push((index, t));
                }
            }
        }
        nodes.push((last_index, last.t1));
        let period = curve.period();
        let direction = if c1 >= c0 { 1.0 } else { -1.0 };
        let mismatch =
            |message: &str| failure(UnavailableReason::BoundaryPcurveCurveMismatch, message);
        let mut previous = c0;
        let mut farthest: f64 = 0.0;
        let mut pcurve_caches: Vec<Option<PcurveSpanPower>> = vec![None; spans.len()];
        for (position, (index, t)) in nodes.iter().enumerate() {
            let point = self.map(
                eval,
                spans[*index].uv_cached(eval, *t, &mut pcurve_caches[*index])?,
            )?;
            let Some(found) = curve.parameter(eval, point, previous, delta, inverter.as_mut())?
            else {
                return Err(mismatch("the pcurve image leaves the edge's 3D curve"));
            };
            let lifted = nearest_lift(found, previous, period);
            let reached = curve.point(eval, lifted)?;
            farthest = farthest.max(reached.distance(point));
            let speed = curve.tangent(eval, lifted)?.norm();
            let resolution = if speed > 0.0 { delta / speed } else { 0.0 };
            if position == 0 && (lifted - c0).abs() > resolution {
                return Err(mismatch(
                    "the pcurve image does not start at the edge's 3D interval",
                ));
            }
            if position > 0 && (lifted - previous) * direction < -resolution {
                return Err(mismatch(
                    "the pcurve image runs back along the edge's 3D curve",
                ));
            }
            previous = lifted;
        }
        let speed = curve.tangent(eval, c1)?.norm();
        let resolution = if speed > 0.0 { delta / speed } else { 0.0 };
        if (previous - c1).abs() > resolution {
            return Err(mismatch(
                "the pcurve image does not cover the edge's 3D interval",
            ));
        }
        Ok(farthest)
    }
}

pub(crate) fn nesting_domain(chart: &Chart) -> bool {
    matches!(chart, Chart::Plane(_) | Chart::Cylinder(_) | Chart::Cone(_))
}
