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
use crate::codec::write::approximation::follow_spans;
use crate::geometry::nurbs::arc::RationalArc;
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::pcurve::{LinePcurve, PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use crate::geometry::placement::placed_pcurve;
use crate::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use crate::geometry::{
    CurveGeometry, ProceduralSurface, SolvedCurveGeometry, SolvedSurfaceGeometry, SurfaceGeometry,
};
use crate::ids::CurveId;
use crate::math::{Point2, Point3};
use crate::scalar::{FiniteReal, NonZeroReal};
use crate::topology::IncreasingParameterInterval;
use crate::transform::Transform2;
use crate::units::{FinitePoint2, FiniteVector};
use cadmpeg_core::decode::ResourceLimit;

/// The largest spread of an arc coordinate, in radians, over which the map to
/// the spline parameter is linear within [`FIT`].
const LINEAR_SPREAD: f64 = 1.0e-3;
/// The distance between a restated curve and its exact image, in radians along
/// an arc and relative to the extent of the curve along another coordinate.
const FIT: f64 = 1.0e-6;
/// The largest difference between a knot or a weight of a spline and that of an
/// arc that the spline states, relative to the knot domain and to the weight.
const SAME_ARC: f64 = 1.0e-9;
/// The extent below which the values of a curve along a coordinate are the same
/// but for rounding, relative to the largest of them.
const LEVEL: f64 = 1.0e-6;
/// The steps at which the extent of a curve without poles is read.
const OUTLINE_STEPS: u32 = 32;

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

    /// The source parameters strictly between the ends of `within` at which the
    /// map to the spline parameter bends.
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
    /// The interval of the source coordinate and that of the spline, where they
    /// are not the same.
    rescaled: [Option<[[f64; 2]; 2]>; 2],
    arcs: [CoordinateArcs; 2],
}

/// One coordinate of a swept construction.
struct SweptCoordinate {
    /// The interval of the coordinate.
    runs: Option<[f64; 2]>,
    /// The interval of the curve parameter or of the angle that `runs` maps to
    /// in proportion.
    states: Option<[f64; 2]>,
    /// Whether the values in `states` are radians along an arc.
    is_angle: bool,
}

impl SweptCoordinate {
    /// How the coordinate `axis` of `spline` states this one: the interval of
    /// the coordinate and that of the spline where they are not the same, and
    /// the arc.
    fn on(
        &self,
        spline: &NurbsSurface,
        axis: usize,
    ) -> (Option<[[f64; 2]; 2]>, Option<RationalArc>) {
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
        let on_spline = |interval: [f64; 2]| {
            (interval[0] - start).abs() <= SAME_ARC * width
                && (interval[1] - end).abs() <= SAME_ARC * width
        };
        let (rescaled, rate) = match (self.runs, self.states) {
            (Some(runs), Some(states)) if on_spline(states) && !on_spline(runs) => {
                (Some([runs, states]), 1.0)
            }
            (Some(runs), Some(states)) => (None, (states[1] - states[0]) / (runs[1] - runs[0])),
            _ => (None, 1.0),
        };
        let arc = (self.is_angle && degree == 2)
            .then(|| RationalArc::circular([0.0, rate * width], [start, end]))
            .flatten()
            .filter(|arc| {
                let stated = arc.knots();
                knots.len() == stated.len()
                    && knots
                        .iter()
                        .zip(&stated)
                        .all(|(knot, stated)| (knot - stated).abs() <= SAME_ARC * width)
            })
            .filter(|arc| {
                let weight = |index: usize| {
                    let (u, v) = if axis == 0 { (index, 0) } else { (0, index) };
                    spline.weight(u, v).map(NonZeroReal::get)
                };
                weight(0).is_some_and(|first| {
                    arc.poles().enumerate().all(|(index, pole)| {
                        weight(index).is_some_and(|weight| {
                            let stated = pole.weight.get();
                            (weight / first - stated).abs() <= SAME_ARC * stated
                        })
                    })
                })
            });
        (rescaled, arc)
    }
}

/// How a curve runs along one coordinate.
#[derive(Clone, Copy)]
struct Lane {
    /// The smallest and the largest pole.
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

    /// The chart that maps each coordinate in proportion from the first of its
    /// `intervals` to the second.
    pub(crate) fn linear(intervals: [[[f64; 2]; 2]; 2]) -> Self {
        Self {
            rescaled: intervals.map(|interval| (interval[0] != interval[1]).then_some(interval)),
            ..Self::default()
        }
    }

    /// This chart for a surface that runs over a part of the source coordinates:
    /// each of its own coordinates goes in proportion over the first of its
    /// `intervals` while the source coordinate goes over the second.
    pub(crate) fn over_part(self, intervals: [[[f64; 2]; 2]; 2]) -> Self {
        let [[runs_u, states_u], [runs_v, states_v]] = intervals;
        let [start, end] = [0, 1].map(|at| self.rescale(Point2::new(states_u[at], states_v[at])));
        let part = Self::linear([[runs_u, [start.u, end.u]], [runs_v, [start.v, end.v]]]);
        Self {
            rescaled: part.rescaled,
            arcs: self.arcs,
        }
    }

