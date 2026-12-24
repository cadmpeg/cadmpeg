// SPDX-License-Identifier: Apache-2.0
//! Where nonperiodic planar NURBS curves of positive weight meet lines, arcs,
//! and each other, and which way and how far such a curve runs.
//!
//! A crossing is found by Bezier subdivision: the hull of a piece and the
//! deviation of the piece from its chord certify that no crossing is lost.

use std::f64::consts::TAU;

use super::bezier::{homogeneous_spans, HomogeneousBezierSpan};
use crate::geometry::pcurve::PcurveNurbs;
use crate::math::planar::line_projection_parameter;
use crate::math::planar::segment::{
    chord_distance, directed_angle_parameter, point_chord_distance, PlanarSegment,
};
use crate::math::portable::Portable;
use crate::math::Point2;
use cadmpeg_core::convert::f64_from_index;

/// The most Bezier pieces to search for the crossings of one pair of curves. A
/// pair that needs more runs close along a stretch of its length.
// resource-cap: MAX_PAIR_EVALS = 4
pub const MAX_PAIR_EVALS: usize = 262_144;

/// Maximum Bezier subdivision evaluations inside a single overlapping knot span.
// resource-cap: MAX_SPAN_EVALS = 4
const MAX_SPAN_EVALS: usize = 16_384;

/// Maximum Bezier subdivision evaluations when finding parameters for one node.
// resource-cap: MAX_SPLIT_EVALS = 4
const MAX_SPLIT_EVALS: usize = 8_192;

/// Maximum distinct crossing clusters between one curve pair before treating
/// the pair as coincident or degenerate.
// resource-cap: MAX_CLUSTER_COUNT = 4
const MAX_CLUSTER_COUNT: usize = 64;

/// Angular tolerance in radians for treating an arc span as a full circle.
const FULL_CIRCLE_SPAN_TOLERANCE: f64 = 1.0e-9;

/// Minimum curve parameter width relative to full circle for `point_on_analytic_segment`
/// endpoint margin when arc length is tiny.
const LEAF_FLATTENING_FACTOR: f64 = 0.25;

/// Minimum chord length multiple of `tolerance` before treating a curve segment
/// as a leaf point.
const LEAF_CHORD_FACTOR: f64 = 2.0;

/// Minimum chord length multiple of `tolerance` for span-level coincidence
/// checks so degenerate short spans are not treated as coincident overlaps.
const COINCIDENT_SPAN_CHORD_FACTOR: f64 = 16.0;

/// Coincidence distance band as a multiple of `tolerance` for span-level
/// coincidence checks.
const COINCIDENT_BAND_FACTOR: f64 = 4.0;

/// Grazing-halo band as a multiple of `tolerance` within which adjacent same-band
/// hits are collapsed to their closest-approach point.
const GRAZING_BAND_FACTOR: f64 = 1.5;

/// Cluster merge distance as a multiple of `tolerance`.
const CLUSTER_MERGE_FACTOR: f64 = 4.0;

/// Minimum leaf half-width floor in millimetres.
const MIN_LEAF_FLOOR_MM: f64 = 1.0e-12;

/// Floating-point slack multiple of coordinate scale added to Bezier chord
/// deviation bounds.
const BEZIER_DEVIATION_ROUNDING_SLACK: f64 = 64.0 * f64::EPSILON;

/// Minimum tangent magnitude relative to coordinate scale for computing exact
/// NURBS curvature at a departure parameter.
const MIN_TANGENT_SPEED_FACTOR: f64 = 1.0e-12;

/// Minimum denominator for nonzero weight check during rational Bezier projection.
const MIN_WEIGHT_SCALE: f64 = 0.0;

/// Greatest number of times a piece is halved to find how far it turns about a
/// point off it.
const MAX_TURN_DEPTH: u32 = 48;

/// The half of the eight Gauss points of the interval from -1 to 1 above 0,
/// each with its weight.
const GAUSS: [(f64, f64); 4] = [
    (0.183_434_642_495_649_8, 0.362_683_783_378_362),
    (0.525_532_409_916_329, 0.313_706_645_877_887_3),
    (0.796_666_477_413_626_7, 0.222_381_034_453_374_5),
    (0.960_289_856_497_536_3, 0.101_228_536_290_376_3),
];

/// Convex-hull bounding box and homogeneous Bezier representation for one
/// active knot span of a nonperiodic positive-weight NURBS curve.
#[derive(Debug, Clone)]
struct SpanBound {
    span: HomogeneousBezierSpan<3>,
    bounds: [Point2; 2],
}

/// Active domain `[knots[degree], knots[points.len()]]` of a nonperiodic
/// positive-weight NURBS curve, with its overall control-hull bounds and per-span
/// homogeneous Bezier polygons.
#[derive(Debug, Clone)]
pub struct PlanarSpans {
    domain: [f64; 2],
    overall_bounds: [Point2; 2],
    spans: Vec<SpanBound>,
}

