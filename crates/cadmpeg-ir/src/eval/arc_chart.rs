// SPDX-License-Identifier: Apache-2.0
//! Parameter-space curves on spline surfaces that are built from arcs.
//!
//! A source states the coordinate that turns about an axis, or that runs along
//! a circular profile, in proportion to the angle, and the construction of a
//! surface keeps that coordinate. The exact spline surface has it on the same
//! interval, but reaches each angle at another parameter. A curve that is drawn
//! in the coordinates of the construction goes through the [`ArcChart`] of the
//! surface before it is put on the spline, or it leaves the edge that it bounds.

use super::{admission::EvaluationAdmission, decode::pcurve_uv, finite_or_refusal};
use crate::eval::approximation::follow_spans;
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::pcurve::{LinePcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use crate::geometry::placement::placed_pcurve;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{
    CompositeCurveSegments, Curve, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry,
    SurfaceGeometry,
};
use crate::ids::CurveId;
use crate::math::{Point2, Point3};
use crate::scalar::FinitePoint2;
use crate::scalar::IncreasingParameterInterval;
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::transform::Transform2;
use cadmpeg_core::decode::ResourceLimit;

const LINEAR_SPREAD: f64 = 1.0e-3;
const FIT: f64 = 1.0e-6;
const SAME_ARC: f64 = 1.0e-9;
/// The rounding of a point of a curve, relative to its largest coordinate.
const ROUNDING: f64 = 1.0e-14;
/// The extent below which the values of a curve along a coordinate are the same
/// but for rounding, relative to the largest of them.
const LEVEL: f64 = 1.0e-6;
const OUTLINE_STEPS: u32 = 32;
/// The part of the tolerance of a trim that its fit may use. The rest is for the
/// curves and points that the trim must meet.
const TRIM_FIT_SHARE: f64 = 0.1;

/// The arcs along one coordinate of a spline.
///
/// The spline parameter and the source parameter run over the same interval.
/// Over an arc the source parameter is in proportion to the parameter that the
/// arc states.
#[derive(Debug, Clone, PartialEq)]
pub enum CoordinateArcs {
    /// One arc is the whole coordinate. Outside its domain it continues as in
    /// [`RationalArc::parameter_from_even`].
    Whole(RationalArc),
    /// Each arc is a part of the coordinate. Outside the arcs the two
    /// parameters are the same.
    Parts(Vec<RationalArc>),
}

impl Default for CoordinateArcs {
    fn default() -> Self {
        Self::Parts(Vec::new())
    }
}

impl From<Option<RationalArc>> for CoordinateArcs {
    fn from(arc: Option<RationalArc>) -> Self {
        arc.map_or_else(Self::default, Self::Whole)
    }
}

impl CoordinateArcs {
    /// The arcs in no particular order.
    #[must_use]
    pub fn as_slice(&self) -> &[RationalArc] {
        match self {
            Self::Whole(arc) => std::slice::from_ref(arc),
            Self::Parts(arcs) => arcs,
        }
    }

    /// Whether every source parameter is the spline parameter.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.as_slice().is_empty()
    }

    /// The spline parameter at the source parameter `source`.
    #[must_use]
    pub fn spline_parameter(&self, source: f64) -> f64 {
        match self {
            Self::Whole(arc) => Some(arc),
            Self::Parts(arcs) => arcs.iter().find(|arc| covers(arc, source)),
        }
        .map_or(source, |arc| arc.parameter_from_even(source))
    }

    fn bends(&self, within: [f64; 2]) -> impl Iterator<Item = f64> + '_ {
        let whole = matches!(self, Self::Whole(_));
        self.as_slice().iter().flat_map(move |arc| {
            arc.even_joints(within)
                .filter(move |joint| whole || covers(arc, *joint))
        })
    }
}

fn covers(arc: &RationalArc, parameter: f64) -> bool {
    let [start, end] = arc.domain();
    (start..=end).contains(&parameter)
}

/// The arcs along both coordinates of a spline surface.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArcChart {
    rescaled: [Option<[[f64; 2]; 2]>; 2],
    arcs: [CoordinateArcs; 2],
}

