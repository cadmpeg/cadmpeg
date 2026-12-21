// SPDX-License-Identifier: Apache-2.0
//! Continuous chord error bounds for a surface composed with a curved pcurve.
//!
//! A span of the composition `C(t) = S(P(t))` differs from its chord by at most
//! `h² / 8 * max|C''|`, and by at most `h / 2 * max|C'|` where `C'` can jump.
//! Both maxima follow from bounds on the pcurve derivatives over the span and on
//! the surface partials over the parameter box that the span covers.

use cadmpeg_core::convert::f64_from_index;
use cadmpeg_core::decode::WorkBudget;

use super::{bezier, rational_surface_patches_with_budget, RationalBezierSurfacePatch};
use crate::geometry::nurbs::bezier::{homogeneous_spans, HomogeneousBezierSpan};
use crate::geometry::nurbs::NurbsSurface;
use crate::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
use crate::geometry::SolvedSurfaceGeometry;
use crate::math::portable::Portable;
use crate::math::Point2;

/// Narrowest patch restriction, as a fraction of the patch width.
const MINIMUM_RESTRICTION: f64 = 1.0 / 1024.0;

/// Largest first and second derivative magnitudes of each pcurve coordinate.
#[derive(Clone, Copy)]
struct PcurveDerivatives {
    first: [f64; 2],
    second: [f64; 2],
}

/// Largest partial derivative magnitudes of a surface over a parameter box.
#[derive(Clone, Copy, Default)]
struct SurfacePartials {
    u: f64,
    v: f64,
    uu: f64,
    uv: f64,
    vv: f64,
    /// Whether the first partials cannot jump inside the box.
    smooth: bool,
}

enum PcurveSource<'a> {
    Line([f64; 2]),
    /// `center + a x cos(t) + b y sin(t)`, stored as the scaled axes.
    Conic([Point2; 2]),
    Parabola {
        x: Point2,
        y: Point2,
        focal: f64,
    },
    Hyperbola([Point2; 2]),
    Nurbs {
        nurbs: &'a PcurveNurbs,
        spans: Vec<HomogeneousBezierSpan>,
    },
}

enum SurfaceSource<'a> {
    Analytic(&'a SolvedSurfaceGeometry),
    Nurbs {
        surface: &'a NurbsSurface,
        patches: Vec<RationalBezierSurfacePatch>,
    },
}

/// Chord bounds for one pcurve on one surface.
pub(crate) struct CompositionBound<'a> {
    pcurve: PcurveSource<'a>,
    surface: SurfaceSource<'a>,
}

impl<'a> CompositionBound<'a> {
    /// `None` when no bound exists for this pcurve form on this surface.
    ///
    /// A NURBS `range` must lie in the knot domain.
    pub(crate) fn new(
        geometry: &'a PcurveGeometry,
        surface: &'a SolvedSurfaceGeometry,
        range: [f64; 2],
        budget: &WorkBudget,
    ) -> Option<Self> {
        let scaled = |axis: Point2, scale: f64| Point2::new(axis.u * scale, axis.v * scale);
        let pcurve = match geometry {
            PcurveGeometry::Line(line) => {
                let direction = line.direction().as_raw();
                PcurveSource::Line([direction.u, direction.v])
            }
            PcurveGeometry::Circle(circle) => {
                let radius = circle.radius().get();
                PcurveSource::Conic([
                    scaled(circle.x_axis().get(), radius),
                    scaled(circle.y_axis().get(), radius),
                ])
            }
            PcurveGeometry::Ellipse(ellipse) => PcurveSource::Conic([
                scaled(ellipse.x_axis().get(), ellipse.major_radius().get()),
                scaled(ellipse.y_axis().get(), ellipse.minor_radius().get()),
            ]),
            PcurveGeometry::Parabola(parabola) => PcurveSource::Parabola {
                x: parabola.x_axis().get(),
                y: parabola.y_axis().get(),
                focal: parabola.focal_distance().get(),
            },
            PcurveGeometry::Hyperbola(hyperbola) => PcurveSource::Hyperbola([
                scaled(hyperbola.x_axis().get(), hyperbola.major_radius().get()),
                scaled(hyperbola.y_axis().get(), hyperbola.minor_radius().get()),
            ]),
            PcurveGeometry::Nurbs { nurbs } => PcurveSource::Nurbs {
                nurbs,
                spans: pcurve_spans(nurbs, range)?,
            },
            _ => return None,
        };
        let surface = match surface {
            SolvedSurfaceGeometry::Plane(_)
            | SolvedSurfaceGeometry::Cylinder(_)
            | SolvedSurfaceGeometry::Cone(_)
            | SolvedSurfaceGeometry::Sphere(_) => SurfaceSource::Analytic(surface),
            SolvedSurfaceGeometry::Nurbs(nurbs) => SurfaceSource::Nurbs {
                surface: nurbs,
                patches: rational_surface_patches_with_budget(nurbs, budget)?,
            },
            _ => return None,
        };
        Some(Self { pcurve, surface })
    }