    /// The map from the parameters of `construction` to those of the spline that
    /// `surface` carries as its solved form.
    ///
    /// A curve on the surface is drawn in the parameters of the construction.
    /// The parameter that turns about an axis advances with the angle there,
    /// and so does the parameter along a circle or an ellipse. `curve` finds
    /// the directrix. A coordinate along which the spline does not state the
    /// arc of the construction keeps its parameter.
    #[must_use]
    pub(crate) fn of_solved_form<'a>(
        surface: &SurfaceGeometry,
        construction: &ProceduralSurface,
        curve: impl Fn(&CurveId) -> Option<&'a CurveGeometry>,
    ) -> Self {
        let Some(SolvedSurfaceGeometry::Nurbs(spline)) = surface.solved() else {
            return Self::default();
        };
        let profile = |directrix: &CurveId, states: Option<[f64; 2]>| SweptCoordinate {
            runs: construction
                .directrix_carrier_interval()
                .map(|interval| interval.map(FiniteReal::get)),
            states,
            is_angle: curve(directrix)
                .and_then(CurveGeometry::solved)
                .is_some_and(is_ellipse),
        };
        let coordinates = match construction.definition() {
            ProceduralSurfaceDefinition::Revolution(revolution) => {
                let turn = SweptCoordinate {
                    runs: revolution
                        .angular_parameter_interval()
                        .map(IncreasingParameterInterval::endpoints),
                    states: Some(revolution.angular_interval().endpoints()),
                    is_angle: true,
                };
                let profile = profile(
                    revolution.directrix(),
                    revolution
                        .parameter_interval()
                        .map(IncreasingParameterInterval::endpoints),
                );
                if *revolution.transposed() {
                    [Some(turn), Some(profile)]
                } else {
                    [Some(profile), Some(turn)]
                }
            }
            ProceduralSurfaceDefinition::Extrusion(extrusion) => {
                let states = extrusion.parameter_interval().map(FiniteVector::get);
                [Some(profile(extrusion.directrix(), states)), None]
            }
            _ => [None, None],
        };
        let mut chart = Self::default();
        for (axis, coordinate) in coordinates.iter().enumerate() {
            let Some(coordinate) = coordinate else {
                continue;
            };
            let (rescaled, arc) = coordinate.on(spline, axis);
            chart.rescaled[axis] = rescaled;
            chart.arcs[axis] = arc.into();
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

    /// The map to the interval of the spline along each coordinate.
    fn linear_map(&self) -> Option<Transform2> {
        let [[scale_u, offset_u], [scale_v, offset_v]] = self.rescaled.map(|rescaled| {
            rescaled.map_or([1.0, 0.0], |[[from, until], [start, end]]| {
                let scale = (end - start) / (until - from);
                [scale, from.mul_add(-scale, start)]
            })
        });
        Transform2::affine([[scale_u, 0.0, offset_u], [0.0, scale_v, offset_v]])
    }

    /// `source` with each coordinate on the interval of the spline.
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
        mut source: PcurveNurbs,
        range: [f64; 2],
    ) -> Result<Option<PcurveNurbs>, ResourceLimit> {
        if self.is_identity() {
            return Ok(Some(source));
        }
        if self.rescaled != [None, None] && !map_poles(&mut source, |pole| self.rescale(pole)) {
            return Ok(None);
        }
        let lanes = self.lanes(&source.pole_rows().raw_points());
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

    /// [`Self::restate`] for the part `range` of a curve of any kind.
    ///
    /// A spline keeps its knot domain, and a curve that keeps its form is not
    /// bounded. Any other curve without a range has no image.
    ///
    /// # Errors
    ///
    /// Returns the resource refusal of `admission`.
    pub(crate) fn redraw(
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

    /// Fit the image of `source`, which gives the source coordinates on the
    /// intervals of the spline, over `domain`.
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

    /// How a curve in the hull of `outline` runs along the coordinates.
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

    /// Whether the map to the spline parameters is linear over `lanes`.
    fn is_linear(&self, lanes: &[Lane; 2]) -> bool {
        self.arcs.iter().zip(lanes).all(|(arcs, lane)| {
            arcs.is_identity() || lane.ends[1] - lane.ends[0] <= LINEAR_SPREAD * lane.scale
        })
    }

    /// The parameters where a polyline passes a bend of the map to the spline
    /// parameter.
    ///
    /// A fit without a knot at a bend converges slowly.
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

/// Moves every pole, or returns false and moves none when one has no finite
/// image.
fn map_poles(curve: &mut PcurveNurbs, map: impl Fn(Point2) -> Point2) -> bool {
    curve
        .try_map_control_points(|_, pole| FinitePoint2::new(map(pole.get())).ok_or(()))
        .is_ok()
}

/// Whether the parameter of `curve` is an angle.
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