impl PlanarSpans {
    /// Builds span bounds for `curve`, returning `None` if periodic,
    /// non-finite, or containing any non-positive weight.
    pub fn build(curve: &PcurveNurbs) -> Option<Self> {
        if curve.periodic() {
            return None;
        }
        let degree = usize::try_from(curve.degree()).ok()?;
        if degree == 0 {
            return None;
        }
        let poles = curve.pole_rows();
        let count = poles.count();
        if count <= degree {
            return None;
        }
        let knots = curve.knots().as_slice();
        if knots.len() != count.checked_add(degree)?.checked_add(1)? {
            return None;
        }
        let mut max_weight = 0.0_f64;
        for index in 0..count {
            let weight = poles.weight_at(index).unwrap_or(1.0);
            if !weight.is_finite() || weight <= MIN_WEIGHT_SCALE {
                return None;
            }
            max_weight = max_weight.max(weight);
        }
        let domain = [knots[degree], knots[count]];
        if !domain[0].is_finite() || !domain[1].is_finite() || domain[0] >= domain[1] {
            return None;
        }
        let mut homogeneous = Vec::with_capacity(count);
        for index in 0..count {
            let p = poles.point_at(index)?.get();
            let w = poles.weight_at(index).unwrap_or(1.0) / max_weight;
            if !p.u.is_finite() || !p.v.is_finite() || !w.is_finite() || w <= MIN_WEIGHT_SCALE {
                return None;
            }
            let c = [w * p.u, w * p.v, w];
            if c.iter().any(|v| !v.is_finite()) {
                return None;
            }
            homogeneous.push(c);
        }
        let overall_bounds = control_box(curve, 0..count)?;
        let bezier_spans = homogeneous_spans::<3>(degree, knots, &homogeneous)?;
        let mut spans = Vec::with_capacity(bezier_spans.len());
        for span in bezier_spans {
            let (_, _, bounds, _) = bezier_hull_metrics(&span.controls)?;
            spans.push(SpanBound { span, bounds });
        }
        (!spans.is_empty()).then_some(Self {
            domain,
            overall_bounds,
            spans,
        })
    }

    /// The low and the high corner of a box that holds the curve.
    pub fn bounds(&self) -> [Point2; 2] {
        self.overall_bounds
    }

    /// The parameter interval of the whole curve.
    pub fn domain(&self) -> [f64; 2] {
        self.domain
    }

    /// The point of the curve at a parameter, taken into the domain.
    pub fn point_at(&self, parameter: f64) -> Point2 {
        let [low, high] = self.domain;
        let parameter = parameter.clamp(low, high);
        let at = self
            .spans
            .partition_point(|entry| entry.span.domain[1] < parameter);
        let HomogeneousBezierSpan { domain, controls } =
            &self.spans[at.min(self.spans.len() - 1)].span;
        let alpha = ((parameter - domain[0]) / (domain[1] - domain[0])).clamp(0.0, 1.0);
        let [u, v, weight] = bezier_eval(controls, alpha);
        Point2::new(u / weight, v / weight)
    }

    /// Twice the signed area under the curve from the parameter `from` to `to`, as
    /// the integral of `u dv - v du` with `u` and `v` measured from `about`. The
    /// sum over eight Gauss points of each Bezier piece is exact for an unweighted
    /// curve of degree up to eight.
    pub fn doubled_area(&self, from: f64, to: f64, about: Point2) -> f64 {
        let range = [from.min(to), from.max(to)];
        let area = self
            .spans
            .iter()
            .filter_map(|span| trim_bezier_to_range(&span.span, range))
            .map(|(_, mut controls)| {
                for [u, v, weight] in &mut controls {
                    *u -= about.u * *weight;
                    *v -= about.v * *weight;
                }
                bezier_doubled_area(&controls)
            })
            .sum::<f64>();
        if from <= to {
            area
        } else {
            -area
        }
    }

    /// The signed angle through which the direction from `at` to the curve turns
    /// from the parameter `from` to `to`. The point lies off the curve.
    pub fn turned(&self, from: f64, to: f64, at: Point2) -> f64 {
        let range = [from.min(to), from.max(to)];
        let mut open = self
            .spans
            .iter()
            .filter_map(|span| trim_bezier_to_range(&span.span, range))
            .map(|(_, controls)| (controls, 0))
            .collect::<Vec<_>>();
        let mut turned = 0.0;
        while let Some((controls, depth)) = open.pop() {
            let Some((first, last, bounds, _)) = bezier_hull_metrics(&controls) else {
                return f64::NAN;
            };
            // From outside the hull a piece turns by less than half a turn.
            if depth == MAX_TURN_DEPTH || !point_in_box(at, bounds, 0.0) {
                let (first, last) = (
                    [first.u - at.u, first.v - at.v],
                    [last.u - at.u, last.v - at.v],
                );
                let cross = first[0] * last[1] - first[1] * last[0];
                let along = first[0] * last[0] + first[1] * last[1];
                turned += cross.portable_atan2(along);
                continue;
            }
            let (left, right) = split_bezier_at(&controls, 0.5);
            open.extend([(left, depth + 1), (right, depth + 1)]);
        }
        if from <= to {
            turned
        } else {
            -turned
        }
    }