    /// Pcurve parameters strictly inside `range` where a span must end.
    pub(crate) fn breakpoints(&self, range: [f64; 2]) -> Vec<f64> {
        let PcurveSource::Nurbs { spans, .. } = &self.pcurve else {
            return Vec::new();
        };
        let [low, high] = ordered(range);
        spans
            .iter()
            .map(|span| span.domain[0])
            .filter(|knot| low < *knot && *knot < high)
            .collect()
    }

    /// Bound the distance between the composition and its chord over `span`,
    /// which holds no breakpoint. `middle` is the pcurve point at the span
    /// midpoint.
    pub(crate) fn chord_bound(
        &self,
        span: [f64; 2],
        middle: Point2,
        budget: &WorkBudget,
    ) -> Option<f64> {
        if !budget.charge() {
            return None;
        }
        let [low, high] = ordered(span);
        let width = high - low;
        if width.is_nan() || width <= 0.0 {
            return None;
        }
        let pcurve = self.pcurve_derivatives([low, high])?;
        let [u1, v1] = pcurve.first;
        let [u2, v2] = pcurve.second;
        // The mean value theorem keeps the span inside this box.
        let half = width * 0.5;
        let parameter_box = [
            [middle.u - u1 * half, middle.u + u1 * half],
            [middle.v - v1 * half, middle.v + v1 * half],
        ];
        let surface = self.surface_partials(parameter_box, budget)?;
        let first = (surface.u * u1 + surface.v * v1) * half;
        if !surface.smooth {
            return Some(first);
        }
        let second = surface.uu * u1 * u1
            + 2.0 * surface.uv * u1 * v1
            + surface.vv * v1 * v1
            + surface.u * u2
            + surface.v * v2;
        Some(first.min(second * width * width / 8.0))
    }

    fn pcurve_derivatives(&self, [low, high]: [f64; 2]) -> Option<PcurveDerivatives> {
        let reach = low.abs().max(high.abs());
        Some(match &self.pcurve {
            PcurveSource::Line([u, v]) => PcurveDerivatives {
                first: [u.abs(), v.abs()],
                second: [0.0, 0.0],
            },
            PcurveSource::Conic([x, y]) => {
                let amplitude = [x.u.portable_hypot(y.u), x.v.portable_hypot(y.v)];
                PcurveDerivatives {
                    first: amplitude,
                    second: amplitude,
                }
            }
            PcurveSource::Parabola { x, y, focal } => {
                let second = [x.u.abs() / (2.0 * focal), x.v.abs() / (2.0 * focal)];
                PcurveDerivatives {
                    first: [second[0] * reach + y.u.abs(), second[1] * reach + y.v.abs()],
                    second,
                }
            }
            PcurveSource::Hyperbola([x, y]) => {
                // `exp` bounds both `cosh` and `|sinh|`.
                let growth = reach.portable_exp();
                let amplitude = [
                    (x.u.abs() + y.u.abs()) * growth,
                    (x.v.abs() + y.v.abs()) * growth,
                ];
                PcurveDerivatives {
                    first: amplitude,
                    second: amplitude,
                }
            }
            PcurveSource::Nurbs { nurbs, spans } => {
                let middle = f64::midpoint(low, high);
                let index = spans.partition_point(|span| span.domain[1] < middle);
                let span = spans
                    .get(index)
                    .filter(|span| span.domain[0] <= middle && middle <= span.domain[1])?;
                nurbs_derivatives(span, usize::try_from(nurbs.degree()).ok()?, [low, high])?
            }
        })
    }

    fn surface_partials(
        &self,
        parameter_box: [[f64; 2]; 2],
        budget: &WorkBudget,
    ) -> Option<SurfacePartials> {
        match &self.surface {
            SurfaceSource::Analytic(surface) => analytic_partials(surface, parameter_box[1]),
            SurfaceSource::Nurbs { surface, patches } => {
                nurbs_partials(surface, patches, parameter_box, budget)
            }
        }
    }
}