/// Shared affine relation between surface coordinates `runs`, directrix/angle
/// coordinates `states`, and spline knots `[start, end]`.
#[derive(Clone, Copy)]
struct ParameterMap {
    /// Affine map from caller surface parameter `u` to spline knot `t`, when
    /// caller `u` is not already on the spline knot domain.
    rescaled: Option<[[f64; 2]; 2]>,
    /// Derivative `d(state) / d(spline_knot)`.
    rate: f64,
    /// Anchor `(state_origin, knot_origin)` satisfying
    /// `knot = knot_origin + (state - state_origin) / rate`.
    state_origin: f64,
    knot_origin: f64,
}

impl ParameterMap {
    fn of(runs: Option<[f64; 2]>, states: Option<[f64; 2]>, start: f64, end: f64) -> Self {
        let width = end - start;
        let on_spline = |interval: [f64; 2]| {
            (interval[0] - start).abs() <= SAME_ARC * width
                && (interval[1] - end).abs() <= SAME_ARC * width
        };
        match (runs, states) {
            (Some(runs), Some(states))
                if on_spline(states) && !on_spline(runs) && runs[1] != runs[0] =>
            {
                Self {
                    rescaled: Some([runs, states]),
                    rate: 1.0,
                    state_origin: 0.0,
                    knot_origin: 0.0,
                }
            }
            (Some(runs), Some(states)) if runs[1] != runs[0] => Self {
                rescaled: None,
                rate: (states[1] - states[0]) / (runs[1] - runs[0]),
                state_origin: states[0],
                knot_origin: runs[0],
            },
            _ => Self {
                rescaled: None,
                rate: 1.0,
                state_origin: 0.0,
                knot_origin: 0.0,
            },
        }
    }

    fn state_to_knot(self, state: f64) -> Option<f64> {
        if !self.rate.is_finite() || self.rate == 0.0 {
            return None;
        }
        Some(self.knot_origin + (state - self.state_origin) / self.rate)
    }

    fn angle_width(self, knot_width: f64) -> f64 {
        self.rate * knot_width
    }
}

struct SweptCoordinate<'a> {
    directrix: Option<&'a CurveId>,
    runs: Option<[f64; 2]>,
    states: Option<[f64; 2]>,
    is_angle: bool,
}

impl SweptCoordinate<'_> {
    fn on(
        &self,
        spline: &NurbsSurface,
        axis: usize,
    ) -> (Option<ParameterMap>, Option<RationalArc>) {
        let (degree, knots) = if axis == 0 {
            (spline.u_degree(), spline.u_knots())
        } else {
            (spline.v_degree(), spline.v_knots())
        };
        let knots = knots.as_slice();
        let (Some(&start), Some(&end)) = (knots.first(), knots.last()) else {
            return (None, None);
        };
        let width = end - start;
        let map = ParameterMap::of(self.runs, self.states, start, end);
        let arc = (self.is_angle && degree == 2)
            .then(|| RationalArc::circular([0.0, map.angle_width(width)], [start, end]))
            .flatten()
            .filter(|arc| arc_matches_spline(spline, axis, knots, arc, width, None));
        (Some(map), arc)
    }
}

/// Matches `arc` against `knots` and the weights of `spline` on `axis`.
/// When `interior_weight_offset` is `Some(offset)`, assumes C0 double interior
/// junctions so the expected interior knot run is `&stated[2..stated.len() - 2]`.
fn arc_matches_spline(
    spline: &NurbsSurface,
    axis: usize,
    knots: &[f64],
    arc: &RationalArc,
    width: f64,
    interior_weight_offset: Option<usize>,
) -> bool {
    let stated = arc.knots();
    let (expected_knots, weight_offset) = match interior_weight_offset {
        Some(offset) => (&stated[2..stated.len() - 2], offset),
        None => (stated.as_slice(), 0),
    };
    if knots.len() != expected_knots.len()
        || !knots
            .iter()
            .zip(expected_knots)
            .all(|(knot, expected)| (knot - expected).abs() <= SAME_ARC * width)
    {
        return false;
    }
    let weight = |index: usize| {
        let (u, v) = if axis == 0 {
            (weight_offset + index, 0)
        } else {
            (0, weight_offset + index)
        };
        spline.weight(u, v).map(NonZeroReal::get)
    };
    weight(0).is_some_and(|first| {
        arc.poles().enumerate().all(|(index, pole)| {
            weight(index).is_some_and(|w| {
                let expected = pole.weight.get();
                (w / first - expected).abs() <= SAME_ARC * expected
            })
        })
    })
}