    /// The direction, as an angle, and the signed curvature with which the curve
    /// leaves the low end of the parameter interval in ascending order, or its
    /// high end in descending order where `ascending` is false. The curvature is
    /// `None` where the curve has no speed at that end.
    pub fn departure(
        &self,
        [range_lo, range_hi]: [f64; 2],
        ascending: bool,
    ) -> Option<(f64, Option<f64>)> {
        let [lo, hi] = [range_lo.min(range_hi), range_lo.max(range_hi)];
        if lo >= hi {
            return None;
        }
        let t = if ascending { lo } else { hi };
        let span = self.spans.iter().find(|entry| {
            let [a, b] = entry.span.domain;
            if ascending {
                a <= t && t < b
            } else {
                a < t && t <= b
            }
        })?;
        let [a, b] = span.span.domain;
        let alpha = ((t - a) / (b - a)).clamp(0.0, 1.0);
        let mut oriented = if ascending {
            let (_, right) = split_bezier_at(&span.span.controls, alpha);
            right
        } else {
            let (mut left, _) = split_bezier_at(&span.span.controls, alpha);
            left.reverse();
            left
        };
        let degree = oriented.len().checked_sub(1)?;
        if degree == 0 {
            return None;
        }
        let b0 = oriented[0];
        let b1 = oriented[1];
        let p0 = project_homogeneous(b0)?;
        let w0 = b0[2];
        let d_f = f64_from_index(degree)?;
        let nw1 = [
            d_f * (b1[0] - b0[0]),
            d_f * (b1[1] - b0[1]),
            d_f * (b1[2] - b0[2]),
        ];
        let v = Point2::new((nw1[0] - p0.u * nw1[2]) / w0, (nw1[1] - p0.v * nw1[2]) / w0);
        let speed = v.u.portable_hypot(v.v);
        let scale = oriented
            .iter()
            .filter_map(|c| project_homogeneous(*c))
            .flat_map(|p| [p.u.abs(), p.v.abs()])
            .fold(1.0_f64, f64::max);
        if !speed.is_finite() || speed <= MIN_TANGENT_SPEED_FACTOR * scale {
            // Fallback when first derivative vanishes at a clamped endpoint leg.
            let mut pts = Vec::with_capacity(oriented.len());
            for c in oriented.drain(..) {
                pts.push(project_homogeneous(c)?);
            }
            let mut legs = pts
                .windows(2)
                .map(|pair| (pair[1].u - pair[0].u, pair[1].v - pair[0].v))
                .filter(|leg| leg.0 != 0.0 || leg.1 != 0.0);
            let leg = legs.next()?;
            return Some((leg.1.portable_atan2(leg.0), None));
        }
        let angle = v.v.portable_atan2(v.u);
        let curvature = if degree >= 2 {
            let b2 = oriented[2];
            let c2 = d_f * f64_from_index(degree - 1)?;
            let nw2 = [
                c2 * (b2[0] - 2.0 * b1[0] + b0[0]),
                c2 * (b2[1] - 2.0 * b1[1] + b0[1]),
                c2 * (b2[2] - 2.0 * b1[2] + b0[2]),
            ];
            let a_vec = Point2::new(
                (nw2[0] - 2.0 * v.u * nw1[2] - p0.u * nw2[2]) / w0,
                (nw2[1] - 2.0 * v.v * nw1[2] - p0.v * nw2[2]) / w0,
            );
            let kappa = (v.u * a_vec.v - v.v * a_vec.u) / (speed * speed * speed);
            kappa.is_finite().then_some(kappa)
        } else {
            Some(0.0)
        };
        Some((angle, curvature))
    }

    /// The points where the curve, in the parameter interval `range` where one
    /// is given, meets `segment`. A stretch that runs along the segment has none.
    /// `None` where the pair is too close along its length to separate, or more
    /// pieces than `work` holds are searched. The search takes each from it.
    pub fn segment_crossings(
        &self,
        range: Option<[f64; 2]>,
        segment: &PlanarSegment,
        tolerance: f64,
        work: &mut usize,
    ) -> Option<Vec<Point2>> {
        let seg_bounds = segment.bounds();
        if !boxes_overlap(self.bounds(), seg_bounds, tolerance) {
            return Some(Vec::new());
        }
        let range = range.map_or(self.domain, |[a, b]| [a.min(b), a.max(b)]);
        let leaf_chord = (tolerance * LEAF_CHORD_FACTOR).max(MIN_LEAF_FLOOR_MM);
        let mut hits: Vec<(f64, Point2, f64)> = Vec::new();
        let mut trimmed_spans = Vec::new();

        for span in &self.spans {
            if !boxes_overlap(span.bounds, seg_bounds, tolerance) {
                continue;
            }
            let Some(([a, b], controls)) = trim_bezier_to_range(&span.span, range) else {
                continue;
            };
            let (p0, pd, _, _) = bezier_hull_metrics(&controls)?;
            if point_distance(p0, pd) > COINCIDENT_SPAN_CHORD_FACTOR * tolerance
                && span_coincident_with_analytic(&controls, segment, tolerance)
            {
                continue;
            }
            trimmed_spans.push(([a, b], controls.clone()));
            let mut span_evals = 0usize;
            let mut stack = vec![(a, b, controls)];
            while let Some((lo, hi, ctrls)) = stack.pop() {
                span_evals += 1;
                *work = work.checked_sub(1)?;
                if span_evals > MAX_SPAN_EVALS {
                    return None;
                }
                let (p0, pd, bounds, dev) = bezier_hull_metrics(&ctrls)?;
                if !boxes_overlap(bounds, seg_bounds, tolerance) {
                    continue;
                }
                if segment.chord_distance((p0, pd)) > dev + tolerance {
                    continue;
                }
                let mid = 0.5 * (lo + hi);
                let (left, right) = split_bezier_at(&ctrls, 0.5);
                let pm = project_homogeneous(*left.last().unwrap_or(&ctrls[0]))?;
                let chord_len = point_distance(p0, pd);
                if chord_len <= leaf_chord || mid == lo || mid == hi {
                    let dist = segment.distance(pm);
                    if dist <= dev + tolerance {
                        hits.push((mid, pm, dist));
                        if hits.len() > MAX_PAIR_EVALS / 2 {
                            return None;
                        }
                    }
                    continue;
                }
                if let Some(contact) =
                    flat_grazing_contact(lo, hi, &ctrls, (p0, pm, pd), dev, segment, tolerance)
                {
                    hits.push(contact);
                    if hits.len() > MAX_PAIR_EVALS / 2 {
                        return None;
                    }
                    continue;
                }
                stack.push((mid, hi, right));
                stack.push((lo, mid, left));
            }
        }
        let grazing_band = GRAZING_BAND_FACTOR * tolerance;
        let clustered =
            cluster_analytic_hits(&mut hits, tolerance * CLUSTER_MERGE_FACTOR, |t1, t2| {
                stay_in_analytic_band(&trimmed_spans, t1, t2, segment, grazing_band)
            });
        clustered.map(|clusters| {
            clusters
                .into_iter()
                .map(|(_, point)| point)
                .filter(|point| point_on_analytic_segment(*point, segment, tolerance))
                .collect()
        })
    }