fn ordered([first, second]: [f64; 2]) -> [f64; 2] {
    [first.min(second), first.max(second)]
}

fn pcurve_spans(nurbs: &PcurveNurbs, range: [f64; 2]) -> Option<Vec<HomogeneousBezierSpan>> {
    let degree = usize::try_from(nurbs.degree()).ok()?;
    let controls: Vec<[f64; 4]> = match nurbs.pole_rows() {
        PcurveNurbsPoles::Polynomial { points } => points
            .iter()
            .map(|point| {
                let point = point.get();
                [point.u, point.v, 0.0, 1.0]
            })
            .collect(),
        PcurveNurbsPoles::Rational { points } => points
            .iter()
            .map(|pole| {
                let weight = pole.weight.get();
                let point = pole.point.get();
                (weight > 0.0).then_some([weight * point.u, weight * point.v, 0.0, weight])
            })
            .collect::<Option<_>>()?,
    };
    let spans = homogeneous_spans(degree, nurbs.knots(), &controls)?;
    let [low, high] = ordered(range);
    let start = spans.first()?.domain[0];
    let end = spans.last()?.domain[1];
    (start <= low && high <= end).then_some(spans)
}

fn nurbs_derivatives(
    span: &HomogeneousBezierSpan,
    degree: usize,
    [low, high]: [f64; 2],
) -> Option<PcurveDerivatives> {
    let [start, end] = span.domain;
    let local = |value: f64| ((value - start) / (end - start)).clamp(0.0, 1.0);
    let controls = bezier::restrict_homogeneous_bezier(&span.controls, local(low), local(high))?;
    let net = HomogeneousNet::new(controls, [degree, 0])?;
    let [value, first, second] = net.magnitudes([high - low, 1.0])?;
    let mut derivatives = PcurveDerivatives {
        first: [0.0; 2],
        second: [0.0; 2],
    };
    for axis in 0..2 {
        let speed = (first.numerator[axis] + value.numerator[axis] * first.weight) / net.weight;
        derivatives.first[axis] = speed;
        derivatives.second[axis] = (second.numerator[axis]
            + 2.0 * first.weight * speed
            + second.weight * value.numerator[axis])
            / net.weight;
    }
    Some(derivatives)
}

/// Largest numerator coordinate and weight magnitudes of one control net.
#[derive(Clone, Copy, Default)]
struct Magnitude {
    numerator: [f64; 3],
    weight: f64,
}

impl Magnitude {
    fn include(&mut self, control: [f64; 4], scale: f64) {
        for (largest, value) in self.numerator.iter_mut().zip(control) {
            *largest = largest.max((value * scale).abs());
        }
        self.weight = self.weight.max((control[3] * scale).abs());
    }

    fn norm(self) -> f64 {
        self.numerator.into_iter().fold(0.0, f64::portable_hypot)
    }
}

fn difference(last: [f64; 4], first: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|axis| last[axis] - first[axis])
}

/// A Bezier net in homogeneous form, translated so that its first pole is the
/// origin. Rows run along the first parameter.
struct HomogeneousNet {
    controls: Vec<[f64; 4]>,
    degrees: [usize; 2],
    /// Smallest weight.
    weight: f64,
}

impl HomogeneousNet {
    fn new(mut controls: Vec<[f64; 4]>, degrees: [usize; 2]) -> Option<Self> {
        let origin = *controls.first()?;
        let mut weight = f64::INFINITY;
        for control in &mut controls {
            if control[3].is_nan() || control[3] <= 0.0 {
                return None;
            }
            weight = weight.min(control[3]);
            for axis in 0..3 {
                control[axis] -= control[3] * (origin[axis] / origin[3]);
            }
        }
        Some(Self {
            controls,
            degrees,
            weight,
        })
    }

    fn control(&self, u: usize, v: usize) -> [f64; 4] {
        self.controls[u * (self.degrees[1] + 1) + v]
    }

    /// Hull magnitudes of the translated value and of the first and second
    /// derivatives along the first parameter, over a restriction of `widths`.
    fn magnitudes(&self, widths: [f64; 2]) -> Option<[Magnitude; 3]> {
        let [m, n] = self.degrees;
        let degree = f64_from_index(m)?;
        let lower = degree - 1.0;
        let mut value = Magnitude::default();
        let mut first = Magnitude::default();
        let mut second = Magnitude::default();
        for v in 0..=n {
            for u in 0..=m {
                let control = self.control(u, v);
                value.include(control, 1.0 / control[3]);
                if u < m {
                    first.include(
                        difference(self.control(u + 1, v), control),
                        degree / widths[0],
                    );
                }
                if u + 1 < m {
                    second.include(
                        difference(
                            difference(self.control(u + 2, v), self.control(u + 1, v)),
                            difference(self.control(u + 1, v), control),
                        ),
                        degree * lower / (widths[0] * widths[0]),
                    );
                }
            }
        }
        Some([value, first, second])
    }