fn composite_arcs<'a>(
    segments: &CompositeCurveSegments,
    directrix: &Curve,
    map: ParameterMap,
    spline: &NurbsSurface,
    axis: usize,
    curve: &impl Fn(&CurveId) -> Option<&'a Curve>,
) -> Vec<RationalArc> {
    if (if axis == 0 {
        spline.u_degree()
    } else {
        spline.v_degree()
    }) != 2
    {
        return Vec::new();
    }
    let Some(range) = directrix.parameter_range else {
        return Vec::new();
    };
    let knots = if axis == 0 {
        spline.u_knots()
    } else {
        spline.v_knots()
    }
    .as_slice();
    let (Some(&knot_lo), Some(&knot_hi)) = (knots.first(), knots.last()) else {
        return Vec::new();
    };
    let Some(last_knot) = knots.len().checked_sub(1) else {
        return Vec::new();
    };
    let total_width = knot_hi - knot_lo;
    if total_width <= 0.0 || !map.rate.is_finite() || map.rate == 0.0 {
        return Vec::new();
    }
    let tol = SAME_ARC * total_width;
    let mut at = range.endpoints()[0];
    let mut arcs = Vec::new();
    for segment in segments {
        let Some(child) = curve(&segment.curve) else {
            return arcs;
        };
        let Some(child_range) = child.parameter_range else {
            return arcs;
        };
        let [child_start, child_end] = child_range.endpoints();
        let seg_width = child_end - child_start;
        let (Some(seg_start), Some(seg_end)) =
            (map.state_to_knot(at), map.state_to_knot(at + seg_width))
        else {
            return arcs;
        };
        let seg_domain = [seg_start, seg_end];
        at += seg_width;
        if !child.geometry.solved().is_some_and(is_ellipse) {
            continue;
        }
        let Some(first_span) = (2..last_knot).find(|&i| {
            (knots[i] - seg_domain[0]).abs() <= tol && knots[i + 1] > seg_domain[0] + tol
        }) else {
            continue;
        };
        let Some(last_span_end) = ((first_span + 1)..last_knot).find(|&j| {
            (knots[j] - seg_domain[1]).abs() <= tol && knots[j - 1] < seg_domain[1] - tol
        }) else {
            continue;
        };
        // `arc_matches_spline` expects multiplicity >= 2 at both boundaries of the arc.
        if (knots[first_span - 1] - seg_domain[0]).abs() > tol
            || (knots[last_span_end + 1] - seg_domain[1]).abs() > tol
        {
            continue;
        }
        let Some(arc) = RationalArc::circular(
            [0.0, map.angle_width(seg_domain[1] - seg_domain[0])],
            seg_domain,
        ) else {
            continue;
        };
        if arc_matches_spline(
            spline,
            axis,
            &knots[first_span..=last_span_end],
            &arc,
            total_width,
            Some(first_span - 2),
        ) {
            arcs.push(arc);
        }
    }
    arcs
}

#[derive(Clone, Copy)]
struct Lane {
    ends: [f64; 2],
    /// The length of one radian along an arc. Otherwise the extent, or the
    /// smallest one that is not rounding.
    scale: f64,
}

impl ArcChart {
    /// The chart of a surface with the arcs `u` and `v` along its coordinates.
    #[must_use]
    pub const fn new(u: CoordinateArcs, v: CoordinateArcs) -> Self {
        Self {
            rescaled: [None, None],
            arcs: [u, v],
        }
    }