    /// The points where two curves meet, each in its parameter interval where
    /// one is given. A stretch where the curves run along each other has its
    /// ends. `None` where the pair is too close along its length to separate, or
    /// more pieces than `work` holds are searched. The search takes each from
    /// it.
    pub fn crossings(
        &self,
        range: Option<[f64; 2]>,
        other: &Self,
        other_range: Option<[f64; 2]>,
        tolerance: f64,
        work: &mut usize,
    ) -> Option<Vec<Point2>> {
        if !boxes_overlap(self.bounds(), other.bounds(), tolerance) {
            return Some(Vec::new());
        }
        let l_range = range.map_or(self.domain, |[a, b]| [a.min(b), a.max(b)]);
        let r_range = other_range.map_or(other.domain, |[a, b]| [a.min(b), a.max(b)]);
        let leaf_chord = (tolerance * LEAF_CHORD_FACTOR).max(MIN_LEAF_FLOOR_MM);
        let mut hits: Vec<(f64, Point2, f64)> = Vec::new();

        for lspan in &self.spans {
            if !boxes_overlap(lspan.bounds, other.bounds(), tolerance) {
                continue;
            }
            let Some(([la, lb], l_ctrls)) = trim_bezier_to_range(&lspan.span, l_range) else {
                continue;
            };
            for rspan in &other.spans {
                if !boxes_overlap(lspan.bounds, rspan.bounds, tolerance) {
                    continue;
                }
                let Some(([ra, rb], r_ctrls)) = trim_bezier_to_range(&rspan.span, r_range) else {
                    continue;
                };
                let mut span_evals = 0usize;
                let mut stack = vec![(la, lb, l_ctrls.clone(), ra, rb, r_ctrls)];
                while let Some((ulo, uhi, u_ctrls, vlo, vhi, v_ctrls)) = stack.pop() {
                    span_evals += 1;
                    *work = work.checked_sub(1)?;
                    if span_evals > MAX_SPAN_EVALS {
                        return None;
                    }
                    let (Some((pu0, pud, u_bounds, u_dev)), Some((pv0, pvd, v_bounds, v_dev))) =
                        (bezier_hull_metrics(&u_ctrls), bezier_hull_metrics(&v_ctrls))
                    else {
                        return None;
                    };
                    if !boxes_overlap(u_bounds, v_bounds, tolerance) {
                        continue;
                    }
                    let chord_dist = chord_distance((pu0, pud), (pv0, pvd));
                    if chord_dist > u_dev + v_dev + tolerance {
                        continue;
                    }
                    let u_len = point_distance(pu0, pud);
                    let v_len = point_distance(pv0, pvd);
                    let umid = 0.5 * (ulo + uhi);
                    let vmid = 0.5 * (vlo + vhi);
                    if u_len > COINCIDENT_SPAN_CHORD_FACTOR * tolerance
                        && v_len > COINCIDENT_SPAN_CHORD_FACTOR * tolerance
                        && (bezier_coincident_with_bezier(&u_ctrls, &v_ctrls, tolerance)
                            || bezier_coincident_with_bezier(&v_ctrls, &u_ctrls, tolerance))
                    {
                        let band = COINCIDENT_BAND_FACTOR * tolerance;
                        if point_in_bezier(&v_ctrls, pu0, band) {
                            hits.push((ulo, pu0, 0.0));
                        }
                        if point_in_bezier(&v_ctrls, pud, band) {
                            hits.push((uhi, pud, 0.0));
                        }
                        if point_in_bezier(&u_ctrls, pv0, band) {
                            hits.push((umid, pv0, 0.0));
                        }
                        if point_in_bezier(&u_ctrls, pvd, band) {
                            hits.push((umid, pvd, 0.0));
                        }
                        continue;
                    }
                    let u_done = u_len <= leaf_chord || umid == ulo || umid == uhi;
                    let v_done = v_len <= leaf_chord || vmid == vlo || vmid == vhi;
                    if u_done && v_done {
                        let (u_left, _) = split_bezier_at(&u_ctrls, 0.5);
                        let (v_left, _) = split_bezier_at(&v_ctrls, 0.5);
                        let (Some(pu), Some(pv)) = (
                            project_homogeneous(*u_left.last().unwrap_or(&u_ctrls[0])),
                            project_homogeneous(*v_left.last().unwrap_or(&v_ctrls[0])),
                        ) else {
                            return None;
                        };
                        let mid_pt = Point2::new(0.5 * (pu.u + pv.u), 0.5 * (pu.v + pv.v));
                        hits.push((umid, mid_pt, chord_dist));
                        if hits.len() > MAX_PAIR_EVALS / 2 {
                            return None;
                        }
                    } else if !u_done && (v_done || u_len + u_dev >= v_len + v_dev) {
                        let (u_left, u_right) = split_bezier_at(&u_ctrls, 0.5);
                        stack.push((umid, uhi, u_right, vlo, vhi, v_ctrls.clone()));
                        stack.push((ulo, umid, u_left, vlo, vhi, v_ctrls));
                    } else {
                        let (v_left, v_right) = split_bezier_at(&v_ctrls, 0.5);
                        stack.push((ulo, uhi, u_ctrls.clone(), vmid, vhi, v_right));
                        stack.push((ulo, uhi, u_ctrls, vlo, vmid, v_left));
                    }
                }
            }
        }
        cluster_hits(&mut hits, tolerance * CLUSTER_MERGE_FACTOR)
            .map(|clusters| clusters.into_iter().map(|(_, point)| point).collect())
    }