    /// The same net with the two parameters exchanged.
    fn transposed(&self) -> Self {
        let [m, n] = self.degrees;
        Self {
            controls: (0..=n)
                .flat_map(|v| (0..=m).map(move |u| (u, v)))
                .map(|(u, v)| self.control(u, v))
                .collect(),
            degrees: [n, m],
            weight: self.weight,
        }
    }

    /// Hull magnitudes of the mixed derivative.
    fn mixed(&self, widths: [f64; 2]) -> Option<Magnitude> {
        let [m, n] = self.degrees;
        let scale = f64_from_index(m)? * f64_from_index(n)? / (widths[0] * widths[1]);
        let mut mixed = Magnitude::default();
        for u in 0..m {
            for v in 0..n {
                mixed.include(
                    difference(
                        difference(self.control(u + 1, v + 1), self.control(u, v + 1)),
                        difference(self.control(u + 1, v), self.control(u, v)),
                    ),
                    scale,
                );
            }
        }
        Some(mixed)
    }

    /// Quotient rule bounds for the projected net.
    fn partials(&self, widths: [f64; 2]) -> Option<SurfacePartials> {
        let [value, u, uu] = self.magnitudes(widths)?;
        let [_, v, vv] = self.transposed().magnitudes([widths[1], widths[0]])?;
        let uv = self.mixed(widths)?;
        let weight = self.weight;
        let extent = value.norm();
        let su = (u.norm() + extent * u.weight) / weight;
        let sv = (v.norm() + extent * v.weight) / weight;
        Some(SurfacePartials {
            u: su,
            v: sv,
            uu: (uu.norm() + 2.0 * u.weight * su + uu.weight * extent) / weight,
            uv: (uv.norm() + u.weight * sv + v.weight * su + uv.weight * extent) / weight,
            vv: (vv.norm() + 2.0 * v.weight * sv + vv.weight * extent) / weight,
            smooth: true,
        })
    }
}

fn analytic_partials(
    surface: &SolvedSurfaceGeometry,
    [v_low, v_high]: [f64; 2],
) -> Option<SurfacePartials> {
    let smooth = SurfacePartials {
        smooth: true,
        ..SurfacePartials::default()
    };
    Some(match surface {
        SolvedSurfaceGeometry::Plane(_) => SurfacePartials {
            u: 1.0,
            v: 1.0,
            ..smooth
        },
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            let radius = cylinder.radius().get();
            SurfacePartials {
                u: radius,
                v: 1.0,
                uu: radius,
                ..smooth
            }
        }
        SolvedSurfaceGeometry::Cone(cone) => {
            let slope = cone.half_angle().get().portable_tan();
            let stretch = cone.ratio().get().abs().max(1.0);
            let radius = cone.radius().get();
            let local = (radius + v_low * slope)
                .abs()
                .max((radius + v_high * slope).abs());
            SurfacePartials {
                u: local * stretch,
                v: (slope * stretch).portable_hypot(1.0),
                uu: local * stretch,
                uv: slope.abs() * stretch,
                ..smooth
            }
        }
        SolvedSurfaceGeometry::Sphere(sphere) => {
            let radius = sphere.radius().get().abs();
            SurfacePartials {
                u: radius,
                v: radius,
                uu: radius,
                uv: radius,
                vv: radius,
                ..smooth
            }
        }
        _ => return None,
    })
}

/// The part of `range` inside `[lower, upper]`, widened to a usable width, as
/// patch-local fractions.
fn local_restriction([low, high]: [f64; 2], [lower, upper]: [f64; 2]) -> Option<[f64; 2]> {
    if high < lower || low > upper {
        return None;
    }
    let width = upper - lower;
    let mut start = ((low - lower) / width).clamp(0.0, 1.0);
    let mut end = ((high - lower) / width).clamp(0.0, 1.0);
    if end - start < MINIMUM_RESTRICTION {
        start = (start - MINIMUM_RESTRICTION).max(0.0);
        end = (end + MINIMUM_RESTRICTION).min(1.0);
    }
    Some([start, end])
}