    pub fn linear(intervals: [[[f64; 2]; 2]; 2]) -> Self {
        Self {
            rescaled: intervals.map(|interval| (interval[0] != interval[1]).then_some(interval)),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn over_part(self, intervals: [[[f64; 2]; 2]; 2]) -> Self {
        let [[runs_u, states_u], [runs_v, states_v]] = intervals;
        let [start, end] = [0, 1].map(|at| self.rescale(Point2::new(states_u[at], states_v[at])));
        let part = Self::linear([[runs_u, [start.u, end.u]], [runs_v, [start.v, end.v]]]);
        Self {
            rescaled: part.rescaled,
            arcs: self.arcs,
        }
    }

    #[must_use]
    pub fn of_solved_form<'a>(
        surface: &SurfaceGeometry,
        construction: &ProceduralSurface,
        curve: impl Fn(&CurveId) -> Option<&'a Curve>,
    ) -> Self {
        let Some(SolvedSurfaceGeometry::Nurbs(spline)) = surface.solved() else {
            return Self::default();
        };
        let is_conic = |id: &CurveId| {
            curve(id)
                .and_then(|curve| curve.geometry.solved())
                .is_some_and(is_ellipse)
        };
        let runs = construction
            .directrix_carrier_interval()
            .map(|interval| interval.map(FiniteReal::get));
        let coordinates: [Option<SweptCoordinate<'_>>; 2] = match construction.definition() {
            ProceduralSurfaceDefinition::Revolution(revolution) => {
                let directrix = revolution.directrix();
                let turn = SweptCoordinate {
                    directrix: None,
                    runs: revolution
                        .angular_parameter_interval()
                        .map(IncreasingParameterInterval::endpoints),
                    states: Some(revolution.angular_interval().endpoints()),
                    is_angle: true,
                };
                let p = SweptCoordinate {
                    directrix: Some(directrix),
                    runs,
                    states: revolution
                        .parameter_interval()
                        .map(IncreasingParameterInterval::endpoints),
                    is_angle: is_conic(directrix),
                };
                if *revolution.transposed() {
                    [Some(turn), Some(p)]
                } else {
                    [Some(p), Some(turn)]
                }
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                let directrix = extrusion.directrix();
                [
                    Some(SweptCoordinate {
                        directrix: Some(directrix),
                        runs,
                        states: extrusion
                            .parameter_interval()
                            .map(IncreasingParameterInterval::endpoints),
                        is_angle: is_conic(directrix),
                    }),
                    None,
                ]
            }
            ProceduralSurfaceDefinition::Sum(sum) => {
                let first = sum.first();
                let second = sum.second();
                [
                    Some(SweptCoordinate {
                        directrix: Some(first),
                        runs: None,
                        states: None,
                        is_angle: is_conic(first),
                    }),
                    Some(SweptCoordinate {
                        directrix: Some(second),
                        runs: None,
                        states: None,
                        is_angle: is_conic(second),
                    }),
                ]
            }
            _ => [None, None],
        };
        let mut chart = Self::default();
        for (axis, coordinate) in coordinates.iter().enumerate() {
            let Some(coordinate) = coordinate else {
                continue;
            };
            let (Some(map), arc) = coordinate.on(spline, axis) else {
                continue;
            };
            chart.rescaled[axis] = map.rescaled;
            chart.arcs[axis] = if let Some(arc) = arc {
                CoordinateArcs::Whole(arc)
            } else if let Some(directrix) = coordinate.directrix.and_then(&curve) {
                match directrix.geometry.solved() {
                    Some(SolvedCurveGeometry::Composite { segments, .. }) => CoordinateArcs::Parts(
                        composite_arcs(segments, directrix, map, spline, axis, &curve),
                    ),
                    _ => CoordinateArcs::default(),
                }
            } else {
                CoordinateArcs::default()
            };
        }
        chart
    }

    /// Whether every source coordinate is the spline parameter.
    #[must_use]
    pub fn is_identity(&self) -> bool {
        self.rescaled == [None, None] && self.arcs.iter().all(CoordinateArcs::is_identity)
    }

    /// The spline parameters of the point with the source coordinates `source`.
    #[must_use]
    pub fn point(&self, source: Point2) -> Point2 {
        self.along_arcs(self.rescale(source))
    }

    fn along_arcs(&self, source: Point2) -> Point2 {
        let [u, v] = &self.arcs;
        Point2::new(u.spline_parameter(source.u), v.spline_parameter(source.v))
    }

    fn linear_map(&self) -> Option<Transform2> {
        let [[scale_u, offset_u], [scale_v, offset_v]] = self.rescaled.map(|rescaled| {
            rescaled.map_or([1.0, 0.0], |[[from, until], [start, end]]| {
                let scale = (end - start) / (until - from);
                [scale, from.mul_add(-scale, start)]
            })
        });
        Transform2::affine([[scale_u, 0.0, offset_u], [0.0, scale_v, offset_v]])
    }

    fn rescale(&self, source: Point2) -> Point2 {
        let [u, v] = [(source.u, self.rescaled[0]), (source.v, self.rescaled[1])].map(
            |(value, rescaled)| {
                let Some([[from, until], [start, end]]) = rescaled else {
                    return value;
                };
                start + (value - from) * ((end - start) / (until - from))
            },
        );
        Point2::new(u, v)
    }

    /// Restate `source`, a curve in the source coordinates of which the part
    /// `range` is used, in the spline parameters of the surface.
    ///
    /// The result keeps the knot domain of `source` and follows the curve at
    /// equal parameters, within 1e-6 radian along the arcs. It is exact at the
    /// ends of `range` and of the domain, and a constant coordinate stays
    /// constant.
    ///
    /// Returns `None` when `source` has a point that is not finite.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of `admission`.
    pub fn restate<'ctx, 'arena: 'ctx>(
        &self,
        admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
        source: PcurveNurbs,
        range: [f64; 2],
    ) -> Result<Option<PcurveNurbs>, ResourceLimit> {
        self.restate_within(admission, source, range, [f64::INFINITY; 2])
    }