    /// The parameters at which `nodes` that lie within `tolerance` of the curve
    /// divide the interval `range`, in ascending order and with the ends of the
    /// interval. `None` for an interval without length.
    pub fn split_parameters(
        &self,
        range: [f64; 2],
        nodes: &[Point2],
        tolerance: f64,
    ) -> Option<Vec<f64>> {
        let [r_lo, r_hi] = [range[0].min(range[1]), range[0].max(range[1])];
        if r_lo >= r_hi {
            return None;
        }
        let leaf_chord = (tolerance * LEAF_CHORD_FACTOR).max(MIN_LEAF_FLOOR_MM);
        let mut parameters = vec![r_lo, r_hi];
        let mut trimmed = Vec::new();
        let mut boxes = Vec::new();
        for span in &self.spans {
            if let Some(([a, b], controls)) = trim_bezier_to_range(&span.span, [r_lo, r_hi]) {
                let (_, _, bounds, _) = bezier_hull_metrics(&controls)?;
                boxes.push(bounds);
                trimmed.push(([a, b], controls));
            }
        }

        for &node in nodes {
            if !point_in_box(node, self.bounds(), tolerance) {
                continue;
            }
            let mut evals = 0usize;
            let mut node_hits: Vec<(f64, Point2, f64)> = Vec::new();
            for (([a, b], controls), bounds) in trimmed.iter().zip(&boxes) {
                if !point_in_box(node, *bounds, tolerance) {
                    continue;
                }
                let mut stack = vec![(*a, *b, controls.clone())];
                while let Some((lo, hi, ctrls)) = stack.pop() {
                    evals += 1;
                    if evals > MAX_SPLIT_EVALS {
                        return None;
                    }
                    let (p0, pd, bounds, dev) = bezier_hull_metrics(&ctrls)?;
                    if !point_in_box(node, bounds, tolerance) {
                        continue;
                    }
                    if point_chord_distance(node, (p0, pd)) > dev + tolerance {
                        continue;
                    }
                    let mid = 0.5 * (lo + hi);
                    let (left, right) = split_bezier_at(&ctrls, 0.5);
                    let pm = project_homogeneous(*left.last().unwrap_or(&ctrls[0]))?;
                    if point_distance(p0, pd) <= leaf_chord || mid == lo || mid == hi {
                        let dist = point_distance(pm, node);
                        if dist <= dev + tolerance {
                            node_hits.push((mid, pm, dist));
                        }
                    } else {
                        stack.push((mid, hi, right));
                        stack.push((lo, mid, left));
                    }
                }
            }
            let clusters = cluster_hits(&mut node_hits, tolerance * CLUSTER_MERGE_FACTOR)?;
            for (t, point) in clusters {
                if point_distance(point, node) <= tolerance && t > r_lo && t < r_hi {
                    parameters.push(t);
                }
            }
        }

        parameters.sort_by(f64::total_cmp);
        let near = |left: Point2, right: Point2| point_distance(left, right) <= tolerance;
        let mut kept: Vec<(f64, Point2)> = Vec::with_capacity(parameters.len());
        for parameter in parameters {
            let point = self.point_at(parameter);
            if let Some(&(last, before)) = kept.last() {
                // The two ends of a closed curve are one point, but the curve
                // between them leaves it.
                if near(before, point) && near(before, self.point_at(0.5 * (last + parameter))) {
                    if parameter == r_hi && kept.len() > 1 {
                        kept.pop();
                        kept.push((parameter, point));
                    }
                    continue;
                }
            }
            kept.push((parameter, point));
        }
        (kept.len() >= 2).then(|| kept.into_iter().map(|(parameter, _)| parameter).collect())
    }

    /// Whether the curve passes within `tolerance` of `point` in the parameter
    /// interval.
    pub fn passes(&self, [r_lo, r_hi]: [f64; 2], point: Point2, tolerance: f64) -> bool {
        let range = [r_lo.min(r_hi), r_lo.max(r_hi)];
        if !point_in_box(point, self.bounds(), tolerance) {
            return false;
        }
        for span in &self.spans {
            if !point_in_box(point, span.bounds, tolerance) {
                continue;
            }
            let Some((_, controls)) = trim_bezier_to_range(&span.span, range) else {
                continue;
            };
            if point_in_bezier(&controls, point, tolerance) {
                return true;
            }
        }
        false
    }

    /// Whether the pieces of two curves in their parameter intervals run along
    /// each other within `tolerance`.
    pub fn runs_along(
        &self,
        range: [f64; 2],
        other: &Self,
        other_range: [f64; 2],
        tolerance: f64,
    ) -> bool {
        if !boxes_overlap(self.bounds(), other.bounds(), tolerance) {
            return false;
        }
        let trimmed = |spans: &Self, [first, last]: [f64; 2]| {
            let range = [first.min(last), first.max(last)];
            spans
                .spans
                .iter()
                .filter_map(|span| trim_bezier_to_range(&span.span, range))
                .collect::<Vec<_>>()
        };
        let along = |pieces: &[([f64; 2], Vec<[f64; 3]>)], spans: &Self, range: [f64; 2]| {
            !pieces.is_empty()
                && pieces.iter().all(|(_, controls)| {
                    [0.1, 0.3, 0.5, 0.7, 0.9].into_iter().all(|fraction| {
                        bezier_eval_point(controls, fraction)
                            .is_some_and(|point| spans.passes(range, point, tolerance))
                    })
                })
        };
        along(&trimmed(self, range), other, other_range)
            && along(&trimmed(other, other_range), self, range)
    }
}