/// Whether the first partials can jump at a knot strictly inside `range`.
fn creased(knots: &[f64], degree: usize, [low, high]: [f64; 2]) -> bool {
    let (Some(&start), Some(&end)) = (knots.get(degree), knots.iter().rev().nth(degree)) else {
        return true;
    };
    let knots = &knots[knots.partition_point(|&k| k <= low)..];
    knots[..knots.partition_point(|&k| k < high)]
        .chunk_by(|a, b| a == b)
        .any(|run| {
            let knot = run[0];
            run.len() >= degree && start < knot && knot < end && low < knot && knot < high
        })
}

fn nurbs_partials(
    surface: &NurbsSurface,
    patches: &[RationalBezierSurfacePatch],
    mut parameter_box: [[f64; 2]; 2],
    budget: &WorkBudget,
) -> Option<SurfacePartials> {
    let u_degree = usize::try_from(surface.u_degree()).ok()?;
    let v_degree = usize::try_from(surface.v_degree()).ok()?;
    let first = patches.first()?;
    let last = patches.last()?;
    let domain = [
        [first.u_domain.lower(), last.u_domain.upper()],
        [first.v_domain.lower(), last.v_domain.upper()],
    ];
    let mut across_seam = false;
    for ((range, [lower, upper]), periodic) in parameter_box
        .iter_mut()
        .zip(domain)
        .zip([surface.u_periodic(), surface.v_periodic()])
    {
        if periodic && (range[0] < lower || range[1] > upper) {
            // A wrapped span can reach any part of the period.
            *range = [lower, upper];
            across_seam = true;
        } else {
            *range = [range[0].max(lower), range[1].min(upper)];
        }
    }
    let [u_box, v_box] = parameter_box;
    let mut partials = SurfacePartials {
        smooth: !across_seam
            && !creased(surface.u_knots(), u_degree, u_box)
            && !creased(surface.v_knots(), v_degree, v_box),
        ..SurfacePartials::default()
    };
    let mut covered = false;
    let columns = patches.partition_point(|patch| patch.u_domain.lower() == first.u_domain.lower());
    let start = patches.partition_point(|patch| patch.u_domain.upper() < u_box[0]);
    let row = patches.get(..columns)?;
    let column = row.partition_point(|patch| patch.v_domain.upper() < v_box[0]);
    for patch in patches[start..]
        .chunks(columns)
        .take_while(|row| row[0].u_domain.lower() <= u_box[1])
        .flat_map(|row| {
            row[column..]
                .iter()
                .take_while(|patch| patch.v_domain.lower() <= v_box[1])
        })
    {
        if !budget.charge() {
            return None;
        }
        let u_domain = [patch.u_domain.lower(), patch.u_domain.upper()];
        let v_domain = [patch.v_domain.lower(), patch.v_domain.upper()];
        let (Some(u), Some(v)) = (
            local_restriction(u_box, u_domain),
            local_restriction(v_box, v_domain),
        ) else {
            continue;
        };
        let widths = [
            (u[1] - u[0]) * (u_domain[1] - u_domain[0]),
            (v[1] - v[0]) * (v_domain[1] - v_domain[0]),
        ];
        let piece = restrict_patch(patch, u, v)?.partials(widths)?;
        partials.u = partials.u.max(piece.u);
        partials.v = partials.v.max(piece.v);
        partials.uu = partials.uu.max(piece.uu);
        partials.uv = partials.uv.max(piece.uv);
        partials.vv = partials.vv.max(piece.vv);
        covered = true;
    }
    covered.then_some(partials)
}

fn restrict_patch(
    patch: &RationalBezierSurfacePatch,
    u: [f64; 2],
    v: [f64; 2],
) -> Option<HomogeneousNet> {
    let stride = patch.v_degree + 1;
    let columns = (0..stride)
        .map(|column| {
            let controls: Vec<_> = (0..=patch.u_degree)
                .map(|row| patch.controls[row * stride + column])
                .collect();
            bezier::restrict_homogeneous_bezier(&controls, u[0], u[1])
        })
        .collect::<Option<Vec<_>>>()?;
    let mut controls = Vec::new();
    for row in 0..=patch.u_degree {
        let line: Vec<_> = columns.iter().map(|column| column[row]).collect();
        controls.extend(bezier::restrict_homogeneous_bezier(&line, v[0], v[1])?);
    }
    HomogeneousNet::new(controls, [patch.u_degree, patch.v_degree])
}