    /// [`Self::restate`] that departs from the curve by at most `within` along
    /// each source coordinate, where that is less and more than rounding.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of `admission`.
    pub fn restate_within<'ctx, 'arena: 'ctx>(
        &self,
        admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
        mut source: PcurveNurbs,
        range: [f64; 2],
        within: [f64; 2],
    ) -> Result<Option<PcurveNurbs>, ResourceLimit> {
        if self.is_identity() {
            return Ok(Some(source));
        }
        if self.rescaled != [None, None] && !map_poles(&mut source, |pole| self.rescale(pole)) {
            return Ok(None);
        }
        let mut lanes = self.lanes(&source.pole_rows().raw_points());
        for ((lane, arcs), within) in lanes.iter_mut().zip(&self.arcs).zip(within) {
            let [low, high] = lane.ends;
            let units = within.max(ROUNDING * low.abs().max(high.abs())) / FIT;
            lane.scale = if arcs.is_identity() {
                lane.scale.min(units)
            } else {
                lane.scale * units.min(1.0)
            };
        }
        if self.is_linear(&lanes) {
            return Ok(map_poles(&mut source, |pole| self.along_arcs(pole)).then_some(source));
        }
        let Some(domain) = knot_domain(&source) else {
            return Ok(None);
        };
        let mut breaks = source.knots().as_slice().to_vec();
        breaks.extend(range);
        breaks.extend(self.joint_crossings(&source));
        let geometry = PcurveGeometry::Nurbs { nurbs: source };
        let admission = admission.into();
        self.follow(domain, breaks, &lanes, &mut |parameter| {
            let point = finite_or_refusal(pcurve_uv(admission, &geometry, parameter))?;
            Ok(point.map(FinitePoint2::get))
        })
    }

    /// [`Self::restate_within`] for a trim of a surface that moves by at most
    /// `speeds` per unit of each source coordinate. The trim keeps to the curve
    /// within a share of the distance `tolerance`, and inside the part of the
    /// surface that the poles of `source` span: the fit could pass their bounds
    /// by its error, and a trim may not leave the surface.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of `admission`.
    pub fn restate_trim<'ctx, 'arena: 'ctx>(
        &self,
        admission: impl Into<EvaluationAdmission<'ctx, 'arena>>,
        source: PcurveNurbs,
        range: [f64; 2],
        speeds: [f64; 2],
        tolerance: f64,
    ) -> Result<Option<PcurveNurbs>, ResourceLimit> {
        let corners = {
            let [u, v] = self
                .lanes(&source.pole_rows().raw_points())
                .map(|lane| lane.ends);
            [0, 1].map(|end| self.along_arcs(self.rescale(Point2::new(u[end], v[end]))))
        };
        let within = speeds.map(|speed| TRIM_FIT_SHARE * tolerance / speed);
        let restated = self.restate_within(admission, source, range, within)?;
        Ok(restated.and_then(|mut trim| {
            let [low, high] = corners;
            map_poles(&mut trim, |pole| {
                Point2::new(
                    pole.u.max(low.u.min(high.u)).min(low.u.max(high.u)),
                    pole.v.max(low.v.min(high.v)).min(low.v.max(high.v)),
                )
            })
            .then_some(trim)
        }))
    }

    pub fn redraw(
        &self,
        admission: EvaluationAdmission<'_, '_>,
        source: &PcurveGeometry,
        range: Option<[f64; 2]>,
    ) -> Result<Option<PcurveGeometry>, ResourceLimit> {
        if self.arcs.iter().all(CoordinateArcs::is_identity) {
            if let Some(placed) = self.linear_map().and_then(|map| placed_pcurve(map, source)) {
                return Ok(Some(placed));
            }
        }
        let nurbs = match source {
            PcurveGeometry::Nurbs { nurbs } => match range.or_else(|| knot_domain(nurbs)) {
                Some(range) => self.restate(admission, nurbs.clone(), range)?,
                None => None,
            },
            PcurveGeometry::Line(line) => {
                let [origin, direction] = [*line.origin().as_raw(), *line.direction().as_raw()];
                let at = |parameter: f64| {
                    Point2::new(
                        origin.u + direction.u * parameter,
                        origin.v + direction.v * parameter,
                    )
                };
                let level = |axis: usize| {
                    self.arcs[axis].is_identity() || coordinates(direction)[axis] == 0.0
                };
                if level(0) && level(1) {
                    let [from, to] = [origin, at(1.0)].map(|point| self.point(point));
                    let direction = Point2::new(to.u - from.u, to.v - from.v);
                    return Ok(LinePcurve::try_new(from, direction)
                        .ok()
                        .map(PcurveGeometry::Line));
                }
                let Some([start, end]) = range else {
                    return Ok(None);
                };
                let poles = PcurveNurbsPoles::Polynomial {
                    points: vec![at(start), at(end)],
                };
                match PcurveNurbs::new(1, vec![start, start, end, end], poles, false) {
                    Ok(nurbs) => self.restate(admission, nurbs, [start, end])?,
                    Err(_) => None,
                }
            }
            _ => {
                let Some([start, end]) = range else {
                    return Ok(None);
                };
                let mut uv = |parameter: f64| {
                    let point = finite_or_refusal(pcurve_uv(admission, source, parameter))?;
                    Ok(point.map(|point| self.rescale(point.get())))
                };
                let mut outline = Vec::new();
                for step in 0..=OUTLINE_STEPS {
                    let at = f64::from(step) / f64::from(OUTLINE_STEPS);
                    let Some(point) = uv((end - start).mul_add(at, start))? else {
                        return Ok(None);
                    };
                    outline.push(point);
                }
                self.follow([start, end], Vec::new(), &self.lanes(&outline), &mut uv)?
            }
        };
        Ok(nurbs.map(|nurbs| PcurveGeometry::Nurbs { nurbs }))
    }

    fn follow(
        &self,
        domain: [f64; 2],
        mut breaks: Vec<f64>,
        lanes: &[Lane; 2],
        source: &mut dyn FnMut(f64) -> Result<Option<Point2>, ResourceLimit>,
    ) -> Result<Option<PcurveNurbs>, ResourceLimit> {
        breaks.sort_by(f64::total_cmp);
        breaks.dedup();
        let mut refusal = None;
        let [u, v] = lanes.map(|lane| lane.scale);
        let [level_u, level_v] = [0, 1].map(|axis| {
            let [low, high] = lanes[axis].ends;
            (low == high).then(|| self.arcs[axis].spline_parameter(low))
        });
        let fit = follow_spans(
            domain,
            &breaks,
            FIT,
            &mut |parameter| match source(parameter) {
                Ok(point) => point.map(|point| {
                    let point = self.along_arcs(point);
                    Point3::new(point.u / u, point.v / v, 0.0)
                }),
                Err(limit) => {
                    refusal = Some(limit);
                    None
                }
            },
        );
        if let Some(limit) = refusal {
            return Err(limit);
        }
        Ok(fit.and_then(|(curve, _)| {
            PcurveNurbs::project(&curve, |point| {
                Point2::new(
                    level_u.unwrap_or(point.x * u),
                    level_v.unwrap_or(point.y * v),
                )
            })
            .ok()
        }))
    }

    fn lanes(&self, outline: &[Point2]) -> [Lane; 2] {
        [0, 1].map(|axis| {
            let ends = outline
                .iter()
                .map(|point| coordinates(*point)[axis])
                .fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], value| {
                    [low.min(value), high.max(value)]
                });
            let [low, high] = ends;
            let extent = (high - low).max(LEVEL * low.abs().max(high.abs()));
            let radian = self.arcs[axis]
                .as_slice()
                .iter()
                .map(|arc| {
                    let [[start, end], [first, last]] = [arc.domain(), arc.range()];
                    (end - start) / (last - first).abs()
                })
                .reduce(f64::min);
            Lane {
                ends,
                scale: radian.unwrap_or(if extent > 0.0 { extent } else { 1.0 }),
            }
        })
    }

    fn is_linear(&self, lanes: &[Lane; 2]) -> bool {
        self.arcs.iter().zip(lanes).all(|(arcs, lane)| {
            arcs.is_identity() || lane.ends[1] - lane.ends[0] <= LINEAR_SPREAD * lane.scale
        })
    }

    fn joint_crossings(&self, curve: &PcurveNurbs) -> Vec<f64> {
        let poles = curve.pole_rows();
        let mut crossings = Vec::new();
        if curve.degree() != 1 || poles.weight_at(0).is_some() {
            return crossings;
        }
        let knots = curve.knots().as_slice();
        for index in 1..poles.count() {
            let [Some(from), Some(to)] = [index - 1, index].map(|index| poles.point_at(index))
            else {
                continue;
            };
            let [from, to] = [from, to].map(|pole| coordinates(pole.get()));
            let [Some(start), Some(end)] = [index, index + 1].map(|knot| knots.get(knot)) else {
                continue;
            };
            for (axis, arcs) in self.arcs.iter().enumerate() {
                let [first, last] = [from[axis], to[axis]];
                crossings.extend(
                    arcs.bends([first.min(last), first.max(last)])
                        .map(|bend| start + (end - start) * ((bend - first) / (last - first))),
                );
            }
        }
        crossings
    }
}

fn map_poles(curve: &mut PcurveNurbs, map: impl Fn(Point2) -> Point2) -> bool {
    curve
        .try_map_control_points(|_, pole| FinitePoint2::new(map(pole.get())).ok_or(()))
        .is_ok()
}

fn is_ellipse(curve: &SolvedCurveGeometry) -> bool {
    match curve {
        SolvedCurveGeometry::Circle(_) | SolvedCurveGeometry::Ellipse(_) => true,
        SolvedCurveGeometry::Transformed(placed) => is_ellipse(placed.basis()),
        _ => false,
    }
}

fn coordinates(point: Point2) -> [f64; 2] {
    [point.u, point.v]
}

fn knot_domain(curve: &PcurveNurbs) -> Option<[f64; 2]> {
    let knots = curve.knots().as_slice();
    let degree = usize::try_from(curve.degree()).ok()?;
    let [start, end] = [*knots.get(degree)?, *knots.get(curve.pole_rows().count())?];
    (start < end).then_some([start, end])
}

#[cfg(test)]
mod tests;