fn control_box(
    curve: &PcurveNurbs,
    indices: impl IntoIterator<Item = usize>,
) -> Option<[Point2; 2]> {
    let poles = curve.pole_rows();
    let mut min_u = f64::INFINITY;
    let mut min_v = f64::INFINITY;
    let mut max_u = f64::NEG_INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut any = false;
    for index in indices {
        let p = poles.point_at(index)?.get();
        min_u = min_u.min(p.u);
        min_v = min_v.min(p.v);
        max_u = max_u.max(p.u);
        max_v = max_v.max(p.v);
        any = true;
    }
    (any && min_u.is_finite() && min_v.is_finite() && max_u.is_finite() && max_v.is_finite())
        .then_some([Point2::new(min_u, min_v), Point2::new(max_u, max_v)])
}

fn boxes_overlap(left: [Point2; 2], right: [Point2; 2], tolerance: f64) -> bool {
    left[0].u <= right[1].u + tolerance
        && left[1].u >= right[0].u - tolerance
        && left[0].v <= right[1].v + tolerance
        && left[1].v >= right[0].v - tolerance
}

fn point_in_box(point: Point2, bounds: [Point2; 2], tolerance: f64) -> bool {
    point.u >= bounds[0].u - tolerance
        && point.u <= bounds[1].u + tolerance
        && point.v >= bounds[0].v - tolerance
        && point.v <= bounds[1].v + tolerance
}

/// The two Bezier polygons that meet at `alpha`.
fn split_bezier_at(controls: &[[f64; 3]], alpha: f64) -> (Vec<[f64; 3]>, Vec<[f64; 3]>) {
    let count = controls.len();
    let mut left = Vec::with_capacity(count);
    let mut right = controls.to_vec();
    left.push(right[0]);
    for step in 1..count {
        lower_degree(&mut right[..=count - step], alpha);
        left.push(right[0]);
    }
    (left, right)
}

/// One de Casteljau step: each row but the last becomes the point at `alpha`
/// between it and the next.
fn lower_degree(rows: &mut [[f64; 3]], alpha: f64) {
    let beta = 1.0 - alpha;
    for at in 1..rows.len() {
        let next = rows[at];
        for (value, next) in rows[at - 1].iter_mut().zip(next) {
            *value = beta * *value + alpha * next;
        }
    }
}

/// Twice the signed area under a Bezier piece about the origin.
fn bezier_doubled_area(controls: &[[f64; 3]]) -> f64 {
    let Some(degree) = controls.len().checked_sub(1).and_then(f64_from_index) else {
        return 0.0;
    };
    let mut rows = Vec::with_capacity(controls.len());
    let mut at = |alpha: f64| {
        rows.clear();
        rows.extend_from_slice(controls);
        for count in (3..=controls.len()).rev() {
            lower_degree(&mut rows[..count], alpha);
        }
        let [first, second, ..] = rows[..] else {
            return 0.0;
        };
        let [u, v, weight] =
            std::array::from_fn(|axis| (1.0 - alpha) * first[axis] + alpha * second[axis]);
        let [du, dv] = [0, 1].map(|axis| degree * (second[axis] - first[axis]));
        (u * dv - v * du) / (weight * weight)
    };
    GAUSS
        .into_iter()
        .map(|(offset, weight)| 0.5 * weight * (at(0.5 - 0.5 * offset) + at(0.5 + 0.5 * offset)))
        .sum()
}

fn trim_bezier_to_range(
    span: &HomogeneousBezierSpan<3>,
    [r_lo, r_hi]: [f64; 2],
) -> Option<([f64; 2], Vec<[f64; 3]>)> {
    let a = span.domain[0].max(r_lo);
    let b = span.domain[1].min(r_hi);
    if a >= b {
        return None;
    }
    let mut lo = span.domain[0];
    let mut hi = span.domain[1];
    let mut controls = span.controls.clone();
    if a > lo {
        let alpha = ((a - lo) / (hi - lo)).clamp(0.0, 1.0);
        let (_, right) = split_bezier_at(&controls, alpha);
        controls = right;
        lo = a;
    }
    if b < hi {
        let alpha = ((b - lo) / (hi - lo)).clamp(0.0, 1.0);
        let (left, _) = split_bezier_at(&controls, alpha);
        controls = left;
        hi = b;
    }
    (lo < hi).then_some(([lo, hi], controls))
}

fn project_homogeneous(c: [f64; 3]) -> Option<Point2> {
    if !c[2].is_finite() || c[2] <= MIN_WEIGHT_SCALE {
        return None;
    }
    let p = Point2::new(c[0] / c[2], c[1] / c[2]);
    (p.u.is_finite() && p.v.is_finite()).then_some(p)
}

fn bezier_eval(controls: &[[f64; 3]], alpha: f64) -> [f64; 3] {
    if alpha <= 0.0 {
        return controls[0];
    }
    if alpha >= 1.0 {
        return controls[controls.len() - 1];
    }
    let mut rows = controls.to_vec();
    for count in (2..=rows.len()).rev() {
        lower_degree(&mut rows[..count], alpha);
    }
    rows[0]
}

fn bezier_eval_point(controls: &[[f64; 3]], alpha: f64) -> Option<Point2> {
    project_homogeneous(bezier_eval(controls, alpha))
}

/// Computes `(p0, pd, aabb_bounds, chord_deviation_bound)` for a homogeneous
/// Bezier segment. Because all weights are positive, every point of the
/// rational Bezier curve lies inside the convex hull of its projected control
/// points and within `chord_deviation_bound` of `segment(p0, pd)`.
fn bezier_hull_metrics(controls: &[[f64; 3]]) -> Option<(Point2, Point2, [Point2; 2], f64)> {
    let last = controls.len().checked_sub(1)?;
    let p0 = project_homogeneous(controls[0])?;
    let pd = project_homogeneous(controls[last])?;
    let mut min_u = p0.u.min(pd.u);
    let mut min_v = p0.v.min(pd.v);
    let mut max_u = p0.u.max(pd.u);
    let mut max_v = p0.v.max(pd.v);
    let mut max_dev = 0.0_f64;
    if last >= 2 {
        let denom = f64_from_index(last)?;
        for (i, c) in controls.iter().enumerate().take(last).skip(1) {
            let p = project_homogeneous(*c)?;
            min_u = min_u.min(p.u);
            min_v = min_v.min(p.v);
            max_u = max_u.max(p.u);
            max_v = max_v.max(p.v);
            let frac = f64_from_index(i)? / denom;
            let on_chord = Point2::new(p0.u + (pd.u - p0.u) * frac, p0.v + (pd.v - p0.v) * frac);
            max_dev = max_dev.max(point_distance(p, on_chord));
        }
    }
    let scale = [min_u.abs(), min_v.abs(), max_u.abs(), max_v.abs(), 1.0]
        .into_iter()
        .fold(0.0_f64, f64::max);
    let dev = max_dev + BEZIER_DEVIATION_ROUNDING_SLACK * scale;
    Some((
        p0,
        pd,
        [Point2::new(min_u, min_v), Point2::new(max_u, max_v)],
        dev,
    ))
}

fn point_distance(a: Point2, b: Point2) -> f64 {
    (a.u - b.u).portable_hypot(a.v - b.v)
}

fn signed_distance_to_carrier(point: Point2, segment: &PlanarSegment) -> f64 {
    match segment {
        PlanarSegment::Line { start, end } => {
            let len = point_distance(*start, *end);
            if len == 0.0 {
                return point_distance(point, *start);
            }
            ((end.u - start.u) * (point.v - start.v) - (end.v - start.v) * (point.u - start.u))
                / len
        }
        PlanarSegment::Arc { center, radius, .. } => point_distance(point, *center) - radius.get(),
    }
}

fn point_on_analytic_segment(point: Point2, segment: &PlanarSegment, tolerance: f64) -> bool {
    match segment {
        PlanarSegment::Line { start, end } => {
            point_chord_distance(point, (*start, *end)) <= tolerance
                && line_projection_parameter(*start, *end, point).is_some_and(|parameter| {
                    let length = point_distance(*start, *end).max(tolerance);
                    let margin = tolerance / length;
                    parameter.get() >= -margin && parameter.get() <= 1.0 + margin
                })
        }
        PlanarSegment::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => {
            let r = radius.get();
            if (point_distance(point, *center) - r).abs() > tolerance {
                return false;
            }
            let span = (end_angle - start_angle).abs();
            if span >= TAU - FULL_CIRCLE_SPAN_TOLERANCE {
                return true;
            }
            let angle = (point.v - center.v).portable_atan2(point.u - center.u);
            let arc_length = (r * span).max(tolerance);
            let margin = tolerance / arc_length;
            directed_angle_parameter(angle, *start_angle, *end_angle)
                .is_some_and(|parameter| parameter >= -margin && parameter <= 1.0 + margin)
        }
    }
}

/// Returns `Some(best_hit)` when `[lo, hi]` is flat within `0.25 * tolerance`,
/// `segment` is flat across `chord(p0, pd)` within `0.25 * tolerance`, and the
/// segment stays in a single-sign grazing contact inside `tolerance` (so there
/// is at most one closest-approach point, without subdividing a G1/G2 tangency
/// halo into thousands of leaves).
fn flat_grazing_contact(
    lo: f64,
    hi: f64,
    controls: &[[f64; 3]],
    (p0, pm, pd): (Point2, Point2, Point2),
    dev: f64,
    segment: &PlanarSegment,
    tolerance: f64,
) -> Option<(f64, Point2, f64)> {
    let flat_limit = LEAF_FLATTENING_FACTOR * tolerance;
    if dev > flat_limit {
        return None;
    }
    let chord_len = point_distance(p0, pd);
    let s0 = signed_distance_to_carrier(p0, segment);
    let sd = signed_distance_to_carrier(pd, segment);
    if s0 * sd < 0.0 {
        return None;
    }
    let sagitta_ok = match segment {
        PlanarSegment::Line { .. } => true,
        PlanarSegment::Arc { radius, .. } => {
            let r = radius.get();
            r > 0.0 && (chord_len * chord_len) / (8.0 * r) <= flat_limit
        }
    };
    if !sagitta_ok {
        return None;
    }
    let d0 = segment.distance(p0);
    let dm = segment.distance(pm);
    let dd = segment.distance(pd);
    if d0 > tolerance || dm > tolerance || dd > tolerance {
        return None;
    }
    let mut best = if d0 <= dd { (lo, p0, d0) } else { (hi, pd, dd) };
    let mid = 0.5 * (lo + hi);
    if dm < best.2 {
        best = (mid, pm, dm);
    }
    if let PlanarSegment::Arc { center, .. } = *segment {
        if let Some(foot_alpha) = line_projection_parameter(p0, pd, center) {
            let alpha = foot_alpha.get();
            if alpha > 0.0 && alpha < 1.0 {
                if let Some(pf) = bezier_eval_point(controls, alpha) {
                    let df = segment.distance(pf);
                    if df < best.2 {
                        best = (lo + (hi - lo) * alpha, pf, df);
                    }
                }
            }
        }
    }
    (best.2 <= tolerance).then_some(best)
}

fn stay_in_analytic_band(
    spans: &[([f64; 2], Vec<[f64; 3]>)],
    t1: f64,
    t2: f64,
    segment: &PlanarSegment,
    band: f64,
) -> bool {
    if (t2 - t1).abs() <= MIN_LEAF_FLOOR_MM {
        return true;
    }
    for frac in [0.25, 0.5, 0.75] {
        let t = t1 + (t2 - t1) * frac;
        let Some(pt) = eval_trimmed_spans(spans, t) else {
            return false;
        };
        if segment.distance(pt) > band {
            return false;
        }
    }
    true
}

fn eval_trimmed_spans(spans: &[([f64; 2], Vec<[f64; 3]>)], t: f64) -> Option<Point2> {
    if let Some(([a, b], controls)) = spans.get(spans.partition_point(|(domain, _)| domain[1] < t))
    {
        if t >= *a && t <= *b {
            let alpha = if *b > *a { (t - *a) / (*b - *a) } else { 0.0 };
            return bezier_eval_point(controls, alpha);
        }
    }
    None
}

/// Whether `point` lies within `tolerance` of the homogeneous Bezier segment
/// `controls`.
fn point_in_bezier(controls: &[[f64; 3]], point: Point2, tolerance: f64) -> bool {
    let leaf_chord = (tolerance * LEAF_CHORD_FACTOR).max(MIN_LEAF_FLOOR_MM);
    let mut evals = 0usize;
    let mut stack = vec![controls.to_vec()];
    while let Some(ctrls) = stack.pop() {
        evals += 1;
        if evals > MAX_SPLIT_EVALS {
            return false;
        }
        let Some((p0, pd, bounds, dev)) = bezier_hull_metrics(&ctrls) else {
            return false;
        };
        if !point_in_box(point, bounds, tolerance) {
            continue;
        }
        if point_chord_distance(point, (p0, pd)) > dev + tolerance {
            continue;
        }
        let (left, right) = split_bezier_at(&ctrls, 0.5);
        let Some(pm) = project_homogeneous(*left.last().unwrap_or(&ctrls[0])) else {
            return false;
        };
        if point_distance(pm, point) <= tolerance {
            return true;
        }
        if point_distance(p0, pd) <= leaf_chord {
            continue;
        }
        stack.push(right);
        stack.push(left);
    }
    false
}

fn cluster_hits(
    hits: &mut [(f64, Point2, f64)],
    merge_distance: f64,
) -> Option<Vec<(f64, Point2)>> {
    cluster_analytic_hits(hits, merge_distance, |_, _| false)
}

fn cluster_analytic_hits(
    hits: &mut [(f64, Point2, f64)],
    merge_distance: f64,
    same_grazing_band: impl Fn(f64, f64) -> bool,
) -> Option<Vec<(f64, Point2)>> {
    if hits.is_empty() {
        return Some(Vec::new());
    }
    hits.sort_by(|left, right| left.0.total_cmp(&right.0));
    let mut clusters: Vec<(f64, Point2, f64)> = Vec::new();
    for &(t, point, dist) in hits.iter() {
        if let Some(last) = clusters.last_mut() {
            if point_distance(last.1, point) <= merge_distance || same_grazing_band(last.0, t) {
                if dist < last.2 {
                    *last = (t, point, dist);
                }
                continue;
            }
        }
        clusters.push((t, point, dist));
        if clusters.len() > MAX_CLUSTER_COUNT {
            return None;
        }
    }
    Some(clusters.into_iter().map(|(t, p, _)| (t, p)).collect())
}

/// Whether `controls` lies coincidently along `segment` (nonzero chord length
/// with 5 sample points all on `segment` within `4 * tolerance`).
fn span_coincident_with_analytic(
    controls: &[[f64; 3]],
    segment: &PlanarSegment,
    tolerance: f64,
) -> bool {
    let Some(p0) = bezier_eval_point(controls, 0.0) else {
        return false;
    };
    let Some(p4) = bezier_eval_point(controls, 1.0) else {
        return false;
    };
    if point_distance(p0, p4) <= COINCIDENT_SPAN_CHORD_FACTOR * tolerance {
        return false;
    }
    let band = COINCIDENT_BAND_FACTOR * tolerance;
    if !point_on_analytic_segment(p0, segment, band)
        || !point_on_analytic_segment(p4, segment, band)
    {
        return false;
    }
    for fraction in [0.25, 0.5, 0.75] {
        let Some(p) = bezier_eval_point(controls, fraction) else {
            return false;
        };
        if !point_on_analytic_segment(p, segment, band) {
            return false;
        }
    }
    true
}

/// Whether 5 sample points along `controls` lie within `4 * tolerance` of
/// `other`.
fn bezier_coincident_with_bezier(
    controls: &[[f64; 3]],
    other: &[[f64; 3]],
    tolerance: f64,
) -> bool {
    let band = COINCIDENT_BAND_FACTOR * tolerance;
    for fraction in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let Some(p) = bezier_eval_point(controls, fraction) else {
            return false;
        };
        if !point_in_bezier(other, p, band) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests;
